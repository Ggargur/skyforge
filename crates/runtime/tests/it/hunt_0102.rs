//! Failing tests for the findings of the bug hunt of 2027-01-02. Each one
//! asserts what the player should see, so it fails while the bug stands.

/// H1, H2: a small crafting plugin (helpers copied from `crafting.rs`).
mod enchanting {
    use crate::common;

    use common::{runtime_over, world_of};
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    use sky_loadorder::GlobalFormId;
    use sky_runtime::Runtime;
    use sky_world::perk_fixture as px;

    const SWORD: u32 = 0x810;
    const FIRE_SWORD: u32 = 0x811;
    const CUIRASS: u32 = 0x812;
    const FORTIFY_RING: u32 = 0x814;
    const FIRE_DAMAGE: u32 = 0x843;
    const FORTIFY_HEALTH: u32 = 0x844;
    const ENCH_FIRE: u32 = 0x860;
    const ENCH_FORTIFY: u32 = 0x862;
    const PETTY_FILLED: u32 = 0x871;
    const CHEST: u32 = 0x8F0;
    const HOSTILE: u32 = 0x1;
    const DETRIMENTAL: u32 = 0x4;
    const RECOVER: u32 = 0x2;
    const AV_HEALTH: i32 = 24;

    fn g(local: u32) -> GlobalFormId {
        GlobalFormId::new(0, local)
    }

    fn named(sig: &[u8; 4], id: u32, edid: &str, rest: &[Vec<u8>]) -> Vec<u8> {
        let mut b = sub(b"EDID", &zstr(edid));
        b.extend(sub(b"FULL", &zstr(edid)));
        for r in rest {
            b.extend(r);
        }
        record(sig, 0, id, &b)
    }

    fn value_weight(value: u32, weight: f32) -> Vec<u8> {
        [value.to_le_bytes(), weight.to_le_bytes()].concat()
    }

    fn mgef(
        id: u32,
        edid: &str,
        flags: u32,
        cost: f32,
        archetype: u32,
        av: i32,
        kw: &[u32],
    ) -> Vec<u8> {
        let mut d = vec![0u8; 152];
        let mut put = |at: usize, b: [u8; 4]| d[at..at + 4].copy_from_slice(&b);
        put(0, flags.to_le_bytes());
        put(4, cost.to_le_bytes());
        put(12, (-1i32).to_le_bytes());
        put(16, (-1i32).to_le_bytes());
        put(64, archetype.to_le_bytes());
        put(68, av.to_le_bytes());
        put(88, (-1i32).to_le_bytes());
        let body = [
            sub(b"EDID", &zstr(edid)),
            px::keywords(kw),
            sub(b"DATA", &d),
        ]
        .concat();
        record(b"MGEF", 0, id, &body)
    }

    fn efit(effect: u32, magnitude: f32, duration: u32) -> Vec<u8> {
        let mut d = magnitude.to_le_bytes().to_vec();
        d.extend(0u32.to_le_bytes());
        d.extend(duration.to_le_bytes());
        [sub(b"EFID", &effect.to_le_bytes()), sub(b"EFIT", &d)].concat()
    }

