//! #326 over the vanilla masters: starting quests whose aliases search
//! the persistent references keeps no level and no zone. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it level_decisions_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sky_papyrus::{MemoryLog, ScriptSource};
use sky_runtime::Runtime;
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

#[test]
#[ignore]
fn starting_quests_keeps_no_level_and_no_zone() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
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
    let mut rt = Runtime::new(world.clone(), VfsScripts(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(5_000_000);
    rt.attach_leveling();
    rt.set_player_level(5);
    let kept = || {
        let l = world.leveling().locks();
        (l.references.len(), l.zones.len())
    };
    eprintln!("after startup: {:?} (references, zones)", kept());

    let quests: Vec<_> = world
        .ids_with_signature(*b"QUST")
        .into_iter()
        .filter_map(|q| Some((world.edid_of(q)?, q)))
        .collect();
    let mut total = std::time::Duration::ZERO;
    for name in ["CR01", "WIKill01"] {
        let &(_, q) = quests
            .iter()
            .find(|(e, _)| e == name)
            .expect("vanilla quest");
        let before = kept();
        let t = Instant::now();
        let started = rt.start_quest(q);
        let took = t.elapsed();
        total += took;
        rt.run_ops(5_000_000);
        eprintln!(
            "{name}: started {started} in {took:?}, kept {before:?} -> {:?}",
            kept()
        );
        assert_eq!(kept(), before, "{name}");
    }

    // Every quest in turn: what a look costs.
    let mut slowest = Vec::new();
    for (name, q) in &quests {
        let t = Instant::now();
        rt.start_quest(*q);
        let took = t.elapsed();
        total += took;
        slowest.push((took, name.clone()));
        rt.run_ops(100_000);
    }
    slowest.sort_by(|a, b| b.cmp(a));
    eprintln!(
        "{} quests started in {total:?}; slowest {:?}; kept {:?}",
        quests.len(),
        &slowest[..8.min(slowest.len())],
        kept()
    );
}
