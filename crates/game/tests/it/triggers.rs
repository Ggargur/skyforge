//! The actors the AI runs against trigger volumes.

use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_ai::{ActorSpec, Ai, AiConfig};
use sky_game::ai::sense_actors;
use sky_loadorder::GlobalFormId;
use sky_physics::testutil::{Body, NifWriter};
use sky_physics::{CollisionWorld, LayerMask, ModelSource, PlayerConfig};

#[test]
fn an_actor_enters_a_volume_it_stands_in_and_leaves_it_when_gone() {
    let source: ModelSource = Arc::new(|_: &str| {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", Body::new(3, 12, 0.0, 7).bytes());
        w.box_shape([3.0, 3.0, 3.0], 0.0);
        Ok(w.bytes())
    });
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    world.add_reference(9, "meshes/zone.nif", Mat4::from_translation(Vec3::ZERO));
    assert!(world.settle(Duration::from_secs(5)));
    world.step();

    let actor = GlobalFormId::new(0, 0x50);
    let mut ai = Ai::new(AiConfig::default());
    ai.add(ActorSpec {
        reference: actor,
        packages: Vec::new(),
        feet: Vec3::new(0.0, 0.0, 10.0),
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    });
    let mut sense = |ai: &Ai, disabled: bool| {
        sense_actors(ai, &mut world, |_| disabled);
        world
            .take_trigger_events()
            .iter()
            .map(|e| (e.trigger, e.occupant, e.entered))
            .collect::<Vec<_>>()
    };
    let (entered, left) = ((9, actor.0, true), (9, actor.0, false));
    assert_eq!(sense(&ai, false), [entered]);
    assert_eq!(sense(&ai, false), []);
    // Disabled: it leaves, and enters again when enabled.
    assert_eq!(sense(&ai, true), [left]);
    assert_eq!(sense(&ai, false), [entered]);
    // No longer run (its cell unloaded).
    ai.remove(actor);
    assert_eq!(sense(&ai, false), [left]);
}
