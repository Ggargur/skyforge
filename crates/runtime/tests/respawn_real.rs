//! Cell resets over the vanilla masters: a bandit in a cleared dungeon
//! comes back once the cell resets, a merchant's respawning chest
//! refills. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --release --test respawn_real -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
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

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn open() -> Option<(Arc<World<'static>>, Arc<Vfs>)> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    Some((world, Arc::new(vfs)))
}

fn new_game(world: &Arc<World<'static>>, vfs: &Arc<Vfs>) -> Runtime {
    let mut rt = Runtime::new(world.clone(), VfsScripts(vfs.clone()), MemoryLog::default());
    rt.start_new_game().expect("startup");
    for _ in 0..60 {
        rt.advance_time(
            Duration::from_secs_f64(1.0 / 60.0),
            false,
            1.0 / 60.0 / 3600.0 * 20.0,
        );
        rt.run_ops(200_000);
    }
    rt
}

fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"EDID")
                .map(|s| sky_records::field::text(s.data).into_owned())
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or_default()
}

fn is_actor(world: &World<'_>, r: GlobalFormId) -> bool {
    world
        .with_record(r, |i, _| i.signature.0 == *b"ACHR")
        .and_then(Result::ok)
        == Some(true)
}

fn step(rt: &mut Runtime, hours: f64) {
    rt.advance_time(Duration::from_millis(16), false, hours);
}

/// The bandits of Embershard Mine, all killed by the player, stay dead
/// until the cleared-cell wait (720 hours) has passed, then come back
/// where the cell placed them; the settings are Skyrim.esm's.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_in_a_cleared_dungeon_respawns_after_the_reset() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let cell = world.interior_id("EmbershardMine01").expect("the mine");
    let refs = world.cell_refs(cell).expect("refs");
    // The ones the cell starts with (a disabled one waits for its quest).
    let bandits: Vec<GlobalFormId> = refs
        .iter()
        .copied()
        .filter(|&r| is_actor(&world, r) && !rt.is_disabled(r))
        .collect();
    assert!(bandits.len() >= 5, "{} actors", bandits.len());
    world.leveling().set_player_level(12);
    rt.set_player_level(12);
    rt.cell_shown(cell);
    let mut home = Vec::new();
    for &b in &bandits {
        rt.reference_loaded(b);
        assert!(
            rt.actor_respawns(b),
            "{} respawns",
            edid(&world, rt.base_of(b).unwrap())
        );
        home.push(rt.placement(b).expect("placed").position);
        assert!(rt.kill(b, Some(me)));
    }
    // A body the physics moved.
    rt.set_reference_placement(bandits[0], [1.0, 2.0, 3.0], [0.0; 3]);
    rt.cell_hidden(cell, &refs);
    assert!(world.leveling().cells()[&cell].cleared, "cleared");

    step(&mut rt, 719.0);
    world.cell_assembled(cell);
    step(&mut rt, 0.0);
    assert!(bandits.iter().all(|&b| rt.is_dead(b)), "too soon");
    step(&mut rt, 1.0);
    world.cell_assembled(cell);
    step(&mut rt, 0.0);
    for (&b, &at) in bandits.iter().zip(&home) {
        assert!(!rt.is_dead(b), "{b:?} is back");
        assert_eq!(rt.placement(b).unwrap().position, at, "where it was placed");
        assert!(rt.actor_value(b, "health").unwrap() > 0.0);
    }
    eprintln!("{} bandits respawned in Embershard Mine", bandits.len());
}

/// Belethor's chest respawns: once what the player took from it is gone,
/// the cell's reset gives it its contents again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_respawning_merchant_chest_refills_when_the_cell_resets() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let cell = world
        .interior_id("WhiterunBelethorsGeneralGoods")
        .expect("the shop");
    let refs = world.cell_refs(cell).expect("refs");
    let chest = refs
        .iter()
        .copied()
        .find(|&r| {
            rt.base_of(r)
                .is_some_and(|b| edid(&world, b) == "MerchantWhiterunBelethorsGoodsChest")
        })
        .expect("the chest");
    rt.cell_shown(cell);
    rt.reference_loaded(chest);
    rt.fill_inventory(chest);
    let stock = rt.inventory(chest);
    assert!(!stock.items.is_empty(), "stocked");
    for (&form, &n) in &stock.items {
        rt.remove_item(chest, form, n);
    }
    assert!(rt.inventory(chest).items.is_empty(), "emptied");
    rt.cell_hidden(cell, &refs);
    // Not a cleared cell (no hostile actors): 240 hours.
    step(&mut rt, 239.0);
    world.cell_assembled(cell);
    step(&mut rt, 0.0);
    assert!(rt.inventory(chest).items.is_empty(), "too soon");
    step(&mut rt, 1.0);
    world.cell_assembled(cell);
    step(&mut rt, 0.0);
    rt.fill_inventory(chest);
    let again = rt.inventory(chest);
    eprintln!("{} kinds of item after the refill", again.items.len());
    assert!(!again.items.is_empty(), "refilled");
}
