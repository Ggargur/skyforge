//! Things that break: what is left of the health of a reference whose
//! base has destruction data ([`sky_records::destructible`]), the stages it
//! reached and what each brings.
//!
//! CK wiki, "Destructible Objects"
//! (<https://ck.uesp.net/wiki/Destructible_Objects>): a stage is reached at
//! its share of the health; "Cap Damage" lets one hit go no further than
//! it; the object may then take the stage's model, be disabled or
//! destroyed, set off its explosion and damage itself each second.
//! `OnDestructionStageChanged` comes once for all a hit passed, and
//! `ClearDestruction` undoes it all without one ("OnDestructionStageChanged - ObjectReference",
//! "ClearDestruction - ObjectReference").
//! `GetCurrentDestructionStage` is -1 for an undamaged object (its page),
//! and the event's old stage is then 0 (the tutorial's barricade). The
//! scripts' stages are the "model damage stages". `DamageObject` does
//! nothing to an object that is not loaded (its page). A cell reset leaves
//! destructible objects as they are ("Cell Reset",
//! <https://ck.uesp.net/wiki/Cell_Reset>); scripts that want theirs whole
//! again call `ClearDestruction` in `OnReset`.
//!
//! "Ignore External Dmg" is read as guarding the way into its stage:
//! blows and arrows do nothing while the next stage has it.
//! Damage of the object itself and of `DamageObject` passes: the only
//! stage of an ore vein has the flag, and `MineOreScript` mines it with
//! `DamageObject`. TODO(unverified): the wiki says "while at this stage".
//! A stage that disables leaves a reference with an enable parent as it
//! is (72 in the masters, oil pools and falling lamps among them):
//! `Disable` does nothing to such a reference (CK wiki "Disable -
//! ObjectReference").
//! Not done: debris, the stages' alternate textures.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, NativeCall, Value};
use sky_records::destructible::{Destructible, destructible, stage_flags};
use sky_records::field::{Bounds, decode_bounds};

use crate::Runtime;
use crate::created::Blast;
use crate::handle::{alias_handle, form_handle};
use crate::natives::{Native, float, form_arg, lock, this_ref};
use crate::state::State;

pub(crate) const NATIVES: [(&str, &str); 3] = [
    ("ObjectReference", "DamageObject"),
    ("ObjectReference", "GetCurrentDestructionStage"),
    ("ObjectReference", "SetActorCause"),
];

/// The most damaged references kept, and the most changes and explosions
/// waiting.
pub const MAX_WRECKS: usize = 1 << 16;
const MAX_PENDING: usize = 64;

/// What is left of a damaged reference.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wreck {
    pub health: f32,
    /// How many of the stages it passed.
    pub reached: u8,
}

/// A base's destruction data, its forms resolved.
#[derive(Debug)]
pub(crate) struct Def {
    data: Destructible,
    explosions: Vec<Option<GlobalFormId>>,
}

#[derive(Debug, Default)]
pub(crate) struct Destruction {
    pub(crate) wrecks: BTreeMap<GlobalFormId, Wreck>,
    /// Who is to blame for what an object does (`SetActorCause`).
    pub(crate) causes: BTreeMap<GlobalFormId, GlobalFormId>,
    defs: HashMap<GlobalFormId, Option<Arc<Def>>>,
    /// The loaded references that can break, and their `XSCL`.
    loaded: BTreeMap<GlobalFormId, f32>,
    /// The loaded references whose own scripts hear of hits.
    heeding: BTreeSet<GlobalFormId>,
    /// Those at a stage that damages itself.
    burning: BTreeSet<GlobalFormId>,
    /// Stage changes whose event is to be sent: reference, old, new.
    changed: Vec<(GlobalFormId, i32, i32)>,
    pub(crate) blasts: Vec<Blast>,
}

