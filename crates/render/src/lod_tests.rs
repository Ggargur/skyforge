use super::*;
use crate::mesh::Indices;
use sky_nif::{SegmentData, Transform};

fn settings() -> LodSettings {
    LodSettings::DEFAULT
}

#[test]
fn lod_settings_parse_the_vanilla_tamriel_file() {
    // lodsettings/tamriel.lod: -96, -96, 256, 4, 32.
    let b = [
        0xa0, 0xff, 0xa0, 0xff, 0x00, 0x01, 0, 0, 4, 0, 0, 0, 0x20, 0, 0, 0,
    ];
    let s = LodSettings::parse(&b).expect("parse");
    assert_eq!(s, LodSettings::DEFAULT);
    assert_eq!(s.levels().collect::<Vec<_>>(), vec![4, 8, 16, 32]);
    assert_eq!(LodSettings::parse(&b[..15]), None);
    let mut bad = b;
    bad[8] = 3;
    assert_eq!(
        LodSettings::parse(&bad),
        None,
        "level 3 is not a power of two"
    );
}

#[test]
fn blocks_snap_to_the_grid_of_the_south_west_cell() {
    let s = settings();
    assert_eq!(s.block_at(4, (5, -3)), LodBlock::new(4, 4, -4));
    assert_eq!(s.block_at(32, (5, -3)), LodBlock::new(32, 0, -32));
    // Blackreach starts at (-23, -9): its blocks are offset by that.
    let br = LodSettings {
        south_west: (-23, -9),
        stride: 32,
        min_level: 4,
        max_level: 32,
    };
    assert_eq!(br.block_at(4, (-12, 0)), LodBlock::new(4, -15, -1));
    assert_eq!(br.block_at(16, (-8, 0)), LodBlock::new(16, -23, -9));
}

#[test]
fn block_paths_follow_the_vanilla_names() {
    let b = LodBlock::new(4, 4, -4);
    assert_eq!(
        b.terrain_path("Tamriel"),
        "meshes/terrain/tamriel/tamriel.4.4.-4.btr"
    );
    assert_eq!(
        b.objects_path("Tamriel"),
        "meshes/terrain/tamriel/objects/tamriel.4.4.-4.bto"
    );
}

#[test]
fn block_geometry() {
    let b = LodBlock::new(8, 0, -8);
    assert!(b.contains_cell((7, -1)) && !b.contains_cell((8, -1)) && !b.contains_cell((0, 0)));
    assert!(b.overlaps(&LodBlock::new(4, 4, -4)));
    assert!(!b.overlaps(&LodBlock::new(4, 8, -4)));
    assert_eq!(b.children()[3], LodBlock::new(4, 4, -4));
    assert_eq!(b.distance(Vec2::new(100.0, -100.0)), 0.0);
    assert_eq!(b.distance(Vec2::new(-1000.0, 0.0)), 1000.0);
    let keys: std::collections::HashSet<u64> =
        [b, LodBlock::new(4, 0, -8), LodBlock::new(8, -8, 0)]
            .iter()
            .map(LodBlock::key)
            .collect();
    assert_eq!(keys.len(), 3);
}

/// A flat 2×2 quad (0..size) at height `z`, two triangles.
fn quad_mesh(size: f32, z: f32, transform: Transform) -> Mesh {
    Mesh {
        positions: vec![
            [0.0, 0.0, z],
            [size, 0.0, z],
            [0.0, size, z],
            [size, size, z],
        ],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
        indices: vec![0, 1, 2, 1, 3, 2],
        transform,
        ..Mesh::default()
    }
}

fn scaled(scale: f32, t: [f32; 3]) -> Transform {
    Transform {
        translation: t,
        scale,
        ..Transform::IDENTITY
    }
}

fn shape(mesh: Mesh, water: bool) -> SourceShape {
    let mut material = Material::default();
    material.textures.diffuse = Some("textures/terrain/tamriel/tamriel.4.4.-4.dds".into());
    SourceShape {
        mesh,
        material,
        segments: Vec::new(),
        water,
    }
}