    fn ench(id: u32, edid: &str, casting: u32, base: u32, effects: &[Vec<u8>]) -> Vec<u8> {
        let delivery = if casting == 0 { 0u32 } else { 1 };
        let mut d = 0i32.to_le_bytes().to_vec();
        d.extend(0u32.to_le_bytes());
        d.extend(casting.to_le_bytes());
        d.extend(500i32.to_le_bytes());
        d.extend(delivery.to_le_bytes());
        // Enchantment (6), not staff enchantment (12).
        d.extend(6u32.to_le_bytes());
        d.extend(0.0f32.to_le_bytes());
        d.extend(base.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        let body = [
            sub(b"EDID", &zstr(edid)),
            sub(b"ENIT", &d),
            effects.concat(),
        ]
        .concat();
        record(b"ENCH", 0, id, &body)
    }

    fn weap(id: u32, edid: &str, kw: &[u32], enchantment: Option<u32>) -> Vec<u8> {
        let mut data = value_weight(45, 10.0);
        data.extend(8u16.to_le_bytes());
        let mut dnam = vec![1u8, 0, 0, 0];
        dnam.extend([0u8; 96]);
        let mut rest = vec![px::keywords(kw), sub(b"DATA", &data), sub(b"DNAM", &dnam)];
        if let Some(e) = enchantment {
            rest.push(sub(b"EITM", &e.to_le_bytes()));
            rest.push(sub(b"EAMT", &500u16.to_le_bytes()));
        }
        named(b"WEAP", id, edid, &rest)
    }

    fn armo(id: u32, edid: &str, slots: u32, kw: &[u32], enchantment: Option<u32>) -> Vec<u8> {
        let mut bod2 = slots.to_le_bytes().to_vec();
        bod2.extend(1u32.to_le_bytes());
        let mut rest = vec![
            px::keywords(kw),
            sub(b"BOD2", &bod2),
            sub(b"DATA", &value_weight(100, 20.0)),
            sub(b"DNAM", &2500i32.to_le_bytes()),
        ];
        if let Some(e) = enchantment {
            rest.push(sub(b"EITM", &e.to_le_bytes()));
        }
        named(b"ARMO", id, edid, &rest)
    }

    fn slgm(
        id: u32,
        edid: &str,
        soul: u8,
        capacity: u8,
        linked: Option<u32>,
        kw: &[u32],
    ) -> Vec<u8> {
        let mut rest = vec![
            px::keywords(kw),
            sub(b"DATA", &value_weight(10, 0.5)),
            sub(b"SOUL", &[soul]),
            sub(b"SLCP", &[capacity]),
        ];
        if let Some(l) = linked {
            rest.push(sub(b"NAM0", &l.to_le_bytes()));
        }
        named(b"SLGM", id, edid, &rest)
    }

    fn plugin() -> Vec<u8> {
        let mut f = tes4(1, 0, &[], None);
        f.extend(group(
            *b"MGEF",
            0,
            &[
                mgef(
                    FIRE_DAMAGE,
                    "EnchFireDamageFFContact",
                    HOSTILE | DETRIMENTAL,
                    0.7,
                    0,
                    AV_HEALTH,
                    &[],
                ),
                mgef(
                    FORTIFY_HEALTH,
                    "EnchFortifyHealthConstantSelf",
                    RECOVER,
                    0.8,
                    0,
                    AV_HEALTH,
                    &[],
                ),
            ]
            .concat(),
        ));
        f.extend(group(
            *b"ENCH",
            0,
            &[
                ench(ENCH_FIRE, "EnchFire", 1, 0, &[efit(FIRE_DAMAGE, 10.0, 0)]),
                ench(
                    ENCH_FORTIFY,
                    "EnchFortify",
                    0,
                    0,
                    &[efit(FORTIFY_HEALTH, 20.0, 0)],
                ),
            ]
            .concat(),
        ));
        f.extend(group(
            *b"WEAP",
            0,
            &[
                weap(SWORD, "SteelSword", &[], None),
                weap(FIRE_SWORD, "SteelSwordFire", &[], Some(ENCH_FIRE)),
            ]
            .concat(),
        ));
        f.extend(group(
            *b"ARMO",
            0,
            &[
                armo(CUIRASS, "SteelCuirass", 1 << 2, &[], None),
                armo(
                    FORTIFY_RING,
                    "GoldRingFortify",
                    1 << 6,
                    &[],
                    Some(ENCH_FORTIFY),
                ),
            ]
            .concat(),
        ));
        f.extend(group(
            *b"SLGM",
            0,
            &slgm(PETTY_FILLED, "SoulGemPettyFilled", 1, 1, None, &[]),
        ));
        f
    }

    fn runtime() -> Runtime {
        runtime_over(world_of(vec![("Crafting.esm", plugin())])).0
    }

    #[test]
    fn a_stolen_sword_stays_stolen_when_the_player_enchants_it() {
        let mut rt = runtime();
        let me = rt.player();
        rt.set_actor_value(me, "enchanting", 15.0);
        rt.add_item(me, g(FIRE_SWORD), 1);
        let fire = rt.disenchant(g(FIRE_SWORD)).expect("learned");
        rt.add_item(g(CHEST), g(SWORD), 1);
        rt.transfer_stolen(g(CHEST), me, g(SWORD), 1);
        rt.add_item(me, g(PETTY_FILLED), 1);
        assert_eq!(rt.inventory(me).stolen_count(g(SWORD)), 1, "stolen");
        let new = rt
            .enchant(g(SWORD), &[fire], g(PETTY_FILLED), 1.0, "")
            .expect("enchanted");
        assert_eq!(
            rt.inventory(me).stolen_count(new),
            1,
            "the enchanted sword is still stolen"
        );
    }

    #[test]
    fn the_cuirass_the_player_wears_stays_on_when_enchanted() {
        let mut rt = runtime();
        let me = rt.player();
        rt.set_actor_value(me, "enchanting", 15.0);
        rt.add_item(me, g(FORTIFY_RING), 1);
        let fortify = rt.disenchant(g(FORTIFY_RING)).expect("learned");
        rt.add_item(me, g(CUIRASS), 1);
        rt.set_equipped(me, g(CUIRASS), true);
        assert!(rt.inventory(me).equipped.contains(&g(CUIRASS)), "worn");
        rt.add_item(me, g(PETTY_FILLED), 1);
        let new = rt
            .enchant(g(CUIRASS), &[fortify], g(PETTY_FILLED), 1.0, "")
            .expect("enchanted");
        assert!(
            rt.inventory(me).equipped.contains(&new),
            "the enchanted cuirass is still worn; worn now: {:?}",
            rt.inventory(me).equipped
        );
    }
}

/// K2: resisting arrest ends when the bounty does.
mod resisting {
    use crate::common;

