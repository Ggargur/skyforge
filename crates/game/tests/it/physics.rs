//! Movement values and collision layers read from a synthetic plugin.

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::physics::{
    RaceSpeeds, character_layers, collision_layers, game_setting_f32, movement,
};
use sky_hkx::behavior::{BehaviorGraph, CharacterData, Variable, VariableType};
use sky_hkx::graph::Project;
use sky_loadorder::GlobalFormId;
use sky_physics::{LayerMask, Layers, Movement, Speeds, TurnRates};
use sky_world::testutil::world_of;

/// A `COLL` record; `flags` is its `GNAM` (bit 0: trigger volume).
fn coll(id: u32, edid: &str, index: u32, collides: &[u32], flags: Option<u32>) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"BNAM", &index.to_le_bytes()));
    if let Some(f) = flags {
        b.extend(sub(b"GNAM", &f.to_le_bytes()));
    }
    if !collides.is_empty() {
        let d: Vec<u8> = collides.iter().flat_map(|c| c.to_le_bytes()).collect();
        b.extend(sub(b"CNAM", &d));
    }
    record(b"COLL", 0, id, &b)
}

/// A `MOVT` whose `SPED` starts with `speeds`: left walk and run, right
/// walk and run, forward walk and run, back walk and run.
fn movt(id: u32, speeds: [f32; 8]) -> Vec<u8> {
    let mut sped = Vec::new();
    for v in speeds.into_iter().chain([3.0, 3.0, 3.0]) {
        sped.extend(v.to_le_bytes());
    }
    let mut b = sub(b"EDID", &zstr("MT"));
    b.extend(sub(b"SPED", &sped));
    record(b"MOVT", 0, id, &b)
}

fn gmst(id: u32, edid: &str, v: f32) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"DATA", &v.to_le_bytes()));
    record(b"GMST", 0, id, &b)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 6, &[], None);
    let mut c = coll(0x900, "L_CHARCONTROLLER", 30, &[0x901, 0x902, 0x903], None);
    c.extend(coll(0x901, "L_STATIC", 1, &[], Some(0)));
    c.extend(coll(0x902, "L_TERRAIN", 13, &[], Some(0)));
    c.extend(coll(0x903, "L_TRIGGER", 12, &[], Some(1)));
    // A trigger layer the character does not collide with.
    c.extend(coll(0x904, "L_ACTORZONE", 22, &[], Some(1)));
    f.extend(group(*b"COLL", 0, &c));
    let mut m = movt(
        0x0003_580D,
        [10.0, 20.0, 11.0, 21.0, 90.0, 400.0, 50.0, 200.0],
    );
    // The sprinting type has no sideways speeds.
    m.extend(movt(
        0x0003_4D9C,
        [0.0, 0.0, 0.0, 0.0, 550.0, 560.0, 260.0, 270.0],
    ));
    m.extend(movt(
        0x0003_6D42,
        [30.0, 31.0, 32.0, 33.0, 34.0, 35.0, 36.0, 37.0],
    ));
    f.extend(group(*b"MOVT", 0, &m));
    f.extend(group(
        *b"GMST",
        0,
        &[
            gmst(0x800, "fOther", 1.0),
            gmst(0x801, "fJumpHeightMin", 80.0),
        ]
        .concat(),
    ));
    f
}

#[test]
fn reads_the_character_controller_row() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let m = character_layers(&w).unwrap();
    assert!(m.contains(1) && m.contains(13) && m.contains(12));
    assert!(!m.contains(22) && !m.contains(30));
}

#[test]
fn reads_the_trigger_layers_from_the_gnam_flags() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let l = collision_layers(&w).unwrap();
    // Layer 12 is a trigger the character collides with; 22 is a trigger
    // it ignores; 1 and 13 are solid.
    assert_eq!(l.trigger, LayerMask::of(&[12]));
    assert!(l.character.contains(12));
    // Without GNAM flags anywhere the vanilla trigger layers apply.
    let mut f = tes4(1, 1, &[], None);
    f.extend(group(
        *b"COLL",
        0,
        &coll(0x900, "L_CHARCONTROLLER", 30, &[], None),
    ));
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    assert_eq!(
        collision_layers(&w),
        Some(Layers::new(character_layers(&w).unwrap()))
    );
}

