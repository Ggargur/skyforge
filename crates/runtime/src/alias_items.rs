//! What a quest alias gives: the items of its `CNTO`, added to the
//! reference placed in it (CK wiki "Quest Alias Tab",
//! <https://ck.uesp.net/wiki/Quest_Alias_Tab>: added when the reference is
//! placed into the alias, and not taken back when it leaves). And what an
//! alias creates from a leveled list: one rolled item.
//!
//! A reference is given once while it stays in the alias: forcing the same
//! one again, or a load, gives nothing. Leaving and coming back is a new
//! placement and gives again, as followers hired anew gather hunting bows
//! (players' reports, UESP "Skyrim talk:Followers").
//!
//! TODO(unverified): that no `OnItemAdded` is sent, and that only playable
//! items are given (as of what a record puts in an actor).

use sky_loadorder::GlobalFormId;

use crate::items::hash;
use crate::quest::QuestDef;
use crate::state::State;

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
        let Some(a) = self.aliases.get(slot) else {
            return;
        };
        let (id, filled, gave) = (a.id, a.filled, a.gave);
        let Some(r) = filled.filter(|_| !gave) else {
            return;
        };
        let has_items = def
            .aliases
            .iter()
            .any(|a| a.id == id && !a.items.is_empty());
        if !has_items || !self.holds_items(r) {
            return;
        }
        self.aliases[slot].gave = true;
        for (form, count) in self.alias_items(slot, def) {
            self.give_quietly(r, form, count, 0);
        }
    }

    /// The aliases whose reference a save says had its items. A save from
    /// before this was kept says none, and the port gave none then: each
    /// filled alias of a running quest gives now what its reference does
    /// not have already. Not to the player: only `MQ101` gives him
    /// anything, the prisoner's clothes, long taken from him by then.
    pub(crate) fn restore_alias_items(&mut self, given: &[(GlobalFormId, u32)]) {
        for key in given {
            if let Some(&slot) = self.alias_index.get(key) {
                self.aliases[slot].gave = true;
            }
        }
        for slot in 0..self.aliases.len() {
            let a = &self.aliases[slot];
            let (quest, id, gave) = (a.quest, a.id, a.gave);
            let Some(r) = a.filled.filter(|&r| !gave && r != self.player) else {
                continue;
            };
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            let Some(def) = self.quest_def(quest) else {
                continue;
            };
            let has_items = def
                .aliases
                .iter()
                .any(|a| a.id == id && !a.items.is_empty());
            if !has_items || !self.holds_items(r) {
                continue;
            }
            self.aliases[slot].gave = true;
            for (form, count) in self.alias_items(slot, &def) {
                if self.peek_count(r, &[form]) == 0 {
                    self.give_quietly(r, form, count, 0);
                }
            }
        }
    }

    /// Of `holder`'s items, those an alias it is in gave it and it still
    /// has: what stays when its inventory is reset (CK wiki "Cell Reset",
    /// <https://ck.uesp.net/wiki/Cell_Reset>).
    pub(crate) fn kept_alias_items(&mut self, holder: GlobalFormId) -> Vec<(GlobalFormId, u32)> {
        let mut out = Vec::new();
        for slot in self.alias_table.holding(holder).to_vec() {
            let a = &self.aliases[slot];
            let quest = a.quest;
            if a.gave
                && let Some(def) = self.quest_def(quest)
            {
                for (form, count) in self.alias_items(slot, &def) {
                    let count = count.min(self.item_count(holder, form));
                    if count > 0 {
                        out.push((form, count));
                    }
                }
            }
        }
        out
    }

    /// What the alias of `slot` gives the reference in it, its leveled
    /// lists rolled: the same for the same game, alias and reference.
    pub(crate) fn alias_items(&mut self, slot: usize, def: &QuestDef) -> Vec<(GlobalFormId, u32)> {
        let Some(a) = self.aliases.get(slot) else {
            return Vec::new();
        };
        let (quest, id, Some(r)) = (a.quest, a.id, a.filled) else {
            return Vec::new();
        };
        let Some(alias) = def.aliases.iter().find(|a| a.id == id) else {
            return Vec::new();
        };
        let seed = hash(self.inventories.seed ^ r.0 ^ quest.0.rotate_left(24) ^ u64::from(id));
        let level = self.roll_level(Some(r));
        self.roll_items(&alias.items, level, seed)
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
