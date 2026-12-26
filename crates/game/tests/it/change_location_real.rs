//! The story manager's Change Location event in the running game.

use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use super::common::Headless;
use super::common::real::{Place, start};

/// `MS13BleakFallsBarrowCampfireScene`, its scene and its two bandits'
/// aliases.
const CAMPFIRE: GlobalFormId = GlobalFormId(0x0003_A17C);
const SCENE: GlobalFormId = GlobalFormId(0x0003_A17D);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

fn move_to(rt: &mut Runtime, to: GlobalFormId, x: f32) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let player = rt.player();
    let args = vec![
        Value::Object(object(to)),
        Value::Float(x),
        Value::Float(0.0),
        Value::Float(50.0),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(object(player), "MoveTo", args);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bandits_of_bleak_falls_talk_at_their_fire() {
    let Some(mut r) = start(Place::Cell("RiverwoodRiverwoodTrader"), |c| {
        c.audio = Some(Box::new(FakeAudio::timed));
        c.fly = true;
    }) else {
        return;
    };
    r.wait(60);
    assert!(!running(&mut r), "not before he goes there");
    // 1400 from the first of them, in front of the barrow's fire.
    let bandit = GlobalFormId(0x0003_9FE4);
    move_to(rt(&mut r), bandit, 1400.0);
    r.until("the campfire quest", 60, |s, _| {
        s.runtime().is_some_and(|rt| {
            rt.quest(CAMPFIRE).is_some_and(|q| q.running) && rt.scene_playing(SCENE)
        })
    });
    let bandits = [0, 1].map(|a| rt(&mut r).alias_ref(CAMPFIRE, a).expect("a bandit"));
    r.until("the bandits", 60, |s, _| {
        let at = |id| s.ai().is_some_and(|ai| ai.driver.ai.actor(id).is_some());
        bandits.into_iter().all(at)
    });
    // The scene stops its quest as it ends.
    for _ in 0..3600 {
        if !running(&mut r) {
            break;
        }
        r.wait(1);
    }
    assert!(!running(&mut r), "the scene ran to its end");
    let audio = r.session.audio().expect("audio");
    let lines = |p: &&(_, String)| p.1.contains("ms13bleakf");
    let said = audio.out.played.iter().filter(lines).count();
    assert!(said >= 3, "{said} lines");
}

fn running(r: &mut Headless) -> bool {
    rt(r).quest(CAMPFIRE).is_some_and(|q| q.running)
}