    use common::social::*;
    use common::*;
    use sky_loadorder::GlobalFormId;
    use sky_runtime::crime::CrimeKind;
    use sky_world::perk_fixture as px;

    #[test]
    fn guards_stop_attacking_on_sight_once_every_witness_is_dead() {
        let over = world_of(vec![
            ("Social.esm", common::social::plugin()),
            ("Perks.esp", px::perk_plugin()),
        ]);
        let (mut rt, _) = runtime_over(over);
        rt.start_new_game().expect("startup");
        let faction = GlobalFormId::new(1, px::CRIME_FACTION);
        rt.set_crime_faction(gid(GUARD), Some(faction));
        rt.set_crime_faction(gid(PAL), Some(faction));
        assert!(rt.add_to_faction(gid(GUARD), GlobalFormId::new(1, px::GUARD_FACTION)));
        let (player, guard, pal) = (rt.player(), gid(GUARD), gid(PAL));
        rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
        rt.resist_arrest(guard);
        assert!(rt.resists_arrest(faction));
        assert!(rt.kill(guard, Some(player)));
        assert_eq!(rt.crime_gold(faction).total(), 0, "last witness killed");
        assert!(
            !rt.resists_arrest(faction),
            "with no bounty left the player is not resisting arrest any more"
        );
    }
}

/// K4: the fixture of `doors.rs`, as little of it as a jail needs.
mod jail {
    use crate::common;

    use sky_esp::testutil::{group, tes4};
    use sky_loadorder::GlobalFormId;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_runtime::Runtime;
    use sky_world::testutil::{self as doors, doors_plugin, world_of};

    const FACTION: u32 = 0x0100_0B00;

    /// `Faction.GetInfamy`, as a script asks it.
    fn infamy(rt: &mut Runtime, faction: GlobalFormId) -> i32 {
        let f = sky_papyrus::ObjRef::new(sky_runtime::form_handle(faction), "Faction");
        common::call(rt, f, "GetInfamy", vec![]).to_int()
    }

    fn watch_plugin() -> Vec<u8> {
        let mut f = tes4(0, 0, &["Doors.esm"], None);
        f.extend(group(
            *b"FACT",
            0,
            &sky_world::perk_fixture::crime_faction_with(
                FACTION,
                "CrimeFactionWatch",
                0,
                Some(doors::TOWN_INN_DOOR),
                Some(0x0100_0C00),
                Some(0x0100_0C01),
            ),
        ));
        f
    }

