//! Evaluator tests over synthetic `CTDA` bytes and a mock game.

use std::collections::{HashMap, HashSet};

use sky_loadorder::GlobalFormId;
use sky_records::condition::{
    Condition, FLAG_OR, FLAG_SWAP_SUBJECT_TARGET, FLAG_USE_ALIASES, FLAG_USE_GLOBAL,
};

use crate::*;

const EQ: u8 = 0x00;
const NE: u8 = 0x20;
const GT: u8 = 0x40;
const GE: u8 = 0x60;
const LT: u8 = 0x80;
const LE: u8 = 0xA0;

fn g(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

struct C {
    kind: u8,
    value: f32,
    global: Option<u32>,
    function: u16,
    p1: u32,
    p2: u32,
    run_on: u32,
    reference: u32,
    p3: i32,
    cis1: Option<&'static str>,
    cis2: Option<&'static str>,
}

fn c(function: u16, kind: u8, value: f32) -> C {
    C {
        kind,
        value,
        global: None,
        function,
        p1: 0,
        p2: 0,
        run_on: 0,
        reference: 0,
        p3: -1,
        cis1: None,
        cis2: None,
    }
}

impl C {
    fn p1(mut self, p: u32) -> C {
        self.p1 = p;
        self
    }
    fn p2(mut self, p: u32) -> C {
        self.p2 = p;
        self
    }
    fn or(mut self) -> C {
        self.kind |= FLAG_OR;
        self
    }
    fn flag(mut self, f: u8) -> C {
        self.kind |= f;
        self
    }
    fn run_on(mut self, r: u32, reference: u32, p3: i32) -> C {
        self.run_on = r;
        self.reference = reference;
        self.p3 = p3;
        self
    }
    fn global(mut self, glob: u32) -> C {
        self.kind |= FLAG_USE_GLOBAL;
        self.global = Some(glob);
        self
    }
    fn cis1(mut self, s: &'static str) -> C {
        self.cis1 = Some(s);
        self
    }
    fn cis2(mut self, s: &'static str) -> C {
        self.cis2 = Some(s);
        self
    }
    fn build(&self) -> Cond {
        let mut d = vec![self.kind, 0, 0, 0];
        d.extend(match self.global {
            Some(glob) => glob.to_le_bytes(),
            None => self.value.to_le_bytes(),
        });
        d.extend(self.function.to_le_bytes());
        d.extend([0, 0]);
        d.extend(self.p1.to_le_bytes());
        d.extend(self.p2.to_le_bytes());
        d.extend(self.run_on.to_le_bytes());
        d.extend(self.reference.to_le_bytes());
        d.extend(self.p3.to_le_bytes());
        let mut cond = Condition::decode(&d).expect("ctda");
        if let Some(s) = self.cis1 {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            cond.cis1 = Some(v.into());
        }
        if let Some(s) = self.cis2 {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            cond.cis2 = Some(v.into());
        }
        Cond::resolve(&cond, |f| Some(g(f.0)))
    }
}

#[derive(Default)]
struct Mock {
    first_person: Option<bool>,
    vats: HashMap<(i32, i32), f32>,
    areas: HashMap<(GlobalFormId, Side), f32>,
    actors: HashSet<GlobalFormId>,
    friend_hits: std::collections::HashMap<GlobalFormId, u32>,
    /// Those with their 3D, where the host knows.
    loaded: Option<HashSet<GlobalFormId>>,
    team: HashSet<GlobalFormId>,
    globals: HashMap<GlobalFormId, f32>,
    hour: Option<f32>,
    weather: Option<GlobalFormId>,
    weather_class: Option<i32>,
    unlocked: HashSet<GlobalFormId>,
    combat: HashMap<GlobalFormId, GlobalFormId>,
    stages: HashMap<GlobalFormId, i32>,
    done: HashSet<(GlobalFormId, i32)>,
    running: HashSet<GlobalFormId>,
    completed: HashSet<GlobalFormId>,
    vars: HashMap<(GlobalFormId, String), f32>,
    aliases: HashMap<i32, GlobalFormId>,
    location_aliases: HashMap<i32, GlobalFormId>,
    bases: HashMap<GlobalFormId, GlobalFormId>,
    disabled: HashSet<GlobalFormId>,
    dead: HashSet<GlobalFormId>,
    ranks: HashMap<(GlobalFormId, GlobalFormId), i32>,
    races: HashMap<GlobalFormId, GlobalFormId>,
    female: HashSet<GlobalFormId>,
    children: HashSet<GlobalFormId>,
    levels: HashMap<GlobalFormId, i32>,
    keywords: HashSet<(GlobalFormId, GlobalFormId)>,
    ref_types: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    loc_ref_types: HashSet<(GlobalFormId, GlobalFormId)>,
    cells: HashMap<GlobalFormId, GlobalFormId>,
    current: HashMap<GlobalFormId, GlobalFormId>,
    editor: HashMap<GlobalFormId, GlobalFormId>,
    parents: HashMap<GlobalFormId, GlobalFormId>,
    linked: HashMap<(GlobalFormId, Option<GlobalFormId>), GlobalFormId>,
    random: i32,
    player: Option<GlobalFormId>,
    positions: HashMap<GlobalFormId, [f32; 3]>,
    talked: HashSet<GlobalFormId>,
    packages: HashMap<GlobalFormId, GlobalFormId>,
    talking: Option<GlobalFormId>,
    spells: HashSet<(GlobalFormId, GlobalFormId)>,
    perks: HashSet<(GlobalFormId, GlobalFormId)>,
    base_values: HashMap<(GlobalFormId, i32), f32>,
    fighting: HashSet<GlobalFormId>,
    interiors: HashSet<GlobalFormId>,
    worldspaces: HashMap<GlobalFormId, GlobalFormId>,
    lists: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    relations: HashMap<(GlobalFormId, GlobalFormId), i32>,
    voices: HashMap<GlobalFormId, GlobalFormId>,
    keyword_data: HashMap<(GlobalFormId, GlobalFormId), f32>,
    unique: HashSet<GlobalFormId>,
    sneaking: HashSet<GlobalFormId>,
    blocking: HashSet<GlobalFormId>,
    dual_casting: HashSet<GlobalFormId>,
    dual_effect: bool,
    detected: HashSet<(GlobalFormId, GlobalFormId)>,
    weapon_skills: HashMap<GlobalFormId, i32>,
    spell_skills: HashMap<GlobalFormId, i32>,
    casting_perks: HashMap<GlobalFormId, GlobalFormId>,
    worn: HashSet<(GlobalFormId, GlobalFormId)>,
    apparel: std::collections::HashMap<(GlobalFormId, GlobalFormId), u32>,
    effects: HashSet<(GlobalFormId, GlobalFormId)>,
    percents: HashMap<(GlobalFormId, i32), f32>,
    guards: HashSet<GlobalFormId>,
    bounties: HashMap<GlobalFormId, (f32, f32)>,
    crime_factions: HashMap<GlobalFormId, GlobalFormId>,
    trespassing: HashSet<GlobalFormId>,
    alarmed: HashSet<GlobalFormId>,
    can_pay: HashSet<GlobalFormId>,
    locks: HashMap<GlobalFormId, u8>,
    sleeping: HashSet<GlobalFormId>,
    essential: HashSet<GlobalFormId>,
    poisons: HashSet<GlobalFormId>,
    furniture: HashMap<GlobalFormId, FurnitureUse>,
    crafting: Option<Crafting>,
    gold: HashMap<GlobalFormId, f32>,
    equipped: HashSet<(GlobalFormId, GlobalFormId)>,
    shouts: HashSet<(GlobalFormId, GlobalFormId)>,
    serving: HashSet<GlobalFormId>,
    victims: HashSet<GlobalFormId>,
    friends: HashSet<GlobalFormId>,
    script_vars: HashMap<(GlobalFormId, String), f32>,
    bribable: HashSet<GlobalFormId>,
    scared: HashSet<GlobalFormId>,
    bribed: HashSet<GlobalFormId>,
    intimidated: HashSet<GlobalFormId>,
    /// The hosts that answer none of the new queries.
    mute: bool,
    /// The story manager event in force: member code and form, value.
    event: HashMap<[u8; 2], GlobalFormId>,
    event_values: HashMap<[u8; 2], f32>,
    /// The days of the sentence served last.
    jail_days: f32,
}

impl Queries for Mock {
    fn first_person(&mut self) -> Option<bool> {
        self.first_person
    }
    fn vats_value(&mut self, kind: i32, value: i32) -> Option<f32> {
        self.vats.get(&(kind, value)).copied()
    }
    fn vats_area_free(&mut self, actor: GlobalFormId, side: Side) -> Option<f32> {
        self.areas.get(&(actor, side)).copied()
    }
    fn has_3d(&mut self, reference: GlobalFormId) -> Option<bool> {
        self.loaded.as_ref().map(|l| l.contains(&reference))
    }
    fn is_player_teammate(&mut self, actor: GlobalFormId) -> bool {
        self.team.contains(&actor)
    }
    fn friend_hits(&mut self, actor: GlobalFormId) -> u32 {
        self.friend_hits.get(&actor).copied().unwrap_or(0)
    }
    fn teammate_count(&mut self) -> usize {
        self.team.len()
    }
    fn global_value(&mut self, global: GlobalFormId) -> Option<f32> {
        self.globals.get(&global).copied()
    }
    fn game_hour(&mut self) -> Option<f32> {
        self.hour
    }
    fn current_weather(&mut self) -> Option<GlobalFormId> {
        self.weather
    }
    fn weather_classification(&mut self) -> Option<i32> {
        self.weather_class
    }
    fn is_locked(&mut self, r: GlobalFormId) -> Option<bool> {
        self.locks
            .contains_key(&r)
            .then(|| !self.unlocked.contains(&r))
    }
    fn combat_target(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.combat.get(&actor).copied()
    }
    fn quest_stage(&mut self, quest: GlobalFormId) -> i32 {
        self.stages.get(&quest).copied().unwrap_or(0)
    }
    fn quest_stage_done(&mut self, quest: GlobalFormId, stage: i32) -> bool {
        self.done.contains(&(quest, stage))
    }
    fn quest_running(&mut self, quest: GlobalFormId) -> bool {
        self.running.contains(&quest)
    }
    fn quest_completed(&mut self, quest: GlobalFormId) -> bool {
        self.completed.contains(&quest)
    }
    fn quest_variable(&mut self, quest: GlobalFormId, name: &str) -> Option<f32> {
        self.vars.get(&(quest, name.to_owned())).copied()
    }
    fn alias_ref(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.aliases.get(&alias).copied()
    }
    fn alias_location(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.location_aliases.get(&alias).copied()
    }
    fn event_form(&mut self, member: [u8; 2]) -> Option<GlobalFormId> {
        self.event.get(&member).copied()
    }
    fn event_value(&mut self, member: [u8; 2]) -> Option<f32> {
        self.event_values.get(&member).copied()
    }
    fn base_object(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
        self.bases.get(&r).copied()
    }
    fn map_marker_visible(&mut self, r: GlobalFormId) -> f32 {
        // The disabled stand in for a discovered marker here.
        if self.disabled.contains(&r) { 2.0 } else { 0.0 }
    }
    fn is_disabled(&mut self, r: GlobalFormId) -> bool {
        self.disabled.contains(&r)
    }
    fn is_dead(&mut self, r: GlobalFormId) -> bool {
        self.dead.contains(&r)
    }
    fn faction_rank(&mut self, a: GlobalFormId, f: GlobalFormId) -> Option<i32> {
        self.ranks.get(&(a, f)).copied()
    }
    fn race(&mut self, a: GlobalFormId) -> Option<GlobalFormId> {
        self.races.get(&a).copied()
    }
    fn is_female(&mut self, a: GlobalFormId) -> Option<bool> {
        self.races
            .contains_key(&a)
            .then(|| self.female.contains(&a))
    }
    fn is_child(&mut self, a: GlobalFormId) -> bool {
        self.children.contains(&a)
    }
    fn level(&mut self, a: GlobalFormId) -> Option<i32> {
        self.levels.get(&a).copied()
    }
    fn has_keyword(&mut self, f: GlobalFormId, k: GlobalFormId) -> bool {
        self.keywords.contains(&(f, k))
    }
    fn ref_types(&mut self, r: GlobalFormId) -> Vec<GlobalFormId> {
        self.ref_types.get(&r).cloned().unwrap_or_default()
    }
    fn location_has_ref_type(&mut self, l: GlobalFormId, t: GlobalFormId) -> bool {
        self.loc_ref_types.contains(&(l, t))
    }
    fn in_cell(&mut self, r: GlobalFormId, c: GlobalFormId) -> bool {
        self.cells.get(&r) == Some(&c)
    }
    fn current_location(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
        self.current.get(&r).copied()
    }
    fn editor_location(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
        self.editor.get(&r).copied()
    }
    fn parent_location(&mut self, l: GlobalFormId) -> Option<GlobalFormId> {
        self.parents.get(&l).copied()
    }
    fn is_actor(&mut self, r: GlobalFormId) -> bool {
        self.actors.contains(&r)
    }
    fn linked_ref(&mut self, r: GlobalFormId, k: Option<GlobalFormId>) -> Option<GlobalFormId> {
        self.linked.get(&(r, k)).copied()
    }
    fn random_percent(&mut self) -> i32 {
        self.random
    }
    fn player(&mut self) -> Option<GlobalFormId> {
        self.player
    }
    fn position(&mut self, r: GlobalFormId) -> Option<[f32; 3]> {
        self.positions.get(&r).copied()
    }
    fn talked_to_player(&mut self, a: GlobalFormId) -> bool {
        self.talked.contains(&a)
    }
    fn current_package(&mut self, a: GlobalFormId) -> Option<GlobalFormId> {
        self.packages.get(&a).copied()
    }
    fn in_dialogue_with_player(&mut self, a: GlobalFormId) -> bool {
        self.talking == Some(a)
    }
    fn has_spell(&mut self, a: GlobalFormId, s: GlobalFormId) -> bool {
        self.spells.contains(&(a, s))
    }
    fn has_perk(&mut self, a: GlobalFormId, p: GlobalFormId) -> bool {
        self.perks.contains(&(a, p))
    }
    fn is_sneaking(&mut self, a: GlobalFormId) -> bool {
        self.sneaking.contains(&a)
    }
    fn is_blocking(&mut self, a: GlobalFormId) -> bool {
        self.blocking.contains(&a)
    }
    fn is_dual_casting(&mut self, a: GlobalFormId) -> bool {
        self.dual_casting.contains(&a)
    }
    fn effect_was_dual_cast(&mut self) -> bool {
        self.dual_effect
    }
    fn detects(&mut self, d: GlobalFormId, t: GlobalFormId) -> bool {
        self.detected.contains(&(d, t))
    }
    fn weapon_skill(&mut self, w: GlobalFormId) -> Option<i32> {
        self.weapon_skills.get(&w).copied()
    }
    fn spell_skill(&mut self, s: GlobalFormId) -> Option<i32> {
        self.spell_skills.get(&s).copied()
    }
    fn spell_has_keyword(&mut self, s: GlobalFormId, k: GlobalFormId) -> bool {
        self.keywords.contains(&(s, k))
    }
    fn spell_casting_perk(&mut self, s: GlobalFormId) -> Option<GlobalFormId> {
        self.casting_perks.get(&s).copied()
    }
    fn worn_has_keyword(&mut self, a: GlobalFormId, k: GlobalFormId) -> bool {
        self.worn.contains(&(a, k))
    }
    fn worn_apparel_keyword_count(&mut self, a: GlobalFormId, k: GlobalFormId) -> u32 {
        self.apparel.get(&(a, k)).copied().unwrap_or_default()
    }
    fn has_magic_effect(&mut self, a: GlobalFormId, e: GlobalFormId) -> bool {
        self.effects.contains(&(a, e))
    }
    fn actor_value_percent(&mut self, a: GlobalFormId, v: i32) -> Option<f32> {
        self.percents.get(&(a, v)).copied()
    }
    fn is_guard(&mut self, a: GlobalFormId) -> bool {
        self.guards.contains(&a)
    }
    fn crime_gold(&mut self, f: GlobalFormId, kind: u8) -> f32 {
        let (violent, other) = self.bounties.get(&f).copied().unwrap_or_default();
        match kind {
            1 => violent,
            2 => other,
            _ => violent + other,
        }
    }
    fn crime_faction(&mut self, a: GlobalFormId) -> Option<GlobalFormId> {
        self.crime_factions.get(&a).copied()
    }
    fn is_trespassing(&mut self, a: GlobalFormId) -> bool {
        self.trespassing.contains(&a)
    }
    fn days_in_jail(&mut self) -> f32 {
        self.jail_days
    }
    fn lock_level(&mut self, r: GlobalFormId) -> Option<u8> {
        self.locks.get(&r).copied()
    }
    fn sleeping(&mut self, a: GlobalFormId) -> bool {
        self.sleeping.contains(&a)
    }
    fn is_essential(&mut self, a: GlobalFormId) -> bool {
        self.essential.contains(&a)
    }
    fn is_poison(&mut self, f: GlobalFormId) -> bool {
        self.poisons.contains(&f)
    }
    fn is_alarmed(&mut self, a: GlobalFormId) -> bool {
        self.alarmed.contains(&a)
    }
    fn can_pay_crime_gold(&mut self, a: GlobalFormId) -> bool {
        self.can_pay.contains(&a)
    }
    fn furniture_use(&mut self, a: GlobalFormId) -> Option<FurnitureUse> {
        self.furniture.get(&a).copied()
    }
    fn base_actor_value(&mut self, a: GlobalFormId, v: i32) -> Option<f32> {
        self.base_values.get(&(a, v)).copied()
    }
    fn in_combat(&mut self, a: GlobalFormId) -> bool {
        self.fighting.contains(&a)
    }
    fn is_in_interior(&mut self, r: GlobalFormId) -> bool {
        self.interiors.contains(&r)
    }
    fn parent_cell(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
        self.cells.get(&r).copied()
    }
    fn worldspace(&mut self, r: GlobalFormId) -> Option<GlobalFormId> {
        self.worldspaces.get(&r).copied()
    }
    fn form_list(&mut self, l: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        self.lists.get(&l).cloned()
    }
    fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> i32 {
        self.relations.get(&(a, b)).copied().unwrap_or(0)
    }
    fn voice_type(&mut self, a: GlobalFormId) -> Option<GlobalFormId> {
        self.voices.get(&a).copied()
    }
    fn keyword_data(&mut self, l: GlobalFormId, k: GlobalFormId) -> f32 {
        self.keyword_data.get(&(l, k)).copied().unwrap_or(0.0)
    }
    fn is_unique(&mut self, a: GlobalFormId) -> bool {
        self.unique.contains(&a)
    }
    fn crafting(&mut self) -> Option<Crafting> {
        self.crafting
    }
    fn form_has_keyword(&mut self, f: GlobalFormId, k: GlobalFormId) -> bool {
        self.keywords.contains(&(f, k))
    }
    fn gold(&mut self, a: GlobalFormId) -> Option<f32> {
        (!self.mute).then(|| self.gold.get(&a).copied().unwrap_or(0.0))
    }
    fn is_equipped(&mut self, a: GlobalFormId, i: GlobalFormId) -> Option<bool> {
        (!self.mute).then(|| self.equipped.contains(&(a, i)))
    }
    fn shout_equipped(&mut self, a: GlobalFormId, s: GlobalFormId) -> Option<bool> {
        (!self.mute).then(|| self.shouts.contains(&(a, s)))
    }
    fn offers_services_now(&mut self, a: GlobalFormId) -> Option<bool> {
        (!self.mute).then(|| self.serving.contains(&a))
    }
    fn is_victim(&mut self, a: GlobalFormId) -> Option<bool> {
        (!self.mute).then(|| self.victims.contains(&a))
    }
    fn in_friend_state_with_player(&mut self, a: GlobalFormId) -> Option<bool> {
        (!self.mute).then(|| self.friends.contains(&a))
    }
    fn script_variable(&mut self, r: GlobalFormId, name: &str) -> Option<f32> {
        self.script_vars.get(&(r, name.to_owned())).copied()
    }
    fn speech_would_succeed(&mut self, a: GlobalFormId, how: Persuasion) -> Option<bool> {
        let set = match how {
            Persuasion::Bribe => &self.bribable,
            Persuasion::Intimidate => &self.scared,
        };
        (!self.mute).then(|| set.contains(&a))
    }
    fn speech_done(&mut self, a: GlobalFormId, how: Persuasion) -> Option<bool> {
        let set = match how {
            Persuasion::Bribe => &self.bribed,
            Persuasion::Intimidate => &self.intimidated,
        };
        (!self.mute).then(|| set.contains(&a))
    }
}

fn eval(m: &mut Mock, subject: Option<u32>, list: &[C]) -> bool {
    let conds: Vec<Cond> = list.iter().map(C::build).collect();
    Evaluator::new().evaluate(&conds, Subjects::subject(subject.map(g)), m)
}

const QUEST: u32 = 0xD00;
const ACTOR: u32 = 0xA00;

#[test]
fn or_binds_tighter_than_and() {
    let mut m = Mock::default();
    m.stages.insert(g(QUEST), 10);
    let stage_is = |s: f32| c(58, EQ, s).p1(QUEST);
    // A AND (B OR C) AND D with A, C, D true and B false.
    assert!(eval(
        &mut m,
        None,
        &[
            stage_is(10.0),
            stage_is(5.0).or(),
            stage_is(10.0),
            stage_is(10.0)
        ]
    ));
    // (B OR B) AND A fails.
    assert!(!eval(
        &mut m,
        None,
        &[stage_is(5.0).or(), stage_is(5.0), stage_is(10.0)]
    ));
    // A OR B with only the second true; the last OR flag joins nothing.
    assert!(eval(
        &mut m,
        None,
        &[stage_is(5.0).or(), stage_is(10.0).or()]
    ));
    // B AND (A OR B): the first group fails.
    assert!(!eval(
        &mut m,
        None,
        &[stage_is(5.0), stage_is(10.0).or(), stage_is(5.0)]
    ));
    assert!(eval(&mut m, None, &[]));
}

#[test]
fn operators_and_global_comparison() {
    let mut m = Mock::default();
    m.stages.insert(g(QUEST), 10);
    m.globals.insert(g(0x800), 10.0);
    for (kind, v, want) in [
        (EQ, 10.0, true),
        (NE, 10.0, false),
        (GT, 5.0, true),
        (GE, 10.0, true),
        (LT, 10.0, false),
        (0xA0, 10.0, true),
        (0xC0, 10.0, false),
    ] {
        assert_eq!(
            eval(&mut m, None, &[c(58, kind, v).p1(QUEST)]),
            want,
            "{kind:x}"
        );
    }
    assert!(eval(
        &mut m,
        None,
        &[c(58, EQ, 0.0).p1(QUEST).global(0x800)]
    ));
    // GetGlobalValue.
    assert!(eval(&mut m, None, &[c(74, GE, 10.0).p1(0x800)]));
    assert!(!eval(&mut m, None, &[c(74, GT, 10.0).p1(0x800)]));
}

#[test]
fn quest_functions() {
    let mut m = Mock::default();
    m.done.insert((g(QUEST), 20));
    m.running.insert(g(QUEST));
    m.completed.insert(g(QUEST));
    m.vars.insert((g(QUEST), "::Done_var".into()), 1.0);
    assert!(eval(&mut m, None, &[c(59, EQ, 1.0).p1(QUEST).p2(20)]));
    assert!(eval(&mut m, None, &[c(59, EQ, 0.0).p1(QUEST).p2(30)]));
    assert!(eval(&mut m, None, &[c(56, EQ, 1.0).p1(QUEST)]));
    assert!(eval(&mut m, None, &[c(543, EQ, 1.0).p1(QUEST)]));
    assert!(eval(&mut m, None, &[c(56, EQ, 0.0).p1(QUEST + 1)]));
    assert!(eval(
        &mut m,
        None,
        &[c(629, EQ, 1.0).p1(QUEST).cis2("::Done_var")]
    ));
    assert!(eval(
        &mut m,
        None,
        &[c(629, EQ, 0.0).p1(QUEST).cis2("::Other_var")]
    ));
}

#[test]
fn actor_functions_on_the_subject() {
    let mut m = Mock::default();
    let (npc, faction, race, keyword) = (0x100, 0x200, 0x300, 0x400);
    m.bases.insert(g(ACTOR), g(npc));
    m.ranks.insert((g(ACTOR), g(faction)), 2);
    m.ranks.insert((g(ACTOR), g(faction + 1)), -1);
    m.races.insert(g(ACTOR), g(race));
    m.female.insert(g(ACTOR));
    m.levels.insert(g(ACTOR), 12);
    m.keywords.insert((g(ACTOR), g(keyword)));
    m.dead.insert(g(ACTOR));
    m.disabled.insert(g(ACTOR));
    m.children.insert(g(ACTOR));
    let s = Some(ACTOR);
    assert!(eval(&mut m, s, &[c(72, EQ, 1.0).p1(npc)]));
    assert!(eval(&mut m, s, &[c(72, EQ, 1.0).p1(ACTOR)]));
    assert!(eval(&mut m, s, &[c(72, EQ, 0.0).p1(npc + 1)]));
    assert!(eval(&mut m, s, &[c(71, EQ, 1.0).p1(faction)]));
    assert!(eval(&mut m, s, &[c(71, EQ, 0.0).p1(faction + 1)]));
    assert!(eval(&mut m, s, &[c(73, EQ, 2.0).p1(faction)]));
    assert!(eval(&mut m, s, &[c(73, EQ, -1.0).p1(faction + 1)]));
    assert!(eval(&mut m, s, &[c(73, EQ, -1.0).p1(faction + 2)]));
    assert!(eval(&mut m, s, &[c(69, EQ, 1.0).p1(race)]));
    assert!(eval(&mut m, s, &[c(70, EQ, 1.0).p1(1)]));
    assert!(eval(&mut m, s, &[c(70, EQ, 0.0).p1(0)]));
    assert!(eval(&mut m, s, &[c(80, GE, 12.0)]));
    assert!(eval(&mut m, s, &[c(560, EQ, 1.0).p1(keyword)]));
    assert!(eval(&mut m, s, &[c(46, EQ, 1.0)]));
    assert!(eval(&mut m, s, &[c(35, EQ, 1.0)]));
    assert!(eval(&mut m, s, &[c(491, EQ, 2.0)]));
    assert!(eval(&mut m, s, &[c(365, EQ, 1.0)]));
    // Not available yet: 0.
    assert!(eval(&mut m, s, &[c(47, EQ, 0.0).p1(0x500)]));
    // No subject: functions of the subject give 0, GetFactionRank -1.
    assert!(eval(&mut m, None, &[c(46, EQ, 0.0), c(80, EQ, 0.0)]));
    assert!(eval(&mut m, None, &[c(73, EQ, -1.0).p1(faction)]));
    assert!(eval(&mut m, None, &[c(72, EQ, 0.0).p1(npc)]));
}

#[test]
fn teammates_are_the_hosts() {
    let mut m = Mock::default();
    let s = Some(ACTOR);
    assert!(eval(&mut m, s, &[c(453, EQ, 0.0), c(454, EQ, 0.0)]));
    m.team.insert(g(ACTOR));
    assert!(eval(&mut m, s, &[c(453, EQ, 1.0), c(454, EQ, 1.0)]));
}

#[test]
fn get_friend_hit_counts_the_subjects_blows() {
    let mut m = Mock::default();
    let s = Some(ACTOR);
    assert!(eval(&mut m, s, &[c(288, EQ, 0.0)]));
    m.friend_hits.insert(g(ACTOR), 2);
    assert!(eval(&mut m, s, &[c(288, EQ, 2.0)]));
}

#[test]
fn locations_cells_and_ref_types() {
    let mut m = Mock::default();
    let (hold, city, house, kw, cell, ref_type) = (0x50, 0x51, 0x52, 0x60, 0x70, 0x80);
    m.parents.insert(g(house), g(city));
    m.parents.insert(g(city), g(hold));
    m.current.insert(g(ACTOR), g(house));
    m.editor.insert(g(ACTOR), g(city));
    m.cells.insert(g(ACTOR), g(cell));
    m.keywords.insert((g(city), g(kw)));
    m.location_aliases.insert(3, g(city));
    m.ref_types.insert(g(ACTOR), vec![g(ref_type)]);
    m.loc_ref_types.insert((g(city), g(ref_type)));
    let s = Some(ACTOR);
    assert!(eval(&mut m, s, &[c(359, EQ, 1.0).p1(hold)]));
    assert!(eval(&mut m, s, &[c(359, EQ, 1.0).p1(house)]));
    assert!(eval(&mut m, s, &[c(565, EQ, 1.0).p1(hold)]));
    assert!(eval(&mut m, s, &[c(565, EQ, 0.0).p1(house)]));
    assert!(eval(&mut m, s, &[c(360, EQ, 1.0).p1(3)]));
    assert!(eval(&mut m, s, &[c(567, EQ, 1.0).p1(3)]));
    assert!(eval(&mut m, s, &[c(67, EQ, 1.0).p1(cell)]));
    assert!(eval(&mut m, s, &[c(67, EQ, 0.0).p1(cell + 1)]));
    assert!(eval(&mut m, s, &[c(561, EQ, 1.0).p1(ref_type)]));
    assert!(eval(&mut m, None, &[c(605, EQ, 1.0).p1(3).p2(city)]));
    assert!(eval(&mut m, None, &[c(605, EQ, 0.0).p1(3).p2(hold)]));
    assert!(eval(&mut m, None, &[c(610, EQ, 1.0).p1(3).p2(kw)]));
    // Location aliases match locations as the subject.
    assert!(eval(&mut m, Some(city), &[c(562, EQ, 1.0).p1(kw)]));
    assert!(eval(&mut m, Some(city), &[c(563, EQ, 1.0).p1(ref_type)]));
    assert!(eval(&mut m, Some(hold), &[c(563, EQ, 0.0).p1(ref_type)]));
    // On a reference, the location it is in; `HasKeyword` asks the
    // reference itself.
    m.current.insert(g(ACTOR), g(city));
    assert!(eval(&mut m, s, &[c(562, EQ, 1.0).p1(kw)]));
    assert!(eval(&mut m, s, &[c(560, EQ, 0.0).p1(kw)]));
}

#[test]
fn run_on_targets_aliases_and_swap() {
    let mut m = Mock::default();
    let other = 0xA01;
    m.dead.insert(g(other));
    m.aliases.insert(2, g(other));
    m.linked.insert((g(ACTOR), None), g(other));
    let (kw, alive) = (0x840, 0xA02);
    m.linked.insert((g(ACTOR), Some(g(kw))), g(alive));
    let s = Some(ACTOR);
    // Subject is alive; reference, alias and linked ref are dead.
    assert!(eval(&mut m, s, &[c(46, EQ, 0.0)]));
    assert!(eval(&mut m, s, &[c(46, EQ, 1.0).run_on(2, other, -1)]));
    assert!(eval(&mut m, s, &[c(46, EQ, 1.0).run_on(5, 0, 2)]));
    assert!(eval(&mut m, s, &[c(46, EQ, 1.0).run_on(4, 0, -1)]));
    assert!(eval(&mut m, s, &[c(46, EQ, 1.0).run_on(4, 0, 0)]));
    // Parameter 3 of a linked reference is the link keyword.
    assert!(eval(&mut m, s, &[c(46, EQ, 0.0).run_on(4, 0, kw as i32)]));
    // A location alias: LocationHasKeyword runs on its location.
    let loc = 0x861;
    m.location_aliases.insert(3, g(loc));
    m.keywords.insert((g(loc), g(kw)));
    assert!(eval(&mut m, s, &[c(562, EQ, 1.0).p1(kw).run_on(5, 0, 3)]));
    // Package and event data give nothing to run on.
    assert!(eval(&mut m, s, &[c(80, EQ, 0.0).run_on(6, 0, -1)]));
    // Target, and swapping subject and target.
    let conds = [c(46, EQ, 1.0).run_on(1, 0, -1).build()];
    let who = Subjects {
        subject: Some(g(ACTOR)),
        target: Some(g(other)),
    };
    assert!(Evaluator::new().evaluate(&conds, who, &mut m));
    let conds = [c(46, EQ, 1.0).flag(FLAG_SWAP_SUBJECT_TARGET).build()];
    assert!(Evaluator::new().evaluate(&conds, who, &mut m));
    // GetIsAliasRef and GetIsReference; with "use aliases" a reference
    // parameter is an alias id.
    assert!(eval(&mut m, Some(other), &[c(566, EQ, 1.0).p1(2)]));
    assert!(eval(&mut m, Some(other), &[c(136, EQ, 1.0).p1(other)]));
    assert!(eval(
        &mut m,
        Some(other),
        &[c(136, EQ, 1.0).p1(2).flag(FLAG_USE_ALIASES)]
    ));
    assert!(eval(&mut m, s, &[c(566, EQ, 0.0).p1(7)]));
}

#[test]
fn link_keywords_from_plugins_past_the_128th_are_not_negative_ids() {
    // A FormID whose top byte is 0x80 or more reads as a negative i32 in
    // the CTDA; only 0 and 0xFFFFFFFF mean "no keyword".
    let mut m = Mock::default();
    let target = 0xA01;
    m.dead.insert(g(target));
    let high = [0x8000_0840u32, 0x8100_0840, 0xC800_0001, 0xFE00_0800];
    for kw in high {
        m.linked.insert((g(ACTOR), Some(g(kw))), g(target));
    }
    m.linked.insert((g(ACTOR), None), g(0xA02));
    let s = Some(ACTOR);
    for kw in high {
        let cond = c(46, EQ, 1.0).run_on(4, 0, kw as i32).build();
        assert_eq!(cond.link_keyword, Some(g(kw)), "{kw:08X}");
        assert!(eval(&mut m, s, &[c(46, EQ, 1.0).run_on(4, 0, kw as i32)]));
    }
    // 0 and 0xFFFFFFFF: the link without a keyword (the live one is alive).
    for none in [0, -1] {
        let cond = c(46, EQ, 0.0).run_on(4, 0, none).build();
        assert_eq!(cond.link_keyword, None, "{none}");
        assert!(eval(&mut m, s, &[c(46, EQ, 0.0).run_on(4, 0, none)]));
    }
    // Other run-on types never read parameter 3 as a keyword.
    assert_eq!(
        c(46, EQ, 0.0)
            .run_on(2, 0, 0x8100_0840u32 as i32)
            .build()
            .link_keyword,
        None
    );
}

#[test]
fn form_parameters_with_a_high_top_byte_resolve() {
    let mut m = Mock::default();
    let (item, quest) = (0x8100_0801u32, 0x9000_0D00u32);
    m.stages.insert(g(quest), 20);
    m.running.insert(g(quest));
    // Form parameters and the reference are read as unsigned.
    assert!(eval(&mut m, None, &[c(58, EQ, 20.0).p1(quest)]));
    assert!(eval(&mut m, None, &[c(56, EQ, 1.0).p1(quest)]));
    let cond = c(136, EQ, 1.0).p1(item).build();
    assert_eq!(cond.params[0], Param::Form(Some(g(item))));
    let cond = c(46, EQ, 0.0).run_on(2, item, -1).build();
    assert_eq!(cond.reference, Some(g(item)));
}

#[test]
fn unknown_functions_pass_and_are_counted() {
    let mut m = Mock {
        random: 40,
        ..Default::default()
    };
    let mut e = Evaluator::new();
    let conds = [
        c(0, EQ, 5.0).build(),
        c(0, EQ, 5.0).build(),
        c(2000, EQ, 1.0).build(),
    ];
    assert!(e.evaluate(&conds, Subjects::default(), &mut m));
    assert_eq!(e.unknown_functions().get("GetWantBlocking"), Some(&2));
    assert_eq!(e.unknown_functions().get("#2000"), Some(&1));
    // GetActorValue is stubbed: without actor values it passes and is
    // counted.
    let conds = [c(14, EQ, 5.0).p1(24).build()];
    let who = Subjects {
        subject: Some(g(ACTOR)),
        target: None,
    };
    assert!(e.evaluate(&conds, who, &mut m));
    assert_eq!(e.unknown_functions().get("GetActorValue"), Some(&1));
    // Skipped group members are not evaluated.
    let conds = [c(77, LT, 50.0).or().build(), c(1, EQ, 0.0).build()];
    assert!(e.evaluate(&conds, Subjects::default(), &mut m));
    assert!(!e.unknown_functions().contains_key("GetDistance"));
    for f in IMPLEMENTED {
        assert!(sky_records::condition::function_name(*f).is_some(), "{f}");
    }
}

/// The list of functions is the match's, so what reads it is not misled.
#[test]
fn every_evaluated_function_is_listed() {
    // A checkout on Windows may end its lines with CRLF.
    let source = include_str!("eval.rs").replace("\r\n", "\n");
    let body = &source[source.find("\nfn function(").expect("the match")..];
    let body = &body[..body.find("\n    })\n}").expect("its end")];
    let mut arms: Vec<u16> = body
        .lines()
        // The arms of the match itself, not of the matches inside it.
        .filter_map(|l| l.strip_prefix("        ").filter(|a| !a.starts_with(' ')))
        .filter_map(|a| a.split_once(" =>"))
        .flat_map(|(arm, _)| arm.split(" | ").map(|n| n.parse().ok()))
        .flatten()
        .collect();
    arms.sort_unstable();
    assert_eq!(arms, IMPLEMENTED);
}

#[test]
fn a_dead_count_nobody_knows_is_unknown() {
    let mut m = Mock::default();
    let count = [c(84, GE, 1.0).p1(0x100).build()];
    let who = Subjects::subject(Some(g(ACTOR)));
    for strict in [false, true] {
        let mut e = Evaluator::new();
        e.set_strict(strict);
        assert_eq!(e.evaluate(&count, who, &mut m), !strict);
        assert_eq!(e.unknown_functions().get("GetDeadCount"), Some(&1));
    }
    // With no base named nobody is asked: 0.
    let mut e = Evaluator::new();
    e.set_strict(true);
    assert!(e.evaluate(&[c(84, EQ, 0.0).build()], who, &mut m));
    assert!(e.unknown_functions().is_empty());
}

const PLAYER: u32 = 0x14;

#[test]
fn keyword_data_of_the_current_location() {
    let (location, keyword) = (g(0x30), g(0x31));
    let mut m = Mock::default();
    let list = [c(651, EQ, 1.0).p1(0x31)];
    // No location, and one with no data: 0.
    assert!(!eval(&mut m, Some(ACTOR), &list));
    m.current.insert(g(ACTOR), location);
    assert!(!eval(&mut m, Some(ACTOR), &list));
    m.keyword_data.insert((location, keyword), 1.0);
    assert!(eval(&mut m, Some(ACTOR), &list));
}

#[test]
fn dialogue_functions() {
    let (voice, other_voice, list) = (g(0x10), g(0x11), g(0x12));
    let (spell, perk, package, race) = (g(0x20), g(0x21), g(0x22), g(0x23));
    let (location, keyword) = (g(0x30), g(0x31));
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    m.voices.insert(g(ACTOR), voice);
    m.lists.insert(list, vec![other_voice, voice]);
    m.lists.insert(g(0x13), vec![g(0xB00)]);
    m.bases.insert(g(ACTOR), g(0xB00));
    m.positions.insert(g(ACTOR), [0.0, 0.0, 0.0]);
    m.positions.insert(g(PLAYER), [3.0, 4.0, 0.0]);
    m.talked.insert(g(ACTOR));
    m.packages.insert(g(ACTOR), package);
    m.talking = Some(g(ACTOR));
    m.spells.insert((g(ACTOR), spell));
    m.perks.insert((g(ACTOR), perk));
    m.base_values.insert((g(ACTOR), 24), 80.0);
    m.fighting.insert(g(ACTOR));
    m.interiors.insert(g(ACTOR));
    m.relations.insert((g(ACTOR), g(PLAYER)), 3);
    m.races.insert(g(PLAYER), race);
    m.female.insert(g(PLAYER));
    m.keyword_data.insert((location, keyword), 2.0);
    m.unique.insert(g(ACTOR));
    let a = Some(ACTOR);
    // GetIsVoiceType: the voice type itself or a form list holding it.
    assert!(eval(&mut m, a, &[c(426, EQ, 1.0).p1(0x10)]));
    assert!(eval(&mut m, a, &[c(426, EQ, 1.0).p1(0x12)]));
    assert!(eval(&mut m, a, &[c(426, EQ, 0.0).p1(0x11)]));
    // IsInList: the subject or its base.
    assert!(eval(&mut m, a, &[c(372, EQ, 1.0).p1(0x13)]));
    assert!(eval(&mut m, a, &[c(372, EQ, 0.0).p1(0x12)]));
    // GetDistance to a reference.
    assert!(eval(&mut m, a, &[c(1, EQ, 5.0).p1(PLAYER)]));
    // GetWithinDistance: nearer than the distance, not at it; nobody is
    // not near.
    for (distance, within) in [(5.5_f32, 1.0), (5.0, 0.0), (f32::NAN, 0.0)] {
        let near = c(639, EQ, within).p1(PLAYER).p2(distance.to_bits());
        assert!(eval(&mut m, a, &[near]), "{distance}");
    }
    assert!(eval(&mut m, a, &[c(639, EQ, 0.0).p2(5000.0_f32.to_bits())]));
    assert!(eval(&mut m, a, &[c(50, EQ, 1.0)]));
    assert!(eval(&mut m, a, &[c(161, EQ, 1.0).p1(0x22)]));
    assert!(eval(&mut m, a, &[c(161, EQ, 0.0).p1(0x21)]));
    assert!(eval(&mut m, a, &[c(249, EQ, 1.0)]));
    assert!(eval(&mut m, a, &[c(264, EQ, 1.0).p1(0x20)]));
    assert!(eval(&mut m, a, &[c(448, EQ, 1.0).p1(0x21)]));
    assert!(eval(&mut m, a, &[c(277, GE, 80.0).p1(24)]));
    assert!(eval(&mut m, a, &[c(289, EQ, 1.0)]));
    assert!(eval(&mut m, a, &[c(300, EQ, 1.0)]));
    assert!(eval(&mut m, a, &[c(403, EQ, 3.0).p1(PLAYER)]));
    assert!(eval(&mut m, a, &[c(641, EQ, 1.0)]));
    // The player's race and sex, whoever the subject is.
    assert!(eval(&mut m, a, &[c(130, EQ, 1.0).p1(0x23)]));
    assert!(eval(&mut m, a, &[c(131, EQ, 1.0).p1(1)]));
    assert!(eval(&mut m, a, &[c(131, EQ, 0.0).p1(0)]));
    assert!(eval(&mut m, a, &[c(606, EQ, 2.0).p1(0x30).p2(0x31)]));
    // Nothing follows, plays a scene or is summoned yet.
    for f in [453, 590, 700] {
        assert!(eval(&mut m, a, &[c(f, EQ, 0.0)]), "{f}");
    }
}

/// What perks, sneaking and crime ask.
#[test]
fn perk_sneak_and_crime_functions() {
    let (sword, spell, perk, keyword, effect) = (g(0x40), g(0x41), g(0x42), g(0x43), g(0x44));
    let (faction, other) = (g(0x50), g(0x51));
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    let a = Some(ACTOR);
    // Nobody sneaks, blocks, guards or trespasses until told so.
    for f in [286, 569, 125, 145, 61, 497] {
        assert!(eval(&mut m, a, &[c(f, EQ, 0.0)]), "{f}");
    }
    m.alarmed.insert(g(ACTOR));
    m.can_pay.insert(g(ACTOR));
    for f in [61, 497] {
        assert!(eval(&mut m, a, &[c(f, EQ, 1.0)]), "{f}");
    }
    m.sneaking.insert(g(ACTOR));
    m.blocking.insert(g(ACTOR));
    m.guards.insert(g(ACTOR));
    m.trespassing.insert(g(ACTOR));
    for f in [286, 569, 125, 145] {
        assert!(eval(&mut m, a, &[c(f, EQ, 1.0)]), "{f}");
    }
    // IsDualCasting is the subject's; EffectWasDualCast is the effect's.
    assert!(eval(&mut m, a, &[c(627, EQ, 0.0), c(724, EQ, 0.0)]));
    m.dual_casting.insert(g(ACTOR));
    assert!(eval(&mut m, a, &[c(627, EQ, 1.0), c(724, EQ, 0.0)]));
    assert!(eval(&mut m, Some(0x99), &[c(627, EQ, 0.0)]), "someone else");
    m.dual_effect = true;
    assert!(eval(&mut m, a, &[c(724, EQ, 1.0)]));
    // GetDetected: the subject has detected the one named.
    assert!(eval(&mut m, a, &[c(45, EQ, 0.0).p1(PLAYER)]));
    m.detected.insert((g(ACTOR), g(PLAYER)));
    assert!(eval(&mut m, a, &[c(45, EQ, 1.0).p1(PLAYER)]));
    // The weapon, the spell: the subject is the item.
    m.weapon_skills.insert(sword, 6);
    assert!(eval(&mut m, Some(0x40), &[c(109, EQ, 1.0).p1(6)]));
    assert!(eval(&mut m, Some(0x40), &[c(109, EQ, 0.0).p1(7)]));
    assert!(eval(&mut m, a, &[c(109, EQ, 0.0).p1(6)]), "not a weapon");
    m.spell_skills.insert(spell, 20);
    m.casting_perks.insert(spell, perk);
    assert!(eval(&mut m, Some(0x41), &[c(696, EQ, 1.0).p1(20)]));
    assert!(eval(&mut m, Some(0x41), &[c(696, EQ, 0.0).p1(18)]));
    assert!(eval(&mut m, Some(0x41), &[c(713, EQ, 1.0).p1(0x42)]));
    assert!(eval(&mut m, Some(0x41), &[c(713, EQ, 0.0).p1(0x43)]));
    assert!(eval(&mut m, Some(0x41), &[c(693, EQ, 0.0).p1(0x43)]));
    m.keywords.insert((spell, keyword));
    assert!(eval(&mut m, Some(0x41), &[c(693, EQ, 1.0).p1(0x43)]));
    // What the actor wears, the effects on it, its values as shares.
    assert!(eval(&mut m, a, &[c(682, EQ, 0.0).p1(0x43)]));
    m.worn.insert((g(ACTOR), keyword));
    assert!(eval(&mut m, a, &[c(682, EQ, 1.0).p1(0x43)]));
    // 722 counts the pieces (the Guild's full sets ask for four).
    assert!(eval(&mut m, a, &[c(722, EQ, 0.0).p1(0x43)]));
    assert!(!eval(&mut m, a, &[c(722, EQ, 4.0).p1(0x43)]));
    m.apparel.insert((g(ACTOR), keyword), 4);
    assert!(eval(&mut m, a, &[c(722, EQ, 4.0).p1(0x43)]));
    m.effects.insert((g(ACTOR), effect));
    assert!(eval(&mut m, a, &[c(214, EQ, 1.0).p1(0x44)]));
    assert!(eval(&mut m, a, &[c(214, EQ, 0.0).p1(0x43)]));
    m.percents.insert((g(ACTOR), 24), 0.5);
    assert!(eval(&mut m, a, &[c(640, LT, 0.6).p1(24)]));
    // Bounties are the player's, whoever is asked.
    m.bounties.insert(faction, (40.0, 5.0));
    assert!(eval(&mut m, a, &[c(459, EQ, 45.0).p1(0x50)]));
    assert!(eval(&mut m, a, &[c(375, EQ, 40.0).p1(0x50)]));
    assert!(eval(&mut m, a, &[c(376, EQ, 5.0).p1(0x50)]));
    assert!(eval(&mut m, a, &[c(459, EQ, 0.0).p1(0x51)]));
    assert!(eval(&mut m, None, &[c(459, GT, 0.0).p1(0x50)]));
    m.crime_factions.insert(g(ACTOR), faction);
    assert!(eval(&mut m, a, &[c(152, EQ, 1.0).p1(0x50)]));
    // No faction named: the subject's own crime faction.
    assert!(eval(&mut m, a, &[c(459, EQ, 45.0)]));
    assert!(eval(&mut m, None, &[c(459, EQ, 0.0)]));
    assert!(eval(&mut m, a, &[c(152, EQ, 0.0).p1(0x51)]));
    let _ = other;
    // GetDaysInJail: none before a sentence was served, then its days.
    assert!(eval(&mut m, None, &[c(499, EQ, 0.0)]));
    m.jail_days = 3.0;
    assert!(eval(&mut m, None, &[c(499, EQ, 3.0)]));
    assert!(eval(&mut m, None, &[c(499, GT, 2.0)]));
    assert!(!eval(&mut m, None, &[c(499, GT, 3.0)]));
}

#[test]
fn where_the_subject_is_and_what_it_does() {
    let (cell, tamriel, sovngarde, spaces) = (g(0x40), g(0x41), g(0x42), g(0x43));
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    let a = Some(ACTOR);
    // GetInSameCell: false while either cell is unknown.
    assert!(eval(&mut m, a, &[c(32, EQ, 0.0).p1(PLAYER)]));
    m.cells.insert(g(ACTOR), cell);
    assert!(eval(&mut m, a, &[c(32, EQ, 0.0).p1(PLAYER)]));
    m.cells.insert(g(PLAYER), cell);
    assert!(eval(&mut m, a, &[c(32, EQ, 1.0).p1(PLAYER)]));
    m.cells.insert(g(PLAYER), g(0x44));
    assert!(eval(&mut m, a, &[c(32, EQ, 0.0).p1(PLAYER)]));
    // GetInWorldspace: the worldspace or a form list of them; never
    // inside.
    assert!(eval(&mut m, a, &[c(310, EQ, 0.0).p1(0x41)]));
    m.worldspaces.insert(g(ACTOR), tamriel);
    m.lists.insert(spaces, vec![sovngarde, tamriel]);
    assert!(eval(&mut m, a, &[c(310, EQ, 1.0).p1(0x41)]));
    assert!(eval(&mut m, a, &[c(310, EQ, 0.0).p1(0x42)]));
    assert!(eval(&mut m, a, &[c(310, EQ, 1.0).p1(0x43)]));
    // IsWeaponOut: drawn while fighting. IsSneaking: nobody sneaks yet.
    assert!(eval(&mut m, a, &[c(263, EQ, 0.0), c(286, EQ, 0.0)]));
    m.fighting.insert(g(ACTOR));
    assert!(eval(&mut m, a, &[c(263, EQ, 1.0), c(286, EQ, 0.0)]));
    // They are known to the strict evaluation.
    let mut e = Evaluator::new();
    e.set_strict(true);
    let conds = [
        c(32, EQ, 0.0).p1(PLAYER).build(),
        c(310, EQ, 1.0).p1(0x41).build(),
        c(263, EQ, 1.0).build(),
        c(286, EQ, 0.0).build(),
    ];
    let subjects = Subjects {
        subject: Some(g(ACTOR)),
        ..Default::default()
    };
    assert!(e.evaluate(&conds, subjects, &mut m));
    assert!(e.unknown_functions().is_empty());
}

#[test]
fn strict_evaluation_fails_unknown_functions() {
    let mut m = Mock::default();
    let mut e = Evaluator::new();
    let conds = [c(0, EQ, 5.0).build()];
    e.set_strict(true);
    assert!(!e.evaluate(&conds, Subjects::default(), &mut m));
    assert_eq!(e.unknown_functions().get("GetWantBlocking"), Some(&1));
    e.set_strict(false);
    assert!(e.evaluate(&conds, Subjects::default(), &mut m));
}

/// `HasLoaded3D` of the reference asked, unknown where the host cannot
/// tell.
#[test]
fn has_loaded_3d_asks_the_host() {
    let mut m = Mock::default();
    let loaded = [c(555, EQ, 1.0)];
    let gone = [c(555, EQ, 0.0)];
    m.loaded = Some([g(ACTOR)].into());
    assert!(eval(&mut m, Some(ACTOR), &loaded));
    assert!(!eval(&mut m, Some(ACTOR), &gone));
    assert!(eval(&mut m, Some(QUEST), &gone));
    let mut strict = Evaluator::new();
    strict.set_strict(true);
    m.loaded = None;
    let conds = [c(555, EQ, 1.0).build()];
    assert!(!strict.evaluate(&conds, Subjects::subject(Some(g(ACTOR))), &mut m));
}

/// What the lockpicking and pickpocketing perks ask: `GetLockLevel` of
/// the lock, `GetSleeping` and `IsEssential` of the mark, `IsPoison` of
/// the item placed.
#[test]
fn thievery_functions() {
    let mut m = Mock::default();
    let a = Some(ACTOR);
    for f in [49, 65, 354, 721] {
        assert!(eval(&mut m, a, &[c(f, EQ, 0.0)]), "{f}");
    }
    m.locks.insert(g(ACTOR), 50);
    m.sleeping.insert(g(ACTOR));
    m.essential.insert(g(ACTOR));
    m.poisons.insert(g(ACTOR));
    assert!(eval(&mut m, a, &[c(65, GE, 50.0), c(65, LT, 75.0)]));
    assert!(eval(
        &mut m,
        a,
        &[c(49, EQ, 3.0), c(354, EQ, 1.0), c(721, EQ, 1.0)]
    ));
    let mut e = Evaluator::new();
    e.set_strict(true);
    let conds = [c(49, NE, 0.0).build(), c(65, LT, 75.0).build()];
    assert!(e.evaluate(&conds, Subjects::subject(Some(g(ACTOR))), &mut m));
    assert!(e.unknown_functions().is_empty());
}

/// An evaluator told what unknown functions read compares that value
/// instead of passing or failing: the idle tree reads them as 0 (the
/// actor is not jumping, carrying or swimming).
#[test]
fn unknown_functions_can_read_a_value() {
    let mut m = Mock::default();
    let mut e = Evaluator::new();
    e.set_unknown_value(Some(0.0));
    assert!(e.evaluate(&[c(0, EQ, 0.0).build()], Subjects::default(), &mut m));
    assert!(!e.evaluate(&[c(0, EQ, 1.0).build()], Subjects::default(), &mut m));
    assert_eq!(e.unknown_functions().get("GetWantBlocking"), Some(&2));
    e.set_unknown_value(None);
    assert!(e.evaluate(&[c(0, EQ, 1.0).build()], Subjects::default(), &mut m));
}

/// The furniture functions the idle tree asks: what the subject's
/// furniture is for, the side it gets in from, how far it is in sitting
/// down, and whether it gets in or out at once. Without furniture they
/// are 0; a game that does not say is unknown (passes, counted).
#[test]
fn furniture_functions() {
    let mut m = Mock::default();
    let a = Some(ACTOR);
    // IsFurnitureAnimType, IsFurnitureEntryType, GetSitting,
    // IsEnteringInteractionQuick, IsExitingInteractionQuick.
    let mut e = Evaluator::new();
    e.set_strict(true);
    let subjects = Subjects::subject(Some(g(ACTOR)));
    assert!(!e.evaluate(&[c(613, EQ, 1.0).p1(1).build()], subjects, &mut m));
    assert_eq!(e.unknown_functions().get("IsFurnitureAnimType"), Some(&1));
    m.furniture.insert(
        g(ACTOR),
        FurnitureUse {
            anim_type: 1,
            entry_type: 0x80000,
            sitting: 2,
            quick: false,
        },
    );
    assert!(eval(
        &mut m,
        a,
        &[c(613, EQ, 1.0).p1(1), c(613, EQ, 0.0).p1(2)]
    ));
    assert!(eval(
        &mut m,
        a,
        &[c(614, EQ, 1.0).p1(0x80000), c(614, EQ, 0.0).p1(0x10000)]
    ));
    assert!(eval(
        &mut m,
        a,
        &[c(159, EQ, 2.0), c(631, EQ, 0.0), c(703, EQ, 0.0)]
    ));
    // Getting up: GetSitting 3 to 4.
    m.furniture.get_mut(&g(ACTOR)).expect("seat").sitting = 4;
    assert!(eval(&mut m, a, &[c(159, GE, 3.0), c(159, 0xA0, 4.0)]));
    m.furniture.get_mut(&g(ACTOR)).expect("seat").quick = true;
    // In a hurry out, not in; and the other way about while sitting down.
    assert!(eval(&mut m, a, &[c(631, EQ, 0.0), c(703, EQ, 1.0)]));
    m.furniture.get_mut(&g(ACTOR)).expect("seat").sitting = 2;
    assert!(eval(&mut m, a, &[c(631, EQ, 1.0), c(703, EQ, 0.0)]));
    m.furniture.get_mut(&g(ACTOR)).expect("seat").sitting = 4;
    let mut e = Evaluator::new();
    e.set_strict(true);
    let conds = [
        c(613, EQ, 1.0).p1(1).build(),
        c(614, EQ, 1.0).p1(0x80000).build(),
        c(159, EQ, 4.0).build(),
        c(631, EQ, 0.0).build(),
        c(703, EQ, 1.0).build(),
    ];
    assert!(e.evaluate(&conds, subjects, &mut m));
    assert!(e.unknown_functions().is_empty());
    // A bed: GetSleeping says how far, GetSitting is 0.
    m.furniture.get_mut(&g(ACTOR)).expect("bed").anim_type = 2;
    assert!(eval(&mut m, a, &[c(49, EQ, 4.0), c(159, EQ, 0.0)]));
    m.furniture.get_mut(&g(ACTOR)).expect("bed").anim_type = 1;
    assert!(eval(&mut m, a, &[c(49, EQ, 0.0), c(159, EQ, 4.0)]));
}

/// The crafting entry points' functions read what is being crafted:
/// Physician's `EPAlchemyEffectHasKeyword`, Benefactor's
/// `EPAlchemyGetMakingPoison`, the smithing perks'
/// `EPTemperingItemHasKeyword`. Outside crafting they are unknown.
#[test]
fn crafting_functions() {
    let mut m = Mock::default();
    let (effect, item, kw) = (g(0x60), g(0x61), 0x62);
    m.keywords.insert((effect, g(kw)));
    let strict = |m: &mut Mock, list: &[C]| {
        let conds: Vec<Cond> = list.iter().map(C::build).collect();
        let mut e = Evaluator::new();
        e.set_strict(true);
        e.evaluate(&conds, Subjects::default(), m)
    };
    // Unknown outside crafting: strict fails.
    assert!(!strict(&mut m, &[c(500, EQ, 0.0)]));
    m.crafting = Some(Crafting::Alchemy {
        effect,
        poison: true,
    });
    assert!(strict(&mut m, &[c(500, EQ, 1.0)]));
    assert!(strict(&mut m, &[c(501, EQ, 1.0).p1(kw)]));
    assert!(strict(&mut m, &[c(501, EQ, 0.0).p1(0x63)]));
    assert!(strict(&mut m, &[c(660, EQ, 0.0).p1(kw)]), "not tempering");
    m.crafting = Some(Crafting::Tempering {
        item,
        enchanted: true,
    });
    m.keywords.insert((item, g(0x63)));
    assert!(strict(&mut m, &[c(659, EQ, 1.0)]));
    assert!(strict(&mut m, &[c(660, EQ, 1.0).p1(0x63)]));
    assert!(strict(&mut m, &[c(500, EQ, 0.0)]));
}

/// The game in a fight, as the attack and killmove idles ask it.
#[derive(Default)]
struct Fight {
    hands: HashMap<(GlobalFormId, i32), f32>,
    drawn: HashSet<GlobalFormId>,
    paired: HashSet<GlobalFormId>,
    staggered: HashSet<GlobalFormId>,
    last: HashSet<GlobalFormId>,
    kills: HashSet<(GlobalFormId, GlobalFormId)>,
    headings: HashMap<GlobalFormId, f32>,
    heights: HashMap<GlobalFormId, f32>,
    attack_types: HashSet<(GlobalFormId, GlobalFormId)>,
    attack_state: f32,
    graph: HashMap<(GlobalFormId, String), f32>,
}

impl Queries for Fight {
    fn equipped_item_type(&mut self, actor: GlobalFormId, hand: i32) -> Option<f32> {
        Some(self.hands.get(&(actor, hand)).copied().unwrap_or(0.0))
    }
    fn is_weapon_out(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.drawn.contains(&actor))
    }
    fn paired_animation(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.paired.contains(&actor))
    }
    fn attack_state(&mut self, _: GlobalFormId) -> Option<f32> {
        Some(self.attack_state)
    }
    fn heading(&mut self, actor: GlobalFormId) -> Option<f32> {
        self.headings.get(&actor).copied()
    }
    fn is_last_hostile_actor(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.last.contains(&actor))
    }
    fn graph_variable(&mut self, actor: GlobalFormId, name: &str) -> Option<f32> {
        Some(
            self.graph
                .get(&(actor, name.to_owned()))
                .copied()
                .unwrap_or(0.0),
        )
    }
    fn should_attack_kill(&mut self, attacker: GlobalFormId, target: GlobalFormId) -> Option<bool> {
        Some(self.kills.contains(&(attacker, target)))
    }
    fn is_attack_type(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> Option<bool> {
        Some(self.attack_types.contains(&(actor, keyword)))
    }
    fn is_staggered(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.staggered.contains(&actor))
    }
    fn position(&mut self, r: GlobalFormId) -> Option<[f32; 3]> {
        Some([0.0, 0.0, self.heights.get(&r).copied().unwrap_or(0.0)])
    }
}

