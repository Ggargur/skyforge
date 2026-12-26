//! Saving and loading: snapshots taken on the frame and written on a
//! worker, saves read on a worker and swapped in on a frame, and the one
//! method that lists everything a load resets.

use sky_runtime::SaveRequest;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use sky_save::Screenshot;

use super::{FrameView, Session};
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::journal;
use crate::physics::{Mode, PhysicsSink};
use crate::saves::{self, Loaded, Shutter};
use crate::sink::SceneSink;
use crate::travel::{SpaceKey, Trip};

/// Frames with nothing left to load before a save's picture is taken after
/// a door: the first ones there can hold the ground without its houses.
pub(super) const SETTLED_FRAMES: u32 = 10;

/// Seconds of hidden frames in a row after which saves no longer wait for a
/// picture (the port's own number).
pub(super) const HIDDEN_FOR_GOOD: f32 = 1.0;

/// A save captured while another was being written.
pub(super) struct PendingSave {
    pub(super) save: sky_save::SaveGame,
    pub(super) path: PathBuf,
    pub(super) snapshot: Duration,
    pub(super) picture: Receiver<Screenshot>,
}

impl<A: AudioOut> Session<A> {
    /// Where the player is, for a save.
    pub(super) fn player_state(&self) -> sky_save::PlayerState {
        let space = match self.travel.current() {
            SpaceKey::Interior(c) => sky_save::Space::Interior(c),
            SpaceKey::Exterior(ws) => sky_save::Space::Exterior(ws),
        };
        let mut feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        // The furniture is not saved: a load finds the player standing, so
        // not inside what it sat on.
        if self.rig.mode() == Mode::Walk
            && let Some(marker) = self.furniture.marker()
        {
            feet = self.spot_off(&marker, None);
        }
        sky_save::PlayerState {
            space,
            position: feet.to_array(),
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            flying: self.rig.mode() == Mode::Fly,
        }
    }

    /// Snapshots the game now and writes it to `path` on a worker.
    pub(super) fn save(&mut self, path: PathBuf, what: &str) {
        if self.turn.is_dead() {
            return self.refuse_save(what, "the player is dead");
        }
        if !self.player_controls().saving {
            return self.refuse_save(what, "saving is turned off for now");
        }
        // Between a place and the next, the state and the player's position
        // do not belong together; a save asked of the main menu is still
        // to come.
        // TODO(unverified): that the original takes no save on the way.
        if self.travel.is_waiting() {
            return self.refuse_save(what, "you are on the way somewhere");
        }
        if self.menu_load.is_some() {
            return self.refuse_save(what, "a load is in progress");
        }
        if self.holds_an_unsaved_pose() {
            return self.refuse_save(what, "you cannot get up yet");
        }
        let check = self.saves.flow.check_save();
        if let saves::SaveCheck::Refuse(why) = check {
            return self.refuse_save(what, why);
        }
        self.settle_free_lines();
        let player = self.player_state();
        let t = Instant::now();
        let state = saves::world_state(self.ai.as_ref(), Some(&self.rig.world));
        let game_state = t.elapsed();
        let place = self.place_name();
        let Some(sc) = self.scripts.as_mut() else {
            return self.refuse_save(what, "scripts are off");
        };
        let world = self.world.clone();
        let Some((mut save, snapshot)) = saves::capture(&mut sc.host, Some(player), state, what)
        else {
            return self.refuse_save(what, "the scripts are still starting");
        };
        save.info.place = place;
        save.info.play_seconds = self.saves.played as u64;
        save.info.race = self.race_name().unwrap_or_default();
        // Before character creation the character is the `Player` record's.
        if save.info.name.is_empty() {
            let player = GlobalFormId(crate::player_body::PLAYER_BASE.into());
            let names = self.names.as_ref();
            save.info.name = names
                .and_then(|n| n.full(&self.world, player))
                .unwrap_or_default();
        }
        let (shutter, picture) = Shutter::pair();
        // As many as can be waiting to be written.
        if self.saves.shutters.len() > saves::MAX_QUEUED_SAVES {
            self.saves.shutters.remove(0);
        }
        self.saves.shutters.push((shutter, self.travel.current()));
        let pending = PendingSave {
            picture,
            save,
            path,
            snapshot: snapshot + game_state,
        };
        if check == saves::SaveCheck::Queue {
            eprintln!("save: {what} waits for the save being written");
            self.saves.flow.queue(pending);
            return;
        }
        self.write_save(pending, world);
    }

