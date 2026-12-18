//! Renders vanilla interior cells offscreen from their spawn point. Needs a
//! GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test cells -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use sky_game::setup::load_cell;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};

const SIZE: (u32, u32) = (1280, 720);
/// Sentinel clear colour no lit surface should reproduce exactly.
const CLEAR: wgpu::Color = wgpu::Color {
    r: 1.0,
    g: 0.0,
    b: 1.0,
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

/// Fraction of pixels that are not the clear colour.
fn coverage(px: &[u8]) -> f64 {
    let covered = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| !(p[0] > 250 && p[1] < 5 && p[2] > 250))
        .count();
    covered as f64 / f64::from(SIZE.0 * SIZE.1)
}

fn render_cell(gpu: &Gpu, cell: &str) {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let t0 = Instant::now();
    let setup = load_cell(&data, None, None, cell).expect("load cell");
    let assembled = t0.elapsed();
    println!(
        "{cell}: {} instances, {} lights, spawn {:?}, assembled in {assembled:.2?}",
        setup.instances.len(),
        setup.lighting.points.len(),
        setup.spawn
    );
    assert!(setup.spawn.from_marker, "no spawn marker in {cell}");

    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());

    let mut camera = FlyCamera {
        position: setup.spawn.position,
        yaw: setup.spawn.yaw,
        ..FlyCamera::default()
    };
    // Coverage is measured against magenta; the PNGs use the fog clear colour
    // like the viewer does.
    let fog_clear = setup.lighting.fog.map_or(wgpu::Color::BLACK, |f| {
        let c = f.clear_color();
        wgpu::Color {
            r: f64::from(c.x),
            g: f64::from(c.y),
            b: f64::from(c.z),
            a: 1.0,
        }
    });
    println!("{cell}: fog {:?}", setup.lighting.fog);
    let draw = |scene: &Scene, camera: &FlyCamera, renderer: &mut Renderer, clear| {
        let plan = scene.frame_plan(camera.position);
        renderer.render(&target.view, SIZE, camera, &setup.lighting, &plan, clear);
        target
            .read_rgba8(&gpu.device, &gpu.queue)
            .expect("readback")
    };

    // First frame: nothing streamed yet, the frame must not block.
    let t1 = Instant::now();
    scene.update(&mut renderer, 64 << 20);
    draw(&scene, &camera, &mut renderer, CLEAR);
    println!("{cell}: first frame {:.2?} after assembling", t1.elapsed());
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
    let resident = t0.elapsed();
    let stats = scene.stats();
    println!("{cell}: all resident after {resident:.2?}: {stats:?}");
    for (p, e) in scene.failures().iter().take(10) {
        println!("  failed {p}: {e}");
    }

    let dir = out_dir();
    let mut spawn_coverage = 0.0;
    for k in 0..4 {
        camera.yaw = setup.spawn.yaw + k as f32 * std::f32::consts::FRAC_PI_2;
        let px = draw(&scene, &camera, &mut renderer, CLEAR);
        let cov = coverage(&px);
        let px = draw(&scene, &camera, &mut renderer, fog_clear);
        if k == 0 {
            spawn_coverage = cov;
        }
        let path = dir.join(format!("{cell}-{k}.png"));
        save_png(&path, &px);
        println!(
            "{cell}: view {k} coverage {:.1}%, {}",
            cov * 100.0,
            path.display()
        );
    }
    assert!(
        spawn_coverage > 0.5,
        "{cell}: spawn view is mostly background ({:.1}%)",
        spawn_coverage * 100.0
    );
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu")
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_whiterun_bannered_mare() {
    render_cell(&gpu(), "WhiterunBanneredMare");
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_riverwood_sleeping_giant_inn() {
    render_cell(&gpu(), "RiverwoodSleepingGiantInn");
}

/// The fires, candles and glows of an interior play as effects without
/// `--draw-effects`: the nearest ones play, with particles in the frame,
/// within the cap, and unloading the cell ends them all.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn placed_fires_and_candles_play_their_effects() {
    let gpu = gpu();
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("load cell");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    scene.set_animation_view(Some(setup.spawn.position));
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
    let mut particles = 0;
    for f in 0..90 {
        scene.set_animation_time(f64::from(f) / 30.0);
        scene.update(&mut renderer, 64 << 20);
        let plan = scene.frame_plan(setup.spawn.position);
        particles = particles.max(plan.particles.draws.len());
    }
    let n = scene.placed_effect_count();
    println!("WhiterunBanneredMare: {n} placed effects, {particles} particle draws");
    assert!(n > 0, "the hearth and the candles play");
    assert!(n <= sky_render::scene::MAX_PLACED_EFFECTS);
    assert!(particles > 0, "their particles are drawn");
    scene.retain_instances(|_, _| false);
    scene.update(&mut renderer, 64 << 20);
    assert_eq!(scene.placed_effect_count(), 0);
    assert_eq!(scene.effect_count(), 0, "they go with the cell");
}