#[test]
fn terrain_vertices_are_block_local_and_scaled() {
    // Block (4, -4) at level 4: a 4096-unit raw quad with scale 4 covers
    // the block, offset by its origin.
    let b = LodBlock::new(4, 4, -4);
    let m = build_lod(
        vec![shape(
            quad_mesh(4096.0, -1000.0, scaled(4.0, [0.0; 3])),
            false,
        )],
        LodKind::Terrain,
        b,
    )
    .expect("build");
    let s = &m.shapes[0];
    assert!(s.clip_loaded);
    assert_eq!(s.bounds.min, Vec3::new(16384.0, -16384.0, -4000.0));
    assert_eq!(s.bounds.max, Vec3::new(32768.0, 0.0, -4000.0));
    assert!(s.cells.is_empty());
    assert_eq!(
        m.texture_paths(),
        vec!["textures/terrain/tamriel/tamriel.4.4.-4.dds".to_owned()]
    );
}

#[test]
fn object_vertices_use_the_shape_transform_only() {
    let b = LodBlock::new(4, 4, -4);
    let m = build_lod(
        vec![shape(
            quad_mesh(10.0, 5.0, scaled(4.0, [16384.0, -16384.0, 0.0])),
            false,
        )],
        LodKind::Objects,
        b,
    )
    .expect("build");
    let s = &m.shapes[0];
    assert!(!s.clip_loaded);
    assert_eq!(s.bounds.min, Vec3::new(16384.0, -16384.0, 20.0));
    assert_eq!(s.bounds.max, Vec3::new(16424.0, -16344.0, 20.0));
}

#[test]
fn level_four_segments_map_to_cells_column_major() {
    let b = LodBlock::new(4, 4, -4);
    // Six triangles: segment 1 has two, segment 5 four; the rest are empty.
    let mut mesh = quad_mesh(10.0, 0.0, Transform::IDENTITY);
    mesh.indices = [0u16, 1, 2, 1, 3, 2].repeat(3);
    let mut segments = vec![
        SegmentData {
            flags: 0,
            index: 0,
            num_triangles: 0
        };
        16
    ];
    segments[1] = SegmentData {
        flags: 0,
        index: 0,
        num_triangles: 2,
    };
    segments[5] = SegmentData {
        flags: 0,
        index: 6,
        num_triangles: 4,
    };
    let mut s = shape(mesh, false);
    s.segments = segments;
    let m = build_lod(vec![s], LodKind::Objects, b).expect("build");
    let shape = &m.shapes[0];
    assert_eq!(shape.cells, vec![((4, -3), 0..6), ((5, -3), 6..18)]);
    assert_eq!(shape.visible_ranges(|_| false), vec![0..18]);
    assert_eq!(shape.visible_ranges(|c| c == (4, -3)), vec![6..18]);
    assert_eq!(shape.visible_ranges(|c| c == (5, -3)), vec![0..6]);
    assert!(shape.visible_ranges(|_| true).is_empty());
}

/// Generated LOD whose level-4 shapes have no per-cell segments is still
/// hidden per cell: the triangles are regrouped by the cell under them.
#[test]
fn level_four_objects_without_segments_are_regrouped_by_cell() {
    let b = LodBlock::new(4, 0, 0);
    // Two quads: one in cell (2, 1), one in cell (0, 0), interleaved.
    let mut mesh = Mesh::default();
    let quad = |x: f32, y: f32| {
        [
            [x, y, 0.0],
            [x + 100.0, y, 0.0],
            [x, y + 100.0, 0.0],
            [x + 100.0, y + 100.0, 0.0],
        ]
    };
    mesh.positions
        .extend(quad(2.0 * CELL_SIZE + 10.0, CELL_SIZE + 10.0));
    mesh.positions.extend(quad(10.0, 10.0));
    mesh.uvs = vec![[0.0, 0.0]; 8];
    mesh.indices = vec![0, 1, 2, 4, 5, 6, 1, 3, 2, 5, 7, 6];
    let m = build_lod(vec![shape(mesh, false)], LodKind::Objects, b).expect("build");
    let s = &m.shapes[0];
    assert_eq!(s.cells, vec![((0, 0), 0..6), ((2, 1), 6..12)]);
    let Indices::U16(ix) = &s.mesh.indices else {
        panic!("u16")
    };
    assert_eq!(ix, &vec![4, 5, 6, 5, 7, 6, 0, 1, 2, 1, 3, 2]);
    assert_eq!(s.visible_ranges(|c| c == (0, 0)), vec![6..12]);
}