/// A host that knows two places at the same coordinates are not near.
struct Rooms;

impl Queries for Rooms {
    fn position(&mut self, _: GlobalFormId) -> Option<[f32; 3]> {
        Some([0.0; 3])
    }
    fn distance(&mut self, _: GlobalFormId, _: GlobalFormId) -> Option<f32> {
        Some(f32::MAX)
    }
}

/// `GetDistance` and `GetWithinDistance` believe the host's distance over
/// its positions.
#[test]
fn a_hosts_distance_is_believed_over_its_positions() {
    let conds = [
        c(1, EQ, f32::MAX).p1(PLAYER),
        c(639, EQ, 0.0).p1(PLAYER).p2(100.0_f32.to_bits()),
    ];
    let conds: Vec<Cond> = conds.iter().map(C::build).collect();
    let mut e = Evaluator::new();
    let who = Subjects::subject(Some(g(ACTOR)));
    assert!(e.evaluate(&conds, who, &mut Rooms));
}

/// What the killmove idles ask (#103): the weapons in each hand, whether
/// the blow would kill the target and whether it is the last one
/// hostile, where the two face, how high the target stands, and the
/// state of the attacker's attack and graph.
#[test]
fn combat_functions_of_the_attack_and_killmove_idles() {
    const FOE: u32 = 0xF00;
    const KEYWORD: u32 = 0x914E5;
    let (me, foe) = (g(ACTOR), g(FOE));
    let mut m = Fight::default();
    let run = |m: &mut Fight, list: &[C]| {
        let conds: Vec<Cond> = list.iter().map(C::build).collect();
        let mut e = Evaluator::new();
        e.set_strict(true);
        let who = Subjects {
            subject: Some(me),
            target: Some(foe),
        };
        let ok = e.evaluate(&conds, who, m);
        assert!(
            e.unknown_functions().is_empty(),
            "{:?}",
            e.unknown_functions()
        );
        ok
    };
    // GetEquippedItemType: 0 (fists) until a sword is in the right hand
    // (1) and a dagger in the left (0).
    assert!(run(&mut m, &[c(597, EQ, 0.0).p1(1), c(597, EQ, 0.0).p1(0)]));
    m.hands.insert((me, 1), 1.0);
    m.hands.insert((me, 0), 2.0);
    assert!(run(&mut m, &[c(597, EQ, 1.0).p1(1), c(597, EQ, 2.0).p1(0)]));
    // IsWeaponMagicOut, IsStaggered, GetPairedAnimation, on the target
    // too.
    assert!(run(&mut m, &[c(101, EQ, 0.0), c(701, EQ, 0.0)]));
    m.drawn.insert(me);
    m.staggered.insert(foe);
    m.paired.insert(foe);
    assert!(run(
        &mut m,
        &[
            c(101, EQ, 1.0),
            c(701, EQ, 1.0).run_on(1, 0, 0),
            c(313, EQ, 1.0).run_on(1, 0, 0),
            c(313, EQ, 0.0),
        ]
    ));
    // ShouldAttackKill with no reference: the target.
    assert!(run(&mut m, &[c(678, EQ, 0.0)]));
    m.kills.insert((me, foe));
    assert!(run(&mut m, &[c(678, EQ, 1.0)]));
    // IsLastHostileActor, run on the target.
    assert!(run(&mut m, &[c(674, EQ, 0.0).run_on(1, 0, 0)]));
    m.last.insert(foe);
    assert!(run(&mut m, &[c(674, EQ, 1.0).run_on(1, 0, 0)]));
    // GetRelativeAngle about Z: the subject's heading less the target's,
    // in degrees within 0..360 (CK wiki). Facing each other: 180.
    m.headings.insert(me, 0.0);
    m.headings.insert(foe, 180.0);
    assert!(run(
        &mut m,
        &[c(584, LE, 270.0).p2(0x5A), c(584, GE, 90.0).p2(0x5A)]
    ));
    // The page's examples: 120 from 115 is 5, 85 from 90 is 355.
    for (mine, theirs, angle) in [(120.0, 115.0, 5.0), (85.0, 90.0, 355.0)] {
        m.headings.insert(me, mine);
        m.headings.insert(foe, theirs);
        assert!(run(&mut m, &[c(584, EQ, angle).p2(0x5A)]), "{angle}");
    }
    // GetTargetHeight: how much higher the target stands.
    m.heights.insert(foe, 20.0);
    assert!(run(&mut m, &[c(720, GE, 19.0), c(720, LE, 21.0)]));
    // GetAttackState, IsAttackType, GetGraphVariableInt.
    m.attack_state = 6.0;
    assert!(run(&mut m, &[c(574, EQ, 6.0), c(697, EQ, 0.0).p1(KEYWORD)]));
    m.attack_types.insert((me, g(KEYWORD)));
    assert!(run(&mut m, &[c(697, EQ, 1.0).p1(KEYWORD)]));
    m.graph.insert((me, "IsEquipping".to_owned()), 1.0);
    assert!(run(
        &mut m,
        &[
            c(675, EQ, 1.0).cis1("IsEquipping"),
            c(675, EQ, 0.0).cis1("iTempSwitch")
        ]
    ));
}