#[test]
fn reads_speeds_and_jump_height() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    assert_eq!(game_setting_f32(&w, "fJumpHeightMin"), Some(80.0));
    assert_eq!(
        movement(&w),
        Movement {
            walk: Speeds {
                forward: 90.0,
                back: 50.0,
                left: 10.0,
                right: 11.0
            },
            run: Speeds {
                forward: 400.0,
                back: 200.0,
                left: 20.0,
                right: 21.0
            },
            // No sideways speeds in the sprinting type: the run's.
            sprint: Speeds {
                forward: 560.0,
                back: 270.0,
                left: 20.0,
                right: 21.0
            },
            jump_height: 80.0,
            // The swimming type's.
            swim_walk: Speeds {
                forward: 34.0,
                back: 36.0,
                left: 30.0,
                right: 32.0
            },
            swim_run: Speeds {
                forward: 35.0,
                back: 37.0,
                left: 31.0,
                right: 33.0
            },
            turn: TurnRates {
                standing_walk: 3.0,
                standing_run: 3.0,
                moving_run: 3.0
            },
        }
    );
}

#[test]
fn falls_back_to_vanilla_values() {
    let f = tes4(1, 0, &[], None);
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    assert!(character_layers(&w).is_none());
    assert_eq!(movement(&w), Movement::default());
}

/// A `MOVT` named `edid` with the given forward and back walk and run.
fn named_movt(id: u32, edid: &str, forward: (f32, f32), back: (f32, f32)) -> Vec<u8> {
    let mut sped = Vec::new();
    for v in [
        0.0, 0.0, 0.0, 0.0, forward.0, forward.1, back.0, back.1, 3.0, 3.0, 3.0,
    ] {
        sped.extend(v.to_le_bytes());
    }
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"SPED", &sped));
    record(b"MOVT", 0, id, &b)
}

fn race(id: u32, edid: &str) -> Vec<u8> {
    record(b"RACE", 0, id, &sub(b"EDID", &zstr(edid)))
}

/// A race that names movement types: `(field, MOVT form id)`.
fn race_with(id: u32, edid: &str, links: &[(&[u8; 4], u32)]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    for (field, to) in links {
        b.extend(sub(field, &to.to_le_bytes()));
    }
    record(b"RACE", 0, id, &b)
}

/// A `MOVT` named `edid` with these speeds and `turn` rates.
fn turning_movt(id: u32, edid: &str, forward: (f32, f32), turn: (f32, f32)) -> Vec<u8> {
    let mut sped = Vec::new();
    for v in [
        0.0, 0.0, 0.0, 0.0, forward.0, forward.1, 0.0, 0.0, turn.0, turn.1,
    ] {
        sped.extend(v.to_le_bytes());
    }
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"SPED", &sped));
    record(b"MOVT", 0, id, &b)
}

