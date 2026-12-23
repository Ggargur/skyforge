//! Headless GPU render of vanilla spell art played as effects: the
//! models' sequences, billboards and particles, frame by frame. Needs a
//! GPU (or a software adapter) and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it effects_real:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory). `SKY_FX_MODELS` (comma-separated `model[:sequence]`)
//! renders others, `SKY_FX_DISTANCE` sets the camera's distance (units).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};
use sky_vfs::Vfs;

const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.02,
    g: 0.02,
    b: 0.03,
    a: 1.0,
};

pub(crate) fn vanilla_vfs() -> Arc<Vfs> {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Skyrim - ") && n.ends_with(".bsa"))
        })
        .collect();
    archives.sort();
    Arc::new(Vfs::builder().archives(archives).build().expect("mount"))
}

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save(pixels: &[u8], size: u32, name: &str) {
    let path = out_dir().join(format!("{name}.png"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(pixels).expect("png data");
}

/// Plays `model` (its `sequence`) for `seconds` at 30 frames a second,
/// the camera `distance` units away; returns the largest coverage of the
/// frames drawn (share of pixels lit above the clear colour) and saves
/// the last.
fn play(gpu: &Gpu, model: &str, sequence: Option<&str>, seconds: f64, distance: f32) -> f64 {
    let size = 384;
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let camera = FlyCamera {
        yaw: 90f32.to_radians(),
        pitch: 0.0,
        position: Vec3::new(0.0, -distance, 0.0),
        ..Default::default()
    };
    scene.set_animation_view(Some(camera.position));
    // Firebolt's impact model is an addon node of index 9; the masters'
    // `ADDN` 9 plays this (see sky-game's `spell_art_real`).
    scene.set_addon_models([(9, "meshes/mps/mpsfireboltimpact01.nif".to_owned())].into());
    scene.set_effect(1, model, Mat4::IDENTITY, sequence);
    let target = Offscreen::new(&gpu.device, size, size, renderer.color_format());
    let mut t = 0.0;
    let mut best = 0.0f64;
    let name = format!(
        "fx_{}",
        model
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(model)
            .trim_end_matches(".nif")
    );
    // Wait for the model and its textures before the clock starts.
    for _ in 0..600 {
        scene.update(&mut renderer, 64);
        if scene.wait_idle(&mut renderer, Duration::from_millis(50)) && scene.effect_count() > 0 {
            break;
        }
    }
    let frames = (seconds * 30.0) as usize;
    for f in 0..=frames {
        scene.set_animation_time(t);
        scene.update(&mut renderer, 64);
        if f % 5 == 0 || f == frames {
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                (size, size),
                &camera,
                &Lighting::default(),
                &plan,
                CLEAR,
            );
            let pixels = target
                .read_rgba8(&gpu.device, &gpu.queue)
                .expect("readback");
            let lit = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3].iter().any(|c| *c > 24))
                .count();
            best = best.max(lit as f64 / f64::from(size * size));
            if std::env::var_os("SKY_FX_ALL_FRAMES").is_some() || f == frames {
                save(&pixels, size, &format!("{name}_{f:03}"));
            }
        }
        t += 1.0 / 30.0;
    }
    println!("{name} ({sequence:?}): coverage up to {:.1}%", best * 100.0);
    best
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn spell_art_plays() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    if let Ok(list) = std::env::var("SKY_FX_MODELS") {
        for m in list.split(',') {
            let (model, seq) = match m.split_once(':') {
                Some((m, s)) => (m, Some(s)),
                None => (m, None),
            };
            let distance = std::env::var("SKY_FX_DISTANCE")
                .ok()
                .and_then(|d| d.parse().ok())
                .unwrap_or(120.0);
            play(&gpu, model, seq, 2.0, distance);
        }
        return;
    }
    // The fire in the hand, charged, and Firebolt's impact.
    let hand = play(
        &gpu,
        "meshes/magic/fireball01handeffects.nif",
        Some("mReady"),
        2.0,
        80.0,
    );
    assert!(hand > 0.005, "the hand's fire covers {:.2}%", hand * 100.0);
    let impact = play(
        &gpu,
        "meshes/effects/impacteffects/fireballimpact01.nif",
        None,
        1.0,
        200.0,
    );
    assert!(impact > 0.005, "the impact covers {:.2}%", impact * 100.0);
}
