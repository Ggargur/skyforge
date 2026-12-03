//! Headless GPU render of vanilla meshes. Needs a GPU (or a software
//! adapter such as lavapipe) and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --release --test headless -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default `/tmp/claude-1000/render-out`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_render::{FlyCamera, Gpu, Instance, Lighting, Offscreen, Renderer, Scene, plan_frame};
use sky_vfs::Vfs;

const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.1,
    g: 0.2,
    b: 0.3,
    a: 1.0,
};

fn vanilla_vfs() -> Arc<Vfs> {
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
    let d =
        std::env::var("SKY_RENDER_OUT").unwrap_or_else(|_| "/tmp/claude-1000/render-out".into());
    let d = PathBuf::from(d);
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

/// Renders `instances` framed by the camera; returns RGBA8 pixels.
fn render(gpu: &Gpu, instances: Vec<Instance>, size: u32, name: &str) -> (Vec<u8>, f64) {
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT);
    let mut scene = Scene::new(vanilla_vfs(), 4);
    scene.add_instances(instances);
    assert!(
        scene.wait_idle(&mut renderer, Duration::from_secs(120)),
        "streaming timed out"
    );
    let stats = scene.stats();
    println!("{name}: {stats:?}");
    for (path, err) in scene.failures() {
        println!("  failed {path}: {err}");
    }
    assert!(stats.models_resident > 0 && stats.models_failed == 0);
    assert_eq!(stats.textures_failed, 0);

    let mut camera = FlyCamera::default();
    let bounds = scene.bounds().expect("bounds");
    camera.frame(&bounds);
    if let Ok(z) = std::env::var("SKY_ZOOM") {
        let z: f32 = z.parse().expect("zoom");
        camera.position = bounds.center() + (camera.position - bounds.center()) / z;
    }
    let target = Offscreen::new(&gpu.device, size, size);
    let plan = plan_frame(&scene.draw_items(), camera.position);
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
    let bg = [
        (CLEAR.r * 255.0).round() as u8,
        (CLEAR.g * 255.0).round() as u8,
        (CLEAR.b * 255.0).round() as u8,
    ];
    let covered = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3].iter().zip(&bg).any(|(a, b)| a.abs_diff(*b) > 2))
        .count();
    let coverage = covered as f64 / f64::from(size * size);

    let path = out_dir().join(format!("{name}.png"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(&pixels).expect("png data");
    println!(
        "{name}: {} draws, coverage {:.1}%, saved {}",
        plan.draw_count(),
        coverage * 100.0,
        path.display()
    );
    (pixels, coverage)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_vanilla_barrel() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    println!("adapter: {}", gpu.adapter_name());
    let (_, coverage) = render(
        &gpu,
        vec![Instance {
            model: "meshes/clutter/barrel01.nif".into(),
            transform: Mat4::IDENTITY,
        }],
        512,
        "barrel01",
    );
    assert!(coverage > 0.05, "only {:.2}% covered", coverage * 100.0);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_instanced_and_alpha_tested_meshes() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut instances: Vec<Instance> = (0..5)
        .map(|i| Instance {
            model: "Meshes\\Clutter\\Barrel01.nif".into(),
            transform: Mat4::from_translation(Vec3::new(i as f32 * 60.0, 0.0, 0.0)),
        })
        .collect();
    // An alpha-tested tree, wherever the archive keeps it.
    let fern = vanilla_vfs()
        .list("meshes/")
        .find(|p| p.ends_with("/treepineforest01.nif"))
        .expect("treepineforest01.nif")
        .to_owned();
    println!("alpha-tested mesh: {fern}");
    instances.push(Instance {
        model: fern,
        transform: Mat4::from_translation(Vec3::new(0.0, 120.0, 0.0)),
    });
    let (_, coverage) = render(&gpu, instances, 768, "barrels_and_pine");
    assert!(coverage > 0.03, "only {:.2}% covered", coverage * 100.0);
}
