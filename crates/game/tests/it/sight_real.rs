//! Line of sight on the real game data.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::physics::{collision_layers, vfs_source};
use sky_game::sight::Looked;
use sky_physics::CollisionWorld;

/// The word wall of High Gate Ruins: `WordWallTriggerScript` teaches only
/// while the player `HasLOS` of a marker, and these lie inside the wall.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_markers_inside_a_word_wall_are_seen_from_before_it() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let cell = sky_game::setup::load_cell(&data, None, None, "HighGateRuins03").expect("load");
    let trigger = Vec3::new(352.0, -1312.0, -96.0);
    let layers = collision_layers(&cell.world).unwrap_or_default();
    let mut world = CollisionWorld::with_layers(vfs_source(Arc::clone(&cell.vfs)), 4, layers);
    for i in cell.instances.iter().filter(|i| i.actor.is_none()) {
        world.add_instance(&i.model, i.transform);
    }
    world.set_focus(trigger);
    assert!(world.settle(Duration::from_secs(60)), "never settled");
    world.step();
    // Where the trigger's `lookTargetWord01` to `03` are.
    for marker in [
        Vec3::new(10.6, -1206.5, -177.1),
        Vec3::new(20.1, -1333.2, -91.4),
        Vec3::new(16.5, -1288.2, -171.1),
    ] {
        let looked = Looked::object(marker, Vec3::ZERO, Vec3::ZERO);
        let way = (trigger - marker).truncate().normalize().extend(0.0);
        let seen = |far: f32| {
            let above = marker + way * far + Vec3::Z * 60.0;
            world
                .still_ground_below(above, 400.0)
                .is_some_and(|ground| {
                    let eye = above.truncate().extend(ground + EYE_HEIGHT);
                    looked.seen_from(eye, Some(&world), |_| true)
                })
        };
        let spots = [100.0, 150.0, 200.0, 250.0].map(seen);
        println!("{marker}: {spots:?}");
        assert!(spots.contains(&true), "{marker}");
    }
}
