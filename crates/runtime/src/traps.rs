//! What a trap does to whom it touches: the events its scripts listen to
//! and the hit they order.
//!
//! - `OnTrapHitStart`, `OnTrapHit` and `OnTrapHitStop` and their arguments:
//!   CK wiki, "OnTrapHit - ObjectReference" and its two neighbours. Who
//!   touches what is the game's to say ([`Runtime::trap_touch`]).
//! - `ProcessTrapHit` (CK wiki, "ProcessTrapHit - ObjectReference") only
//!   queues a [`TrapHit`]: armour, difficulty, stagger and push are the
//!   combat's.
//! - `Weapon.Fire` from an object (CK wiki, "Fire - Weapon") queues a
//!   [`ObjectShot`] that leaves along the object's forward axis (its +Y, as the
//!   placed dart ports of Bleak Falls Barrow are turned) with the damage of
//!   the weapon and the ammo, and the weapon's enchantment (the darts'
//!   poison). A shot that would do nothing is not queued, unless its
//!   `PROJ` explodes: ballistae and catapults do their harm by that (the
//!   dust traps and pressure plates drop is flagged so too, and does none).
//!   Not done: fire from an actor.
//! - `Spell.Cast` and `RemoteCast` from an object (CK wiki, "Cast - Spell"
//!   and "RemoteCast - Spell") queue an [`ObjectCast`]: the spell leaves
//!   the object, at the target if one is given, else along its +Y axis as
//!   a fired dart does. TODO(unverified): that this is the "default
//!   direction" the pages speak of; it is how the placed flamethrowers
//!   are turned. Nobody is blamed for a `Cast`; a `RemoteCast` blames its
//!   actor. Nothing is cast unless the source and the target are loaded.
//! - `InterruptCast` (CK wiki, "InterruptCast - ObjectReference") on an
//!   object ends what it casts. TODO(unverified): that nothing else ends
//!   the stream of an object, which pays no magicka (the trap scripts
//!   call it). Not done: on an actor.
//! - `CalculateEncounterLevel` (CK wiki, "CalculateEncounterLevel -
//!   ObjectReference"): the level of the reference's encounter zone, else
//!   the player's, times the difficulty asked for. TODO(unverified): that
//!   the multipliers are the leveled lists' `fLeveledActorMult*` (CK wiki,
//!   "LeveledCharacter"), and the rounding down.

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_world::actors::{ActorRecords, EquippedAmmo, Form};

use crate::Runtime;
use crate::magic::MagicItem;
use crate::natives::{Native, float, form_arg, int, lock, this_form};
use crate::state::State;

/// More than one frame's hits; the rest are lost.
const MAX_HITS: usize = 64;

/// More than one frame's shots (four dart ports fire one each).
const MAX_SHOTS: usize = 64;

/// More than one frame's casts, or interrupts.
const MAX_CASTS: usize = 64;

/// Motion type of a part an animation moves (`ObjectReference.psc`,
/// `Motion_Keyframed`).
const KEYFRAMED: i32 = 4;

/// What `ProcessTrapHit` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrapHit {
    pub target: GlobalFormId,
    pub trap: GlobalFormId,
    /// Before armour and difficulty.
    pub damage: f32,
    pub pushback: f32,
    /// How the trap moved where it struck (game units a second).
    pub velocity: [f32; 3],
    /// 0 to 1.
    pub stagger: f32,
}

/// What `Weapon.Fire` asks for of an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectShot {
    pub source: GlobalFormId,
    pub weapon: GlobalFormId,
    pub ammo: EquippedAmmo,
    /// Of the weapon and the ammo, before armour and difficulty.
    pub damage: f32,
    pub enchantment: Option<Arc<MagicItem>>,
    pub from: [f32; 3],
    /// Unit length.
    pub direction: [f32; 3],
}

/// What `Spell.Cast` or `RemoteCast` asks for of an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectCast {
    pub source: GlobalFormId,
    pub item: GlobalFormId,
    pub blame: Option<GlobalFormId>,
    pub target: Option<GlobalFormId>,
    pub from: [f32; 3],
    /// The source's forward axis, of unit length.
    pub forward: [f32; 3],
}

/// What objects did about spells since the last take.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectMagic {
    /// Objects whose casting was interrupted, to be ended before the
    /// casts are sent.
    pub interrupts: Vec<GlobalFormId>,
    pub casts: Vec<ObjectCast>,
}

/// A step of a trap's contact with someone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Start,
    /// Still touching.
    Held,
    Stop,
}

fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

