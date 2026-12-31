//! Picking locks in a running game: what activating a locked door or
//! container comes to, the lockpicking menu's frame, the lock and the
//! pick drawn before the eye, and what the runtime makes of a pick that
//! breaks or a lock that opens ([`sky_runtime::lockpicking`]).
//!
//! # Activating a lock
//!
//! The key opens it (the activation then goes on as for an unlocked
//! one); a lock that needs its key says `sImpossibleLock`; without
//! lockpicks, `sOutOfLockpicks`; else the menu opens with the sweet spot
//! somewhere in the pick's arc.
//!
//! # Picking
//!
//! The mouse (or the arrow keys) turns the pick while the lock rests; A
//! or D held turns the lock. A pick that breaks costs a lockpick; the
//! menu closes when none is left or a witness saw (the crime). An opened
//! lock closes the menu: a container then opens as if activated again,
//! a door stays shut but unlocked. TODO(unverified): that a picked door
//! does not open by itself.
//!
//! # The view
//!
//! The vanilla tension wrench (`HighPolyShiv`) and pick
//! (`HighPolyLockpick`, `Skyrim.esm` statics whose models are in
//! `Interface\Lockpicking`) are drawn a little before the eye, scaled
//! down, with a perspective of their own ([`VIEW_CLOSE_UP`]) and over the
//! world. The wrench's model is a whole lock: the plate, the core
//! (`LockPickLockTumble`) and the wrench. How they lie and move comes
//! from the models (the constants below, checked against the files by a
//! test):
//!
//! - the models' sequences are played: `Intro` of both as the view
//!   opens; the wrench's `Rotate` held where its core is as far round as
//!   the lock; the pick's `PickDamage` once as it starts to strain (its
//!   cycle is clamp: the last pose holds) and its `PickBreak` when it
//!   breaks;
//! - the pick's `Intro` ends with its handle upright over the keyhole,
//!   toward the player, in the space of the wrench's lock, whose core is
//!   put straight ahead;
//! - the core turns the handle of an upright pick to the right
//!   (`Rotate`), and the mouse to the right does the same.
//!
//! # Sounds
//!
//! The `UILockpicking...` sound descriptors of `Skyrim.esm`. Which moment
//! each is for is read from its editor ID (TODO(unverified));
//! `UILockpickingCylinderSqueakA` and `B` name no moment and are not
//! played.
//!
//! TODO(unverified): the original draws the view in a scene of its own.
//! Nothing found in the four models, or in `Skyrim.esm`'s records and game
//! settings by their editor IDs, says where its camera and lights are, so
//! the world's lights are used, and the INI's distance for the eye
//! ([`LOCK_EYE_UNITS`]). The lock's size on the screen is kept as it was,
//! TODO(unverified). Also unverified: that the pick turns about its node's
//! origin with the mouse; that the pick takes no input until `PickBreak`
//! has played.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::CloseUp;
use sky_runtime::Runtime;
use sky_runtime::lockpicking::{LOCKPICKING, LockAttempt, LockLevel, LockpickGame, PickStep};
use sky_ui::LockInfo;
use sky_world::World;

use crate::names::Names;