/// What the camera of a killing blow asks: unknown ones are counted.
#[test]
fn camera_functions() {
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    let asks: Vec<Cond> = [
        c(391, EQ, 1.0),
        c(407, EQ, 0.0).p1(6).p2(3),
        c(517, GE, 150.0),
        c(518, LE, 100.0),
    ]
    .iter()
    .map(C::build)
    .collect();
    let mut strict = Evaluator::new();
    strict.set_strict(true);
    let who = Subjects {
        subject: Some(g(PLAYER)),
        target: None,
    };
    for a in &asks {
        assert!(
            !strict.evaluate(std::slice::from_ref(a), who, &mut m),
            "{a:?}"
        );
    }
    assert_eq!(strict.unknown_functions().len(), 4);
    m.first_person = Some(true);
    m.vats.insert((6, 3), 0.0);
    m.areas.insert((g(PLAYER), Side::Back), 200.0);
    m.areas.insert((g(PLAYER), Side::Front), 50.0);
    assert!(strict.evaluate(&asks, who, &mut m));
}

/// The functions vanilla music tracks (`MUST`) use.
#[test]
fn music_track_functions() {
    let (dragon, npc, actor_type_dragon, eclipse) = (g(0x50), g(0x51), g(0x35D59), g(0x6AEC));
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    // MUSExploreDay09: 8 <= GetCurrentTime <= 18.
    let day = [c(18, GE, 8.0), c(18, LE, 18.0)];
    // _MUSExploreSILENT15TypeSpacerNIGHT: >= 22 OR <= 5.
    let night = [c(18, GE, 22.0).or(), c(18, LE, 5.0)];
    m.hour = Some(12.5);
    assert!(eval(&mut m, Some(PLAYER), &day));
    assert!(!eval(&mut m, Some(PLAYER), &night));
    m.hour = Some(23.0);
    assert!(!eval(&mut m, Some(PLAYER), &day));
    assert!(eval(&mut m, Some(PLAYER), &night));
    // MUSCombatBoss01: the player's combat target is a dragon.
    let boss = [c(707, EQ, 1.0).p1(0x35D59).run_on(2, PLAYER, -1)];
    let combat = [c(707, EQ, 0.0).p1(0x35D59).run_on(2, PLAYER, -1)];
    m.keywords.insert((dragon, actor_type_dragon));
    assert!(!eval(&mut m, None, &boss));
    assert!(eval(&mut m, None, &combat));
    m.combat.insert(g(PLAYER), npc);
    assert!(!eval(&mut m, None, &boss));
    m.combat.insert(g(PLAYER), dragon);
    assert!(eval(&mut m, None, &boss));
    assert!(!eval(&mut m, None, &combat));
    // Dawnguard's eclipse tracks: GetIsCurrentWeather.
    let eclipse_on = [c(149, EQ, 1.0).p1(0x6AEC)];
    m.weather = Some(eclipse);
    assert!(eval(&mut m, None, &eclipse_on));
    m.weather = Some(g(0x81A));
    assert!(!eval(&mut m, None, &eclipse_on));
    // Without a clock or a sky the evaluator does not know: the
    // condition passes, counted as unknown.
    let mut e = Evaluator::new();
    let mut blind = Mock::default();
    let conds: Vec<Cond> = day.iter().map(C::build).collect();
    assert!(e.evaluate(&conds, Subjects::default(), &mut blind));
    assert_eq!(e.unknown_functions().get("GetCurrentTime"), Some(&2));
}