    #[test]
    fn escaping_jail_adds_only_the_escape_to_the_infamy() {
        let world = world_of(vec![
            ("Doors.esm", doors_plugin()),
            ("Watch.esp", watch_plugin()),
        ])
        .expect("world");
        let mut src = MemorySource::default();
        for s in common::library()
            .iter()
            .chain(common::game_scripts().iter())
        {
            src.insert(s.name(), s.build());
        }
        let mut rt = Runtime::new(world, src, MemoryLog::default());
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        let faction = GlobalFormId::new(1, FACTION & 0xFF_FFFF);
        rt.mod_crime_gold(faction, 250, true);
        rt.mod_crime_gold(faction, 30, false);
        assert_eq!(infamy(&mut rt, faction), 280);
        rt.send_player_to_jail(faction, true, true);
        assert!(rt.escape_jail(), "escaped");
        assert_eq!(rt.crime_gold(faction).total(), 380);
        assert_eq!(
            infamy(&mut rt, faction),
            380,
            "280 of the crimes and 100 of the escape"
        );
    }
}

/// K5: a room owned by a faction the player then joins.
mod membership {
    use crate::common;

    use common::*;
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    use sky_loadorder::GlobalFormId;
    use sky_world::perk_fixture as px;

    fn owned_plugin() -> Vec<u8> {
        // The perk plugin is the second master: its faction is 01xxxxxx.
        let faction = 0x0100_0000 | px::CRIME_FACTION;
        let body = [
            sub(b"EDID", &zstr("GuildHall")),
            sub(b"DATA", &[1, 0]),
            sub(b"XOWN", &faction.to_le_bytes()),
        ]
        .concat();
        let cell = record(b"CELL", 0, 0x0200_0900, &body);
        let mut f = tes4(0, 0, &["Social.esm", "Perks.esp"], None);
        f.extend(group(
            *b"CELL",
            0,
            &group([0; 4], 2, &group([0; 4], 3, &cell)),
        ));
        f
    }

    #[test]
    fn a_guild_hall_is_no_trespass_once_the_player_joins() {
        let over = world_of(vec![
            ("Social.esm", common::social::plugin()),
            ("Perks.esp", px::perk_plugin()),
            ("Owned.esp", owned_plugin()),
        ]);
        let (mut rt, _) = runtime_over(over);
        rt.start_new_game().expect("startup");
        let room = GlobalFormId::new(2, 0x900);
        let player = rt.player();
        assert!(rt.private_cell(room), "a stranger's guild hall");
        assert!(rt.add_to_faction(player, GlobalFormId::new(1, px::CRIME_FACTION)));
        assert!(!rt.private_cell(room), "a member is no trespasser");
    }
}

/// B1, B2: a persistent leveled item lying in a room of no zone.
mod leveled_items {
    use crate::common;

    use std::sync::Arc;
    use std::time::Duration;

    use common::{game_scripts, library, world_of};
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    use sky_loadorder::GlobalFormId;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_runtime::Runtime;
    use sky_world::World;
    use sky_world::leveling_fixture::*;

    const PERSISTENT: u32 = 0x400;

    fn room() -> GlobalFormId {
        GlobalFormId::new(1, 0x900)
    }

    fn lying() -> GlobalFormId {
        GlobalFormId::new(1, 0xA00)
    }

    /// `Loot.esp`: a persistent `REFR` of [`LOOT_LOW`] with `XLIB`
    /// [`LOOT_LIST`] (low from level 1, high from level 20).
    fn loot_plugin() -> Vec<u8> {
        let mut f = tes4(0, 0, &["Leveling.esm"], None);
        let placed = record(
            b"REFR",
            PERSISTENT,
            0x0100_0A00,
            &[
                sub(b"NAME", &LOOT_LOW.to_le_bytes()),
                sub(b"XLIB", &LOOT_LIST.to_le_bytes()),
                sub(b"DATA", &[0u8; 24]),
            ]
            .concat(),
        );
        let label = 0x0100_0900u32.to_le_bytes();
        let mut cell = record(
            b"CELL",
            0,
            0x0100_0900,
            &[sub(b"EDID", &zstr("LootRoom")), sub(b"DATA", &[1, 0])].concat(),
        );
        cell.extend(group(label, 6, &group(label, 8, &placed)));
        let subblock = group(0i32.to_le_bytes(), 3, &cell);
        f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
        f
    }

