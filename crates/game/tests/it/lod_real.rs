//! Real-data checks of distant LOD (#25): renders from the Whiterun plains
//! toward the Throat of the World, and checks that LOD never draws over
//! the cells loaded at full detail. Needs a GPU and the game data; never
//! runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it lod_real:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory), prefixed by `$TAG` (default `lod`). `LOD=0` renders
//! without LOD (the "before" pictures).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::exterior::{ExteriorSetup, ExteriorStream, open_worldspace, terrain_key};
use sky_game::lod::{LodConfig, LodStream};
use sky_game::sky::{Sky, SkyClock, open_sky};
use sky_game::stream::StreamConfig;
use sky_render::lod::{LodBlock, LodKind, LodSettings, parse_lod};
use sky_render::lod_trees::{
    TreeTypes, parse_tree_block, parse_tree_list, tree_atlas_path, tree_list_path,
};
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};

const SIZE: (u32, u32) = (1280, 720);
/// Loud clear colour: anything not drawn shows magenta.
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

fn clear_pixels(px: &[u8]) -> usize {
    px.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 250 && p[1] < 5 && p[2] > 250)
        .count()
}

fn tag() -> String {
    std::env::var("TAG").unwrap_or_else(|_| "lod".into())
}

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

fn camera(eye: Vec3, heading: f32, pitch: f32) -> FlyCamera {
    FlyCamera {
        position: eye,
        yaw: std::f32::consts::FRAC_PI_2 - heading.to_radians(),
        pitch: pitch.to_radians(),
        ..FlyCamera::default()
    }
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

/// An exterior streamed into a scene, with LOD unless `LOD=0` or `lod`
/// is false.
struct Harness {
    gpu: Gpu,
    setup: ExteriorSetup,
    renderer: Renderer,
    scene: Scene,
    stream: ExteriorStream,
    lod: Option<LodStream>,
    target: Offscreen,
}

impl Harness {
    /// `lod`: draw LOD; `only`: just that kind of LOD file.
    fn new(gpu: Gpu, at: (i32, i32), lod: bool, only: Option<LodKind>) -> Harness {
        let setup = open_worldspace(&data_dir(), None, None, "Tamriel", at).expect("open Tamriel");
        let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
        let scene = Scene::new(setup.vfs.clone(), 4);
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
        let cfg = StreamConfig::default();
        let stream = ExteriorStream::new(setup.world.clone(), setup.worldspace, cfg, 4);
        let lod = lod.then(|| {
            let lcfg = LodConfig {
                distances: LodConfig::default().distances.covering(cfg.unload_distance),
                ..LodConfig::default()
            };
            let src = sky_game::lod::source(&setup.world, &setup.vfs, setup.worldspace)
                .expect("Tamriel has LOD");
            assert_eq!(src.settings, LodSettings::DEFAULT);
            let vfs = setup.vfs.clone();
            let world = src.world.to_lowercase();
            LodStream::with_loader(&src.world, src.settings, src.water, lcfg, 4, move |b| {
                let mut l = sky_game::lod::load_block(&vfs, &world, b);
                l.meshes.retain(|m| only.is_none_or(|k| m.kind == k));
                l
            })
        });
        Harness {
            gpu,
            setup,
            renderer,
            scene,
            stream,
            lod,
            target,
        }
    }

    /// Streams until the grid, the LOD and every asset are in.
    fn settle(&mut self, eye: Vec3) {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            self.stream.update(&mut self.scene, eye, 0.016);
            let hidden = self.stream.lod_hidden_cells();
            if let Some(l) = &mut self.lod {
                l.update(&mut self.scene, eye, &hidden);
            }
            self.scene.update(&mut self.renderer, 64 << 20);
            let lod_done = self.lod.as_ref().is_none_or(LodStream::settled);
            if self.stream.grid_resident(eye)
                && self.stream.in_flight() == 0
                && lod_done
                && !self.scene.lod_fading()
            {
                break;
            }
            assert!(Instant::now() < deadline, "never settled");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            self.scene
                .wait_idle(&mut self.renderer, Duration::from_secs(300))
        );
        // Rebinds after the last textures arrived.
        self.scene.update(&mut self.renderer, 64 << 20);
    }

    fn render(&mut self, cam: &FlyCamera, lighting: &Lighting, clear: wgpu::Color) -> Vec<u8> {
        let plan = self.scene.frame_plan(cam.position);
        self.renderer
            .render(&self.target.view, SIZE, cam, lighting, &plan, clear);
        self.target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback")
    }

    /// Mean GPU time of `n` frames (render and wait), in milliseconds.
    fn frame_ms(&mut self, cam: &FlyCamera, lighting: &Lighting, n: u32) -> f64 {
        let plan = self.scene.frame_plan(cam.position);
        let t0 = Instant::now();
        for _ in 0..n {
            self.renderer
                .render(&self.target.view, SIZE, cam, lighting, &plan, CLEAR);
            let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        t0.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
    }
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu")
}

fn lod_on() -> bool {
    std::env::var("LOD").map_or(true, |v| v != "0")
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn whiterun_toward_the_throat_of_the_world() {
    let mut h = Harness::new(gpu(), (5, -3), lod_on(), None);
    let eye = h.setup.spawn.position;
    let data = open_sky(&h.setup.world, h.setup.worldspace, Some("SkyrimClear"))
        .expect("sky")
        .expect("climate");
    let sky = Sky::new(data, SkyClock::new(13.0, 0.0));
    sky.load(&mut h.renderer, &h.setup.vfs);
    let t0 = Instant::now();
    h.settle(eye);
    println!("settled in {:.1} s", t0.elapsed().as_secs_f64());
    if let Some(l) = &h.lod {
        let levels = |lv| l.shown().iter().filter(|b| b.level == lv).count();
        println!(
            "LOD: {} blocks shown (4: {}, 8: {}, 16: {}, 32: {}), {} loaded, {:?} scene meshes, {} failures",
            l.shown().len(),
            levels(4),
            levels(8),
            levels(16),
            levels(32),
            l.loaded(),
            h.scene.lod_counts(),
            l.failures().len()
        );
        for f in l.failures().iter().take(5) {
            println!("  failed {f:?}");
        }
        assert!(l.failures().is_empty());
    }
    let lighting = sky.apply(&mut h.renderer, Vec::new());
    let plain = ExteriorStream::default_lighting();
    for (name, heading, pitch) in [
        ("throat", 142.0f32, 4.0f32),
        ("north", 0.0, 2.0),
        ("west", 270.0, 2.0),
    ] {
        let cam = camera(eye, heading, pitch);
        let px = h.render(&cam, &lighting, clear_of(&lighting));
        let path = out_dir().join(format!("{}-{name}.png", tag()));
        save_png(&path, &px);
        // Magenta and no sky: what is not drawn at all.
        let px = h.render(&cam, &plain, CLEAR);
        let holes = clear_pixels(&px);
        save_png(&out_dir().join(format!("{}-{name}-bare.png", tag())), &px);
        let ms = h.frame_ms(&cam, &lighting, 30);
        println!(
            "{name}: {holes} undrawn pixels, {ms:.2} ms/frame (render + GPU wait), {}",
            path.display()
        );
        if h.lod.is_some() && name == "throat" {
            // Without LOD 533927 of 921600 pixels are undrawn: everything
            // beyond the loaded grid, the mountains included.
            assert!(holes < 450_000, "{holes} undrawn pixels");
        }
    }
}

/// Terrain and water LOD fill what the loaded cells leave empty and never
/// draw over them: rendered with and without LOD, a pixel that changes was
/// the clear colour without it. The only exceptions are loaded objects
/// reaching past their cell's edge behind a LOD hill (a few hundred
/// pixels). Below the horizon nothing stays empty: no crack between the
/// loaded landscape and the LOD shows the sky.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn terrain_lod_only_fills_what_the_loaded_cells_leave_empty() {
    let f = fill_check(Some(LodKind::Terrain), "terrain");
    assert!(
        f.over < 1_000,
        "terrain LOD drew over {} loaded pixels",
        f.over
    );
    assert!(f.filled > 100_000, "LOD shows beyond the grid");
    assert_eq!(f.holes_below_horizon, 0, "cracks below the horizon");
}

/// Object LOD is hidden per reference cell (the files' per-cell
/// segments), so a LOD object of a cell outside the grid can overlap a
/// loaded neighbour's edge: Whiterun's walls and Dragonsreach in Tamriel.
/// Little may change outside the empty pixels.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn object_lod_barely_touches_the_loaded_cells() {
    let f = fill_check(Some(LodKind::Objects), "objects");
    assert!(
        f.over < 2_000,
        "{} pixels of object LOD over loaded cells",
        f.over
    );
    assert!(f.filled > 1_000, "object LOD shows beyond the grid");
}

