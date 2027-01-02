use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use sky_render::lod::LodShape;
use sky_render::mesh::{Aabb, Indices, PackedMesh};

fn tamriel() -> LodSettings {
    LodSettings::DEFAULT
}

fn cells_of(b: &LodBlock) -> impl Iterator<Item = Grid> + '_ {
    let l = b.level as i32;
    (0..l).flat_map(move |dy| (0..l).map(move |dx| (b.x + dx, b.y + dy)))
}

#[test]
fn selected_blocks_tile_the_grid_without_overlap() {
    let s = tamriel();
    let sel = select(&s, Vec2::new(22528.0, -10240.0), &LodDistances::default());
    let mut covered: HashSet<Grid> = HashSet::new();
    for b in &sel {
        for c in cells_of(b) {
            assert!(covered.insert(c), "cell {c:?} covered twice");
        }
    }
    assert_eq!(covered.len(), 256 * 256, "every cell of the grid");
}

#[test]
fn levels_follow_the_block_distances() {
    let s = tamriel();
    let d = LodDistances::default();
    let eye = Vec2::new(22528.0, -10240.0);
    let sel = select(&s, eye, &d);
    for b in &sel {
        // A block exists because its parent was split: the parent is
        // within the distance of the block's level.
        let parent = s.block_at(b.level * 2, (b.x, b.y));
        let dist = parent.distance(eye);
        match b.level {
            4 => assert!(dist < d.level0, "{b:?} at {dist}"),
            8 => assert!(dist < d.level1, "{b:?} at {dist}"),
            16 => assert!(dist < d.maximum, "{b:?} at {dist}"),
            32 => {}
            l => panic!("level {l}"),
        }
        let dist = b.distance(eye);
        // A coarser block is never closer than its split distance.
        if b.level > 4 {
            assert!(dist >= d.split(b.level / 2, 4), "{b:?} should split");
        }
    }
    // The camera's own cell is level 4; far corners of the map level 32.
    assert!(sel.contains(&s.block_at(4, (5, -3))));
    assert!(sel.contains(&LodBlock::new(32, -96, -96)));
    let count = |l| sel.iter().filter(|b| b.level == l).count();
    assert!(count(4) > 4 && count(8) > 4 && count(16) > 4 && count(32) > 4);
}

#[test]
fn level_four_covers_the_loaded_grid_even_with_short_distances() {
    let s = tamriel();
    let d = LodDistances {
        level0: 100.0,
        level1: 200.0,
        maximum: 300.0,
    }
    .covering(4);
    for eye in [
        Vec2::new(22528.0, -10240.0),
        Vec2::new(-1.0, 1.0),
        Vec2::new(4095.0, 4095.0),
    ] {
        let sel = select(&s, eye, &d);
        let c = (
            (eye.x / CELL_SIZE).floor() as i32,
            (eye.y / CELL_SIZE).floor() as i32,
        );
        for dy in -4..=4 {
            for dx in -4..=4 {
                let cell = (c.0 + dx, c.1 + dy);
                let b = sel.iter().find(|b| b.contains_cell(cell)).expect("covered");
                assert_eq!(b.level, 4, "cell {cell:?} at {eye:?}");
            }
        }
    }
}

#[test]
fn an_offset_grid_snaps_to_its_south_west_cell() {
    let s = LodSettings {
        south_west: (-23, -9),
        stride: 32,
        min_level: 4,
        max_level: 32,
    };
    let sel = select(
        &s,
        Vec2::new(-12.0 * CELL_SIZE, 0.0),
        &LodDistances::default(),
    );
    for b in &sel {
        assert_eq!((b.x + 23).rem_euclid(b.level as i32), 0, "{b:?}");
        assert_eq!((b.y + 9).rem_euclid(b.level as i32), 0, "{b:?}");
    }
    let cells: usize = sel.iter().map(|b| (b.level * b.level) as usize).sum();
    assert_eq!(cells, 32 * 32);
}

fn set(v: &[LodBlock]) -> BTreeSet<LodBlock> {
    v.iter().copied().collect()
}

#[test]
fn a_split_waits_until_all_four_children_are_ready() {
    let parent = LodBlock::new(8, 0, 0);
    let kids = parent.children();
    let shown = set(&[parent]);
    let wanted = set(&kids);
    let s = swap(&shown, &wanted, |b| *b != kids[2]);
    assert_eq!(s, Swap::default(), "one child missing: nothing changes");
    let s = swap(&shown, &wanted, |_| true);
    assert_eq!(s.hide, vec![parent]);
    assert_eq!(set(&s.show), wanted);
}

