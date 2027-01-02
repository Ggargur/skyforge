//! What makes a copy of a stack its own: its improvement
//! ([`crate::smithing`]; a soul gem's trapped soul) and the charge used
//! of its enchantment. Both stay on one copy and go where the copy goes.
//!
//! A holder's copies of a form are a list by place; the places past its
//! end are plain copies, full. The hands hold the first places: the
//! right one (or the only one) place 0, the left one place 1 when both
//! hold the form. The places no hand holds are kept best quality first,
//! so what is equipped next is the best one. An item worn or a weapon
//! equipped in no hand is place 0.
//!
//! Items leave a holder worst quality first, among equals those no hand
//! holds (the port's rule; TODO(unverified) which copy the original's
//! scripts take).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use crate::crafting::MAX_CREATED;
use crate::magic::{HAND_LEFT, HAND_RIGHT};
use crate::state::State;

/// One copy of an item.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ItemCopy {
    /// Its quality level (0: not improved).
    pub quality: u16,
    /// The charge used of its enchantment.
    pub used: f32,
}

/// Whether the hands hold `form` in the left one only, and in both.
fn hands_with(hands: [Option<GlobalFormId>; 2], form: GlobalFormId) -> (bool, bool) {
    let [l, r] = hands.map(|h| h == Some(form));
    (l && !r, l && r)
}

impl State {
    fn copies(&self, holder: GlobalFormId, form: GlobalFormId) -> &[ItemCopy] {
        self.crafting
            .copies
            .get(&(holder, form))
            .map_or(&[], Vec::as_slice)
    }

    /// The quality levels of `holder`'s improved `form`s, best first.
    pub fn tempered(&self, holder: GlobalFormId, form: GlobalFormId) -> Vec<u16> {
        let mut q: Vec<u16> = self
            .copies(holder, form)
            .iter()
            .map(|c| c.quality)
            .filter(|&q| q > 0)
            .collect();
        q.sort_unstable_by_key(|&q| Reverse(q));
        q
    }

    /// The quality level of `holder`'s best `form` (0: not improved).
    pub fn best_temper(&self, holder: GlobalFormId, form: GlobalFormId) -> u16 {
        let copies = self.copies(holder, form).iter();
        copies.map(|c| c.quality).max().unwrap_or(0)
    }

    /// The quality of the second copy of each of `holder`'s stacks: what
    /// a left hand takes while the right one holds the form.
    pub fn second_tempers(&self, holder: GlobalFormId) -> BTreeMap<GlobalFormId, u16> {
        self.crafting
            .copies
            .range((holder, GlobalFormId::NULL)..)
            .take_while(|((h, _), _)| *h == holder)
            .filter_map(|(&(_, f), c)| Some((f, c.get(1)?.quality)))
            .collect()
    }

    /// The quality `holder`'s row of `form` shows: of the copy worn or in
    /// the right (or only) hand, else of the best one.
    pub(crate) fn shown_temper(&self, holder: GlobalFormId, form: GlobalFormId) -> u16 {
        if self.held_places(holder, form) > 0 {
            self.copies(holder, form).first().map_or(0, |c| c.quality)
        } else {
            self.best_temper(holder, form)
        }
    }

    /// How many places of `form` are held: the hands holding it, or one
    /// when it is equipped in none.
    fn held_places(&self, holder: GlobalFormId, form: GlobalFormId) -> usize {
        let Some(inv) = self.inventories.by_holder.get(&holder) else {
            return 0;
        };
        match inv.hands.iter().filter(|&&h| h == Some(form)).count() {
            0 => usize::from(inv.equipped.contains(&form)),
            n => n,
        }
    }

    /// The place of the copy of `form` in `holder`'s `hand`.
    fn place_in(&self, holder: GlobalFormId, form: GlobalFormId, hand: usize) -> usize {
        let both = self
            .inventories
            .by_holder
            .get(&holder)
            .is_some_and(|i| hands_with(i.hands, form).1);
        usize::from(hand == HAND_LEFT && both)
    }

    /// Changes `holder`'s list of `form` and puts it in order: no more
    /// places than items, those not held best first, no plain ones at
    /// the end.
    fn edit_copies(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        edit: impl FnOnce(&mut Vec<ItemCopy>),
    ) {
        let key = (holder, form);
        let count = self.item_count(holder, form) as usize;
        let held = self.held_places(holder, form);
        let map = &mut self.crafting.copies;
        if map.len() >= MAX_CREATED && !map.contains_key(&key) {
            return;
        }
        let mut list = map.remove(&key).unwrap_or_default();
        edit(&mut list);
        let held = held.min(list.len());
        list[held..].sort_by_key(|c| Reverse(c.quality));
        list.truncate(count);
        while list.last() == Some(&ItemCopy::default()) {
            list.pop();
        }
        if !list.is_empty() {
            map.insert(key, list);
        }
    }