/// A thing that can still be hit: where it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breakable {
    pub id: GlobalFormId,
    pub bounds: Bounds,
    pub position: [f32; 3],
    pub angle: [f32; 3],
    pub scale: f32,
    /// Whether it takes no damage from outside as it stands.
    pub guarded: bool,
}

/// A blow, arrow or spell on an object.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ObjectHit {
    pub attacker: Option<GlobalFormId>,
    /// The weapon or spell.
    pub source: Option<GlobalFormId>,
    pub power: bool,
    pub bash: bool,
    pub damage: f32,
}

impl State {
    fn breaks(&mut self, id: GlobalFormId) -> Option<Arc<Def>> {
        let base = self.reference(id)?.base?;
        if let Some(known) = self.destruction.defs.get(&base) {
            return known.clone();
        }
        let world = Arc::clone(&self.world);
        let def = world
            .with_record(base, |info, body| {
                let data = destructible(body)?;
                let explosions = (data.stages.iter())
                    .map(|s| {
                        (!s.explosion.is_null())
                            .then(|| world.load_order().resolve(info.plugin, s.explosion.raw()))
                            .and_then(Result::ok)
                    })
                    .collect();
                Some(Arc::new(Def { data, explosions }))
            })
            .and_then(Result::ok)
            .flatten();
        self.destruction.defs.insert(base, def.clone());
        def
    }

    pub(crate) fn breakable_loaded(&mut self, id: GlobalFormId) {
        // Actors with destruction data are fought, not broken.
        let thing = self.reference(id).is_some_and(|r| r.signature == *b"REFR");
        if thing && self.breaks(id).is_some() {
            let scale = self.placed_scale(id);
            self.destruction.loaded.insert(id, scale);
        }
    }

