//! Lines heard and read only near (issue #602), on the game's data: the
//! priestess's line of a scene that loops in Markarth from the start of
//! every game, and a speaker's own line when the player talks to it. Needs
//! a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it voices_near_real:: -- --ignored --nocapture
//! ```

use sky_audio::VoiceId;
use sky_game::audio::bank::VOICE_CATEGORY;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;
use crate::common::real::{Place, start};

const JENASSA: GlobalFormId = GlobalFormId(0x000E_1BA9);
/// Where her voice type has its generic hellos.
const HERS: [&str; 1] = ["femaledarkelf/dialoguege"];
/// `DialogueGenericHello`.
const HELLO: GlobalFormId = GlobalFormId(0x0001_42B5);
/// The responses of `T01ExaltedProtocolScene`.
const HAMALS: [&str; 3] = ["000c7004", "000c7006", "000c7007"];

fn audio(s: &Session<FakeAudio>) -> &FakeAudio {
    &s.audio().expect("audio").out
}

/// The voice line playing whose file name holds one of `names`.
fn voice_of(s: &Session<FakeAudio>, names: &[&str]) -> Option<VoiceId> {
    let a = audio(s);
    a.playing
        .iter()
        .find(|(_, p)| p.1.category == VOICE_CATEGORY && names.iter().any(|n| p.0.contains(n)))
        .map(|(&id, _)| id)
}

/// The last volume set for `voice`.
fn volume(r: &Headless, voice: VoiceId) -> Option<f32> {
    let set = &audio(&r.session).volumes;
    set.iter().rev().find(|(id, _)| *id == voice).map(|v| v.1)
}

fn subtitle(r: &mut Headless) -> Option<String> {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    hud.shown_subtitle().map(str::to_owned)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_scene_line_said_in_another_city_is_neither_heard_nor_read() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    r.until("her line", 180, |s, _| voice_of(s, &HAMALS).is_some());
    let voice = voice_of(&r.session, &HAMALS).expect("playing");
    r.wait(10);
    assert_eq!(volume(&r, voice), Some(0.0), "silent from another space");
    let shown = subtitle(&mut r);
    assert!(
        !shown.as_deref().is_some_and(|t| t.contains("Hamal")),
        "{shown:?}"
    );
}

/// `Say` with `abSpeakInPlayersHead`, from an actor in another cell.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_line_in_the_players_head_is_heard_from_another_cell() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    r.until("her voice type", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.position(JENASSA).is_some())
    });
    let object = |id, class| ObjRef::new(form_handle(id), class);
    let args = vec![
        Value::Object(object(HELLO, "Topic")),
        Value::None,
        Value::Bool(true),
    ];
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut()
        .call_method(object(JENASSA, "Actor"), "Say", args);
    r.until("her line", 60, |s, _| voice_of(s, &HERS).is_some());
    let voice = voice_of(&r.session, &HERS).expect("playing");
    r.wait(2);
    assert_eq!(audio(&r.session).playing[&voice].1.position, None);
    assert_ne!(volume(&r, voice), Some(0.0), "not silenced");
    assert!(subtitle(&mut r).is_some(), "read too");
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_speakers_own_line_is_cut_when_the_player_talks_to_it() {
    let Some(mut r) = start(Place::Cell("WhiterunDrunkenHuntsman"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    r.until("the menus", 60, |s, _| {
        s.ui_mut().is_some_and(|u| u.dialogue().is_some())
    });
    r.until("her voice type", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.position(JENASSA).is_some())
    });
    let rt = r.session.runtime_mut().expect("runtime");
    rt.say_by_order(JENASSA, HELLO, None).expect("queued");
    r.until("her own line", 30, |s, _| voice_of(s, &HERS).is_some());
    let own = voice_of(&r.session, &HERS).expect("saying it");
    r.wait(2);
    assert_eq!(volume(&r, own), Some(1.0), "heard beside its speaker");
    r.until("the talk", 30, |s, _| s.talk_to(JENASSA));
    r.wait(2);
    assert!(audio(&r.session).stopped.contains(&own), "cut");
    let voices = audio(&r.session)
        .playing
        .values()
        .filter(|p| p.1.category == VOICE_CATEGORY)
        .count();
    assert!(voices <= 1, "one voice from one mouth: {voices}");
    assert!(
        !r.session.runtime().expect("runtime").is_saying(JENASSA),
        "the line is over in the runtime too"
    );
}