    /// Puts `holder`'s list of `form` in order again.
    pub(crate) fn settle_copies(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        if self.crafting.copies.contains_key(&(holder, form)) {
            self.edit_copies(holder, form, |_| ());
        }
    }

    /// The hands of `holder` held `before`: the copy a hand keeps holding
    /// stays in that hand.
    pub(crate) fn copies_follow_hands(
        &mut self,
        holder: GlobalFormId,
        before: [Option<GlobalFormId>; 2],
    ) {
        let now = self
            .inventories
            .by_holder
            .get(&holder)
            .map_or([None; 2], |i| i.hands);
        let forms = [before[HAND_LEFT], before[HAND_RIGHT], now[0], now[1]];
        for (n, form) in forms.iter().enumerate() {
            let Some(form) = *form else {
                continue;
            };
            if forms[..n].contains(&Some(form))
                || !self.crafting.copies.contains_key(&(holder, form))
            {
                continue;
            }
            let (left, both) = hands_with(before, form);
            let (left_now, both_now) = hands_with(now, form);
            // The one in the left hand is first alone, second of two.
            let swap = (left && both_now) || (both && left_now);
            self.edit_copies(holder, form, |list| {
                if swap {
                    list.resize(list.len().max(2), ItemCopy::default());
                    list.swap(0, 1);
                }
            });
        }
    }

    /// Sets the quality of one of `holder`'s `form`s: the worst one
    /// below the rest, one held first.
    pub(crate) fn add_temper(&mut self, holder: GlobalFormId, form: GlobalFormId, quality: u16) {
        let count = self.item_count(holder, form) as usize;
        if count == 0 || quality == 0 {
            return;
        }
        let held = self.held_places(holder, form);
        self.edit_copies(holder, form, |list| {
            let places = (list.len().max(held) + 1).min(count);
            list.resize(places.max(list.len()), ItemCopy::default());
            let worst = (0..list.len()).min_by_key(|&i| (list[i].quality, i >= held, i));
            if let Some(i) = worst {
                list[i].quality = quality;
            }
        });
    }

    /// Takes `n` of the copies of `form`, of which `holder` had `had`
    /// (its count is already the one left), into `popped`.
    pub(crate) fn pop_copies(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        had: u32,
        n: u32,
    ) {
        if !self.crafting.copies.contains_key(&(holder, form)) {
            return;
        }
        let had = had as usize;
        let held = self.held_places(holder, form).min(had);
        let Some(mut list) = self.crafting.copies.remove(&(holder, form)) else {
            return;
        };
        // Plain ones past the list and the hands go first.
        let n = (n as usize).saturating_sub(had.saturating_sub(list.len().max(held)));
        list.resize(list.len().max(held), ItemCopy::default());
        let mut order: Vec<usize> = (0..list.len()).collect();
        order.sort_by_key(|&i| (list[i].quality, i < held, Reverse(i)));
        let mut gone = vec![false; list.len()];
        for &i in order.iter().take(n) {
            gone[i] = true;
        }
        let mut gone = gone.into_iter();
        let (out, kept): (Vec<_>, Vec<_>) =
            list.into_iter().partition(|_| gone.next().unwrap_or(false));
        let popped = out.into_iter().filter(|c| *c != ItemCopy::default());
        self.crafting.popped.extend(popped);
        self.edit_copies(holder, form, |list| *list = kept);
    }

    /// Gives what the last `take` popped to `holder`'s `form`, `given`
    /// of which it just got.
    pub(crate) fn give_popped(&mut self, holder: GlobalFormId, form: GlobalFormId, given: u32) {
        let mut popped = std::mem::take(&mut self.crafting.popped);
        popped.truncate(given as usize);
        if popped.is_empty() {
            return;
        }
        let before = self.item_count(holder, form).saturating_sub(given) as usize;
        let held = self.held_places(holder, form).min(before);
        self.edit_copies(holder, form, |list| {
            list.resize(list.len().max(held), ItemCopy::default());
            list.extend(popped);
        });
    }

    /// Takes the soul (or the improvement) of the best `form`.
    pub(crate) fn empty_best(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        if self.crafting.copies.contains_key(&(holder, form)) {
            self.edit_copies(holder, form, |list| {
                list.remove(0);
            });
        }
    }

