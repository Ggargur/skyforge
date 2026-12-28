//! Shouts and lines by order, and scene lines and heads (issue #514), on
//! the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it package_act_real:: -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::{Session, SessionConfig};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn skyrim(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

/// Who has summoned a creature that is still up.
fn summoners(r: &Headless) -> Vec<GlobalFormId> {
    let ai = r.session.ai().expect("ai");
    let summons = ai.driver.combat.summons();
    summons.iter().map(|s| s.caster).collect()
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

/// Lines that last as long as their files: the trial's scene waits for
/// them, and an untimed one ends only at the 60 s give-up.
fn lines_timed(c: &mut SessionConfig<FakeAudio>) {
    c.audio = Some(Box::new(FakeAudio::timed));
}

/// `MQ105`'s trial of Unrelenting Force: at stage 80 its scene has Einarth,
/// Borri and Wulfgar each shout a phantom up for the player to push.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_greybeards_shout_their_phantoms_up() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), lines_timed) else {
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

/// A quicksave while the first phantom's shout is drawing breath, loaded
/// over the running game: the shout starts over and all three still come.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_while_a_greybeard_draws_breath_has_him_shout_again() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), lines_timed) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let mq105 = skyrim(0x0002_42BA);
    assert!(rt.set_stage(mq105, 5));
    assert!(rt.set_stage(mq105, 80));
    r.until("the first at his mark", 90, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.ready_acts().count() > 0)
    });
    r.wait(30);
    r.quicksave();
    r.wait(300);
    r.quickload();
    assert_eq!(summoners(&r), [], "no phantom in the save");
    let mut seen = BTreeSet::new();
    r.until("three phantoms", 150, |s, _| {
        let ai = s.ai().expect("ai");
        let summons = ai.driver.combat.summons();
        assert!(summons.len() <= 1, "{summons:?}");
        seen.extend(summons.iter().map(|s| s.caster));
        seen.len() == 3
    });
}

/// Before the gate of the sprint trial, on the mountain.
const TRIAL_START: Vec3 = Vec3::new(55373.0, -34904.0, 23460.0);
const TRIAL_GATE: GlobalFormId = GlobalFormId(0x0003_FAFB);

/// A game at `feet` on the mountain, the trial's gate open and Wulfgar at
/// the start with his demonstration's package (`000C3A12`).
fn wulfgar_with_his_package(feet: Vec3) -> Option<(Headless, GlobalFormId)> {
    let mut r = start(Place::Spot("Tamriel", feet), |_| {})?;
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
    Some((r, wulfgar))
}

/// Wulfgar shows Whirlwind Sprint: his package (`000C3A12`) has him walk
/// to the start, turn to the marker past the gate and shout, and the
/// shout's clip carries him there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn wulfgar_sprints_by_his_package() {
    let feet = TRIAL_START + Vec3::new(250.0, 0.0, 0.0);
    let Some((mut r, wulfgar)) = wulfgar_with_his_package(feet) else {
        return;
    };
    let ai = r.session.ai().expect("ai");
    let from = ai.driver.ai.actor(wulfgar).expect("there").feet();
    r.until("the shout", 60, |s, _| {
        s.runtime()
            .is_some_and(|rt| rt.voice_recovery(wulfgar) > 0.0)
    });
    let shouted = r
        .session
        .ai()
        .expect("ai")
        .driver
        .ai
        .actor(wulfgar)
        .expect("there")
        .feet();
    r.wait(180);
    let ai = r.session.ai().expect("ai");
    let at = ai.driver.ai.actor(wulfgar).expect("there").feet();
    println!(
        "from {from} shouted {shouted} to {at}: {:.0}",
        shouted.distance(at)
    );
    assert!(
        shouted.distance(at) > 600.0,
        "carried: {}",
        shouted.distance(at)
    );
    assert!(at.y > -34_100.0, "past the gate: {at}");
    assert!(ai.driver.ai.act_pending(wulfgar).is_none(), "done");
}

/// One spoken to right after his shout went has shouted: his package is
/// done, and he does not begin again after the talk.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_talk_right_after_the_shout_does_not_have_him_shout_again() {
    let feet = TRIAL_START + Vec3::new(250.0, 0.0, 0.0);
    let Some((mut r, wulfgar)) = wulfgar_with_his_package(feet) else {
        return;
    };
    r.until("the shout", 60, |s, _| {
        s.runtime()
            .is_some_and(|rt| rt.voice_recovery(wulfgar) > 0.0)
    });
    let ai = |r: &mut Headless, heading| {
        let ai = &mut r.session.ai_mut().expect("ai").driver.ai;
        ai.talk(wulfgar, heading);
        ai.act_pending(wulfgar).is_some()
    };
    assert!(ai(&mut r, Some(0.0)), "the shout is not over yet");
    r.wait(5);
    assert!(!ai(&mut r, None), "done");
}

