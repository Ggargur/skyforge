//! Cell resets over the vanilla masters: a bandit in a cleared dungeon
//! comes back once the cell resets, a merchant's respawning chest
//! refills. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it respawn_real:: -- --ignored --nocapture`.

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
    // One a script had restrained.
    rt.edit_controls(|c| {
        c.restrained.insert(bandits[0]);
    });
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
    let restrained = rt.snapshot().controls.restrained;
    assert!(restrained.is_empty(), "back without its restraint");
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

/// Record header flags: persistent reference, initially disabled.
const PERSISTENT: u32 = 0x400;
const DISABLED: u32 = 0x800;

fn record_flags(world: &World<'_>, r: GlobalFormId) -> u32 {
    world
        .with_record(r, |i, _| i.flags)
        .and_then(Result::ok)
        .unwrap_or(0)
}

/// The actors a dungeon starts with: `(reference, persistent)`.
fn live_actors(world: &World<'_>, cell: GlobalFormId) -> Vec<(GlobalFormId, bool)> {
    world
        .cell_residents(cell)
        .into_iter()
        .filter(|&r| is_actor(world, r))
        .map(|r| (r, record_flags(world, r)))
        .filter(|&(_, f)| f & DISABLED == 0)
        .map(|(r, f)| (r, f & PERSISTENT != 0))
        .collect()
}

/// A vanilla dungeon with persistent actors that respawn, cleared by the
/// player, resets after the cleared wait: its persistent actors are
/// listed with the cell's own, stay in it and come back with the rest.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_persistent_actors_of_a_cleared_dungeon_come_back_with_it() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    world.leveling().set_player_level(12);
    rt.set_player_level(12);
    // The interiors with persistent actors, most first.
    let mut found: Vec<(usize, GlobalFormId)> = world
        .ids_with_signature(*b"CELL")
        .into_iter()
        .filter(|&c| world.cell_space(c) == Some(sky_world::CellSpace::Interior))
        .filter_map(|c| {
            let actors = live_actors(&world, c);
            let kept = actors.iter().filter(|a| a.1).count();
            (kept > 0 && actors.len() >= 3).then_some((kept, c))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    assert!(!found.is_empty(), "no dungeon with persistent actors");
    let mut tried = 0;
    for (_, cell) in found {
        let actors = live_actors(&world, cell);
        rt.cell_shown(cell);
        for &(a, _) in &actors {
            rt.reference_loaded(a);
        }
        let back: Vec<GlobalFormId> = actors
            .iter()
            .filter(|&&(a, p)| {
                p && rt.actor_respawns(a) && !rt.is_dead(a) && world.reference_resets(a)
            })
            .map(|&(a, _)| a)
            .collect();
        // Those whose own encounter zone never resets are left as they are.
        let held: Vec<GlobalFormId> = actors
            .iter()
            .filter(|&&(a, p)| {
                p && rt.actor_respawns(a) && !rt.is_dead(a) && !world.reference_resets(a)
            })
            .map(|&(a, _)| a)
            .collect();
        tried += 1;
        if back.is_empty() {
            rt.cell_hidden(cell, &[]);
            continue;
        }
        let refs = world.cell_residents(cell);
        for &(a, _) in &actors {
            if !rt.is_dead(a) {
                rt.kill_outright(a, Some(me));
            }
        }
        rt.cell_hidden(cell, &refs);
        let wait = world.leveling().cells()[&cell];
        let hours = world.leveling().settings().respawn_after(wait.cleared);
        eprintln!(
            "{}: {} actors, {} persistent that respawn, cleared {}, {hours} hours",
            edid(&world, cell),
            actors.len(),
            back.len(),
            wait.cleared
        );
        step(&mut rt, hours - 1.0);
        world.cell_assembled(cell);
        step(&mut rt, 0.0);
        assert!(back.iter().all(|&b| rt.is_dead(b)), "too soon");
        step(&mut rt, 1.0);
        world.cell_assembled(cell);
        step(&mut rt, 0.0);
        for &b in &back {
            assert!(!rt.is_dead(b), "{b:?} is back");
            assert!(rt.actor_value(b, "health").unwrap() > 0.0);
            // Still the cell's own, as before.
            assert_eq!(world.reference_home_cell(b), Some(cell));
            assert!(world.cell_refs(cell).unwrap().contains(&b));
        }
        assert!(held.iter().all(|&h| rt.is_dead(h)), "a held one stays dead");
        eprintln!(
            "{} persistent actors came back, {} held by their own zone (tried {tried})",
            back.len(),
            held.len()
        );
        return;
    }
    panic!("none of {tried} dungeons had a persistent actor that respawns");
}

/// A persistent actor of Tamriel's persistent cell stands in the grid
/// cell its record places it in: that cell lists it, and its reset brings
/// it back.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_persistent_actor_of_the_open_world_respawns_with_its_grid_cell() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let mut tried = 0;
    for pc in world.persistent_cells(tamriel) {
        for r in world.cell_refs(pc).expect("refs") {
            if !is_actor(&world, r) || record_flags(&world, r) & DISABLED != 0 {
                continue;
            }
            let Some(home) = world.reference_home_cell(r).filter(|&c| c != pc) else {
                continue;
            };
            tried += 1;
            rt.reference_loaded(r);
            if !rt.actor_respawns(r) || rt.is_dead(r) || !world.reference_resets(r) {
                continue;
            }
            assert!(world.cell_residents(home).contains(&r), "{r:?} in {home:?}");
            assert!(!world.cell_refs(home).unwrap().contains(&r));
            let others = world.cell_residents(home);
            rt.cell_shown(home);
            assert!(rt.kill_outright(r, Some(me)));
            rt.cell_hidden(home, &others);
            let wait = world.leveling().cells()[&home];
            let hours = world.leveling().settings().respawn_after(wait.cleared);
            step(&mut rt, hours - 1.0);
            world.cell_assembled(home);
            step(&mut rt, 0.0);
            assert!(rt.is_dead(r), "too soon");
            step(&mut rt, 1.0);
            world.cell_assembled(home);
            step(&mut rt, 0.0);
            assert!(!rt.is_dead(r), "{r:?} is back");
            eprintln!(
                "{r:?} of the persistent cell respawned with grid cell {home:?} (tried {tried})"
            );
            return;
        }
    }
    panic!("no persistent actor of Tamriel respawns ({tried} tried)");
}

