//! Perks: what an actor's perks are and what they change.
//!
//! # Records
//!
//! A [`PerkDef`] is a `PERK` reduced to its effects (UESP "Skyrim
//! Mod:Mod File Format/PERK", the xEdit definitions). It is decoded once
//! and kept ([`Runtime::perk`](crate::Runtime::perk)). An actor has the perks of its `NPC_`
//! (`PRKR`, through the "Use Spell List" template flag: the Creation Kit
//! lists perks on the spell list's tab) and those scripts and the game
//! gave it; the list is saved with the actor.
//!
//! # Effects
//!
//! - **Ability**: the actor gets the spell when it gets the perk and
//!   loses it with the perk (Muffled Movement, Light Foot).
//! - **Quest stage**: the stage is set when the player gets the perk.
//! - **Entry point**: the game asks for a value at a fixed place (the
//!   damage of an attack, the rating of an armor piece, the cost of a
//!   spell) and every perk effect on that entry point whose conditions
//!   hold changes it ([`Runtime::perk_value`](crate::Runtime::perk_value)), lowest priority first.
//!
//! An entry point effect has conditions in tabs. Tab 0 runs on the perk's
//! owner; what tabs 1 and 2 run on depends on the entry point (the
//! weapon and the target of an attack, the spell of a cast, the armor
//! piece being rated) and is given by the caller. Conditions are
//! evaluated strictly: one whose function is not evaluated fails, so a
//! perk that cannot be checked does nothing.
//!
//! The functions (Creation Kit names): set, add and multiply a value;
//! add a random number of a range; add, set to, multiply by and multiply
//! by one plus an actor value of the owner times a factor; absolute and
//! negative absolute value. "Select spell" effects are read with
//! [`Runtime::perk_spells`](crate::Runtime::perk_spells).
//!
//! TODO(unverified): perk ranks. Vanilla perks with several ranks are
//! separate `PERK` records chained by `NNAM`, each with a `HasPerk`
//! condition that turns it off once the next is had; the rank field of
//! an effect is not used, and every effect of a perk applies.
//! TODO(unverified): the actor value of the "actor value mult" functions
//! is read as the first of the two floats.

use std::collections::HashMap;
use std::sync::Arc;

use sky_conditions::{Cond, Subjects};
use sky_loadorder::GlobalFormId;
use sky_records::perk::{PerkEffectKind, PerkParam, function};
use sky_records::{Perk, RecordView};

use crate::state::State;

/// Perks read at most.
pub const MAX_PERK_DEFS: usize = 65_536;

/// What an entry point effect does with the value.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryValue {
    None,
    Float(f32),
    /// A range, or an actor value index and a factor.
    Floats(f32, f32),
    /// A spell or a leveled list.
    Form(GlobalFormId),
    Text(String),
    /// A choice added to an activation (`activate_choices.rs`).
    Choice {
        label: Option<usize>,
        flags: u16,
        fragment: u16,
        spell: Option<GlobalFormId>,
    },
}

/// One effect of a perk.
#[derive(Debug, Clone, PartialEq)]
pub enum PerkEffectDef {
    Quest {
        quest: GlobalFormId,
        stage: u8,
    },
    Ability(GlobalFormId),
    Entry {
        entry_point: u8,
        function: u8,
        priority: u8,
        rank: u8,
        value: EntryValue,
        /// Conditions by tab.
        tabs: Vec<(u8, Vec<Cond>)>,
    },
}

/// A `PERK`, reduced.
#[derive(Debug, Clone, PartialEq)]
pub struct PerkDef {
    pub id: GlobalFormId,
    pub edid: String,
    /// What an actor must meet to take it.
    pub conditions: Vec<Cond>,
    pub ranks: u8,
    pub playable: bool,
    /// The next perk of its chain.
    pub next: Option<GlobalFormId>,
    pub effects: Vec<PerkEffectDef>,
}