#[test]
fn a_creature_race_takes_its_own_default_movement_type() {
    let mut f = tes4(1, 6, &[], None);
    let mut m = named_movt(0x0003_580D, "NPC_Default_MT", (80.1, 370.0), (71.9, 205.0));
    m.extend(named_movt(
        0x100,
        "Wolf_Default_MT",
        (74.5, 555.5),
        (74.5, 74.5),
    ));
    m.extend(named_movt(
        0x101,
        "GiantDefault_MT",
        (61.8, 61.8),
        (54.4, 54.4),
    ));
    // One that does not move forward is not taken.
    m.extend(named_movt(0x102, "Bear_Default_MT", (0.0, 0.0), (0.0, 0.0)));
    m.extend(named_movt(
        0x103,
        "Dragon_Default_MT",
        (384.0, 384.0),
        (384.0, 384.0),
    ));
    m.extend(named_movt(
        0x104,
        "DragonPriest_Default_MT",
        (70.0, 300.0),
        (60.0, 200.0),
    ));
    // A giant chases at the run of its combat type.
    m.extend(named_movt(
        0x105,
        "GiantCombatRun_MT",
        (50.0, 415.0),
        (50.0, 116.0),
    ));
    // A type named for another stem, and one a name only starts with.
    m.extend(named_movt(
        0x106,
        "MCrab_Default_MT",
        (73.0, 146.0),
        (73.0, 146.0),
    ));
    m.extend(named_movt(
        0x107,
        "SpiderDefault_MT",
        (85.0, 300.0),
        (90.0, 300.0),
    ));
    m.extend(named_movt(
        0x108,
        "N_Default_MT",
        (10.0, 20.0),
        (10.0, 20.0),
    ));
    // No running gait and slower than the people's run: the run stays theirs.
    m.extend(named_movt(
        0x109,
        "Slug_Default_MT",
        (30.0, 30.0),
        (30.0, 30.0),
    ));
    m.extend(movt(
        0x0003_6D42,
        [30.0, 31.0, 32.0, 33.0, 34.0, 35.0, 36.0, 37.0],
    ));
    f.extend(group(*b"MOVT", 0, &m));
    let mut r = race(0x200, "WolfRace");
    r.extend(race(0x201, "GiantRace"));
    r.extend(race(0x202, "NordRace"));
    r.extend(race(0x203, "BearRace"));
    r.extend(race(0x204, "NordRaceChild"));
    // A variant takes the type its name starts with.
    r.extend(race(0x205, "WolfSpiritRace"));
    r.extend(race(0x206, "DragonPriestRace"));
    r.extend(race(0x207, "MudcrabRace"));
    r.extend(race(0x208, "FrostbiteSpiderRace"));
    r.extend(race(0x209, "SlugRace"));
    f.extend(group(*b"RACE", 0, &r));
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    let base = movement(&w);
    assert_eq!(base.run.forward, 370.0);
    let speeds = RaceSpeeds::read(&w);
    let of = |id: u32| speeds.of(&w, GlobalFormId::new(0, id), base);
    // A wolf runs faster than the player, a giant is slower.
    let wolf = of(0x200);
    assert_eq!((wolf.walk.forward, wolf.run.forward), (74.5, 555.5));
    assert_eq!(wolf.run.back, 74.5);
    // A direction without a speed keeps the player's.
    assert_eq!(wolf.run.left, base.run.left);
    assert_eq!(wolf.jump_height, base.jump_height);
    // A giant walks slowly, and its default type has no run of its own:
    // it runs at its walk, unless it fights (see the combat test).
    let giant = of(0x201);
    assert_eq!((giant.walk.forward, giant.run.forward), (61.8, 61.8));
    // A type without a running gait keeps the people's run.
    let slug = of(0x209);
    assert_eq!(
        (slug.walk.forward, slug.run, slug.sprint),
        (30.0, base.run, base.sprint)
    );
    // A type named for another stem.
    assert_eq!(of(0x207).run.forward, 146.0);
    assert_eq!(of(0x208).run.forward, 300.0);
    // No type of its own, or one that does not move: the default type.
    // (A type `N_Default_MT` is not the Nord's: no word boundary.)
    assert_eq!(of(0x202), base);
    assert_eq!(of(0x203), base);
    assert_eq!(of(0x204), base);
    // Not a race at all.
    assert_eq!(of(0x999), base);
    assert_eq!(of(0x205), wolf);
    // The longest name wins: a dragon priest is not a dragon.
    assert_eq!(of(0x206).run.forward, 300.0);
}

