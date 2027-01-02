//! Magic effects that change what an actor is or holds, over the game's
//! data.

use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

use super::common::Headless;
use super::common::real::{Place, start};

const BOUND_SWORD: u32 = 0x0002_11EB;
const BOUND_BOW: u32 = 0x0002_11ED;
const BOUND_BOW_WEAPON: u32 = 0x0005_8F60;
const BOUND_SWORD_WEAPON: u32 = 0x0005_8F5F;
const BOUND_ARROW: u32 = 0x0010_B0A7;
const FLAMES: u32 = 0x0001_2FCD;
const IRON_ARROW: u32 = 0x0001_397D;
const STEEL_ARROW: u32 = 0x0001_397F;

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn act(r: &mut Headless, act: Act, frames: usize) {
    r.step(&Input {
        acts: vec![act],
        ..Input::default()
    });
    r.wait(frames);
}

/// Takes `spell` in `hand` and casts it with that hand's key.
fn cast(r: &mut Headless, spell: u32, hand: usize) {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.set_actor_value(me, "Magicka", 1000.0);
    rt.add_spell(me, id(spell));
    assert!(rt.equip_spell(me, hand, Some(id(spell))));
    let (press, release) = if hand == HAND_LEFT {
        (Act::CastLeft, Act::ReleaseLeft)
    } else {
        (Act::Cast, Act::Release)
    };
    act(r, press, 90);
    act(r, release, 90);
}

/// What the hands hold (weapon, spell), left then right.
fn hands(r: &mut Headless) -> [(Option<u32>, Option<u32>); 2] {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    let weapons = rt.inventory(me).hands;
    [HAND_LEFT, HAND_RIGHT].map(|h| {
        let spell = rt.equipped_spell(me, h);
        (
            weapons[h].map(|f| f.local_id()),
            spell.map(|f| f.local_id()),
        )
    })
}

fn count(r: &mut Headless, item: u32) -> u32 {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.item_count(me, id(item))
}

/// A bound bow comes with its arrows in place of the spell, is still
/// there after a save and a load, and goes when put away. A bound sword
/// goes when another spell takes its hand, and one can be cast into each.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn bound_weapons_are_held_for_their_time() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(120);
    cast(&mut r, BOUND_BOW, HAND_RIGHT);
    let bow = [(None, None), (Some(BOUND_BOW_WEAPON), None)];
    assert_eq!(hands(&mut r), bow);
    assert_eq!(count(&mut r, BOUND_ARROW), 100);
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(rt.is_bound_arrow(id(BOUND_ARROW)));

    r.quicksave();
    r.quickload();
    r.wait(60);
    assert_eq!(hands(&mut r), bow);

    act(&mut r, Act::Ready, 90);
    // Whether the load left them out or away, the second press puts them
    // away at the latest.
    if count(&mut r, BOUND_BOW_WEAPON) > 0 {
        act(&mut r, Act::Ready, 90);
    }
    assert_eq!(count(&mut r, BOUND_BOW_WEAPON), 0);
    assert_eq!(count(&mut r, BOUND_ARROW), 0);
    assert_eq!(hands(&mut r)[HAND_RIGHT], (None, Some(BOUND_BOW)));

    cast(&mut r, BOUND_SWORD, HAND_RIGHT);
    cast(&mut r, BOUND_SWORD, HAND_LEFT);
    assert_eq!(count(&mut r, BOUND_SWORD_WEAPON), 2);

    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_spell(me, id(FLAMES));
    rt.equip_spell(me, HAND_RIGHT, Some(id(FLAMES)));
    r.wait(10);
    assert_eq!(count(&mut r, BOUND_SWORD_WEAPON), 1);
    assert_eq!(
        hands(&mut r),
        [(Some(BOUND_SWORD_WEAPON), None), (None, Some(FLAMES))]
    );
}

/// With the spell in both hands the key's own hand gets the weapon;
/// arrows chosen for the bound bow stay on alone when it ends; and jail
/// keeps neither the weapon nor its arrows for the player.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn bound_weapons_take_the_casting_hand_and_leave_nothing_behind() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(120);
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_spell(me, id(BOUND_SWORD));
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(id(BOUND_SWORD))));
    cast(&mut r, BOUND_SWORD, HAND_LEFT);
    let left = [(Some(BOUND_SWORD_WEAPON), None), (None, Some(BOUND_SWORD))];
    assert_eq!(hands(&mut r), left);

    let world = std::sync::Arc::clone(r.session.world());
    let wear = |r: &mut Headless, arrow: u32| {
        let rt = r.session.runtime_mut().expect("a runtime");
        rt.add_item(me, id(arrow), 5);
        sky_game::inventory::equip(&*world, rt, me, id(arrow)).expect("arrows");
    };
    wear(&mut r, IRON_ARROW);
    cast(&mut r, BOUND_BOW, HAND_RIGHT);
    wear(&mut r, STEEL_ARROW);
    act(&mut r, Act::Ready, 90);
    assert_eq!(count(&mut r, BOUND_BOW_WEAPON), 0);
    let rt = r.session.runtime_mut().expect("a runtime");
    let on = rt.inventory(me).equipped;
    assert!(on.contains(&id(STEEL_ARROW)) && !on.contains(&id(IRON_ARROW)));

    cast(&mut r, BOUND_BOW, HAND_RIGHT);
    assert_eq!(count(&mut r, BOUND_BOW_WEAPON), 1);
    let rt = r.session.runtime_mut().expect("a runtime");
    let faction = rt.find_faction("CrimeFactionWhiterun").expect("faction");
    let chest = rt.crime_faction(faction).and_then(|f| f.player_inventory);
    let chest = chest.expect("an evidence chest");
    rt.send_player_to_jail(faction, true, true);
    assert_eq!(rt.item_count(chest, id(STEEL_ARROW)), 5);
    for bound in [BOUND_BOW_WEAPON, BOUND_ARROW] {
        assert_eq!(rt.item_count(chest, id(bound)), 0);
    }
    assert_eq!(count(&mut r, BOUND_BOW_WEAPON), 0);
}