/// Tree billboards stand beyond the loaded cells only (the trees of the
/// loaded cells are drawn as models), so they barely change what those
/// cells drew.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn tree_lod_only_draws_beyond_the_loaded_cells() {
    let f = fill_check(Some(LodKind::Trees), "trees");
    assert!(
        f.over < 2_000,
        "{} pixels of tree LOD over loaded cells",
        f.over
    );
    assert!(f.filled > 1_000, "tree LOD shows beyond the grid");
}

struct Fill {
    /// Pixels empty without LOD that LOD drew.
    filled: usize,
    /// Pixels drawn without LOD that changed with it.
    over: usize,
    /// Empty pixels below the horizon with LOD.
    holes_below_horizon: usize,
}

/// Renders the views with LOD (only `only`) and without.
fn fill_check(only: Option<LodKind>, name: &str) -> Fill {
    let plain = ExteriorStream::default_lighting();
    // One scene, rendered with its LOD and again after taking the LOD out
    // (two scenes may order their draws differently).
    let mut h = Harness::new(gpu(), (5, -3), true, only);
    let eye = h.setup.spawn.position + Vec3::new(0.0, 0.0, 1500.0);
    // No placed effect plays (the animation's eye is out of everyone's
    // reach): they move, and their glows over an empty sky change with
    // whatever LOD stands behind them.
    h.scene.set_animation_view(Some(Vec3::splat(1.0e7)));
    h.settle(eye);
    assert_eq!(h.scene.placed_effect_count(), 0);
    // Without the loaded cells' water, which reflects the LOD (#205):
    // the LOD water under it is then seen if it is drawn there.
    for g in h.stream.loaded_grids() {
        h.scene.remove_water(terrain_key(g));
    }
    h.scene.update(&mut h.renderer, 64 << 20);
    let views: Vec<FlyCamera> = [-55.0f32, -12.0]
        .iter()
        .flat_map(|&pitch| [0.0f32, 90.0, 180.0, 270.0].map(|heading| camera(eye, heading, pitch)))
        .collect();
    let on: Vec<Vec<u8>> = views.iter().map(|c| h.render(c, &plain, CLEAR)).collect();
    let mut lod = h.lod.take().expect("lod");
    lod.clear(&mut h.scene);
    h.scene.update(&mut h.renderer, 64 << 20);
    assert_eq!(h.renderer.lod_count(), 0);
    assert_eq!(h.scene.water_planes(), 0);
    let off: Vec<Vec<u8>> = views.iter().map(|c| h.render(c, &plain, CLEAR)).collect();
    let mut total = Fill {
        filled: 0,
        over: 0,
        holes_below_horizon: 0,
    };
    let is_clear = |p: &[u8; 4]| p[0] > 250 && p[1] < 5 && p[2] > 250;
    for (k, ((a, b), cam)) in off.iter().zip(&on).zip(&views).enumerate() {
        let pairs = || a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
        let filled = pairs().filter(|(p, q)| p != q && is_clear(p)).count();
        let over = pairs().filter(|(p, q)| p != q && !is_clear(p)).count();
        // Row of the horizon, then a margin: the land at the end of the
        // LOD range lies a little below the eye, so the sky shows there.
        let half = SIZE.1 as f32 / 2.0;
        let horizon = half - (-cam.pitch).tan() / (cam.fov_y / 2.0).tan() * half;
        let first = (horizon.max(0.0) as usize + 60).min(SIZE.1 as usize);
        let row = SIZE.0 as usize * 4;
        let holes = b[first * row..]
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| is_clear(p))
            .count();
        println!(
            "{name} view {k}: LOD filled {filled} pixels, drew over {over}, {holes} empty below the horizon"
        );
        if over > 0 || holes > 0 {
            save_png(&out_dir().join(format!("{}-{name}-{k}-off.png", tag())), a);
            save_png(&out_dir().join(format!("{}-{name}-{k}-on.png", tag())), b);
        }
        total.filled += filled;
        total.over += over;
        total.holes_below_horizon += holes;
    }
    total
}