/// The service and speech functions dialogue was hiding responses for:
/// `GetGold`, `GetEquipped`, `GetEquippedShout`, `GetOffersServicesNow`,
/// `IsActorAVictim`, `IsInFriendStateWithPlayer`, `GetVMScriptVariable`,
/// `GetBribeSuccess`, `GetIntimidateSuccess`, `IsBribedbyPlayer` and
/// `IsIntimidatedbyPlayer`.
#[test]
fn service_and_speech_functions() {
    let (amulet, list, shout, other) = (g(0x70), g(0x71), g(0x72), g(0x73));
    let mut m = Mock::default();
    // GetGold compares the carried gold.
    m.gold.insert(g(ACTOR), 120.0);
    assert!(eval(&mut m, Some(ACTOR), &[c(48, GE, 100.0)]));
    assert!(!eval(&mut m, Some(ACTOR), &[c(48, GT, 120.0)]));
    // GetEquipped: the item or an item of the list.
    m.lists.insert(list, vec![other, amulet]);
    assert!(eval(&mut m, Some(ACTOR), &[c(182, EQ, 0.0).p1(0x70)]));
    m.equipped.insert((g(ACTOR), amulet));
    assert!(eval(&mut m, Some(ACTOR), &[c(182, EQ, 1.0).p1(0x70)]));
    assert!(eval(&mut m, Some(ACTOR), &[c(182, EQ, 1.0).p1(0x71)]));
    assert!(eval(&mut m, Some(ACTOR), &[c(182, EQ, 0.0).p1(0x73)]));
    // GetEquippedShout.
    assert!(eval(&mut m, Some(ACTOR), &[c(579, EQ, 0.0).p1(0x72)]));
    m.shouts.insert((g(ACTOR), shout));
    assert!(eval(&mut m, Some(ACTOR), &[c(579, EQ, 1.0).p1(0x72)]));
    // The services, the victim and the friend.
    assert!(eval(&mut m, Some(ACTOR), &[c(255, EQ, 0.0)]));
    m.serving.insert(g(ACTOR));
    assert!(eval(&mut m, Some(ACTOR), &[c(255, EQ, 1.0)]));
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[c(314, EQ, 0.0), c(638, EQ, 0.0)]
    ));
    m.victims.insert(g(ACTOR));
    m.friends.insert(g(ACTOR));
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[c(314, EQ, 1.0), c(638, EQ, 1.0)]
    ));
    // GetVMScriptVariable reads the reference named, else the subject.
    m.script_vars.insert((g(0x80), "::Done_var".into()), 3.0);
    m.script_vars.insert((g(ACTOR), "::Done_var".into()), 7.0);
    let named = c(630, EQ, 3.0).p1(0x80).cis2("::Done_var");
    assert!(eval(&mut m, Some(ACTOR), &[named]));
    let own = c(630, EQ, 7.0).cis2("::Done_var");
    assert!(eval(&mut m, Some(ACTOR), &[own]));
    // The speech attempts, and what the player already did.
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[
            c(654, EQ, 0.0),
            c(655, EQ, 0.0),
            c(402, EQ, 0.0),
            c(116, EQ, 0.0)
        ]
    ));
    m.bribable.insert(g(ACTOR));
    m.bribed.insert(g(ACTOR));
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[c(654, EQ, 1.0), c(655, EQ, 0.0)]
    ));
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[c(402, EQ, 1.0), c(116, EQ, 0.0)]
    ));
    m.scared.insert(g(ACTOR));
    m.intimidated.insert(g(ACTOR));
    assert!(eval(
        &mut m,
        Some(ACTOR),
        &[c(655, EQ, 1.0), c(116, EQ, 1.0)]
    ));
    // No subject: 0.
    assert!(eval(&mut m, None, &[c(255, EQ, 0.0), c(654, EQ, 0.0)]));
    // They are known to the strict evaluation; a host that cannot tell
    // leaves them unknown (and the strict evaluation fails them).
    let functions = [48, 182, 255, 314, 579, 638, 654, 655, 402, 116];
    let conds: Vec<Cond> = functions
        .iter()
        .map(|&f| c(f, GE, 0.0).p1(0x70).build())
        .collect();
    let who = Subjects::subject(Some(g(ACTOR)));
    let mut e = Evaluator::new();
    e.set_strict(true);
    assert!(e.evaluate(&conds, who, &mut m));
    assert!(e.unknown_functions().is_empty());
    m.mute = true;
    let mut e = Evaluator::new();
    e.set_strict(true);
    assert!(!e.evaluate(&conds[..1], who, &mut m));
    assert_eq!(e.unknown_functions().get("GetGold"), Some(&1));
}