    /// The `XSCL` of the record of `id`; 1 without one that is a size.
    pub(crate) fn placed_scale(&self, id: GlobalFormId) -> f32 {
        let scale = self.world.with_record(id, |_, body| {
            let sub = Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| &s.signature.0 == b"XSCL")?;
            Some(f32::from_le_bytes(sub.data.get(..4)?.try_into().ok()?))
        });
        (scale.and_then(Result::ok).flatten())
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0)
    }

    pub(crate) fn breakable_unloaded(&mut self, id: GlobalFormId) {
        self.destruction.loaded.remove(&id);
        self.destruction.heeding.remove(&id);
    }

    pub(crate) fn forget_wreck(&mut self, id: GlobalFormId) {
        let d = &mut self.destruction;
        d.wrecks.remove(&id);
        d.causes.retain(|&k, &mut v| k != id && v != id);
        d.loaded.remove(&id);
        d.heeding.remove(&id);
        d.burning.remove(&id);
        d.changed.retain(|c| c.0 != id);
    }

    /// Takes a save's wrecks and causes.
    pub(crate) fn restore_wrecks(
        &mut self,
        wrecks: &[(GlobalFormId, Wreck)],
        causes: &[(GlobalFormId, GlobalFormId)],
    ) {
        self.destruction.wrecks = (wrecks.iter().copied())
            .filter(|(_, w)| w.health.is_finite() && w.health >= 0.0)
            .take(MAX_WRECKS)
            .collect();
        self.destruction.causes = causes.iter().copied().take(MAX_WRECKS).collect();
        self.destruction.changed.clear();
        self.destruction.blasts.clear();
        let hurt: Vec<_> = self.destruction.wrecks.keys().copied().collect();
        self.destruction.burning.clear();
        for id in hurt {
            self.note_burning(id);
        }
    }

    /// The stage `id` last reached.
    fn last_stage(&mut self, id: GlobalFormId) -> Option<(Arc<Def>, usize)> {
        let reached = usize::from(self.destruction.wrecks.get(&id)?.reached);
        let def = self.breaks(id)?;
        let last = reached.min(def.data.stages.len()).checked_sub(1)?;
        Some((def, last))
    }

    fn note_burning(&mut self, id: GlobalFormId) {
        let burns = self
            .last_stage(id)
            .is_some_and(|(def, i)| def.data.stages[i].self_damage > 0);
        match burns {
            true => self.destruction.burning.insert(id),
            false => self.destruction.burning.remove(&id),
        };
    }

    /// Takes `amount` off the health of `id`, `external` when it comes
    /// from outside (see the module docs).
    pub(crate) fn damage_object(&mut self, id: GlobalFormId, amount: f32, external: bool) {
        if !(amount > 0.0 && amount.is_finite()) || self.is_disabled(id) {
            return;
        }
        let Some(def) = self.breaks(id) else {
            return;
        };
        let full = def.data.health as f32;
        let whole = Wreck {
            health: full,
            reached: 0,
        };
        let mut w = *self.destruction.wrecks.get(&id).unwrap_or(&whole);
        let mut next = usize::from(w.reached);
        let guarded = |i: usize| {
            (def.data.stages.get(i)).is_some_and(|s| s.flags & stage_flags::IGNORE_EXTERNAL != 0)
        };
        if full <= 0.0 || (external && guarded(next)) {
            return;
        }
        let room = self.destruction.wrecks.len() < MAX_WRECKS;
        if !room && !self.destruction.wrecks.contains_key(&id) {
            return;
        }
        let old = (next.checked_sub(1))
            .and_then(|i| def.data.stages.get(i))
            .map_or(0, |s| i32::from(s.damage_stage));
        let mut health = (w.health - amount).max(0.0);
        let (mut new, mut off) = (None, 0);
        while let Some(stage) = def.data.stages.get(next) {
            let at = full * f32::from(stage.percent) / 100.0;
            if health > at {
                break;
            }
            new = Some(i32::from(stage.damage_stage));
            off |= stage.flags;
            if let Some(Some(base)) = def.explosions.get(next) {
                self.stage_blast(id, *base);
            }
            next += 1;
            if stage.flags & stage_flags::CAP_DAMAGE != 0 {
                health = at.min(w.health);
                break;
            }
        }
        w.health = health;
        w.reached = u8::try_from(next).unwrap_or(u8::MAX);
        self.destruction.wrecks.insert(id, w);
        let Some(new) = new else {
            return;
        };
        self.note_burning(id);
        if self.destruction.changed.len() < MAX_PENDING {
            self.destruction.changed.push((id, old, new));
        }
        // The host takes the new model.
        self.changed.insert(id);
        if let Some(r) = self.reference(id) {
            r.destroyed |= off & stage_flags::DESTROY != 0;
            if off & stage_flags::DISABLE != 0 && r.enable_parent.is_none() && !r.disabled {
                r.disabled = true;
                self.note_enable_flip(id);
            }
        }
    }

    fn stage_blast(&mut self, id: GlobalFormId, base: GlobalFormId) {
        let Some(position) = self.reference(id).map(|r| r.position) else {
            return;
        };
        let cause = self.destruction.causes.get(&id).copied();
        if let Some(cell) = self.standing_in(id, position)
            && self.destruction.blasts.len() < MAX_PENDING
        {
            self.destruction.blasts.push(Blast {
                base,
                position,
                cell,
                cause,
                placed: None,
            });
        }
    }

    /// `seconds` of the stages that damage their object.
    pub(crate) fn burn(&mut self, seconds: f32) {
        if self.destruction.burning.is_empty() {
            return;
        }
        let burning: Vec<_> = (self.destruction.burning.iter().copied())
            .filter(|id| self.destruction.loaded.contains_key(id))
            .collect();
        for id in burning {
            if let Some((def, i)) = self.last_stage(id) {
                let per_second = def.data.stages[i].self_damage as f32;
                self.damage_object(id, per_second * seconds, false);
            }
        }
    }

    pub(crate) fn clear_wreck(&mut self, id: GlobalFormId) {
        // What a stage disabled is enabled again.
        let disabled = self.last_stage(id).is_some_and(|(def, i)| {
            (def.data.stages[..=i].iter()).any(|s| s.flags & stage_flags::DISABLE != 0)
        });
        if self.destruction.wrecks.remove(&id).is_some() {
            self.changed.insert(id);
        }
        self.destruction.burning.remove(&id);
        if disabled
            && let Some(r) = self.reference(id)
            && r.enable_parent.is_none()
            && r.disabled
        {
            r.disabled = false;
            self.note_enable_flip(id);
        }
    }
}

