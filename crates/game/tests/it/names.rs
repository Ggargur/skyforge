//! Display names and activate prompts over the door fixture, with a
//! localized plugin whose names come from its string table.

use std::collections::HashMap;

use sky_esp::FLAG_LOCALIZED;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::names::{DEFAULT_LANGUAGE, Names, lock_level_name, pick_role};
use sky_game::pick::PickRole;
use sky_loadorder::GlobalFormId;
use sky_records::StringTables;
use sky_vfs::Vfs;
use sky_world::testutil::{self as fx, doors_plugin, doors_world, gid, world_of};
use sky_world::{DoorLink, World};

const OAK_DOOR_ID: u32 = 7;

/// `Loc.esp`: localized, renames the swing door through string 7.
fn loc_plugin() -> Vec<u8> {
    let mut f = tes4(FLAG_LOCALIZED, 0, &["Doors.esm"], None);
    let body = [
        sub(b"EDID", &zstr("SwingDoor")),
        sub(b"FULL", &OAK_DOOR_ID.to_le_bytes()),
        sub(b"MODL", &zstr("Doors\\SwingDoor.nif")),
    ]
    .concat();
    f.extend(group(
        *b"DOOR",
        0,
        &record(b"DOOR", 0, fx::SWING_DOOR_BASE, &body),
    ));
    f
}

/// A `.strings` file (NUL-terminated entries).
fn strings_file(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut dir = Vec::new();
    let mut data = Vec::new();
    for (id, text) in entries {
        dir.extend(id.to_le_bytes());
        dir.extend((data.len() as u32).to_le_bytes());
        data.extend(text.as_bytes());
        data.push(0);
    }
    let mut v = (entries.len() as u32).to_le_bytes().to_vec();
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(dir);
    v.extend(data);
    v
}

/// `Acti.esp`: a named lever, a nameless activator, a stream (an
/// activator with a water type) and a nameless chest.
const LEVER: u32 = 0x0100_0800;
const NAMELESS: u32 = 0x0100_0801;
const STREAM: u32 = 0x0100_0802;
const NAMELESS_CHEST: u32 = 0x0100_0803;

fn acti_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Doors.esm"], None);
    let acti = |id: u32, edid: &str, full: Option<&str>, water: bool| {
        let mut body = sub(b"EDID", &zstr(edid));
        if let Some(n) = full {
            body.extend(sub(b"FULL", &zstr(n)));
        }
        body.extend(sub(b"MODL", &zstr("Clutter\\Thing.nif")));
        if water {
            body.extend(sub(b"WNAM", &0x18u32.to_le_bytes()));
        }
        record(b"ACTI", 0, id, &body)
    };
    f.extend(group(
        *b"ACTI",
        0,
        &[
            acti(LEVER, "Lever", Some("Lever"), false),
            acti(NAMELESS, "DefaultInvisibleActivator", None, false),
            acti(STREAM, "WRStairsStreamLACT", None, true),
        ]
        .concat(),
    ));
    let chest = [
        sub(b"EDID", &zstr("NamelessChest")),
        sub(b"MODL", &zstr("Clutter\\Chest.nif")),
    ]
    .concat();
    f.extend(group(
        *b"CONT",
        0,
        &record(b"CONT", 0, NAMELESS_CHEST, &chest),
    ));
    let tree = |id: u32, edid: &str, ingredient: Option<u32>| {
        let mut body = sub(b"EDID", &zstr(edid));
        body.extend(sub(b"MODL", &zstr("Plants\\Tree.nif")));
        if let Some(i) = ingredient {
            body.extend(sub(b"PFIG", &i.to_le_bytes()));
        }
        body.extend(sub(b"FULL", &zstr(edid)));
        record(b"TREE", 0, id, &body)
    };
    f.extend(group(
        *b"TREE",
        0,
        &[
            tree(JUNIPER, "Juniper", Some(0x0100_0900)),
            tree(ICE_VINE, "IceVine", None),
            tree(SHRUB, "Shrub", Some(0)),
        ]
        .concat(),
    ));
    f
}

