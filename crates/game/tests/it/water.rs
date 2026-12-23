//! Renders water offscreen: Riverwood's river, Whiterun's creek and an
//! interior with water. Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it water:: -- --ignored --nocapture`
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
    /// Place the eye this far under the surface of the water plane at its
    /// x and y instead of at `eye.z`.
    under: Option<f32>,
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
    render_exterior_in(gpu, at, views, hour, None);
}

/// The surface of the water at world `x`, `y`, if its cell has some.
fn surface_at(setup: &sky_game::exterior::ExteriorSetup, x: f32, y: f32) -> Option<f32> {
    let cell = |v: f32| (v / 4096.0).floor() as i32;
    let c = setup
        .world
        .exterior(setup.worldspace, cell(x), cell(y))
        .ok()??;
    c.scene.water.map(|w| w.height)
}

/// [`render_exterior`] under weather `weather` (EditorID; the climate's
/// first by default). File names get the weather as a suffix.
fn render_exterior_in(
    gpu: &Gpu,
    at: (i32, i32),
    views: &[View],
    hour: f32,
    weather: Option<&str>,
) -> Vec<Vec<u8>> {
    let mut shots = Vec::new();
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", at).expect("open Tamriel");
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    if std::env::var_os("NO_NIF_WATER").is_none() {
        sky_game::water::set_mesh_water(&mut scene, setup.mesh_water.clone(), &setup.water_types);
    }
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut stream = ExteriorStream::new(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
    );
    let data = open_sky(&setup.world, setup.worldspace, weather)
        .expect("sky")
        .expect("climate");
    let sky = Sky::new(data, SkyClock::new(hour, 0.0));
    sky.load(&mut renderer, &setup.vfs);
    let mut points = Vec::new();
    for v in views {
        let mut cam = camera(v);
        if let Some(depth) = v.under {
            let surface = surface_at(&setup, v.eye.x, v.eye.y).expect("water under the view");
            cam.position.z = surface - depth;
        }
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
        let path = match weather {
            Some(w) => out_dir().join(format!("{}-{w}.png", v.name)),
            None => out_dir().join(format!("{}.png", v.name)),
        };
        save_png(&path, &px);
        shots.push(px.clone());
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
        assert!(
            v.name.starts_with("tundra") || scene.water_planes() > 0,
            "{}: no water planes",
            v.name
        );
    }
    shots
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
                under: None,
            },
            // Low over the water by the bridge, looking along the river.
            View {
                name: "water-riverwood-bridge",
                eye: Vec3::new(22000.0, -39000.0, 300.0),
                heading: 90.0,
                pitch: -15.0,
                under: None,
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
                under: None,
            },
            // Low along the stream.
            View {
                name: "water-whiterun-creek",
                eye: Vec3::new(22500.0, -16800.0, -4000.0),
                heading: 0.0,
                pitch: -20.0,
                under: None,
            },
        ],
        12.0,
    );
}