impl Runtime {
    /// A spell of `caster` with the magic effects `effects` met the
    /// object `id`: `OnHit` of the spell `source`, and
    /// `OnMagicEffectApply` for each effect (CK wiki, "OnHit -
    /// ObjectReference" and "OnMagicEffectApply - ObjectReference").
    pub fn magic_on_object(
        &mut self,
        id: GlobalFormId,
        caster: GlobalFormId,
        source: GlobalFormId,
        effects: &[GlobalFormId],
    ) {
        let hit = ObjectHit {
            attacker: Some(caster),
            source: Some(source),
            ..Default::default()
        };
        self.hit_object(id, hit);
        for &effect in effects {
            let args = vec![
                self.activator_value(Some(caster)),
                self.activator_value(Some(effect)),
            ];
            self.send_event(id, "OnMagicEffectApply", args);
        }
    }

    /// Notes whether the scripts of the reference `id`, just attached,
    /// hear of blows and spells (`OnHit`, `OnMagicEffectApply`).
    pub(crate) fn note_heeding(&mut self, id: GlobalFormId) {
        let heeds = self.heeds(form_handle(id));
        let mut st = lock(&self.shared);
        if heeds && st.reference(id).is_some_and(|r| r.signature == *b"REFR") {
            st.destruction.heeding.insert(id);
        }
    }

    fn heeds(&self, handle: Handle) -> bool {
        ["OnHit", "OnMagicEffectApply"]
            .iter()
            .any(|event| self.vm.handles_event(handle, event))
    }

    /// The loaded things a blow or a spell can still do something to:
    /// those that break, and those whose own scripts, or their aliases',
    /// hear of it.
    pub fn breakables(&self) -> Vec<Breakable> {
        let mut st = lock(&self.shared);
        let mut heard: Vec<_> = st.destruction.heeding.iter().copied().collect();
        // Aliases fill and empty while their references stay loaded.
        for (i, slot) in st.aliases.iter().enumerate() {
            if let Some(id) = slot.filled
                && st.loaded_refs.contains(&id)
                && self.heeds(alias_handle(i))
            {
                heard.push(id);
            }
        }
        if st.destruction.loaded.is_empty() && heard.is_empty() {
            return Vec::new();
        }
        let ids: Vec<_> = (st.destruction.loaded.iter())
            .map(|(&id, &scale)| (id, scale))
            .collect();
        let mut out: Vec<_> = ids
            .into_iter()
            .filter_map(|(id, scale)| {
                if st.is_disabled(id) {
                    return None;
                }
                let def = st.breaks(id)?;
                let passed = st.destruction.wrecks.get(&id).map_or(0, |w| w.reached);
                let next = def.data.stages.get(usize::from(passed))?;
                if def.data.health <= 0 {
                    return None;
                }
                let r = st.reference(id)?;
                Some(Breakable {
                    id,
                    bounds: def.data.bounds,
                    position: r.position,
                    angle: r.angle,
                    scale,
                    guarded: next.flags & stage_flags::IGNORE_EXTERNAL != 0,
                })
            })
            .collect();
        heard.sort_unstable();
        heard.dedup();
        for id in heard {
            // One broken to its last stage is done with.
            let broken = st.breaks(id).is_some_and(|def| {
                let passed = st.destruction.wrecks.get(&id).map_or(0, |w| w.reached);
                def.data.health > 0 && usize::from(passed) >= def.data.stages.len()
            });
            if out.iter().any(|b| b.id == id) || st.is_disabled(id) || broken {
                continue;
            }
            let scale = st.placed_scale(id);
            let Some(r) = st.reference(id).filter(|r| r.signature == *b"REFR") else {
                continue;
            };
            let (position, angle, base) = (r.position, r.angle, r.base);
            let bounds = base.and_then(|base| {
                st.world.with_record(base, |_, body| {
                    let sub = Subrecords::new(body.data())
                        .filter_map(Result::ok)
                        .find(|s| &s.signature.0 == b"OBND")?;
                    decode_bounds(sub.data).ok()
                })
            });
            out.push(Breakable {
                id,
                bounds: bounds.and_then(Result::ok).flatten().unwrap_or_default(),
                position,
                angle,
                scale,
                // Nothing to break: an arrow goes on to stick where it
                // would.
                guarded: true,
            });
        }
        out
    }