/// `ProcessTrapHit(akTrap, afDamage, afPushback, afXVel, afYVel, afZVel,
/// afXPos, afYPos, afZPos, aeMaterial, afStagger)`.
fn process_trap_hit(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let target = this_form(c)?;
    let Some(trap) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    if st.trap_hits.len() < MAX_HITS && st.is_living_kind(target) {
        st.trap_hits.push(TrapHit {
            target,
            trap,
            damage: finite(float(c, 1, 0.0)).max(0.0),
            pushback: finite(float(c, 2, 0.0)).max(0.0),
            velocity: [3, 4, 5].map(|i| finite(float(c, i, 0.0))),
            stagger: finite(float(c, 10, 0.0)).clamp(0.0, 1.0),
        });
    }
    Ok(Value::None)
}

/// `CalculateEncounterLevel(aiDifficulty = 4)`.
fn calculate_encounter_level(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let reference = this_form(c)?;
    Ok(Value::Int(i32::from(
        st.encounter_level(reference, int(c, 0, 4)),
    )))
}

/// `Fire(akSource, akAmmo = None)` on a weapon.
fn fire(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let weapon = this_form(c)?;
    if let (Some(source), Some(ammo)) = (form_arg(c, 0), form_arg(c, 1)) {
        st.fire(weapon, source, ammo);
    }
    Ok(Value::None)
}

/// `InterruptCast()`.
fn interrupt_cast(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let source = this_form(c)?;
    st.interrupt_object(source);
    Ok(Value::None)
}

/// Where `id` is and its +Y axis, when it is loaded and they are finite.
fn muzzle(st: &mut State, id: GlobalFormId) -> Option<([f32; 3], [f32; 3])> {
    // Out of the loaded cells it has no place to send from.
    if !st.has_3d(id) {
        return None;
    }
    let (from, angle) = st.reference(id).map(|r| (r.position, r.angle))?;
    let turn = sky_records::world::rotation_matrix(angle);
    let forward = [turn[0][1], turn[1][1], turn[2][1]];
    (from.iter().chain(&forward))
        .all(|v| v.is_finite())
        .then_some((from, forward))
}

impl State {
    fn interrupt_object(&mut self, source: GlobalFormId) {
        if self.is_living_kind(source) {
            return;
        }
        // A cast of this frame that has not gone yet never does.
        self.object_magic.casts.retain(|cast| cast.source != source);
        let list = &mut self.object_magic.interrupts;
        if list.len() < MAX_CASTS && !list.contains(&source) {
            list.push(source);
        }
    }

    /// `Cast` and `RemoteCast` from an object. A spell on oneself is not
    /// for the game: the runtime applies it ([`State::script_cast`]).
    pub(crate) fn object_cast(
        &mut self,
        item: GlobalFormId,
        source: GlobalFormId,
        blame: Option<GlobalFormId>,
        target: Option<GlobalFormId>,
    ) {
        if target.is_some_and(|t| !self.has_3d(t)) {
            return;
        }
        if let Some((from, forward)) = muzzle(self, source)
            && self.object_magic.casts.len() < MAX_CASTS
        {
            self.object_magic.casts.push(ObjectCast {
                source,
                item,
                blame,
                target,
                from,
                forward,
            });
        }
    }

    fn fire(&mut self, weapon: GlobalFormId, source: GlobalFormId, ammo: GlobalFormId) {
        if self.shots.len() < MAX_SHOTS
            && !self.is_living_kind(source)
            && let Some(shot) = self.shot(weapon, source, ammo)
        {
            self.shots.push(shot);
        }
    }

    fn shot(
        &mut self,
        weapon: GlobalFormId,
        source: GlobalFormId,
        ammo: GlobalFormId,
    ) -> Option<ObjectShot> {
        let Some(Form::Weapon(w)) = self.world.form(weapon) else {
            return None;
        };
        let Some(Form::Ammo(info)) = self.world.form(ammo) else {
            return None;
        };
        let projectile = match info.projectile.and_then(|p| self.world.form(p)) {
            Some(Form::Projectile(p)) => Some(p),
            _ => None,
        };
        let damage = finite(f32::from(w.damage) + info.damage).max(0.0);
        let enchantment = w.enchantment.and_then(|e| self.magic_item(e));
        let bursts = projectile.as_ref().is_some_and(|p| p.explodes);
        if damage <= 0.0 && enchantment.is_none() && !bursts {
            return None;
        }
        let (from, direction) = muzzle(self, source)?;
        Some(ObjectShot {
            source,
            weapon,
            ammo: EquippedAmmo {
                form: ammo,
                info,
                projectile,
            },
            damage,
            enchantment,
            from,
            direction,
        })
    }

