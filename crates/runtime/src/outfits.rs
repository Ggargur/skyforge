//! `Actor.SetOutfit(akOutfit, abSleepOutfit)`: it changes "the default or
//! sleep outfit" of an actor (CK wiki "SetOutfit - Actor",
//! <https://ck.uesp.net/wiki/SetOutfit_-_Actor>; an outfit is what an
//! actor wears, "Outfit", <https://ck.uesp.net/wiki/Outfit>).
//!
//! - The default outfit: the pieces of the one before (the record's, or an
//!   earlier script's) leave the inventory, one for one, and the new one's
//!   are given, rolled at the actor's level, and put on, in place of the
//!   armor worn on their slots. What else it carries stays.
//!   TODO(unverified): that the original takes the old pieces away, rather
//!   than leaving them carried.
//! - It stands for the record's from then on: what fills the inventory
//!   again (a cell reset, a respawn) gives these pieces. TODO(unverified):
//!   whether a reset gives the record's outfit back.
//! - The sleep outfit is kept and shows nothing: no actor changes clothes
//!   to sleep here.
//! - The player's clothes are its own equipment: nothing happens.
//!   TODO(unverified). The shipped scripts only dress others.
//! - No outfit (None) does nothing. TODO(unverified).
//!
//! The host dresses the actor from [`Runtime::outfit_pieces`], whenever it
//! is loaded.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_world::actors::{ActorRecords, Form};

use crate::Runtime;
use crate::inventory::{MAX_COUNT, next_revision};
use crate::natives::{boolean, form_arg, lock, this_ref};
use crate::state::State;

/// Actors with an outfit of a script's at most.
pub const MAX_OUTFITTED: usize = 1024;
/// Different pieces of one outfit at most.
pub const MAX_PIECES: usize = 64;

/// What scripts set for one actor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Outfitted {
    /// The default outfit.
    outfit: Option<GlobalFormId>,
    sleep: Option<GlobalFormId>,
    /// What `outfit` gave.
    pieces: Vec<(GlobalFormId, u32)>,
}

/// What scripts set for one actor, in a save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutfitSnapshot {
    pub actor: GlobalFormId,
    pub outfit: Option<GlobalFormId>,
    pub sleep: Option<GlobalFormId>,
    /// Sorted by form.
    pub pieces: Vec<(GlobalFormId, u32)>,
}

/// Whether a save may hold `list`: what a decoder refuses.
pub(crate) fn check(list: &[OutfitSnapshot]) -> Result<(), String> {
    if list.len() > MAX_OUTFITTED || list.windows(2).any(|w| w[0].actor >= w[1].actor) {
        return Err("too many outfits, or an actor with two".into());
    }
    let bad = |p: &[(GlobalFormId, u32)]| {
        p.len() > MAX_PIECES
            || p.windows(2).any(|w| w[0].0 >= w[1].0)
            || p.iter().any(|&(_, n)| n == 0 || n > MAX_COUNT)
    };
    if list.iter().any(|o| bad(&o.pieces)) {
        return Err("an outfit of pieces no game gives".into());
    }
    Ok(())
}

pub(crate) fn snapshot(map: &BTreeMap<GlobalFormId, Outfitted>) -> Vec<OutfitSnapshot> {
    map.iter()
        .map(|(&actor, o)| OutfitSnapshot {
            actor,
            outfit: o.outfit,
            sleep: o.sleep,
            pieces: o.pieces.clone(),
        })
        .collect()
}

pub(crate) fn restore(list: &[OutfitSnapshot]) -> BTreeMap<GlobalFormId, Outfitted> {
    list.iter()
        .take(MAX_OUTFITTED)
        .map(|o| {
            let pieces = o.pieces.iter().copied().take(MAX_PIECES);
            let outfitted = Outfitted {
                outfit: o.outfit,
                sleep: o.sleep,
                pieces: pieces.filter(|p| p.1 > 0).collect(),
            };
            (o.actor, outfitted)
        })
        .collect()
}

impl State {
    /// The pieces of the default outfit a script gave `actor`.
    pub(crate) fn outfit_pieces(&self, actor: GlobalFormId) -> Option<&[(GlobalFormId, u32)]> {
        let o = self.followers.outfits.get(&actor)?;
        o.outfit.map(|_| &o.pieces[..])
    }

