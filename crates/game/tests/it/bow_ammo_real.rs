//! What a bow puts on by itself, on the game's own records. Needs
//! SKYRIM_DATA.

use std::sync::Arc;

use sky_game::combat::{Combat, CombatConfig};
use sky_game::inventory::{equip, unequip};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_world::World;

const LONG_BOW: u64 = 0x3B562;
const IRON_ARROW: u64 = 0x1397D;
const STEEL_ARROW: u64 = 0x1397F;
/// `Dawnguard.esm`'s crossbow and its steel bolt.
const CROSSBOW: u32 = 0x801;
const STEEL_BOLT: u32 = 0xBB3;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bow_takes_the_weakest_arrows_and_the_players_choice_stays() {
    let dir = std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA");
    let plugins = ["Skyrim.esm", "Update.esm", "Dawnguard.esm"];
    let world = Arc::new(World::open(&dir, &plugins).expect("world"));
    let db = &*world;
    let (crossbow, bolt) = (
        GlobalFormId::new(2, CROSSBOW),
        GlobalFormId::new(2, STEEL_BOLT),
    );
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    let mut combat = Combat::new(CombatConfig::default());
    let me = rt.player();
    let (bow, iron, steel) = (
        GlobalFormId(LONG_BOW),
        GlobalFormId(IRON_ARROW),
        GlobalFormId(STEEL_ARROW),
    );
    let on = |rt: &mut Runtime, f| rt.inventory(me).equipped.contains(&f);
    rt.add_item(me, bow, 1);
    rt.add_item(me, iron, 2);
    rt.add_item(me, steel, 3);
    rt.add_item(me, crossbow, 1);
    equip(db, &mut rt, me, bow).expect("bow");
    assert!(on(&mut rt, iron) && !on(&mut rt, steel), "the weakest");
    // The crossbow takes no arrows.
    equip(db, &mut rt, me, crossbow).expect("crossbow");
    assert!(
        !on(&mut rt, bolt) && on(&mut rt, iron),
        "no bolt: left as it is"
    );
    rt.add_item(me, bolt, 1);
    equip(db, &mut rt, me, crossbow).expect("crossbow");
    assert!(on(&mut rt, bolt) && !on(&mut rt, iron), "bolts only");
    // A choice stays through equipping the bow again.
    equip(db, &mut rt, me, bow).expect("bow");
    equip(db, &mut rt, me, steel).expect("steel");
    unequip(&mut rt, me, bow);
    equip(db, &mut rt, me, bow).expect("bow");
    assert!(on(&mut rt, steel) && !on(&mut rt, iron), "chosen");

    // The last of a kind gone (shot, dropped, sold): the weakest left.
    equip(db, &mut rt, me, iron).expect("iron");
    combat.sync_player(db, &mut rt);
    rt.remove_item(me, iron, 2);
    combat.sync_player(db, &mut rt);
    assert!(on(&mut rt, steel), "the steel ones now");
    // Stored or sold: the menu takes them off before they go.
    rt.add_item(me, iron, 1);
    equip(db, &mut rt, me, iron).expect("iron");
    combat.sync_player(db, &mut rt);
    unequip(&mut rt, me, iron);
    rt.remove_item(me, iron, 1);
    combat.sync_player(db, &mut rt);
    assert!(on(&mut rt, steel), "after a sale");
    // Taken off by hand, they stay off until the draw.
    unequip(&mut rt, me, steel);
    combat.sync_player(db, &mut rt);
    assert!(!on(&mut rt, steel), "off");
    combat.player_arm(db, &mut rt);
    assert!(on(&mut rt, steel), "at the draw");
    combat.player_draw(&rt).expect("draws");

    // Arrows picked up with the bow in hand: at the draw.
    rt.remove_item(me, steel, 3);
    combat.sync_player(db, &mut rt);
    assert!(combat.player_draw(&rt).is_err(), "none");
    rt.add_item(me, iron, 1);
    combat.player_arm(db, &mut rt);
    combat.player_draw(&rt).expect("draws again");

    // Another game loaded: what ran out in the old one puts nothing on.
    rt.remove_item(me, iron, 1);
    rt.add_item(me, steel, 1);
    combat.loaded();
    combat.sync_player(db, &mut rt);
    assert!(!on(&mut rt, steel));

    // Anyone else keeps what it was given.
    let her = GlobalFormId(0x1A6A4);
    for f in [bow, iron, steel] {
        rt.add_item(her, f, 1);
    }
    equip(db, &mut rt, her, bow).expect("bow");
    assert!(
        !rt.inventory(her).equipped.contains(&iron) && !rt.inventory(her).equipped.contains(&steel)
    );
}