/// `dunHalldirBossBattle2` hides Halldir once, at a quest stage: he stays
/// hidden through a reset of his cell before the fight, though he would
/// respawn were he dead (his base data is a leveled draugr's, with the
/// Respawn flag).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_boss_a_quest_hid_stays_hidden_through_a_reset() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let cell = world.interior_id("HalldirsCairn01").expect("the cairn");
    let refs = world.cell_residents(cell);
    let boss = refs
        .iter()
        .copied()
        .find(|&r| {
            rt.base_of(r)
                .is_some_and(|b| edid(&world, b) == "dunHalldirsBoss")
        })
        .expect("Halldir");
    rt.cell_shown(cell);
    rt.reference_loaded(boss);
    assert!(rt.actor_respawns(boss) && !rt.is_dead(boss) && !rt.is_disabled(boss));
    let hidden = sky_runtime::actor_bodies::Body {
        actor: boss,
        alpha: 0.0,
        target: 0.0,
        stage: 0,
        pile: None,
    };
    let mut snap = rt.snapshot();
    snap.bodies = vec![hidden];
    rt.restore(&snap);
    rt.cell_shown(cell);
    rt.cell_hidden(cell, &refs);
    step(&mut rt, 1000.0);
    world.cell_assembled(cell);
    step(&mut rt, 0.0);
    let left = world.leveling().cells()[&cell];
    assert_eq!(left.hours, world.leveling().clock(), "it reset just now");
    assert_eq!(rt.bodies(), [hidden]);
}