/// LOD terrain heights agree with the full-detail landscape (no LOD
/// floating over or sunk under the loaded cells' edges).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn lod_terrain_heights_match_the_landscape() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -3)).expect("open");
    let b = LodBlock::new(4, 4, -4);
    let bytes = setup
        .vfs
        .read(&b.terrain_path("Tamriel"))
        .expect("level-4 btr");
    let mesh = parse_lod(&bytes, LodKind::Terrain, b).expect("parse");
    let land = &mesh.shapes[0];
    assert!(land.model_space_normals && land.clip_loaded);
    assert_eq!(
        land.diffuse.as_deref(),
        Some("textures/terrain/tamriel/tamriel.4.4.-4.dds")
    );
    // Vertices sit on the landscape's 128-unit grid at its heights, except
    // a skirt along the block's edges, 1000 units lower.
    let (mut on_land, mut skirt, mut other) = (0, 0, 0);
    let mut worst = 0.0f32;
    let edge = |x: f32, o: i32| x == o as f32 * 4096.0 || x == (o + 4) as f32 * 4096.0;
    for v in &land.mesh.vertices {
        let p = Vec3::from(v.position);
        // The cell that has this vertex (the west/south one on an edge).
        let g = (
            ((p.x - 1.0) / 4096.0).floor() as i32,
            ((p.y - 1.0) / 4096.0).floor() as i32,
        );
        let Some(cell) = setup
            .world
            .exterior(setup.worldspace, g.0, g.1)
            .expect("cell")
        else {
            continue;
        };
        let Some(h) = cell.land.and_then(|l| l.heights) else {
            continue;
        };
        let col = ((p.x - g.0 as f32 * 4096.0) / 128.0).round() as usize;
        let row = ((p.y - g.1 as f32 * 4096.0) / 128.0).round() as usize;
        let d = h[row.min(32) * 33 + col.min(32)] - p.z;
        if d.abs() < 1.0 {
            on_land += 1;
        } else if (d - 1000.0).abs() < 1.0 && (edge(p.x, b.x) || edge(p.y, b.y)) {
            skirt += 1;
        } else {
            other += 1;
            worst = worst.max(d.abs());
        }
    }
    println!(
        "{on_land} vertices on the landscape, {skirt} skirt vertices, {other} off by up to {worst:.1}"
    );
    // A handful differ a little (the land was edited after LOD was made).
    assert!(on_land > 500 && skirt > 20);
    assert!(
        other * 100 <= on_land && worst < 64.0,
        "{other} off by up to {worst}"
    );
    // Water of the block: per cell, at the cells' water height.
    assert!(!mesh.water.is_empty());
    let objects = setup.vfs.read(&b.objects_path("Tamriel")).expect("bto");
    let objects = parse_lod(&objects, LodKind::Objects, b).expect("parse bto");
    assert!(
        objects.shapes.iter().all(|s| !s.cells.is_empty()),
        "level-4 objects are per cell"
    );
    let cells: HashSet<_> = objects
        .shapes
        .iter()
        .flat_map(|s| s.cells.iter().map(|c| c.0))
        .collect();
    assert!(cells.iter().all(|c| b.contains_cell(*c)));
}

