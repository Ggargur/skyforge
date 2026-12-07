//! Renders water offscreen: Riverwood's river, Whiterun's creek and an
//! interior with water. Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test water -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::sky::{Sky, SkyClock, open_sky};
use sky_game::stream::StreamConfig;
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};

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

fn gpu() -> Gpu {
    pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu")
}

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

/// A named view: eye, compass heading (degrees clockwise from north) and
/// pitch (degrees).
struct View {
    name: &'static str,
    eye: Vec3,
    heading: f32,
    pitch: f32,
}

fn camera(v: &View) -> FlyCamera {
    FlyCamera {
        position: v.eye,
        yaw: std::f32::consts::FRAC_PI_2 - v.heading.to_radians(),
        pitch: v.pitch.to_radians(),
        ..FlyCamera::default()
    }
}

/// Fraction of pixels whose blue exceeds red by `margin`: water in the
/// default weather reads blue-green against the brown land.
fn bluish(px: &[u8], margin: u8) -> f64 {
    let n = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > p[0].saturating_add(margin))
        .count();
    n as f64 / f64::from(SIZE.0 * SIZE.1)
}

fn clear_of(l: &Lighting) -> wgpu::Color {
    let c = l.fog.map_or(Vec3::ZERO, |f| f.clear_color());
    wgpu::Color {
        r: f64::from(c.x),
        g: f64::from(c.y),
        b: f64::from(c.z),
        a: 1.0,
    }
}