    pub(crate) fn encounter_level(&mut self, reference: GlobalFormId, difficulty: i32) -> u16 {
        let level = match self.world.reference_zone(reference) {
            Some(zone) => self.world.zone_look(zone),
            None => self.world.leveling().player_level(),
        };
        let world = &self.world;
        let mults = self.level_mults.get_or_insert_with(|| {
            let read = sky_world::settings::float_settings(
                world,
                &[
                    "fLeveledActorMultEasy",
                    "fLeveledActorMultMedium",
                    "fLeveledActorMultHard",
                    "fLeveledActorMultVeryHard",
                ],
            );
            // The game's own settings, where a load order has none.
            let own = [0.33, 0.67, 1.0, 1.25];
            std::array::from_fn(|i| read.get(i).copied().flatten().unwrap_or(own[i]))
        });
        let mult = usize::try_from(difficulty)
            .ok()
            .and_then(|i| mults.get(i).copied())
            .unwrap_or(1.0);
        // A cast to an integer saturates, and takes NaN to 0.
        ((f32::from(level) * mult) as u16).max(1)
    }
}

pub(crate) const NATIVES: [(&str, &str); 4] = [
    ("ObjectReference", "CalculateEncounterLevel"),
    ("ObjectReference", "InterruptCast"),
    ("ObjectReference", "ProcessTrapHit"),
    ("Weapon", "Fire"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("ObjectReference", "CalculateEncounterLevel") => calculate_encounter_level,
        ("ObjectReference", "ProcessTrapHit") => process_trap_hit,
        ("ObjectReference", "InterruptCast") => interrupt_cast,
        ("Weapon", "Fire") => fire,
        _ => return None,
    })
}

impl Runtime {
    /// The trap `trap` touches `target` at `point`, its part moving at
    /// `velocity`: its scripts are told. A start is followed by the first
    /// `OnTrapHit`, both marked as the initial hit.
    ///
    /// TODO(unverified): that both are sent on touch, in that order; no
    /// page read says so. It decides what a thresher takes: its script
    /// hits from `OnTrapHit` and inherits `TrapHitBase`'s hit from
    /// `OnTrapHitStart`, so one touch orders two hits here.
    pub fn trap_touch(
        &mut self,
        trap: GlobalFormId,
        target: GlobalFormId,
        touch: Touch,
        velocity: [f32; 3],
        point: [f32; 3],
    ) {
        let who = self.activator_value(Some(target));
        if touch == Touch::Stop {
            self.send_event(trap, "OnTrapHitStop", vec![who]);
            return;
        }
        let initial = touch == Touch::Start;
        let mut args = vec![who];
        args.extend(velocity.map(|v| Value::Float(finite(v))));
        args.extend(point.map(|v| Value::Float(finite(v))));
        // The material is opaque to scripts: they only hand it on.
        args.extend([Value::Int(0), Value::Bool(initial), Value::Int(KEYFRAMED)]);
        if initial {
            self.send_event(trap, "OnTrapHitStart", args.clone());
        }
        self.send_event(trap, "OnTrapHit", args);
    }

    /// The hits scripts ordered since the last call.
    pub fn take_trap_hits(&mut self) -> Vec<TrapHit> {
        std::mem::take(&mut lock(&self.shared).trap_hits)
    }

    /// What `weapon.Fire(source, ammo)` does from an object (for tools
    /// and tests).
    pub fn fire_from(&mut self, weapon: GlobalFormId, source: GlobalFormId, ammo: GlobalFormId) {
        lock(&self.shared).fire(weapon, source, ammo);
    }

    /// What objects fired since the last call.
    pub fn take_shots(&mut self) -> Vec<ObjectShot> {
        std::mem::take(&mut lock(&self.shared).shots)
    }

    /// The casts and interrupts of objects since the last call.
    pub fn take_object_magic(&mut self) -> ObjectMagic {
        std::mem::take(&mut lock(&self.shared).object_magic)
    }

    /// What `spell.RemoteCast(source, blame, target)` does, or with no
    /// blame `spell.Cast(source, target)` (for tools and tests).
    pub fn cast_from(
        &mut self,
        spell: GlobalFormId,
        source: GlobalFormId,
        blame: Option<GlobalFormId>,
        target: Option<GlobalFormId>,
    ) {
        let mut st = lock(&self.shared);
        let caster = blame.or_else(|| st.is_living_kind(source).then_some(source));
        st.script_cast(spell, source, caster, target);
    }

    /// `source.InterruptCast()` on an object (for tools and tests).
    pub fn interrupt_cast(&mut self, source: GlobalFormId) {
        lock(&self.shared).interrupt_object(source);
    }

    /// Whether `id` is loaded: enabled, in a shown cell.
    pub fn has_3d(&mut self, id: GlobalFormId) -> bool {
        lock(&self.shared).has_3d(id)
    }

    /// Whether `id` is the player or a placed actor.
    pub fn is_living_kind(&mut self, id: GlobalFormId) -> bool {
        lock(&self.shared).is_living_kind(id)
    }

    /// `CalculateEncounterLevel` (for tools and tests).
    pub fn encounter_level(&mut self, reference: GlobalFormId, difficulty: i32) -> u16 {
        lock(&self.shared).encounter_level(reference, difficulty)
    }
}
