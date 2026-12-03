//! Renders Tamriel exteriors offscreen (streamed 5×5 grids with landscape).
//! Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test exteriors -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::stream::StreamConfig;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace, plan_frame};

const SIZE: (u32, u32) = (1280, 720);
/// Sky-ish clear colour; no sky is drawn yet.
const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.55,
    g: 0.65,
    b: 0.8,
    a: 1.0,
};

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

/// Fraction of pixels that differ from the clear colour.
fn coverage(px: &[u8]) -> f64 {
    let c = [140u8, 166, 204];
    let covered = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| (0..3).any(|i| p[i].abs_diff(c[i]) > 2))
        .count();
    covered as f64 / f64::from(SIZE.0 * SIZE.1)
}

/// A named view: camera position, compass heading in degrees (clockwise
/// from north) and pitch in degrees.
struct View {
    name: &'static str,
    eye: Vec3,
    heading: f32,
    pitch: f32,
}

fn render_views(gpu: &Gpu, at: (i32, i32), views: &[View]) {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let t0 = Instant::now();
    let setup = open_worldspace(&data, None, None, "Tamriel", at).expect("open Tamriel");
    println!("Tamriel opened in {:.2?}", setup.elapsed);
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut stream = ExteriorStream::new(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
    );
    let mut lighting = ExteriorStream::default_lighting();
    let dir = out_dir();
    for v in views {
        let h = v.heading.to_radians();
        let camera = FlyCamera {
            position: v.eye,
            yaw: std::f32::consts::FRAC_PI_2 - h,
            pitch: v.pitch.to_radians(),
            ..FlyCamera::default()
        };
        let t = Instant::now();
        let deadline = t + Duration::from_secs(300);
        // Stream until the grid around the camera is resident.
        loop {
            stream.update(&mut scene, camera.position, 0.016);
            if let Some(l) = stream.take_lights() {
                lighting.points = l;
            }
            scene.update(&mut renderer, 64 << 20);
            if stream.grid_resident(camera.position) && stream.in_flight() == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "grid never became resident");
            std::thread::sleep(Duration::from_millis(2));
        }
        let cells = t.elapsed();
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
        println!(
            "{}: 5x5 cells in {cells:.2?}, all resident in {:.2?} (since open {:.2?}): {} cells, {} terrain, {:?}",
            v.name,
            t.elapsed(),
            t0.elapsed(),
            stream.cells_loaded(),
            scene.terrain_cells(),
            scene.stats()
        );
        for (g, e) in stream.failures() {
            println!("  cell {g:?} failed: {e}");
        }
        for (p, e) in scene.failures().iter().take(5) {
            println!("  failed {p}: {e}");
        }
        assert!(stream.failures().is_empty());
        let plan = plan_frame(&scene.draw_items(), camera.position);
        renderer.render(&target.view, SIZE, &camera, &lighting, &plan, CLEAR);
        let px = target
            .read_rgba8(&gpu.device, &gpu.queue)
            .expect("readback");
        let path = dir.join(format!("{}.png", v.name));
        save_png(&path, &px);
        let cov = coverage(&px);
        println!(
            "{}: coverage {:.1}%, {}",
            v.name,
            cov * 100.0,
            path.display()
        );
        assert!(cov > 0.3, "{}: mostly empty", v.name);
    }
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu")
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_whiterun_from_outside_the_gate() {
    render_views(
        &gpu(),
        (4, -3),
        &[
            // On the approach south of the main gate (19312, -7424), facing it.
            View {
                name: "tamriel-whiterun-gate",
                eye: Vec3::new(19300.0, -11500.0, -3000.0),
                heading: 0.0,
                pitch: -8.0,
            },
            // High above the plains, looking down at the cell seams.
            View {
                name: "tamriel-whiterun-above",
                eye: Vec3::new(18432.0, -14000.0, 1500.0),
                heading: 0.0,
                pitch: -45.0,
            },
        ],
    );
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_riverwood() {
    render_views(
        &gpu(),
        (5, -11),
        &[
            // South of the village, looking north up the main street.
            View {
                name: "tamriel-riverwood",
                eye: Vec3::new(21500.0, -47800.0, 700.0),
                heading: 10.0,
                pitch: -12.0,
            },
            // Close to the ground, for texture tiling and layer blending.
            View {
                name: "tamriel-riverwood-ground",
                eye: Vec3::new(21000.0, -46500.0, 300.0),
                heading: 45.0,
                pitch: -35.0,
            },
        ],
    );
}
