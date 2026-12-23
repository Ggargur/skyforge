//! The crosshair over the real game data (playtest reports #139 and
//! #144): how far the activate key reaches, and which references the
//! player is not offered to activate.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it interaction_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_game::adapt::{self, CellRef};
use sky_game::boot::GameLog;
use sky_game::crime::{CrimeTexts, Notice};
use sky_game::names::{Names, pick_role};
use sky_game::physics::{collision_layers, vfs_source};
use sky_game::pick::{self, CollisionRays, PickRole};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_physics::{CollisionWorld, PlacedBone};
use sky_runtime::Runtime;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn sk(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

/// The Bannered Mare's front door: "Open Whiterun" is shown just inside
/// `fActivatePickLength` of where the crosshair ray meets the door's
/// collision, and nothing just outside it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_inn_door_is_reached_at_the_vanilla_pick_length() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = Arc::clone(&setup.world);
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let reach = pick::activate_reach(&world);
    // No master sets it: the engine's default.
    assert_eq!(reach, pick::DEFAULT_ACTIVATE_REACH);
    let door: &CellRef = setup
        .refs
        .iter()
        .find(|r| {
            r.teleport
                .is_some_and(|l| names.destination(&world, &l).as_deref() == Some("Whiterun"))
        })
        .expect("the door to Whiterun");
    let draw = door.draw.as_ref().expect("drawn");
    // Its collision alone: nothing else is in the way.
    let layers = collision_layers(&world).unwrap_or_default();
    let mut cw = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 2, layers);
    cw.add_reference(door.id.0, &draw.model, adapt::model_matrix(&draw.transform));
    assert!(cw.settle(Duration::from_secs(120)), "collision never built");
    cw.step();
    // The host with the cell's references, over the real runtime.
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig {
        activate_reach: reach,
        ..HostConfig::default()
    });
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let mut scene = RecordingScene::default();
    let input = FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(8.0, 20.0),
        player: Vec3::from(draw.transform.position),
        yaw: 0.0,
    };
    for _ in 0..2000 {
        let r = host.frame(&mut scene, &input);
        if r.jobs_pending == 0 && r.ops == 0 {
            break;
        }
    }
    // A level ray at the door, from whichever side meets it.
    let p = Vec3::from(draw.transform.position);
    let (origin, dir, t) = (0..32)
        .flat_map(|i| [60.0, 100.0, 140.0].map(|h| (i, h)))
        .find_map(|(i, h)| {
            let a = i as f32 * std::f32::consts::TAU / 32.0;
            let out = Vec3::new(a.cos(), a.sin(), 0.0);
            let origin = p + out * 400.0 + Vec3::Z * h;
            let dir = -out;
            let t = cw.ray(door.id.0, origin, dir, 800.0)??;
            Some((origin, dir, t))
        })
        .expect("a ray that meets the door");
    let hit = origin + dir * t;
    eprintln!("door {:?} hit at {hit:?} along {dir:?}", door.id);
    let prompt = |d: f32| {
        host.prompt_with(hit - dir * d, dir, &scene, &cw, &world, &names)
            .map(|p| p.text)
    };
    assert_eq!(prompt(reach - 2.0).as_deref(), Some("Open Whiterun"));
    assert_eq!(prompt(reach + 2.0), None);
    // The old viewer reach (512) is well outside.
    assert_eq!(prompt(300.0), None);
}

/// #302: the jail's guards have their name from their template; their
/// prompt says it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guards_prompt_has_its_templates_name() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDragonsreachBasement")
            .expect("cell");
    let world = &setup.world;
    let (names, _) = Names::load(world, &setup.vfs, "english");
    let guard = setup
        .refs
        .iter()
        .find(|r| r.id == sk(0x590E0))
        .expect("a jail guard");
    let base = guard.base.expect("its base");
    assert_eq!(names.full(world, base), None, "no name of its own");
    let mut rt = Runtime::new(
        Arc::clone(world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let prompt = host.prompt_of(guard.id, world, &names).map(|p| p.text);
    assert_eq!(prompt.as_deref(), Some("Talk Whiterun Guard"));
}

/// Whiterun's stream and horse trough are water activators, the practice
/// dummies and invisible activators have no name: vanilla prompts for
/// none of them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_water_and_nameless_activators_show_no_prompt() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = &setup.world;
    let (names, _) = Names::load(world, &setup.vfs, "english");
    for (local, edid, role) in [
        (0x86006, "WRStairsStreamLACT", PickRole::Ignore),
        (0x86002, "WRStairsStreamRACT", PickRole::Ignore),
        (0x5157A, "HorseTrough01", PickRole::Ignore),
        (0xDB894, "CombatDummy01", PickRole::Occlude),
        (0xF1BFC, "DefaultInvisibleActivator", PickRole::Occlude),
    ] {
        assert_eq!(pick_role(world, sk(local)), Some(role), "{edid}");
        assert_eq!(
            names.activate_text(world, sk(local), None, false, None),
            None,
            "{edid}"
        );
    }
    // The inn's own references: every one the player is offered has a
    // prompt with a name.
    let mut offered = 0;
    for r in setup.refs.iter().filter(|r| r.pick == PickRole::Activate) {
        let (Some(base), Some(d)) = (r.base, r.draw.as_ref()) else {
            continue;
        };
        if d.actor.is_some() {
            continue;
        }
        let text = names.activate_text(world, base, None, false, r.teleport.as_ref());
        let text = text.unwrap_or_else(|| panic!("{:?} offered without a prompt", r.id));
        assert_ne!(text.trim(), "Activate", "{:?}", r.id);
        offered += 1;
    }
    eprintln!("{offered} references offered to activate in the inn");
    assert!(offered > 10);
}