/// Trees of `Acti.esp`: one with an ingredient to harvest, a named one
/// without `PFIG` and a named one whose `PFIG` is null (vanilla's
/// `TreeIceVine*`, `TreeSoulCairnShrub*`).
const JUNIPER: u32 = 0x0100_0810;
const ICE_VINE: u32 = 0x0100_0811;
const SHRUB: u32 = 0x0100_0812;

fn acti_world() -> std::sync::Arc<World<'static>> {
    world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Acti.esp", acti_plugin()),
    ])
    .expect("world")
}

fn acti(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

#[test]
fn nameless_bases_show_no_prompt_and_only_stop_the_ray() {
    let w = acti_world();
    let n = Names::default();
    let prompt = |id| n.activate_text(&w, id, None, false, None);
    assert_eq!(prompt(acti(LEVER)).as_deref(), Some("Activate Lever"));
    // #144: no lone "Activate" for a nameless activator or the water.
    assert_eq!(prompt(acti(NAMELESS)), None);
    assert_eq!(prompt(acti(STREAM)), None);
    assert_eq!(prompt(acti(NAMELESS_CHEST)), None);
    assert_eq!(pick_role(&w, acti(LEVER)), Some(PickRole::Activate));
    assert_eq!(pick_role(&w, acti(NAMELESS)), Some(PickRole::Occlude));
    assert_eq!(pick_role(&w, acti(NAMELESS_CHEST)), Some(PickRole::Occlude));
    // Water is not seen by the activation pick at all.
    assert_eq!(pick_role(&w, acti(STREAM)), Some(PickRole::Ignore));
    // Statics only stop the ray; a named chest is activated.
    assert_eq!(pick_role(&w, gid(fx::WALL_BASE)), Some(PickRole::Occlude));
    assert_eq!(pick_role(&w, gid(fx::CHEST_BASE)), Some(PickRole::Activate));
    assert_eq!(pick_role(&w, gid(0xFFF)), None);
}

#[test]
fn only_trees_with_an_ingredient_are_harvested() {
    let w = acti_world();
    let n = Names::default();
    let prompt = |id| n.activate_text(&w, id, None, false, None);
    assert_eq!(prompt(acti(JUNIPER)).as_deref(), Some("Harvest Juniper"));
    assert_eq!(pick_role(&w, acti(JUNIPER)), Some(PickRole::Activate));
    // #145: a named tree with nothing to harvest has no prompt.
    for tree in [ICE_VINE, SHRUB] {
        assert_eq!(prompt(acti(tree)), None);
        assert_eq!(pick_role(&w, acti(tree)), Some(PickRole::Occlude));
    }
}

fn link(door: u32) -> DoorLink {
    DoorLink {
        door: gid(door),
        position: [0.0; 3],
        rotation: [0.0; 3],
    }
}

fn plain(world: &World<'_>, base: u32) -> Option<String> {
    Names::default().activate_text(world, gid(base), None, false, None)
}

#[test]
fn inline_names_and_verbs_by_record_type() {
    let w = doors_world().expect("world");
    let n = Names::default();
    assert_eq!(n.full(&w, gid(fx::CHEST_BASE)).as_deref(), Some("Chest"));
    assert_eq!(n.full(&w, gid(fx::INN)).as_deref(), Some("The Inn"));
    assert_eq!(n.full(&w, gid(fx::WALL_BASE)), None);
    assert_eq!(
        plain(&w, fx::SWING_DOOR_BASE).as_deref(),
        Some("Open Swing Door")
    );
    assert_eq!(plain(&w, fx::CHEST_BASE).as_deref(), Some("Search Chest"));
    assert_eq!(plain(&w, fx::INNKEEPER_BASE).as_deref(), Some("Talk Hulda"));
    assert_eq!(plain(&w, fx::BOTTLE_BASE).as_deref(), Some("Take Bottle"));
    // Statics cannot be activated.
    assert_eq!(plain(&w, fx::WALL_BASE), None);
    // An open swing door closes.
    assert_eq!(
        n.activate_text(&w, gid(fx::SWING_DOOR_BASE), None, true, None)
            .as_deref(),
        Some("Close Swing Door")
    );
}

#[test]
fn load_doors_show_where_they_lead_and_locks_their_level() {
    let w = doors_world().expect("world");
    let n = Names::default();
    let door = gid(fx::LOAD_DOOR_BASE);
    // To an interior: the cell's name.
    assert_eq!(
        n.activate_text(&w, door, None, false, Some(&link(fx::INN_FRONT_DOOR)))
            .as_deref(),
        Some("Open The Inn")
    );
    // To an unnamed exterior cell: the worldspace's name.
    assert_eq!(
        n.activate_text(&w, door, None, false, Some(&link(fx::TOWN_INN_DOOR)))
            .as_deref(),
        Some("Open Town")
    );
    assert_eq!(
        n.activate_text(
            &w,
            door,
            Some(fx::CELLAR_LOCK_LEVEL),
            false,
            Some(&link(fx::CELLAR_DOOR))
        )
        .as_deref(),
        Some("Open Cellar (Locked: Adept)")
    );
}

#[test]
fn lock_levels_are_named_as_in_the_original() {
    let names: Vec<_> = [1, 25, 50, 75, 100, 255]
        .into_iter()
        .map(lock_level_name)
        .collect();
    assert_eq!(
        names,
        [
            "Novice",
            "Apprentice",
            "Adept",
            "Expert",
            "Master",
            "Requires Key"
        ]
    );
}

#[test]
fn localized_names_come_from_the_plugins_string_table() {
    let w = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Loc.esp", loc_plugin()),
    ])
    .expect("world");
    let swing: GlobalFormId = gid(fx::SWING_DOOR_BASE);
    // Without tables a localized name is unknown.
    assert_eq!(Names::default().full(&w, swing), None);
    let tables = StringTables::from_bytes(
        Some(&strings_file(&[(OAK_DOOR_ID, "Oak Door")])),
        None,
        None,
    )
    .expect("tables");
    let n = Names::from_tables(HashMap::from([(1, tables)]));
    assert_eq!(n.full(&w, swing).as_deref(), Some("Oak Door"));
    // The master's inline names are unaffected.
    assert_eq!(n.full(&w, gid(fx::CHEST_BASE)).as_deref(), Some("Chest"));
}

