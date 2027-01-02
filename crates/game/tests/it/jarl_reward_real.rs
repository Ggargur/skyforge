//! The Jarl's orders and reward, and Farengar's errand (issue #288), on the
//! real data, from the console to just before each.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it jarl_reward_real:: -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
const MQ103: GlobalFormId = GlobalFormId(0x000D_0800);
const SCENE2: GlobalFormId = GlobalFormId(0x000D_50F3);
const IRILETH_SCENE: GlobalFormId = GlobalFormId(0x000D_5323);
const BRIEFING: GlobalFormId = GlobalFormId(0x000D_50F6);
const JARL: GlobalFormId = GlobalFormId(0x0001_A677);
const FARENGAR: GlobalFormId = GlobalFormId(0x0001_A67E);
const PLAYER: GlobalFormId = GlobalFormId(0x14);
/// The Jarl's light and heavy reward at level 1 (`LItemArmorCuirass*Reward`).
const CUIRASSES: [GlobalFormId; 2] = [GlobalFormId(0x0001_3ED8), GlobalFormId(0x000F_6F26)];
const BLEAK_FALLS_MARKER: GlobalFormId = GlobalFormId(0x0001_6232);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

/// A game in Dragonsreach before the throne, the errand to the Jarl done
/// as far as the talk that ends at stage 110, which the console sets.
fn at_the_throne() -> Option<Headless> {
    let mut r = start(Place::Cell("WhiterunDragonsreach"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    })?;
    // Within the Jarl's greeting distance of the throne (500 units).
    r.console("player.moveto 00080D12 0 -250 0");
    r.wait(120);
    r.console("setstage MQ102A 10");
    r.console("setstage MQ102 30");
    r.console("setstage MQ102 110");
    Some(r)
}

/// Steps until `done`, taking the first answer of any talk, or leaving it
/// with Tab once `leave` says so.
fn play(
    r: &mut Headless,
    what: &str,
    leave: impl Fn(&mut Runtime) -> bool,
    done: impl Fn(&mut Runtime) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(150);
    let mut frames = 0;
    while !done(rt(r)) {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
        frames += 1;
        if frames % 240 == 0 && rt(r).dialogue_with().is_some() {
            let tab = leave(rt(r));
            r.tap(if tab { KeyCode::Tab } else { KeyCode::Enter });
        }
    }
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_jarl_gives_his_orders_and_the_reward() {
    let Some(mut r) = at_the_throne() else {
        return;
    };
    // Irileth is sent off while the scene she stands in still plays.
    play(
        &mut r,
        "her orders",
        |_| false,
        |rt| rt.scene_phase(IRILETH_SCENE).is_some(),
    );
    assert!(rt(&mut r).scene_phase(SCENE2).is_some());
    r.quicksave();
    r.quickload();
    play(
        &mut r,
        "the reward",
        |_| false,
        |rt| !rt.quest(MQ102).expect("MQ102").running && rt.dialogue_with().is_none(),
    );
    let rt = rt(&mut r);
    let old = rt.quest(MQ102).expect("MQ102");
    assert!(old.completed && old.objectives[&30].completed, "{old:?}");
    let new = rt.quest(MQ103).expect("MQ103");
    assert!(new.stage == 10 && new.active && new.objectives[&10].displayed);
    assert_eq!(rt.scene_phase(SCENE2), None);
    assert_eq!(rt.relationship_rank(JARL, PLAYER), 1);
    let player = rt.player();
    let had: u32 = CUIRASSES.iter().map(|&c| rt.item_count(player, c)).sum();
    assert_eq!(had, 1);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_jarl_walks_to_farengar_who_gives_the_errand() {
    let Some(mut r) = at_the_throne() else {
        return;
    };
    // The reward by the console: the Jarl gets up from his throne.
    r.console("setstage MQ102 150");
    r.console("setstage MQ102 160");
    r.wait(180);
    // Spoken to on the way, he answers and the scene goes on.
    assert!(r.session.talk_to(JARL));
    play(
        &mut r,
        "him to have answered",
        |_| true,
        |rt| rt.dialogue_with().is_none(),
    );
    assert!(rt(&mut r).scene_phase(BRIEFING).is_some());
    // The player is in the room first.
    r.console("player.moveto 000B7AA5 -150 0 0");
    r.quicksave();
    r.quickload();
    let given = |rt: &mut Runtime| rt.quest(MQ103).expect("MQ103").stage >= 50;
    // Farengar greets a player he has noticed: one set down beside him.
    play(&mut r, "his turn to greet", given, |rt| {
        rt.scene_phase(BRIEFING) >= Some(4)
    });
    r.console("player.moveto 0001A67E 0 -100 0");
    play(&mut r, "the errand", given, |rt| {
        rt.dialogue_with() == Some(FARENGAR) && given(rt)
    });
    let quest = rt(&mut r).quest(MQ103).expect("MQ103");
    assert!(quest.objectives[&10].completed && quest.objectives[&50].displayed);
    assert_eq!(rt(&mut r).map_marker_flags(BLEAK_FALLS_MARKER, 0) & 1, 1);
    // The closing words, and the Jarl is let go.
    play(&mut r, "the scene's end", given, |rt| {
        rt.scene_phase(BRIEFING).is_none()
    });
    assert!(rt(&mut r).quest(MQ103).expect("MQ103").stage >= 60);
}