/// The views of #35, #107 and #111: the White River at the bridge east of
/// Whiterun, Riverwood's river at its bridge, Lake Ilinalta, a road and a
/// tundra rock pile with its skirts outside Whiterun, and the stream bend
/// of #111. `$WEATHERS` (comma separated EditorIDs) renders them under
/// each weather; `$VIEWS` picks views by name.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_water_and_terrain_views() {
    let views = [
        View {
            name: "whiterun-river-bridge",
            eye: Vec3::new(33300.0, -15500.0, -4560.0),
            heading: 43.0,
            pitch: -6.0,
            under: None,
        },
        View {
            name: "riverwood-river-bridge",
            eye: Vec3::new(23200.0, -40700.0, -150.0),
            heading: 42.0,
            pitch: -6.0,
            under: None,
        },
        View {
            name: "lake-ilinalta",
            eye: Vec3::new(-22500.0, -55300.0, 700.0),
            heading: 0.0,
            pitch: -8.0,
            under: None,
        },
        View {
            name: "tundra-road",
            eye: Vec3::new(15400.0, -13700.0, -4600.0),
            heading: 306.0,
            pitch: -25.0,
            under: None,
        },
        View {
            name: "tundra-rock-skirt",
            eye: Vec3::new(16371.0, -12343.0, -4500.0),
            heading: 45.0,
            pitch: -25.0,
            under: None,
        },
        View {
            name: "tundra-stream-bend",
            eye: Vec3::new(13053.0, -7164.0, -4500.0),
            heading: 45.0,
            pitch: -25.0,
            under: None,
        },
    ];
    let pick = std::env::var("VIEWS").ok();
    let views: Vec<View> = views
        .into_iter()
        .filter(|v| {
            pick.as_deref()
                .is_none_or(|p| p.split(',').any(|n| n == v.name))
        })
        .collect();
    let hour = std::env::var("HOUR")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or(12.0);
    let weathers = std::env::var("WEATHERS").unwrap_or_else(|_| "SkyrimClear".to_owned());
    let gpu = gpu();
    for w in weathers.split(',') {
        render_exterior_in(&gpu, (5, -4), &views, hour, Some(w));
    }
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
    if std::env::var_os("NO_NIF_WATER").is_none() {
        sky_game::water::set_mesh_water(&mut scene, setup.mesh_water.clone(), &setup.water_types);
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

/// Prints the `WATR` fields the water shader reads and the water
/// multiplier (`NAM0` slot 14) of the weathers whose EditorID contains
/// `$WEATHER_FILTER` (default "Skyrim").
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn probe_water_records() {
    use sky_records::weather::WeatherColor;
    use sky_world::World;
    let names = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = World::open(data_dir(), &names).expect("world");
    for id in world.ids_with_signature(*b"WATR") {
        let Ok(w) = world.water_type(id) else {
            continue;
        };
        let v = &w.visual;
        println!(
            "{:28} refl {:.2} fres {:.2} fog {:.0}..{:.0}x{:.2} under {:?} refr {:.2} reflmag {:.2} depth {:?} spec p{:.0} r{:.0} b{:.2} sun p{:.0} m{:.2} sparkle p{:.0} m{:.2} uv {:?} amp {:?} tex {:?}",
            w.edid,
            v.reflectivity,
            v.fresnel_amount,
            v.fog_near,
            v.fog_far,
            v.fog_amount(),
            v.under_fog(),
            v.refraction_magnitude(),
            v.reflection_magnitude(),
            v.depth_properties(),
            v.specular_power(),
            v.specular_radius(),
            v.specular_brightness(),
            v.sun_specular_power,
            v.sun_specular_magnitude(),
            v.sun_sparkle_power(),
            v.sun_sparkle_magnitude(),
            [0, 1, 2].map(|i| v.uv_scale(i)),
            [0, 1, 2].map(|i| v.amplitude_scale(i)),
            w.noise_textures,
        );
    }
    let filter = std::env::var("WEATHER_FILTER").unwrap_or_else(|_| "Skyrim".to_owned());
    let edids: Vec<String> = world
        .weather_edids()
        .filter(|e| e.contains(&filter))
        .map(str::to_owned)
        .collect();
    for e in edids {
        let Some(id) = world.weather_id(&e) else {
            continue;
        };
        let Ok(w) = world.weather(id) else {
            continue;
        };
        println!(
            "{e:32} water multiplier {:?}",
            w.colors.get(WeatherColor::WaterMultiplier as usize)
        );
    }
}

/// #110: the stream and pool activators outside Whiterun name their own
/// water type (`ACTI` `WNAM`), and it is among the styles handed to the
/// scene.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn water_activators_name_their_water_type() {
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
    let types = sky_game::water::water_types(&world);
    let default = world.default_water().expect("DefaultWater");
    let mut named = 0;
    for (x, y) in [(3, -2), (3, -3), (0, -2), (7, -6)] {
        let c = world.exterior(ws, x, y).expect("cell").expect("cell");
        for i in c
            .scene
            .instances
            .iter()
            .filter(|i| i.model.contains("water/"))
        {
            println!("({x},{y}) {} {} {:?}", i.base_type, i.model, i.water_type);
            if &i.base_type.0 != b"ACTI" {
                continue;
            }
            let w = i.water_type.expect("a water activator names its type");
            let style = types
                .iter()
                .find(|(id, _)| *id == w.0)
                .map(|(_, s)| s.name.clone())
                .expect("its style is listed");
            println!("({x},{y}) {} -> {style}", i.model);
            assert_ne!(w, default, "{}", i.model);
            named += 1;
        }
    }
    assert!(named >= 4, "{named} water activators");
}

/// Mean colour of the frame (0..255 per channel).
fn mean_color(px: &[u8]) -> [f32; 3] {
    let n = (px.len() / 4) as f32;
    let mut sum = [0.0f32; 3];
    for p in px.as_chunks::<4>().0 {
        for k in 0..3 {
            sum[k] += f32::from(p[k]);
        }
    }
    sum.map(|s| s / n)
}

