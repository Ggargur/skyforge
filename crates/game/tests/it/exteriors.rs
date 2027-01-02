//! Renders Tamriel exteriors offscreen (streamed 5×5 grids with landscape).
//! Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it exteriors:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::sky::{DEFAULT_TIME_SCALE, Sky, SkyClock, open_sky};
use sky_game::stream::StreamConfig;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};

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
    /// Aims at the sun (or moon) at each hour instead of `heading`/`pitch`.
    sun: bool,
}

fn render_views(gpu: &Gpu, at: (i32, i32), views: &[View]) {
    render_views_at(gpu, at, views, &[]);
}

/// Renders every view, once without sky when `hours` is empty (the legacy
/// fixed lighting) or once per hour with the worldspace's default weather.
fn render_views_at(gpu: &Gpu, at: (i32, i32), views: &[View], hours: &[f32]) {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let t0 = Instant::now();
    // `SKY_WORLDSPACE` (EditorID) renders another worldspace than Tamriel.
    let ws = std::env::var("SKY_WORLDSPACE").unwrap_or_else(|_| "Tamriel".to_owned());
    let setup = open_worldspace(&data, None, None, &ws, at).expect("open worldspace");
    println!("{ws} opened in {:.2?}", setup.elapsed);
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    // Streams and pools (`BSWaterShaderProperty` meshes), as the viewer
    // draws them.
    sky_game::water::set_mesh_water(&mut scene, setup.mesh_water.clone(), &setup.water_types);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut stream = ExteriorStream::new(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
    );
    let mut lighting = ExteriorStream::default_lighting();
    let mut sky = if hours.is_empty() {
        None
    } else {
        let data = open_sky(&setup.world, setup.worldspace, None)
            .expect("sky")
            .expect("the worldspace has a climate");
        println!(
            "climate {}, weather {}",
            data.climate.edid, data.weather.edid
        );
        let sky = Sky::new(data, SkyClock::new(12.0, DEFAULT_TIME_SCALE));
        sky.load(&mut renderer, &setup.vfs);
        Some(sky)
    };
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
        let plan = scene.frame_plan(camera.position);
        let runs: Vec<Option<f32>> = if hours.is_empty() {
            vec![None]
        } else {
            hours.iter().map(|h| Some(*h)).collect()
        };
        let mut means = Vec::new();
        for hour in runs {
            let (name, clear) = match (hour, sky.as_mut()) {
                (Some(h), Some(sky)) => {
                    sky.clock = SkyClock::new(h, 0.0);
                    let points = std::mem::take(&mut lighting.points);
                    lighting = sky.apply(&mut renderer, points);
                    let c = lighting.fog.map_or(Vec3::ZERO, |f| f.clear_color());
                    let clear = wgpu::Color {
                        r: f64::from(c.x),
                        g: f64::from(c.y),
                        b: f64::from(c.z),
                        a: 1.0,
                    };
                    (format!("{}-h{h:02.0}", v.name), clear)
                }
                _ => (v.name.to_owned(), CLEAR),
            };
            let mut camera = camera;
            if v.sun
                && let Some(sky) = sky.as_ref()
            {
                let d = sky.state().sun.to_sun;
                let heading = d[0].atan2(d[1]);
                camera.yaw = std::f32::consts::FRAC_PI_2 - heading;
                camera.pitch = d[2].asin() - 0.1;
            }
            renderer.render(&target.view, SIZE, &camera, &lighting, &plan, clear);
            // `SKY_BENCH=n`: n more frames of the same view, timed to the
            // GPU finishing them.
            if let Some(n) = std::env::var("SKY_BENCH")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
            {
                let t = Instant::now();
                for _ in 0..n {
                    renderer.render(&target.view, SIZE, &camera, &lighting, &plan, clear);
                }
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("poll");
                println!(
                    "{name}: {:.3} ms per frame over {n} frames",
                    t.elapsed().as_secs_f64() * 1e3 / f64::from(n.max(1))
                );
            }
            let px = target
                .read_rgba8(&gpu.device, &gpu.queue)
                .expect("readback");
            let path = dir.join(format!("{name}.png"));
            save_png(&path, &px);
            let cov = coverage(&px);
            println!("{name}: coverage {:.1}%, {}", cov * 100.0, path.display());
            if hour.is_none() {
                assert!(cov > 0.3, "{name}: mostly empty");
            } else {
                means.push((hour.unwrap_or(0.0), mean_rgb(&px, 0..SIZE.1 / 4)));
            }
        }
        // The top of the frame is sky: the day sky is bluer and brighter
        // than the night sky.
        let at = |h: f32| means.iter().find(|m| m.0 == h).map(|m| m.1);
        if let (Some(day), Some(night)) = (at(12.0), at(23.0)) {
            println!("sky mean rgb: day {day:?} night {night:?}");
            assert!(day[2] > day[0], "day sky is blue");
            assert!(
                day.iter().sum::<f32>() > night.iter().sum::<f32>() * 1.5,
                "day brighter than night"
            );
        }
    }
}

