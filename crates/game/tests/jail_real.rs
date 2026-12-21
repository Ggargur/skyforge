//! Going to Whiterun's jail over the vanilla masters: the sentence by the
//! bounty, the evidence chest, the Dragonsreach dungeon, the bed that
//! serves it and the release at the jail marker (the prisoner's clothes
//! and the gear worn again), and an escape. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release --test jail_real -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::combat::Combat;
use sky_game::crime::{Law, LawEvent};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::crime::{CrimeEvent, GOLD};
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];
const IRON_SWORD: u32 = 0x12EB7;
const IRON_ARMOR: u32 = 0x12E49;
const DT: f32 = 1.0 / 60.0;

/// The faction's evidence chest and what the jail does with the player.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_jails_the_player_sentences_it_by_its_bounty_and_lets_it_out() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    rt.start_new_game().ok();
    let me = rt.player();
    let faction = rt.find_faction("CrimeFactionWhiterun").expect("faction");
    let def = rt.crime_faction(faction).expect("crime data");
    let (chest, stolen) = (
        def.player_inventory.expect("an evidence chest"),
        def.stolen_goods.expect("a stolen goods container"),
    );
    eprintln!("evidence chest {chest:?}, stolen goods {stolen:?}");
    let dungeon = world
        .interior_id("WhiterunDragonsreachBasement")
        .expect("the dungeon");
    // The player: a sword it stole, its armor, some gold; 340 of bounty.
    let (sword, armor, gold) = (
        GlobalFormId::new(0, IRON_SWORD),
        GlobalFormId::new(0, IRON_ARMOR),
        GlobalFormId::new(0, GOLD),
    );
    let owner = GlobalFormId::new(0, 0xDDD);
    rt.add_item(owner, sword, 1);
    rt.transfer_stolen(owner, me, sword, 1);
    rt.add_item(me, armor, 1);
    assert!(rt.set_equipped(me, armor, true));
    rt.add_item(me, gold, 75);
    rt.mod_crime_gold(faction, 300, true);
    rt.mod_crime_gold(faction, 40, false);
    rt.advance_skill(me, "onehanded", 20.0);
    let xp = rt.skill_xp("onehanded");
    assert!(xp > 0.0, "some progress to lose");

    let mut law = Law::default();
    let mut combat = Combat::default();
    rt.send_player_to_jail(faction, true, true);
    let s = rt.sentence().expect("a sentence");
    // 340 gold over iCrimeDaysInPrisonMod (100), rounded up.
    assert_eq!(s.days, 4, "{s:?}");
    assert_eq!(rt.item_count(me, gold), 75, "gold stays");
    assert_eq!(rt.item_count(me, armor) + rt.item_count(me, sword), 0);
    assert_eq!(rt.item_count(chest, armor), 1);
    assert_eq!(rt.item_count(stolen, sword), 1);
    // Dressed as Whiterun dresses its prisoners.
    let outfit = def.jail_outfit.expect("a jail outfit");
    let clothes = rt.sentence().expect("serving").outfit.clone();
    eprintln!("jail outfit {outfit:?}: {clothes:?}");
    assert!(!clothes.is_empty(), "the outfit gave something");
    let worn = rt.inventory(me).equipped;
    assert!(!worn.contains(&armor), "{worn:?}");
    for &(form, n) in &clothes {
        assert!(worn.contains(&form), "{form:?} is worn");
        assert_eq!(rt.item_count(me, form), n);
    }
    assert_eq!(rt.days_in_jail(), 0);
    let events = law.update(&mut rt, &mut combat, None, DT);
    let arrival = events
        .iter()
        .find_map(|e| match e {
            LawEvent::Jail { arrival, .. } => *arrival,
            _ => None,
        })
        .expect("through the marker");
    assert_eq!(world.reference_cell(arrival.destination), Some(dungeon));
    // In the dungeon, asleep: served.
    law.serve(&mut rt, Some(dungeon), false, DT);
    assert_eq!(rt.sentence().expect("held").cell, Some(dungeon));
    law.serve(&mut rt, Some(dungeon), true, DT);
    let events = law.update(&mut rt, &mut combat, Some(dungeon), DT);
    let (days, lost, release) = events
        .iter()
        .find_map(|e| match e {
            LawEvent::Released {
                days,
                lost,
                release,
                ..
            } => Some((*days, lost.clone(), *release)),
            _ => None,
        })
        .expect("released");
    eprintln!("served {days} days, lost the progress of {lost:?}");
    assert_eq!(days, 4);
    // Four days of seven: 72/7 rounded up, eleven of the eighteen skills.
    assert_eq!(lost.len(), 11);
    let release = release.expect("a marker to be let out at");
    assert_eq!(release.destination, release.door);
    assert!(matches!(
        world.cell_space(world.reference_cell(release.door).expect("placed")),
        Some(sky_world::CellSpace::Exterior { .. })
    ));
    assert_eq!(
        rt.item_count(me, armor),
        1,
        "the evidence chest gave it back"
    );
    assert_eq!(rt.item_count(me, sword), 0, "the stolen sword did not");
    assert!(rt.inventory(me).equipped.contains(&armor), "worn again");
    for &(form, _) in &clothes {
        assert_eq!(rt.item_count(me, form), 0, "the prisoner's clothes went");
    }
    assert_eq!(rt.days_in_jail(), 4);
    assert_eq!(rt.crime_gold(faction).total(), 0);
    assert_eq!(
        rt.skill_xp("onehanded") == 0.0,
        lost.contains(&"onehanded"),
        "{xp}"
    );

    // A second arrest, and out of the cell instead.
    rt.mod_crime_gold(faction, 50, false);
    rt.send_player_to_jail(faction, true, true);
    law.update(&mut rt, &mut combat, None, DT);
    law.serve(&mut rt, Some(dungeon), false, DT);
    for _ in 0..90 {
        law.serve(&mut rt, None, false, DT);
    }
    let events = rt.take_crime_events();
    assert!(
        events.contains(&CrimeEvent::Escaped { faction, gold: 100 }),
        "{events:?}"
    );
    assert_eq!(rt.crime_gold(faction).total(), 150);
    assert_eq!(
        rt.item_count(chest, armor),
        1,
        "its things stay in the chest"
    );
}
