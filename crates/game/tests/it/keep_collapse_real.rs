//! The hall that falls in on Helgen's keep on the real data:
//! `HelgenHallCollapseScript` plays an animation on a movable static
//! (`ImpFortHallCollapseFX01`), which shows nothing unless such statics
//! run their models' graphs.

use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};

/// `CGHallCollapseFX`, the movable static the script plays.
const FALL: GlobalFormId = GlobalFormId(0x000C_7FA2);
/// The end of its model's path.
const MODEL: &str = "impforthallcollapsefx01.nif";
/// `MQ101KeepCollapseTriggerRef`.
const TRIGGER: &str = "000BACC8";

/// The sequences the scene was last told the fall's model plays.
fn playing(r: &Headless) -> Vec<String> {
    let told = r.scene.playing.iter().find(|(m, _)| m.ends_with(MODEL));
    told.map_or_else(Vec::new, |(_, p)| p.sequences.clone())
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hall_falls_in_and_stays_fallen_over_a_load() {
    let Some(mut r) = real::start(Place::Cell("HelgenKeep01"), |_| {}) else {
        return;
    };
    // North of the trigger's box, then into it on foot.
    r.console(&format!("player.moveto {TRIGGER} 0 400 -100"));
    r.wait(60);
    let state = |r: &Headless| r.session.runtime().expect("scripts").object_state(FALL);
    assert_eq!(state(&r), None, "fallen before the trigger");
    assert!(playing(&r).is_empty());
    r.console("player.setangle z 180");
    r.hold(KeyCode::KeyW, 45);
    // The clip takes 4.9 seconds.
    r.wait(600);
    let fallen = (state(&r), playing(&r));
    assert!(fallen.0.is_some(), "the script's event took no state");
    assert_eq!(fallen.1, ["AnimIdle02"], "not fallen");

    r.quicksave();
    r.quickload();
    r.wait(120);
    assert_eq!((state(&r), playing(&r)), fallen);
}
