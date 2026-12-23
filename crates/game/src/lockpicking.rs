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
//! The vanilla lock and pick (`HighPolyLock` and `HighPolyLockpick`,
//! `Skyrim.esm` statics whose models are in `Interface\Lockpicking`) are
//! drawn a little before the eye, scaled down, the lock's face to the
//! player. How they lie comes from the models themselves (the constants
//! below, checked against the files by a test):
//!
//! - the lock's root node turns it half round about Y, the line into the
//!   lock: the keyhole's round part is up and the hinge is on the left.
//!   The tension wrench's model (`HighPolyShiv`, a whole lock with it)
//!   has the same turn on its lock node;
//! - the pick's `Intro` animation ends with its handle upright over the
//!   keyhole, toward the player, in the space of the wrench's lock, whose
//!   core is where the lock model has its origin;
//! - the core turns the handle of an upright pick to the right (the
//!   wrench model's `Rotate`), and the mouse to the right does the same.
//!
//! TODO(unverified): the original draws them in a scene of their own
//! (camera and light its own); that the pick turns about its node's
//! origin with the mouse; and the lock's core and the tension wrench are
//! not drawn turning: one model is one instance here.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::lockpicking::{LOCKPICKING, LockAttempt, LockLevel, LockpickGame, PickStep};
use sky_ui::LockInfo;
use sky_world::World;

use crate::names::Names;

/// `HighPolyLock` and `HighPolyLockpick` (`Skyrim.esm` statics).
pub const HIGH_POLY_LOCK: u32 = 0x000A_848B;
pub const HIGH_POLY_LOCKPICK: u32 = 0x000A_8484;
/// Their models when the records cannot be read.
pub const LOCK_MODEL: &str = "meshes\\interface\\lockpicking\\lockpicklock01.nif";
pub const PICK_MODEL: &str = "meshes\\interface\\lockpicking\\lockpick01.nif";
/// The ids the lock and the pick are drawn under (no reference's).
pub const LOCK_DRAW_KEY: u64 = 0xFFFF_FFF0_0000_0001;
pub const PICK_DRAW_KEY: u64 = 0xFFFF_FFF0_0000_0002;
/// How far before the eye the keyhole is, and the models' scale there.
pub const VIEW_DISTANCE: f32 = 12.0;
pub const VIEW_SCALE: f32 = 0.07;
/// The lock model's root rotation, which drawing a model leaves out:
/// half a turn about Y.
pub const LOCK_ROOT_TURN: f32 = std::f32::consts::PI;
/// The lock's core (the lock model's origin) in the wrench model's space,
/// where its `Intro` leaves it: `LockPickLockTumble` under
/// `LockPickLock01`.
pub const CORE: Vec3 = Vec3::new(14.520_947, -16.009_783, 1.482_047);
/// Where the pick model's `Intro` leaves its `LockPick01` node, the pick's
/// pivot, turned -90° about X.
pub const PICK_NODE: Vec3 = Vec3::new(14.520_95, -15.988_874, 7.362_07);
pub const PICK_NODE_TURN: f32 = -std::f32::consts::FRAC_PI_2;
/// And `LockPickBody`, which holds the whole pick, under it: turned 45°
/// about X.
pub const PICK_BODY: Vec3 = Vec3::new(0.0, -27.606_285, -27.592_474);
pub const PICK_BODY_TURN: f32 = std::f32::consts::FRAC_PI_4;
/// `LockPickBody` as the file stores it (the start of `Intro`): the pick's
/// shapes are drawn there unless moved. Columns of its rotation, then its
/// place.
pub const PICK_BODY_REST: [[f32; 3]; 4] = [
    [0.944_765_27, -0.316_552_88, -0.084_928_825],
    [0.296_526_73, 0.935_950_3, -0.189_918_58],
    [0.139_608_44, 0.154_244_81, 0.978_119_7],
    [-11.799_063, -73.350_28, 91.274_47],
];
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
            LockAttempt::Pick(game) => Begin::Picking(Lockpicking {
                target,
                game,
                level: texts.level(level.unwrap_or(game.geometry.level)).to_owned(),
            }),
        }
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
        self.game.move_pick(turn);
        let step = self.game.step(dt, input.turning);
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
        let lock = place * Mat4::from_rotation_y(LOCK_ROOT_TURN);
        // A positive angle turns clockwise as the player sees it: about
        // the axis that points away from it. The core carries the pick,
        // which turns about its own pivot.
        let pivot = PICK_NODE - CORE;
        let pick = place
            * Mat4::from_rotation_y(self.game.lock.to_radians())
            * Mat4::from_translation(pivot)
            * Mat4::from_rotation_y(self.game.pick.to_radians())
            * Mat4::from_translation(-pivot)
            * pick_pose();
        (lock, pick)
    }
}

