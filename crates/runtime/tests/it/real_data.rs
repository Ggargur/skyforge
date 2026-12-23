//! New-game startup over the vanilla masters. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it real_data:: -- --ignored --nocapture`.
//!
//! Scripts come from the vanilla archives only (no loose files), so mods
//! in the Data folder do not change the numbers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, ScriptSource};
use sky_runtime::{IMPLEMENTED, Runtime, form_handle, summarize_log};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

struct VfsScripts(Vfs);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn top<K: std::fmt::Display>(m: &BTreeMap<K, usize>, n: usize) -> Vec<String> {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1));
    v.iter()
        .take(n)
        .map(|(k, c)| format!("{c:>6} {k}"))
        .collect()
}

#[test]
#[ignore]
fn new_game_startup_over_vanilla_masters() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let t = Instant::now();
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "HearthFires.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world.clone(), VfsScripts(vfs), log.clone());
    eprintln!("world + vfs in {:?}", t.elapsed());

    let t = Instant::now();
    let report = rt.start_new_game().expect("startup");
    eprintln!("startup in {:?}: {report:?}", t.elapsed());

    // 600 frames (10 s at 60 fps), a fixed instruction budget per frame so
    // the counts are reproducible.
    let t = Instant::now();
    let mut ops = 0;
    for _ in 0..600 {
        rt.advance_time(
            Duration::from_secs_f64(1.0 / 60.0),
            false,
            1.0 / 60.0 / 3600.0 * 20.0,
        );
        ops += rt.run_ops(200_000).ops;
    }
    eprintln!("600 frames, {ops} instructions in {:?}", t.elapsed());

    let stats = rt.stats().clone();
    let summary = summarize_log(&log.entries());
    let unbound_calls: usize = summary.unbound_natives.values().sum();
    eprintln!(
        "quests running {}, scripts attached {}, missing scripts {} ({} distinct), unfilled properties {}, setters run {}, fragments run {}",
        rt.running_quests().len(),
        stats.scripts_attached,
        stats.missing_scripts.values().sum::<usize>(),
        stats.missing_scripts.len(),
        stats.unfilled_properties.values().sum::<usize>(),
        stats.setters_run,
        stats.fragments_run,
    );
    eprintln!(
        "log: {} errors ({} unbound-native calls over {} natives), {} warnings",
        summary.errors,
        unbound_calls,
        summary.unbound_natives.len(),
        summary.warnings
    );
    eprintln!("top unbound natives:");
    for l in top(&summary.unbound_natives, 40) {
        eprintln!("{l}");
    }
    eprintln!("other errors:");
    for l in top(&summary.by_message, 25) {
        eprintln!("{l}");
    }
    if std::env::var_os("SKY_RUNTIME_SAMPLES").is_some() {
        let mut seen = std::collections::HashSet::new();
        for e in log.entries() {
            if !e.message.starts_with("Unbound") && seen.insert(e.message.clone()) {
                eprintln!("sample: {}", e.render());
            }
        }
    }
    let unknown = rt.unknown_condition_functions();
    eprintln!(
        "unknown condition functions: {} evaluations over {} functions",
        unknown.values().sum::<usize>(),
        unknown.len()
    );
    for l in top(&unknown, 20) {
        eprintln!("{l}");
    }
    eprintln!(
        "refused quests: {} at startup ({} refusals in all); unfilled aliases by fill: {:?}",
        report.refused,
        rt.refused_quests().len(),
        rt.unfilled_aliases_by_fill()
    );
    for q in rt.refused_quests() {
        if let Ok(Some(d)) = sky_runtime::quest::QuestDef::load(&world, q) {
            eprintln!("refused: {}", d.edid);
        }
    }
    eprintln!("missing scripts: {:?}", top(&stats.missing_scripts, 10));
    eprintln!(
        "unfilled properties: {:?}",
        top(&stats.unfilled_properties, 15)
    );
    for e in rt.data_errors().iter().take(10) {
        eprintln!("data error: {e}");
    }
    // Errors from implemented natives would show up as non-"unbound"
    // native errors; vanilla scripts must not trigger any.
    let native_errors: usize = log
        .entries()
        .iter()
        .filter(|e| {
            !e.message.starts_with("Unbound native")
                && e.stack.first().is_some_and(|f| f.contains("\"<native>\""))
        })
        .count();
    eprintln!("errors raised by implemented natives: {native_errors}");
    // Every native this crate binds is bound: none may show up as unbound.
    for (class, name) in IMPLEMENTED {
        assert!(
            !summary
                .unbound_natives
                .contains_key(&format!("{class}.{name}")),
            "{class}.{name} is implemented but was reported unbound"
        );
    }
    assert!(report.started > 0);
    // Every start-game-enabled quest fills its required aliases.
    assert_eq!(report.refused, 0, "{:?}", rt.unfilled_aliases_by_fill());
    assert_eq!(report.unfilled_aliases, 0);
    assert!(stats.scripts_attached > 0);
}

