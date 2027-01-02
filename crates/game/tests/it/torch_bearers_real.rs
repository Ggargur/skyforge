//! Torches in others' hands, and what a torch does to others. Needs
//! SKYRIM_DATA.

use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_LEFT;

use crate::common::real::{Place, start};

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
            && clips(&r.session, id).iter().any(|c| c.contains("actors/character/"))
    };
    let who = (ai.ai.actors().iter())
        .find(|a| a.pose().is_none() && person(a.reference))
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
}