/// #204, the under-water view: Riverwood's river from just under its
/// surface (the water's fog and image space, the surface seen from below)
/// against the same place from above it. Screenshots in `$SKY_RENDER_OUT`.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_riverwood_river_from_under_water() {
    let eye = Vec3::new(23200.0, -40700.0, -150.0);
    let view = |name, under, heading, pitch| View {
        name,
        eye,
        heading,
        pitch,
        under,
    };
    let views = [
        // Above the river: the reference.
        view("water-above-river", None, 42.0, -6.0),
        // Just under the surface, level, looking along the river.
        view("water-under-river-level", Some(60.0), 42.0, 0.0),
        // Deeper, looking up at the surface and the sky through it.
        view("water-under-river-up", Some(150.0), 42.0, 55.0),
        // Looking up at a shallow angle: past the circle of refraction.
        view("water-under-river-grazing", Some(80.0), 42.0, 20.0),
        // Looking down at the river bed.
        view("water-under-river-down", Some(120.0), 42.0, -35.0),
    ];
    let gpu = gpu();
    let shots = render_exterior_in(&gpu, (5, -10), &views, 12.0, Some("SkyrimClear"));
    let [above, level, up, grazing, down] = &shots[..] else {
        panic!("five shots");
    };
    let (a, l, u) = (mean_color(above), mean_color(level), mean_color(up));
    println!("mean above {a:?}, level {l:?}, up {u:?}");
    // Under water everything is fogged toward the water's colours: green
    // and blue over red, and unlike the view from above.
    for (name, px) in [("level", level), ("up", up), ("down", down)] {
        let m = mean_color(px);
        assert!(
            m[1] > m[0] && m[2] > m[0] * 0.8,
            "{name}: {m:?} is not water coloured"
        );
        assert!(
            (0..3).map(|k| (m[k] - a[k]).abs()).sum::<f32>() > 20.0,
            "{name}: {m:?} looks like the view from above {a:?}"
        );
    }
    // Looking level the far end of the view is fully fogged: the frame is
    // a (nearly) flat colour toward the horizon.
    let top = &level.as_chunks::<4>().0[..8 * SIZE.0 as usize];
    assert!(
        top.iter()
            .all(|p| (0..3).all(|k| p[k].abs_diff(top[0][k]) < 40)),
        "the far end of a level view is not fog coloured"
    );
    // From below at a grazing angle the surface mirrors the fogged depths
    // (no sky blue): grazing is no brighter than the view up through the
    // circle of refraction.
    assert!(mean_color(grazing).iter().sum::<f32>() <= u.iter().sum::<f32>() + 30.0);
}

/// An interior's `XCIM` grades the frame: the scene's lighting and the one
/// a load door brings in carry it.
#[test]
#[ignore = "needs the game data (SKYRIM_DATA)"]
fn an_interiors_lighting_carries_its_image_space() {
    let data = std::path::PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    // `WhiteRunIntIS`.
    for lighting in [&setup.lighting, &setup.interior.lighting] {
        let g = lighting.image_space.expect("graded");
        // The record's contrast, 1.22, is not drawn (#421).
        assert_eq!((g.saturation, g.contrast), (0.95, 1.0));
    }
}

/// #204: the water types of the load order carry the under-water fog
/// (`DNAM` 140..148) and the water's image space (`INAM`, Update.esm's
/// `UnderwaterImageSpace`: saturation 0.8, a 10% teal tint). No vanilla or
/// Creation Club plugin names related waters (`GNAM` is all null).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn water_types_carry_the_under_water_fog_and_image_space() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -4)).expect("Tamriel");
    let find = |name: &str| {
        setup
            .water_types
            .iter()
            .find(|(_, s)| s.name == name)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| panic!("no water type {name}"))
    };
    let default = find("DefaultWater");
    let f = default.under_fog;
    assert_eq!((f.amount, f.near, f.far), (0.9, -500.0, 1600.0));
    let g = default
        .image_space
        .expect("DefaultWater has an image space");
    assert_eq!((g.saturation, g.brightness, g.contrast), (0.8, 1.0, 1.0));
    assert!((g.tint_amount - 0.1).abs() < 1e-6);
    assert!((g.tint.y - 0.53333336).abs() < 1e-6);
    // Rivers fog less sharply: the near plane lies 1400 units behind
    // the eye.
    let river = find("RiverWaterFlow");
    assert_eq!(
        (river.under_fog.near, river.under_fog.far),
        (-1400.0, 2000.0)
    );
    // Skyrim.esm's records without `INAM` have none.
    assert!(
        setup
            .water_types
            .iter()
            .any(|(_, s)| s.image_space.is_none()),
        "some water types have no image space"
    );
    assert!(
        setup
            .water_types
            .iter()
            .all(|(_, s)| s.related == sky_render::RelatedWaters::default()),
        "no installed plugin names related waters"
    );
}