    fn world() -> Arc<World<'static>> {
        world_of(vec![
            ("Leveling.esm", leveling_plugin()),
            ("Loot.esp", loot_plugin()),
        ])
    }

    fn fresh(world: Arc<World<'static>>) -> Runtime {
        let mut src = MemorySource::default();
        for s in library().iter().chain(game_scripts().iter()) {
            src.insert(s.name(), s.build());
        }
        Runtime::new(world, src, MemoryLog::default())
    }

    fn started(world: Arc<World<'static>>) -> Runtime {
        let mut rt = fresh(world);
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        rt.take_messages();
        rt
    }

    fn pass(rt: &mut Runtime, hours: f64) {
        rt.advance_time(Duration::from_millis(16), false, hours);
    }

    #[test]
    fn after_a_cell_reset_the_item_seen_is_the_item_picked_up() {
        let w = world();
        let mut rt = started(w.clone());
        rt.set_player_level(1);
        rt.cell_shown(room());
        w.cell_assembled(room());
        rt.reference_loaded(lying());
        let first = rt.base_of(lying());
        assert_eq!(first, Some(lid(LOOT_LOW)));
        assert_eq!(w.placed_roll(lying()).and_then(|r| r.item), first);
        rt.cell_hidden(room(), &[lying()]);
        rt.set_player_level(20);
        pass(&mut rt, f64::from(HOURS) + 1.0);
        w.cell_assembled(room());
        pass(&mut rt, 0.0);
        rt.cell_shown(room());
        // What the assembled cell draws, and what picking it up gives.
        let drawn = w.placed_roll(lying()).and_then(|r| r.item);
        assert_eq!(drawn, rt.base_of(lying()), "drawn is not what is taken");
    }

    #[test]
    fn a_load_does_not_leave_an_item_at_the_left_games_level() {
        let w = world();
        // The game being played: level 20, and the world follows it.
        let mut old = started(w.clone());
        old.set_player_level(20);
        pass(&mut old, 0.0);
        // A save of a level 1 game that never saw the item.
        let mut other = started(world());
        other.set_player_level(1);
        let save = other.snapshot();
        // As `saves.rs`: restore, then warm the references of the loaded
        // cells on a runtime not yet handed the world.
        let mut loaded = fresh(w.clone());
        loaded.restore(&save);
        loaded.is_disabled(lying());
        old.detach_leveling();
        loaded.attach_leveling();
        w.cell_assembled(room());
        loaded.cell_shown(room());
        let drawn = w.placed_roll(lying()).and_then(|r| r.item);
        assert_eq!(drawn, Some(lid(LOOT_LOW)), "rolled at the loaded level");
        assert_eq!(drawn, loaded.base_of(lying()), "drawn is not what is taken");
    }
}

/// D2, D3: references made at play and their scripts.
mod made_references {
    use crate::common;

    use std::sync::Arc;

    use common::*;
    use sky_papyrus::testutil::{Func, Script};
    use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
    use sky_runtime::{Runtime, form_handle};

    #[test]
    fn a_deleted_reference_leaves_no_script_instance_behind() {
        let (mut rt, _) = runtime();
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        let made = rt
            .place_at(gid(LEVER_BASE), gid(MARKER), 1)
            .expect("placed");
        rt.reference_loaded(made);
        rt.run_ops(1_000_000);
        let kept = |rt: &mut Runtime| {
            let vm = rt.snapshot().vm;
            vm.objects
                .iter()
                .find(|o| o.handle == form_handle(made))
                .map_or(0, |o| o.instances.len())
        };
        assert_eq!(kept(&mut rt), 1, "the lever has its script");
        assert!(rt.delete_reference(made));
        rt.run_ops(1_000_000);
        assert_eq!(kept(&mut rt), 0, "its script instance is still saved");
    }

