//! Real-data renders of the spots from issue #75 (terrain holes in Whiterun).
//! Needs a GPU and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test holes_real -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::stream::StreamConfig;
use sky_render::{FlyCamera, Gpu, Material, Offscreen, Renderer, Scene, ShadingSpace};

const SIZE: (u32, u32) = (1280, 720);
/// Loud clear colour: any hole in the landscape or a mesh shows as magenta.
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

/// Pixels showing the clear colour.
fn clear_pixels(px: &[u8]) -> usize {
    px.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 250 && p[1] < 5 && p[2] > 250)
        .count()
}

struct View {
    name: &'static str,
    eye: Vec3,
    heading: f32,
    pitch: f32,
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu")
}

/// Renders `views` of `worldspace` (streamed around `at`); returns the
/// clear-colour pixel count of each.
fn render(worldspace: &str, at: (i32, i32), views: &[View], tag: &str) -> Vec<usize> {
    let gpu = gpu();
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = open_worldspace(&data, None, None, worldspace, at).expect("open worldspace");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut stream = ExteriorStream::new(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
    );
    let lighting = ExteriorStream::default_lighting();
    let mut out = Vec::new();
    for v in views {
        let h = v.heading.to_radians();
        let camera = FlyCamera {
            position: v.eye,
            yaw: std::f32::consts::FRAC_PI_2 - h,
            pitch: v.pitch.to_radians(),
            ..FlyCamera::default()
        };
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            stream.update(&mut scene, camera.position, 0.016);
            scene.update(&mut renderer, 64 << 20);
            if stream.grid_resident(camera.position) && stream.in_flight() == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "grid never became resident");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
        for (p, e) in scene.failures().iter().take(5) {
            println!("  failed {p}: {e}");
        }
        let plan = scene.frame_plan(camera.position);
        renderer.render(&target.view, SIZE, &camera, &lighting, &plan, CLEAR);
        let px = target
            .read_rgba8(&gpu.device, &gpu.queue)
            .expect("readback");
        let path = out_dir().join(format!("{tag}-{}.png", v.name));
        save_png(&path, &px);
        let n = clear_pixels(&px);
        println!("{}: {n} clear pixels, {}", v.name, path.display());
        out.push(n);
    }
    out
}

/// Output file prefix: `$TAG` (default `before`).
fn tag() -> String {
    std::env::var("TAG").unwrap_or_else(|_| "before".into())
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn whiterun_spots() {
    let v = |name: &'static str, x: f32, y: f32, z: f32, heading: f32, pitch: f32| View {
        name,
        eye: Vec3::new(x, y, z),
        heading,
        pitch,
    };
    let views = [
        v("gate-inside", 19400.0, -7600.0, -3350.0, 90.0, -20.0),
        v("gate-ferns", 19300.0, -7000.0, -3350.0, 0.0, -25.0),
        v("plains-west", 21000.0, -7000.0, -3300.0, 270.0, -25.0),
        v("plains-east", 22000.0, -6500.0, -3250.0, 90.0, -25.0),
        v("gildergreen", 23000.0, -5500.0, -3000.0, 0.0, -25.0),
    ];
    render("WhiterunWorld", (5, -2), &views, &tag());
}

/// Renders interior `cell` from its spawn point at many headings; returns
/// per-view fraction of clear-colour pixels.
fn interior_scan(gpu: &Gpu, cell: &str, tag: &str) -> Vec<(String, f64)> {
    use sky_game::setup::load_cell;
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, cell).expect("load cell");
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    scene.update(&mut renderer, 64 << 20);
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(300)));
    let mut out = Vec::new();
    for pitch in [0.0f32, -35.0] {
        for k in 0..8 {
            let camera = FlyCamera {
                position: setup.spawn.position,
                yaw: setup.spawn.yaw + k as f32 * std::f32::consts::FRAC_PI_4,
                pitch: pitch.to_radians(),
                ..FlyCamera::default()
            };
            let plan = scene.frame_plan(camera.position);
            renderer.render(&target.view, SIZE, &camera, &setup.lighting, &plan, CLEAR);
            let px = target
                .read_rgba8(&gpu.device, &gpu.queue)
                .expect("readback");
            let frac = clear_pixels(&px) as f64 / f64::from(SIZE.0 * SIZE.1);
            let name = format!("{tag}-{cell}-p{pitch:.0}-{k}");
            if frac > 0.0005 {
                save_png(&out_dir().join(format!("{name}.png")), &px);
            }
            out.push((name, frac));
        }
    }
    out
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn interior_hole_scan() {
    let gpu = gpu();
    let tag = std::env::var("TAG").unwrap_or_else(|_| "before".into());
    // `CELLS`: comma-separated EditorIDs; else every interior whose
    // EditorID contains one of the comma-separated `FILTER` words.
    let cells: Vec<String> = match std::env::var("CELLS") {
        Ok(c) => c.split(',').map(str::to_owned).collect(),
        Err(_) => {
            let words = std::env::var("FILTER").unwrap_or_else(|_| "Whiterun".into());
            let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
            let setup = sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare")
                .expect("load cell");
            let mut v: Vec<String> = setup
                .world
                .interior_edids()
                .filter(|e| words.split(',').any(|w| e.contains(w)))
                .map(str::to_owned)
                .collect();
            v.sort();
            v
        }
    };
    for cell in &cells {
        let r = interior_scan(&gpu, cell, &tag);
        let bad: Vec<_> = r.iter().filter(|(_, f)| *f > 0.0005).collect();
        println!(
            "{cell}: {} of {} views show the clear colour",
            bad.len(),
            r.len()
        );
        for (n, f) in bad {
            println!("  {n}: {:.2}%", f * 100.0);
        }
        // The cells of the issue: these were 33% and 6.9% clear before the
        // root transform fix. The Warmaidens are whole; Ysolda's roof
        // planks leave slits (sky seen from inside: no outside shell).
        let limit = match cell.as_str() {
            "WhiterunWarmaidens" => Some(0.0005),
            "WhiterunYsoldasHouse" => Some(0.01),
            _ => None,
        };
        if let (Some(limit), true) = (limit, tag == "after") {
            for (n, f) in &r {
                assert!(*f <= limit, "{n}: {:.2}% of the view is clear", f * 100.0);
            }
        }
    }
}

