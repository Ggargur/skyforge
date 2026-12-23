//! The textures of effects' own materials, particles above all, against
//! the streaming budget and while they load (#449). Needs a GPU (or a
//! software adapter) and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it particle_textures_real:: -- --ignored`

use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};

use crate::effects_real::vanilla_vfs;

/// The splash under the stream from Whiterun's drain.
const SPLASH: &str = "meshes/effects/fxsplashlargechurn.nif";
const SIZE: u32 = 256;

fn camera() -> FlyCamera {
    FlyCamera {
        yaw: 90f32.to_radians(),
        position: Vec3::new(0.0, -500.0, 60.0),
        ..Default::default()
    }
}

/// Plays the splash for two seconds with `budget` bytes of GPU streaming
/// and returns the last frame.
fn play(gpu: &Gpu, budget: Option<u64>) -> Vec<u8> {
    let mut r = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    if let Some(b) = budget {
        scene.set_gpu_budget(b);
    }
    let camera = camera();
    scene.set_animation_view(Some(camera.position));
    scene.set_effect(1, SPLASH, Mat4::IDENTITY, None);
    for f in 0..60 {
        scene.set_animation_time(f64::from(f) / 30.0);
        scene.update(&mut r, usize::MAX);
        scene.wait_idle(&mut r, Duration::from_secs(10));
    }
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    let plan = scene.frame_plan(camera.position);
    assert!(!plan.particles.draws.is_empty(), "particles drawn");
    r.render(
        &target.view,
        (SIZE, SIZE),
        &camera,
        &Lighting::default(),
        &plan,
        wgpu::Color::BLACK,
    );
    target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback")
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_budget_too_small_does_not_take_the_textures_of_particles() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let roomy = play(&gpu, None);
    let tight = play(&gpu, Some(0));
    let differ = roomy
        .iter()
        .zip(&tight)
        .filter(|(a, b)| a.abs_diff(**b) > 8)
        .count();
    assert_eq!(differ, 0, "channels that differ from the roomy frame");
}

/// Until its textures are there a particle system is not drawn: bound to
/// the white fallback each quad would be a flat square.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn particles_wait_for_their_textures() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let camera = camera();
    scene.set_animation_view(Some(camera.position));
    scene.set_effect(1, SPLASH, Mat4::IDENTITY, None);
    for f in 0..60 {
        scene.set_animation_time(f64::from(f) / 30.0);
        // No texture is uploaded: the model is, and the particles born.
        scene.update(&mut r, 0);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(scene.frame_plan(camera.position).particles.draws.is_empty());
    scene.set_animation_time(2.1);
    scene.update(&mut r, usize::MAX);
    scene.wait_idle(&mut r, Duration::from_secs(30));
    scene.set_animation_time(2.2);
    scene.update(&mut r, usize::MAX);
    assert!(!scene.frame_plan(camera.position).particles.draws.is_empty());
}

/// The hold is the effect's: with it gone, over the budget its textures
/// are evicted like any other.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_textures_of_an_effect_that_ended_are_evicted() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    scene.set_gpu_budget(0);
    scene.set_animation_view(Some(camera().position));
    scene.set_effect(1, SPLASH, Mat4::IDENTITY, None);
    let mut frame = 0u32;
    let mut run = |scene: &mut Scene, r: &mut Renderer, frames: u32| {
        for _ in 0..frames {
            frame += 1;
            scene.set_animation_time(f64::from(frame) / 30.0);
            scene.update(r, usize::MAX);
            scene.wait_idle(r, Duration::from_secs(10));
        }
    };
    run(&mut scene, &mut r, 30);
    assert!(scene.stats().textures_resident > 0);
    // Stopping: the particles still alive are drawn, so they are held.
    scene.remove_effect(1, true);
    run(&mut scene, &mut r, 3);
    assert!(scene.stats().textures_resident > 0, "held while it stops");
    scene.remove_effect(1, false);
    run(&mut scene, &mut r, 3);
    assert_eq!(scene.stats().textures_resident, 0);
}