/// Vanilla `Actor.pex` runs `KillEssential` as script code: on an actor
/// whose base is essential and unique, `Kill` leaves it alive and
/// `KillEssential` (`IsUnique`, `SetEssential(false)`, `Kill`) kills it,
/// with no unbound natives on the way.
#[test]
#[ignore]
fn vanilla_kill_essential_kills_an_essential_unique_actor() {
    use sky_loadorder::GlobalFormId;
    use sky_papyrus::{ObjRef, Value};
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            ["Skyrim - Misc.bsa", "Update.bsa"]
                .iter()
                .map(|n| dir.join(n))
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, VfsScripts(vfs), log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(5_000_000);
    // Placed actors whose base has ACBS essential and unique (0x22).
    for local in [78981u32, 89351, 89353] {
        let id = GlobalFormId(u64::from(local));
        let me = ObjRef::new(sky_runtime::form_handle(id), "Actor");
        let call = |rt: &mut Runtime, name: &str| {
            let job = rt.vm_mut().call_method(me.clone(), name, vec![Value::None]);
            rt.run_ops(1_000_000);
            rt.vm_mut().take_result(job)
        };
        assert!(!rt.is_dead(id), "{local}: alive at start");
        call(&mut rt, "Kill");
        assert!(!rt.is_dead(id), "{local}: essential");
        call(&mut rt, "KillEssential");
        assert!(rt.is_dead(id), "{local}: killed by KillEssential");
    }
    let text = log.text();
    let unbound: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("IsUnique") || l.contains("SetEssential"))
        .collect();
    assert!(unbound.is_empty(), "{unbound:?}");
}

/// The day and night conditions of vanilla music tracks follow the
/// host's `GameHour`.
#[test]
#[ignore]
fn vanilla_music_track_conditions_follow_the_game_hour() {
    use sky_loadorder::GlobalFormId;
    use sky_records::{Must, RecordView};
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let conditions = |local: u32| {
        let id = GlobalFormId(u64::from(local));
        world
            .with_record(id, |info, body| {
                let t = Must::decode(body, false).expect("MUST");
                t.conditions
                    .iter()
                    .map(|c| {
                        sky_conditions::Cond::resolve(c, |r| {
                            world.load_order().resolve(info.plugin, r.raw()).ok()
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .expect("record")
            .expect("read")
    };
    // MUSExploreDay09 (8 to 18) and the night spacer
    // `_MUSExploreSILENT15TypeSpacerNIGHT` (22 to 5); Dawnguard adds "not
    // during the eclipse" (`GetIsCurrentWeather`) to both.
    let (day, night) = (conditions(0xDCF), conditions(0xEA4));
    assert_eq!((day.len(), night.len()), (3, 3));
    let mut rt = Runtime::new(
        world.clone(),
        VfsScripts(Vfs::builder().build().expect("vfs")),
        MemoryLog::default(),
    );
    let player = rt.player();
    let hour = GlobalFormId::new(player.plugin_index(), 0x38);
    for (h, is_day) in [(12.0, true), (23.5, false), (3.0, false), (8.0, true)] {
        assert!(rt.set_global(hour, h));
        assert_eq!(rt.conditions_pass(player, &day), is_day, "day at {h}");
        assert_eq!(rt.conditions_pass(player, &night), !is_day, "night at {h}");
    }
}

/// Survival Mode's `Survival_NeedBase.StartNeed` calls `Start` on its own
/// quest and then registers the game-time update the need advances on: the
/// reset must leave that script running.
#[test]
#[ignore]
fn a_survival_need_that_starts_its_own_quest_registers_its_update() {
    // As the file is named in the Data folder.
    const ESL: &str = "ccqdrsse001-survivalmode.esl";
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    if !dir.join(ESL).exists() {
        eprintln!("{ESL} absent; skipping");
        return;
    }
    let plugins: Vec<&str> = MASTERS.into_iter().chain([ESL]).collect();
    let world = Arc::new(World::open(&dir, &plugins).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            ["Skyrim - Misc.bsa", "ccqdrsse001-survivalmode.bsa"]
                .iter()
                .map(|n| dir.join(n)),
        )
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world, VfsScripts(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(5_000_000);

    let needs = [
        (0x894, "Survival_NeedHunger"),
        (0x896, "Survival_NeedCold"),
        (0x899, "Survival_NeedExhaustion"),
    ];
    for (local, script) in needs {
        let quest = GlobalFormId::new(MASTERS.len() as u32, local);
        assert!(!rt.quest(quest).expect("quest").running, "{script}");
        let handle = form_handle(quest);
        rt.vm_mut()
            .call_method(ObjRef::new(handle, script), "StartNeed", vec![]);
        // It waits on the way, in real time.
        for _ in 0..60 {
            rt.advance_time(Duration::from_secs(1), false, 0.0);
            rt.run_ops(1_000_000);
        }
        assert!(rt.quest(quest).expect("quest").running, "{script}");
        assert!(
            rt.snapshot()
                .timers
                .iter()
                .any(|t| t.game_time && t.handle == handle),
            "{script} registered no game-time update"
        );
    }
}