/// Why a shape of a NIF is not drawn (`None`: drawn).
fn shape_verdict(nif: &sky_nif::Nif, mesh: &sky_nif::Mesh) -> Option<String> {
    use sky_render::model::keep_shape;
    let av = nif.block(mesh.block).and_then(|b| b.av_object());
    if av.is_some_and(|a| a.flags & 1 != 0) {
        return Some("hidden flag".into());
    }
    let shader_type = mesh.shader_property.and_then(|i| nif.type_name(i));
    if nif
        .get_ref::<sky_nif::BSSkyShaderProperty>(mesh.shader_property)
        .is_some()
    {
        return Some("sky shader".into());
    }
    if nif
        .get_ref::<sky_nif::BSWaterShaderProperty>(mesh.shader_property)
        .is_some()
    {
        return Some("water shader (water pass)".into());
    }
    let material = Material::for_mesh(nif, mesh);
    if !keep_shape(
        false,
        false,
        material.is_pure_distortion(),
        sky_render::ModelOptions::default(),
    ) {
        return Some(format!("distortion shape ({shader_type:?})"));
    }
    if material.shading == sky_render::material::Shading::Effect {
        return Some(format!("effect shape ({shader_type:?})"));
    }
    if sky_render::pack_mesh(mesh).is_ok_and(|p| p.indices.is_empty()) {
        return Some("no triangles".into());
    }
    None
}

/// Lists every reference of interior `cell` that is not drawn and why, then
/// every shape of the drawn models that is dropped.
fn explain_interior(cell: &str) {
    use sky_game::setup::load_cell;
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, cell).expect("load cell");
    let scene = setup.world.interior(cell).expect("interior");
    println!("== {cell}: {} instances ==", scene.instances.len());
    let mut models = std::collections::BTreeMap::<String, usize>::new();
    for i in &scene.instances {
        let why = if i.flags.initially_disabled {
            Some("initially disabled")
        } else if i.is_marker() {
            Some("marker base")
        } else {
            None
        };
        match why {
            Some(w) => println!("  ref {:?} {}: not drawn ({w})", i.reference, i.model),
            None => *models.entry(i.model.to_string()).or_default() += 1,
        }
    }
    for s in &scene.skipped {
        println!(
            "  ref {:?} base {:?}: skipped {:?}",
            s.reference, s.base, s.reason
        );
    }
    let listed = setup.world.cell_refs(scene.id).expect("cell refs");
    let placed: std::collections::HashSet<_> = scene
        .instances
        .iter()
        .map(|i| i.reference)
        .chain(scene.lights.iter().map(|l| l.reference))
        .chain(scene.actors.iter().map(|a| a.reference))
        .chain(scene.skipped.iter().map(|s| s.reference))
        .collect();
    for r in listed.iter().filter(|r| !placed.contains(r)) {
        println!("  ref {r:?}: listed in the cell but neither placed nor skipped");
    }
    for (model, n) in &models {
        let nif = match setup.vfs.read(model) {
            Ok(b) => sky_nif::Nif::parse(&b),
            Err(e) => {
                println!("  model {model} (x{n}): cannot read: {e}");
                continue;
            }
        };
        let nif = match nif {
            Ok(n) => n,
            Err(e) => {
                println!("  model {model} (x{n}): parse failed: {e}");
                continue;
            }
        };
        for mesh in nif.meshes() {
            match mesh {
                Ok(m) => {
                    if let Some(v) = shape_verdict(&nif, &m) {
                        println!("  model {model} (x{n}) shape {:?}: not drawn ({v})", m.name);
                    }
                }
                Err(e) => println!("  model {model} (x{n}): shape failed: {e}"),
            }
        }
        if let Err(e) = sky_render::Model::from_nif(&nif) {
            println!("  model {model} (x{n}): model load failed: {e}");
        }
    }
}