/// `HighPolyShiv` and `HighPolyLockpick` (`Skyrim.esm` statics).
pub const HIGH_POLY_SHIV: u32 = 0x000A_8489;
pub const HIGH_POLY_LOCKPICK: u32 = 0x000A_8484;
/// Their models when the records cannot be read.
pub const WRENCH_MODEL: &str = "meshes\\interface\\lockpicking\\lockpickshiv01.nif";
pub const PICK_MODEL: &str = "meshes\\interface\\lockpicking\\lockpick01.nif";
/// The ids the lock and the pick are drawn under (no reference's).
pub const LOCK_DRAW_KEY: u64 = 0xFFFF_FFF0_0000_0001;
pub const PICK_DRAW_KEY: u64 = 0xFFFF_FFF0_0000_0002;
/// How far before the eye the keyhole is, and the models' scale there.
pub const VIEW_DISTANCE: f32 = 12.0;
pub const VIEW_SCALE: f32 = 0.07;
/// How far from the eye the game stands the lock, in the models' units:
/// `fLockPositionYWide` -1300 in `[Interface]` (STEP, "Guide:Skyrim
/// INI/Interface", a list made for the 2011 game). TODO(unverified): that
/// it is in the models' units, that it holds for the Special Edition, and
/// that this is the one a wide screen takes.
pub const LOCK_EYE_UNITS: f32 = 1300.0;
/// The view's own projection: the lock is put [`VIEW_DISTANCE`] before
/// the eye and drawn as large as there, with the perspective of an eye
/// [`LOCK_EYE_UNITS`] away, so what of it reaches toward the eye (the
/// pick's handle, 130 units) is hardly larger than what does not.
pub const VIEW_CLOSE_UP: CloseUp = CloseUp {
    focus: VIEW_DISTANCE,
    from: LOCK_EYE_UNITS * VIEW_SCALE,
};
/// The lock's core in the wrench model's space, where its `Intro` leaves
/// it: `LockPickLockTumble` under `LockPickLock01`.
pub const CORE: Vec3 = Vec3::new(14.520_947, -16.009_783, 1.482_047);
/// Where the pick model's `Intro` leaves its `LockPick01` node, the pick's
/// pivot, in the same space.
pub const PICK_NODE: Vec3 = Vec3::new(14.520_95, -15.988_874, 7.362_07);
/// How long the sequences last, seconds: the wrench's `Intro` and
/// `Rotate`, the pick's `Intro`, `PickDamage` and `PickBreak`.
pub const WRENCH_INTRO_SECONDS: f32 = 4.0 / 3.0;
pub const ROTATE_SECONDS: f32 = 89.0 / 30.0;
pub const PICK_INTRO_SECONDS: f32 = 1.0;
pub const PICK_DAMAGE_SECONDS: f32 = 29.0 / 30.0;
pub const PICK_BREAK_SECONDS: f32 = 1.7;
/// Degrees `Rotate` has turned the core at 17 even steps of its length.
pub const ROTATE_CORE: [f32; 17] = [
    0.0, 1.01, 3.85, 8.27, 14.01, 20.79, 28.36, 36.49, 44.83, 53.16, 61.25, 68.82, 75.61, 81.34,
    85.76, 88.6, 89.61,
];

/// The time in `Rotate` at which the core is `degrees` round: at its start
/// or end past them.
pub fn rotate_seconds(degrees: f32) -> f32 {
    let step = ROTATE_SECONDS / (ROTATE_CORE.len() - 1) as f32;
    let Some(i) = ROTATE_CORE.iter().position(|a| *a >= degrees) else {
        return if degrees.is_nan() {
            0.0
        } else {
            ROTATE_SECONDS
        };
    };
    let Some(before) = i.checked_sub(1) else {
        return 0.0;
    };
    let (a, b) = (ROTATE_CORE[before], ROTATE_CORE[i]);
    (before as f32 + (degrees - a) / (b - a)) * step
}

/// Seconds the pick rests before its next movement is heard.
/// TODO(unverified).
pub const PICK_SOUND_REST: f32 = 0.2;

/// A sound of the view, to be played once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Enter,
    PickMovement,
    CylinderTurn,
    CylinderStop,
    PickBreak,
    Unlock,
}

impl Cue {
    /// Its `SNDR` in `Skyrim.esm`, `UILockpicking` and its own name.
    pub fn sound(self) -> u32 {
        match self {
            Cue::Enter => 0x000C_1910,
            Cue::PickMovement => 0x000C_1911,
            Cue::CylinderStop => 0x000C_1912,
            Cue::PickBreak => 0x000C_1916,
            Cue::Unlock => 0x000C_1917,
            Cue::CylinderTurn => 0x000C_1919,
        }
    }
}

/// `UILockpickingPickTensionLPM`: the loop while the pick strains.
pub const TENSION_SOUND: u32 = 0x000C_1918;

/// Degrees the pick turns per pixel of mouse movement, and per second
/// with an arrow key held.
pub const MOUSE_DEGREES: f32 = 0.25;
pub const ARROW_DEGREES: f32 = 90.0;

