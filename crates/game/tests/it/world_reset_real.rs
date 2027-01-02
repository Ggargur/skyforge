//! The world filling again on the game's own records: an arrow taken
//! back, and a potion of Bleak
//! Falls Barrow that a leveled list stands for. Needs SKYRIM_DATA.

use sky_game::session::{Input, Pointer, PointerButton};
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// A `DummyPotion` of Bleak Falls Temple with the list
/// `LItemPotionRestoreHealth` (`XLIB`).
const POTION: GlobalFormId = GlobalFormId(0x0004_3C38);
const DUMMY: GlobalFormId = GlobalFormId(0x0006_A07E);

fn go(r: &mut Headless, cell: &str) {
    r.console(&format!("coc {cell}"));
    let to = r.session.world().interior_id(cell).expect("the cell");
    let to = SpaceKey::Interior(to);
    r.until(cell, 180, |s, _| s.space() == to && s.stands());
    r.wait(10);
}

/// What the potion's reference is now.
fn potion(r: &Headless) -> GlobalFormId {
    let rt = r.session.runtime().expect("runtime");
    rt.base_of(POTION).expect("an item")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_leveled_potion_is_rolled_taken_saved_and_lies_there_again_after_a_reset() {
    let Some(mut r) = start(Place::Cell("BleakFallsBarrow01"), |_| {}) else {
        return;
    };
    let rolled = potion(&r);
    // No item of the dummy's own: a potion of the list.
    let info = r.session.world().item_info(rolled).expect("an item");
    assert_ne!(rolled, DUMMY, "{info:?}");
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    let had = rt.item_count(player, rolled);
    let taken = rt.pick_up(POTION, player).expect("picked up");
    assert_eq!(taken.form, rolled);

    r.quicksave();
    r.quickload();
    assert_eq!(potion(&r), rolled, "the same roll after a load");
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_held(POTION), "still taken");

    go(&mut r, "WhiterunBanneredMare");
    r.session.pass_time(24.0 * 11.0);
    go(&mut r, "BleakFallsBarrow01");
    let again = potion(&r);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(!rt.is_held(POTION), "it lies there again");
    assert_eq!(rt.item_count(player, rolled), had + 1, "and is still had");
    assert!(rt.pick_up(POTION, player).is_some_and(|p| p.form == again));
}

const LONG_BOW: u32 = 0x0003_B562;
const IRON_ARROW: GlobalFormId = GlobalFormId(0x0001_397D);

fn arrows(r: &mut Headless) -> u32 {
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.item_count(player, IRON_ARROW)
}

fn button(pressed: bool) -> Input {
    Input {
        pointer: vec![Pointer::Button {
            button: PointerButton::Left,
            pressed,
        }],
        ..Input::default()
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_shot_into_the_floor_is_taken_back() {
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreachBasement"), |_| {}) else {
        return;
    };
    r.console(&format!("player.additem {LONG_BOW:08x} 1"));
    r.console(&format!("player.additem {:08x} 3", IRON_ARROW.0));
    r.console(&format!("player.equipitem {LONG_BOW:08x}"));
    r.console(&format!("player.equipitem {:08x}", IRON_ARROW.0));
    r.wait(30);
    let ahead = r.feet() + r.session.camera().forward().with_z(0.0).normalize() * 100.0;
    r.face(ahead);
    // The first press draws the bow out of its place, the next shoots.
    r.tap(KeyCode::KeyR);
    r.wait(120);
    r.step(&button(true));
    r.wait(180);
    r.step(&button(false));
    r.wait(120);
    assert_eq!(arrows(&mut r), 2, "one was shot");
    r.face(ahead);
    r.wait(30);
    let prompt = r.session.crosshair_prompt().map(str::to_owned);
    assert!(
        prompt.as_deref().is_some_and(|p| p.contains("Iron Arrow")),
        "{prompt:?}"
    );
    r.tap(KeyCode::KeyE);
    r.wait(10);
    assert_eq!(arrows(&mut r), 3, "taken back");
    assert!(
        r.session
            .crosshair_prompt()
            .is_none_or(|p| !p.contains("Arrow"))
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_barrows_boss_dead_clears_the_location() {
    // `BleakFallsBarrowLocation`, its one boss and its map marker.
    let location = GlobalFormId(0x0001_8EE9);
    let boss = GlobalFormId(0x0009_BCD6);
    let marker = GlobalFormId(0x0001_6232);
    let Some(mut r) = start(Place::Cell("BleakFallsBarrow02"), |_| {}) else {
        return;
    };
    let rt = r.session.runtime().expect("runtime");
    assert!(!rt.location_cleared(location));
    r.console(&format!("prid {:08x}", boss.0));
    r.console("kill");
    r.wait(10);
    r.quicksave();
    r.quickload();
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.location_cleared(location), "cleared, and saved so");
    assert_eq!(rt.cleared_markers(), [marker], "the map says so");
}
