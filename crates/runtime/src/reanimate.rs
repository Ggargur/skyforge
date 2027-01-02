//! Reanimation: a corpse with a Reanimate effect on it lives again, for
//! the caster, until the effect ends; then it dies again. The effect on
//! the corpse is all there is to save (`MAGI`): what is kept here is an
//! index of those effects.
//!
//! The magnitude is the highest level raised, a caster has one summoned
//! or raised creature at a time, and a body turns to ash at its second
//! death unless a thrall, a staff or the Ritual Stone raised it (UESP
//! "Skyrim:Reanimate", <https://en.uesp.net/wiki/Skyrim:Reanimate>). The
//! ash comes from the spells' own script (`ReanimateAshPile`, on a
//! second effect), which asks `IsCommandedActor`. Decapitated bodies are
//! not raised (the same page), nor is one with an ash pile.
//!
//! TODO(unverified): that a raised body has its full health, as
//! `Resurrect` gives it.

use sky_loadorder::GlobalFormId;
use sky_records::magic::archetype;

use crate::magic::MagicItem;
use crate::runtime::Runtime;
use crate::state::State;

/// A raised actor: the effect that holds it up and who it serves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Raised {
    pub effect: u32,
    pub caster: GlobalFormId,
}

impl State {
    /// Whether the corpse `id` can be raised.
    pub(crate) fn can_be_raised(&mut self, id: GlobalFormId) -> bool {
        id != self.player
            && self.reference(id).is_some_and(|r| r.dead)
            && !self.is_beheaded(id)
            && self.bodies.get(&id).is_none_or(|b| b.pile.is_none())
    }

    /// The Reanimate effect `effect` of `caster` went on the corpse `id`.
    pub(crate) fn raise(&mut self, id: GlobalFormId, caster: GlobalFormId, effect: u32) {
        // One that raises itself (`dunReanimateSelf`, on skeletons) only
        // wakes: nobody's summon, and it does not die with the effect.
        // TODO(unverified): that the original keeps it up.
        if id != caster {
            self.magic.raised.insert(id, Raised { effect, caster });
        }
        self.resurrect(id);
    }

    /// The effect with id `effect` ended: whoever it held up dies.
    pub(crate) fn raise_ended(&mut self, effect: u32) {
        let held = self.magic.raised.iter().find(|(_, r)| r.effect == effect);
        let Some(id) = held.map(|(&id, _)| id) else {
            return;
        };
        self.magic.raised.remove(&id);
        // (Nothing happens to one that is dead already.)
        self.die(id, None);
    }
}

impl Runtime {
    /// Ends the invisibility on `actor`: it activated, attacked or used
    /// magic.
    pub fn break_invisibility(&mut self, actor: GlobalFormId) {
        crate::natives::lock(&self.shared).break_invisibility(actor);
    }

    /// Ends Become Ethereal on `actor`: it attacked or activated (UESP
    /// "Skyrim:Become Ethereal": fighting, opening a container or
    /// talking ends the shout).
    pub fn end_ethereal(&mut self, actor: GlobalFormId) {
        crate::natives::lock(&self.shared).end_ethereal(actor);
    }

    /// The actors with an invisibility on them.
    pub fn invisible_actors(&self) -> Vec<GlobalFormId> {
        let st = crate::natives::lock(&self.shared);
        st.magic.unseen.values().copied().collect()
    }

    /// Whether `item`, cast by `caster`, would raise the corpse `id`: it
    /// can be raised, and the spell's level and conditions allow it.
    pub fn would_raise(&self, item: &MagicItem, caster: GlobalFormId, id: GlobalFormId) -> bool {
        let mut st = crate::natives::lock(&self.shared);
        if !st.can_be_raised(id) {
            return false;
        }
        let level = st.level_for_magic(id) as f32;
        let (by, dual) = (Some(caster), item.dual_cast);
        item.effects
            .iter()
            .filter(|e| e.def.archetype == archetype::REANIMATE && level <= e.magnitude)
            .any(|e| {
                st.conditions_pass(id, by, &e.conditions, dual)
                    && st.conditions_pass(id, by, &e.def.conditions, dual)
            })
    }

    /// The raised actors and who each serves, by actor.
    pub fn raised(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        let st = crate::natives::lock(&self.shared);
        let list = st.magic.raised.iter();
        list.map(|(&id, r)| (id, r.caster)).collect()
    }

    /// Who the raised `id` serves.
    pub fn raised_by(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        let st = crate::natives::lock(&self.shared);
        st.magic.raised.get(&id).map(|r| r.caster)
    }

    /// Ends the effect that holds `id` up (its caster raised or summoned
    /// another, or is gone).
    pub fn end_reanimation(&mut self, id: GlobalFormId) {
        let mut st = crate::natives::lock(&self.shared);
        if let Some(effect) = st.magic.raised.get(&id).map(|r| r.effect) {
            st.dispel_where(id, |e| e.id == effect);
        }
    }
}
