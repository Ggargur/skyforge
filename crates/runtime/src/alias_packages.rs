//! The AI packages quest aliases give their actors (`ALPC`), and the index
//! of who fills which alias.
//!
//! An actor filling an alias of a running quest has the alias's packages
//! above its own and below a scene's, those of the quest with the higher
//! priority first (CK wiki, "Package Stack"). Within one alias they keep
//! the `ALPC` order. TODO(unverified): quests of equal priority are taken
//! in FormID order, and two aliases of one quest in the quest's alias
//! order.
//!
//! Their conditions and alias places name the aliases of the quest that
//! gave them (TODO(unverified): the package's own `QNAM` owner quest is not
//! read).
//!
//! Nothing of this is saved: the saved aliases rebuild it.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;
use crate::state::State;

/// Alias packages one actor is given at most: hostile data cannot make the
/// list, or finding repeats in it, grow without bound.
const MAX_ALIAS_PACKAGES: usize = 256;

/// One package an alias gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliasPackage {
    /// The quest of the alias.
    pub quest: GlobalFormId,
    pub package: GlobalFormId,
}

/// The alias table's indexes, kept by [`State::fill_slot`].
#[derive(Debug, Default)]
pub(crate) struct AliasIndex {
    /// The slots of each quest.
    slots: HashMap<GlobalFormId, Vec<usize>>,
    /// The slots each form fills, in table order.
    holders: HashMap<GlobalFormId, Vec<usize>>,
    /// Forms that entered or left an alias since the host asked.
    changed: BTreeSet<GlobalFormId>,
    /// Quests whose aliases changed since the host asked: their other
    /// actors' packages may name the alias.
    changed_quests: BTreeSet<GlobalFormId>,
}

impl AliasIndex {
    pub fn add_slot(&mut self, quest: GlobalFormId, slot: usize) {
        self.slots.entry(quest).or_default().push(slot);
    }

    pub fn slots_of(&self, quest: GlobalFormId) -> Vec<usize> {
        self.slots.get(&quest).cloned().unwrap_or_default()
    }

    pub fn holding(&self, form: GlobalFormId) -> &[usize] {
        self.holders.get(&form).map_or(&[], Vec::as_slice)
    }
}

impl State {
    /// Puts `form` in the alias `slot` (None: empties it).
    pub(crate) fn fill_slot(&mut self, slot: usize, form: Option<GlobalFormId>) {
        let Some(a) = self.aliases.get_mut(slot) else {
            return;
        };
        let old = std::mem::replace(&mut a.filled, form);
        if old == form {
            return;
        }
        let quest = a.quest;
        let index = &mut self.alias_table;
        if let Some(old) = old
            && let Some(held) = index.holders.get_mut(&old)
        {
            held.retain(|&s| s != slot);
            if held.is_empty() {
                index.holders.remove(&old);
            }
            index.changed.insert(old);
        }
        if let Some(form) = form {
            let held = index.holders.entry(form).or_default();
            if let Err(at) = held.binary_search(&slot) {
                held.insert(at, slot);
            }
            index.changed.insert(form);
        }
        index.changed_quests.insert(quest);
    }

    fn alias_packages(&mut self, actor: GlobalFormId) -> Vec<AliasPackage> {
        let mut found = Vec::new();
        for slot in self.alias_table.holding(actor).to_vec() {
            let (quest, alias) = (self.aliases[slot].quest, self.aliases[slot].id);
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            let Some(def) = self.quest_def(quest) else {
                continue;
            };
            let Some(at) = def.aliases.iter().position(|a| a.id == alias) else {
                continue;
            };
            let packages = &def.aliases[at].packages;
            if !packages.is_empty() {
                let order = (Reverse(def.data.priority), quest, at);
                found.push((order, packages.clone()));
            }
        }
        found.sort_by_key(|f| f.0);
        let mut out: Vec<AliasPackage> = Vec::new();
        for ((_, quest, _), packages) in found {
            for package in packages {
                if out.len() < MAX_ALIAS_PACKAGES && !out.iter().any(|p| p.package == package) {
                    out.push(AliasPackage { quest, package });
                }
            }
        }
        out
    }
}

impl Runtime {
    /// The packages `actor`'s aliases give it, the first to be tried first.
    pub fn alias_packages(&self, actor: GlobalFormId) -> Vec<AliasPackage> {
        lock(&self.shared).alias_packages(actor)
    }

    /// The references whose alias packages may have changed since the last
    /// call: those that entered or left an alias (a quest's start and stop
    /// included), and every actor in an alias of such a quest.
    pub fn take_alias_package_changes(&mut self) -> Vec<GlobalFormId> {
        let mut st = lock(&self.shared);
        let st = &mut *st;
        let mut out = std::mem::take(&mut st.alias_table.changed);
        for quest in std::mem::take(&mut st.alias_table.changed_quests) {
            for slot in st.alias_table.slots_of(quest) {
                out.extend(st.aliases[slot].filled);
            }
        }
        out.into_iter().collect()
    }
}