/// A story manager condition member: `R1` is 0x3152 as the game stores it.
const R1: u32 = 0x3152;
const R2: u32 = 0x3252;
const L1: u32 = 0x314C;
const V1: u32 = 0x3156;
const F1: u32 = 0x3146;

#[test]
fn conditions_run_on_the_event_data_member_they_name() {
    let (a1, a2, loc, kw) = (g(0x100), g(0x200), g(0x300), g(0x400));
    let mut m = Mock::default();
    m.event.insert(*b"R1", a1);
    m.event.insert(*b"R2", a2);
    m.event.insert(*b"L1", loc);
    m.keywords.insert((a2, kw));
    // Run on Event Data (7), the member in parameter 3: `HasKeyword` on
    // the second actor, but not on the first.
    let on = |f: u16, member: u32| c(f, EQ, 1.0).p1(kw.local_id()).run_on(7, 0, member as i32);
    assert!(eval(&mut m, None, &[on(560, R2)]));
    assert!(!eval(&mut m, None, &[on(560, R1)]));
    // A member the event does not have: the function has no subject.
    assert!(!eval(&mut m, None, &[on(560, 0x3156)]));
    // The player is the subject of the story manager's conditions and is
    // not what the condition asks about.
    m.keywords.insert((g(0x14), kw));
    assert!(!eval(&mut m, Some(0x14), &[on(560, R1)]));
}