/// Every vanilla Tamriel tree LOD file parses: the type list, each
/// level-4 `.btt` with its trees in the block and of a listed type.
/// The trees of a block are the cells' tree references, at the same
/// position and scale.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_tamriel_tree_lod_parses_and_matches_the_references() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -3)).expect("open");
    let vfs = &setup.vfs;
    let list = parse_tree_list(&vfs.read(&tree_list_path("Tamriel")).expect("lst")).expect("lst");
    println!("{} tree types", list.len());
    assert_eq!(list.len(), 34);
    for t in &list {
        assert!(t.width > 0.0 && t.height > t.width * 0.5, "{t:?}");
        // A few rectangles reach a hair past the atlas edge.
        assert!(
            t.uv_min.cmpge(Vec2::splat(-0.01)).all() && t.uv_max.cmple(Vec2::splat(1.01)).all()
        );
        assert!(t.uv_min.cmplt(t.uv_max).all(), "{t:?}");
    }
    let types = TreeTypes::new(&list);
    assert!(vfs.exists(&tree_atlas_path("Tamriel")));
    let (mut files, mut trees) = (0, 0);
    for path in vfs.list("meshes/terrain/tamriel/trees/") {
        if !path.ends_with(".btt") {
            continue;
        }
        let name = path.rsplit('/').next().expect("name");
        let parts: Vec<i32> = name
            .trim_end_matches(".btt")
            .split('.')
            .skip(1)
            .map(|p| p.parse().expect("number"))
            .collect();
        assert_eq!(parts[0], 4, "vanilla tree LOD is level 4 only: {path}");
        let block = LodBlock::new(4, parts[1], parts[2]);
        let refs = parse_tree_block(&vfs.read(path).expect("read")).expect(path);
        for r in &refs {
            assert!(types.get(r.kind).is_some(), "{path}: type {}", r.kind);
            // A tree is in its reference's cell, which may sit a little
            // past the cell's edge.
            let near = r.position.truncate().clamp(
                block.origin() - Vec2::splat(64.0),
                block.origin() + Vec2::splat(block.size() + 64.0),
            );
            assert_eq!(near, r.position.truncate(), "{path}: {r:?}");
            assert!(r.scale > 0.0 && r.scale < 10.0, "{path}: {r:?}");
        }
        files += 1;
        trees += refs.len();
    }
    println!("{files} blocks, {trees} trees");
    assert_eq!(files, 329);
    assert!(trees > 40_000);

    // A forest in the Rift.
    let block = LodBlock::new(4, 28, -24);
    let refs =
        parse_tree_block(&vfs.read(&block.trees_path("Tamriel")).expect("btt")).expect("btt");
    let mut placed = std::collections::HashMap::new();
    for x in block.x..block.x + 4 {
        for y in block.y..block.y + 4 {
            let Some(cell) = setup.world.exterior(setup.worldspace, x, y).expect("cell") else {
                continue;
            };
            for i in cell.scene.instances {
                if i.reference.plugin_index() == 0 {
                    placed.insert(i.reference.local_id(), i);
                }
            }
        }
    }
    let (mut found, mut worst) = (0, 0.0f32);
    for r in &refs {
        let Some(i) = placed.get(&(r.form_id & 0x00FF_FFFF)) else {
            continue;
        };
        found += 1;
        assert_eq!(&i.base_type.0, b"TREE", "{:08x}", r.form_id);
        worst = worst.max((Vec3::from(i.transform.position) - r.position).length());
        assert!((i.transform.scale - r.scale).abs() < 0.01, "{r:?}");
    }
    println!(
        "block {block:?}: {} trees, {found} found as references, off by up to {worst:.2}",
        refs.len()
    );
    assert!(refs.len() > 500);
    assert!(found * 10 >= refs.len() * 9, "{found} of {}", refs.len());
    assert!(worst < 1.0);
}