fn render_exterior(gpu: &Gpu, at: (i32, i32), views: &[View], hour: f32) {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", at).expect("open Tamriel");
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    if let Some(s) = setup
        .mesh_water
        .clone()
        .filter(|_| std::env::var_os("NO_NIF_WATER").is_none())
    {
        scene.set_water_mesh_style(s);
    }
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut stream = ExteriorStream::new(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
    );
    let data = open_sky(&setup.world, setup.worldspace, None)
        .expect("sky")
        .expect("climate");
    let sky = Sky::new(data, SkyClock::new(hour, 0.0));
    sky.load(&mut renderer, &setup.vfs);
    let mut points = Vec::new();
    for v in views {
        let cam = camera(v);
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            stream.update(&mut scene, cam.position, 0.016);
            if let Some(l) = stream.take_lights() {
                points = l;
            }
            scene.update(&mut renderer, 64 << 20);
            if stream.grid_resident(cam.position) && stream.in_flight() == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "grid never became resident");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
        scene.update(&mut renderer, 64 << 20);
        let lighting = sky.apply(&mut renderer, points.clone());
        renderer.set_water_time(40.0);
        let plan = scene.frame_plan(cam.position);
        renderer.render(
            &target.view,
            SIZE,
            &cam,
            &lighting,
            &plan,
            clear_of(&lighting),
        );
        let px = target
            .read_rgba8(&gpu.device, &gpu.queue)
            .expect("readback");
        let path = out_dir().join(format!("{}.png", v.name));
        save_png(&path, &px);
        println!(
            "{}: {} water planes, {} cells, bluish {:.1}%, {}",
            v.name,
            scene.water_planes(),
            stream.cells_loaded(),
            bluish(&px, 12) * 100.0,
            path.display()
        );
        for (p, e) in scene.failures().iter().take(5) {
            println!("  failed {p}: {e}");
        }
        assert!(scene.water_planes() > 0, "{}: no water planes", v.name);
    }
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_riverwood_river_at_noon() {
    render_exterior(
        &gpu(),
        (5, -11),
        &[
            // High above the village and the river for the layout.
            View {
                name: "water-riverwood-above",
                eye: Vec3::new(20480.0, -42000.0, 3500.0),
                heading: 0.0,
                pitch: -75.0,
            },
            // Low over the water by the bridge, looking along the river.
            View {
                name: "water-riverwood-bridge",
                eye: Vec3::new(22000.0, -39000.0, 300.0),
                heading: 90.0,
                pitch: -15.0,
            },
        ],
        12.0,
    );
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_whiterun_creek_at_noon() {
    render_exterior(
        &gpu(),
        (5, -4),
        &[
            // Above the stream south-east of Whiterun (water at z -4700).
            View {
                name: "water-whiterun-creek-above",
                eye: Vec3::new(22500.0, -14300.0, -2800.0),
                heading: 0.0,
                pitch: -80.0,
            },
            // Low along the stream.
            View {
                name: "water-whiterun-creek",
                eye: Vec3::new(22500.0, -16800.0, -4000.0),
                heading: 0.0,
                pitch: -20.0,
            },
        ],
        12.0,
    );
}

/// Interior with water, from its spawn point.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_an_interior_with_water() {
    let cell = std::env::var("WATER_CELL").unwrap_or_else(|_| "DeepwoodRedoubt01".to_owned());
    let gpu = gpu();
    let opts = sky_game::water::WaterOptions {
        interior_planes: true,
        nif_meshes: std::env::var_os("NO_NIF_WATER").is_none(),
    };
    let setup =
        sky_game::setup::load_cell_with(&data_dir(), None, None, &cell, opts).expect("load cell");
    let water = setup.water.clone().expect("cell has water");
    println!(
        "{cell}: water at z {} over {:?}..{:?}, style {}",
        water.height, water.min, water.max, water.style.name
    );
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    if std::env::var_os("NO_WATER").is_none() {
        scene.add_water(u64::MAX, water.clone());
    }
    if let Some(s) = setup
        .mesh_water
        .clone()
        .filter(|_| std::env::var_os("NO_NIF_WATER").is_none())
    {
        scene.set_water_mesh_style(s);
    }
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut cam = FlyCamera {
        position: setup.spawn.position,
        yaw: setup.spawn.yaw,
        ..FlyCamera::default()
    };
    // Look at the water from just above it when the spawn is far away.
    if let Ok(x) = std::env::var("WATER_EYE") {
        let v: Vec<f32> = x.split(',').filter_map(|s| s.parse().ok()).collect();
        if v.len() == 5 {
            cam.position = Vec3::new(v[0], v[1], v[2]);
            cam.yaw = std::f32::consts::FRAC_PI_2 - v[3].to_radians();
            cam.pitch = v[4].to_radians();
        }
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    while !scene.wait_idle(&mut renderer, Duration::from_millis(200)) {
        assert!(Instant::now() < deadline, "scene never became idle");
    }
    scene.update(&mut renderer, 64 << 20);
    renderer.set_water_time(40.0);
    let plan = scene.frame_plan(cam.position);
    renderer.render(
        &target.view,
        SIZE,
        &cam,
        &setup.lighting,
        &plan,
        clear_of(&setup.lighting),
    );
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    let path = out_dir().join(format!("water-interior-{cell}.png"));
    save_png(&path, &px);
    println!(
        "{cell}: {} water planes, {}",
        scene.water_planes(),
        path.display()
    );
    assert!(scene.water_planes() <= 1);
}

/// Lists vanilla interiors with water (flag and finite height).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn lists_interiors_with_water() {
    use sky_world::World;
    let names = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = World::open(data_dir(), &names).expect("world");
    let mut found = Vec::new();
    for edid in world
        .interior_edids()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    {
        if let Ok(scene) = world.interior(&edid)
            && let Some(w) = scene.water
        {
            found.push((edid, w.height, sky_game::adapt::spawn(&scene).position.z));
        }
    }
    println!("{} interiors with water", found.len());
    for f in found
        .iter()
        .filter(|f| f.1 != 0.0)
        .chain(found.iter().take(5))
    {
        println!("  {} water z={} spawn z={}", f.0, f.1, f.2);
    }
    assert!(!found.is_empty());
}

