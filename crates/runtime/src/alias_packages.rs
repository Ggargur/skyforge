//! The AI packages (`ALPC`) and spells (`ALSP`) quest aliases give their
//! actors, and the index of who fills which alias.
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
//! An actor also has the spells of the aliases it fills, and loses them on
//! leaving (CK wiki, "Quest Alias Tab", read as a web search's excerpt:
//! the page refuses the fetch). They are not added to its own spell list:
//! `HasSpell` and the list asked for them see the aliases, so `RemoveSpell`
//! does not take them and leaving takes nothing the actor had itself. Their
//! abilities are applied, and ended, on the next magic tick.
//! TODO(unverified): that an actor keeps a spell another alias it still
//! fills gives too.
//!
//! Nothing of this is saved: the saved aliases rebuild it. An alias left
//! since the last magic tick has its abilities ended before a save is made
//! ([`Runtime::snapshot`]): nothing in the save would tell them from those
//! the actor should keep.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::inventory::next_revision;
use crate::natives::lock;
use crate::state::State;

/// Alias packages one actor is given at most: hostile data cannot make the
/// list, or finding repeats in it, grow without bound.
const MAX_ALIAS_PACKAGES: usize = 256;
/// The same for the spells.
const MAX_ALIAS_SPELLS: usize = 256;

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
    /// Who entered or left an alias of which quest since its spells were
    /// last looked at.
    respell: BTreeSet<(GlobalFormId, GlobalFormId)>,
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
        // Another reference (or none): the next one has not been given.
        a.gave = None;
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
            index.respell.insert((old, quest));
        }
        if let Some(form) = form {
            let held = index.holders.entry(form).or_default();
            if let Err(at) = held.binary_search(&slot) {
                held.insert(at, slot);
            }
            index.changed.insert(form);
            index.respell.insert((form, quest));
        }
        index.changed_quests.insert(quest);
        // Something carried became a quest object or is one no more: what
        // it weighs is worked out again.
        let held = &self.inventories.held;
        if [old, form]
            .into_iter()
            .flatten()
            .any(|r| held.contains_key(&r))
        {
            self.inventories.revision = next_revision();
        }
    }

    /// The spells the running quests' aliases holding `actor` give it, each
    /// once and [`MAX_ALIAS_SPELLS`] at most.
    pub(crate) fn alias_spells(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = Vec::new();
        for slot in self.aliases_holding(actor) {
            let (quest, id) = (self.aliases[slot].quest, self.aliases[slot].id);
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            if let Some(d) = self.quest_def(quest)
                && let Some(a) = d.aliases.iter().find(|a| a.id == id)
            {
                for &spell in &a.spells {
                    if out.len() < MAX_ALIAS_SPELLS && !out.contains(&spell) {
                        out.push(spell);
                    }
                }
            }
        }
        out
    }

    /// Applies the abilities the aliases have come to give, and ends those
    /// of an alias left.
    pub(crate) fn sync_alias_spells(&mut self) {
        for (actor, quest) in std::mem::take(&mut self.alias_table.respell) {
            self.respell(actor, quest, true);
        }
    }

    /// Ends the abilities of the aliases left, for a save. Those to come
    /// wait for the magic tick: a load has them wait again.
    pub(crate) fn end_left_alias_spells(&mut self) {
        for (actor, quest) in self.alias_table.respell.clone() {
            self.respell(actor, quest, false);
        }
    }

    /// Ends the abilities of `quest`'s aliases that `actor` no longer has,
    /// and with `apply` puts those it has on it.
    fn respell(&mut self, actor: GlobalFormId, quest: GlobalFormId, apply: bool) {
        let Some(def) = self.quest_def(quest) else {
            return;
        };
        // One listed twice is looked at once.
        let given: BTreeSet<GlobalFormId> = def
            .aliases
            .iter()
            .flat_map(|a| &a.spells)
            .copied()
            .collect();
        if given.is_empty() || !self.is_living_kind(actor) {
            return;
        }
        let has: HashSet<GlobalFormId> = self.actor_spells(actor).into_iter().collect();
        for spell in given {
            if has.contains(&spell) {
                if apply {
                    self.ensure_abilities(actor);
                    self.apply_ability(actor, spell);
                }
            } else if self.magic_item(spell).is_some_and(|i| i.is_ability()) {
                self.dispel_where(actor, |e| e.source == spell && e.caster == Some(actor));
            }
        }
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

    /// Every reference in an alias, in FormID order, for a host that knows
    /// nothing yet (after a load). Walks them all: not for a frame.
    pub fn alias_holders(&self) -> Vec<GlobalFormId> {
        let st = lock(&self.shared);
        let mut out: Vec<GlobalFormId> = st.alias_table.holders.keys().copied().collect();
        out.sort_unstable();
        out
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