/// #145: of the vanilla trees with a name, those without an ingredient
/// (the ice vines, the Soul Cairn shrubs) show no "Harvest" prompt.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn trees_without_an_ingredient_show_no_harvest_prompt() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = &setup.world;
    let (names, _) = Names::load(world, &setup.vfs, "english");
    let (mut harvested, mut bare) = (0, Vec::new());
    // The Creation Club plugins add trees of their own.
    let masters = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ]
    .map(|m| world.load_order().index_of(m).expect("master") as u32);
    for tree in world.ids_with_signature(*b"TREE") {
        if !masters.contains(&tree.plugin_index()) {
            continue;
        }
        let named = names.full(world, tree).is_some_and(|n| !n.is_empty());
        if !named {
            continue;
        }
        match names.activate_text(world, tree, None, false, None) {
            Some(t) => {
                assert!(t.starts_with("Harvest "), "{tree:?}: {t:?}");
                harvested += 1;
            }
            None => {
                assert_eq!(pick_role(world, tree), Some(PickRole::Occlude));
                bare.push(tree);
            }
        }
    }
    eprintln!("{harvested} named trees harvested, {} not", bare.len());
    assert_eq!(harvested, 77, "the named trees with an ingredient");
    assert_eq!(bare.len(), 21, "{bare:?}");
}

/// #142: a seen theft in Whiterun reads "5 bounty added to Whiterun"
/// (the game settings' words and the faction's name), not its editor id.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bounty_notice_names_the_hold() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = &setup.world;
    let (names, _) = Names::load(world, &setup.vfs, "english");
    let texts = CrimeTexts::read(&names, world);
    assert_eq!(texts, CrimeTexts::default());
    let whiterun = sk(0x267EA);
    let name = names.full(world, whiterun);
    assert_eq!(name.as_deref(), Some("Whiterun"));
    let added = Notice::BountyAdded {
        faction: whiterun,
        gold: 5,
    };
    assert_eq!(
        texts.text(&added, name.as_deref()),
        "5 bounty added to Whiterun"
    );
}

/// The corpses of Bleak Falls Barrow, placed dead: the crosshair reaches
/// each where its ragdoll lies and the prompt is to search it, creatures
/// (skeevers) as people.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_placed_corpse_is_searched_where_its_ragdoll_lies() {
    let Some(data) = data_dir() else {
        return;
    };
    let setup = sky_game::setup::load_cell(&data, None, None, "BleakFallsBarrow01").expect("cell");
    let world = Arc::clone(&setup.world);
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let records = world.interior("BleakFallsBarrow01").expect("assemble");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let mut scene = RecordingScene::default();
    let input = FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(8.0, 20.0),
        player: setup.spawn.position,
        yaw: 0.0,
    };
    for _ in 0..2000 {
        let r = host.frame(&mut scene, &input);
        if r.jobs_pending == 0 && r.ops == 0 {
            break;
        }
    }
    let mut cw = CollisionWorld::with_layers(vfs_source(setup.vfs.clone()), 2, Default::default());
    let mut seen = std::collections::BTreeSet::new();
    let corpses = records
        .actors
        .iter()
        .filter(|a| a.flags.starts_dead && !a.ragdoll.is_empty() && host.is_shown(a.reference));
    for a in corpses {
        let placed: Vec<PlacedBone> = adapt::placed_pose(&a.ragdoll)
            .expect("a pose")
            .iter()
            .map(|&(position, rotation)| PlacedBone { position, rotation })
            .collect();
        let key = a.reference.0;
        let xf = adapt::model_matrix(&a.transform);
        if cw.add_placed_ragdoll(key, &a.appearance.skeleton, xf, &placed) == 0 {
            continue;
        }
        cw.step();
        // Looking down over the ground about where it was placed, until
        // the ray meets one of its bodies.
        let at = Vec3::from(a.transform.position);
        let prompt = (-15..=15)
            .flat_map(|x| (-15..=15).map(move |y| Vec3::new(x as f32, y as f32, 0.0) * 8.0))
            .find_map(|off| {
                let eye = at + off + Vec3::Z * 100.0;
                host.prompt_with(eye, -Vec3::Z, &scene, &cw, &world, &names)
                    .filter(|p| p.target == a.reference)
            });
        let Some(prompt) = prompt else {
            panic!("no prompt over {:08x} at {at}", a.reference.0);
        };
        println!(
            "{:08x} {}: {:?}",
            prompt.target.0, a.appearance.skeleton, prompt.text
        );
        assert!(!prompt.owned);
        assert!(
            prompt.text == "Search" || prompt.text.starts_with("Search "),
            "{}",
            prompt.text
        );
        seen.insert(a.appearance.skeleton.contains("actors/character/"));
    }
    assert_eq!(seen.len(), 2, "corpses of people and of creatures");
}
