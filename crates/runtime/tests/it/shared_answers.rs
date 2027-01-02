//! A rule of the game has one answer: each row asks a script's native and
//! the condition function of the same question, over two fresh runtimes so
//! that neither side's asking changes what the other finds.

use crate::common::{call, library, placed, world_of};
use sky_conditions::{Against, Cond, Evaluator, Param, Subjects};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::condition::{Operator, RunOn};
use sky_runtime::character::Look;
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use std::sync::Arc;

const PLAYER_BASE: u32 = 0x7;
const PLAYER_REF: u32 = 0x14;
const GOLD: u32 = 0xF;
const KW_BASE: u32 = 0x800;
const KW_RACE: u32 = 0x801;
const KW_CHOSEN: u32 = 0x802;
const KW_NOBODY: u32 = 0x803;
const KW_FIRE: u32 = 0x804;
const RACE: u32 = 0x810;
const CHOSEN_RACE: u32 = 0x811;
const PERSON_BASE: u32 = 0x820;
const PERSON: u32 = 0xA01;
const CORPSE_BASE: u32 = 0x821;
/// Placed dead (record flag 0x200).
const CORPSE: u32 = 0xA03;
const CHEST_BASE: u32 = 0x830;
const CHEST: u32 = 0xA02;
const RUBY: u32 = 0x840;
const OPAL: u32 = 0x841;
const GEMS: u32 = 0x842;
const TWICE: u32 = 0x843;
/// Empty in its record, as `Favor110GiftList` is: scripts fill it.
const GIFTS: u32 = 0x844;
const EFFECT: u32 = 0x850;
const SPELL: u32 = 0x860;
const POTION: u32 = 0x861;
const SCROLL: u32 = 0x862;
/// In the person's cell, 5 units from them.
const BESIDE: u32 = 0xA10;
/// In another interior, at the person's coordinates.
const CELLAR: u32 = 0xA11;
/// In two grid cells of one worldspace, 4000 units apart.
const FIELD: u32 = 0xA12;
const FARM: u32 = 0xA13;
const ROOM_CELL: u32 = 0x900;
const CELLAR_CELL: u32 = 0x901;
const WORLD: u32 = 0x700;
/// "Very far": the largest float.
const FAR: i32 = i32::MAX;

const IS_DEAD: u16 = 46;
const GET_ITEM_COUNT: u16 = 47;
const GET_GOLD: u16 = 48;
const GET_LEVEL: u16 = 80;
const GET_DEAD_COUNT: u16 = 84;
const HAS_KEYWORD: u16 = 560;
const GET_DISTANCE: u16 = 1;
const GET_WITHIN_DISTANCE: u16 = 639;