    /// The name of the player's race, for the save's card.
    fn race_name(&self) -> Option<String> {
        let rt = self.runtime()?;
        let race = rt.actor_race(rt.player())?;
        self.names.as_ref()?.full(&self.world, race)
    }

    /// The saves waiting for a picture that `view` shows: it is of the
    /// world, where they were made. What was made elsewhere gets none.
    pub(super) fn take_shutters(&mut self, view: &FrameView) -> Vec<Shutter> {
        let (here, travelling) = (self.travel.current(), self.travel.is_waiting());
        let shutters = &mut self.saves.shutters;
        shutters.retain(|(_, space)| !travelling && *space == here);
        let seen = view.fade <= 0.0 && !view.map_view && view.constellation.is_none();
        if !seen || self.saves.settled < SETTLED_FRAMES {
            return Vec::new();
        }
        shutters.drain(..).map(|(s, _)| s).collect()
    }

    /// Writes what is still to be written, before the program ends.
    pub fn finish_saves(&mut self) {
        self.saves.shutters.clear();
        while let Some(rx) = self.saves.writing.take() {
            match rx.recv() {
                Ok(Ok(w)) => eprintln!("save: {} written", w.path.display()),
                Ok(Err(e)) => eprintln!("save: not written: {e}"),
                Err(_) => eprintln!("save: the writer died"),
            }
            if let Some(next) = self.saves.flow.writing_done() {
                self.write_save(next, self.world.clone());
            }
        }
    }

    /// Whether a package's furniture still holds the player after the
    /// scripts handed it back. Neither the pose nor the animation events
    /// the scripts wait for are saved, so a load there would leave the
    /// quest waiting for good; while the package drives, a load walks the
    /// player there again.
    ///
    /// TODO(unverified): the original saves there; this is the port's.
    fn holds_an_unsaved_pose(&self) -> bool {
        self.furniture.package_seat().is_some() && !self.player_controls().ai_driven
    }

    /// Says why nothing was saved.
    fn refuse_save(&mut self, what: &str, why: &str) {
        eprintln!("save: no {what}: {why}");
        self.notify(&format!("The game could not be saved: {why}"));
    }

    fn write_save(&mut self, p: PendingSave, world: Arc<sky_world::World<'static>>) {
        self.saves.writing_to = Some(p.path.clone());
        self.saves.writing = Some(saves::spawn_write(
            p.save, world, p.path, p.snapshot, p.picture,
        ));
        self.saves.flow.writing_started();
    }

