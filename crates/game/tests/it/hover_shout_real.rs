//! A dragon's shout from a hover (issue #514), on the real data: Alduin
//! over Sahloknir's mound in `MQ106`.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it hover_shout_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn skyrim(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

const MQ106: u32 = 0x0003_2926;
const RESURRECT_SHOUT: u32 = 0x000F_F8D6;
const LANDING_MARKER: u32 = 0x0003_2D9A;
const ALIAS_DELPHINE: u32 = 44;
const ALIAS_ALDUIN: u32 = 48;

fn alias(r: &Headless, id: u32) -> GlobalFormId {
    let rt = r.session.runtime().expect("runtime");
    rt.alias_ref(skyrim(MQ106), id).expect("filled")
}

fn done(r: &Headless, stage: u16) -> bool {
    let rt = r.session.runtime().expect("runtime");
    let quest = rt.quest(skyrim(MQ106)).expect("MQ106");
    quest.stages_done.contains(&stage)
}

fn scene_package(r: &Headless, who: GlobalFormId) -> Option<GlobalFormId> {
    r.session.ai()?.driver.ai.scene_package(who)
}

/// How often the shout's release was heard (the sound of
/// `MQAlduinResurrectEffect`, a clap of thunder).
fn shouts(r: &Headless) -> usize {
    let audio = &r.session.audio().expect("audio").out;
    let paths = audio.played.iter().map(|(_, p)| p.to_ascii_lowercase());
    paths
        .filter(|p| p.contains("unrelentingforce") && p.contains("thunder"))
        .count()
}

/// The scene at the mound, from the hit on Alduin (stage 75) on: he comes
/// and hovers, shouts, the mound opens, and he flies off; a quickload
/// before the shout, and he still shouts.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn alduin_hovers_over_the_mound_shouts_and_leaves() {
    let spot = Vec3::new(146_500.0, 12_500.0, -8100.0);
    let timed = |c: &mut sky_game::session::SessionConfig<FakeAudio>| {
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = start(Place::Spot("Tamriel", spot), timed) else {
        return;
    };
    for stage in [50, 60, 75] {
        // The quest's own scene may get there first, by the clock of its
        // lines; a stage is not set twice.
        let by_itself = stage != 50 && done(&r, stage as u16);
        let rt = r.session.runtime_mut().expect("runtime");
        assert!(by_itself || rt.set_stage(skyrim(MQ106), stage));
        r.wait(30);
    }
    let alduin = alias(&r, ALIAS_ALDUIN);
    // Delphine is at his side, as the scene's later phases ask.
    let delphine = alias(&r, ALIAS_DELPHINE);
    let beside = r.feet() + Vec3::X * 150.0;
    let ai = r.session.ai_mut().expect("ai");
    ai.driver.ai.teleport(delphine, beside);

    // Stage 90 is the end of his hover's phase: reached when he hangs
    // there, long before the scene would give up waiting (60 s).
    r.until("he hangs over the mound", 40, |s, _| {
        s.runtime()
            .and_then(|rt| rt.quest(skyrim(MQ106)))
            .is_some_and(|q| q.stages_done.contains(&90))
    });
    let rt = r.session.runtime().expect("runtime");
    let marker = Vec3::from(rt.position(skyrim(LANDING_MARKER)).expect("the marker"));
    let ai = r.session.ai().expect("ai");
    let at = ai.driver.ai.actor(alduin).expect("Alduin").feet();
    let up = at.z - marker.z;
    assert!((up - 1200.0).abs() < 100.0, "{up} over the marker");

    r.until("the shout's package", 60, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.scene_package(alduin) == Some(skyrim(RESURRECT_SHOUT)))
    });
    r.quicksave();
    r.quickload();
    assert!(!done(&r, 100));
    let before = shouts(&r);
    r.until("the shout", 30, |s, _| {
        let audio = &s.audio().expect("audio").out;
        let paths = audio.played.iter().map(|(_, p)| p.to_ascii_lowercase());
        paths
            .filter(|p| p.contains("unrelentingforce") && p.contains("thunder"))
            .count()
            > before
    });
    assert_eq!(shouts(&r), before + 1);
    assert_eq!(scene_package(&r, alduin), Some(skyrim(RESURRECT_SHOUT)));

    r.until("the mound opens and the fight is on", 200, |s, _| {
        s.runtime()
            .and_then(|rt| rt.quest(skyrim(MQ106)))
            .is_some_and(|q| q.stages_done.contains(&110))
    });
    assert!(done(&r, 100));
    // Stage 120 is the end of the way he leaves by, not of the moment
    // between two of the scene's packages.
    assert!(!done(&r, 120), "gone before he flew off");
    r.until("he is gone", 120, |s, _| {
        s.runtime()
            .and_then(|rt| rt.quest(skyrim(MQ106)))
            .is_some_and(|q| q.stages_done.contains(&120))
    });
}
