//! The story manager's Change Location event over the game's data: the way
//! from Helgen over Riverwood and Bleak Falls Barrow to Whiterun.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::MemoryLog;
use sky_runtime::Runtime;
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// The keep, its exit, the wilderness, Riverwood, its trader and inn, the
/// barrow and Whiterun with its inn and Dragonsreach.
const WAY: [u64; 17] = [
    0x5DE24, 0x97EE, 0x3C, 0x9713, 0x133C9, 0x9713, 0x133C6, 0x9732, 0x9AEC, 0x371DE, 0x9B0E,
    0x9732, 0x95BB, 0x1605E, 0x95BB, 0x165A3, 0x95BB,
];
/// `MS13BleakFallsBarrowCampfireScene` and `DialogueRiverwoodIntroScene`.
const CAMPFIRE: GlobalFormId = GlobalFormId(0x0003_A17C);
const RIVERWOOD_INTRO: GlobalFormId = GlobalFormId(0x0009_54D9);

fn frames(rt: &mut Runtime, n: usize) {
    for _ in 0..n {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(200_000);
    }
}

#[test]
#[ignore]
fn the_way_to_whiterun_starts_its_quests_and_grows_nothing() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world, Archives(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    frames(&mut rt, 50);
    let mut started = BTreeSet::new();
    let mut worst = Duration::ZERO;
    let mut round = |rt: &mut Runtime, wait: usize| {
        for cell in WAY {
            let t = Instant::now();
            rt.set_player_cell(Some(GlobalFormId(cell)));
            rt.run_ops(0);
            worst = worst.max(t.elapsed());
            frames(rt, wait);
            started.extend(rt.running_quests());
        }
    };
    round(&mut rt, 20);
    // Seven rounds are over a hundred changes of location.
    for _ in 0..3 {
        round(&mut rt, 2);
    }
    let before = rt.snapshot();
    for _ in 0..7 {
        round(&mut rt, 2);
    }
    let after = rt.snapshot();
    eprintln!(
        "worst change {worst:?}; refs {} > {}, refused {} > {}",
        before.refs.len(),
        after.refs.len(),
        before.refused_quests.len(),
        after.refused_quests.len()
    );
    for q in [CAMPFIRE, RIVERWOOD_INTRO] {
        assert!(started.contains(&q), "{:08X} started", q.0);
    }
    // Seven rounds of 16 changes. The ids made go on counting; what is
    // kept does not grow with the rounds.
    assert!(after.refs.len() < before.refs.len() + 7);
    let distinct: BTreeSet<_> = after.refused_quests.iter().collect();
    assert_eq!(distinct.len(), after.refused_quests.len(), "each once");
    // Far over what it takes here: an alias matching everything placed
    // took half a second.
    assert!(worst < Duration::from_millis(150), "{worst:?}");
}
