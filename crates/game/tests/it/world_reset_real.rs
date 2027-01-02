//! The world filling again on the game's own records: a potion of Bleak
//! Falls Barrow that a leveled list stands for. Needs SKYRIM_DATA.

use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;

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
