//! Renders the Bannered Mare's NPCs offscreen, playing their idle, at two
//! animation times.
//! Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test actors_real -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::adapt;
use sky_game::setup::load_cell;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};

const SIZE: (u32, u32) = (1280, 720);

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save_png(path: &std::path::Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

/// Median wall time of `n` frames (render + wait for the GPU).
fn frame_time(
    gpu: &Gpu,
    r: &mut Renderer,
    target: &Offscreen,
    camera: &FlyCamera,
    lighting: &sky_render::Lighting,
    plan: &sky_render::batch::FramePlan,
    n: usize,
) -> Duration {
    let mut times: Vec<Duration> = (0..n)
        .map(|_| {
            let t = Instant::now();
            r.render(
                &target.view,
                SIZE,
                camera,
                lighting,
                plan,
                wgpu::Color::BLACK,
            );
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            t.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[n / 2]
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_bannered_mare_npcs() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("load cell");
    let scene_records = setup
        .world
        .interior("WhiterunBanneredMare")
        .expect("assemble");
    // Actor assembly: the record work for every ACHR of the cell.
    let t = Instant::now();
    for a in &scene_records.actors {
        setup
            .world
            .actor_appearance(a.base, a.reference)
            .expect("appearance");
    }
    let per_actor = t.elapsed() / scene_records.actors.len().max(1) as u32;
    let actors: Vec<_> = scene_records
        .actors
        .iter()
        .filter(|a| adapt::is_visible(&a.flags))
        .collect();
    println!(
        "{} actors ({} visible), assembly {per_actor:.2?} per actor",
        scene_records.actors.len(),
        actors.len()
    );
    assert!(actors.len() >= 5);

    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    let t0 = Instant::now();
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    let stats = scene.stats();
    println!("resident after {:.2?}: {stats:?}", t0.elapsed());
    for (p, e) in scene.failures().iter().take(10) {
        println!("  failed {p}: {e}");
    }
    assert_eq!(stats.actors, actors.len());
    assert!(stats.actors_drawn >= 5, "{stats:?}");
    let skinned = scene.skinned_items().len();
    println!(
        "{skinned} skinned draws, {} bones, palette built in {} us, {} actors animated, posed in {} us",
        stats.palette_bones, stats.palette_build_us, stats.actors_animated, stats.pose_us
    );
    assert!(stats.actors_animated >= 5, "{stats:?}");

    // One portrait per actor: the camera 120 units in front of the actor
    // (actors face +Y rotated by their heading), at chest height, looking
    // back at it; plus the spawn view.
    let dir = out_dir();
    let mut camera = FlyCamera {
        position: setup.spawn.position,
        yaw: setup.spawn.yaw,
        ..FlyCamera::default()
    };
    let plan = scene.frame_plan(camera.position);
    renderer.render(
        &target.view,
        SIZE,
        &camera,
        &setup.lighting,
        &plan,
        wgpu::Color::BLACK,
    );
    let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
    save_png(&dir.join("mare-actors-spawn.png"), &px);
    // Two animation times, 2.5 s apart (the idle lasts about 9 s).
    for (label, t) in [("a", 1.0), ("b", 3.5)] {
        scene.set_animation_time(t);
        scene.update(&mut renderer, 0);
        for (k, a) in actors.iter().enumerate() {
            let h = a.transform.rotation[2];
            let facing = Vec3::new(h.sin(), h.cos(), 0.0);
            let feet = Vec3::from(a.transform.position);
            camera.position = feet + facing * 150.0 + Vec3::Z * 90.0;
            // Yaw 0 looks along +X, counter-clockwise; look back at the actor.
            let back = -facing;
            camera.yaw = back.y.atan2(back.x);
            camera.pitch = -0.1;
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                SIZE,
                &camera,
                &setup.lighting,
                &plan,
                wgpu::Color::BLACK,
            );
            let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
            let path = dir.join(format!("mare-actor-{k}-{label}.png"));
            save_png(&path, &px);
            println!(
                "actor {k} {:?} ({} parts) t={t}: {}",
                a.reference,
                a.appearance.parts.len(),
                path.display()
            );
        }
    }

    // Posing cost per frame: the cell's actors, then 25 copies of each.
    let mut pose_us = Vec::new();
    for k in 0..30 {
        scene.set_animation_time(5.0 + f64::from(k) / 60.0);
        scene.update(&mut renderer, 0);
        pose_us.push(scene.stats().pose_us);
    }
    pose_us.sort_unstable();
    let n = scene.stats().actors_animated;
    println!("posing {n} actors: median {} us per frame", pose_us[15]);
    let mut many = Scene::new(setup.vfs.clone(), 4);
    let copies: Vec<_> = setup
        .instances
        .iter()
        .filter(|i| i.actor.is_some())
        .flat_map(|i| {
            (0..25).map(move |c| {
                let mut i = i.clone();
                i.model = format!("{}#{c}", i.model);
                i
            })
        })
        .collect();
    many.add_instances(copies);
    assert!(many.wait_idle(&mut renderer, Duration::from_secs(120)));
    let mut pose_us = Vec::new();
    for k in 0..30 {
        many.set_animation_time(5.0 + f64::from(k) / 60.0);
        many.update(&mut renderer, 0);
        pose_us.push(many.stats().pose_us);
    }
    pose_us.sort_unstable();
    let s = many.stats();
    println!(
        "posing {} of {} animated actors ({} palette bones): median {} us per frame",
        s.actors_posed, s.actors_animated, s.palette_bones, pose_us[15]
    );

    // GPU skinning cost: the spawn view with and without the skinned draws.
    camera.position = setup.spawn.position;
    camera.yaw = setup.spawn.yaw;
    camera.pitch = 0.0;
    let with = scene.frame_plan(camera.position);
    let mut without = with.clone();
    without.skinned.clear();
    without.skinned_instances.clear();
    frame_time(
        &gpu,
        &mut renderer,
        &target,
        &camera,
        &setup.lighting,
        &with,
        10,
    );
    let t_with = frame_time(
        &gpu,
        &mut renderer,
        &target,
        &camera,
        &setup.lighting,
        &with,
        60,
    );
    let t_without = frame_time(
        &gpu,
        &mut renderer,
        &target,
        &camera,
        &setup.lighting,
        &without,
        60,
    );
    println!(
        "frame with actors {t_with:.2?}, without {t_without:.2?} ({} skinned draws)",
        with.skinned.len()
    );
}

/// A corpse placed "starts dead" (Abandoned Prison) lies on its back where
/// it was placed, unanimated; the living are not in the cell's first view.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_a_corpse_lying_down() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, "AbandonedPrison01").expect("load cell");
    let records = setup.world.interior("AbandonedPrison01").expect("assemble");
    let corpse = records
        .actors
        .iter()
        .find(|a| a.flags.starts_dead && adapt::is_visible(&a.flags))
        .expect("a corpse");
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    let stats = scene.stats();
    assert!(stats.actors_drawn >= 1, "{stats:?}");
    assert!(
        stats.actors_animated < stats.actors,
        "the dead are not animated: {stats:?}"
    );
    // From the side and above, looking down at the body.
    let feet = Vec3::from(corpse.transform.position);
    let eye = feet + Vec3::new(-160.0, -160.0, 170.0);
    let to = feet + Vec3::Z * 10.0 - eye;
    let camera = FlyCamera {
        position: eye,
        yaw: to.y.atan2(to.x),
        pitch: (to.z / to.truncate().length()).atan(),
        ..FlyCamera::default()
    };
    let mut lighting = setup.lighting.clone();
    lighting.ambient = Vec3::splat(0.5);
    lighting.ambient_cube = None;
    let plan = scene.frame_plan(camera.position);
    renderer.render(
        &target.view,
        SIZE,
        &camera,
        &lighting,
        &plan,
        wgpu::Color::BLACK,
    );
    let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
    let path = out_dir().join("prison-corpse.png");
    save_png(&path, &px);
    println!("corpse {:?}: {}", corpse.reference, path.display());
}
