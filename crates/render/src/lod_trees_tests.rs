use super::*;

fn lst(types: &[(i32, f32, f32, [f32; 4])]) -> Vec<u8> {
    let mut b = (types.len() as i32).to_le_bytes().to_vec();
    for (i, w, h, uv) in types {
        b.extend(i.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        for v in uv {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u32.to_le_bytes());
    }
    b
}

/// One tree: position, rotation and scale, then the form ID.
type Tree = ([f32; 5], u32);

fn btt(groups: &[(i32, &[Tree])]) -> Vec<u8> {
    let mut b = (groups.len() as i32).to_le_bytes().to_vec();
    for (kind, trees) in groups {
        b.extend(kind.to_le_bytes());
        b.extend((trees.len() as i32).to_le_bytes());
        for (f, id) in trees.iter() {
            for v in f {
                b.extend(v.to_le_bytes());
            }
            b.extend(id.to_le_bytes());
            b.extend([0xAB; 8]);
        }
    }
    b
}

#[test]
fn the_vanilla_tamriel_list_entry_parses() {
    // The first 36 bytes of meshes/terrain/tamriel/trees/tamriel.lst,
    // with the count cut to 1.
    let b: [u8; 36] = [
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x9a, 0x0d, 0x44, 0xdf, 0x2e, 0xbe,
        0x44, 0x89, 0x37, 0x4f, 0x3f, 0x00, 0xa6, 0x16, 0x3b, 0x45, 0x24, 0x65, 0x3f, 0x5c, 0xf0,
        0x7f, 0x3e, 0x00, 0x00, 0x00, 0x00,
    ];
    let t = parse_tree_list(&b).expect("parse");
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].index, 0);
    assert!((t[0].width - 566.41).abs() < 0.01, "{}", t[0].width);
    assert!((t[0].height - 1521.46).abs() < 0.01, "{}", t[0].height);
    // A tall rectangle in the top row of the atlas.
    assert!(t[0].uv_min.y < 0.01 && (t[0].uv_max.y - 0.25).abs() < 0.001);
    assert!(t[0].uv_min.x < t[0].uv_max.x);
}

