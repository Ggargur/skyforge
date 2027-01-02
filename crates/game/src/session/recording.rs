//! What the session gives the playtest recorder ([`crate::recorder`]): the
//! frames, what changed in them, the base saves, and the report the key and
//! the console's `report` ask for. It reads what the session knows; a base
//! save does to the game only what taking any save does.

use std::path::Path;
use std::time::Instant;

use sky_runtime::Runtime;

use super::Session;
use crate::audio::AudioOut;
use crate::keys::Held;
use crate::recorder::{self, Frame, Recorder};
use crate::saves::{self, Shutter};
use crate::travel::SpaceKey;

/// The recorder and what it saw last, to tell what changed.
pub(super) struct Recording {
    recorder: Recorder,
    /// The viewer's flags, for `options.txt`.
    args: String,
    /// The last row of [`crate::frame_parts`] taken.
    parts: u64,
    place: Option<(SpaceKey, (i32, i32))>,
    menu: &'static str,
    dead: bool,
    /// The report waiting for its picture.
    picture: Option<Shutter>,
}

impl Recording {
    pub(super) fn new(args: String) -> Recording {
        Recording {
            recorder: Recorder::new(String::new()),
            args,
            parts: crate::frame_parts::latest().map_or(0, |p| p.0),
            place: None,
            menu: "none",
            dead: false,
            picture: None,
        }
    }
}

/// Whether the player has just come to `space`, seen last at `before`.
fn arrived(before: Option<(SpaceKey, (i32, i32))>, space: SpaceKey) -> bool {
    before.is_none_or(|p| p.0 != space)
}

impl Recording {
    /// A line for the trace, where the session is lent out in parts.
    pub(super) fn note(&mut self, line: String) {
        self.recorder.event(line);
    }
}

impl<A: AudioOut> Session<A> {
    /// Puts a line in the recording's trace.
    pub(super) fn note(&mut self, line: impl FnOnce(&Session<A>) -> String) {
        if self.recording.is_some() {
            let line = line(self);
            if let Some(r) = self.recording.as_mut() {
                r.recorder.event(line);
            }
        }
    }

    /// A console line run other than by the keys: for the trace, and for
    /// a replay.
    pub(super) fn record_console(&mut self, line: &str) {
        if let Some(r) = self.recording.as_mut() {
            r.recorder.event(format!("console {line}"));
            r.recorder.console(line);
        }
    }

    /// A load: the play so far was another game's.
    pub(super) fn restart_recording(&mut self) {
        if let Some(r) = self.recording.as_mut() {
            // Deaths are what players report.
            if r.dead {
                r.recorder.keep_death();
            }
            r.recorder.restart();
            (r.place, r.menu, r.dead) = (None, "none", false);
        }
    }

    /// The frame just ticked; `waiting` as it was when its input came.
    pub(super) fn record(
        &mut self,
        dt: f32,
        input: &super::Input,
        (hidden, waiting): (bool, bool),
    ) {
        if self.recording.is_none() {
            return;
        }
        let stages = self.runtime_mut().map(Runtime::take_stages_set);
        for (quest, stage) in stages.unwrap_or_default() {
            self.note(|s| {
                let name = s.world.edid_of(quest).unwrap_or_default();
                format!("stage {name} {stage}")
            });
        }
        let space = self.travel.current();
        let at = self.camera.position;
        let grid = match space {
            SpaceKey::Interior(_) => (0, 0),
            SpaceKey::Exterior(_) => sky_world::grid_of(at.x, at.y),
        };
        let (menu, dead) = (self.open_menu(), self.turn.is_dead());
        let Some(r) = self.recording.as_mut() else {
            return;
        };
        // Outside, the grid changes in a run or a fight, where a base save
        // would be a hitch: only another space is an arrival.
        let arrived = arrived(r.place, space);
        let moved = r.place.replace((space, grid)) != Some((space, grid));
        let menu_was = std::mem::replace(&mut r.menu, menu);
        let died = dead && !r.dead;
        r.dead = dead;
        if moved {
            self.note(|s| format!("cell {}", s.place_in_words()));
        }
        if menu != menu_was {
            self.note(|_| format!("menu {menu}"));
        }
        if died {
            self.note(|_| "died".into());
        }
        let Some(r) = self.recording.as_mut() else {
            return;
        };
        if let Some((filed, parts)) = crate::frame_parts::latest()
            && filed != r.parts
        {
            r.parts = filed;
            r.recorder.parts_of_last(parts);
        }
        r.recorder.push(Frame {
            dt,
            hidden,
            waiting,
            input: input.clone(),
            console: Vec::new(),
            view: [at.x, at.y, at.z, self.camera.yaw, self.camera.pitch],
            parts: None,
        });
        // An arrival hitches already: a base goes unnoticed there.
        if r.recorder.wants_base(arrived) {
            // One after the first also waits out a fight.
            let first = !r.recorder.has_base();
            let fighting = !first && !arrived && self.in_fight();
            match self.recording.as_mut() {
                Some(r) if fighting => r.recorder.base_later(),
                _ => self.record_base(),
            }
        }
    }

    /// Whether somebody fights the player.
    fn in_fight(&self) -> bool {
        let (ai, rt) = (self.ai.as_ref(), self.runtime());
        ai.zip(rt).is_some_and(|(ai, rt)| ai.in_combat(rt))
    }

    /// A loading screen, or a trip under way, has the player waiting: how
    /// long differs from run to run.
    pub fn waiting(&self) -> bool {
        self.loading.up || self.covered || self.travel.is_waiting()
    }