    /// Puts on the carried pieces of the outfit a script gave `actor`, and
    /// takes off the armor on their slots. Of two pieces on one slot the
    /// better rated is worn, as the host shows them.
    pub(crate) fn wear_outfit(&mut self, actor: GlobalFormId) {
        let armor = |st: &State, form| match st.world.form(st.base_item(form)) {
            Some(Form::Armor(a)) => Some(a),
            _ => None,
        };
        let mut pieces: Vec<_> = self
            .outfit_pieces(actor)
            .unwrap_or_default()
            .iter()
            .filter(|p| self.item_count(actor, p.0) > 0)
            .filter_map(|p| Some((p.0, armor(self, p.0)?)))
            .collect();
        pieces.sort_by_key(|(_, a)| std::cmp::Reverse((a.rating, a.value)));
        let mut slots = 0;
        pieces.retain(|(_, a)| {
            let free = a.slots & slots == 0;
            slots |= if free { a.slots } else { 0 };
            free
        });
        for form in self.inventory(actor).equipped {
            if !pieces.iter().any(|p| p.0 == form)
                && armor(self, form).is_some_and(|a| a.slots & slots != 0)
            {
                self.set_equipped(actor, form, false);
            }
        }
        for (form, _) in pieces {
            self.set_equipped(actor, form, true);
        }
    }

    fn set_actor_outfit(&mut self, actor: GlobalFormId, outfit: GlobalFormId, sleep: bool) {
        if actor == self.player {
            return;
        }
        let Some((signature, Some(base))) = self.reference(actor).map(|r| (r.signature, r.base))
        else {
            return;
        };
        let outfits = &self.followers.outfits;
        if signature != *b"ACHR"
            || (outfits.len() >= MAX_OUTFITTED && !outfits.contains_key(&actor))
        {
            return;
        }
        let world = self.world.clone();
        let Some(mut pieces) = world.outfit_items(outfit, actor) else {
            return;
        };
        if sleep {
            self.followers.outfits.entry(actor).or_default().sleep = Some(outfit);
            return;
        }
        pieces.truncate(MAX_PIECES);
        // The record's contents first, to take the old pieces out of them.
        self.fill_inventory(actor);
        let old = match self.outfit_pieces(actor) {
            Some(old) => old.to_vec(),
            None => world.record_outfit_items(base, actor),
        };
        for (form, n) in old {
            self.remove_item(actor, form, n);
        }
        for &(form, n) in &pieces {
            if self.item_info(form).is_some_and(|i| i.playable) {
                self.add_item(actor, form, n);
            }
        }
        let o = self.followers.outfits.entry(actor).or_default();
        (o.outfit, o.pieces) = (Some(outfit), pieces);
        self.wear_outfit(actor);
        // The newest of a trade and a script says what it wears.
        self.followers.dressed.remove(&actor);
        // The old pieces are no loss, and the new ones are all on it.
        self.inventories.taken.remove(&actor);
        // Even when nothing carried changed, the look does.
        self.inventories.revision = next_revision();
    }
}

impl Runtime {
    /// The actors a script gave a default outfit, sorted.
    pub fn outfitted_actors(&self) -> Vec<GlobalFormId> {
        let st = lock(&self.shared);
        let all = st.followers.outfits.iter();
        all.filter_map(|(&a, o)| o.outfit.map(|_| a)).collect()
    }

    /// The pieces of the default outfit a script gave `actor`.
    pub fn outfit_pieces(&self, actor: GlobalFormId) -> Option<Vec<(GlobalFormId, u32)>> {
        lock(&self.shared).outfit_pieces(actor).map(<[_]>::to_vec)
    }

    /// Whether a trade dressed `actor` since a script last did.
    pub fn is_dressed(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).followers.dressed.contains(&actor)
    }
}

/// `Actor.SetOutfit`.
pub(crate) fn set_outfit(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    if let Some(outfit) = form_arg(c, 0) {
        st.set_actor_outfit(actor, outfit, boolean(c, 1, false));
    }
    Ok(Value::None)
}
