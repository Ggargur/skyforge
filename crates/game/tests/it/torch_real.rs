//! A torch in the player's hand: held, lit, burning down and saved. Needs
//! SKYRIM_DATA.

use sky_game::audio::fake::FakeAudio;
use sky_game::session::{Input, Pointer, PointerButton, Session};
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use winit::keyboard::KeyCode;

use crate::common::real::{Place, start};

const TORCH: GlobalFormId = GlobalFormId(0x0001_D4EC);

fn carried(s: &Session<FakeAudio>) -> u32 {
    let rt = s.runtime().expect("runtime");
    rt.item_count(rt.player(), TORCH)
}

fn clips(s: &Session<FakeAudio>) -> Vec<String> {
    let graph = s.ai().and_then(|a| a.driver.player_graph());
    let g = graph.expect("the player's graph");
    g.clips()
        .iter()
        .filter_map(|c| g.project().animation_path(c.animation))
        .map(|p| p.to_ascii_lowercase())
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_torch_is_held_lit_burns_down_and_is_saved() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    r.until("the player's graph", 60, |s, _| {
        s.ai().is_some_and(|a| a.driver.player_graph().is_some())
    });
    r.console("player.additem 1d4ec 2");
    r.console("player.equipitem 1d4ec");
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.equipped_item_type(rt.player(), HAND_LEFT), 11);
    r.wait(5);
    assert!(r.session.torch_in_hand().is_none(), "put away");
    r.tap(KeyCode::KeyR);
    r.wait(150);
    let light = r.session.torch_in_hand().expect("its light");
    assert_eq!(light.radius, 512.0);
    let playing = clips(&r.session);
    assert!(playing.iter().any(|c| c.contains("/tor_")), "{playing:?}");
    // The left button blocks with the torch and nothing in the right hand.
    let button = |pressed| Input {
        pointer: vec![Pointer::Button {
            button: PointerButton::Right,
            pressed,
        }],
        ..Input::default()
    };
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.equipped_item_type(rt.player(), HAND_RIGHT), 0);
    r.step(&button(true));
    r.wait(5);
    assert!(r.session.player_blocks());
    r.step(&button(false));
    r.wait(5);
    assert!(!r.session.player_blocks());
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.torch_burned() > 0.0);
    rt.burn_torch(100.0, 240.0);
    r.quicksave();
    let saved = r.session.runtime().expect("runtime").torch_burned();
    // Burnt out: one fewer, the next in the hand.
    r.session
        .runtime_mut()
        .expect("runtime")
        .burn_torch(139.0 - saved + 100.0, 240.0);
    r.until("the torch to burn out", 60, |s, _| carried(s) == 1);
    assert!(r.session.torch_in_hand().is_some());
    r.quickload();
    let rt = r.session.runtime().expect("runtime");
    assert!((rt.torch_burned() - saved).abs() < 0.5, "{saved}");
    assert_eq!(carried(&r.session), 2);
    // Out with the weapons, and away with them again.
    if r.session.torch_in_hand().is_none() {
        r.tap(KeyCode::KeyR);
        r.wait(150);
    }
    assert!(r.session.torch_in_hand().is_some());
    // A shield takes its place and gives it up again, weapons out.
    let torch_pose = |s: &Session<FakeAudio>| clips(s).iter().any(|c| c.contains("/tor_"));
    r.console("player.additem 12eb6 1");
    r.console("player.equipitem 12eb6");
    r.wait(150);
    assert!(r.session.torch_in_hand().is_none());
    assert!(!torch_pose(&r.session), "{:?}", clips(&r.session));
    r.console("player.equipitem 1d4ec");
    r.wait(150);
    assert!(r.session.torch_in_hand().is_some());
    assert!(torch_pose(&r.session), "{:?}", clips(&r.session));
    r.tap(KeyCode::KeyR);
    r.wait(150);
    assert!(r.session.torch_in_hand().is_none());
}
