//! Locks and lockpicking: lock levels, opening with the key, the
//! lockpicking minigame, the picks it breaks, the experience it gives and
//! the crime of picking what someone owns.
//!
//! Sources: UESP "Skyrim:Lockpicking" (the sweet spot and partial pick
//! formulas, breaking, experience, the crime), "Skyrim:Leveling" (the
//! experience per lock level), "Skyrim:Crime" (a lockpicking bounty is 5
//! gold); the Creation Kit wiki ("Reference": lock levels, keys, leveled
//! locks; `ObjectReference.Lock`, `OnLockStateChanged`); the game
//! settings in the load order; the perk records (their entry points).
//!
//! # Lock levels
//!
//! `XLOC` gives a level 0..=255. The game names it by band
//! ([`LockLevel`]): Novice up to `iLockLevelMaxVeryEasy` (1), then
//! Apprentice (25), Adept (50), Expert (75), Master (100); past that the
//! lock needs its key. A leveled lock (`XLOC` flag 0x04) rises one band
//! per [`LEVELED_LOCK_STEP`] player levels from its own, up to Master.
//! TODO(unverified): the Creation Kit wiki says only that a leveled lock
//! "gets harder as the player levels up"; the step is a guess (#150).
//!
//! # Opening
//!
//! Activating a locked door or container:
//!
//! - with its key (`XLOC`'s `KEYM`) in the inventory: it unlocks;
//! - a lock that needs a key: `sImpossibleLock`;
//! - no lockpicks (`Lockpick`, `Skyrim.esm` 0x0A): `sOutOfLockpicks`;
//! - else the lockpicking menu ([`LockpickGame`]).
//!
//! # The minigame
//!
//! The pick turns through 180° (−90° to 90°); the lock turns from 0° to
//! 90°, where it opens. Somewhere in the pick's arc is the sweet spot,
//! with a partial pick zone on each side:
//!
//! ```text
//! sweet   = 30° / 2^tier × (0.82 + fLockpickSkillSweetSpotMult × skill) × Mod Lockpick Sweet Spot
//! partial = fPartialPick<level> × (fLockpickSkillPartialPickBase + fLockpickSkillPartialPickMult × skill)
//! ```
//!
//! (tier 0 for Novice to 4 for Master; the masters set the multipliers
//! 0.006, 22/18/14/10/6, 0.775 and 0.015, which give UESP's
//! `(26 − 4d)(0.775 + 1.5 L/100)`). With the pick in the sweet spot the
//! lock turns all the way; in a partial zone it turns less the further
//! out the pick is; outside it does not turn. Turning the lock past
//! where it can go strains the pick: it breaks after
//! [`BREAK_SECONDS`] of strain (2 s for Novice down to 0.25 s for
//! Master), times `1 + skill / 200`. The strain a pick took stays with
//! the next lock (UESP), and is saved. A new pick starts upright, or,
//! with "Set Lockpick Starting Arc" (Locksmith sets 45°), within that
//! arc of the sweet spot. "Make Lockpicks Unbreakable" (Unbreakable)
//! keeps picks whole. The masters' "Mod Lockpick Sweet Spot" perks
//! multiply the sweet spot when the lock (their second tab,
//! `GetLockLevel`) is in their band: Novice Locks ×2 up to Master Locks
//! ×3.
//!
//! The 0.82 and the 30° of the sweet spot are a fit of players, not game
//! settings, and the break times are theirs too (UESP
//! "Skyrim:Lockpicking"). TODO(unverified): how fast the lock turns
//! ([`LOCK_TURN_SPEED`]) and springs back.
//!
//! # Experience and crime
//!
//! A pick that breaks gives `fSkillUsageLockPickBroken` (0.25) base
//! experience; a lock picked for the first time gives
//! `fSkillUsageLockPick<level>` (2, 3, 5, 8, 13), each through the
//! Lockpicking skill's `AVSK` values ([`crate::barter`]). Every lock
//! gives its experience once (UESP); the locks picked are saved.
//!
//! Picking (or breaking a pick in) a lock that someone else owns, seen
//! by a witness, is a crime: `Trespass` gold (5) with the owner's crime
//! faction, as theft is reported ([`crate::items`]). "Mod Lockpicking
//! Crime Chance" is the chance (percent, from 100) it counts; Quick
//! Hands sets it to 0.
//! Lockpicking costs the trespass gold: `CRVA` has no lockpicking field,
//! and UESP "Skyrim:Crime" and "Skyrim:Lockpicking" give 5 for it.
//!
//! On success "Mod Lockpicking Key Reward Chance" is the chance (percent,
//! from 0; Wax Key sets 100) to get the lock's key, when it has one the
//! player lacks.
//!
//! # Scripts
//!
//! `OnLockStateChanged` goes to a reference's scripts whenever its lock
//! is locked or unlocked: by `Lock`, a key or a pick.

use sky_loadorder::GlobalFormId;
use sky_world::settings::SkillLearning;

