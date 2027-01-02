//! `MQ201`, Malborn at the Winking Skeever (issue #288), on the real data,
//! from a start set by the console.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it malborn_real:: -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::real::{Place, start};

const MQ201: GlobalFormId = GlobalFormId(0x0003_5D5F);
const MALBORN: GlobalFormId = GlobalFormId(0x0003_3F46);
/// `MQ201MalbornEquipmentReady`, a choice of his question what to smuggle.
const READY: GlobalFormId = GlobalFormId(0x0003_61D8);

/// His answer is an invisible continue to that question, which only its
/// own end fragment (stage 50) makes valid.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn malborn_goes_on_to_ask_what_to_smuggle() {
    let Some(mut r) = start(Place::Cell("SolitudeWinkingSkeever"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    for stage in [30, 35, 40] {
        r.console(&format!("setstage MQ201 {stage}"));
    }
    r.wait(120);
    r.console("player.moveto 00033F46 -90 0 0");
    r.wait(120);
    assert!(r.session.talk_to(MALBORN));
    let end = Instant::now() + Duration::from_secs(120);
    let mut frames = 0;
    loop {
        assert!(Instant::now() < end, "Malborn does not ask what to bring");
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
        frames += 1;
        let rt = r.session.runtime_mut().expect("scripts");
        assert!(rt.dialogue_with().is_some(), "the talk ended");
        if rt.dialogue_topics(MALBORN).iter().any(|c| c.topic == READY) {
            assert_eq!(rt.quest(MQ201).expect("MQ201").stage, 50);
            break;
        }
        // His one topic, once the greeting is over.
        if frames % 600 == 0 && rt.quest(MQ201).expect("MQ201").stage < 50 {
            r.tap(KeyCode::Enter);
        }
    }
}