/// One killed while he draws breath shouts nothing and goes nowhere.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_shouter_killed_drawing_breath_does_not_shout() {
    let feet = TRIAL_START + Vec3::new(250.0, 0.0, 0.0);
    let Some((mut r, wulfgar)) = wulfgar_with_his_package(feet) else {
        return;
    };
    r.until("him at his mark", 60, |s, _| {
        let ai = s.ai().expect("ai");
        ai.driver.ai.ready_acts().count() > 0
    });
    r.wait(60);
    let rt = r.session.runtime_mut().expect("runtime");
    // A Greybeard is essential.
    rt.set_essential(wulfgar, false);
    assert!(rt.kill(wulfgar, None));
    r.wait(240);
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_dead(wulfgar));
    assert_eq!(rt.voice_recovery(wulfgar), 0.0);
}

/// Waits for a phantom that is not in `seen`, and faces it.
fn next_phantom(r: &mut Headless, seen: &mut BTreeSet<GlobalFormId>) {
    let mut who = None;
    r.until("another phantom", 150, |s, _| {
        let ai = s.ai().expect("ai");
        let summons = ai.driver.combat.summons();
        who = summons
            .iter()
            .map(|s| s.creature)
            .find(|c| !seen.contains(c));
        who.is_some()
    });
    seen.insert(who.expect("seen"));
    r.wait(120);
    let at = phantom(r).expect("the phantom");
    r.face(at + Vec3::Z * 80.0);
}

/// The player pushes the phantom faced, and its script counts it.
fn push(r: &mut Headless, hits: f32) {
    r.hold(KeyCode::KeyZ, 30);
    r.until("the hit counted", 30, |s, _| {
        s.runtime().and_then(|rt| rt.global(skyrim(0x0003_DF65))) == Some(hits)
    });
}

/// A phantom the player let go by comes back: the trial's scene repeats
/// while the quest has not reached stage 90, a save in between or not.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_missed_phantom_comes_back() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), lines_timed) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let mq105 = skyrim(0x0002_42BA);
    assert!(rt.set_stage(mq105, 5));
    assert!(rt.set_stage(mq105, 80));
    learn_force(&mut r);
    move_to(&mut r, skyrim(0x14), skyrim(0x000A_3F5A));
    let mut seen = BTreeSet::new();
    next_phantom(&mut r, &mut seen);
    next_phantom(&mut r, &mut seen);
    push(&mut r, 1.0);
    next_phantom(&mut r, &mut seen);
    push(&mut r, 2.0);
    r.quicksave();
    r.wait(300);
    r.quickload();
    next_phantom(&mut r, &mut seen);
    push(&mut r, 3.0);
    r.until("stage 90", 30, |s, _| {
        s.runtime()
            .and_then(|rt| rt.quest(mq105))
            .is_some_and(|q| q.stage >= 90)
    });
}

/// `Say` (CK wiki "Say (Procedure)"): a follower sent away says his line
/// to the player without a talk menu (`PlayerFollowerSayDismissPackage`,
/// `00101006`), and the package is done when the line is over.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_follower_says_his_line_and_his_package_is_done() {
    let Some(mut r) = start(Place::Cell("RiverwoodFaendalsHouse"), |_| {}) else {
        return;
    };
    let faendal = skyrim(0x0001_348C);
    r.until("Faendal", 30, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.actor(faendal).is_some())
    });
    r.wait(60);
    // He follows the player, and is being sent away: what the package and
    // the line ask.
    let rt = r.session.runtime_mut().expect("runtime");
    let actor = |id| ObjRef::new(form_handle(id), "Actor");
    let followers = ObjRef::new(form_handle(skyrim(0x0005_C84E)), "Faction");
    let args = vec![Value::Object(followers), Value::Int(0)];
    rt.vm_mut()
        .call_method(actor(faendal), "SetFactionRank", args);
    rt.run_ops(1_000_000);
    assert!(rt.vm_mut().set_variable(
        form_handle(skyrim(0x0007_50BA)),
        "DialogueFollowerScript",
        "::iFollowerDismiss_var",
        Value::Int(1),
    ));
    let package = sky_game::ai::load_package(r.session.world(), skyrim(0x0010_1006));
    let act = package.as_ref().and_then(|p| p.act).expect("an act");
    assert!(matches!(act.deed, sky_ai::Deed::Say(_)), "{act:?}");
    let ai = r.session.ai_mut().expect("ai");
    assert!(ai.driver.ai.set_scene_package(faendal, package));
    r.until("the act", 30, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.act_pending(faendal).is_some())
    });
    // Done, and not while he still speaks.
    let (mut spoke, mut over) = (false, false);
    r.until("the package done", 60, |s, _| {
        let pending = s
            .ai()
            .is_some_and(|ai| ai.driver.ai.act_pending(faendal).is_some());
        let saying = s.runtime().is_some_and(|rt| rt.is_saying(faendal));
        spoke |= saying && pending;
        over = !saying;
        !pending
    });
    assert!(spoke && over, "spoke {spoke}, over {over}");
    // Once: the package does not have him say it over and over.
    r.wait(600);
    let ai = r.session.ai().expect("ai");
    assert!(ai.driver.ai.act_pending(faendal).is_none());
}