use crate::natives::lock;
use crate::state::State;

/// The lockpick (`Lockpick`, a `MISC` in `Skyrim.esm`).
pub const LOCKPICK: u32 = 0xA;
/// Player levels per band a leveled lock rises (see the module docs).
pub const LEVELED_LOCK_STEP: i32 = 10;
/// The pick's arc, degrees each side of upright.
pub const PICK_HALF_ARC: f32 = 90.0;
/// How far the lock turns to open, degrees.
pub const LOCK_OPEN: f32 = 90.0;
/// How fast the lock turns while the player turns it, and springs back
/// when it lets go, in degrees a second. TODO(unverified).
pub const LOCK_TURN_SPEED: f32 = 180.0;
pub const LOCK_RETURN_SPEED: f32 = 360.0;
/// Seconds of strain that break a pick at skill 0, Novice to Master
/// (UESP).
pub const BREAK_SECONDS: [f32; 5] = [2.0, 1.0, 0.75, 0.5, 0.25];
/// The sweet spot of a Novice lock before the skill and perks, degrees
/// (UESP: `60 × 2^−d` with d = 1 for Novice).
pub const SWEET_SPOT_NOVICE: f32 = 30.0;
/// The skill factor of the sweet spot at skill 0 (UESP).
pub const SWEET_SPOT_SKILL_BASE: f32 = 0.82;
/// Locks picked remembered at most (for their experience).
pub const MAX_PICKED: usize = 65_536;

/// A lock's level as the game names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LockLevel {
    Novice,
    Apprentice,
    Adept,
    Expert,
    Master,
    /// Only its key opens it.
    RequiresKey,
}

impl LockLevel {
    /// The band of `XLOC` level `level` (see the module docs).
    pub fn of(level: u8) -> LockLevel {
        match level {
            0..=1 => LockLevel::Novice,
            2..=25 => LockLevel::Apprentice,
            26..=50 => LockLevel::Adept,
            51..=75 => LockLevel::Expert,
            76..=100 => LockLevel::Master,
            _ => LockLevel::RequiresKey,
        }
    }

    /// 0 for Novice to 4 for Master; None for a lock that needs its key.
    pub fn tier(self) -> Option<usize> {
        match self {
            LockLevel::Novice => Some(0),
            LockLevel::Apprentice => Some(1),
            LockLevel::Adept => Some(2),
            LockLevel::Expert => Some(3),
            LockLevel::Master => Some(4),
            LockLevel::RequiresKey => None,
        }
    }

    fn of_tier(tier: usize) -> LockLevel {
        match tier {
            0 => LockLevel::Novice,
            1 => LockLevel::Apprentice,
            2 => LockLevel::Adept,
            3 => LockLevel::Expert,
            _ => LockLevel::Master,
        }
    }

    /// The level a lock of this band has for `GetLockLevel`-style checks
    /// (the Creation Kit's values: 1, 25, 50, 75, 100, 255).
    pub fn value(self) -> u8 {
        match self {
            LockLevel::Novice => 1,
            LockLevel::Apprentice => 25,
            LockLevel::Adept => 50,
            LockLevel::Expert => 75,
            LockLevel::Master => 100,
            LockLevel::RequiresKey => 255,
        }
    }

    /// The game setting that names it (`sLockLevelName...`).
    pub fn setting(self) -> &'static str {
        match self {
            LockLevel::Novice => "sLockLevelNameVeryEasy",
            LockLevel::Apprentice => "sLockLevelNameEasy",
            LockLevel::Adept => "sLockLevelNameAverage",
            LockLevel::Expert => "sLockLevelNameHard",
            LockLevel::Master => "sLockLevelNameVeryHard",
            LockLevel::RequiresKey => "sLockLevelNameImpossible",
        }
    }

    /// Its English name, when the game settings are not at hand.
    pub fn english(self) -> &'static str {
        match self {
            LockLevel::Novice => "Novice",
            LockLevel::Apprentice => "Apprentice",
            LockLevel::Adept => "Adept",
            LockLevel::Expert => "Expert",
            LockLevel::Master => "Master",
            LockLevel::RequiresKey => "Requires Key",
        }
    }

    /// A leveled lock of this band for a player of `player_level`.
    pub fn leveled(self, player_level: i32) -> LockLevel {
        let Some(tier) = self.tier() else {
            return self;
        };
        let up = ((player_level.max(1) - 1) / LEVELED_LOCK_STEP).max(0) as usize;
        LockLevel::of_tier((tier + up).min(4))
    }
}

/// The game settings lockpicking reads (the vanilla values by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockpickSettings {
    pub sweet_spot_mult: f32,
    /// `fPartialPick<level>`, Novice to Master.
    pub partial_pick: [f32; 5],
    pub partial_base: f32,
    pub partial_mult: f32,
    /// `fSkillUsageLockPick<level>`: base experience of a picked lock.
    pub skill_usage: [f32; 5],
    /// `fSkillUsageLockPickBroken`: of a broken pick.
    pub skill_usage_broken: f32,
    /// `iLockLevelMaxVeryEasy`.
    pub max_very_easy: u8,
}

