//! The index that shortens the candidates of "find matching reference"
//! (`alias_index.rs`), over the game's data: what starts and what each
//! alias takes are what running the conditions on every reference gives.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::MemoryLog;
use sky_runtime::Runtime;
use sky_runtime::story::{EVENT_SCRIPT, StoryEvent};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// The Companions' radiant keywords (`CRSkjor`, `CRVilkas`, `CRFarkas`,
/// `CRRecon`) and the Thieves Guild's eight (`TGRadiantStart...`).
const KEYWORDS: [u64; 12] = [
    0x25253, 0x25254, 0x25255, 0xBFC7C, 0x2892E, 0x2892F, 0x28930, 0x28931, 0x28932, 0x28933,
    0x28934, 0x28935,
];
/// Over every alias id of the masters (the highest is 555, `CWSiege`).
const ALIASES: u32 = 556;

type Taken = Vec<(u64, u32, Option<GlobalFormId>, Option<GlobalFormId>)>;

/// Sends the events, then asks every quest of the masters to start; the
/// quests each event started, and every filled alias.
fn run(rt: &mut Runtime, quests: &[GlobalFormId]) -> (Vec<Vec<GlobalFormId>>, Taken) {
    rt.start_new_game().expect("startup");
    for _ in 0..50 {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(200_000);
    }
    let (mut longest, mut all) = (Duration::ZERO, Duration::ZERO);
    let started = KEYWORDS
        .iter()
        .flat_map(|&k| [k; 2])
        .map(|k| {
            let mut e = StoryEvent::new(EVENT_SCRIPT);
            e.keyword = Some(GlobalFormId(k));
            let sent = std::time::Instant::now();
            let started = rt.send_story_event(e);
            longest = longest.max(sent.elapsed());
            all += sent.elapsed();
            started
        })
        .collect();
    eprintln!("story events: {all:?}, the longest {longest:?}");
    for &q in quests {
        rt.start_quest(q);
    }
    let mut taken = Taken::new();
    for &q in quests {
        for a in 0..ALIASES {
            let (r, l) = (rt.alias_ref(q, a), rt.alias_location(q, a));
            if r.is_some() || l.is_some() {
                taken.push((q.0, a, r, l));
            }
        }
    }
    (started, taken)
}

#[test]
#[ignore]
fn the_index_gives_what_every_reference_gives() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let new = || {
        let vfs = sky_vfs::Vfs::builder()
            .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
            .build()
            .expect("vfs");
        Runtime::new(world.clone(), Archives(vfs), MemoryLog::default())
    };
    let quests = world.ids_with_signature(*b"QUST");
    let mut indexed = new();
    let mut whole = new();
    whole.scan_every_alias_candidate();
    let a = run(&mut indexed, &quests);
    let b = run(&mut whole, &quests);
    let (few, all) = (
        indexed.alias_candidates_tried(),
        whole.alias_candidates_tried(),
    );
    eprintln!(
        "{} events started {} quests; {} aliases filled; candidates tried {few} of {all}",
        a.0.len(),
        a.0.iter().map(Vec::len).sum::<usize>(),
        a.1.len()
    );
    assert!(
        a.0.iter().any(|s| !s.is_empty()),
        "no event started a quest"
    );
    assert_eq!(a.0, b.0, "the quests the events started");
    assert_eq!(a.1, b.1, "what the aliases took");
    assert_eq!(indexed.refused_quests(), whole.refused_quests());
    assert!(few < all / 2, "{few} of {all}");
}
