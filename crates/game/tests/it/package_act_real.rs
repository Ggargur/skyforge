//! Shouts by order (issue #514), on the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it package_act_real:: -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn skyrim(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

/// Where the phantom of the summon under way stands.
fn phantom(r: &Headless) -> Option<Vec3> {
    let ai = r.session.ai()?;
    let creature = ai.driver.combat.summons().first()?.creature;
    Some(ai.driver.ai.actor(creature)?.feet())
}

/// The player learns Unrelenting Force and holds it.
fn learn_force(r: &mut Headless) {
    let rt = r.session.runtime_mut().expect("runtime");
    let shout = rt.find_shout("UnrelentingForceShout").expect("the shout");
    for w in shout.words.iter().filter_map(|w| w.word) {
        assert!(rt.unlock_word(w));
    }
    let me = rt.player();
    assert!(rt.equip_shout(me, shout.id));
}

/// Puts `who` on `marker` (`ObjectReference.MoveTo`).
fn move_to(r: &mut Headless, who: GlobalFormId, marker: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![Value::Object(object(marker))];
    rt.vm_mut().call_method(object(who), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// `MQ105`'s trial of Unrelenting Force: at stage 80 its scene has Einarth,
/// Borri and Wulfgar each shout a phantom up for the player to push.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_greybeards_shout_their_phantoms_up() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), |_| {}) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let mq105 = skyrim(0x0002_42BA);
    // 5 makes the Greybeards friends of the player.
    assert!(rt.set_stage(mq105, 5));
    assert!(rt.set_stage(mq105, 80));
    learn_force(&mut r);
    // The shout's target marker: in front of each phantom.
    move_to(&mut r, skyrim(0x14), skyrim(0x000A_3F5A));
    let mut seen = BTreeSet::new();
    r.until("the first phantom", 90, |s, _| {
        let ai = s.ai().expect("ai");
        !ai.driver.combat.summons().is_empty()
    });
    r.wait(120);
    let at = phantom(&r).expect("the phantom");
    seen.insert(r.session.ai().expect("ai").driver.combat.summons()[0].caster);
    r.face(at + Vec3::Z * 80.0);
    // Two words: the script counts that push and no other.
    r.hold(KeyCode::KeyZ, 30);
    // `MQ105TargetsHit`, counted by the phantom's script.
    let hits = skyrim(0x0003_DF65);
    r.until("the hit counted", 30, |s, _| {
        s.runtime().and_then(|rt| rt.global(hits)) > Some(0.0)
    });
    // The scene goes on to the other two.
    r.until("three phantoms", 150, |s, _| {
        let ai = s.ai().expect("ai");
        seen.extend(ai.driver.combat.summons().iter().map(|s| s.caster));
        seen.len() == 3
    });
}

/// Before the gate of the sprint trial, on the mountain.
const TRIAL_START: Vec3 = Vec3::new(55373.0, -34904.0, 23460.0);
const TRIAL_GATE: GlobalFormId = GlobalFormId(0x0003_FAFB);

/// Wulfgar shows Whirlwind Sprint: his package (`000C3A12`) has him walk
/// to the start, turn to the marker past the gate and shout, and the
/// shout's clip carries him there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn wulfgar_sprints_by_his_package() {
    let feet = TRIAL_START + Vec3::new(250.0, 0.0, 0.0);
    let Some(mut r) = start(Place::Spot("Tamriel", feet), |_| {}) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let mq105 = skyrim(0x0002_42BA);
    assert!(rt.set_stage(mq105, 5));
    let wulfgar = rt.alias_ref(mq105, 36).expect("Wulfgar");
    let me = rt.player();
    rt.activate(TRIAL_GATE, Some(me));
    move_to(&mut r, wulfgar, skyrim(0x000C_3A10));
    r.until("Wulfgar on the mountain", 30, |s, _| {
        let ai = s.ai().expect("ai");
        ai.driver.ai.actor(wulfgar).is_some()
    });
    r.wait(240);
    let package = sky_game::ai::load_package(r.session.world(), skyrim(0x000C_3A12));
    let ai = r.session.ai_mut().expect("ai");
    assert!(ai.driver.ai.set_scene_package(wulfgar, package));
    let from = ai.driver.ai.actor(wulfgar).expect("there").feet();
    r.until("the shout", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.voice_recovery(wulfgar) > 0.0)
    });
    let shouted = r.session.ai().expect("ai").driver.ai.actor(wulfgar).expect("there").feet();
    r.wait(180);
    let ai = r.session.ai().expect("ai");
    let at = ai.driver.ai.actor(wulfgar).expect("there").feet();
    println!("from {from} shouted {shouted} to {at}: {:.0}", shouted.distance(at));
    assert!(shouted.distance(at) > 600.0, "carried: {}", shouted.distance(at));
    assert!(at.y > -34_100.0, "past the gate: {at}");
    assert!(ai.driver.ai.act_pending(wulfgar).is_none(), "done");
}