impl PerkDef {
    /// Whether an effect asks `HasBeenEaten`: what its choice is taken on
    /// is fed on.
    pub(crate) fn feeds(&self) -> bool {
        self.effects.iter().any(|e| {
            matches!(e, PerkEffectDef::Entry { tabs, .. }
                if tabs.iter().any(|(_, l)| l.iter().any(|c| c.function == 127)))
        })
    }
}

/// An entry point effect of an actor, ready to apply.
#[derive(Debug, Clone)]
struct Entry {
    entry_point: u8,
    priority: u8,
    perk: Arc<PerkDef>,
    /// Index into the perk's effects.
    effect: usize,
}

/// Perk records and what the actors' perks come to.
#[derive(Default)]
pub(crate) struct PerkData {
    defs: HashMap<GlobalFormId, Option<Arc<PerkDef>>>,
    /// Each actor's entry point effects by (entry point, priority), made
    /// on first use and dropped when its perks change.
    /// With the level of the actor whose perks were listed (another level
    /// may give other perks while nothing has decided it).
    index: HashMap<GlobalFormId, (u16, Arc<Vec<Entry>>)>,
    /// The skill of each weapon asked about.
    weapon_skills: HashMap<GlobalFormId, Option<i32>>,
    /// Every perk by lowercase editor id, built on first use.
    by_edid: Option<HashMap<String, GlobalFormId>>,
}

impl PerkData {
    /// Forgets what was worked out from the actors' perks (a load).
    pub(crate) fn clear_index(&mut self) {
        self.index.clear();
    }
}

/// What the tabs past the owner's run on, for [`Runtime::perk_value`](crate::Runtime::perk_value): the
/// weapon and the target of an attack, the spell of a cast, the armor
/// piece being rated, as the entry point has them.
///
/// The tabs of the entry points the game applies (Creation Kit wiki
/// "Perk Entry Point"; the tab counts are the records' `DATA`):
///
/// | Entry point | Tab 1 | Tab 2 |
/// |---|---|---|
/// | Calculate Weapon Damage, Critical Hit Chance and Damage, Mod Attack Damage, Mod Power Attack Damage, Mod Bashing Damage, Mod Sneak Attack Mult, Mod Target Stagger, Mod Target Damage Resistance, Apply Combat Hit and Bashing Spell | weapon | target |
/// | Mod Incoming Damage, Mod Incoming Stagger | attacker | attacker's weapon |
/// | Mod Spell Magnitude, Mod Spell Duration | spell | target |
/// | Mod Spell Cost, Mod Incoming Spell Magnitude and Duration | spell | |
/// | Mod Power Attack Stamina | weapon | |
/// | Mod Armor Rating, Mod Armor Weight | armor piece | |
/// | Mod Percent Blocked, the detection entry points | | |
/// | Mod Buy Prices, Mod Sell Prices | vendor | |
/// | Activate | what is activated | |
pub type PerkTabs = [Option<GlobalFormId>; 2];

/// Which of [`PerkTabs`] holds the other actor of `entry_point` (the
/// target of an attack, the attacker of a hit taken): the target of the
/// conditions on the owner's tab. None when the entry point has no
/// other actor.
fn other_actor_tab(entry_point: u8) -> Option<usize> {
    use sky_records::perk::entry_point as ep;
    match entry_point {
        ep::CALCULATE_WEAPON_DAMAGE
        | ep::CALCULATE_MY_CRITICAL_HIT_CHANCE
        | ep::CALCULATE_MY_CRITICAL_HIT_DAMAGE
        | ep::MOD_SNEAK_ATTACK_MULT
        | ep::MOD_BASHING_DAMAGE
        | ep::MOD_POWER_ATTACK_DAMAGE
        | ep::MOD_TARGET_STAGGER
        | ep::MOD_ATTACK_DAMAGE
        | ep::MOD_TARGET_DAMAGE_RESISTANCE
        | ep::APPLY_COMBAT_HIT_SPELL
        | ep::APPLY_BASHING_SPELL
        | ep::MOD_SPELL_MAGNITUDE
        | ep::MOD_SPELL_DURATION => Some(1),
        ep::MOD_INCOMING_DAMAGE
        | ep::MOD_INCOMING_STAGGER
        | ep::MOD_BUY_PRICES
        | ep::MOD_SELL_PRICES
        | ep::ACTIVATE => Some(0),
        _ => None,
    }
}