#[test]
fn get_event_data_tests_the_member_by_its_function() {
    let (a1, loc, kw, list, base) = (g(0x100), g(0x300), g(0x400), g(0x500), g(0x600));
    let mut m = Mock::default();
    m.event.insert(*b"R1", a1);
    m.event.insert(*b"L1", loc);
    m.event.insert(*b"F1", g(0x700));
    m.bases.insert(a1, base);
    m.keywords.insert((g(0x700), kw));
    m.lists.insert(list, vec![base]);
    m.event_values.insert(*b"V1", 7.0);
    // The member is in the high half of parameter 1, the function in the
    // low half.
    let get = |function: u32, member: u32, p2: GlobalFormId, v: f32| {
        c(576, EQ, v)
            .p1(function | (member << 16))
            .p2(p2.local_id())
    };
    // GetIsID: the reference itself or its base, and a location.
    assert!(eval(&mut m, None, &[get(0, R1, a1, 1.0)]));
    assert!(eval(&mut m, None, &[get(0, R1, base, 1.0)]));
    assert!(!eval(&mut m, None, &[get(0, R1, g(0x999), 1.0)]));
    assert!(eval(&mut m, None, &[get(0, L1, loc, 1.0)]));
    assert!(eval(&mut m, None, &[get(0, R2, a1, 0.0)]), "no such member");
    // IsInList (1) on a reference, GetValue (2) on a number, HasKeyword (3)
    // on a form.
    assert!(eval(&mut m, None, &[get(3, F1, kw, 1.0)]));
    assert!(!eval(&mut m, None, &[get(1, F1, kw, 1.0)]));
    assert!(eval(&mut m, None, &[get(2, V1, g(0), 7.0)]));
    assert!(eval(&mut m, None, &[get(1, R1, list, 1.0)]));
    assert!(!eval(&mut m, None, &[get(1, L1, list, 1.0)]));
    assert!(!eval(&mut m, None, &[get(3, R1, list, 1.0)]));
    // No event at all: every one of them is false or zero.
    let mut none = Mock::default();
    assert!(eval(
        &mut none,
        None,
        &[get(0, R1, a1, 0.0), get(2, V1, g(0), 0.0)]
    ));
}