/// The texts lockpicking shows, from the game settings.
#[derive(Debug, Clone, PartialEq)]
pub struct LockTexts {
    /// `sImpossibleLock`.
    pub impossible: String,
    /// `sOutOfLockpicks`.
    pub out_of_picks: String,
    /// `sLockLevelName...`, Novice to Requires Key.
    pub levels: [String; 6],
}

const LEVELS: [LockLevel; 6] = [
    LockLevel::Novice,
    LockLevel::Apprentice,
    LockLevel::Adept,
    LockLevel::Expert,
    LockLevel::Master,
    LockLevel::RequiresKey,
];

impl Default for LockTexts {
    fn default() -> Self {
        LockTexts {
            impossible: "This lock cannot be picked. It requires a key to open.".into(),
            out_of_picks: "You are out of lockpicks.".into(),
            levels: LEVELS.map(|l| l.english().to_owned()),
        }
    }
}

impl LockTexts {
    /// The game settings' texts (English ones for any missing).
    pub fn read(world: &World<'_>, names: Option<&Names>) -> LockTexts {
        let mut t = LockTexts::default();
        let Some(names) = names else {
            return t;
        };
        let mut keys = vec!["sImpossibleLock", "sOutOfLockpicks"];
        keys.extend(LEVELS.map(LockLevel::setting));
        let found = names.setting_texts(world, &keys);
        let mut slots: Vec<&mut String> = vec![&mut t.impossible, &mut t.out_of_picks];
        slots.extend(t.levels.iter_mut());
        for (slot, text) in slots.into_iter().zip(found) {
            if let Some(text) = text.filter(|s| !s.is_empty()) {
                *slot = text;
            }
        }
        t
    }

    /// The name of `level`.
    pub fn level(&self, level: LockLevel) -> &str {
        let i = LEVELS.iter().position(|l| *l == level).unwrap_or(5);
        &self.levels[i]
    }
}

/// What activating a locked reference came to.
#[derive(Debug)]
pub enum Begin {
    /// It is not locked: activate it as usual.
    Unlocked,
    /// Its key opened it: activate it as usual.
    OpenedWithKey(GlobalFormId),
    /// It stays shut; the HUD says why.
    Refused(String),
    /// The lockpicking menu opens.
    Picking(Lockpicking),
}

/// One frame's input from the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LockInput {
    /// Mouse movement across, pixels.
    pub mouse_dx: f32,
    /// The arrow keys: −1, 0 or 1.
    pub arrows: f32,
    /// A or D held.
    pub turning: bool,
    /// Tab or Escape.
    pub exit: bool,
}

/// What a frame of picking came to.
#[derive(Debug, Clone, PartialEq)]
pub enum LockStep {
    /// Still picking.
    Picking,
    /// A pick broke; picking goes on with the next.
    Broke { picks_left: u32 },
    /// The lock opened: the menu closes; a container opens.
    Opened {
        key: Option<GlobalFormId>,
        crime: Option<(GlobalFormId, u32)>,
    },
    /// The menu closes without the lock open: the player left, ran out
    /// of picks (the HUD says so) or was seen breaking one.
    Left {
        message: Option<String>,
        crime: Option<(GlobalFormId, u32)>,
    },
}

/// A lock being picked.
#[derive(Debug, Clone)]
pub struct Lockpicking {
    pub target: GlobalFormId,
    pub game: LockpickGame,
    level: String,
    /// The view, none of it saved (a load closes the menu): seconds it has
    /// been up, seconds the pick has strained, the pick that just broke,
    /// and what the sounds need of the frames before.
    shown_for: f32,
    strain: Option<f32>,
    broken: Option<BrokenPick>,
    pick_rest: f32,
    core_rising: bool,
    cues: Vec<Cue>,
    /// The tension loop's voice, the session's to stop.
    pub tension: Option<sky_audio::VoiceId>,
}

/// A broken pick still being drawn: where the pick and the core were, and
/// the seconds since.
#[derive(Debug, Clone, Copy)]
struct BrokenPick {
    pick: f32,
    lock: f32,
    seconds: f32,
}