fn g(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn keywords(k: u32) -> Vec<u8> {
    [sub(b"KSIZ", &words(&[1])), sub(b"KWDA", &words(&[k]))].concat()
}

fn contents(list: &[(u32, u32)]) -> Vec<u8> {
    list.iter()
        .flat_map(|&(f, n)| sub(b"CNTO", &words(&[f, n])))
        .collect()
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut top = |sig: &[u8; 4], records: Vec<Vec<u8>>| {
        f.extend(group(*sig, 0, &records.concat()));
    };
    let named = |sig: &[u8; 4], id: u32, subs: &[u8]| {
        let body = [sub(b"EDID", &zstr(&format!("F{id:X}"))), subs.to_vec()].concat();
        record(sig, 0, id, &body)
    };
    let kws = [KW_BASE, KW_RACE, KW_CHOSEN, KW_NOBODY, KW_FIRE];
    top(b"KYWD", kws.map(|k| named(b"KYWD", k, &[])).to_vec());
    let race = |id: u32, kw: u32| {
        let mut data = [0u8; 128];
        data[32] = 1;
        named(b"RACE", id, &[keywords(kw), sub(b"DATA", &data)].concat())
    };
    top(
        b"RACE",
        vec![race(RACE, KW_RACE), race(CHOSEN_RACE, KW_CHOSEN)],
    );
    let npc = |id: u32, level: u16, extra: Vec<u8>| {
        let mut acbs = [0u8; 24];
        acbs[8..10].copy_from_slice(&level.to_le_bytes());
        let body = [sub(b"ACBS", &acbs), sub(b"RNAM", &words(&[RACE])), extra];
        named(b"NPC_", id, &body.concat())
    };
    let person = [contents(&[(GOLD, 5)]), keywords(KW_BASE)].concat();
    top(
        b"NPC_",
        vec![
            npc(PLAYER_BASE, 1, Vec::new()),
            npc(PERSON_BASE, 7, person),
            npc(CORPSE_BASE, 1, Vec::new()),
        ],
    );
    let misc = |id: u32| named(b"MISC", id, &sub(b"DATA", &words(&[1, 0])));
    top(b"MISC", [GOLD, RUBY, OPAL].map(misc).to_vec());
    let list = |id: u32, forms: &[u32]| {
        let lnam: Vec<u8> = forms
            .iter()
            .flat_map(|&f| sub(b"LNAM", &words(&[f])))
            .collect();
        named(b"FLST", id, &lnam)
    };
    top(
        b"FLST",
        vec![
            list(GEMS, &[RUBY, OPAL]),
            list(TWICE, &[RUBY, RUBY]),
            list(GIFTS, &[]),
        ],
    );
    let held = contents(&[(RUBY, 2), (OPAL, 3)]);
    top(b"CONT", vec![named(b"CONT", CHEST_BASE, &held)]);
    let mut mgef = [0u8; 152];
    for at in [12, 16, 88] {
        mgef[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    }
    let effect = [keywords(KW_FIRE), sub(b"DATA", &mgef)].concat();
    top(b"MGEF", vec![named(b"MGEF", EFFECT, &effect)]);
    let with_effect = || [sub(b"EFID", &words(&[EFFECT])), sub(b"EFIT", &[0; 12])].concat();
    top(b"SPEL", vec![named(b"SPEL", SPELL, &with_effect())]);
    top(b"ALCH", vec![named(b"ALCH", POTION, &with_effect())]);
    top(b"SCRL", vec![named(b"SCRL", SCROLL, &with_effect())]);
    let chest = |id: u32, at: [f32; 3]| placed(b"REFR", id, 0x400, CHEST_BASE, at, None, None);
    let refs = [
        placed(b"ACHR", PERSON, 0x400, PERSON_BASE, [0.0; 3], None, None),
        chest(CHEST, [0.0; 3]),
        chest(BESIDE, [3.0, 4.0, 0.0]),
        placed(b"ACHR", CORPSE, 0x600, CORPSE_BASE, [0.0; 3], None, None),
    ]
    .concat();
    let cell = |id: u32, extra: Vec<u8>, refs: &[u8]| {
        let label = id.to_le_bytes();
        let children = group(label, 6, &group(label, 8, refs));
        [record(b"CELL", 0, id, &extra), children].concat()
    };
    let interior = || sub(b"DATA", &[1, 0]);
    let cells = [
        cell(ROOM_CELL, interior(), &refs),
        cell(CELLAR_CELL, interior(), &chest(CELLAR, [0.0; 3])),
    ]
    .concat();
    let block = group([0; 4], 2, &group([0; 4], 3, &cells));
    f.extend(group(*b"CELL", 0, &block));
    let grid = |x: i32| sub(b"XCLC", &words(&[x as u32, 0, 0]));
    let outdoors = [
        cell(0x701, grid(0), &chest(FIELD, [100.0, 100.0, 0.0])),
        cell(0x702, grid(1), &chest(FARM, [4100.0, 100.0, 0.0])),
    ]
    .concat();
    let blocks = group([0; 4], 4, &group([0; 4], 5, &outdoors));
    let mut space = record(b"WRLD", 0, WORLD, &[]);
    space.extend(group(
        words(&[WORLD]).try_into().expect("label"),
        1,
        &blocks,
    ));
    f.extend(group(*b"WRLD", 0, &space));
    f
}

fn world() -> Arc<World<'static>> {
    world_of(vec![("Test.esm", plugin())])
}

fn runtime_on(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library() {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world, src, MemoryLog::default())
}

fn runtime() -> Runtime {
    runtime_on(world())
}

fn plain(_: &mut Runtime) {}

fn chooses_a_race(rt: &mut Runtime) {
    assert!(rt.set_player_look(Look {
        race: g(CHOSEN_RACE),
        female: false,
    }));
}

fn adds_a_gift(rt: &mut Runtime) {
    let list = ObjRef::new(form_handle(g(GIFTS)), "FormList");
    let gift = Value::Object(ObjRef::new(form_handle(g(OPAL)), "Form"));
    call(rt, list, "AddForm", vec![gift]);
}

fn kills_the_person(rt: &mut Runtime) {
    assert!(rt.kill(g(PERSON), None));
}

fn kills_and_brings_back(rt: &mut Runtime) {
    kills_the_person(rt);
    // Asked in between: the answer is not kept past the change.
    assert_eq!(dead_count(rt, PERSON_BASE), 1);
    call(rt, person(), "Resurrect", Vec::new());
}

fn person() -> ObjRef {
    ObjRef::new(form_handle(g(PERSON)), "Actor")
}

fn dead_count(rt: &mut Runtime, base: u32) -> i32 {
    script(rt, base, Ask::DeadCount)
}

/// Another actor of the person's base, made at play.
fn makes_another(rt: &mut Runtime) -> GlobalFormId {
    let base = ObjRef::new(form_handle(g(PERSON_BASE)), "ActorBase");
    let args = vec![Value::Object(base), Value::Int(4), Value::None];
    match call(rt, person(), "PlaceActorAtMe", args) {
        Value::Object(o) => match sky_runtime::handle_target(o.handle) {
            sky_runtime::Target::Form(id) => id,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// The condition function and the native, with the form each is given.
#[derive(Clone, Copy)]
enum Ask {
    Keyword(u32),
    Count(u32),
    /// `GetGold`; a script asks for the count of the gold form.
    Gold,
    Dead,
    Level,
    /// `GetDeadCount`, of the base the row is about.
    DeadCount,
    /// `GetDistance` to the reference.
    Distance(u32),
}

struct Row {
    name: &'static str,
    setup: fn(&mut Runtime),
    of: u32,
    ask: Ask,
    condition: i32,
    script: i32,
    /// Where the two differ: who says so.
    why: &'static str,
}

fn same(name: &'static str, of: u32, ask: Ask, answer: i32) -> Row {
    Row {
        name,
        setup: plain,
        of,
        ask,
        condition: answer,
        script: answer,
        why: "",
    }
}

fn differ(
    name: &'static str,
    of: u32,
    ask: Ask,
    condition: i32,
    script: i32,
    why: &'static str,
) -> Row {
    Row {
        condition,
        script,
        why,
        ..same(name, of, ask, 0)
    }
}

fn rows() -> Vec<Row> {
    use Ask::*;
    vec![
        same("a_keyword_of_the_base", PERSON, Keyword(KW_BASE), 1),
        same("a_keyword_of_the_race", PERSON, Keyword(KW_RACE), 1),
        Row {
            setup: chooses_a_race,
            ..same(
                "a_keyword_of_the_race_the_player_chose",
                PLAYER_REF,
                Keyword(KW_CHOSEN),
                1,
            )
        },
        same("a_keyword_nobody_has", PERSON, Keyword(KW_NOBODY), 0),
        same("a_spells_effect_keyword", SPELL, Keyword(KW_FIRE), 1),
        differ(
            "a_potions_effect_keyword",
            POTION,
            Keyword(KW_FIRE),
            1,
            0,
            "CK wiki, HasKeyword - Form: not run on a potion's effects",
        ),
        differ(
            "a_scrolls_effect_keyword",
            SCROLL,
            Keyword(KW_FIRE),
            1,
            0,
            "no source: each side as it answered before",
        ),
        same("a_form_list_is_summed", CHEST, Count(GEMS), 5),
        same("a_form_listed_twice", CHEST, Count(TWICE), 4),
        Row {
            setup: adds_a_gift,
            ..same("a_form_a_script_listed", CHEST, Count(GIFTS), 3)
        },
        same("a_chest_never_opened", CHEST, Count(OPAL), 3),
        same("the_gold_of_an_actor_never_opened", PERSON, Gold, 5),
        same("is_dead", PERSON, Dead, 0),
        same("get_level", PERSON, Level, 7),
        same("nobody_died", PERSON_BASE, DeadCount, 0),
        Row {
            setup: kills_the_person,
            ..same("one_was_killed", PERSON_BASE, DeadCount, 1)
        },
        Row {
            setup: kills_and_brings_back,
            ..same("killed_and_brought_back", PERSON_BASE, DeadCount, 0)
        },
        same("one_that_starts_dead", CORPSE_BASE, DeadCount, 0),
        same("two_in_one_interior", PERSON, Distance(BESIDE), 5),
        same(
            "two_interiors_with_the_same_coordinates",
            PERSON,
            Distance(CELLAR),
            FAR,
        ),
        same(
            "the_same_from_the_other_side",
            CELLAR,
            Distance(PERSON),
            FAR,
        ),
        same("an_interior_and_the_open", PERSON, Distance(FIELD), FAR),
        same(
            "two_grid_cells_of_one_worldspace",
            FIELD,
            Distance(FARM),
            4000,
        ),
    ]
}

fn of(rt: &Runtime, id: u32) -> GlobalFormId {
    if id == PLAYER_REF { rt.player() } else { g(id) }
}

fn condition(rt: &mut Runtime, subject: u32, ask: Ask, expected: i32) -> Result<(), String> {
    let (function, p1) = match ask {
        Ask::Keyword(k) => (HAS_KEYWORD, Some(k)),
        Ask::Count(f) => (GET_ITEM_COUNT, Some(f)),
        Ask::Gold => (GET_GOLD, None),
        Ask::Dead => (IS_DEAD, None),
        Ask::Level => (GET_LEVEL, None),
        Ask::DeadCount => (GET_DEAD_COUNT, Some(subject)),
        Ask::Distance(to) => (GET_DISTANCE, Some(to)),
    };
    let value = match ask {
        Ask::Distance(_) if expected == FAR => f32::MAX,
        _ => expected as f32,
    };
    let p1 = p1.map_or(Param::None, |p| Param::Form(Some(g(p))));
    let conds = [equals(function, [p1, Param::None], value)];
    let subjects = Subjects::subject(Some(of(rt, subject)));
    let mut e = Evaluator::new();
    let pass = rt.with_queries(|q| e.evaluate(&conds, subjects, q));
    if !e.unknown_functions().is_empty() {
        return Err(format!("unknown: {:?}", e.unknown_functions()));
    }
    if pass {
        Ok(())
    } else {
        Err(format!("the condition does not say {expected}"))
    }
}

fn equals(function: u16, params: [Param; 2], value: f32) -> Cond {
    Cond {
        function,
        operator: Some(Operator::Equal),
        or: false,
        swap_subject_target: false,
        against: Against::Float(value),
        params,
        run_on: RunOn::Subject,
        reference: None,
        param3: -1,
        link_keyword: None,
    }
}

fn script(rt: &mut Runtime, subject: u32, ask: Ask) -> i32 {
    let form = |f: u32| vec![Value::Object(ObjRef::new(form_handle(g(f)), "Form"))];
    let (class, name, args) = match ask {
        Ask::Keyword(k) => ("Form", "HasKeyword", form(k)),
        Ask::Count(f) => ("ObjectReference", "GetItemCount", form(f)),
        Ask::Gold => ("ObjectReference", "GetItemCount", form(GOLD)),
        Ask::Dead => ("Actor", "IsDead", Vec::new()),
        Ask::Level => ("Actor", "GetLevel", Vec::new()),
        Ask::DeadCount => ("ActorBase", "GetDeadCount", Vec::new()),
        Ask::Distance(to) => ("ObjectReference", "GetDistance", form(to)),
    };
    let this = ObjRef::new(form_handle(of(rt, subject)), class);
    match call(rt, this, name, args) {
        Value::Bool(b) => i32::from(b),
        Value::Int(n) => n,
        Value::Float(f) if f == f32::MAX => FAR,
        Value::Float(f) if f == f.trunc() => f as i32,
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_script_and_a_condition_get_the_same_answer() {
    let mut failed = Vec::new();
    for row in rows() {
        let mut rt = runtime();
        (row.setup)(&mut rt);
        if let Err(e) = condition(&mut rt, row.of, row.ask, row.condition) {
            failed.push(format!("{}: {e} ({})", row.name, row.why));
        }
        let mut rt = runtime();
        (row.setup)(&mut rt);
        let said = script(&mut rt, row.of, row.ask);
        if said != row.script {
            failed.push(format!(
                "{}: the script says {said}, not {} ({})",
                row.name, row.script, row.why
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn asking_for_a_count_fills_nothing() {
    let mut rt = runtime();
    for _ in 0..2 {
        condition(&mut rt, CHEST, Ask::Count(GEMS), 5).expect("the chest");
        condition(&mut rt, PERSON, Ask::Gold, 5).expect("the person");
    }
    assert!(!rt.is_filled(g(CHEST)));
    assert!(!rt.is_filled(g(PERSON)));
    // Opened, both sides still say the same.
    let chest = g(CHEST);
    rt.fill_inventory(chest);
    rt.add_item(chest, g(RUBY), 1);
    assert!(rt.is_filled(chest));
    condition(&mut rt, CHEST, Ask::Count(GEMS), 6).expect("filled");
    condition(&mut rt, CHEST, Ask::Count(TWICE), 6).expect("filled, twice");
    assert_eq!(script(&mut rt, CHEST, Ask::Count(TWICE)), 6);
}

#[test]
fn the_runtime_says_the_same_of_a_keyword() {
    for row in rows() {
        let Ask::Keyword(k) = row.ask else { continue };
        if row.of != PERSON && row.of != PLAYER_REF {
            continue;
        }
        let mut rt = runtime();
        (row.setup)(&mut rt);
        let who = of(&rt, row.of);
        let has = rt.actor_has_keyword(who, g(k));
        assert_eq!(i32::from(has), row.script, "{}", row.name);
    }
}

#[test]
fn the_dead_count_after_a_load() {
    let world = world();
    let mut rt = runtime_on(world.clone());
    kills_the_person(&mut rt);
    let mut loaded = runtime_on(world);
    assert_eq!(dead_count(&mut loaded, PERSON_BASE), 0);
    loaded.restore(&rt.snapshot());
    assert_eq!(dead_count(&mut loaded, PERSON_BASE), 1);
}

#[test]
fn two_of_one_base_count_two() {
    let mut rt = runtime();
    kills_the_person(&mut rt);
    assert_eq!(dead_count(&mut rt, PERSON_BASE), 1);
    let other = makes_another(&mut rt);
    assert!(rt.kill(other, None));
    assert_eq!(dead_count(&mut rt, PERSON_BASE), 2);
}

#[test]
fn a_made_actor_that_is_deleted_counts_no_more() {
    let mut rt = runtime();
    let other = makes_another(&mut rt);
    assert!(rt.kill(other, None));
    assert_eq!(dead_count(&mut rt, PERSON_BASE), 1);
    assert!(rt.delete_reference(other));
    assert_eq!(dead_count(&mut rt, PERSON_BASE), 0);
}

/// `GetWithinDistance` of the person and `to`, asked for `answer`.
fn within(rt: &mut Runtime, to: u32, answer: bool) -> bool {
    let params = [Param::Form(Some(g(to))), Param::Value(100.0)];
    let conds = [equals(
        GET_WITHIN_DISTANCE,
        params,
        f32::from(u8::from(answer)),
    )];
    let subjects = Subjects::subject(Some(g(PERSON)));
    rt.with_queries(|q| Evaluator::new().evaluate(&conds, subjects, q))
}

#[test]
fn within_distance_is_false_across_a_door() {
    let mut rt = runtime();
    assert!(within(&mut rt, BESIDE, true));
    // Same coordinates, another space.
    assert!(within(&mut rt, CELLAR, false));
}

#[test]
fn an_actor_taken_through_a_door_is_near_again() {
    let mut rt = runtime();
    assert!(within(&mut rt, CELLAR, false));
    let at = [3.0, 4.0, 0.0];
    assert!(rt.set_reference_location(g(PERSON), at, [0.0; 3], g(CELLAR_CELL)));
    assert!(within(&mut rt, CELLAR, true));
    assert!(within(&mut rt, BESIDE, false));
    condition(&mut rt, PERSON, Ask::Distance(CELLAR), 5).expect("near");
    assert_eq!(script(&mut rt, PERSON, Ask::Distance(CELLAR)), 5);
    condition(&mut rt, PERSON, Ask::Distance(BESIDE), FAR).expect("left");
}