/// Markers are hidden by the base record flag only; BSX-0x20 meshes that are
/// not flagged (traps, effects) must still be drawn.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn marker_flag_hides_markers_and_never_drops_bsx_meshes() {
    use sky_world::World;
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let world = World::open(&data, &sky_loadorder::IMPLICIT_PLUGINS).expect("world");
    let vfs = load_cell(&data, None, None, "WhiterunBanneredMare")
        .expect("load cell")
        .vfs;
    let mut bsx: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let (mut hidden, mut kept, mut kept_bsx) = (0, 0, 0);
    let mut cells = 0;
    let names: Vec<String> = world.interior_edids().map(str::to_owned).collect();
    for edid in names {
        let Ok(scene) = world.interior(&edid) else {
            continue;
        };
        cells += 1;
        let drawn: std::collections::HashSet<String> = sky_game::adapt::instances(&scene)
            .into_iter()
            .map(|i| i.model)
            .collect();
        // Trigger and collision boxes are never drawn.
        assert!(
            drawn
                .iter()
                .all(|m| !m.starts_with(sky_world::PRIMITIVE_PREFIX)),
            "{edid}: a primitive drawn"
        );
        for i in &scene.instances {
            let flagged = bsx
                .entry(i.model.to_string())
                .or_insert_with(|| {
                    vfs.read(&i.model)
                        .ok()
                        .and_then(|b| sky_nif::Nif::parse(&b).ok())
                        .is_some_and(|n| n.is_editor_marker())
                })
                .to_owned();
            let visible = !i.flags.initially_disabled;
            if i.is_marker() {
                hidden += 1;
                assert!(!i.model.contains("beartrap") && !i.model.contains("spiketrap"));
            } else if visible && !i.is_primitive() {
                kept += 1;
                assert!(drawn.contains(&*i.model));
                if flagged {
                    kept_bsx += 1;
                }
            }
        }
        if cells % 200 == 0 {
            println!("{cells} cells scanned");
        }
    }
    println!("{cells} cells: {hidden} marker refs hidden, {kept} drawn ({kept_bsx} with BSX 0x20)");
    assert!(hidden > 0 && kept_bsx > 0);

    // The Mare's counter markers are FURN with the flag.
    let mare = world.interior("WhiterunBanneredMare").expect("mare");
    let marker = mare
        .instances
        .iter()
        .find(|i| i.model.ends_with("counterleanmarker.nif"))
        .expect("counterleanmarker ref");
    assert!(marker.is_marker());
    // And visible BSX-0x20 traps render.
    for p in [
        "meshes/traps/beartrap01.nif",
        "meshes/traps/spiketrap01.nif",
    ] {
        if let Ok(b) = vfs.read(p) {
            let nif = sky_nif::Nif::parse(&b).expect("parse");
            let model = sky_render::Model::from_nif(&nif).expect("model");
            assert!(!model.shapes.is_empty(), "{p} must render");
        }
    }
}

/// Sanity check only (the sun convention is unverified, see
/// `adapt::sun_direction`): vanilla XCLL pitch values are mostly 0..=90, so
/// the light mostly travels downward.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn real_data_sun_pitch_is_mostly_downward() {
    use sky_world::World;
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let world = World::open(&data, &sky_loadorder::IMPLICIT_PLUGINS).expect("world");
    let (mut down, mut total) = (0, 0);
    for edid in world.interior_edids().take(400) {
        let Ok(scene) = world.interior(edid) else {
            continue;
        };
        if let Some(l) = scene.lighting {
            total += 1;
            if sky_game::adapt::sun_direction(l.directional_rot_xy, l.directional_rot_z).z <= 0.0 {
                down += 1;
            }
        }
    }
    println!("{down}/{total} cells light downward");
    assert!(total > 50 && down * 10 >= total * 8);
}