/// Terrain LOD normal maps are model space with x, z, y in r, g, b: flat
/// ground is green.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn terrain_lod_normal_maps_store_up_in_green() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -3)).expect("open");
    let bytes = setup
        .vfs
        .read("textures/terrain/tamriel/tamriel.32.0.-32_n.dds")
        .expect("normal map");
    let dds = sky_dds::Dds::parse(&bytes).expect("dds");
    let rgba = dds.decode_rgba8(0, 0).expect("decode");
    let n = rgba.len() / 4;
    let mean = |c: usize| {
        rgba.iter()
            .skip(c)
            .step_by(4)
            .map(|&v| f64::from(v))
            .sum::<f64>()
            / n as f64
    };
    let (r, g, b) = (mean(0), mean(1), mean(2));
    println!("mean r {r:.0} g {g:.0} b {b:.0}");
    assert!(g > 200.0 && g > r + 50.0 && g > b + 50.0);
    let _ = LodSettings::DEFAULT;
}

/// Vanilla's object LOD above level 4 has no segment per cell, so after a
/// long jump (the map closed, a fast travel) its shapes would draw over the
/// loaded cells: every one is cut up by cell as it loads.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn coarse_object_lod_can_be_hidden_per_cell() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -3)).expect("open");
    let lod = sky_game::lod::source(&setup.world, &setup.vfs, setup.worldspace).expect("lod");
    for level in [8, 16] {
        // The block over Fort Greymoor, west of Whiterun.
        let b = lod.settings.block_at(level, (-3, 0));
        let loaded = sky_game::lod::load_block(&setup.vfs, &lod.world, b);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let shapes: Vec<_> = loaded
            .meshes
            .iter()
            .filter(|m| m.kind == LodKind::Objects)
            .flat_map(|m| &m.shapes)
            .collect();
        assert!(!shapes.is_empty(), "objects at level {level}");
        for s in &shapes {
            let cells: HashSet<_> = s.cells.iter().map(|(c, _)| *c).collect();
            assert_eq!(cells.len(), s.cells.len());
            assert!(cells.len() > 1, "level {level}: {cells:?}");
            assert!(cells.iter().all(|c| b.contains_cell(*c)), "{cells:?}");
            assert!(s.visible_ranges(|_| true).is_empty());
        }
    }
}

/// A cell's terrain is in a frame or more before its models are, and every
/// model of the loaded grid is in (or has failed) in the end.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_cell_waits_for_its_models_and_stops_waiting() {
    let mut h = Harness::new(gpu(), (5, -3), false, None);
    let eye = h.setup.spawn.position;
    let deadline = Instant::now() + Duration::from_secs(300);
    while !(h.stream.grid_resident(eye) && h.stream.in_flight() == 0) {
        h.stream.update(&mut h.scene, eye, 0.016);
        assert!(Instant::now() < deadline, "never loaded");
        std::thread::sleep(Duration::from_millis(2));
    }
    let first = h.stream.lod_waiting_cells(&mut h.scene);
    assert!(!first.is_empty(), "no scene update yet: models are out");
    let t0 = Instant::now();
    while !h.stream.lod_waiting_cells(&mut h.scene).is_empty() {
        h.scene.update(&mut h.renderer, 64 << 20);
        assert!(Instant::now() < deadline, "a cell waits for ever");
        std::thread::sleep(Duration::from_millis(2));
    }
    println!(
        "{} cells waited, the last {:.2?}",
        first.len(),
        t0.elapsed()
    );
}