    /// Forgets the copies of all `holder` has (its inventory is emptied,
    /// or it is no more).
    pub(crate) fn forget_item_state(&mut self, holder: GlobalFormId) {
        self.crafting.copies.retain(|&(h, _), _| h != holder);
    }

    /// Puts a save's copies back, after its inventories. A save from
    /// before the list holds quality levels by holder and form, and one
    /// used charge: of the first place, the worn one or else the first.
    pub(crate) fn restore_copies(
        &mut self,
        copies: &[(GlobalFormId, GlobalFormId, Vec<ItemCopy>)],
        tempered: &[(GlobalFormId, GlobalFormId, Vec<u16>)],
        charges: &[(GlobalFormId, GlobalFormId, f32)],
    ) {
        let fine = |used: f32| if used.is_finite() { used.max(0.0) } else { 0.0 };
        let map = &mut self.crafting.copies;
        map.clear();
        for (h, f, q) in tempered.iter().take(MAX_CREATED) {
            let list = q.iter().map(|&quality| ItemCopy { quality, used: 0.0 });
            map.insert((*h, *f), list.collect());
        }
        for &(h, f, used) in charges.iter().take(MAX_CREATED) {
            let list = map.entry((h, f)).or_default();
            list.resize(list.len().max(1), ItemCopy::default());
            list[0].used = fine(used);
        }
        for (h, f, list) in copies.iter().take(MAX_CREATED) {
            let list = list.iter().map(|c| ItemCopy {
                used: fine(c.used),
                ..*c
            });
            map.insert((*h, *f), list.collect());
        }
        // No more stacks than a save may hold, and only what is carried.
        while map.len() > MAX_CREATED {
            map.pop_last();
        }
        let keys: Vec<_> = map.keys().copied().collect();
        for (h, f) in keys {
            self.settle_copies(h, f);
        }
    }

    // -------------------------------------------------------- charges

    /// The charge left in `holder`'s `weapon` of `capacity`, the one in
    /// its right hand (or its first).
    pub fn weapon_charge(&self, holder: GlobalFormId, weapon: GlobalFormId, capacity: f32) -> f32 {
        self.hand_charge(holder, HAND_RIGHT, weapon, capacity)
    }

    /// [`State::weapon_charge`] of the one in `hand`.
    pub fn hand_charge(
        &self,
        holder: GlobalFormId,
        hand: usize,
        weapon: GlobalFormId,
        capacity: f32,
    ) -> f32 {
        let place = self.place_in(holder, weapon, hand);
        let used = self
            .copies(holder, weapon)
            .get(place)
            .map_or(0.0, |c| c.used);
        (capacity - used).max(0.0)
    }

    /// Takes `cost` from the charge of `holder`'s `weapon` of `capacity`;
    /// false (and nothing taken) when it holds less.
    pub fn use_charge(
        &mut self,
        holder: GlobalFormId,
        weapon: GlobalFormId,
        capacity: f32,
        cost: f32,
    ) -> bool {
        self.use_hand_charge(holder, HAND_RIGHT, weapon, capacity, cost)
    }

    /// [`State::use_charge`] of the one in `hand`.
    pub fn use_hand_charge(
        &mut self,
        holder: GlobalFormId,
        hand: usize,
        weapon: GlobalFormId,
        capacity: f32,
        cost: f32,
    ) -> bool {
        let cost = cost.max(0.0);
        if self.hand_charge(holder, hand, weapon, capacity) < cost {
            return false;
        }
        let place = self.place_in(holder, weapon, hand);
        if cost > 0.0 && place < self.item_count(holder, weapon) as usize {
            self.edit_copies(holder, weapon, |list| {
                list.resize(list.len().max(place + 1), ItemCopy::default());
                list[place].used += cost;
            });
        }
        true
    }

    /// The most used of `holder`'s copies of `weapon`: its place and the
    /// charge used (above 0). Held ones first among equals.
    pub(crate) fn most_used(
        &self,
        holder: GlobalFormId,
        weapon: GlobalFormId,
    ) -> Option<(usize, f32)> {
        let list = self.copies(holder, weapon).iter().enumerate();
        list.filter(|(_, c)| c.used > 0.0)
            .min_by(|a, b| b.1.used.total_cmp(&a.1.used))
            .map(|(i, c)| (i, c.used))
    }

    /// Sets the charge used of the copy at `place`.
    pub(crate) fn set_used(
        &mut self,
        holder: GlobalFormId,
        weapon: GlobalFormId,
        place: usize,
        used: f32,
    ) {
        self.edit_copies(holder, weapon, |list| {
            if let Some(c) = list.get_mut(place) {
                c.used = used.max(0.0);
            }
        });
    }
}
