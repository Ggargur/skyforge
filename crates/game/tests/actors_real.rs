//! Renders the Bannered Mare's NPCs offscreen, skinned in their rest pose.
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
        "{skinned} skinned draws, {} bones, palette built in {} us",
        stats.palette_bones, stats.palette_build_us
    );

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
    for (k, a) in actors.iter().enumerate() {
        let h = a.transform.rotation[2];
        let facing = Vec3::new(h.sin(), h.cos(), 0.0);
        let feet = Vec3::from(a.transform.position);
        camera.position = feet + facing * 130.0 + Vec3::Z * 100.0;
        // Yaw 0 looks along +X, counter-clockwise; look back at the actor.
        let back = -facing;
        camera.yaw = back.y.atan2(back.x);
        camera.pitch = -0.15;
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
        let path = dir.join(format!("mare-actor-{k}.png"));
        save_png(&path, &px);
        println!(
            "actor {k} {:?} ({} parts): {}",
            a.reference,
            a.appearance.parts.len(),
            path.display()
        );
    }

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