impl Lockpicking {
    /// The player activated the locked `target`; `rand` (two numbers in
    /// 0..1) places the sweet spot and a Locksmith pick.
    pub fn begin(
        rt: &mut Runtime,
        target: GlobalFormId,
        texts: &LockTexts,
        rand: [f32; 2],
    ) -> Begin {
        let level = rt.lock_level_of(target);
        let center =
            (rand[0].clamp(0.0, 1.0) * 2.0 - 1.0) * sky_runtime::lockpicking::PICK_HALF_ARC;
        match rt.begin_lockpick(target, center, rand[1]) {
            LockAttempt::Unlocked => Begin::Unlocked,
            LockAttempt::OpenedWithKey(k) => Begin::OpenedWithKey(k),
            LockAttempt::NeedsKey => Begin::Refused(texts.impossible.clone()),
            LockAttempt::NoLockpicks => Begin::Refused(texts.out_of_picks.clone()),
            LockAttempt::Pick(game) => Begin::Picking(Lockpicking::new(
                target,
                game,
                texts.level(level.unwrap_or(game.geometry.level)).to_owned(),
            )),
        }
    }

    fn new(target: GlobalFormId, game: LockpickGame, level: String) -> Lockpicking {
        Lockpicking {
            target,
            game,
            level,
            shown_for: 0.0,
            strain: None,
            broken: None,
            pick_rest: PICK_SOUND_REST,
            core_rising: false,
            cues: vec![Cue::Enter],
            tension: None,
        }
    }