    #[test]
    fn a_script_can_use_what_it_just_placed_as_its_script_type() {
        let spawner = Script::new("Spawner").func(
            "",
            "Spawn",
            Func::new("LeverScript")
                .global()
                .params(&[("at", "ObjectReference"), ("what", "Form")])
                .locals(&[("::ref", "ObjectReference"), ("::cast", "LeverScript")])
                .code(
                    "CallMethod PlaceAtMe at ::ref what 1 false false\n\
                     Cast ::cast ::ref\n\
                     Return ::cast",
                ),
        );
        let world: Arc<_> = world();
        let mut src = MemorySource::default();
        for s in library()
            .iter()
            .chain(game_scripts().iter())
            .chain(std::iter::once(&spawner))
        {
            src.insert(s.name(), s.build());
        }
        let log = MemoryLog::default();
        let mut rt = Runtime::new(world, src, log.clone());
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        let got = call_static(
            &mut rt,
            "Spawner",
            "Spawn",
            vec![
                Value::Object(ObjRef::new(form_handle(gid(MARKER)), "ObjectReference")),
                Value::Object(ObjRef::new(form_handle(gid(LEVER_BASE)), "Activator")),
            ],
        );
        assert!(
            matches!(got, Value::Object(_)),
            "`PlaceAtMe(lever) as LeverScript` is {got:?}; log: {}",
            log.text()
        );
    }
}

/// P1: `FormList.AddForm` of what the list holds already.
mod form_lists {
    use crate::common;

    use common::*;
    use sky_papyrus::{ObjRef, Value};
    use sky_runtime::form_handle;

    #[test]
    fn adding_a_form_the_list_holds_does_not_add_it_twice() {
        let (mut rt, _) = runtime();
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        let list = || ObjRef::new(form_handle(gid(LIST)), "FormList");
        let size = |rt: &mut _| call(rt, list(), "GetSize", vec![]).to_int();
        assert_eq!(size(&mut rt), 2);
        let held = ObjRef::new(form_handle(gid(MARKER_BASE)), "Form");
        call(&mut rt, list(), "AddForm", vec![Value::Object(held)]);
        assert_eq!(size(&mut rt), 2, "now {:?}", rt.form_list(gid(LIST)));
    }
}

/// I1: the autosave of an arrival, loaded. The fixture is the one of
/// `location_events.rs`.
mod arrival_save {
    use sky_esp::testutil::{group, record, sub, zstr};
    use sky_papyrus::testutil::Script;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_runtime::{Message, Runtime};

    use crate::common::*;
    use crate::whereabouts::{FARM, FARM_LOC, HOUSE, HOUSE_LOC, MAN, WORLD_LOC, plugin};

    const WATCH: u32 = 0xD20;
    const PLAYER: u32 = 0x14;

    /// A handler that traces its owner and the two locations.
    fn says(name: &str, who: &str) -> Script {
        let code = format!(
            "Cast ::s a\nCast ::t b\nStrCat ::s \"{who} \" ::s\nStrCat ::s ::s \" > \"\n\
             StrCat ::s ::s ::t\nCallStatic Debug Trace ::NoneVar ::s 0"
        );
        let f = sky_papyrus::testutil::Func::new("None")
            .params(&[("a", "Location"), ("b", "Location")])
            .locals(&[("::NoneVar", "None"), ("::s", "String"), ("::t", "String")])
            .code(&code);
        Script::new(name)
            .extends("ReferenceAlias")
            .func("", "OnLocationChange", f)
    }

    fn booted() -> (Runtime, MemoryLog) {
        let quest = [
            sub(b"EDID", &zstr("Watch")),
            sub(
                b"VMAD",
                &quest_vmad(
                    &[],
                    "QF_Watch",
                    &[],
                    WATCH,
                    &[(0, "PlayerWatch"), (1, "ManWatch")],
                ),
            ),
            sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
            alias(0, "Player", b"ALFR", PLAYER),
            alias(1, "Man", b"ALFR", MAN),
        ]
        .concat();
        let mut file = plugin();
        file.extend(group(*b"QUST", 0, &record(b"QUST", 0, WATCH, &quest)));
        let mut src = MemorySource::default();
        let mut scripts = library();
        scripts.push(says("PlayerWatch", "player"));
        scripts.push(says("ManWatch", "man"));
        for s in &scripts {
            src.insert(s.name(), s.build());
        }
        let log = MemoryLog::default();
        let mut rt = Runtime::new(world_of(vec![("Test.esm", file)]), src, log.clone());
        rt.start_new_game().expect("startup");
        heard(&mut rt);
        (rt, log)
    }