/// Headtrack Player (#279): in the trial's scene the Greybeards' heads are
/// on the player, from farther than anyone looks up on his own
/// (`fAIBestHeadTrackDistance` halved indoors: 250).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_greybeards_head_follows_the_player_as_the_scene_says() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), |_| {}) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let mq105 = skyrim(0x0002_42BA);
    assert!(rt.set_stage(mq105, 5));
    assert!(rt.set_stage(mq105, 80));
    move_to(&mut r, skyrim(0x14), skyrim(0x000A_3F5A));
    let me = skyrim(0x14);
    let rt = r.session.runtime_mut().expect("runtime");
    // Borri, who only "looks at player" in this scene and says nothing.
    let greybeards = [rt.alias_ref(mq105, 34).expect("Borri")];
    let from = r.feet();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut seen = None;
    while seen.is_none() && std::time::Instant::now() < end {
        r.wait(1);
        let looks = r.session.runtime().expect("runtime").scene_looks();
        let ai = r.session.ai().expect("ai");
        seen = greybeards.iter().copied().find(|&id| {
            let far = (ai.driver.ai.actor(id)).map(|a| a.feet().distance(from));
            let look = r.scene.looks.get(&sky_game::adapt::actor_key(id));
            looks.contains(&(id, me)) && far.is_some_and(|d| d > 260.0) && look.is_some()
        });
    }
    assert!(
        seen.is_some(),
        "no far Greybeard has its head on the player"
    );
}

/// Angi loops a line until the player's shot counts (scene `000D0338`,
/// stage 62), and her next line takes its place: she never says two at
/// once.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_looping_line_is_cut_by_the_speakers_next_one() {
    let place = Place::Grid("Tamriel", (-7, -26));
    let timed = |c: &mut SessionConfig<FakeAudio>| c.audio = Some(Box::new(FakeAudio::timed));
    let Some(mut r) = start(place, timed) else {
        return;
    };
    let quest = skyrim(0x000C_AB3C);
    // Her line `000D0332`, while the script's flag is 4; the one after
    // (`000D0319`) shares its response with `000CC364`.
    let looping = |path: &str| path.contains("000d0332");
    let next = |path: &str| path.contains("000d0319") || path.contains("000cc364");
    let out = |s: &Session<FakeAudio>, which: &dyn Fn(&str) -> bool| {
        let out = &s.audio().expect("audio").out;
        let said = out.played.iter().filter(|p| which(&p.1)).count();
        let now = out.playing.values().filter(|p| which(&p.0)).count();
        (said, now)
    };
    let rt = r.session.runtime_mut().expect("runtime");
    rt.start_quest(quest);
    let scene = ObjRef::new(form_handle(skyrim(0x000D_0338)), "Scene");
    rt.vm_mut().call_method(scene, "ForceStart", Vec::new());
    r.until("her line a second time", 90, |s, _| {
        let rt = s.runtime_mut().expect("runtime");
        assert!(rt.vm_mut().set_variable(
            form_handle(quest),
            "dunArcherQuestScript",
            "::feedbackFlag_var",
            Value::Int(4),
        ));
        out(s, &looping) == (2, 1)
    });
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.set_stage(quest, 62));
    r.until("the next line", 30, |s, _| out(s, &next).1 == 1);
    assert_eq!(out(&r.session, &looping), (2, 0), "two lines at once");
}