impl Default for LockpickSettings {
    fn default() -> Self {
        LockpickSettings {
            sweet_spot_mult: 0.006,
            partial_pick: [22.0, 18.0, 14.0, 10.0, 6.0],
            partial_base: 0.775,
            partial_mult: 0.015,
            skill_usage: [2.0, 3.0, 5.0, 8.0, 13.0],
            skill_usage_broken: 0.25,
            max_very_easy: 1,
        }
    }
}

impl LockpickSettings {
    /// The settings of the load order, the defaults where it sets none.
    pub fn from_world(world: &sky_world::World<'_>) -> LockpickSettings {
        let d = LockpickSettings::default();
        let names = [
            "fLockpickSkillSweetSpotMult",
            "fPartialPickVeryEasy",
            "fPartialPickEasy",
            "fPartialPickAverage",
            "fPartialPickHard",
            "fPartialPickVeryHard",
            "fLockpickSkillPartialPickBase",
            "fLockpickSkillPartialPickMult",
            "fSkillUsageLockPickVeryEasy",
            "fSkillUsageLockPickEasy",
            "fSkillUsageLockPickAverage",
            "fSkillUsageLockPickHard",
            "fSkillUsageLockPickVeryHard",
            "fSkillUsageLockPickBroken",
            "iLockLevelMaxVeryEasy",
        ];
        let raw = sky_world::settings::raw_settings(world, &names);
        let f = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d)
        };
        let five = |at: usize, d: [f32; 5]| std::array::from_fn(|i| f(at + i, d[i]));
        LockpickSettings {
            sweet_spot_mult: f(0, d.sweet_spot_mult),
            partial_pick: five(1, d.partial_pick),
            partial_base: f(6, d.partial_base),
            partial_mult: f(7, d.partial_mult),
            skill_usage: five(8, d.skill_usage),
            skill_usage_broken: f(13, d.skill_usage_broken),
            max_very_easy: raw[14]
                .map(i32::from_le_bytes)
                .map_or(d.max_very_easy, |v| v.clamp(0, 24) as u8),
        }
    }
}

/// The Lockpicking skill's learning values by default (UESP
/// "Skyrim:Leveling").
pub const LOCKPICKING_LEARNING: SkillLearning = SkillLearning {
    use_mult: 45.0,
    use_offset: 10.0,
    improve_mult: 0.25,
    improve_offset: 300.0,
};

/// The sizes of one lock for one picker (degrees, seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockGeometry {
    pub level: LockLevel,
    /// The sweet spot's width.
    pub sweet: f32,
    /// Each partial pick zone's width.
    pub partial: f32,
    /// Seconds of strain that break a pick.
    pub break_seconds: f32,
}

impl LockGeometry {
    /// The sizes of a `level` lock for a picker of Lockpicking `skill`
    /// whose "Mod Lockpick Sweet Spot" perks multiply it by `perk`
    /// (see the module docs). None for a lock that needs its key.
    pub fn new(
        s: &LockpickSettings,
        level: LockLevel,
        skill: f32,
        perk: f32,
    ) -> Option<LockGeometry> {
        let tier = level.tier()?;
        let skill = if skill.is_finite() {
            skill.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let perk = if perk.is_finite() { perk.max(0.0) } else { 1.0 };
        let sweet = SWEET_SPOT_NOVICE / (1u32 << tier) as f32
            * (SWEET_SPOT_SKILL_BASE + s.sweet_spot_mult * skill)
            * perk;
        let partial = s.partial_pick[tier] * (s.partial_base + s.partial_mult * skill);
        Some(LockGeometry {
            level,
            sweet: sweet.clamp(0.0, 2.0 * PICK_HALF_ARC),
            partial: partial.clamp(0.0, 2.0 * PICK_HALF_ARC),
            break_seconds: BREAK_SECONDS[tier] * (1.0 + skill / 200.0),
        })
    }

    /// How far the lock can turn with the pick `offset` degrees from the
    /// sweet spot's middle: all the way inside it, less and less across
    /// a partial zone, not at all outside.
    pub fn allowed_turn(&self, offset: f32) -> f32 {
        let d = offset.abs();
        let half = self.sweet / 2.0;
        if d <= half {
            LOCK_OPEN
        } else if self.partial > 0.0 && d < half + self.partial {
            LOCK_OPEN * (1.0 - (d - half) / self.partial)
        } else {
            0.0
        }
    }
}

/// What one step of the minigame came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickStep {
    /// Nothing turns.
    Resting,
    /// The lock turns (or springs back).
    Turning,
    /// The lock is as far as it goes: the pick strains.
    Straining,
    /// The pick broke; a new one is in.
    Broke,
    /// The lock opened.
    Opened,
}

