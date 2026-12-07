//! A dense pile of clutter, for step times (ignored; run in release):
//!
//! ```sh
//! cargo test -p sky-physics --release stress -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use rapier3d::prelude::SharedShape;

use crate::layers::LayerMask;
use crate::loader::ModelSource;
use crate::testutil::{Body, NifWriter};
use crate::world::CollisionWorld;

fn cube() -> Vec<u8> {
    let mut w = NifWriter::new();
    w.node(&[], 1, [0.0; 3], 1.0);
    w.collision_object(0, 2);
    w.block("bhkRigidBody", Body::new(3, 4, 2.0, 1).bytes());
    w.box_shape([0.12, 0.12, 0.12], 0.0);
    w.bytes()
}

fn pct(v: &mut [Duration], p: f32) -> Duration {
    v.sort_unstable();
    v[((v.len() as f32 - 1.0) * p).round() as usize]
}

/// `n` cubes stacked in columns over a floor, all woken at once (the worst
/// case: a table of clutter knocked over), stepped `steps` times. Returns
/// the step times.
fn pile(n: usize, steps: usize) -> Vec<Duration> {
    let model = cube();
    let src: ModelSource = Arc::new(move |_: &str| Ok(model.clone()));
    let mut w = CollisionWorld::new(src, 4, LayerMask::CHARACTER_DEFAULT);
    w.insert_shape(
        SharedShape::cuboid(50.0, 50.0, 1.0),
        Vec3::new(0.0, 0.0, -crate::HAVOK_SCALE),
    );
    // A tilted lattice 20 units apart, ten layers high from 30 units up:
    // it falls into one heap of tumbling cubes.
    let side = (n as f32 / 10.0).sqrt().ceil() as usize;
    for i in 0..n {
        let col = i / 10;
        let (x, y) = ((col % side) as f32 * 20.0, (col / side) as f32 * 20.0);
        let z = 30.0 + (i % 10) as f32 * 20.0;
        let turn = glam::Quat::from_euler(glam::EulerRot::XYZ, i as f32 * 0.7, i as f32 * 1.3, 0.0);
        w.add_reference(
            i as u64 + 1,
            "meshes/cube.nif",
            Mat4::from_rotation_translation(turn, Vec3::new(x, y, z)),
        );
    }
    assert!(w.settle(Duration::from_secs(30)));
    w.activate_all();
    let mut times = Vec::with_capacity(steps);
    for _ in 0..steps {
        let t = Instant::now();
        w.step();
        times.push(t.elapsed());
    }
    let s = w.stats();
    eprintln!(
        "{n} bodies: {} awake after {steps} steps, peak {}",
        s.active_bodies, s.peak_active_bodies
    );
    times
}

#[test]
#[ignore = "timing; run in release"]
fn stress_a_dense_pile() {
    for n in [250, 1000] {
        let mut t = pile(n, 600);
        let first: Vec<Duration> = t[..120].to_vec();
        let mut first = first;
        eprintln!(
            "{n} bodies: step p50 {:.2?} p99 {:.2?} max {:.2?}; first 2 s p99 {:.2?}",
            pct(&mut t, 0.5),
            pct(&mut t, 0.99),
            pct(&mut t, 1.0),
            pct(&mut first, 0.99),
        );
    }
}