    /// The model `id` has taken by the damage done to it.
    pub fn damaged_model(&self, id: GlobalFormId) -> Option<String> {
        let mut st = lock(&self.shared);
        let (def, last) = st.last_stage(id)?;
        (def.data.stages[..=last].iter().rev()).find_map(|s| s.model.clone())
    }

    /// `GetCurrentDestructionStage`.
    pub fn destruction_stage(&self, id: GlobalFormId) -> i32 {
        (lock(&self.shared).last_stage(id))
            .map_or(-1, |(def, i)| i32::from(def.data.stages[i].damage_stage))
    }

    /// `OnHit` to the object's scripts, and its damage.
    pub fn hit_object(&mut self, id: GlobalFormId, hit: ObjectHit) {
        let args = vec![
            self.activator_value(hit.attacker),
            self.activator_value(hit.source),
            Value::None,
            Value::Bool(hit.power),
            Value::Bool(false),
            Value::Bool(hit.bash),
            Value::Bool(false),
        ];
        self.send_event(id, "OnHit", args);
        lock(&self.shared).damage_object(id, hit.damage, true);
        self.sync_destruction();
    }

    /// Sends the stage changes to the objects' scripts.
    pub(crate) fn sync_destruction(&mut self) -> usize {
        let changed = std::mem::take(&mut lock(&self.shared).destruction.changed);
        changed
            .into_iter()
            .map(|(id, old, new)| {
                let args = vec![Value::Int(old), Value::Int(new)];
                self.send_event(id, "OnDestructionStageChanged", args)
            })
            .sum()
    }
}

type Res = Result<Value, String>;

fn damage_object(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    if st.loaded_refs.contains(&id) {
        st.damage_object(id, float(c, 0, 0.0), false);
    }
    Ok(Value::None)
}

fn current_stage(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let stage = st
        .last_stage(id)
        .map(|(def, i)| def.data.stages[i].damage_stage);
    Ok(Value::Int(stage.map_or(-1, i32::from)))
}

fn clear_destruction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    st.clear_wreck(id);
    if let Some(r) = st.reference(id) {
        r.destroyed = false;
    }
    Ok(Value::None)
}

fn set_actor_cause(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let causes = &mut st.destruction.causes;
    match form_arg(c, 0) {
        // Full, one that has a cause still takes another.
        Some(actor) if causes.len() < MAX_WRECKS || causes.contains_key(&id) => {
            causes.insert(id, actor);
        }
        Some(_) => {}
        None => {
            causes.remove(&id);
        }
    }
    Ok(Value::None)
}

pub(crate) fn lookup(ty: &str, function: &str) -> Option<Native> {
    Some(match (ty, function) {
        ("ObjectReference", "DamageObject") => damage_object,
        ("ObjectReference", "GetCurrentDestructionStage") => current_stage,
        ("ObjectReference", "ClearDestruction") => clear_destruction,
        ("ObjectReference", "SetActorCause") => set_actor_cause,
        _ => return None,
    })
}