/// Mean RGB (0..255) over the pixel rows `rows`.
fn mean_rgb(px: &[u8], rows: std::ops::Range<u32>) -> [f32; 3] {
    let w = SIZE.0 as usize;
    let mut sum = [0.0f64; 3];
    let mut n = 0.0;
    for y in rows {
        for x in 0..w {
            let i = (y as usize * w + x) * 4;
            for c in 0..3 {
                sum[c] += f64::from(px[i + c]);
            }
            n += 1.0;
        }
    }
    [
        (sum[0] / n) as f32,
        (sum[1] / n) as f32,
        (sum[2] / n) as f32,
    ]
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
                sun: false,
            },
            // High above the plains, looking down at the cell seams.
            View {
                name: "tamriel-whiterun-above",
                eye: Vec3::new(18432.0, -14000.0, 1500.0),
                heading: 0.0,
                pitch: -45.0,
                sun: false,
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
                sun: false,
            },
            // Close to the ground, for texture tiling and layer blending.
            View {
                name: "tamriel-riverwood-ground",
                eye: Vec3::new(21000.0, -46500.0, 300.0),
                heading: 45.0,
                pitch: -35.0,
                sun: false,
            },
        ],
    );
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_whiterun_sky_at_hours() {
    render_views_at(
        &gpu(),
        (4, -3),
        &[
            // The approach to the gate, looking north with the sky above it.
            View {
                name: "sky-whiterun-north",
                eye: Vec3::new(19300.0, -11500.0, -3000.0),
                heading: 0.0,
                pitch: 12.0,
                sun: false,
            },
            // Looking east, where the sun rises.
            View {
                name: "sky-whiterun-east",
                eye: Vec3::new(19300.0, -11500.0, -3000.0),
                heading: 90.0,
                pitch: 18.0,
                sun: false,
            },
            // Straight at the sun (the moon at night).
            View {
                name: "sky-whiterun-sun",
                eye: Vec3::new(19300.0, -11500.0, -3000.0),
                heading: 0.0,
                pitch: 0.0,
                sun: true,
            },
            // Looking west, where it sets.
            View {
                name: "sky-whiterun-west",
                eye: Vec3::new(19300.0, -11500.0, -3000.0),
                heading: 270.0,
                pitch: 18.0,
                sun: false,
            },
        ],
        &[6.0, 12.0, 19.0, 23.0],
    );
}

/// Renders the views in `$SKY_VIEWS` (`;`-separated `name x y z heading
/// pitch`) of Tamriel (or the worldspace `$SKY_WORLDSPACE` names) at noon,
/// for looking at a spot found in the data.
#[test]
#[ignore = "needs a GPU, SKYRIM_DATA and SKY_VIEWS"]
fn renders_tamriel_views_from_env() {
    let Ok(spec) = std::env::var("SKY_VIEWS") else {
        eprintln!("skipped: set SKY_VIEWS to the views to render");
        return;
    };
    let views: Vec<View> = spec
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let f: Vec<&str> = s.split_whitespace().collect();
            let n = |i: usize| f[i].parse::<f32>().expect("number");
            View {
                name: f[0].to_owned().leak(),
                eye: Vec3::new(n(1), n(2), n(3)),
                heading: n(4),
                pitch: n(5),
                sun: false,
            }
        })
        .collect();
    let first = views.first().expect("a view").eye;
    let at = sky_world::grid_of(first.x, first.y);
    render_views_at(&gpu(), at, &views, &[12.0]);
}