/// The movement types a test world has: the people's, a giant's default
/// and combat types, the dragon's.
fn creature_world() -> std::sync::Arc<sky_world::World<'static>> {
    let mut f = tes4(1, 6, &[], None);
    let mut m = named_movt(0x0003_580D, "NPC_Default_MT", (80.1, 370.0), (71.9, 205.0));
    m.extend(named_movt(
        0x101,
        "GiantDefault_MT",
        (61.8, 61.8),
        (54.4, 54.4),
    ));
    m.extend(named_movt(
        0x105,
        "GiantCombatRun_MT",
        (50.0, 415.0),
        (50.0, 116.0),
    ));
    m.extend(named_movt(
        0x10a,
        "GiantCombatWalk_MT",
        (82.5, 247.4),
        (63.5, 190.5),
    ));
    m.extend(named_movt(
        0x100,
        "Wolf_Default_MT",
        (74.5, 555.5),
        (74.5, 74.5),
    ));
    m.extend(named_movt(
        0x10b,
        "SteamDefault_MT",
        (96.0, 192.0),
        (96.0, 192.0),
    ));
    m.extend(named_movt(
        0x10c,
        "SteamCombat_MT",
        (96.0, 415.0),
        (96.0, 192.0),
    ));
    m.extend(named_movt(
        0x10d,
        "SphereDefault_MT",
        (192.0, 384.0),
        (192.0, 384.0),
    ));
    m.extend(named_movt(
        0x10e,
        "SphereCombat_MT",
        (192.0, 384.0),
        (192.0, 384.0),
    ));
    m.extend(named_movt(
        0x10f,
        "MCrab_Default_MT",
        (73.0, 146.0),
        (73.0, 146.0),
    ));
    m.extend(named_movt(
        0x110,
        "DragonPriest_Default_MT",
        (80.0, 300.0),
        (80.0, 300.0),
    ));
    m.extend(named_movt(
        0x111,
        "Dragon_Default_MT",
        (384.0, 384.0),
        (384.0, 384.0),
    ));
    m.extend(turning_movt(
        0x112,
        "Dragon_Flying_MT",
        (2000.0, 7400.0),
        (1.6, 1.6),
    ));
    m.extend(turning_movt(
        0x113,
        "Dragon_Hovering_MT",
        (0.0, 0.0),
        (0.8, 0.8),
    ));
    m.extend(named_movt(
        0x114,
        "NPC_Sneaking_MT",
        (47.0, 222.0),
        (43.0, 150.0),
    ));
    m.extend(named_movt(0x115, "Cow_Swim_MT", (65.0, 525.0), (0.0, 0.0)));
    m.extend(movt(
        0x0003_6D42,
        [30.0, 31.0, 32.0, 33.0, 34.0, 35.0, 36.0, 37.0],
    ));
    f.extend(group(*b"MOVT", 0, &m));
    let mut r = race(0x201, "GiantRace");
    // Outside the editor-ID prefix rule: the type's stem is a word of the
    // race's name.
    r.extend(race(0x210, "C00GiantOutsideWhiterunRace"));
    r.extend(race(0x211, "C06WolfSpiritRace"));
    r.extend(race(0x212, "UndeadDragonRace"));
    r.extend(race(0x213, "DLC2MudcrabSolstheimRace"));
    r.extend(race(0x214, "ccBGSSSE001_MudcrabRace"));
    r.extend(race(0x215, "CartHorseRace"));
    r.extend(race(0x216, "DLC2AcolyteDragonPriestRace"));
    // A small letter ahead of the stem is not a word start, and a small one
    // after is not its end.
    r.extend(race(0x217, "WerewolfRace"));
    r.extend(race(0x218, "Wolfhound"));
    r.extend(race(0x219, "DwarvenCenturionRace"));
    r.extend(race(0x21a, "DwarvenSphereRace"));
    // The races that name their types.
    r.extend(race_with(
        0x220,
        "DragonRace",
        &[
            (b"WKMV", 0x111),
            (b"RNMV", 0x111),
            (b"SWMV", 0x111),
            (b"FLMV", 0x112),
            (b"SNMV", 0x114),
        ],
    ));
    r.extend(race_with(
        0x221,
        "CowRace",
        &[(b"WKMV", 0x10f), (b"SWMV", 0x115)],
    ));
    // A link to a record that is no movement type is ignored.
    r.extend(race_with(0x222, "WolfRace", &[(b"WKMV", 0x999)]));
    f.extend(group(*b"RACE", 0, &r));
    world_of(vec![("Skyrim.esm", f)]).unwrap()
}

#[test]
fn a_giant_runs_at_its_combat_run_only_in_combat() {
    let w = creature_world();
    let base = movement(&w);
    let speeds = RaceSpeeds::read(&w);
    let giant = speeds.movement(&w, GlobalFormId::new(0, 0x201), base);
    // On a non-combat package it moves at its default type: walks at 62,
    // and a run it is asked for is no faster.
    assert_eq!(
        (giant.default.walk.forward, giant.default.run.forward),
        (61.8, 61.8)
    );
    // In combat, its combat types: the walk of `GiantCombatWalk_MT` and
    // the run of `GiantCombatRun_MT`.
    let combat = giant.modes.combat.expect("a giant has a combat type");
    assert_eq!((combat.walk.forward, combat.run.forward), (82.5, 415.0));
    assert_eq!(combat.run.back, 116.0);
    assert_eq!(combat.sprint.forward, 415.0);
    // A wolf has none: it moves the same in combat.
    let wolf = speeds.movement(&w, GlobalFormId::new(0, 0x211), base);
    assert_eq!(wolf.modes.combat, None);
    assert_eq!(
        speeds.of(&w, GlobalFormId::new(0, 0x201), base),
        giant.default
    );
}

