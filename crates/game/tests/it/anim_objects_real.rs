//! The objects idles put in hands, over the game's data: Whiterun's
//! woodchopping block and Sigurd, whose day starts there
//! (`WhiterunSigurdChopWood8x8`, from 8).

use glam::Vec3;
use sky_game::adapt::actor_key;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

use super::common::Headless;
use super::common::real::{Place, start};

const SIGURD: u32 = 0x000C_DD73;
/// `WoodChoppingBlock` 000CDD7A, a little to its side.
const BLOCK: Vec3 = Vec3::new(23_700.0, -8_305.0, -3_380.0);

fn holds(r: &Headless) -> Vec<String> {
    let key = actor_key(GlobalFormId::new(0, SIGURD));
    r.scene.held.get(&key).cloned().unwrap_or_default()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn sigurd_holds_his_axe_at_the_block_and_again_after_a_load() {
    let Some(mut r) = start(Place::Spot("WhiterunWorld", BLOCK), |_| {}) else {
        return;
    };
    r.session.console("set gamehour to 9");
    let held = |m: &str| {
        let m = m.to_owned();
        move |_: &mut Session<FakeAudio>, s: &RecordingScene| {
            let key = actor_key(GlobalFormId::new(0, SIGURD));
            s.held
                .get(&key)
                .is_some_and(|h| h.iter().any(|p| p.contains(&m)))
        }
    };
    r.until("his axe", 90, held("animobjectaxe"));
    r.until("the split logs", 30, held("animobjectchopwoodleft"));
    r.quicksave();
    r.quickload();
    r.until("his axe after the load", 90, held("animobjectaxe"));
    // Loaded over the running game and killed: nothing is left in the hand.
    r.session.console("prid 000CDD73");
    println!("{}", r.session.console("kill"));
    r.wait(10);
    assert!(holds(&r).is_empty(), "the dead hold {:?}", holds(&r));
    r.quickload();
    r.until("his axe once alive again", 90, held("animobjectaxe"));
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_disabled(GlobalFormId::new(0, SIGURD), true);
    r.wait(10);
    assert!(holds(&r).is_empty(), "disabled, holds {:?}", holds(&r));
}
