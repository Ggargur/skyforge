//! Voices that were missing (#516), on the real data. Needs `SKYRIM_DATA`.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it voices_spoken_real:: -- --ignored --nocapture
//! ```

use sky_game::audio::fake::FakeAudio;
use sky_game::keys::KeyAction;
use sky_game::session::Input;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The voice lines played whose file name holds one of `topics`, in order.
fn said(r: &Headless, topics: &[&str]) -> Vec<String> {
    let audio = &r.session.audio().expect("audio").out;
    let paths = audio.played.iter().map(|(_, p)| p.to_ascii_lowercase());
    let of = |p: &str| {
        topics
            .iter()
            .find(|t| p.contains(*t))
            .map(|t| (*t).to_owned())
    };
    paths.filter_map(|p| of(&p)).collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_says_as_many_words_as_the_shout_uses() {
    let timed = |c: &mut sky_game::session::SessionConfig<FakeAudio>| {
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), timed) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let shout = rt.find_shout("UnrelentingForceShout").expect("the shout");
    for w in shout.words.iter().filter_map(|w| w.word) {
        assert!(rt.unlock_word(w));
    }
    let me = rt.player();
    assert!(rt.equip_shout(me, shout.id));
    // `VoicePowers`' topics: `VPSS`, `VPSL`, `VPES`, `VPEL`.
    const TOPICS: [&str; 4] = ["_shout01a_", "_shout01b_", "_shout02_", "_shout03_"];
    // A tap: the one word.
    r.step(&Input::action(KeyAction::Shout(true)));
    r.step(&Input::action(KeyAction::Shout(false)));
    r.wait(90);
    assert_eq!(said(&r, &TOPICS), ["_shout01a_"]);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_voice_recovery(me, 0.0);
    // Held for all three: the first word, then the other two.
    r.step(&Input::action(KeyAction::Shout(true)));
    r.wait(240);
    assert_eq!(said(&r, &TOPICS), ["_shout01a_", "_shout01b_", "_shout03_"]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_blade_swung_near_is_remarked_on_once() {
    let timed = |c: &mut sky_game::session::SessionConfig<FakeAudio>| {
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), timed) else {
        return;
    };
    r.wait(60);
    let me = r.session.runtime().expect("runtime").player();
    let who = r.session.ai().expect("ai").driver.ai.actors()[0].reference;
    assert_ne!(who, me);
    // Beside her, in her sight.
    let ai = r.session.ai_mut().expect("ai");
    let near = ai.driver.ai.actor(who).expect("one").feet();
    let feet = r.feet();
    let ai = r.session.ai_mut().expect("ai");
    ai.driver.ai.teleport(
        who,
        feet + (near - feet).normalize_or(glam::Vec3::X) * 120.0,
    );
    // Their hellos over.
    r.wait(900);
    let heard = r.session.audio().expect("audio").out.played.len();
    let rt = r.session.runtime().expect("runtime");
    rt.remark_on_player(sky_runtime::remarks::Deed::Swing);
    rt.remark_on_player(sky_runtime::remarks::Deed::Swing);
    r.wait(120);
    // Their hellos are said; the one voice after the two swings is the
    // remark, whose words `DialogueGenericSwingMelee` shares.
    let played = &r.session.audio().expect("audio").out.played[heard..];
    let voices = played
        .iter()
        .filter(|(_, p)| p.to_ascii_lowercase().starts_with("sound/voice/"))
        .count();
    assert_eq!(voices, 1, "{played:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_body_is_seen_once_and_looked_into() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(120);
    let actors: Vec<_> = {
        let ai = r.session.ai().expect("ai");
        ai.driver.ai.actors().iter().map(|a| a.reference).collect()
    };
    let dead = actors[0];
    r.console(&format!("{:08x}.kill", dead.0));
    r.until("somebody sees it", 60, |s, _| {
        let ai = &s.ai().expect("ai").driver.ai;
        actors.iter().any(|&a| a != dead && ai.on_detour(a))
    });
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.unfound_bodies().is_empty(), "found once");
    // A load starts over: nobody is left looking.
    r.quicksave();
    r.quickload();
    let ai = &r.session.ai().expect("ai").driver.ai;
    assert!(actors.iter().all(|&a| !ai.on_detour(a)));
}