#[test]
fn setting_and_actor_value_texts_come_from_the_string_table() {
    // `Loc.esp` sets `sNotEnoughVendorGold` (string 8) and names the
    // Speech skill (string 9); `Doors.esm` sets `sSkillIncreased` inline.
    let gmst = |id: u32, name: &str, data: &[u8]| {
        let mut b = sub(b"EDID", &zstr(name));
        b.extend(sub(b"DATA", data));
        record(b"GMST", 0, id, &b)
    };
    let mut loc = loc_plugin();
    loc.extend(group(
        *b"GMST",
        0,
        &gmst(0x900, "sNotEnoughVendorGold", &8u32.to_le_bytes()),
    ));
    let mut avif = sub(b"EDID", &zstr("AVSpeechcraft"));
    avif.extend(sub(b"FULL", &9u32.to_le_bytes()));
    loc.extend(group(*b"AVIF", 0, &record(b"AVIF", 0, 0x901, &avif)));
    let mut doors = doors_plugin();
    doors.extend(group(
        *b"GMST",
        0,
        &gmst(0x902, "sSkillIncreased", &zstr("%s increased to %d")),
    ));
    let w = world_of(vec![("Doors.esm", doors), ("Loc.esp", loc)]).expect("world");
    let tables = StringTables::from_bytes(
        Some(&strings_file(&[
            (8, "Not enough gold. Sell?"),
            (9, "Speech"),
        ])),
        None,
        None,
    )
    .expect("tables");
    let n = Names::from_tables(HashMap::from([(1, tables)]));
    assert_eq!(
        n.setting_texts(&w, &["sNotEnoughVendorGold", "sSkillIncreased", "sNone"]),
        [
            Some("Not enough gold. Sell?".to_string()),
            Some("%s increased to %d".to_string()),
            None
        ]
    );
    assert_eq!(
        n.actor_value_names(&w, &["AVspeechcraft"]),
        [Some("Speech".to_string())]
    );
}