/// A coarse block is under loaded cells while the finer ones load (after
/// the map, a fast travel), so its objects are hidden per cell as well.
#[test]
fn coarse_objects_are_hidden_per_cell() {
    for level in [8, 16, 32] {
        let b = LodBlock::new(level, 0, 0);
        let far = level as i32 - 1;
        let mut mesh = Mesh::default();
        for at in [far as f32 * CELL_SIZE, 0.0] {
            let p = at + 10.0;
            mesh.positions
                .extend([[p, p, 0.0], [p + 100.0, p, 0.0], [p, p + 100.0, 0.0]]);
        }
        mesh.uvs = vec![[0.0, 0.0]; 6];
        mesh.indices = vec![0, 1, 2, 3, 4, 5];
        let m = build_lod(vec![shape(mesh, false)], LodKind::Objects, b).expect("build");
        let s = &m.shapes[0];
        assert_eq!(s.cells, vec![((0, 0), 0..3), ((far, far), 3..6)]);
        assert_eq!(s.visible_ranges(|c| c == (0, 0)), vec![3..6]);
    }
}

/// A broken or modded file's positions do not overflow the cell of a
/// triangle.
#[test]
fn absurd_positions_are_regrouped_without_overflowing() {
    let b = LodBlock::new(16, -96, -96);
    for at in [1e30, -1e30, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut mesh = quad_mesh(10.0, 0.0, Transform::IDENTITY);
        mesh.positions.iter_mut().for_each(|p| *p = [at, at, 0.0]);
        let Ok(m) = build_lod(vec![shape(mesh, false)], LodKind::Objects, b) else {
            continue;
        };
        for s in &m.shapes {
            assert!(s.cells.iter().all(|(c, _)| b.contains_cell(*c)), "{at}");
        }
    }
}

#[test]
fn segments_past_the_end_do_not_overflow() {
    let b = LodBlock::new(4, 0, 0);
    let mut s = shape(quad_mesh(10.0, 0.0, Transform::IDENTITY), false);
    s.segments = vec![
        SegmentData {
            flags: 0,
            index: u32::MAX - 2,
            num_triangles: u32::MAX,
        };
        16
    ];
    let m = build_lod(vec![s], LodKind::Objects, b).expect("build");
    assert!(m.shapes[0].cells.iter().all(|(_, r)| r.is_empty()));
}

#[test]
fn a_single_segment_is_replaced_by_cells_from_the_places() {
    let b = LodBlock::new(8, 0, -8);
    let mut s = shape(quad_mesh(10.0, 0.0, Transform::IDENTITY), false);
    s.segments = vec![SegmentData {
        flags: 0,
        index: 0,
        num_triangles: 2,
    }];
    let m = build_lod(vec![s], LodKind::Objects, b).expect("build");
    // Outside the block: clamped to its nearest cell.
    assert_eq!(m.shapes[0].cells, vec![((0, -1), 0..6)]);
}

#[test]
fn terrain_water_quads_become_per_cell_rectangles() {
    // Like vanilla tamriel.4.4.-4.btr: raw quads of 1024 (scale 4: one cell)
    // along the block's south row, at raw height -1175.
    let b = LodBlock::new(4, 4, -4);
    let mut mesh = Mesh {
        transform: scaled(4.0, [0.0; 3]),
        ..Mesh::default()
    };
    for k in 1..4u16 {
        let x = f32::from(k) * 1024.0;
        mesh.positions.extend([
            [x, 0.0, -1175.0],
            [x + 1024.0, 0.0, -1175.0],
            [x, 1024.0, -1175.0],
            [x + 1024.0, 1024.0, -1175.0],
        ]);
        let o = (k - 1) * 4;
        mesh.indices.extend([o, o + 1, o + 2, o + 1, o + 3, o + 2]);
    }
    let m = build_lod(vec![shape(mesh, true)], LodKind::Terrain, b).expect("build");
    assert!(m.shapes.is_empty(), "water is not a drawn shape");
    assert_eq!(m.water.len(), 3);
    assert_eq!(m.water[0].cell, (5, -4));
    assert_eq!(m.water[0].min, Vec2::new(20480.0, -16384.0));
    assert_eq!(m.water[0].max, Vec2::new(24576.0, -12288.0));
    assert_eq!(m.water[0].height, -4700.0);
    assert_eq!(m.water[2].cell, (7, -4));
}

