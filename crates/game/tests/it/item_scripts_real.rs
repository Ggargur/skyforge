//! The scripts of an item that never lay in the world.

use sky_loadorder::GlobalFormId;

use super::common::real::{Place, start};

/// `BYOHHousePart010Room2LayoutA` and `...011Room2LayoutB`: parts the
/// drafting table makes, each of whose scripts takes the other layout
/// away as it comes into the player's inventory.
const LAYOUT_A: GlobalFormId = GlobalFormId(0x0003_0000_30B3);
const LAYOUT_B: GlobalFormId = GlobalFormId(0x0003_0000_30B4);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_crafted_house_part_runs_its_script() {
    let Some(mut r) = start(Place::Cell("RiverwoodRiverwoodTrader"), |c| c.fly = true) else {
        return;
    };
    r.wait(2);
    let player = r.session.runtime().expect("scripts").player();
    let count = |r: &super::common::Headless, item| {
        let rt = r.session.runtime().expect("scripts");
        rt.peek_inventory(player).items.get(&item).copied()
    };
    r.console("player.additem 030030b4 1");
    r.wait(2);
    assert_eq!(count(&r, LAYOUT_B), Some(1));
    r.console("player.additem 030030b3 1");
    r.until("layout B is taken", 10, |s, _| {
        s.runtime()
            .is_some_and(|rt| !rt.peek_inventory(player).items.contains_key(&LAYOUT_B))
    });
    assert_eq!(count(&r, LAYOUT_A), Some(1));
}