/// With the default options no vanilla interior spawns the player under a
/// drawn water plane. Every flagged interior has `XCLW` 0, and dozens of
/// them start well below it (the sanctuary, the Ragged Flagon, Gyldenhul),
/// so interior planes must stay opt-in.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_vanilla_interior_spawns_under_drawn_water() {
    use sky_game::setup::assemble_interior;
    use sky_game::water::WaterOptions;
    use sky_world::World;
    /// Eye height above the spawn feet (about a standing player's).
    const EYE: f32 = 120.0;
    let names = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = World::open(data_dir(), &names).expect("world");
    let (mut flagged, mut under_if_drawn, mut under) = (0, Vec::new(), Vec::new());
    for edid in world
        .interior_edids()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    {
        let Ok(scene) = world.interior(&edid) else {
            continue;
        };
        let Some(w) = scene.water else {
            continue;
        };
        flagged += 1;
        let data = assemble_interior(&world, scene.id, WaterOptions::default()).expect("cell");
        let eye = data.spawn.position.z + EYE;
        if eye < w.height {
            under_if_drawn.push(edid.clone());
        }
        if data.water.as_ref().is_some_and(|p| eye < p.height) {
            under.push(edid);
        }
    }
    println!(
        "{flagged} flagged interiors; {} would spawn under a plane at XCLW: {:?}",
        under_if_drawn.len(),
        &under_if_drawn[..under_if_drawn.len().min(10)]
    );
    assert!(flagged > 100 && !under_if_drawn.is_empty());
    assert!(under.is_empty(), "spawn under drawn water: {under:?}");
}

/// Prints placed references whose model contains `$FIND_MODEL`, in the
/// 7x7 cells around `$PROBE` (default 5,-4), with their base type.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn probe_models_near() {
    use sky_world::World;
    let names = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = World::open(data_dir(), &names).expect("world");
    let ws = world.worldspace_id("Tamriel").expect("Tamriel");
    let needle = std::env::var("FIND_MODEL").unwrap_or_else(|_| "water".to_owned());
    let probe = std::env::var("PROBE").unwrap_or_else(|_| "5,-4".to_owned());
    let v: Vec<i32> = probe.split(',').filter_map(|s| s.parse().ok()).collect();
    for y in v[1] - 3..=v[1] + 3 {
        for x in v[0] - 3..=v[0] + 3 {
            let Ok(Some(c)) = world.exterior(ws, x, y) else {
                continue;
            };
            for i in c
                .scene
                .instances
                .iter()
                .filter(|i| i.model.contains(&needle))
            {
                let p = i.transform.position;
                println!(
                    "({x},{y}) {} {} at {:.0} {:.0} {:.0} scale {}",
                    i.base_type, i.model, p[0], p[1], p[2], i.transform.scale
                );
            }
        }
    }
}

/// Prints the water of the grid cells around a point (`PROBE=cx,cy`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn probe_exterior_water() {
    use sky_world::World;
    let names = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = World::open(data_dir(), &names).expect("world");
    let ws = world.worldspace_id("Tamriel").expect("Tamriel");
    let info = world.worldspace(ws).expect("info");
    println!("default water height {:?}", info.default_water_height);
    let probe = std::env::var("PROBE").unwrap_or_else(|_| "5,-11".to_owned());
    let v: Vec<i32> = probe.split(',').filter_map(|s| s.parse().ok()).collect();
    for y in (v[1] - 2..=v[1] + 2).rev() {
        for x in v[0] - 2..=v[0] + 2 {
            let Ok(Some(c)) = world.exterior(ws, x, y) else {
                continue;
            };
            let (lo, hi) =
                c.land
                    .as_ref()
                    .and_then(|l| l.heights.as_ref())
                    .map_or((0.0, 0.0), |h| {
                        (
                            h.iter().copied().fold(f32::MAX, f32::min),
                            h.iter().copied().fold(f32::MIN, f32::max),
                        )
                    });
            println!(
                "({x},{y}) {}: water {:?} land {lo:.0}..{hi:.0}",
                c.scene.edid,
                c.scene.water.map(|w| (w.height, w.water_type.is_some()))
            );
        }
    }
}