    /// The sounds since the last take.
    pub fn take_cues(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.cues)
    }

    /// Whether the pick strains: the tension loop plays.
    pub fn straining(&self) -> bool {
        self.strain.is_some()
    }

    /// The sequences the wrench's and the pick's models are held in, and
    /// the seconds into them.
    pub fn poses(&self) -> [(&'static str, f32); 2] {
        // A breaking pick is shown with the lock as it broke.
        let lock = self.broken.map_or(self.game.lock, |b| b.lock);
        let wrench = if self.shown_for < WRENCH_INTRO_SECONDS && lock <= 0.0 {
            ("Intro", self.shown_for)
        } else {
            ("Rotate", rotate_seconds(lock))
        };
        let pick = if let Some(b) = self.broken {
            ("PickBreak", b.seconds)
        } else if let Some(t) = self.strain {
            ("PickDamage", t)
        } else {
            ("Intro", self.shown_for.min(PICK_INTRO_SECONDS))
        };
        [wrench, pick]
    }

    /// What the menu's bar shows.
    pub fn info(&self, rt: &Runtime) -> LockInfo {
        let me = rt.player();
        LockInfo {
            skill: rt
                .actor_value(me, LOCKPICKING)
                .map_or(15, |v| v.clamp(0.0, 100.0) as u32),
            percent: rt.skill_progress(LOCKPICKING) * 100.0,
            level: self.level.clone(),
            picks_left: rt.item_count(me, rt.lockpick_form()),
        }
    }

    /// `dt` seconds of `input`; `witnesses` are asked only when a pick
    /// breaks or the lock opens.
    pub fn step(
        &mut self,
        rt: &mut Runtime,
        input: LockInput,
        dt: f32,
        texts: &LockTexts,
        witnesses: &dyn Fn(&Runtime) -> Vec<GlobalFormId>,
    ) -> LockStep {
        if input.exit {
            rt.set_lockpick_health(self.game.health);
            return LockStep::Left {
                message: None,
                crime: None,
            };
        }
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let turn = input.mouse_dx * MOUSE_DEGREES + input.arrows * ARROW_DEGREES * dt;
        let step = self.advance(dt, turn, input.turning);
        rt.set_lockpick_health(self.game.health);
        match step {
            PickStep::Resting | PickStep::Turning | PickStep::Straining => LockStep::Picking,
            PickStep::Broke => {
                let seen = witnesses(rt);
                let b = rt.lockpick_broke(self.target, &seen);
                if b.picks_left == 0 {
                    LockStep::Left {
                        message: Some(texts.out_of_picks.clone()),
                        crime: b.crime,
                    }
                } else if b.crime.is_some() {
                    LockStep::Left {
                        message: None,
                        crime: b.crime,
                    }
                } else {
                    LockStep::Broke {
                        picks_left: b.picks_left,
                    }
                }
            }
            PickStep::Opened => {
                let seen = witnesses(rt);
                let p = rt.lockpick_succeeded(self.target, &seen);
                LockStep::Opened {
                    key: p.key,
                    crime: p.crime,
                }
            }
        }
    }

    /// The game and the view `dt` seconds on: the pick turned by `turn`
    /// degrees, the lock turned or let go. A pick breaking is shown
    /// first; the next takes no input till then.
    fn advance(&mut self, dt: f32, mut turn: f32, mut turning: bool) -> PickStep {
        self.shown_for = (self.shown_for + dt).min(1.0e3);
        if let Some(b) = &mut self.broken {
            b.seconds += dt;
            if b.seconds < PICK_BREAK_SECONDS {
                (turn, turning) = (0.0, false);
            } else {
                self.broken = None;
            }
        }
        let pick = self.game.pick;
        self.game.move_pick(turn);
        let (moved, lock) = (self.game.pick, self.game.lock);
        if moved != pick {
            if self.pick_rest >= PICK_SOUND_REST {
                self.cues.push(Cue::PickMovement);
            }
            self.pick_rest = 0.0;
        } else {
            self.pick_rest = (self.pick_rest + dt).min(PICK_SOUND_REST);
        }
        let step = self.game.step(dt, turning);
        let rising = self.game.lock > lock;
        if rising && !self.core_rising {
            self.cues.push(Cue::CylinderTurn);
        }
        self.core_rising = rising;
        if step == PickStep::Straining {
            if self.strain.is_none() {
                self.cues.push(Cue::CylinderStop);
            }
            // Played once, then its last pose held.
            self.strain = Some(
                self.strain
                    .map_or(0.0, |t| (t + dt).min(PICK_DAMAGE_SECONDS)),
            );
        } else {
            self.strain = None;
        }
        match step {
            PickStep::Broke => {
                self.cues.push(Cue::PickBreak);
                self.broken = Some(BrokenPick {
                    pick: moved,
                    lock,
                    seconds: 0.0,
                });
            }
            PickStep::Opened => self.cues.push(Cue::Unlock),
            _ => {}
        }
        step
    }

    /// Where the lock and the pick are drawn for an eye at `eye` looking
    /// along `forward` (see the module docs).
    pub fn transforms(&self, eye: Vec3, forward: Vec3) -> (Mat4, Mat4) {
        let f = forward.try_normalize().unwrap_or(Vec3::X);
        let right = f.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::Y);
        let up = right.cross(f);
        // The lock's space: X right, Y into the lock, Z up.
        let basis = Mat4::from_cols(
            right.extend(0.0),
            f.extend(0.0),
            up.extend(0.0),
            glam::Vec4::W,
        );
        let place = Mat4::from_translation(eye + f * VIEW_DISTANCE)
            * basis
            * Mat4::from_scale(Vec3::splat(VIEW_SCALE));
        // The models' space, its core at the keyhole's place.
        let core = Mat4::from_translation(-CORE);
        // A positive angle turns clockwise as the player sees it: about
        // the axis that points away from it. The core carries the pick,
        // which turns about its own pivot.
        let pivot = PICK_NODE - CORE;
        let (angle, lock) = self
            .broken
            .map_or((self.game.pick, self.game.lock), |b| (b.pick, b.lock));
        let pick = place
            * Mat4::from_rotation_y(lock.to_radians())
            * Mat4::from_translation(pivot)
            * Mat4::from_rotation_y(angle.to_radians())
            * Mat4::from_translation(-pivot)
            * core;
        (place * core, pick)
    }
}