/// One lock being picked: where the sweet spot is, the pick, the lock,
/// and the strain on the pick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockpickGame {
    pub geometry: LockGeometry,
    /// The sweet spot's middle, degrees from upright.
    pub center: f32,
    /// The pick, degrees from upright (−90 to 90).
    pub pick: f32,
    /// How far the lock has turned (0 to 90).
    pub lock: f32,
    /// What is left of the pick in the lock (1 new, 0 broken).
    pub health: f32,
    pub unbreakable: bool,
    /// Where a new pick goes in.
    pub start: f32,
    pub opened: bool,
}

impl LockpickGame {
    /// A game on `geometry` with the sweet spot at `center` (clamped
    /// into the arc), a pick of `health` going in at `start`.
    pub fn new(
        geometry: LockGeometry,
        center: f32,
        start: f32,
        health: f32,
        unbreakable: bool,
    ) -> LockpickGame {
        let room = (PICK_HALF_ARC - geometry.sweet / 2.0).max(0.0);
        let clamp = |v: f32| {
            if v.is_finite() {
                v.clamp(-PICK_HALF_ARC, PICK_HALF_ARC)
            } else {
                0.0
            }
        };
        LockpickGame {
            geometry,
            center: clamp(center).clamp(-room, room),
            pick: clamp(start),
            lock: 0.0,
            health: if health.is_finite() && health > 0.0 {
                health.min(1.0)
            } else {
                1.0
            },
            unbreakable,
            start: clamp(start),
            opened: false,
        }
    }

    /// Where a pick goes in for a sweet spot at `center`: upright, or
    /// with a starting arc (Locksmith) `t` (0..1) across that arc around
    /// the sweet spot.
    pub fn start_angle(center: f32, arc: Option<f32>, t: f32) -> f32 {
        match arc.filter(|a| a.is_finite() && *a > 0.0) {
            Some(a) => {
                let a = a.min(2.0 * PICK_HALF_ARC);
                (center - a / 2.0 + a * t.clamp(0.0, 1.0)).clamp(-PICK_HALF_ARC, PICK_HALF_ARC)
            }
            None => 0.0,
        }
    }

    /// Moves the pick by `degrees` (the mouse). It only moves while the
    /// lock rests, as in the original.
    pub fn move_pick(&mut self, degrees: f32) {
        if self.opened || self.lock > 0.0 || !degrees.is_finite() {
            return;
        }
        self.pick = (self.pick + degrees).clamp(-PICK_HALF_ARC, PICK_HALF_ARC);
    }

    /// How far the lock can turn with the pick where it is.
    pub fn allowed(&self) -> f32 {
        self.geometry.allowed_turn(self.pick - self.center)
    }

    /// `dt` seconds with the lock turned (`turning`) or let go.
    pub fn step(&mut self, dt: f32, turning: bool) -> PickStep {
        if self.opened {
            return PickStep::Opened;
        }
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !turning {
            if self.lock <= 0.0 {
                return PickStep::Resting;
            }
            self.lock = (self.lock - LOCK_RETURN_SPEED * dt).max(0.0);
            return PickStep::Turning;
        }
        let allowed = self.allowed();
        if allowed >= LOCK_OPEN && self.lock + LOCK_TURN_SPEED * dt >= LOCK_OPEN {
            self.lock = LOCK_OPEN;
            self.opened = true;
            return PickStep::Opened;
        }
        if self.lock < allowed {
            self.lock = (self.lock + LOCK_TURN_SPEED * dt).min(allowed);
            return PickStep::Turning;
        }
        // As far as it goes: the pick strains.
        self.lock = allowed.max(self.lock - LOCK_RETURN_SPEED * dt);
        if self.unbreakable {
            return PickStep::Straining;
        }
        self.health -= dt / self.geometry.break_seconds.max(0.01);
        if self.health > 0.0 {
            return PickStep::Straining;
        }
        self.health = 1.0;
        self.lock = 0.0;
        self.pick = self.start;
        PickStep::Broke
    }
}

/// What activating a locked reference comes to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LockAttempt {
    /// It is not locked.
    Unlocked,
    /// The player had its key: it is unlocked now.
    OpenedWithKey(GlobalFormId),
    /// Only its key opens it (`sImpossibleLock`).
    NeedsKey,
    /// The player has no lockpicks (`sOutOfLockpicks`).
    NoLockpicks,
    /// The lockpicking menu opens on this game.
    Pick(LockpickGame),
}

/// What picking a lock open came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Picked {
    /// Lockpicking went up this many levels.
    pub skill_ups: u32,
    /// The lock's key, given by Wax Key.
    pub key: Option<GlobalFormId>,
    /// The bounty when someone saw it: faction and gold.
    pub crime: Option<(GlobalFormId, u32)>,
}

