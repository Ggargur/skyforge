//! Grass over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it grass_real:: -- --ignored --nocapture`

use sky_game::exterior::load_cell_full;
use sky_world::World;
use sky_world::grass::GrassSettings;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn worldspaces_flagged_no_grass_grow_none() {
    let Some(data) = std::env::var_os("SKYRIM_DATA") else {
        return;
    };
    let world = World::open(
        std::path::PathBuf::from(data),
        &[
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ],
    )
    .expect("world");
    let settings = GrassSettings::default();
    let count = |ws: &str, x: i32, y: i32| {
        let id = world.worldspace_id(ws).expect(ws);
        let cell = load_cell_full(&world, id, x, y, false, Some(&settings)).expect("cell");
        assert!(cell.terrain.is_some(), "{ws} {x},{y} has land");
        cell.grass.map_or(0, |g| {
            g.batches.iter().map(|b| b.instances.len()).sum::<usize>()
        })
    };
    // The city worldspace has the tundra's textures but the flag.
    for ws in [
        "WhiterunWorld",
        "LabyrinthianWorld03",
        "DLC1VampireCastleCourtyard",
        "DLC2ApocryphaWorld",
    ] {
        let id = world.worldspace_id(ws).expect(ws);
        assert!(world.worldspace_no_grass(id), "{ws}");
    }
    assert_eq!(count("WhiterunWorld", 4, -1), 0);
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");
    assert!(!world.worldspace_no_grass(tam));
    let tundra = count("Tamriel", 2, -4);
    println!("Tamriel 2,-4: {tundra} instances");
    assert!(tundra > 1000);
}
