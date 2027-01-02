//! Torches in others' hands, and what a torch does to others. Needs
//! SKYRIM_DATA.

use glam::Vec3;
use sky_ai::furniture::MarkerUse;
use sky_game::audio::fake::FakeAudio;
use sky_game::combat::Difficulty;
use sky_game::session::{Input, Pointer, PointerButton, Session};
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_LEFT;
use winit::keyboard::KeyCode;

use crate::common::real::{Place, start};
use crate::traps_real::Walker;

const TORCH: GlobalFormId = GlobalFormId(0x0001_D4EC);

fn clips(s: &Session<FakeAudio>, actor: GlobalFormId) -> Vec<String> {
    let driver = &s.ai().expect("ai").driver;
    let graph = driver.animator(actor).expect("its graph");
    graph
        .clips()
        .iter()
        .filter_map(|c| graph.project().animation_path(c.animation))
        .map(|p| p.to_ascii_lowercase())
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_who_carries_a_torch_takes_it_out_at_night_and_puts_it_away() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -12)), |_| {}) else {
        return;
    };
    r.console("set timescale to 0");
    r.console("set gamehour to 12");
    r.until("someone by", 60, |s, _| {
        s.ai().is_some_and(|a| !a.driver.ai.actors().is_empty())
    });
    // An idle person of a race that holds torches, given one.
    let ai = &r.session.ai().expect("ai").driver;
    let person = |id| {
        ai.animator(id).is_some()
            && clips(&r.session, id)
                .iter()
                .any(|c| c.contains("actors/character/"))
    };
    let afoot = |a: &sky_ai::AiActor| a.pose().is_none_or(|p| p.0 == MarkerUse::Stand);
    let who = (ai.ai.actors().iter())
        .find(|a| afoot(a) && person(a.reference))
        .map(|a| a.reference)
        .expect("a person");
    r.console(&format!("{:08x}.additem 1d4ec 1", who.0));
    r.wait(400);
    assert!(r.session.torch_of(who).is_none(), "by day");
    r.console("set gamehour to 23");
    r.until("the torch out", 20, |s, _| s.torch_of(who).is_some());
    r.wait(120);
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.equipped_item_type(who, HAND_LEFT), 11);
    assert_eq!(rt.item_count(who, TORCH), 1);
    let playing = clips(&r.session, who);
    assert!(playing.iter().any(|c| c.contains("/tor_")), "{playing:?}");
    r.console("set gamehour to 12");
    r.until("the torch away", 20, |s, _| s.torch_of(who).is_none());
    r.wait(120);
    let rt = r.session.runtime().expect("runtime");
    assert_ne!(rt.equipped_item_type(who, HAND_LEFT), 11);
    let playing = clips(&r.session, who);
    assert!(!playing.iter().any(|c| c.contains("/tor_")), "{playing:?}");
    // One a script or the console equips is held by day too.
    r.console(&format!("{:08x}.equipitem 1d4ec", who.0));
    r.until("the equipped torch", 20, |s, _| s.torch_of(who).is_some());
}

/// `TrapOilPool01` at the north end of the row of `BleakFallsBarrow01`.
const POOL: GlobalFormId = GlobalFormId(0x0009_B0E6);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_torch_bash_lights_the_oil() {
    let start = Vec3::new(7320.0, -8000.0, -2540.0);
    let Some(mut w) = Walker::cell("BleakFallsBarrow01", start, 270.0, 60, Difficulty::Adept)
    else {
        return;
    };
    w.r.console("player.additem 1d4ec 1");
    w.r.console("player.equipitem 1d4ec");
    w.r.tap(KeyCode::KeyR);
    w.r.wait(150);
    w.run(1.0);
    let stage = |w: &Walker| {
        let rt = w.r.session.runtime().expect("runtime");
        rt.destruction_stage(POOL)
    };
    assert_eq!(stage(&w), -1);
    // The player's `TorchBashPerk` puts `TorchBashFireSpell` on a bash
    // while the torch is out.
    let rt = w.r.session.runtime().expect("runtime");
    let bash = sky_records::perk::entry_point::APPLY_BASHING_SPELL;
    let spells = rt.perk_spells(rt.player(), bash, [None, None]);
    assert!(spells.contains(&GlobalFormId(0x000F_EAAB)), "{spells:?}");
    // Block, then attack: a bash.
    let button = |button, pressed| Input {
        pointer: vec![Pointer::Button { button, pressed }],
        ..Input::default()
    };
    w.r.step(&button(PointerButton::Right, true));
    w.run(0.5);
    w.r.step(&button(PointerButton::Left, true));
    w.r.step(&button(PointerButton::Left, false));
    w.run(2.0);
    assert!(stage(&w) >= 0, "the oil burns: {}", stage(&w));
}
