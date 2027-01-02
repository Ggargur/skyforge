//! What a quest alias gives: the items of its `CNTO`, added to the
//! reference placed in it (CK wiki "Quest Alias Tab",
//! <https://ck.uesp.net/wiki/Quest_Alias_Tab>: added when the reference is
//! placed into the alias, and not taken back when it leaves). And what an
//! alias creates from a leveled list: one rolled item.
//!
//! A reference is given once while it stays in the alias: forcing the same
//! one again, or a load, gives nothing. Leaving and coming back is a new
//! placement and gives again, as followers hired anew gather hunting bows
//! (a talk page: UESP "Skyrim talk:Aela the Huntress/Archive 1",
//! <https://en.uesp.net/wiki/Skyrim_talk:Aela_the_Huntress/Archive_1>).
//!
//! Items that are not playable are given too: a follower's hunting bow and
//! iron arrows are such, which the inventory does not show (UESP
//! "Skyrim:Followers", <https://en.uesp.net/wiki/Skyrim:Followers>).
//!
//! TODO(unverified): that no `OnItemAdded` is sent.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use crate::inventory::MAX_COUNT;
use crate::items::hash;
use crate::quest::QuestDef;
use crate::state::State;

/// The most different items one alias gives, and a save lists for it.
pub const MAX_GIFT_FORMS: usize = 1024;

/// What the reference in alias `alias` of `quest` was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasGift {
    pub quest: GlobalFormId,
    pub alias: u32,
    pub items: Vec<(GlobalFormId, u32)>,
}

impl State {
    /// Gives the reference in alias slot `slot` the alias's items, unless
    /// it has had them.
    pub(crate) fn give_alias_items(&mut self, slot: usize) {
        let Some(quest) = self.aliases.get(slot).map(|a| a.quest) else {
            return;
        };
        // A stopped quest's aliases are filled anew when it starts.
        if !self.quests.get(&quest).is_some_and(|q| q.running) {
            return;
        }
        if let Some(def) = self.quest_def(quest) {
            self.give_alias_items_of(slot, &def);
        }
    }

    /// [`State::give_alias_items`] of a quest with definition `def`,
    /// running or about to be.
    pub(crate) fn give_alias_items_of(&mut self, slot: usize, def: &QuestDef) {
        if let Some((r, items)) = self.gift_of(slot, def) {
            for (form, count) in items {
                self.give_quietly(r, form, count, 0);
            }
        }
    }

    /// The reference in alias `slot` and what it is now to be given, noted
    /// as given: none when it has had it, the alias gives nothing or the
    /// reference has no inventory. Leveled lists are rolled, the same for
    /// the same game, alias and reference.
    fn gift_of(
        &mut self,
        slot: usize,
        def: &QuestDef,
    ) -> Option<(GlobalFormId, Vec<(GlobalFormId, u32)>)> {
        let a = self.aliases.get(slot)?;
        let (quest, id, r) = (a.quest, a.id, a.filled.filter(|_| a.gave.is_none())?);
        let alias = def.aliases.iter().find(|a| a.id == id)?;
        if alias.items.is_empty() || !self.holds_items(r) {
            return None;
        }
        let seed = hash(self.inventories.seed ^ r.0 ^ quest.0.rotate_left(24) ^ u64::from(id));
        let level = self.roll_level(Some(r));
        let mut items = self.roll_all_items(&alias.items, level, seed);
        items.truncate(MAX_GIFT_FORMS);
        for (_, n) in &mut items {
            *n = (*n).min(MAX_COUNT);
        }
        self.aliases[slot].gave = Some(items.clone());
        Some((r, items))
    }

    /// The aliases a save says had their items. A save from before this was
    /// kept says none, and the port gave none then: each filled alias of a
    /// running quest gives now what its reference does not have already.
    /// Not to the player: only `MQ101` gives him anything, the prisoner's
    /// clothes, long taken from him by then.
    pub(crate) fn restore_alias_items(&mut self, given: &[AliasGift]) {
        for g in given {
            if let Some(&slot) = self.alias_index.get(&(g.quest, g.alias)) {
                self.aliases[slot].gave = Some(g.items.clone());
            }
        }
        for slot in 0..self.aliases.len() {
            let a = &self.aliases[slot];
            let quest = a.quest;
            // Not a second slot of the same alias (a damaged save): the
            // next save would list it twice, which its decoder refuses.
            if self.alias_index.get(&(quest, a.id)) != Some(&slot)
                || a.gave.is_some()
                || a.filled.is_none_or(|r| r == self.player)
                || !self.quests.get(&quest).is_some_and(|q| q.running)
            {
                continue;
            }
            let Some(def) = self.quest_def(quest) else {
                continue;
            };
            if let Some((r, items)) = self.gift_of(slot, &def) {
                for (form, count) in items {
                    if self.peek_count(r, &[form]) == 0 {
                        self.give_quietly(r, form, count, 0);
                    }
                }
            }
        }
    }

    /// Of `holder`'s items, those an alias it is in gave it and it still
    /// has: what stays when its inventory is reset (CK wiki "Cell Reset",
    /// <https://ck.uesp.net/wiki/Cell_Reset>).
    pub(crate) fn kept_alias_items(&self, holder: GlobalFormId) -> Vec<(GlobalFormId, u32)> {
        let mut kept = BTreeMap::new();
        for &slot in self.alias_table.holding(holder) {
            for &(form, count) in self.aliases[slot].gave.iter().flatten() {
                let n: &mut u32 = kept.entry(form).or_insert(0);
                *n = n.saturating_add(count);
            }
        }
        kept.into_iter()
            .map(|(form, n)| (form, n.min(self.item_count(holder, form))))
            .filter(|&(_, n)| n > 0)
            .collect()
    }

    /// What an alias creates of `object` at the reference `at`: the object
    /// itself, or, of a leveled item list, the first item it rolls and how
    /// many. None when the list rolls nothing.
    pub(crate) fn object_to_create(
        &mut self,
        object: GlobalFormId,
        at: Option<GlobalFormId>,
    ) -> Option<(GlobalFormId, u32)> {
        if self.world.leveled_items(object).is_none() {
            return Some((object, 1));
        }
        // By the number the new reference will have, so that each rolls
        // its own.
        let next = u64::from(self.lookups.created) + 1;
        let seed = hash(self.inventories.seed ^ object.0 ^ next.rotate_left(40));
        let level = self.roll_level(at);
        self.roll_items(&[(object, 1)], level, seed)
            .first()
            .copied()
    }

    /// The level lists are rolled at for `r`: its encounter zone's, else
    /// the player's.
    fn roll_level(&mut self, r: Option<GlobalFormId>) -> u16 {
        match r.filter(|&r| r != self.player) {
            Some(r) => self.world.look_level(r),
            None => self.player_level(),
        }
    }
}