impl State {
    /// The `PERK` `id`, reduced; None for anything else.
    pub fn perk(&mut self, id: GlobalFormId) -> Option<Arc<PerkDef>> {
        if let Some(p) = self.perks.defs.get(&id) {
            return p.clone();
        }
        if self.perks.defs.len() >= MAX_PERK_DEFS {
            return None;
        }
        let world = self.world.clone();
        let order = world.load_order();
        let loaded = world.with_record(id, |info, body| {
            if info.signature.0 != *b"PERK" {
                return Ok(None);
            }
            let p = Perk::decode(body, info.localized)?;
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
            let mut labels = 0usize;
            let effects = p
                .effects
                .iter()
                .filter_map(|e| {
                    Some(match e.kind {
                        PerkEffectKind::Quest { quest, stage } => PerkEffectDef::Quest {
                            quest: res(quest)?,
                            stage,
                        },
                        PerkEffectKind::Ability { spell } => PerkEffectDef::Ability(res(spell)?),
                        PerkEffectKind::EntryPoint {
                            entry_point,
                            function,
                            ..
                        } => PerkEffectDef::Entry {
                            entry_point,
                            function,
                            priority: e.priority,
                            rank: e.rank,
                            value: match &e.param {
                                // `EPF3`: the flags, then the fragment.
                                param if e.choice_flags.is_some() => {
                                    let raw = e.choice_flags.unwrap_or(0);
                                    let label = e.label.is_some().then(|| {
                                        labels += 1;
                                        labels - 1
                                    });
                                    EntryValue::Choice {
                                        label,
                                        flags: raw as u16,
                                        fragment: (raw >> 16) as u16,
                                        spell: match param {
                                            PerkParam::Form(f) => res(*f),
                                            _ => None,
                                        },
                                    }
                                }
                                PerkParam::Float(v) => EntryValue::Float(finite(*v)),
                                PerkParam::Floats(a, b) => {
                                    EntryValue::Floats(finite(*a), finite(*b))
                                }
                                PerkParam::Form(f) => {
                                    res(*f).map_or(EntryValue::None, EntryValue::Form)
                                }
                                PerkParam::Text(t) => EntryValue::Text(t.to_string()),
                                PerkParam::None | PerkParam::LText(_) | PerkParam::Raw(..) => {
                                    EntryValue::None
                                }
                            },
                            tabs: e
                                .conditions
                                .iter()
                                .filter_map(|(tab, list)| {
                                    Some((
                                        u8::try_from(*tab).ok()?,
                                        list.iter().map(|c| Cond::resolve(c, res)).collect(),
                                    ))
                                })
                                .collect(),
                        },
                        PerkEffectKind::Unknown(_) => return None,
                    })
                })
                .collect();
            Ok::<_, sky_records::DecodeError>(Some(PerkDef {
                id,
                edid: p.edid.to_string(),
                conditions: p.conditions.iter().map(|c| Cond::resolve(c, res)).collect(),
                ranks: p.data.map_or(1, |d| d.ranks),
                playable: p.data.is_some_and(|d| d.playable),
                next: p.next.and_then(res),
                effects,
            }))
        });
        let def = match loaded {
            Some(Ok(Ok(d))) => d.map(Arc::new),
            Some(Ok(Err(e))) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            Some(Err(e)) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            None => None,
        };
        self.perks.defs.insert(id, def.clone());
        def
    }

    /// The perk with this editor id (any case). The first call reads the
    /// editor id of every perk: for the start of a run, not a frame.
    pub fn find_perk(&mut self, edid: &str) -> Option<GlobalFormId> {
        if self.perks.by_edid.is_none() {
            let world = self.world.clone();
            let mut map = HashMap::new();
            for id in world.ids_with_signature(*b"PERK") {
                if let Some(p) = self.perk(id) {
                    map.entry(p.edid.to_ascii_lowercase()).or_insert(id);
                }
            }
            self.perks.by_edid = Some(map);
        }
        self.perks
            .by_edid
            .as_ref()?
            .get(&edid.to_ascii_lowercase())
            .copied()
    }