    /// Makes the save a script asked for (`Game.RequestSave`,
    /// `RequestAutoSave`), once no load is in progress and the player is
    /// where the scripts sent it: they move it and ask in one go, and a
    /// save on the way would hold the place left.
    ///
    /// TODO(unverified): that a request made while saving is turned off
    /// (`SetInChargen`) is held until it is allowed again.
    pub(super) fn make_requested_save(&mut self) {
        if self.turn.is_dead() || !self.player_controls().saving {
            return;
        }
        if self.travel.is_waiting() || self.play.teleport.is_some() || self.holds_an_unsaved_pose()
        {
            return;
        }
        if matches!(self.saves.flow.check_save(), saves::SaveCheck::Refuse(_)) {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let Some(request) = rt.save_request() else {
            return;
        };
        rt.save_made(request);
        match request {
            SaveRequest::Save => {
                self.save(journal::new_save_path(&self.saves.dir), "requested save");
            }
            SaveRequest::Auto => self.autosave(true),
        }
    }

    /// Starts loading the quicksave on a worker.
    pub(super) fn quickload(&mut self) {
        let path = saves::quicksave_path(&self.saves.dir);
        // One asked for just before may still be waiting for its picture.
        let coming = self.saves.flow.is_writing()
            && (self.saves.writing_to.as_ref() == Some(&path)
                || self.saves.flow.queued().any(|s| s.path == path));
        if !path.exists() && !coming {
            eprintln!("load: no quicksave at {}", path.display());
            self.say_load_refused("there is no quicksave");
            return;
        }
        let _ = self.load_save(path);
    }

    /// After the player's death: the newest save that can be read loads
    /// ([`Session::poll_saves`]).
    pub(super) fn load_last_save(&mut self) {
        self.saves.after_death = Some(None);
    }

    /// Lists the saves on a worker and loads the newest once it has.
    /// Waits for a load already under way (if it works, the player lives),
    /// and for the saves still being written, to list them too: the dead
    /// ask for no more.
    fn poll_death_load(&mut self) {
        if self.saves.flow.is_loading() || self.saves.flow.is_writing() {
            return;
        }
        let Some(listing) = &mut self.saves.after_death else {
            return;
        };
        let dir = &self.saves.dir;
        let rx = listing.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let dir = dir.clone();
            std::thread::spawn(move || {
                let _ = tx.send(journal::list_saves(&dir));
            });
            rx
        });
        let entries = match rx.try_recv() {
            Ok(entries) => entries,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                eprintln!("death: the thread listing the saves died");
                Vec::new()
            }
        };
        self.saves.after_death = None;
        // A header can be whole over a damaged body: the rest of the list
        // is kept for when the load itself fails.
        let found = !entries.is_empty();
        let paths: Vec<PathBuf> = entries
            .into_iter()
            .filter(|e| !e.row.corrupt)
            .map(|e| e.path)
            .collect();
        if paths.is_empty() {
            eprintln!(
                "death: no save in {} to load; the player stays dead",
                self.saves.dir.display()
            );
            let why = if found {
                "no save can be read"
            } else {
                "there is no save"
            };
            self.say_not_loaded(why);
            return;
        }
        self.load_after_death(paths.into_iter());
    }

    /// Starts loading the first of `paths`, keeping the others. False when
    /// none is left or the load cannot start.
    fn load_after_death(&mut self, mut paths: std::vec::IntoIter<PathBuf>) -> bool {
        let Some(path) = paths.next() else {
            return false;
        };
        eprintln!("death: loading {}", path.display());
        let started = self.load_save(path).is_ok();
        if started {
            self.saves.death_older = Some(paths);
        }
        started
    }

    /// Says on the HUD why nothing was loaded.
    pub(super) fn say_not_loaded(&mut self, why: &str) {
        self.notify(&format!("The game could not be loaded: {why}"));
    }

    /// The load under way failed: after a death the next older save is
    /// tried. Otherwise it is said, by the journal if it is up.
    fn load_failed(&mut self, why: &str) {
        eprintln!("load failed: {why}");
        // Black on for the main menu's load, if that is still to come.
        self.covered = self.menu_load.is_some();
        match self.saves.death_older.take() {
            Some(older) => {
                if !self.load_after_death(older) {
                    eprintln!("death: no older save to try; the player stays dead");
                    self.say_not_loaded(why);
                }
            }
            None => self.say_load_refused(why),
        }
    }

    /// Says why a load asked for did not happen: by the journal if it is
    /// up, else on the HUD.
    fn say_load_refused(&mut self, why: &str) {
        if self.journal_open() {
            self.journal_load_failed(why);
        } else {
            self.say_not_loaded(why);
        }
    }

    /// Starts loading the save at `path` on a worker, or says why not.
    pub(super) fn load_save(&mut self, path: PathBuf) -> Result<(), &'static str> {
        let why = if self.saves.flow.is_loading() {
            "a load is in progress"
        } else if self.scripts.is_none() {
            "scripts are off"
        } else {
            ""
        };
        if !why.is_empty() {
            eprintln!("load: not started: {why}");
            return Err(why);
        }
        if !self.saves.flow.start_load() {
            return Err("a load is in progress");
        }
        // A load asked for takes the place of the one after a death.
        self.saves.after_death = None;
        self.saves.death_older = None;
        // A save still waiting for its picture is written now, for the
        // load asked for may be of it.
        self.saves.shutters.clear();
        self.saves.load_next = Some(path);
        self.start_next_load();
        Ok(())
    }

    /// Reads the save asked for, once no other is still being written.
    fn start_next_load(&mut self) {
        if self.saves.flow.is_writing() {
            return;
        }
        if let Some(sc) = self.scripts.as_ref()
            && let Some(path) = self.saves.load_next.take()
        {
            let (world, vfs) = (self.world.clone(), self.vfs.clone());
            let warm = sc.host.reference_ids();
            self.saves.loading = Some(saves::spawn_load(path, world, vfs, sc.log.clone(), warm));
        }
    }

    /// Takes finished saves and loads from their workers.
    pub(super) fn poll_saves(&mut self, scene: &mut dyn SceneSink) {
        self.poll_death_load();
        if let Some(rx) = &self.saves.writing {
            match rx.try_recv() {
                Ok(Ok(w)) => {
                    let t = w.times;
                    eprintln!(
                        "save: {} ({:.1} KiB): snapshot {:.2?} (frame), encode {:.2?}, write {:.2?}",
                        w.path.display(),
                        t.bytes as f64 / 1024.0,
                        t.snapshot,
                        t.encode,
                        t.write
                    );
                    self.saves.writing = None;
                }
                Ok(Err(e)) => {
                    self.saves.writing = None;
                    self.refuse_save("save", &e);
                }
                Err(TryRecvError::Empty) => {}
                Err(_) => {
                    self.saves.writing = None;
                    self.refuse_save("save", "the writer died");
                }
            }
            if self.saves.writing.is_none()
                && let Some(next) = self.saves.flow.writing_done()
            {
                let world = self.world.clone();
                self.write_save(next, world);
            }
        }
        self.start_next_load();
        let travelling = self.travel.is_waiting();
        if let Some(l) = self.saves.flow.ready(travelling) {
            self.apply_load(l, scene);
            return;
        }
        let Some(rx) = &self.saves.loading else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the loader thread died".to_owned()),
        };
        self.saves.loading = None;
        let (loaded, failed) = match result {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(e)),
        };
        let ok = loaded.is_some();
        match self.saves.flow.load_done(loaded, travelling) {
            Some(l) => self.apply_load(l, scene),
            None if ok => eprintln!("load: ready; swapping in when the door trip ends"),
            None => {}
        }
        // After the flow has let the failed load go: the next can start.
        if let Some(why) = failed {
            self.load_failed(&why);
        }
    }

    /// Swaps in a loaded save: the runtime, the clock and the player, and
    /// every system's state of the game left behind goes.
    fn apply_load(&mut self, mut l: Loaded, scene: &mut dyn SceneSink) {
        let t = Instant::now();
        let covered = std::mem::take(&mut self.covered);
        // A save still waiting for its picture is of the game left behind,
        // and the time played is the loaded one's.
        self.saves.shutters.clear();
        self.saves.played = l.info.play_seconds as f64;
        self.saves.settled = 0;
        // A save that went in takes the place of the main menu's choice.
        self.menu_load = None;
        // A save of another space: the cells shown now are left behind,
        // so they must not load into the restored game.
        let here = self.player_state().space;
        let same_space = l.player.is_none_or(|p| p.space == here);
        // The player flies or walks as when saved (before the trip, which
        // places the walking body).
        if l.player
            .is_some_and(|p| p.flying != (self.rig.mode() == Mode::Fly))
        {
            self.toggle_fly();
        }
        // Spaces prefetched or just left hold bodies picked for the game
        // left behind.
        self.travel.discard_staged();
        // The conversation, the arrows in the air and the player's block
        // and draw belong to the game left behind.
        self.end_talk(scene);
        self.heads.clear(scene);
        self.play.talk_request = None;
        self.play.prepared_talk = None;
        self.play.acts.clear();
        self.turn.save_loading();
        self.saves.after_death = None;
        self.saves.death_older = None;
        // A release decided on the frame of the load is of the game left
        // behind: it must not pass days over, nor move, the loaded one.
        self.play.released = None;
        // So is the door it was about to go through (the jail's, the
        // release's): it would take the loaded game through it.
        self.play.teleport = None;
        // The blood and sprays of the game left behind go.
        self.hit_effects.clear();
        self.water.forget();
        self.rig.forget_fall();
        self.trap_contacts.clear();
        self.screen_blood.blood.clear();
        // So do its message boxes: one left up would hold the loaded
        // world still.
        if let Some(ui) = self.ui.as_mut() {
            ui.clear_messages();
        }
        // So do the item menus (the favourites are the runtime's).
        if self.items.trading_with().is_some()
            && let Some(m) = self
                .ui
                .as_mut()
                .and_then(|ui| ui.item_menu(sky_ui::ItemMenuKind::Container))
        {
            m.close();
        }
        self.items = Default::default();
        self.play.item_activation = None;
        self.play.pickpocket_request = None;
        self.play.read_request = None;
        self.play.favorites_request = false;
        self.play.hotkey_requests.clear();
        self.close_book(scene);
        self.close_race_menu();
        self.help = Default::default();
        self.update_help(0.0);
        self.play.lock_activation = None;
        self.play.bench_activation = None;
        // The skills, training and tween menus show the old game's
        // numbers; a confirmation waiting is for its skills.
        self.progression.reset(self.ui.as_mut());
        self.map = Default::default();
        if let Some(ui) = self.ui.as_mut() {
            ui.drop_map();
        }
        self.play.answers.clear();
        self.play.train_request = None;
        self.play.tween_request = false;
        self.play.skills_request = false;
        // The journal shows the old game's quests.
        self.reset_journal();
        // A save keeps no crouch: up at once, the HUD's eye with it, or
        // the screen would tell of what the load made it forget.
        self.sneaking = false;
        self.quest_markers = Default::default();
        self.forget_rest();
        // The furniture too: the player is not on the old game's chair.
        self.forget_furniture();
        // Nor does the view turn from the old game's seat to the new one's.
        (self.ride_heading, self.ride_eye) = (None, None);
        if self.crafting.take().is_some()
            && let Some(menu) = self.ui.as_mut().and_then(|u| u.crafting())
        {
            menu.close();
        }
        if let Some(l) = self.lockpicking.take() {
            if let (Some(voice), Some(audio)) = (l.tension, self.audio.as_mut()) {
                audio.out.stop(voice, 0.0);
            }
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                menu.close();
            }
            scene.remove_moving(crate::lockpicking::LOCK_DRAW_KEY);
            scene.remove_moving(crate::lockpicking::PICK_DRAW_KEY);
        }
        if let Some(ui) = self.ui.as_mut()
            && let Some(kind) = ui.open_item_menu()
            && let Some(m) = ui.item_menu(kind)
        {
            m.take_down();
        }
        if let Some(ai) = self.ai.as_mut() {
            // Out of the old runtime, before the new one comes.
            ai.drop_summons(self.scripts.as_mut().map(|s| &mut s.host));
            ai.forget_fights();
            // The spell art and hit shaders of the game left behind.
            ai.spell_fx.forget();
        }
        // The AI reads its cells again over the new runtime, each actor
        // resuming what it did; moved clutter and corpses take their
        // saved state as they come into the world.
        if self.ai.is_none() {
            // Nothing brings the summons back: their references go.
            saves::drop_summons_without_ai(&l.world, &mut l.runtime);
        }
        saves::apply_world(
            std::mem::take(&mut l.world),
            self.ai.as_mut(),
            Some(&mut self.rig.world),
        );
        // Who was in which trigger is the save's to say.
        self.rig.world.forget_occupants();
        // The music and sounds scripts asked for go with their game.
        if let Some(audio) = self.audio.as_mut() {
            audio.forget_game();
        }
        // A new game still starting, or its opening waiting for it, never
        // comes over the loaded one.
        self.play.opening_wanted = false;
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        sc.drop_boot();
        let old = sc
            .host
            .load_runtime(l.runtime, Some(l.info.game_days), same_space);
        // The game left behind is large (its record caches): it is
        // dropped on a worker, not in this frame.
        if let Some(old) = old {
            std::thread::spawn(move || drop(old));
        }
        // An arrest or a trespass under way belongs to the game left
        // behind.
        if let Some(rt) = sc.host.runtime_mut() {
            self.turn.save_loaded(rt);
        }
        // Nothing asked of the game left behind carries over.
        self.play.acts.clear();
        self.play.journey = None;
        self.play.auto_move = false;
        self.play.pause_asked = None;
        // The new runtime is told the sky's place again.
        self.weather_view.place = None;
        let hour = (l.info.game_days * 24.0).rem_euclid(24.0) as f32;
        self.clock.hour = hour;
        if let Some(sky) = self.sky.as_mut() {
            sky.clock.hour = hour;
        }
        let swap = t.elapsed();
        let lt = l.times;
        eprintln!(
            "load: {} ({:.1} KiB, {}): read {:.2?}, decode {:.2?}, restore {:.2?} (worker), swap {:.2?} (frame)",
            l.path.display(),
            lt.bytes as f64 / 1024.0,
            l.info.description,
            lt.read,
            lt.decode,
            lt.restore,
            swap
        );
        if !l.report.missing_plugins.is_empty() || l.report.dropped_forms > 0 {
            eprintln!(
                "load: plugins missing {:?}, {} form references dropped",
                l.report.missing_plugins, l.report.dropped_forms
            );
        }
        let r = &l.restore;
        if r.vm.stacks_dropped + r.vm.instances_dropped + r.refs_dropped > 0 {
            eprintln!(
                "load: {} stacks and {} script instances could not be restored, {} references dropped: {:?}",
                r.vm.stacks_dropped, r.vm.instances_dropped, r.refs_dropped, r.vm.notes
            );
        }
        if let Some(p) = l.player {
            self.place_player(p, scene);
            if covered {
                self.travel.stay_black(Instant::now());
            }
        }
    }

    /// Moves the player to a saved place, through a trip when it is in
    /// another space.
    fn place_player(&mut self, p: sky_save::PlayerState, scene: &mut dyn SceneSink) {
        use crate::doors::Destination;
        let dest = match p.space {
            sky_save::Space::Interior(cell) => Destination::Interior { cell },
            sky_save::Space::Exterior(world) => Destination::Exterior {
                world,
                at: Vec3::from(p.position),
            },
        };
        let rotation = [0.0, 0.0, std::f32::consts::FRAC_PI_2 - p.yaw];
        let travel = &mut self.travel;
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: Some(&mut self.rig.world),
        };
        let trip = travel.travel_to(dest, p.position, rotation, &mut sink, host, Instant::now());
        match trip {
            Trip::Arrived(a) => {
                self.saves.flow.load_trip_started();
                self.arrive(*a);
                self.camera.pitch = p.pitch;
            }
            Trip::Waiting => {
                self.saves.flow.load_trip_started();
                eprintln!("load: going to {:?}, fading out", p.space);
            }
            Trip::Nowhere => eprintln!("load: the saved space {:?} cannot be shown", p.space),
            // Loads wait for trips to end (`Flow`), so this is not expected.
            Trip::Busy => eprintln!("load: busy going through a door; the player stays"),
        }
    }
}
