//! Quest objects: what a reference alias with the flag Quest Object holds
//! is the quest's while the alias holds it (CK wiki "Quest Alias Tab",
//! <https://ck.uesp.net/wiki/Quest_Alias_Tab>). Nothing is kept for it:
//! an inventory holds the reference ([`crate::items`]) and the alias
//! holds it too, so an alias that lets go, or a quest that stops, ends
//! it.
//!
//! An inventory counts items by form, so where an alias's reference is
//! one of several of a form, as many of them as such references stand for
//! are quest objects. A stolen mark on such a stack is taken to be the
//! quest objects', and a quest object is the last to leave.
//!
//! What it means:
//! - The player cannot drop or sell it, store it in a container or give
//!   it to a follower ("Quest Alias Tab"; the message is the game's
//!   `sDropQuestItemWarning`). A container in an alias of the same quest
//!   that is a Quest Object too takes it ("Quest Alias Tab"), and he can
//!   not eat it (`sNoEatQuestItem`).
//! - It weighs nothing, though its card says otherwise (UESP
//!   "Skyrim:Quest Items", <https://en.uesp.net/wiki/Skyrim:Quest_Items>).
//! - A jail does not take it, stolen or not (UESP "Skyrim:Dungeon
//!   Delving (Jarl - Caves)"). `RemoveAllItems` leaves it unless `abRemoveQuestItems` (CK
//!   wiki "RemoveAllItems - ObjectReference"); a script that names it
//!   takes it ([`crate::items`]).
//! - It can still be picked from a pocket, and put into one: UESP
//!   "Skyrim:The Jagged Crown (Imperial)" has the crown reverse
//!   pickpocketed "even though the Crown is marked as a quest item".

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_records::quest::{ALIAS_QUEST_OBJECT, AliasKind};

use crate::Runtime;
use crate::natives::lock;
use crate::state::State;

impl State {
    /// The quests whose Quest Object aliases hold `r`.
    fn object_quests(&self, r: GlobalFormId) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.alias_table
            .holding(r)
            .iter()
            .filter_map(|&slot| self.aliases.get(slot))
            .filter(|a| a.kind == AliasKind::Reference && a.flags & ALIAS_QUEST_OBJECT != 0)
            .map(|a| a.quest)
    }

    /// Whether an alias makes the reference `r` a quest object now.
    pub(crate) fn is_quest_ref(&self, r: GlobalFormId) -> bool {
        self.object_quests(r).next().is_some()
    }

    /// The quest objects among the references `holder` holds.
    fn quest_refs(&self, holder: GlobalFormId) -> Vec<GlobalFormId> {
        (self.inventories.held.iter())
            .filter(|&(&r, &h)| h == holder && self.is_quest_ref(r))
            .map(|(&r, _)| r)
            .collect()
    }

    /// How many of each form in `holder`'s inventory are quest objects
    /// (what [`crate::inventory::Inventory::quest`] says).
    pub(crate) fn quest_objects(&mut self, holder: GlobalFormId) -> BTreeMap<GlobalFormId, u32> {
        self.bound_items(holder, None)
    }

    /// How many of `holder`'s `form` are quest objects.
    pub(crate) fn quest_count(&mut self, holder: GlobalFormId, form: GlobalFormId) -> u32 {
        self.quest_objects(holder).get(&form).copied().unwrap_or(0)
    }

    /// The quest objects of `holder` that may not go to `into`.
    fn bound_items(
        &mut self,
        holder: GlobalFormId,
        into: Option<GlobalFormId>,
    ) -> BTreeMap<GlobalFormId, u32> {
        let mut out: BTreeMap<GlobalFormId, u32> = BTreeMap::new();
        // Most who are asked about carry nothing of their own yet.
        if !self.inventories.by_holder.contains_key(&holder) {
            return out;
        }
        for r in self.quest_refs(holder) {
            let takes = into.is_some_and(|c| {
                (self.object_quests(c)).any(|q| self.object_quests(r).any(|of| of == q))
            });
            let Some(form) = self.reference(r).and_then(|s| s.base) else {
                continue;
            };
            if takes {
                continue;
            }
            let count = self.stack_size(r);
            let n = out.entry(form).or_insert(0);
            *n = n.saturating_add(count);
        }
        out.retain(|&form, n| {
            *n = (*n).min(self.item_count(holder, form));
            *n > 0
        });
        out
    }

    /// The last of `form` that `holder` had was destroyed: the quest
    /// objects among its references go with it, so that the next one of
    /// the form it gets is not taken for one. They stay in no inventory,
    /// disabled, as a spent one a script names does.
    pub(crate) fn spend_quest_refs(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        for r in self.quest_refs(holder) {
            if self.reference(r).and_then(|s| s.base) != Some(form) {
                continue;
            }
            self.inventories.held.remove(&r);
            if let Some(s) = self.reference(r) {
                s.disabled = true;
                s.enable_parent = None;
            }
            self.note_enable_flip(r);
        }
    }

    /// How many of `count` of `form` the player may part with: into
    /// `into`, a container, or else dropped, sold or given.
    pub(crate) fn player_may_part(
        &mut self,
        form: GlobalFormId,
        count: u32,
        into: Option<GlobalFormId>,
    ) -> u32 {
        let me = self.player;
        let into = into.filter(|&c| self.is_container(c));
        let bound = self.bound_items(me, into).get(&form).copied().unwrap_or(0);
        count.min(self.item_count(me, form).saturating_sub(bound))
    }

    /// Whether `r` is a container, not an actor.
    fn is_container(&mut self, r: GlobalFormId) -> bool {
        let base = self
            .reference(r)
            .filter(|s| s.signature != *b"ACHR")
            .and_then(|s| s.base);
        base.is_some_and(|b| self.world.container_info(b).is_some())
    }
}

impl Runtime {
    /// How many of `count` of `form` the player may part with: into the
    /// container `into`, or else dropped or given away
    /// (`quest_objects.rs`). Never more than he has.
    pub fn player_may_part(
        &mut self,
        form: GlobalFormId,
        count: u32,
        into: Option<GlobalFormId>,
    ) -> u32 {
        lock(&self.shared).player_may_part(form, count, into)
    }
}