    /// `HasPerk`: the base's perks or one added since.
    pub fn has_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        self.has_own_perk(actor, perk) || self.effect_perks(actor).contains(&perk)
    }

    /// Whether the actor was given `perk` (not merely an effect's).
    fn has_own_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        self.peek_state(actor)
            .is_some_and(|a| a.perks.contains(&perk))
    }

    /// The perks the effects on `actor` lend it while they last
    /// (`MGEF` `DATA` perk).
    fn effect_perks(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let effects: Vec<GlobalFormId> = self
            .active_effects(actor)
            .iter()
            .map(|e| e.effect)
            .collect();
        effects
            .into_iter()
            .filter_map(|e| self.magic_effect(e)?.perk)
            .collect()
    }

    /// `AddPerk`: a perk is kept once. False when `perk` is not a perk or
    /// the actor has it. Its ability is given, and for the player its
    /// quest stage is set.
    pub fn add_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        if self.form_type(perk) != "Perk" {
            return false;
        }
        let added = match self.actor_state(actor) {
            Some(a) if a.perks.len() < crate::actors::MAX_ENTRIES && !a.perks.contains(&perk) => {
                a.perks.push(perk);
                true
            }
            _ => false,
        };
        if !added {
            return false;
        }
        self.perks.index.remove(&actor);
        if let Some(def) = self.perk(perk) {
            for e in &def.effects {
                match *e {
                    PerkEffectDef::Ability(spell) => {
                        self.add_spell(actor, spell);
                    }
                    PerkEffectDef::Quest { quest, stage } if actor == self.player => {
                        self.set_stage(quest, i32::from(stage));
                    }
                    _ => {}
                }
            }
        }
        true
    }

    /// `RemovePerk`: true when the actor had it. The ability it gave
    /// goes with it.
    pub fn remove_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        if !self.has_own_perk(actor, perk) {
            return false;
        }
        let had = match self.actor_state(actor) {
            Some(a) => {
                let before = a.perks.len();
                a.perks.retain(|p| *p != perk);
                a.perks.len() != before
            }
            None => false,
        };
        if !had {
            return false;
        }
        self.perks.index.remove(&actor);
        if let Some(def) = self.perk(perk) {
            for e in &def.effects {
                if let PerkEffectDef::Ability(spell) = *e {
                    // Another perk of the actor may give the same one.
                    let still = self.actor_perks(actor).into_iter().any(|p| {
                        self.perk(p)
                            .is_some_and(|d| d.effects.contains(&PerkEffectDef::Ability(spell)))
                    });
                    if !still {
                        self.remove_spell(actor, spell);
                    }
                }
            }
        }
        true
    }

    /// The actor's perks: its base's, then those added, in order.
    pub fn actor_perks(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = self
            .peek_state(actor)
            .map(|a| a.perks.clone())
            .unwrap_or_default();
        for p in self.effect_perks(actor) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// The abilities the perks of `actor` give, for an actor whose
    /// abilities are applied for the first time.
    pub(crate) fn perk_abilities(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = Vec::new();
        // Its own perks alone: an ability of an effect's perk would
        // outlast the effect (the marriage meal's, #516).
        let own = self.peek_state(actor).map(|a| a.perks.clone());
        for p in own.unwrap_or_default() {
            if let Some(def) = self.perk(p) {
                for e in &def.effects {
                    if let PerkEffectDef::Ability(s) = *e
                        && !out.contains(&s)
                    {
                        out.push(s);
                    }
                }
            }
        }
        out
    }

    fn perk_index(&mut self, actor: GlobalFormId) -> Arc<Vec<Entry>> {
        let level = if actor == self.player {
            0
        } else {
            self.leveled_at(actor)
        };
        if let Some((at, i)) = self.perks.index.get(&actor)
            && *at == level
        {
            return Arc::clone(i);
        }
        let mut list = Vec::new();
        for p in self.actor_perks(actor) {
            let Some(def) = self.perk(p) else {
                continue;
            };
            for (i, e) in def.effects.iter().enumerate() {
                if let PerkEffectDef::Entry {
                    entry_point,
                    priority,
                    ..
                } = e
                {
                    list.push(Entry {
                        entry_point: *entry_point,
                        priority: *priority,
                        perk: Arc::clone(&def),
                        effect: i,
                    });
                }
            }
        }
        // Stable: perks of one priority apply in the order they were had.
        list.sort_by_key(|e| (e.entry_point, e.priority));
        let list = Arc::new(list);
        if self.perks.index.len() < crate::magic::MAX_AFFECTED {
            self.perks.index.insert(actor, (level, Arc::clone(&list)));
        }
        list
    }

    /// Whether the conditions of an entry point effect hold: tab 0 on
    /// the owner, tabs 1 and 2 on what `tabs` gives. A tab with
    /// conditions and nothing to run them on fails.
    pub(crate) fn perk_tabs_pass(
        &mut self,
        owner: GlobalFormId,
        entry_point: u8,
        conds: &[(u8, Vec<Cond>)],
        tabs: PerkTabs,
        vm: Option<&sky_papyrus::Vm>,
    ) -> bool {
        for (tab, list) in conds {
            if list.is_empty() {
                continue;
            }
            let subject = match tab {
                0 => Some(owner),
                1 => tabs[0],
                2 => tabs[1],
                _ => None,
            };
            let Some(subject) = subject else {
                return false;
            };
            // The other actor of the entry point is the conditions'
            // target on the owner's tab (by the entry point's tab roles);
            // the owner is the target on the others.
            let target = if *tab == 0 {
                other_actor_tab(entry_point).and_then(|i| tabs[i])
            } else {
                Some(owner)
            };
            let who = Subjects {
                subject: Some(subject),
                target,
            };
            if !self.evaluate_strict(GlobalFormId::NULL, list, who, vm) {
                return false;
            }
        }
        true
    }

    /// The effects of `owner`'s perks on `entry_point`, by priority.
    pub(crate) fn perk_entries(
        &mut self,
        owner: GlobalFormId,
        entry_point: u8,
    ) -> Vec<(Arc<PerkDef>, usize)> {
        let index = self.perk_index(owner);
        let start = index.partition_point(|e| e.entry_point < entry_point);
        index[start..]
            .iter()
            .take_while(|e| e.entry_point == entry_point)
            .map(|e| (Arc::clone(&e.perk), e.effect))
            .collect()
    }

    /// `value` after the perks of `owner` on `entry_point`
    /// ([`sky_records::perk::entry_point`]); `tabs` are what its second
    /// and third condition tabs run on. An actor without perks on the
    /// entry point costs one map lookup.
    pub fn perk_value(
        &mut self,
        owner: GlobalFormId,
        entry_point: u8,
        value: f32,
        tabs: PerkTabs,
    ) -> f32 {
        let index = self.perk_index(owner);
        let start = index.partition_point(|e| e.entry_point < entry_point);
        let mut v = value;
        for e in index[start..]
            .iter()
            .take_while(|e| e.entry_point == entry_point)
        {
            let PerkEffectDef::Entry {
                function: f,
                value: param,
                tabs: conds,
                ..
            } = &e.perk.effects[e.effect]
            else {
                continue;
            };
            if !self.perk_tabs_pass(owner, entry_point, conds, tabs, None) {
                continue;
            }
            let av = |st: &mut State, index: f32| {
                crate::conditions::actor_value_name(index as i32)
                    .and_then(|n| st.av_get(owner, n))
                    .unwrap_or(0.0)
            };
            v = match (*f, param) {
                (function::SET_VALUE, EntryValue::Float(x)) => *x,
                (function::ADD_VALUE, EntryValue::Float(x)) => v + x,
                (function::MULTIPLY_VALUE, EntryValue::Float(x)) => v * x,
                (function::ADD_RANGE_TO_VALUE, EntryValue::Floats(a, b)) => {
                    let t = self.random_unit();
                    v + a + (b - a) * t
                }
                (function::ADD_ACTOR_VALUE_MULT, EntryValue::Floats(a, k)) => v + av(self, *a) * k,
                (function::SET_TO_ACTOR_VALUE_MULT, EntryValue::Floats(a, k)) => av(self, *a) * k,
                (function::MULTIPLY_ACTOR_VALUE_MULT, EntryValue::Floats(a, k)) => {
                    v * av(self, *a) * k
                }
                (function::MULTIPLY_ONE_PLUS_ACTOR_VALUE_MULT, EntryValue::Floats(a, k)) => {
                    v * (1.0 + av(self, *a) * k)
                }
                (function::ABSOLUTE_VALUE, _) => v.abs(),
                (function::NEGATIVE_ABSOLUTE_VALUE, _) => -v.abs(),
                _ => v,
            };
        }
        if v.is_finite() { v } else { value }
    }

    /// The spells the perks of `owner` select on `entry_point` ("Apply
    /// Combat Hit Spell" and the like), in priority order.
    pub fn perk_spells(
        &mut self,
        owner: GlobalFormId,
        entry_point: u8,
        tabs: PerkTabs,
    ) -> Vec<GlobalFormId> {
        let index = self.perk_index(owner);
        let start = index.partition_point(|e| e.entry_point < entry_point);
        let mut out = Vec::new();
        for e in index[start..]
            .iter()
            .take_while(|e| e.entry_point == entry_point)
        {
            if let PerkEffectDef::Entry {
                function: function::SELECT_SPELL,
                value: EntryValue::Form(spell),
                tabs: conds,
                ..
            } = &e.perk.effects[e.effect]
                && self.perk_tabs_pass(owner, entry_point, conds, tabs, None)
            {
                out.push(*spell);
            }
        }
        out
    }

    /// The behavior graph booleans `owner`'s perks set ("Set Boolean
    /// Graph Variable": `bPerkShieldCharge` of Block Runner,
    /// `bPerkQuickdraw` of Quick Shot).
    pub fn perk_graph_booleans(&mut self, owner: GlobalFormId) -> Vec<String> {
        use sky_records::perk::entry_point::SET_BOOLEAN_GRAPH_VARIABLE as EP;
        let index = self.perk_index(owner);
        let start = index.partition_point(|e| e.entry_point < EP);
        let mut out = Vec::new();
        for e in index[start..].iter().take_while(|e| e.entry_point == EP) {
            if let PerkEffectDef::Entry {
                value: EntryValue::Text(name),
                tabs: conds,
                ..
            } = &e.perk.effects[e.effect]
                && self.perk_tabs_pass(owner, EP, conds, [None; 2], None)
            {
                out.push(name.clone());
            }
        }
        out
    }

    /// A number in `0..1` from the runtime's generator.
    pub(crate) fn random_fraction(&mut self) -> f32 {
        self.random_unit()
    }

    /// A number in `0..1` from the runtime's generator.
    fn random_unit(&mut self) -> f32 {
        ((self.next_random() >> 40) as f32) / (1u64 << 24) as f32
    }

    /// The skill (actor value index) of a weapon; None for anything else.
    pub(crate) fn weapon_skill(&mut self, weapon: GlobalFormId) -> Option<i32> {
        // One enchanted at play is the weapon it was made from.
        let weapon = self.base_item(weapon);
        if let Some(s) = self.perks.weapon_skills.get(&weapon) {
            return *s;
        }
        use sky_world::actors::{ActorRecords, Form};
        let world = self.world.clone();
        let skill = match world.form(weapon) {
            Some(Form::Weapon(w)) => Some(w.skill as i32),
            _ => None,
        };
        if self.perks.weapon_skills.len() < MAX_PERK_DEFS {
            self.perks.weapon_skills.insert(weapon, skill);
        }
        skill
    }
}
