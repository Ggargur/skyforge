//! Saving and loading: snapshots taken on the frame and written on a
//! worker, saves read on a worker and swapped in on a frame, and the one
//! method that lists everything a load resets.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::physics::{Mode, PhysicsSink};
use crate::saves::{self, Loaded};
use crate::sink::SceneSink;
use crate::travel::{SpaceKey, Trip};

/// A save captured while another was being written.
pub(super) struct PendingSave {
    pub(super) save: sky_save::SaveGame,
    pub(super) path: PathBuf,
    pub(super) snapshot: Duration,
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
            eprintln!("save: no {what}: the player is dead");
            return;
        }
        let check = self.saves.flow.check_save();
        if let saves::SaveCheck::Refuse(why) = check {
            eprintln!("save: no {what}: {why}");
            return;
        }
        let player = self.player_state();
        let t = Instant::now();
        let state = saves::world_state(self.ai.as_ref(), Some(&self.rig.world));
        let game_state = t.elapsed();
        let Some(sc) = self.scripts.as_mut() else {
            eprintln!("save: scripts are off; nothing to save");
            return;
        };
        let world = self.world.clone();
        let Some((save, snapshot)) = saves::capture(&mut sc.host, Some(player), state, what) else {
            eprintln!("save: the scripts are still starting");
            return;
        };
        let pending = PendingSave {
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

    fn write_save(&mut self, p: PendingSave, world: Arc<sky_world::World<'static>>) {
        self.saves.writing = Some(saves::spawn_write(p.save, world, p.path, p.snapshot));
        self.saves.flow.writing_started();
    }

    /// Starts loading the quicksave on a worker.
    pub(super) fn quickload(&mut self) {
        let path = saves::quicksave_path(&self.saves.dir);
        if !path.exists() {
            eprintln!("load: no quicksave at {}", path.display());
            return;
        }
        self.load_save(path);
    }

    /// After the player's death: its newest save (the quicksave or the
    /// autosave) loads; without one it stays dead.
    pub(super) fn load_last_save(&mut self) {
        let saves = [
            saves::quicksave_path(&self.saves.dir),
            saves::autosave_path(&self.saves.dir),
        ];
        match crate::player::newest_save(&saves) {
            Some(path) => {
                eprintln!("death: loading {}", path.display());
                self.load_save(path.to_path_buf());
            }
            None => eprintln!(
                "death: no save in {} to load; the player stays dead",
                self.saves.dir.display()
            ),
        }
    }

    /// Starts loading the save at `path` on a worker.
    fn load_save(&mut self, path: PathBuf) {
        if self.saves.flow.is_loading() {
            eprintln!("load: already loading");
            return;
        }
        let Some(sc) = self.scripts.as_ref() else {
            eprintln!("load: scripts are off; nothing to load into");
            return;
        };
        let (world, vfs) = (self.world.clone(), self.vfs.clone());
        if !self.saves.flow.start_load() {
            return;
        }
        let warm = sc.host.reference_ids();
        self.saves.loading = Some(saves::spawn_load(path, world, vfs, sc.log.clone(), warm));
    }

    /// Takes finished saves and loads from their workers.
    pub(super) fn poll_saves(&mut self, scene: &mut dyn SceneSink) {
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
                    eprintln!("save failed: {e}");
                    self.saves.writing = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    eprintln!("save failed: the writer thread died");
                    self.saves.writing = None;
                }
            }
            if self.saves.writing.is_none()
                && let Some(next) = self.saves.flow.writing_done()
            {
                let world = self.world.clone();
                self.write_save(next, world);
            }
        }
        let travelling = self.travel.is_waiting();
        if let Some(l) = self.saves.flow.ready(travelling) {
            self.apply_load(l, scene);
            return;
        }
        let Some(rx) = &self.saves.loading else {
            return;
        };
        let loaded = match rx.try_recv() {
            Ok(Ok(l)) => Some(l),
            Ok(Err(e)) => {
                eprintln!("load failed: {e}");
                None
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                eprintln!("load failed: the loader thread died");
                None
            }
        };
        self.saves.loading = None;
        let ok = loaded.is_some();
        match self.saves.flow.load_done(loaded, travelling) {
            Some(l) => self.apply_load(l, scene),
            None if ok => eprintln!("load: ready; swapping in when the door trip ends"),
            None => {}
        }
    }

    /// Swaps in a loaded save: the runtime, the clock and the player, and
    /// every system's state of the game left behind goes.
    fn apply_load(&mut self, mut l: Loaded, scene: &mut dyn SceneSink) {
        let t = Instant::now();
        // A save of another space: the cells shown now are left behind,
        // so they must not load into the restored game.
        let here = self.player_state().space;
        let same_space = l.player.is_none_or(|p| p.space == here);
        // Spaces prefetched or just left hold bodies picked for the game
        // left behind.
        self.travel.discard_staged();
        // The conversation, the arrows in the air and the player's block
        // and draw belong to the game left behind.
        self.end_talk(scene);
        self.talk_request = None;
        self.prepared_talk = None;
        self.acts.clear();
        self.turn.save_loading();
        // A release decided on the frame of the load is of the game left
        // behind: it must not pass days over, nor move, the loaded one.
        self.released = None;
        // So is the door it was about to go through (the jail's, the
        // release's): it would take the loaded game through it.
        self.teleport = None;
        // The blood and sprays of the game left behind go.
        self.hit_effects.clear();
        self.screen_blood.blood.clear();
        // So do its message boxes: one left up would hold the loaded
        // world still.
        if let Some(ui) = self.ui.as_mut() {
            ui.clear_messages();
        }
        // So do the item menus (the favourites are the runtime's).
        self.items = Default::default();
        self.item_activation = None;
        self.pickpocket_request = None;
        self.read_request = None;
        self.favorites_request = false;
        self.hotkey_requests.clear();
        self.close_book(scene);
        self.lock_activation = None;
        self.bench_activation = None;
        // The skills, training and tween menus show the old game's
        // numbers; a confirmation waiting is for its skills.
        self.progression.reset(self.ui.as_mut());
        self.answers.clear();
        self.train_request = None;
        self.tween_request = false;
        self.skills_request = false;
        self.forget_rest();
        // The furniture too: the player is not on the old game's chair.
        self.forget_furniture();
        if self.crafting.take().is_some()
            && let Some(menu) = self.ui.as_mut().and_then(|u| u.crafting())
        {
            menu.close();
        }
        if self.lockpicking.take().is_some() {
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
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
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
        self.acts.clear();
        self.auto_move = false;
        self.pause_asked = None;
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
