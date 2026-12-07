use super::*;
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
}

impl LodSink for FakeSink {
    fn add_lod(&mut self, key: u64, _mesh: LodMesh) {
        assert!(self.meshes.insert(key, false).is_none(), "added twice");
    }
    fn remove_lod(&mut self, key: u64) {
        self.meshes.remove(&key);
    }
    fn show_lod(&mut self, key: u64, shown: bool) {
        *self.meshes.get_mut(&key).expect("shown before added") = shown;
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