    /// What the handlers traced since the last call, the locations by name.
    fn heard(rt: &mut Runtime) -> Vec<String> {
        rt.run_ops(1_000_000);
        let names = [
            (FARM_LOC, "farm"),
            (HOUSE_LOC, "house"),
            (WORLD_LOC, "world"),
        ];
        rt.take_messages()
            .into_iter()
            .filter_map(|m| match m {
                Message::Trace { mut text, .. } => {
                    for (id, name) in names {
                        text = text.replace(&format!("[Location < ({:08X})>]", id), name);
                    }
                    Some(text)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn after_loading_an_arrival_autosave_the_change_of_location_is_told() {
        let (mut rt, _) = booted();
        rt.set_player_cell(Some(gid(FARM)));
        assert!(heard(&mut rt).is_empty());
        // The autosave of a door is taken as the player arrives, before
        // the runtime is told of the new cell.
        let save = rt.snapshot();
        // Control: a loaded game told both cells does hear.
        let (mut control, _) = booted();
        control.restore(&save);
        heard(&mut control);
        control.set_player_cell(Some(gid(FARM)));
        control.set_player_cell(Some(gid(HOUSE)));
        assert_eq!(heard(&mut control), ["player farm > house"]);
        let (mut loaded, _) = booted();
        loaded.restore(&save);
        heard(&mut loaded);
        loaded.set_player_cell(Some(gid(HOUSE)));
        assert_eq!(heard(&mut loaded), ["player farm > house"]);
    }
}

/// O1: Dragonborn deletes a brawl line of Skyrim.esm and replaces it.
mod deleted_info {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use sky_loadorder::GlobalFormId;
    use sky_papyrus::{MemoryLog, ObjRef, ScriptSource, Value};
    use sky_runtime::{Runtime, form_handle};
    use sky_vfs::Vfs;
    use sky_world::World;

    struct VfsScripts(Arc<Vfs>);

    impl ScriptSource for VfsScripts {
        fn load(&mut self, name: &str) -> Option<Vec<u8>> {
            let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
            self.0.read(&path).ok().map(|d| d.into_owned())
        }
    }

    #[test]
    #[ignore = "needs SKYRIM_DATA"]
    fn the_brawl_winner_says_the_line_that_replaced_the_deleted_one() {
        const UTHGERD: GlobalFormId = GlobalFormId(0x0009_1918);
        const TOPIC: GlobalFormId = GlobalFormId(0x000C_EFBA);
        let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
            eprintln!("SKYRIM_DATA not set; skipping");
            return;
        };
        let masters = [
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ];
        let world = Arc::new(World::open(&dir, &masters).expect("world"));
        let bsa = dir.join("Skyrim - Misc.bsa");
        let vfs = Arc::new(Vfs::builder().archives([bsa]).build().expect("vfs"));
        let mut rt = Runtime::new(world.clone(), VfsScripts(vfs), MemoryLog::default());
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        // The quest starts as the game starts it: the brawl's story event,
        // `DGIntimidateQuest`'s opponent filled from it.
        let keyword = ObjRef::new(form_handle(GlobalFormId(0x0004_7AE2)), "Keyword");
        let opponent = ObjRef::new(form_handle(UTHGERD), "Actor");
        rt.vm_mut().call_method(
            keyword,
            "SendStoryEvent",
            vec![
                Value::None,
                Value::Object(opponent),
                Value::None,
                Value::Int(0),
                Value::Int(0),
            ],
        );
        for _ in 0..120 {
            rt.advance_time(Duration::from_millis(16), false, 0.0);
            rt.run_ops(200_000);
        }
        rt.take_say_requests();
        eprintln!("{}", rt.dialogue_explain(UTHGERD, TOPIC));
        rt.say_by_order(UTHGERD, TOPIC, None).expect("queued");
        let said: Vec<(GlobalFormId, usize)> = rt
            .take_say_requests()
            .iter()
            .flat_map(|s| s.lines.iter().map(|l| (l.info, l.responses.len())))
            .collect();
        let replacement = GlobalFormId::new(4, 0x02_8EAB);
        assert_eq!(
            said.first().map(|&(i, _)| i),
            Some(replacement),
            "said (info, responses): {said:x?}"
        );
    }
}
