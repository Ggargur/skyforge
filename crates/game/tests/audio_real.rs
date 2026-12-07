//! The game's sounds over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test audio_real -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use sky_audio::{Backend, Engine, EngineConfig};
use sky_game::audio::bank::SoundBank;
use sky_game::audio::read::{GAIT_WALK, actor_footstep_set, read_cell_sounds, read_foot_sounds};
use sky_game::audio::vfs_reader;
use sky_game::setup::load_cell;

fn data() -> Option<PathBuf> {
    std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_cells_and_actors_resolve_to_playable_sounds() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world;
    let vfs = setup.vfs;
    let exists = |p: &str| {
        vfs.exists(p)
            || p.strip_suffix(".wav")
                .is_some_and(|s| vfs.exists(&format!("{s}.xwm")))
    };
    let mut bank = SoundBank::new(world.clone());

    // Every interior cell.
    let t = Instant::now();
    let ids: Vec<_> = world
        .interior_edids()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .iter()
        .filter_map(|e| world.interior_id(e))
        .collect();
    let (mut emitters, mut spaces, mut ambient, mut music) = (0, 0, 0, 0);
    let (mut loops, mut missing, mut unresolved) = (0, Vec::new(), 0);
    for id in &ids {
        let c = read_cell_sounds(&world, *id);
        emitters += c.emitters.len();
        spaces += c.spaces.len();
        ambient += usize::from(c.ambient.is_some());
        music += usize::from(c.music.is_some());
        let sounds = c
            .emitters
            .iter()
            .map(|e| e.sound)
            .chain(c.ambient)
            .chain(c.spaces.iter().filter_map(|s| s.ambient));
        for s in sounds {
            match bank.sound(s) {
                Some(d) => {
                    loops += usize::from(d.looping);
                    for f in &d.files {
                        if !exists(f) {
                            missing.push(f.clone());
                        }
                    }
                }
                None => unresolved += 1,
            }
        }
    }
    println!(
        "{} interiors read in {:.2?}: {emitters} sound markers ({loops} sounds looping), \
         {spaces} placed acoustic spaces, {ambient} with an ambient loop, {music} with music; \
         {unresolved} unresolved, {} missing files {:?}",
        ids.len(),
        t.elapsed(),
        missing.len(),
        &missing[..missing.len().min(10)]
    );
    assert!(ids.len() > 700 && emitters > 1000 && ambient > 500 && music > 500);
    assert_eq!(unresolved, 0);
    assert!(missing.len() * 100 < emitters, "under 1% missing");

    // The inn's actors: their feet sound.
    let mare = world.interior_id("WhiterunBanneredMare").expect("mare");
    let inn = read_cell_sounds(&world, mare);
    println!(
        "Bannered Mare: {} markers, ambient {:?}, music {:?}",
        inn.emitters.len(),
        inn.ambient,
        inn.music
    );
    assert!(inn.music.is_some() && inn.ambient.is_some());
    let actors: Vec<_> = world
        .cell_refs(mare)
        .expect("refs")
        .into_iter()
        .filter(|r| {
            matches!(
                world.with_record(*r, |i, _| &i.signature.0 == b"ACHR"),
                Some(Ok(true))
            )
        })
        .collect();
    let t = Instant::now();
    let mut stepping = 0;
    for a in &actors {
        let Some(set) = actor_footstep_set(&world, *a) else {
            continue;
        };
        let feet = read_foot_sounds(&world, set, true);
        if let Some(def) = feet
            .sound("FootLeft", GAIT_WALK)
            .and_then(|s| bank.sound(s))
        {
            stepping += 1;
            assert!(def.files.iter().all(|f| exists(f)), "{:?}", def.files);
        }
    }
    println!(
        "{stepping} of {} actors have walk footsteps (read in {:.2?})",
        actors.len(),
        t.elapsed()
    );
    assert!(stepping * 2 >= actors.len());

    // The worldspace's music and a region's sounds.
    let tamriel = world.worldspace_id("Tamriel").expect("tamriel");
    let cell = world.exterior_id(tamriel, 4, -3).expect("cell");
    let c = read_cell_sounds(&world, cell);
    println!(
        "Tamriel 4,-3: {} region sounds, music {:?}, {} markers",
        c.region_sounds.len(),
        c.music,
        c.emitters.len()
    );
    assert!(!c.region_sounds.is_empty());

    // The inn's music and ambience decode through the engine.
    let mut engine = Engine::new(
        EngineConfig {
            backend: Backend::Manual,
            ..EngineConfig::default()
        },
        vfs_reader(vfs.clone()),
    );
    let ambient = bank.sound(inn.ambient.unwrap()).expect("ambient");
    let id = engine.play(&ambient.files[0], Default::default());
    let failed = engine.wait_loaded(Duration::from_secs(30));
    assert!(failed.is_empty(), "{failed:?}");
    assert!(engine.is_active(id));
    let mixed = engine.render(48_000);
    assert!(mixed.iter().any(|s| s.abs() > 1e-4), "the loop is heard");
}