#[test]
fn races_outside_the_prefix_rule_take_the_type_named_for_a_word_of_theirs() {
    let w = creature_world();
    let base = movement(&w);
    let speeds = RaceSpeeds::read(&w);
    let run = |id: u32| speeds.of(&w, GlobalFormId::new(0, id), base).run.forward;
    assert_eq!(run(0x210), 61.8, "C00GiantOutsideWhiterunRace is a giant");
    assert_eq!(run(0x211), 555.5, "C06WolfSpiritRace is a wolf");
    assert_eq!(run(0x212), 384.0, "UndeadDragonRace is a dragon");
    assert_eq!(run(0x213), 146.0, "DLC2MudcrabSolstheimRace is a mudcrab");
    assert_eq!(run(0x214), 146.0, "ccBGSSSE001_MudcrabRace is a mudcrab");
    // The longest stem wins.
    assert_eq!(run(0x216), 300.0, "an acolyte dragon priest is no dragon");
    // A stem inside a longer word is not a word.
    assert_eq!(run(0x217), base.run.forward, "a werewolf is no wolf");
    assert_eq!(run(0x218), base.run.forward);
    // No type, no link: the people's.
    assert_eq!(run(0x215), base.run.forward);
    assert_eq!(run(0x999), base.run.forward);
    // A giant of this name fights as a giant too.
    let giant = speeds.movement(&w, GlobalFormId::new(0, 0x210), base);
    assert_eq!(giant.modes.combat.map(|m| m.run.forward), Some(415.0));
}

#[test]
fn the_steam_and_sphere_combat_types_are_the_dwarven_machines_combat() {
    let w = creature_world();
    let base = movement(&w);
    let speeds = RaceSpeeds::read(&w);
    let centurion = speeds.movement(&w, GlobalFormId::new(0, 0x219), base);
    // The centurion walks at `SteamDefault_MT` and charges at
    // `SteamCombat_MT`.
    assert_eq!(centurion.default.run.forward, 192.0);
    assert_eq!(centurion.modes.combat.map(|m| m.run.forward), Some(415.0));
    let sphere = speeds.movement(&w, GlobalFormId::new(0, 0x21a), base);
    assert_eq!(sphere.default.run.forward, 384.0);
    assert_eq!(sphere.modes.combat.map(|m| m.run.forward), Some(384.0));
}

#[test]
fn a_race_that_names_its_types_gets_them_and_the_flight() {
    let w = creature_world();
    let base = movement(&w);
    let speeds = RaceSpeeds::read(&w);
    let dragon = speeds.movement(&w, GlobalFormId::new(0, 0x220), base);
    // On the ground: `Dragon_Default_MT`, both gaits at 384.
    assert_eq!(
        (dragon.default.walk.forward, dragon.default.run.forward),
        (384.0, 384.0)
    );
    // Sneaking: the type its `SNMV` names.
    assert_eq!(dragon.modes.sneak.map(|m| m.run.forward), Some(222.0));
    // Swimming: `Dragon_Default_MT` again.
    assert_eq!(dragon.modes.swim.map(|m| m.walk.forward), Some(384.0));
    // Flying: the cruise and fast speeds of `Dragon_Flying_MT`, its turn,
    // and the turn of the hovering type that goes with it.
    let flight = dragon.modes.flight.expect("the dragon flies");
    assert_eq!((flight.cruise, flight.fast), (2000.0, 7400.0));
    assert_eq!((flight.turn, flight.hover_turn), (1.6, 0.8));
    // A wolf names a type that is not a movement type: by its name.
    let wolf = speeds.movement(&w, GlobalFormId::new(0, 0x222), base);
    assert_eq!(wolf.default.run.forward, 555.5);
    assert!(wolf.modes.flight.is_none());
    // A race naming only a walk type runs at it too.
    let cow = speeds.movement(&w, GlobalFormId::new(0, 0x221), base);
    assert_eq!(cow.default.run.forward, 146.0);
    assert_eq!(cow.modes.swim.map(|m| m.run.forward), Some(525.0));
}