#[test]
fn a_water_quad_spanning_cells_is_split_at_cell_borders() {
    let b = LodBlock::new(4, 0, 0);
    let mut mesh = quad_mesh(6000.0, 10.0, Transform::IDENTITY);
    mesh.positions.iter_mut().for_each(|p| p[0] += 2000.0);
    let m = build_lod(vec![shape(mesh, true)], LodKind::Terrain, b).expect("build");
    let cells: Vec<Grid> = m.water.iter().map(|w| w.cell).collect();
    assert_eq!(cells, vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
    let area: f32 = m
        .water
        .iter()
        .map(|w| (w.max - w.min).x * (w.max - w.min).y)
        .sum();
    assert_eq!(area, 6000.0 * 6000.0);
}

#[test]
fn objects_files_have_no_water() {
    let b = LodBlock::new(4, 0, 0);
    let m = build_lod(
        vec![shape(quad_mesh(10.0, 0.0, Transform::IDENTITY), true)],
        LodKind::Objects,
        b,
    )
    .expect("build");
    assert!(m.water.is_empty() && m.shapes.is_empty());
}

#[test]
fn merged_water_covers_the_same_cells_with_fewer_rectangles() {
    let cell = |x: i32, y: i32, h: f32| {
        let min = Vec2::new(x as f32, y as f32) * CELL_SIZE;
        LodWater {
            cell: (x, y),
            min,
            max: min + Vec2::splat(CELL_SIZE),
            height: h,
        }
    };
    // A 3×2 block at one height, one cell at another, one partial piece.
    let mut pieces: Vec<LodWater> = (0..3)
        .flat_map(|x| (0..2).map(move |y| cell(x, y, -100.0)))
        .collect();
    pieces.push(cell(5, 0, -50.0));
    pieces.push(LodWater {
        cell: (6, 0),
        min: Vec2::new(6.0 * CELL_SIZE, 0.0),
        max: Vec2::new(6.5 * CELL_SIZE, 100.0),
        height: -50.0,
    });
    let mut merged = merge_water(&pieces);
    merged.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    assert_eq!(merged.len(), 3);
    assert_eq!(
        merged[0],
        (Vec2::ZERO, Vec2::new(3.0, 2.0) * CELL_SIZE, -100.0)
    );
    let area: f32 = merged
        .iter()
        .map(|(a, b, _)| (b.x - a.x) * (b.y - a.y))
        .sum();
    let want: f32 = pieces
        .iter()
        .map(|w| (w.max - w.min).x * (w.max - w.min).y)
        .sum();
    assert_eq!(area, want);
}

#[test]
fn fades_run_over_their_frames_and_finish() {
    let mut f = LodFades::default();
    f.fade_in(1, 100);
    f.fade_out(2, 100);
    assert!(f.fading_out(2) && !f.fading_out(1));
    let half = 100 + LOD_FADE_FRAMES / 2;
    let a = f.get(1, half).expect("fading");
    let b = f.get(2, half).expect("fading");
    assert!((a.amount - 0.5).abs() < 0.05 && !a.invert);
    assert!((b.amount - 0.5).abs() < 0.05 && b.invert);
    // In and out together cover every pixel once: amounts sum to 1.
    for frame in 100..=100 + LOD_FADE_FRAMES {
        let (a, b) = (f.get(1, frame).unwrap(), f.get(2, frame).unwrap());
        assert!((a.amount + b.amount - 1.0).abs() < 1e-6);
    }
    let mut done = Vec::new();
    f.finish(half, &mut done);
    assert!(done.is_empty());
    f.finish(100 + LOD_FADE_FRAMES, &mut done);
    done.sort_unstable();
    assert_eq!(done, vec![(1, true), (2, false)]);
    assert!(f.is_empty() && f.get(1, 0).is_none());
}

#[test]
fn a_reversed_fade_carries_on_from_where_it_was() {
    let mut f = LodFades::default();
    f.fade_in(7, 0);
    let at = LOD_FADE_FRAMES / 3;
    let before = f.get(7, at).unwrap().amount;
    f.fade_out(7, at);
    let after = f.get(7, at).unwrap();
    assert!(after.invert);
    assert!((after.amount - before).abs() < 0.05, "{before} {after:?}");
    f.remove(7);
    assert!(f.is_empty());
    assert_eq!(f.iter(0).count(), 0);
}