#[test]
fn a_merge_waits_for_the_parent() {
    let parent = LodBlock::new(8, 0, 0);
    let kids = parent.children();
    let s = swap(&set(&kids), &set(&[parent]), |_| false);
    assert_eq!(s, Swap::default());
    let s = swap(&set(&kids), &set(&[parent]), |_| true);
    assert_eq!(set(&s.hide), set(&kids));
    assert_eq!(s.show, vec![parent]);
}

#[test]
fn unrelated_groups_swap_independently_and_new_ground_needs_no_partner() {
    let a = LodBlock::new(8, 0, 0);
    let b = LodBlock::new(8, 64, 64);
    let far_new = LodBlock::new(4, -100, -100);
    let shown = set(&[a, b]);
    let mut wanted: BTreeSet<LodBlock> = a.children().into_iter().collect();
    wanted.extend(b.children());
    wanted.insert(far_new);
    // b's children are ready, a's are not; far_new is ready.
    let s = swap(&shown, &wanted, |x| !a.overlaps(x));
    assert_eq!(s.hide, vec![b]);
    let shown_now: BTreeSet<LodBlock> = s.show.iter().copied().collect();
    let mut expect: BTreeSet<LodBlock> = b.children().into_iter().collect();
    expect.insert(far_new);
    assert_eq!(shown_now, expect);
}

#[test]
fn blocks_out_of_range_go_at_once() {
    let a = LodBlock::new(4, 0, 0);
    let s = swap(&set(&[a]), &BTreeSet::new(), |_| false);
    assert_eq!(s.hide, vec![a]);
}

/// Records what the stream does to the scene.
#[derive(Default)]
struct FakeSink {
    meshes: HashMap<u64, bool>,
    water: HashMap<u64, WaterPlane>,
    hidden: HashSet<Grid>,
    /// Keys not ready yet (textures loading).
    pending: HashSet<u64>,
    /// Keys the scene would still be dissolving in or out.
    fading: HashSet<u64>,
    /// Keys removed while dissolving: a hole in the land.
    cut_short: usize,
}

impl LodSink for FakeSink {
    fn add_lod(&mut self, key: u64, _mesh: LodMesh) {
        assert!(self.meshes.insert(key, false).is_none(), "added twice");
    }
    fn remove_lod(&mut self, key: u64) {
        self.meshes.remove(&key);
        self.cut_short += usize::from(self.fading.remove(&key));
    }
    fn show_lod(&mut self, key: u64, shown: bool) {
        let now = self.meshes.get_mut(&key).expect("shown before added");
        if std::mem::replace(now, shown) != shown {
            self.fading.insert(key);
        }
    }
    fn cut_lod_fades(&mut self) {
        self.fading.clear();
    }
    fn lod_ready(&self, key: u64) -> bool {
        self.meshes.contains_key(&key) && !self.pending.contains(&key)
    }
    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>) {
        self.hidden = cells.clone();
    }
    fn add_lod_water(&mut self, key: u64, plane: WaterPlane) {
        assert!(self.water.insert(key, plane).is_none());
    }
    fn remove_lod_water(&mut self, key: u64) {
        assert!(self.water.remove(&key).is_some());
    }
}

/// A one-shape terrain mesh, plus one water piece per cell of its south
/// row.
fn fake_block(b: LodBlock) -> LoadedLod {
    let shape = LodShape {
        mesh: PackedMesh {
            vertices: Vec::new(),
            indices: Indices::U16(vec![0, 0, 0]),
            bounds: None,
            transform: glam::Mat4::IDENTITY,
        },
        cells: Vec::new(),
        diffuse: None,
        normal: None,
        model_space_normals: true,
        alpha_test: None,
        two_sided: false,
        clip_loaded: true,
        bounds: Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        },
    };
    let water = (0..b.level as i32)
        .map(|dx| {
            let cell = (b.x + dx, b.y);
            let min = Vec2::new(cell.0 as f32, cell.1 as f32) * CELL_SIZE;
            LodWater {
                cell,
                min,
                max: min + Vec2::splat(CELL_SIZE),
                height: -100.0,
            }
        })
        .collect();
    LoadedLod {
        meshes: vec![LodMesh {
            block: b,
            kind: LodKind::Terrain,
            shapes: vec![shape],
            water,
            trees: None,
        }],
        errors: Vec::new(),
    }
}

