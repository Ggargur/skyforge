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
    let of = |p: &str| topics.iter().find(|t| p.contains(*t)).map(|t| (*t).to_owned());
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
    assert_eq!(
        said(&r, &TOPICS),
        ["_shout01a_", "_shout01b_", "_shout03_"]
    );
}