/// What the dialogue data asks of the weather, health, the player's
/// factions and locks: `IsRaining`, `IsSnowing`, `IsPleasant`,
/// `GetHealthPercentage`, `GetPCInFaction` and `GetLocked`.
#[test]
fn weather_health_player_faction_and_lock_functions() {
    let mut m = Mock {
        player: Some(g(PLAYER)),
        ..Default::default()
    };
    let (a, door, faction) = (Some(ACTOR), g(0xD0), g(0xF0));
    // The sky is not known: the three weather functions are unknown, not
    // false.
    let mut e = Evaluator::new();
    let raining = [c(62, EQ, 1.0).build()];
    assert!(e.evaluate(&raining, Subjects::default(), &mut m));
    assert_eq!(e.unknown_functions().get("IsRaining"), Some(&1));
    e.set_strict(true);
    assert!(!e.evaluate(&raining, Subjects::default(), &mut m));
    // Classification 0 pleasant, 1 cloudy, 2 rainy, 3 snow (`Weather.
    // GetClassification`).
    for (class, rain, snow, pleasant) in [
        (0, 0.0, 0.0, 1.0),
        (1, 0.0, 0.0, 0.0),
        (2, 1.0, 0.0, 0.0),
        (3, 0.0, 1.0, 0.0),
    ] {
        m.weather_class = Some(class);
        assert!(
            eval(
                &mut m,
                None,
                &[c(62, EQ, rain), c(75, EQ, snow), c(266, EQ, pleasant)]
            ),
            "class {class}"
        );
    }
    // GetHealthPercentage: health over its maximum, 0 to 1.
    let mut e = Evaluator::new();
    let health = [c(430, GT, 0.0).build()];
    assert!(e.evaluate(&health, Subjects::subject(a.map(g)), &mut m));
    assert_eq!(e.unknown_functions().get("GetHealthPercentage"), Some(&1));
    m.percents.insert((g(ACTOR), 24), 0.5);
    assert!(eval(&mut m, a, &[c(430, EQ, 0.5)]));
    assert!(eval(&mut m, a, &[c(430, LT, 0.75), c(430, GT, 0.25)]));
    // GetPCInFaction: the player's, whoever the subject is.
    let in_faction = [c(132, EQ, 1.0).p1(0xF0)];
    assert!(!eval(&mut m, a, &in_faction));
    m.ranks.insert((g(ACTOR), faction), 0);
    assert!(!eval(&mut m, a, &in_faction));
    m.ranks.insert((g(PLAYER), faction), 0);
    assert!(eval(&mut m, a, &in_faction));
    m.ranks.insert((g(PLAYER), faction), -1);
    assert!(!eval(&mut m, a, &in_faction));
    // GetLocked: a lock that is shut.
    m.locks.insert(door, 50);
    assert!(eval(&mut m, Some(0xD0), &[c(5, EQ, 1.0)]));
    m.unlocked.insert(door);
    assert!(eval(&mut m, Some(0xD0), &[c(5, EQ, 0.0)]));
    assert!(eval(&mut m, Some(0xD1), &[c(5, EQ, 0.0)]));
    // All of them are known to the strict evaluation.
    let mut e = Evaluator::new();
    e.set_strict(true);
    let conds = [
        c(62, EQ, 0.0).build(),
        c(75, EQ, 0.0).build(),
        c(266, EQ, 0.0).build(),
        c(430, GT, 0.0).build(),
        c(132, EQ, 0.0).p1(0xF0).build(),
        c(5, EQ, 0.0).build(),
    ];
    let subjects = Subjects::subject(Some(g(ACTOR)));
    e.evaluate(&conds, subjects, &mut m);
    assert!(
        e.unknown_functions().is_empty(),
        "{:?}",
        e.unknown_functions()
    );
}