/// Every model placed by any vanilla interior: shapes the renderer drops,
/// grouped by reason.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn scan_dropped_shapes_in_all_interiors() {
    use sky_game::setup::load_cell;
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("load cell");
    let names: Vec<String> = setup.world.interior_edids().map(str::to_owned).collect();
    let mut models = std::collections::BTreeSet::new();
    for edid in &names {
        if let Ok(scene) = setup.world.interior(edid) {
            for i in &scene.instances {
                if !i.is_marker() {
                    models.insert(i.model.to_string());
                }
            }
        }
    }
    println!("{} cells, {} models", names.len(), models.len());
    let mut by_reason = std::collections::BTreeMap::<String, Vec<String>>::new();
    for model in &models {
        let Ok(bytes) = setup.vfs.read(model) else {
            by_reason
                .entry("unreadable".into())
                .or_default()
                .push(model.clone());
            continue;
        };
        let nif = match sky_nif::Nif::parse(&bytes) {
            Ok(n) => n,
            Err(e) => {
                by_reason
                    .entry(format!("parse failed: {e}"))
                    .or_default()
                    .push(model.clone());
                continue;
            }
        };
        for mesh in nif.meshes() {
            match mesh {
                Ok(m) => {
                    if let Some(v) = shape_verdict(&nif, &m) {
                        by_reason
                            .entry(v)
                            .or_default()
                            .push(format!("{model} :: {:?}", m.name));
                    }
                }
                Err(e) => by_reason
                    .entry(format!("shape failed: {e}"))
                    .or_default()
                    .push(model.clone()),
            }
        }
        if let Err(e) = sky_render::Model::from_nif(&nif) {
            by_reason
                .entry(format!("model failed: {e}"))
                .or_default()
                .push(model.clone());
        }
    }
    for (reason, list) in &by_reason {
        println!("{reason}: {}", list.len());
        for m in list
            .iter()
            .filter(|m| m.contains("architecture") || m.contains("dungeons") || m.contains("floor"))
            .take(40)
        {
            println!("    {m}");
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn explain_interior_holes() {
    let cells = std::env::var("CELLS").unwrap_or_else(|_| "WhiterunBanneredMare".into());
    for cell in cells.split(',') {
        explain_interior(cell);
    }
}

/// Whiterun's ground in the cells that have no LAND of their own (the
/// worldspace inherits Tamriel's, `PNAM` 0x7F): straight down over the
/// core cells, and the brazier and ferns by the planter beds on the
/// (5,-2)/(5,-3) border (their holes were the root-transform bug of the
/// `wrterrain` pieces; the inherited land fills the cells' edges). With
/// `TAG=after` it asserts that (almost) no pixel shows the clear colour.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn whiterun_planters_and_core_cells() {
    let mut views = Vec::new();
    for (x, y) in [(5, -2), (5, -1), (4, -2), (7, -1), (7, -3)] {
        views.push(View {
            name: Box::leak(format!("core-{x}-{y}").into_boxed_str()),
            eye: Vec3::new((x as f32 + 0.5) * 4096.0, (y as f32 + 0.5) * 4096.0, 1500.0),
            heading: 0.0,
            pitch: -89.0,
        });
    }
    let spot = Vec3::new(23640.0, -8049.0, -3250.0);
    for (k, h) in [0.0f32, 90.0, 180.0, 270.0].iter().enumerate() {
        let a = (90.0 - h).to_radians();
        views.push(View {
            name: Box::leak(format!("planter-{k}").into_boxed_str()),
            eye: spot - Vec3::new(a.cos(), a.sin(), 0.0) * 400.0 + Vec3::Z * 300.0,
            heading: *h,
            pitch: -55.0,
        });
    }
    views.push(View {
        name: "planter-top",
        eye: spot + Vec3::Z * 1200.0,
        heading: 0.0,
        pitch: -89.0,
    });
    let counts = render("WhiterunWorld", (5, -2), &views, &tag());
    let pixels = (SIZE.0 * SIZE.1) as usize;
    if tag() == "after" {
        for (v, n) in views.iter().zip(&counts) {
            // Straight down over a cell also sees the edge of the
            // worldspace, where there is nothing: up to 1%.
            let per_mille = if v.name.starts_with("core") { 10 } else { 1 };
            assert!(
                *n * 1000 < pixels * per_mille,
                "{}: {n} of {pixels} pixels show the clear colour",
                v.name
            );
        }
    }
}