fn small_world() -> LodSettings {
    LodSettings {
        south_west: (0, 0),
        stride: 32,
        min_level: 4,
        max_level: 32,
    }
}

fn stream() -> LodStream {
    LodStream::with_loader(
        "Test",
        small_world(),
        Some(Arc::new(WaterStyle::default())),
        LodConfig {
            distances: LodDistances {
                level0: 20000.0,
                level1: 40000.0,
                maximum: 80000.0,
            },
            max_in_flight: 4,
            cache: 4,
        },
        2,
        fake_block,
    )
}

/// Updates until settled (or panics after a while).
fn settle(s: &mut LodStream, sink: &mut FakeSink, eye: Vec3, hidden: &HashSet<Grid>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !s.settled() {
        s.update(sink, eye, hidden);
        assert!(Instant::now() < deadline, "never settled");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Every cell of the grid drawn by exactly one shown block.
fn assert_tiled(sink: &FakeSink, s: &LodStream) {
    let shown: Vec<LodBlock> = s.shown().iter().copied().collect();
    for b in &shown {
        assert_eq!(
            sink.meshes.get(&mesh_key(*b, LodKind::Terrain)),
            Some(&true)
        );
    }
    let drawn = sink.meshes.values().filter(|v| **v).count();
    assert_eq!(drawn, shown.len(), "only shown blocks draw");
    let cells: usize = shown.iter().map(|b| (b.level * b.level) as usize).sum();
    assert_eq!(cells, 32 * 32);
}

#[test]
fn the_stream_loads_and_shows_a_tiling_around_the_camera() {
    let mut s = stream();
    let mut sink = FakeSink::default();
    let eye = Vec3::new(50000.0, 50000.0, 0.0);
    settle(&mut s, &mut sink, eye, &HashSet::new());
    assert_tiled(&sink, &s);
    assert!(s.shown().iter().any(|b| b.level == 4));
}

#[test]
fn moving_never_leaves_a_hole_or_an_overlap() {
    let mut s = stream();
    let mut sink = FakeSink::default();
    settle(
        &mut s,
        &mut sink,
        Vec3::new(10000.0, 10000.0, 0.0),
        &HashSet::new(),
    );
    // Fly across the map; textures of new blocks arrive late.
    for step in 0..200 {
        let eye = Vec3::new(
            10000.0 + step as f32 * 500.0,
            10000.0 + step as f32 * 400.0,
            0.0,
        );
        // Hold back readiness of everything added in the last few frames.
        let newest: Vec<u64> = sink.meshes.keys().copied().collect();
        if step % 3 == 0 {
            sink.pending.clear();
        } else {
            sink.pending
                .extend(newest.into_iter().filter(|k| !sink.meshes[k]));
        }
        s.update(&mut sink, eye, &HashSet::new());
        assert_tiled(&sink, &s);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn level_four_water_under_hidden_cells_is_left_out() {
    let mut s = stream();
    let mut sink = FakeSink::default();
    let eye = Vec3::new(2000.0, 2000.0, 0.0);
    settle(&mut s, &mut sink, eye, &HashSet::new());
    let before = sink.water.len();
    let hidden: HashSet<Grid> = [(0, 0), (1, 0)].into_iter().collect();
    s.update(&mut sink, eye, &hidden);
    assert_eq!(sink.hidden, hidden);
    assert_eq!(sink.water.len(), before - 2);
    for w in sink.water.values() {
        let cell = ((w.min.x / CELL_SIZE) as i32, (w.min.y / CELL_SIZE) as i32);
        assert!(!hidden.contains(&cell), "water drawn over loaded {cell:?}");
    }
    s.update(&mut sink, eye, &HashSet::new());
    assert_eq!(sink.water.len(), before);
}

#[test]
fn clear_takes_everything_out() {
    let mut s = stream();
    let mut sink = FakeSink::default();
    settle(
        &mut s,
        &mut sink,
        Vec3::new(2000.0, 2000.0, 0.0),
        &HashSet::new(),
    );
    s.clear(&mut sink);
    assert!(sink.meshes.is_empty() && sink.water.is_empty());
}

#[test]
fn unwanted_blocks_beyond_the_cache_are_evicted() {
    let mut s = stream();
    let mut sink = FakeSink::default();
    settle(
        &mut s,
        &mut sink,
        Vec3::new(2000.0, 2000.0, 0.0),
        &HashSet::new(),
    );
    settle(
        &mut s,
        &mut sink,
        Vec3::new(120000.0, 120000.0, 0.0),
        &HashSet::new(),
    );
    let spare = s.loaded() - s.shown().len();
    assert!(spare <= 4, "{spare} spare blocks kept");
    assert_eq!(sink.meshes.len(), s.loaded());
}

const AT_MAP: Vec3 = Vec3::new(65000.0, 65000.0, 0.0);
const AT_WORLD: Vec3 = Vec3::new(2000.0, 2000.0, 0.0);

/// The world's distances, and a settled stream around [`AT_WORLD`].
fn in_the_world() -> (LodStream, FakeSink, Arc<AtomicUsize>, LodDistances) {
    let loads = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&loads);
    let world = LodDistances {
        level0: 20000.0,
        level1: 40000.0,
        maximum: 80000.0,
    };
    let cfg = LodConfig {
        distances: world,
        max_in_flight: 4,
        cache: 4,
    };
    let mut s = LodStream::with_loader("Test", small_world(), None, cfg, 2, move |b| {
        count.fetch_add(1, Ordering::SeqCst);
        fake_block(b)
    });
    let mut sink = FakeSink::default();
    settle(&mut s, &mut sink, AT_WORLD, &HashSet::new());
    sink.fading.clear();
    (s, sink, loads, world)
}

/// Updates until settled, the land whole and nothing dissolving in any
/// frame.
fn switch_to(s: &mut LodStream, sink: &mut FakeSink, eye: Vec3, d: LodDistances) -> usize {
    s.set_distances(d);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut frames = 0;
    loop {
        s.update(sink, eye, &HashSet::new());
        frames += 1;
        assert_tiled(sink, s);
        assert!(sink.fading.is_empty(), "frame {frames} dissolves");
        assert_eq!(sink.cut_short, 0);
        if s.settled() {
            return frames;
        }
        assert!(Instant::now() < deadline, "never settled");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn opening_and_closing_the_map_never_leaves_ground_without_a_block() {
    let (mut s, mut sink, loads, world) = in_the_world();
    let near = s.shown().clone();
    switch_to(&mut s, &mut sink, AT_MAP, LodDistances::MAP);
    let map = s.shown().clone();
    assert!(map.iter().all(|b| b.level == 16), "{map:?}");
    // Closing: the world's blocks were kept, past the cache of four.
    let loaded = loads.load(Ordering::SeqCst);
    assert_eq!(switch_to(&mut s, &mut sink, AT_WORLD, world), 1);
    assert_eq!(s.shown(), &near);
    // And so were the map's.
    assert_eq!(switch_to(&mut s, &mut sink, AT_MAP, LodDistances::MAP), 1);
    assert_eq!(s.shown(), &map);
    assert_eq!(loads.load(Ordering::SeqCst), loaded, "read again");
}

#[test]
fn a_map_closed_before_its_land_arrived_gives_the_world_back_at_once() {
    let (mut s, mut sink, _, world) = in_the_world();
    let near = s.shown().clone();
    s.set_distances(LodDistances::MAP);
    s.update(&mut sink, AT_MAP, &HashSet::new());
    assert_tiled(&sink, &s);
    assert_eq!(switch_to(&mut s, &mut sink, AT_WORLD, world), 1);
    assert_eq!(s.shown(), &near);
}

#[test]
fn moving_dissolves_again_once_the_view_has_switched() {
    let (mut s, mut sink, _, world) = in_the_world();
    switch_to(&mut s, &mut sink, AT_MAP, LodDistances::MAP);
    switch_to(&mut s, &mut sink, AT_WORLD, world);
    // The player moves: a new cell, and dissolves as before.
    s.update(&mut sink, AT_MAP, &HashSet::new());
    settle(&mut s, &mut sink, AT_MAP, &HashSet::new());
    assert!(!sink.fading.is_empty());
}

#[test]
fn keys_do_not_collide() {
    let blocks = [
        LodBlock::new(4, -96, -96),
        LodBlock::new(4, 159, 159),
        LodBlock::new(32, -96, -96),
        LodBlock::new(8, -96, -96),
    ];
    let mut keys = HashSet::new();
    for b in blocks {
        assert!(keys.insert(mesh_key(b, LodKind::Terrain)));
        assert!(keys.insert(mesh_key(b, LodKind::Objects)));
        assert!(keys.insert(mesh_key(b, LodKind::Trees)));
        for i in [0, 1, 999] {
            let k = water_key(b, i);
            assert!(keys.insert(k));
            // Cell water keys (`exterior::terrain_key`) of real cells.
            for g in [(-96, -96), (159, 159), (0, 0), (-1, -1)] {
                assert_ne!(k, crate::exterior::terrain_key(g));
            }
        }
    }
}

fn tree_list(types: &[(i32, f32, f32)]) -> Vec<u8> {
    let mut b = (types.len() as i32).to_le_bytes().to_vec();
    for (i, w, h) in types {
        b.extend(i.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        for v in [0.0f32, 0.0, 0.5, 0.5] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u32.to_le_bytes());
    }
    b
}

fn tree_block(trees: &[(i32, [f32; 3])]) -> Vec<u8> {
    let mut b = (trees.len() as i32).to_le_bytes().to_vec();
    for (kind, p) in trees {
        b.extend(kind.to_le_bytes());
        b.extend(1i32.to_le_bytes());
        for v in p.iter().chain(&[0.0, 1.0]) {
            b.extend(v.to_le_bytes());
        }
        b.extend([0; 12]);
    }
    b
}

/// Generated LOD (xLODGen, DynDOLOD) ships loose files over the archives:
/// tree LOD loads from them, a broken block is a failure and not a crash,
/// and a tree of a type the list lacks is left out.
#[test]
fn tree_lod_loads_from_loose_files() {
    let dir = tempfile::tempdir().expect("tmp");
    let trees = dir.path().join("meshes/terrain/test/trees");
    std::fs::create_dir_all(&trees).expect("mkdir");
    std::fs::write(
        trees.join("test.lst"),
        tree_list(&[(0, 300.0, 900.0), (3, 500.0, 1500.0)]),
    )
    .expect("lst");
    std::fs::write(
        trees.join("test.4.0.0.btt"),
        tree_block(&[
            (0, [100.0, 100.0, 50.0]),
            (9, [200.0, 100.0, 50.0]),
            (3, [5000.0, 9000.0, 70.0]),
        ]),
    )
    .expect("btt");
    std::fs::write(trees.join("test.4.4.0.btt"), [1, 0, 0, 0, 7]).expect("btt");
    let vfs = Vfs::builder().loose_dir(dir.path()).build().expect("vfs");

    let l = load_block(&vfs, "Test", LodBlock::new(4, 0, 0));
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    assert_eq!(l.meshes.len(), 1);
    let m = &l.meshes[0];
    assert_eq!(m.kind, LodKind::Trees);
    let t = m.trees.as_ref().expect("trees");
    assert_eq!(t.atlas, "textures/terrain/test/trees/testtreelod.dds");
    assert_eq!(t.instances.len(), 2, "type 9 is not in the list");
    assert_eq!(t.instances[1].size, [500.0, 1500.0]);
    assert_eq!(m.texture_paths(), vec![t.atlas.clone()]);

    let broken = load_block(&vfs, "Test", LodBlock::new(4, 4, 0));
    assert!(broken.meshes.is_empty());
    assert_eq!(broken.errors.len(), 1, "{:?}", broken.errors);
    assert!(
        load_block(&vfs, "Test", LodBlock::new(4, 8, 0))
            .meshes
            .is_empty()
    );

    // The tree stream reads the list once and shows the trees.
    let vfs = Arc::new(vfs);
    let settings = LodSettings {
        south_west: (0, 0),
        stride: 8,
        min_level: 4,
        max_level: 8,
    };
    let mut s = LodStream::trees(vfs, "Test", settings, 75000.0, 1).expect("tree list");
    let mut sink = FakeSink::default();
    settle(
        &mut s,
        &mut sink,
        Vec3::new(100.0, 100.0, 0.0),
        &HashSet::new(),
    );
    let key = mesh_key(LodBlock::new(4, 0, 0), LodKind::Trees);
    assert_eq!(sink.meshes.get(&key), Some(&true));
    assert_eq!(s.failures().len(), 1, "the broken block");
}

#[test]
fn dropping_the_stream_does_not_wait_for_loads() {
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (started_tx, release_rx) = (Mutex::new(started_tx), Mutex::new(release_rx));
    let waited_out = Arc::new(AtomicBool::new(false));
    let gave_up = Arc::clone(&waited_out);
    let loader = move |b| {
        let _ = started_tx.lock().map(|t| t.send(()));
        // Held until the test ends: a drop that waited for this load would
        // end only when it gives up.
        let _ = release_rx.lock().map(|r| {
            if r.recv_timeout(Duration::from_secs(60)) == Err(RecvTimeoutError::Timeout) {
                gave_up.store(true, Ordering::SeqCst);
            }
        });
        fake_block(b)
    };
    let mut s =
        LodStream::with_loader("Test", small_world(), None, LodConfig::default(), 2, loader);
    let mut sink = FakeSink::default();
    s.update(&mut sink, Vec3::new(50000.0, 50000.0, 0.0), &HashSet::new());
    assert!(s.in_flight() > 0);
    let loading = started_rx.recv_timeout(Duration::from_secs(60));
    assert!(loading.is_ok(), "no load started");
    drop(s);
    assert!(!waited_out.load(Ordering::SeqCst), "drop waited for a load");
    drop(release_tx);
}

#[test]
fn trees_reach_past_the_ground_drawn_at_their_level() {
    let settings = LodSettings::DEFAULT;
    let eye = Vec2::new(2048.0, 2048.0);
    let ground = select(&settings, eye, &LodDistances::default());
    let trees = select(&settings, eye, &LodDistances::trees(75000.0));
    let finest = |set: &BTreeSet<LodBlock>| -> BTreeSet<LodBlock> {
        set.iter().copied().filter(|b| b.level == 4).collect()
    };
    let (ground, trees) = (finest(&ground), finest(&trees));
    assert!(ground.is_subset(&trees));
    // Every level-4 block within the distance has its trees.
    let far = LodBlock::new(4, 16, 0);
    assert!(far.distance(eye) < 75000.0 && far.distance(eye) > 60000.0);
    assert!(trees.contains(&far) && !ground.contains(&far));
    // None at no distance.
    assert!(finest(&select(&settings, eye, &LodDistances::trees(0.0))).is_empty());
}

#[test]
fn view_distances_come_from_the_inis() {
    let d = ViewDistances::default();
    assert_eq!(ViewDistances::from_ini(""), d);
    let v = ViewDistances::from_ini(
        "[TerrainManager]\r\nfBlockLevel0Distance=60000\r\nfBlockLevel1Distance=nan\r\n\
         fBlockMaximumDistance=1e30\r\nfTreeLoadDistance=-5\r\n\
         [Grass]\r\nfGrassStartFadeDistance=abc\r\n",
    );
    assert_eq!(v.lod.level0, 60000.0);
    assert_eq!(v.lod.level1, d.lod.level1);
    assert_eq!(v.lod.maximum, 1_000_000.0);
    assert_eq!((v.trees, v.grass_fade), (0.0, d.grass_fade));
    // The prefs beside the ini go over it; neither is needed.
    let dir = tempfile::tempdir().expect("tempdir");
    let ini = dir.path().join("Skyrim.ini");
    assert_eq!(ViewDistances::read(Some(&ini)), d);
    std::fs::write(
        &ini,
        "[Grass]\nfGrassStartFadeDistance=1000\n[TerrainManager]\n",
    )
    .expect("ini");
    assert_eq!(ViewDistances::read(Some(&ini)).grass_fade, 1000.0);
    std::fs::write(
        dir.path().join("SkyrimPrefs.ini"),
        "[Grass]\nfGrassStartFadeDistance=2300\n[TerrainManager]\nfTreeLoadDistance=12500\n",
    )
    .expect("prefs");
    let v = ViewDistances::read(Some(&ini));
    assert_eq!((v.grass_fade, v.trees), (2300.0, 12500.0));
    assert_eq!(ViewDistances::read(None), d);
}

/// The lines the game writes for its shadows, and values past ours.
#[test]
fn the_shadows_settings_come_from_the_inis() {
    let of = |text: &str| ViewDistances::from_ini(text).shadows;
    let s = of(
        "[Display]\r\nfFirstSliceDistance=2000.0000\r\nfShadowDistance=10000.0000\r\n\
         iShadowMapResolution=4096\r\niNumSplits=2\r\n",
    );
    assert_eq!((s.distance, s.first), (10_000.0, 2000.0));
    assert_eq!((s.resolution, s.splits), (4096, 2));
    let wild = of("[Display]\nfShadowDistance=1e9\niShadowMapResolution=99999\niNumSplits=70\n");
    assert_eq!((wild.distance, wild.resolution), (20_000.0, 8192));
    assert_eq!((wild.splits, wild.texels()), (4, 4096), "512 MB at most");
    let none = of("[Display]\niShadowMapResolution=-3\n");
    assert_eq!(none.texels(), 2048, "the default");
    assert!(of("[Display]\nfShadowDistance=0\n").reaches().is_empty());
}