/// `HasLinkedRef` (362): with the keyword it names, or without one.
#[test]
fn has_linked_ref_asks_for_the_keyword_it_names() {
    let mut m = Mock::default();
    let has = |k: u32| [c(362, EQ, 1.0).p1(k)];
    let kw = 0xAA90E;
    m.linked.insert((g(ACTOR), Some(g(kw))), g(0xB00));
    assert!(eval(&mut m, Some(ACTOR), &has(kw)));
    assert!(!eval(&mut m, Some(ACTOR), &has(0)));
    assert!(!eval(&mut m, Some(ACTOR), &has(0x123)));
    m.linked.insert((g(ACTOR), None), g(0xB00));
    assert!(eval(&mut m, Some(ACTOR), &has(0)));
    assert!(!eval(&mut m, None, &has(0)));
}

/// `IsActor` (353), `IsLinkedTo` (650) with the linked reference a
/// package input names, and a numeric input's value (612).
#[test]
fn the_functions_of_package_branches_are_evaluated() {
    let mut m = Mock::default();
    m.actors.insert(g(ACTOR));
    let is_actor = [c(353, EQ, 1.0)];
    assert!(eval(&mut m, Some(ACTOR), &is_actor));
    assert!(!eval(&mut m, Some(0xB00), &is_actor));
    assert!(!eval(&mut m, None, &is_actor));

    let kw = 0xAA90E;
    m.linked.insert((g(ACTOR), None), g(0xB00));
    let linked_to = |argument, keyword: Option<u32>| Cond {
        params: [argument, Param::Form(keyword.map(g))],
        ..c(650, EQ, 1.0).build()
    };
    let run = |m: &mut Mock, cond: Cond| {
        Evaluator::new().evaluate(&[cond], Subjects::subject(Some(g(ACTOR))), m)
    };
    assert!(run(&mut m, linked_to(Param::Form(Some(g(0xB00))), None)));
    assert!(!run(&mut m, linked_to(Param::Form(Some(g(0xB01))), None)));
    assert!(!run(
        &mut m,
        linked_to(Param::Form(Some(g(0xB00))), Some(kw))
    ));
    assert!(run(&mut m, linked_to(Param::Linked(None), None)));
    assert!(!run(&mut m, linked_to(Param::Linked(Some(g(kw))), None)));
    // Nothing linked is linked to nothing.
    m.linked.clear();
    assert!(!run(&mut m, linked_to(Param::Linked(None), None)));

    let value = |v| Cond {
        params: [Param::Value(v), Param::None],
        ..c(612, EQ, 1.0).build()
    };
    assert!(run(&mut m, value(1.0)));
    assert!(!run(&mut m, value(0.0)));
}

/// `DoesNotExist`, `GetIsObjectType`'s actor and
/// `HasSameEditorLocAsRefAlias`: an empty alias, an actor, and two homes
/// of one town.
#[test]
fn existence_class_and_a_shared_town() {
    let (me, other, house, shop, town, kind) = (0x14, 0x20, 0x30, 0x31, 0x32, 0x40);
    let mut m = Mock::default();
    m.actors.insert(g(me));
    m.aliases.insert(1, g(other));
    m.editor.insert(g(me), g(house));
    m.editor.insert(g(other), g(shop));
    m.parents.insert(g(house), g(town));
    m.parents.insert(g(shop), g(town));
    m.keywords.insert((g(town), g(kind)));
    let mut passes = |conds: &[C]| eval(&mut m, Some(me), conds);
    // Run on the alias nothing fills.
    assert!(passes(&[c(726, EQ, 1.0).run_on(5, 0, 2)]));
    assert!(passes(&[c(726, EQ, 0.0)]));
    assert!(passes(&[c(432, EQ, 1.0).p1(13)]));
    assert!(passes(&[c(181, EQ, 0.0).p1(1)]), "not one place");
    assert!(passes(&[c(181, EQ, 1.0).p1(1).p2(kind)]), "one town");
}