/// From the pick model as drawn to the lock's space, the pick upright.
fn pick_pose() -> Mat4 {
    let [x, y, z, at] = PICK_BODY_REST.map(Vec3::from);
    let rest = Mat4::from_cols(
        x.extend(0.0),
        y.extend(0.0),
        z.extend(0.0),
        at.extend(1.0),
    );
    Mat4::from_translation(PICK_NODE - CORE)
        * Mat4::from_rotation_x(PICK_NODE_TURN)
        * Mat4::from_translation(PICK_BODY)
        * Mat4::from_rotation_x(PICK_BODY_TURN)
        * rest.inverse()
}

/// The lock's and the pick's models: their statics' in the load order,
/// else the vanilla paths.
pub fn models(world: &World<'_>) -> (String, String) {
    let model = |local: u32, fallback: &str| {
        world
            .world_model_of(GlobalFormId::new(0, local))
            .unwrap_or_else(|| fallback.to_owned())
    };
    (
        model(HIGH_POLY_LOCK, LOCK_MODEL),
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
        Lockpicking {
            target: GlobalFormId::new(0, 1),
            game,
            level: "Novice".into(),
        }
    }

    /// The pick's tip and a point up its handle, in its model as drawn
    /// (vertices of `LockPick01:1` and `LockPickBody:1`, posed back).
    fn pick_point(in_lock: Vec3) -> Vec3 {
        pick_pose().inverse().transform_point3(in_lock)
    }

    #[test]
    fn the_lock_faces_the_eye_and_the_pick_turns_about_its_pivot() {
        let eye = Vec3::new(100.0, 200.0, 50.0);
        let forward = Vec3::new(0.0, 1.0, 0.0);
        let (lock, pick) = session(0.0, 0.0).transforms(eye, forward);
        // The lock model's origin (the core) is straight ahead.
        let core = lock.transform_point3(Vec3::ZERO);
        assert!(core.abs_diff_eq(eye + forward * VIEW_DISTANCE, 1e-4));
        // The lock model is half a turn about the view: its own X is left
        // and its own Z down, its face still to the eye.
        let axis = |v| lock.transform_vector3(v).normalize();
        assert!(axis(Vec3::X).abs_diff_eq(-Vec3::X, 1e-5));
        assert!(axis(Vec3::Z).abs_diff_eq(-Vec3::Z, 1e-5));
        assert!(axis(Vec3::Y).abs_diff_eq(Vec3::Y, 1e-5));
        // The pivot stays put however the pick turns.
        let pivot = PICK_NODE - CORE;
        let at = core + pivot * VIEW_SCALE;
        for angle in [-90.0, 0.0, 45.0] {
            let (_, pick) = session(angle, 0.0).transforms(eye, forward);
            let p = pick.transform_point3(pick_point(pivot));
            assert!(p.abs_diff_eq(at, 1e-3), "{angle}: {p} {at}");
        }
        // Turned right, a point above the pivot moves right (clockwise).
        let above = pick_point(pivot + Vec3::Z * 100.0);
        assert!((pick.transform_point3(above) - at).x.abs() < 1e-3);
        let (_, turned) = session(45.0, 0.0).transforms(eye, forward);
        assert!((turned.transform_point3(above) - at).x > 1.0);
        // The core turning carries the pick about the core, the same way.
        let (_, carried) = session(0.0, 90.0).transforms(eye, forward);
        let moved = carried.transform_point3(pick_point(pivot)) - core;
        let expect = Vec3::new(pivot.z, pivot.y, -pivot.x) * VIEW_SCALE;
        assert!(moved.abs_diff_eq(expect, 1e-3), "{moved}");
    }

    #[test]
    fn texts_default_to_the_vanilla_english() {
        let t = LockTexts::default();
        assert_eq!(t.level(LockLevel::Adept), "Adept");
        assert_eq!(t.level(LockLevel::RequiresKey), "Requires Key");
    }
}