#[test]
fn a_graph_s_states_take_the_types_its_variables_name() {
    let named = |id: u32, mnam: &str, speed: f32| {
        let mut sped = Vec::new();
        for v in [0.0, 0.0, 0.0, 0.0, speed, speed * 2.0, speed, speed] {
            sped.extend(f32::to_le_bytes(v));
        }
        let mut b = sub(b"EDID", &zstr(mnam));
        b.extend(sub(b"MNAM", &zstr(mnam)));
        b.extend(sub(b"SPED", &sped));
        record(b"MOVT", 0, id, &b)
    };
    let mut types = named(0x100, "NPCDefault", 80.0);
    types.extend(named(0x101, "NPCBlocking", 81.0));
    types.extend(named(0x102, "NPCSneaking", f32::NAN));
    types.extend(named(0x103, "NPCBleedout", f32::INFINITY));
    // `NPC_Sprinting_MT` is the sprint gait's.
    types.extend(named(0x34d9c, "NPCSprinting", 500.0));
    let mut f = tes4(1, 6, &[], None);
    f.extend(group(*b"MOVT", 0, &types));
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    let variable = |name: &str, initial: f32| Variable {
        name: name.into(),
        kind: VariableType::Int32,
        initial,
    };
    let graph = BehaviorGraph {
        variables: vec![
            variable("iState", 0.0),
            variable("iState_NPCDefault", 0.0),
            variable("iState_NPCSprinting", 1.0),
            variable("iState_NPCSneaking", 2.0),
            variable("iState_NPCBlocking", 4.0),
            variable("iState_NPCBleedout", 5.0),
            variable("iState_NoSuchType", 7.0),
            variable("iState_", 8.0),
        ],
        ..BehaviorGraph::default()
    };
    let p = Project::new(CharacterData::default(), vec![("a.hkx".into(), graph)]);
    let base = Movement::default();
    let states = RaceSpeeds::read(&w).states(&p, base);
    let mut found: Vec<i32> = states.keys().copied().collect();
    found.sort_unstable();
    assert_eq!(found, [0, 4]);
    let (walk, run) = states[&4];
    assert_eq!((walk.forward, run.forward), (81.0, 162.0));
    // A direction without a speed keeps the base's.
    assert_eq!(run.left, base.run.left);
}

/// The turn rates of `SPED`, after its speeds: a fighter's walk rate is
/// its combat walk type's and its run rates its combat run type's; the
/// 40-byte form turns while running as on the spot, and a rate that is no
/// number above zero is the base's.
#[test]
fn a_race_turns_at_the_rates_of_its_types() {
    let named = |id: u32, edid: &str, rates: &[f32]| {
        let mut sped = Vec::new();
        for v in [0.0, 0.0, 0.0, 0.0, 60.0, 400.0, 60.0, 200.0]
            .iter()
            .chain(rates)
        {
            sped.extend(f32::to_le_bytes(*v));
        }
        let mut b = sub(b"EDID", &zstr(edid));
        b.extend(sub(b"SPED", &sped));
        record(b"MOVT", 0, id, &b)
    };
    let mut types = named(0x100, "GiantDefault_MT", &[0.8, 1.6, 1.7]);
    types.extend(named(0x101, "GiantCombatWalk_MT", &[0.5, 9.0, 9.0]));
    types.extend(named(0x102, "GiantCombatRun_MT", &[9.0, 2.1, 2.2]));
    types.extend(named(0x103, "Wisp_Default_MT", &[1.0, 2.0]));
    types.extend(named(
        0x104,
        "Hare_Default_MT",
        &[f32::NAN, -1.0, f32::INFINITY],
    ));
    let mut f = tes4(1, 6, &[], None);
    f.extend(group(*b"MOVT", 0, &types));
    let mut races = race(0x200, "GiantRace");
    races.extend(race(0x201, "WispRace"));
    races.extend(race(0x202, "HareRace"));
    f.extend(group(*b"RACE", 0, &races));
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    let speeds = RaceSpeeds::read(&w);
    let base = Movement::default();
    let of = |id| speeds.movement(&w, GlobalFormId::new(0, id), base);
    let rates = |standing_walk, standing_run, moving_run| TurnRates {
        standing_walk,
        standing_run,
        moving_run,
    };
    let giant = of(0x200);
    assert_eq!(giant.default.turn, rates(0.8, 1.6, 1.7));
    assert_eq!(
        giant.modes.combat.map(|m| m.turn),
        Some(rates(0.5, 2.1, 2.2))
    );
    assert_eq!(of(0x201).default.turn, rates(1.0, 2.0, 2.0));
    assert_eq!(of(0x202).default.turn, base.turn);
}