/// The wrench's and the pick's models: their statics' in the load order,
/// else the vanilla paths.
pub fn models(world: &World<'_>) -> (String, String) {
    let model = |local: u32, fallback: &str| {
        world
            .world_model_of(GlobalFormId::new(0, local))
            .unwrap_or_else(|| fallback.to_owned())
    };
    (
        model(HIGH_POLY_SHIV, WRENCH_MODEL),
        model(HIGH_POLY_LOCKPICK, PICK_MODEL),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_runtime::lockpicking::{LockGeometry, LockpickSettings};

    fn session(pick: f32, lock: f32) -> Lockpicking {
        let g = LockGeometry::new(&LockpickSettings::default(), LockLevel::Novice, 15.0, 1.0)
            .expect("pickable");
        let mut game = LockpickGame::new(g, 0.0, pick, 1.0, false);
        game.lock = lock;
        Lockpicking::new(GlobalFormId::new(0, 1), game, "Novice".into())
    }

    #[test]
    fn the_core_is_ahead_of_the_eye_and_the_pick_turns_about_its_pivot() {
        let eye = Vec3::new(100.0, 200.0, 50.0);
        let forward = Vec3::new(0.0, 1.0, 0.0);
        let (lock, pick) = session(0.0, 0.0).transforms(eye, forward);
        let core = lock.transform_point3(CORE);
        assert!(core.abs_diff_eq(eye + forward * VIEW_DISTANCE, 1e-4));
        // The models' X is right, Y into the lock, Z up.
        let axis = |v| pick.transform_vector3(v).normalize();
        assert!(axis(Vec3::X).abs_diff_eq(Vec3::X, 1e-5));
        assert!(axis(Vec3::Z).abs_diff_eq(Vec3::Z, 1e-5));
        let at = core + (PICK_NODE - CORE) * VIEW_SCALE;
        let above = PICK_NODE + Vec3::Z * 100.0;
        for angle in [-90.0, 0.0, 45.0] {
            let (_, pick) = session(angle, 0.0).transforms(eye, forward);
            let p = pick.transform_point3(PICK_NODE);
            assert!(p.abs_diff_eq(at, 1e-3), "{angle}: {p} {at}");
        }
        let (_, turned) = session(45.0, 0.0).transforms(eye, forward);
        assert!((turned.transform_point3(above) - at).x > 1.0);
        // The core turning carries the pick about the core, the same way.
        let (_, carried) = session(0.0, 90.0).transforms(eye, forward);
        let moved = carried.transform_point3(PICK_NODE) - core;
        let pivot = PICK_NODE - CORE;
        let expect = Vec3::new(pivot.z, pivot.y, -pivot.x) * VIEW_SCALE;
        assert!(moved.abs_diff_eq(expect, 1e-3), "{moved}");
    }

    #[test]
    fn the_rotate_time_follows_the_core() {
        assert_eq!(rotate_seconds(0.0), 0.0);
        assert!((rotate_seconds(44.83) - ROTATE_SECONDS / 2.0).abs() < 1e-3);
        assert_eq!(rotate_seconds(90.0), ROTATE_SECONDS);
        assert_eq!(rotate_seconds(f32::INFINITY), ROTATE_SECONDS);
        assert_eq!(rotate_seconds(-5.0), 0.0);
        assert_eq!(rotate_seconds(f32::NAN), 0.0);
    }

    #[test]
    fn the_view_opens_strains_and_breaks_with_the_models_sequences() {
        let mut l = session(90.0, 0.0);
        // The next pick goes in upright.
        l.game.start = 0.0;
        assert_eq!(l.take_cues(), [Cue::Enter]);
        assert_eq!(l.poses(), [("Intro", 0.0), ("Intro", 0.0)]);
        for _ in 0..8 {
            l.advance(0.25, 0.0, false);
        }
        assert_eq!(l.poses(), [("Rotate", 0.0), ("Intro", 1.0)]);
        // Far from the sweet spot: the pick strains at once, then breaks.
        assert_eq!(l.advance(0.1, 0.0, true), PickStep::Straining);
        assert_eq!(l.poses()[1], ("PickDamage", 0.0));
        assert!(l.straining());
        assert_eq!(l.take_cues(), [Cue::CylinderStop]);
        while l.advance(0.1, 0.0, true) != PickStep::Broke {}
        assert_eq!(l.poses()[1], ("PickBreak", 0.0));
        assert!(!l.straining());
        assert_eq!(l.take_cues(), [Cue::PickBreak]);
        // The broken pick stays where it broke; the next waits.
        assert_eq!(l.game.pick, 0.0);
        let (_, pick) = l.transforms(Vec3::ZERO, Vec3::Y);
        let (_, at_break) = session(90.0, 0.0).transforms(Vec3::ZERO, Vec3::Y);
        assert!(pick.abs_diff_eq(at_break, 1e-5));
        assert_eq!(l.advance(1.0, -30.0, true), PickStep::Resting);
        assert_eq!(l.game.pick, 0.0);
        assert!(l.take_cues().is_empty());
        l.advance(1.0, -30.0, false);
        assert_eq!(l.poses()[1], ("Intro", 1.0));
        assert_eq!(l.game.pick, -30.0);
        assert_eq!(l.take_cues(), [Cue::PickMovement]);
    }

    #[test]
    fn a_long_strain_holds_the_last_pose_of_pick_damage() {
        let mut l = session(90.0, 0.0);
        l.game.health = 1.0e6;
        for _ in 0..40 {
            l.advance(0.1, 0.0, true);
        }
        assert_eq!(l.poses()[1], ("PickDamage", PICK_DAMAGE_SECONDS));
        // Let go and strain again: from the start.
        l.advance(0.1, 0.0, false);
        l.advance(0.1, 0.0, true);
        assert_eq!(l.poses()[1], ("PickDamage", 0.0));
    }

    #[test]
    fn the_wrench_stays_where_the_pick_broke() {
        let mut l = session(90.0, 0.0);
        l.shown_for = 2.0;
        while l.advance(0.1, 0.0, true) != PickStep::Broke {}
        let at = l.broken.expect("breaking").lock;
        l.game.lock = at + 30.0;
        assert_eq!(l.poses()[0], ("Rotate", rotate_seconds(at)));
    }

    #[test]
    fn the_lock_is_seen_from_where_the_game_stands_it() {
        let cam = sky_render::FlyCamera {
            fov_y: sky_render::COMPOSED_FOV_Y,
            ..Default::default()
        };
        let f = cam.forward();
        let seen = VIEW_CLOSE_UP.camera(&cam);
        let clip = |c: &sky_render::FlyCamera, p| c.view_projection(1.6).project_point3(p);
        // The size at the keyhole stays as before.
        let right = cam.right();
        let p = cam.position + f * VIEW_DISTANCE + (right + Vec3::Z) * 2.0;
        assert!(
            clip(&cam, p)
                .truncate()
                .abs_diff_eq(clip(&seen, p).truncate(), 1e-4)
        );
        // The pick's handle reaches 130 units of the model toward the eye:
        // its scale against the core's, little more than 1.
        let toward = 130.0 * VIEW_SCALE;
        let scale = |d: f32| {
            let at = cam.position + f * d + right;
            clip(&seen, at).x.abs()
        };
        let against = scale(VIEW_DISTANCE - toward) / scale(VIEW_DISTANCE);
        assert!((1.0..1.15).contains(&against), "{against}");
    }

    #[test]
    fn turning_the_lock_and_opening_it_are_heard_once() {
        let mut l = session(0.0, 0.0);
        l.take_cues();
        assert_eq!(l.advance(0.1, 0.0, true), PickStep::Turning);
        assert_eq!(l.advance(0.1, 0.0, true), PickStep::Turning);
        assert_eq!(l.take_cues(), [Cue::CylinderTurn]);
        assert_eq!(l.poses()[0], ("Rotate", rotate_seconds(36.0)));
        while l.advance(0.1, 0.0, true) != PickStep::Opened {}
        assert_eq!(l.take_cues(), [Cue::Unlock]);
    }

    #[test]
    fn texts_default_to_the_vanilla_english() {
        let t = LockTexts::default();
        assert_eq!(t.level(LockLevel::Adept), "Adept");
        assert_eq!(t.level(LockLevel::RequiresKey), "Requires Key");
    }
}
