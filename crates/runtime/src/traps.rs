//! What a trap does to whom it touches: the events its scripts listen to
//! and the hit they order.
//!
//! - `OnTrapHitStart`, `OnTrapHit` and `OnTrapHitStop` and their arguments:
//!   CK wiki, "OnTrapHit - ObjectReference" and its two neighbours. Who
//!   touches what is the game's to say ([`Runtime::trap_touch`]).
//! - `ProcessTrapHit` (CK wiki, "ProcessTrapHit - ObjectReference") only
//!   queues a [`TrapHit`]: armour, difficulty, stagger and push are the
//!   combat's.
//! - `CalculateEncounterLevel` (CK wiki, "CalculateEncounterLevel -
//!   ObjectReference"): the level of the reference's encounter zone, else
//!   the player's, times the difficulty asked for. TODO(unverified): that
//!   the multipliers are the leveled lists' `fLeveledActorMult*` (CK wiki,
//!   "LeveledCharacter"), and the rounding down.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::natives::{Native, float, form_arg, int, lock, this_form};
use crate::state::State;

/// More than one frame's hits; the rest are lost.
const MAX_HITS: usize = 64;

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

impl State {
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

pub(crate) const NATIVES: [(&str, &str); 2] = [
    ("ObjectReference", "CalculateEncounterLevel"),
    ("ObjectReference", "ProcessTrapHit"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("ObjectReference", "CalculateEncounterLevel") => calculate_encounter_level,
        ("ObjectReference", "ProcessTrapHit") => process_trap_hit,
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

    /// `CalculateEncounterLevel` (for tools and tests).
    pub fn encounter_level(&mut self, reference: GlobalFormId, difficulty: i32) -> u16 {
        lock(&self.shared).encounter_level(reference, difficulty)
    }
}