#[test]
fn the_vanilla_tamriel_block_parses() {
    // meshes/terrain/tamriel/trees/tamriel.4.64.-24.btt in full.
    let b: [u8; 44] = [
        0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x25, 0x24, 0x80,
        0x48, 0x3b, 0xb3, 0xbe, 0xc7, 0x90, 0x43, 0x0b, 0x45, 0xd4, 0x59, 0x88, 0x40, 0x29, 0x5c,
        0x4f, 0x3f, 0x8f, 0x24, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let t = parse_tree_block(&b).expect("parse");
    assert_eq!(t.len(), 1);
    let r = t[0];
    assert_eq!(r.kind, 8);
    assert_eq!(r.form_id, 0x0010_248f);
    assert!((r.scale - 0.81).abs() < 1e-4);
    // In the block's south-west cell, (64, -24).
    let b4 = LodBlock::new(4, 64, -24);
    let cell = (
        (r.position.x / 4096.0).floor() as i32,
        (r.position.y / 4096.0).floor() as i32,
    );
    assert!(b4.contains_cell(cell), "{cell:?}");
    assert!(r.rotation > 0.0 && r.rotation < std::f32::consts::TAU);
}

#[test]
fn groups_and_counts_round_trip() {
    let b = btt(&[
        (
            3,
            &[
                ([1.0, 2.0, 3.0, 0.5, 1.0], 7),
                ([4.0, 5.0, 6.0, 0.0, 2.0], 8),
            ],
        ),
        (0, &[]),
        (5, &[([7.0, 8.0, 9.0, 1.0, 0.5], 9)]),
    ]);
    let t = parse_tree_block(&b).expect("parse");
    assert_eq!(t.len(), 3);
    assert_eq!(
        t.iter().map(|r| (r.kind, r.form_id)).collect::<Vec<_>>(),
        vec![(3, 7), (3, 8), (5, 9)]
    );
    assert_eq!(t[1].position, Vec3::new(4.0, 5.0, 6.0));
    assert_eq!(t[2].scale, 0.5);
}

#[test]
fn truncated_or_lying_files_are_errors_not_panics() {
    let good = btt(&[(1, &[([0.0; 5], 1)])]);
    for n in 0..good.len() {
        assert!(parse_tree_block(&good[..n]).is_err(), "{n} bytes");
    }
    // A count far past the end allocates nothing and fails.
    let mut huge = 1i32.to_le_bytes().to_vec();
    huge.extend(1i32.to_le_bytes());
    huge.extend(i32::MAX.to_le_bytes());
    assert!(parse_tree_block(&huge).is_err());
    assert!(parse_tree_block(&(-1i32).to_le_bytes()).is_err());
    let l = lst(&[(0, 1.0, 2.0, [0.0, 0.0, 1.0, 1.0])]);
    assert!(parse_tree_list(&l[..l.len() - 1]).is_err());
    assert!(parse_tree_list(&[]).is_err());
    // Trailing bytes (generated files may pad) are fine.
    let mut padded = l.clone();
    padded.extend([0; 7]);
    assert_eq!(parse_tree_list(&padded).expect("padded").len(), 1);
}

#[test]
fn types_are_found_by_their_index_not_their_order() {
    let l = parse_tree_list(&lst(&[
        (7, 100.0, 200.0, [0.0, 0.0, 0.5, 0.5]),
        (2, 10.0, 20.0, [0.5, 0.5, 1.0, 1.0]),
        (-1, 1.0, 1.0, [0.0; 4]),
        (1 << 20, 1.0, 1.0, [0.0; 4]),
    ]))
    .expect("parse");
    let types = TreeTypes::new(&l);
    assert_eq!(types.len(), 2);
    assert_eq!(types.get(7).map(|t| t.width), Some(100.0));
    assert_eq!(types.get(2).map(|t| t.height), Some(20.0));
    assert!(types.get(3).is_none() && types.get(-1).is_none() && types.get(1 << 20).is_none());
}

#[test]
fn billboards_scale_the_type_and_skip_unknown_types() {
    let types = TreeTypes::new(&[TreeLodType {
        index: 1,
        width: 400.0,
        height: 1000.0,
        uv_min: Vec2::new(0.25, 0.0),
        uv_max: Vec2::new(0.5, 0.25),
    }]);
    let tree = |kind, x: f32, scale| TreeLodRef {
        kind,
        position: Vec3::new(x, 0.0, 100.0),
        rotation: 0.0,
        scale,
        form_id: 0,
    };
    let refs = [
        tree(1, 0.0, 0.5),
        tree(9, 50.0, 1.0),
        tree(1, 1000.0, 1.0),
        tree(1, 2000.0, 0.0),
        tree(1, f32::NAN, 1.0),
    ];
    let b = TreeBillboards::build(&refs, &types, "atlas.dds").expect("some");
    assert_eq!(b.instances.len(), 2);
    assert_eq!(b.instances[0].size, [200.0, 500.0]);
    assert_eq!(b.instances[1].position, [1000.0, 0.0, 100.0]);
    assert_eq!(b.instances[0].uv, [16384, 0, 32768, 16384]);
    assert_eq!(b.bounds.min, Vec3::new(-100.0, -200.0, 100.0));
    assert_eq!(b.bounds.max, Vec3::new(1200.0, 200.0, 1100.0));
    assert_eq!(b.gpu_bytes(), 2 * 28);
    assert!(TreeBillboards::build(&refs[1..2], &types, "a").is_none());
}

#[test]
fn tree_paths_follow_the_vanilla_names() {
    assert_eq!(
        tree_list_path("Tamriel"),
        "meshes/terrain/tamriel/trees/tamriel.lst"
    );
    assert_eq!(
        tree_atlas_path("Tamriel"),
        "textures/terrain/tamriel/trees/tamrieltreelod.dds"
    );
    assert_eq!(
        LodBlock::new(4, 64, -24).trees_path("Tamriel"),
        "meshes/terrain/tamriel/trees/tamriel.4.64.-24.btt"
    );
}