#[test]
fn a_sneaking_players_prompt_for_an_actor_is_spickpocket() {
    let n = Names::default();
    // No `sPickpocket` in the load order: the original's English.
    let w = doors_world().expect("world");
    assert_eq!(
        n.pickpocket_text(&w, gid(fx::INNKEEPER_BASE), gid(fx::INNKEEPER))
            .as_deref(),
        Some("Pickpocket Hulda")
    );
    // Only actors are pickpocketed.
    assert_eq!(
        n.pickpocket_text(&w, gid(fx::CHEST_BASE), gid(fx::INNKEEPER)),
        None
    );
    assert_eq!(
        n.pickpocket_text(&w, gid(fx::WALL_BASE), gid(fx::INNKEEPER)),
        None
    );
    // The load order's `sPickpocket`, read once.
    let mut doors = doors_plugin();
    let mut b = sub(b"EDID", &zstr("sPickpocket"));
    b.extend(sub(b"DATA", &zstr("Taschendiebstahl")));
    doors.extend(group(*b"GMST", 0, &record(b"GMST", 0, 0x902, &b)));
    let w = world_of(vec![("Doors.esm", doors)]).expect("world");
    let n = Names::default();
    let reads = w.settings_reads();
    for _ in 0..3 {
        assert_eq!(
            n.pickpocket_text(&w, gid(fx::INNKEEPER_BASE), gid(fx::INNKEEPER))
                .as_deref(),
            Some("Taschendiebstahl Hulda")
        );
    }
    assert_eq!(w.settings_reads(), reads + 1);
}

#[test]
fn the_prompt_of_a_place_to_wait_at_is_read_once() {
    // No `sWaitHere` in the load order: the original's English.
    let w = doors_world().expect("world");
    assert_eq!(Names::default().wait_here_text(&w), "Wait There");
    let mut doors = doors_plugin();
    let mut b = sub(b"EDID", &zstr("sWaitHere"));
    b.extend(sub(b"DATA", &zstr("Dort warten")));
    doors.extend(group(*b"GMST", 0, &record(b"GMST", 0, 0x902, &b)));
    let w = world_of(vec![("Doors.esm", doors)]).expect("world");
    let n = Names::default();
    let reads = w.settings_reads();
    for _ in 0..3 {
        assert_eq!(n.wait_here_text(&w), "Dort warten");
    }
    assert_eq!(w.settings_reads(), reads + 1);
}

#[test]
fn string_tables_load_from_the_vfs() {
    let dir = std::env::temp_dir().join(format!("sky-names-{}", std::process::id()));
    let strings = dir.join("strings");
    std::fs::create_dir_all(&strings).expect("mkdir");
    std::fs::write(
        strings.join(format!("loc_{DEFAULT_LANGUAGE}.strings")),
        strings_file(&[(OAK_DOOR_ID, "Oak Door")]),
    )
    .expect("write");
    let vfs = Vfs::builder().loose_dir(&dir).build().expect("vfs");
    let w = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Loc.esp", loc_plugin()),
    ])
    .expect("world");
    let (n, problems) = Names::load(&w, &vfs, DEFAULT_LANGUAGE);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(n.plugins(), 1);
    assert_eq!(
        n.full(&w, gid(fx::SWING_DOOR_BASE)).as_deref(),
        Some("Oak Door")
    );
}