    /// The cell the player is in, by its editor id, and the grid outside.
    fn place_in_words(&self) -> String {
        let edid = |id| self.world.edid_of(id).unwrap_or_default();
        match self.travel.current() {
            SpaceKey::Interior(cell) => edid(cell),
            SpaceKey::Exterior(ws) => {
                let at = self.camera.position;
                let (x, y) = sky_world::grid_of(at.x, at.y);
                let cell = self.world.exterior_id(ws, x, y).map(edid);
                format!("{} {x} {y} {}", edid(ws), cell.unwrap_or_default())
            }
        }
    }

    /// Whether a save taken now would hold the game as it is played on: no
    /// menu, talk, trip or load is under way, and saving is allowed.
    fn base_allowed(&self) -> bool {
        !self.turn.is_dead()
            && self.player_controls().saving
            && !self.travel.is_waiting()
            && self.play.teleport.is_none()
            && !self.saves.flow.is_loading()
            && self.menu_load.is_none()
            && !self.covered
            && !self.loading.up
            && !self.holds_an_unsaved_pose()
            && self.talk.is_none()
            // A save ends a free line first; this one must change nothing.
            && self.scripted.iter().all(|s| s.free.is_none())
            && self.open_menu() == "none"
    }

    /// Takes a base save, if one may be taken now: the snapshot on this
    /// frame, the encoding on a thread. No picture, message or file.
    fn record_base(&mut self) {
        let started = Instant::now();
        let mut taken = None;
        if self.base_allowed() {
            let player = self.player_state();
            let state = saves::world_state(self.ai.as_ref(), Some(&self.rig.world));
            let nav = self.ai.as_ref().map(|a| &a.driver.nav);
            let feet = |id| crate::live::ragdoll_feet(&self.rig.world, nav, id);
            if let Some(sc) = self.scripts.as_mut() {
                taken = saves::capture(&mut sc.host, Some(player), state, "recorder", &feet);
            }
        }
        let third = u8::from(self.view.third_person);
        let mut view = format!(
            "third_person {third}\nzoom {}\nwalk {}\nauto_move {}\nsneak {}\ntorch {}\ncursor {} {}",
            self.view.zoom,
            u8::from(self.walk_toggle),
            u8::from(self.play.auto_move),
            u8::from(self.sneaking),
            u8::from(self.torch),
            self.cursor.0,
            self.cursor.1,
        );
        // What no save holds, and the keys the game has down.
        for (word, on) in [
            ("tgm", self.play.god),
            ("tcl", self.play.noclip),
            ("tfc", self.play.free_camera.is_some()),
        ] {
            if on {
                view.push_str(&format!("\n{word}"));
            }
        }
        for held in self.binds.held() {
            view.push_str(&match held {
                Held::Key(code) => format!("\nheld K {code}"),
                Held::Mouse(code) => format!("\nheld B {code}"),
            });
        }
        let played = self.saves.played as u64;
        let world = self.world.clone();
        let Some(r) = self.recording.as_mut() else {
            return;
        };
        let Some((mut save, _)) = taken else {
            return r.recorder.base_later();
        };
        save.info.play_seconds = played;
        r.recorder
            .base(&view, move || sky_save::write(&save, world.load_order()));
        crate::frame_parts::note("base save", started.elapsed(), 0);
        eprintln!(
            "recorder: base save, {:.2?} on the frame",
            started.elapsed()
        );
    }

    /// Writes a report of the last minutes, with the player's `words`, into
    /// a folder beside the saves' folder, and says its name.
    pub fn report(&mut self, words: &str) -> Result<String, String> {
        if self.recording.is_none() {
            self.notify("No report: recording is off");
            return Err("recording is off".into());
        }
        self.note(|s| format!("report made in {}", s.place_in_words()));
        let mut options = format!("skyforge {}\n", env!("CARGO_PKG_VERSION"));
        options.push_str(&format!("difficulty {:?}\n", self.difficulty));
        options.push_str(&self.settings.listing());
        for p in self.world.load_order().plugins() {
            options.push_str(&format!("plugin {}\n", p.name));
        }
        let saves = &self.saves.dir;
        let dir = saves.parent().unwrap_or(Path::new("")).join("reports");
        let made = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        let Some(r) = self.recording.as_mut() else {
            return Err("recording is off".into());
        };
        r.recorder.options = format!("{}\n{options}", r.args);
        let (shutter, picture) = Shutter::pair();
        r.picture = Some(shutter);
        let name = r.recorder.report(dir, &made.to_string(), words, picture);
        self.notify(&format!("Writing report {name}"));
        Ok(name)
    }

    /// Where the picture of a report just asked for goes.
    pub(super) fn take_report_picture(&mut self) -> Option<Shutter> {
        self.recording.as_mut()?.picture.take()
    }

    /// Waits for the reports being written, before the program ends.
    pub(super) fn finish_reports(&mut self) {
        if let Some(r) = self.recording.as_mut() {
            r.picture = None;
            r.recorder.finish();
        }
    }

    /// The report key, at the frame it goes down: it works whatever has the
    /// keys.
    pub(super) fn report_key(&mut self, input: &super::Input) {
        if input
            .keys
            .iter()
            .any(|k| k.code == recorder::REPORT_KEY && k.pressed && !k.repeat)
        {
            let _ = self.report("");
        }
    }
}

#[cfg(test)]
mod tests {
    use sky_loadorder::GlobalFormId;

    use super::*;

    #[test]
    fn only_another_space_is_an_arrival_and_not_a_grid_crossed_outside() {
        let world = SpaceKey::Exterior(GlobalFormId(0x3C));
        let inn = SpaceKey::Interior(GlobalFormId(1));
        assert!(arrived(None, world));
        assert!(!arrived(Some((world, (0, 0))), world));
        assert!(arrived(Some((world, (0, 0))), inn));
    }
}