/// What a broken pick came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Broken {
    /// Lockpicks left.
    pub picks_left: u32,
    pub skill_ups: u32,
    /// The bounty when someone saw it: the menu closes.
    pub crime: Option<(GlobalFormId, u32)>,
}

/// Saved lockpicking state ([`crate::RuntimeSnapshot::lockpicking`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LockpickSnapshot {
    /// What is left of the pick in hand (1: new).
    pub health: f32,
    /// Locks the player has picked (they give experience once), sorted.
    pub picked: Vec<GlobalFormId>,
}

impl Default for LockpickSnapshot {
    /// A new pick, no lock picked.
    fn default() -> Self {
        LockpickSnapshot {
            health: 1.0,
            picked: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct LockpickData {
    settings: Option<LockpickSettings>,
    pub(crate) health: f32,
    pub(crate) picked: std::collections::BTreeSet<GlobalFormId>,
    /// The lock last picked open, while it may still be the way in to a
    /// trespass: until its lock changes again or the player next comes
    /// into an interior ([`State::trespass_in`]). Not saved.
    pub(crate) picked_open: Option<GlobalFormId>,
}

impl Default for LockpickData {
    fn default() -> Self {
        LockpickData {
            settings: None,
            health: 1.0,
            picked: Default::default(),
            picked_open: None,
        }
    }
}

impl LockpickSnapshot {
    /// Whether a save may hold this: what a decoder refuses. A health
    /// that is not a number from 0 to 1, a lock picked twice (the list is
    /// sorted) and more than [`MAX_PICKED`]. [`crate::Runtime::restore`]
    /// puts a health right instead (a broken pick is a new one).
    pub fn check(&self) -> Result<(), String> {
        if !self.health.is_finite() || !(0.0..=1.0).contains(&self.health) {
            return Err(format!("a lockpick at {}", self.health));
        }
        if self.picked.len() > MAX_PICKED {
            return Err(format!("{} locks picked", self.picked.len()));
        }
        if self.picked.windows(2).any(|w| w[0] >= w[1]) {
            return Err("a lock picked twice".into());
        }
        Ok(())
    }
}

impl LockpickData {
    pub(crate) fn snapshot(&self) -> LockpickSnapshot {
        LockpickSnapshot {
            health: self.health,
            picked: self.picked.iter().copied().collect(),
        }
    }

    pub(crate) fn restore(&mut self, s: &LockpickSnapshot) {
        self.health = if s.health.is_finite() && s.health > 0.0 {
            s.health.min(1.0)
        } else {
            1.0
        };
        self.picked = s.picked.iter().copied().take(MAX_PICKED).collect();
        self.picked_open = None;
    }
}

/// The Lockpicking actor value.
pub const LOCKPICKING: &str = "lockpicking";

impl State {
    /// The lockpicking game settings (read once).
    pub fn lockpick_settings(&mut self) -> LockpickSettings {
        if let Some(s) = self.lockpicking.settings {
            return s;
        }
        let s = LockpickSettings::from_world(&self.world);
        self.lockpicking.settings = Some(s);
        s
    }

    /// The lockpick form.
    pub fn lockpick_form(&self) -> GlobalFormId {
        GlobalFormId::new(self.player.plugin_index(), LOCKPICK)
    }

    /// Locks or unlocks `r`; scripts hear of a change
    /// (`OnLockStateChanged`). False when `r` is no reference.
    pub fn set_locked(&mut self, r: GlobalFormId, on: bool) -> bool {
        // Locked or unlocked again (by its owner's `Lock`, a key), a
        // picked lock is no longer the way a trespass came in.
        if self.lockpicking.picked_open == Some(r) {
            self.lockpicking.picked_open = None;
        }
        let Some(s) = self.reference(r) else {
            return false;
        };
        if s.locked == on {
            return true;
        }
        s.locked = on;
        self.commands
            .push_back(crate::state::Command::LockChanged { target: r });
        true
    }

    /// The band `r`'s lock is at for the player now (leveled locks rise
    /// with the player's level); None when it is not locked.
    pub fn lock_level_of(&mut self, r: GlobalFormId) -> Option<LockLevel> {
        if !self.reference(r)?.locked {
            return None;
        }
        self.lock_band(r)
    }

    /// The band of `r`'s lock, locked or not; None for no reference.
    fn lock_band(&mut self, r: GlobalFormId) -> Option<LockLevel> {
        let s = self.reference(r)?;
        let (level, leveled) = (s.lock_level, s.lock_leveled);
        let max_easy = self.lockpick_settings().max_very_easy;
        let band = if level <= max_easy {
            LockLevel::Novice
        } else {
            LockLevel::of(level)
        };
        if !leveled {
            return Some(band);
        }
        let player = self.player;
        let at = self.actor_level(player).unwrap_or(1);
        Some(band.leveled(at))
    }

    /// `GetLockLevel` of `r`: its `XLOC` level, or for a leveled lock the
    /// level of the band it has risen to. None for no reference.
    pub fn lock_level_value(&mut self, r: GlobalFormId) -> Option<u8> {
        let s = self.reference(r)?;
        let (level, leveled) = (s.lock_level, s.lock_leveled);
        if !leveled {
            return Some(level);
        }
        self.lock_band(r).map(LockLevel::value)
    }

    /// The player activated the locked `r` (see the module docs).
    /// `center` and `t` (0..1) place the sweet spot and a Locksmith pick.
    pub fn begin_lockpick(&mut self, r: GlobalFormId, center: f32, t: f32) -> LockAttempt {
        use sky_records::perk::entry_point as ep;
        let Some(level) = self.lock_level_of(r) else {
            return LockAttempt::Unlocked;
        };
        let player = self.player;
        let key = self.reference(r).and_then(|s| s.lock_key);
        if let Some(key) = key
            && self.item_count(player, key) > 0
        {
            self.set_locked(r, false);
            return LockAttempt::OpenedWithKey(key);
        }
        if level == LockLevel::RequiresKey {
            return LockAttempt::NeedsKey;
        }
        let pick = self.lockpick_form();
        if self.item_count(player, pick) == 0 {
            return LockAttempt::NoLockpicks;
        }
        let s = self.lockpick_settings();
        let skill = self.av_get(player, LOCKPICKING).unwrap_or(15.0);
        let tabs = [Some(r), None];
        let perk = self.perk_value(player, ep::MOD_LOCKPICK_SWEET_SPOT, 1.0, tabs);
        let Some(geometry) = LockGeometry::new(&s, level, skill, perk) else {
            return LockAttempt::NeedsKey;
        };
        let arc = self.perk_value(player, ep::SET_LOCKPICK_STARTING_ARC, 0.0, tabs);
        let unbreakable = self.perk_value(player, ep::MAKE_LOCKPICKS_UNBREAKABLE, 0.0, tabs) > 0.0;
        let room = (PICK_HALF_ARC - geometry.sweet / 2.0).max(0.0);
        let center = center.clamp(-room, room);
        let start = LockpickGame::start_angle(center, Some(arc), t);
        LockAttempt::Pick(LockpickGame::new(
            geometry,
            center,
            start,
            self.lockpicking.health,
            unbreakable,
        ))
    }

    /// What is left of the pick in hand (kept between locks).
    pub fn lockpick_health(&self) -> f32 {
        self.lockpicking.health
    }

    /// The pick in hand has `health` left (the game's minigame says so
    /// as it strains).
    pub fn set_lockpick_health(&mut self, health: f32) {
        if health.is_finite() {
            self.lockpicking.health = health.clamp(0.0, 1.0);
        }
    }

    /// A pick broke in `r`'s lock (`witnesses` saw the player): one
    /// lockpick less, a little experience, and the crime when the lock is
    /// someone else's.
    pub fn lockpick_broke(&mut self, r: GlobalFormId, witnesses: &[GlobalFormId]) -> Broken {
        let player = self.player;
        let pick = self.lockpick_form();
        self.remove_item(player, pick, 1);
        self.lockpicking.health = 1.0;
        let s = self.lockpick_settings();
        let skill_ups = self.advance_skill(player, LOCKPICKING, s.skill_usage_broken);
        let crime = self.lockpick_crime(r, witnesses);
        Broken {
            picks_left: self.item_count(player, pick),
            skill_ups,
            crime,
        }
    }

    /// The player picked `r`'s lock (`witnesses` saw it): it unlocks; the
    /// experience the first time; the key with Wax Key; the crime when
    /// the lock is someone else's.
    pub fn lockpick_succeeded(&mut self, r: GlobalFormId, witnesses: &[GlobalFormId]) -> Picked {
        use sky_records::perk::entry_point as ep;
        let level = self.lock_level_of(r);
        let player = self.player;
        self.set_locked(r, false);
        self.increment_stat("Locks Picked", 1);
        self.lockpicking.picked_open = Some(r);
        let mut out = Picked::default();
        let first = !self.lockpicking.picked.contains(&r);
        if first && self.lockpicking.picked.len() < MAX_PICKED {
            self.lockpicking.picked.insert(r);
        }
        if first && let Some(tier) = level.and_then(LockLevel::tier) {
            let s = self.lockpick_settings();
            out.skill_ups = self.advance_skill(player, LOCKPICKING, s.skill_usage[tier]);
        }
        let key = self.reference(r).and_then(|s| s.lock_key);
        if let Some(key) = key
            && self.item_count(player, key) == 0
        {
            let tabs = [Some(r), None];
            let chance = self.perk_value(player, ep::MOD_LOCKPICKING_KEY_REWARD_CHANCE, 0.0, tabs);
            if chance > 0.0 && self.random_fraction() * 100.0 < chance {
                self.add_item(player, key, 1);
                out.key = Some(key);
            }
        }
        out.crime = self.lockpick_crime(r, witnesses);
        out
    }

    /// The crime of picking `r`'s lock, when it is someone else's and a
    /// witness saw it (see the module docs).
    fn lockpick_crime(
        &mut self,
        r: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        use sky_records::perk::entry_point as ep;
        if witnesses.is_empty() {
            return None;
        }
        let player = self.player;
        let owner = self.stolen_from(r, player)?;
        let chance = self.perk_value(
            player,
            ep::MOD_LOCKPICKING_CRIME_CHANCE,
            100.0,
            [Some(r), None],
        );
        if chance <= 0.0 || self.random_fraction() * 100.0 >= chance {
            return None;
        }
        self.report_crime_on(owner, crate::crime::CrimeKind::Trespass, witnesses)
    }
}

impl crate::Runtime {
    /// The lockpicking game settings.
    pub fn lockpick_settings(&self) -> LockpickSettings {
        lock(&self.shared).lockpick_settings()
    }

    /// The lockpick form.
    pub fn lockpick_form(&self) -> GlobalFormId {
        lock(&self.shared).lockpick_form()
    }

    /// The band `r`'s lock is at for the player now; None when unlocked.
    pub fn lock_level_of(&self, r: GlobalFormId) -> Option<LockLevel> {
        lock(&self.shared).lock_level_of(r)
    }

    /// Locks or unlocks `r` (`OnLockStateChanged` on the next update).
    pub fn set_locked(&mut self, r: GlobalFormId, on: bool) -> bool {
        lock(&self.shared).set_locked(r, on)
    }

    /// The player activated the locked `r` (`State::begin_lockpick`).
    pub fn begin_lockpick(&mut self, r: GlobalFormId, center: f32, t: f32) -> LockAttempt {
        lock(&self.shared).begin_lockpick(r, center, t)
    }

    /// What is left of the pick in hand.
    pub fn lockpick_health(&self) -> f32 {
        lock(&self.shared).lockpick_health()
    }

    /// The pick in hand has `health` left.
    pub fn set_lockpick_health(&mut self, health: f32) {
        lock(&self.shared).set_lockpick_health(health);
    }

    /// A pick broke in `r`'s lock (`State::lockpick_broke`).
    pub fn lockpick_broke(&mut self, r: GlobalFormId, witnesses: &[GlobalFormId]) -> Broken {
        lock(&self.shared).lockpick_broke(r, witnesses)
    }

    /// The player picked `r`'s lock (`State::lockpick_succeeded`).
    pub fn lockpick_succeeded(&mut self, r: GlobalFormId, witnesses: &[GlobalFormId]) -> Picked {
        lock(&self.shared).lockpick_succeeded(r, witnesses)
    }

    /// Whether the player has picked `r`'s lock before.
    pub fn lock_was_picked(&self, r: GlobalFormId) -> bool {
        lock(&self.shared).lockpicking.picked.contains(&r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(level: LockLevel, skill: f32, perk: f32) -> LockGeometry {
        LockGeometry::new(&LockpickSettings::default(), level, skill, perk).unwrap()
    }

    #[test]
    fn lock_levels_by_band() {
        let bands: Vec<LockLevel> = [0u8, 1, 2, 25, 26, 50, 51, 75, 76, 100, 101, 255]
            .into_iter()
            .map(LockLevel::of)
            .collect();
        use LockLevel::*;
        assert_eq!(
            bands,
            [
                Novice,
                Novice,
                Apprentice,
                Apprentice,
                Adept,
                Adept,
                Expert,
                Expert,
                Master,
                Master,
                RequiresKey,
                RequiresKey
            ]
        );
        assert_eq!(Adept.leveled(1), Adept);
        assert_eq!(Adept.leveled(10), Adept);
        assert_eq!(Adept.leveled(11), Expert);
        assert_eq!(Novice.leveled(80), Master);
        assert_eq!(RequiresKey.leveled(80), RequiresKey);
    }

    /// UESP's formulas: the sweet spot `60 × 2^−d × (0.82 + 0.6 L/100)`,
    /// a partial zone `(26 − 4d)(0.775 + 1.5 L/100)`, and the matching
    /// perk's factor.
    #[test]
    fn the_sweet_spot_and_partial_zones_follow_uesp() {
        for (tier, level) in [
            LockLevel::Novice,
            LockLevel::Apprentice,
            LockLevel::Adept,
            LockLevel::Expert,
            LockLevel::Master,
        ]
        .into_iter()
        .enumerate()
        {
            let d = tier as f32 + 1.0;
            for skill in [0.0, 15.0, 50.0, 100.0] {
                let g = geometry(level, skill, 1.0);
                let sweet = 60.0 * 2f32.powf(-d) * (0.82 + 0.6 * skill / 100.0);
                let partial = (26.0 - 4.0 * d) * (0.775 + 1.5 * skill / 100.0);
                assert!((g.sweet - sweet).abs() < 1e-3, "{level:?} {skill}");
                assert!((g.partial - partial).abs() < 1e-3, "{level:?} {skill}");
            }
        }
        // Master locks: 1.875° at the base, tripled by Master Locks.
        let g = geometry(LockLevel::Master, 0.0, 3.0);
        assert!((g.sweet - 1.875 * 0.82 * 3.0).abs() < 1e-4);
        // Picks last half as long again at 100.
        assert!((geometry(LockLevel::Novice, 100.0, 1.0).break_seconds - 3.0).abs() < 1e-5);
        assert!((geometry(LockLevel::Master, 0.0, 1.0).break_seconds - 0.25).abs() < 1e-5);
        assert!(
            LockGeometry::new(
                &LockpickSettings::default(),
                LockLevel::RequiresKey,
                0.0,
                1.0
            )
            .is_none()
        );
    }

    #[test]
    fn the_lock_turns_by_where_the_pick_is() {
        let g = LockGeometry {
            level: LockLevel::Adept,
            sweet: 10.0,
            partial: 20.0,
            break_seconds: 1.0,
        };
        assert_eq!(g.allowed_turn(0.0), LOCK_OPEN);
        assert_eq!(g.allowed_turn(-5.0), LOCK_OPEN);
        assert!((g.allowed_turn(15.0) - 45.0).abs() < 1e-4);
        assert_eq!(g.allowed_turn(25.0), 0.0);
        assert_eq!(g.allowed_turn(-90.0), 0.0);
    }

    #[test]
    fn a_pick_in_the_sweet_spot_opens_the_lock() {
        let g = geometry(LockLevel::Novice, 15.0, 1.0);
        let mut game = LockpickGame::new(g, 30.0, 0.0, 1.0, false);
        game.move_pick(30.0);
        let mut steps = 0;
        let last = loop {
            steps += 1;
            let s = game.step(0.05, true);
            if s != PickStep::Turning || steps > 100 {
                break s;
            }
            // The pick stays put while the lock turns.
            game.move_pick(-40.0);
        };
        assert_eq!(last, PickStep::Opened);
        assert!(game.opened);
        assert_eq!(game.pick, 30.0);
        assert_eq!(game.health, 1.0);
    }

    #[test]
    fn a_pick_strains_outside_the_sweet_spot_and_breaks_in_its_time() {
        let g = geometry(LockLevel::Apprentice, 0.0, 1.0);
        let mut game = LockpickGame::new(g, 60.0, 0.0, 1.0, false);
        // Far from the spot the lock does not turn: the pick strains at
        // once, and breaks after a second (Apprentice, skill 0).
        let mut t = 0.0f32;
        let mut broke = false;
        while t < 2.0 {
            t += 0.01;
            match game.step(0.01, true) {
                PickStep::Straining => {}
                PickStep::Broke => {
                    broke = true;
                    break;
                }
                s => panic!("{s:?}"),
            }
        }
        assert!(broke);
        assert!((t - 1.0).abs() < 0.02, "{t}");
        assert_eq!((game.health, game.lock, game.pick), (1.0, 0.0, 0.0));
        // Letting go before it breaks keeps the strain.
        game.step(0.5, true);
        assert!((game.health - 0.5).abs() < 1e-3);
        assert_eq!(game.step(0.1, false), PickStep::Resting);
        assert!((game.health - 0.5).abs() < 1e-3);
        // An unbreakable pick only strains.
        let mut game = LockpickGame::new(g, 60.0, 0.0, 1.0, true);
        for _ in 0..1000 {
            assert_eq!(game.step(0.01, true), PickStep::Straining);
        }
    }

    #[test]
    fn a_partial_pick_turns_the_lock_part_way() {
        let g = LockGeometry {
            level: LockLevel::Adept,
            sweet: 10.0,
            partial: 20.0,
            break_seconds: 1.0,
        };
        let mut game = LockpickGame::new(g, 0.0, 15.0, 1.0, false);
        for _ in 0..20 {
            game.step(0.05, true);
        }
        assert!((game.lock - 45.0).abs() < 1.0, "{}", game.lock);
        assert!(game.health < 1.0);
        // Let go: it springs back, and the pick can move again.
        for _ in 0..10 {
            game.step(0.05, false);
        }
        assert_eq!(game.lock, 0.0);
        game.move_pick(-15.0);
        assert_eq!(game.pick, 0.0);
    }

    #[test]
    fn locksmith_starts_the_pick_near_the_spot() {
        assert_eq!(LockpickGame::start_angle(40.0, None, 0.3), 0.0);
        assert_eq!(LockpickGame::start_angle(40.0, Some(0.0), 0.3), 0.0);
        let a = LockpickGame::start_angle(40.0, Some(20.0), 0.0);
        let b = LockpickGame::start_angle(40.0, Some(20.0), 1.0);
        assert_eq!((a, b), (30.0, 50.0));
        assert_eq!(LockpickGame::start_angle(85.0, Some(20.0), 1.0), 90.0);
    }
}