#[test]
fn a_corpses_prompt_is_ssearch_and_its_name_or_its_templates() {
    const NAMED: u32 = 0x0100_0810;
    const FROM_TEMPLATE: u32 = 0x0100_0811;
    const NAMELESS: u32 = 0x0100_0813;
    const OWN_NAME: u32 = 0x0100_0814;
    let w = doors_world().expect("world");
    let n = Names::default();
    let at = |n: &Names, w: &World<'_>, base: u32| n.corpse_text(w, gid(base), gid(fx::INNKEEPER));
    // No `sSearch` in the load order: the original's English.
    assert_eq!(
        at(&n, &w, fx::INNKEEPER_BASE).as_deref(),
        Some("Search Hulda")
    );
    assert_eq!(at(&n, &w, fx::CHEST_BASE), None);
    // The load order's `sSearch`; an NPC with no name of its own, using
    // its template's base data (`ACBS` template flag 0x80).
    let npc = |id: u32, body: Vec<u8>| record(b"NPC_", 0, id, &body);
    let mut acbs = vec![0u8; 24];
    acbs[18] = 0x80;
    let named = npc(
        NAMED,
        [
            sub(b"EDID", &zstr("Named")),
            sub(b"ACBS", &[0; 24]),
            sub(b"FULL", &zstr("Bandit")),
        ]
        .concat(),
    );
    let templated = npc(
        FROM_TEMPLATE,
        [
            sub(b"EDID", &zstr("Templated")),
            sub(b"ACBS", &acbs),
            sub(b"TPLT", &NAMED.to_le_bytes()),
        ]
        .concat(),
    );
    // A template with no name leaves the NPC its own.
    let nameless = npc(
        NAMELESS,
        [sub(b"EDID", &zstr("Nameless")), sub(b"ACBS", &[0; 24])].concat(),
    );
    let own = npc(
        OWN_NAME,
        [
            sub(b"EDID", &zstr("OwnName")),
            sub(b"ACBS", &acbs),
            sub(b"TPLT", &NAMELESS.to_le_bytes()),
            sub(b"FULL", &zstr("Scout")),
        ]
        .concat(),
    );
    let mut plugin = tes4(0, 0, &["Doors.esm"], None);
    plugin.extend(group(
        *b"NPC_",
        0,
        &[named, templated, nameless, own].concat(),
    ));
    let mut b = sub(b"EDID", &zstr("sSearch"));
    b.extend(sub(b"DATA", &zstr("Durchsuchen")));
    plugin.extend(group(*b"GMST", 0, &record(b"GMST", 0, 0x0100_0812, &b)));
    let w = world_of(vec![("Doors.esm", doors_plugin()), ("Npc.esp", plugin)]).expect("world");
    let n = Names::default();
    assert_eq!(
        n.corpse_text(&w, acti(FROM_TEMPLATE), gid(fx::INNKEEPER))
            .as_deref(),
        Some("Durchsuchen Bandit")
    );
    assert_eq!(
        n.corpse_text(&w, acti(OWN_NAME), gid(fx::INNKEEPER))
            .as_deref(),
        Some("Durchsuchen Scout")
    );
    // The living too: the one rule.
    let of = |base| n.name_of(&w, acti(base), gid(fx::INNKEEPER));
    assert_eq!(of(FROM_TEMPLATE).as_deref(), Some("Bandit"));
    assert_eq!(of(OWN_NAME).as_deref(), Some("Scout"));
    assert_eq!(of(NAMELESS), None);
    assert_eq!(
        n.pickpocket_text(&w, acti(FROM_TEMPLATE), gid(fx::INNKEEPER))
            .as_deref(),
        Some("Pickpocket Bandit")
    );
}

#[test]
fn a_spell_tome_is_taken_and_a_book_is_read() {
    use sky_world::item_fixture::{SKILL_BOOK, TOME, iid, items_world};
    let w = items_world().expect("world");
    let n = Names::default();
    let prompt = |book, owned| n.activate_text_for(&w, iid(book), None, false, None, owned);
    let first = |text: Option<String>| {
        let text = text.expect("a prompt");
        text.split(' ').next().unwrap_or_default().to_owned()
    };
    assert_eq!(first(prompt(TOME, false)), "Take");
    assert_eq!(first(prompt(TOME, true)), "Steal");
    assert_eq!(first(prompt(SKILL_BOOK, false)), "Read");
}
