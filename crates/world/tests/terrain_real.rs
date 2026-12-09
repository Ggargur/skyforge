//! Landscape texture layers of Tamriel (issue #105) and the land Whiterun's
//! city cells hide (issue #148). Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-world --test terrain_real -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use sky_records::{Land, LandLayer, RecordBody, RecordView};
use sky_world::{Landscape, World};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

/// Texture weights (by diffuse path) at point `p` (row * 17 + column) of
/// quadrant `q`: the base under every layer in layer order, each covering
/// what lies below by its opacity.
fn weights_at(land: &Landscape, q: usize, p: usize) -> HashMap<&str, f32> {
    let quad = &land.quadrants[q];
    let mut w: HashMap<&str, f32> = HashMap::new();
    w.insert(&quad.base.diffuse, 1.0);
    for l in &quad.layers {
        let a = l.opacity[p].clamp(0.0, 1.0);
        for v in w.values_mut() {
            *v *= 1.0 - a;
        }
        *w.entry(&l.texture.diffuse).or_default() += a;
    }
    w
}

/// Half the L1 distance between two texture weightings (0 same, 1 disjoint).
fn distance(a: &HashMap<&str, f32>, b: &HashMap<&str, f32>) -> f32 {
    let mut d: f32 = a
        .iter()
        .map(|(k, v)| (v - b.get(k).copied().unwrap_or(0.0)).abs())
        .sum();
    d += b
        .iter()
        .filter(|(k, _)| !a.contains_key(*k))
        .map(|(_, v)| v.abs())
        .sum::<f32>();
    d / 2.0
}

/// Shared vertices on the borders between a cell's four quadrants (0 SW,
/// 1 SE, 2 NW, 3 NE), and how many look clearly different (> 0.5) from
/// either side, with each quadrant's opacities read through `remap` and
/// quadrant position `i` taken from stored quadrant `quads[i]`.
fn inner_seams(
    lands: &[Landscape],
    quads: [usize; 4],
    remap: fn(usize) -> usize,
) -> (usize, usize) {
    let (mut n, mut bad) = (0, 0);
    for land in lands {
        let mut l = land.clone();
        for (pos, &src) in quads.iter().enumerate() {
            let mut q = land.quadrants[src].clone();
            for layer in &mut q.layers {
                let o = layer.opacity.clone();
                for (p, v) in layer.opacity.iter_mut().enumerate() {
                    *v = o[remap(p)];
                }
            }
            l.quadrants[pos] = q;
        }
        for i in 0..17 {
            for (a, pa, b, pb) in [
                (0, i * 17 + 16, 1, i * 17),
                (2, i * 17 + 16, 3, i * 17),
                (0, 16 * 17 + i, 2, i),
                (1, 16 * 17 + i, 3, i),
            ] {
                n += 1;
                bad += usize::from(distance(&weights_at(&l, a, pa), &weights_at(&l, b, pb)) > 0.5);
            }
        }
    }
    (n, bad)
}

/// The `ATXT`/`VTXT` layers are read in the right quadrant and orientation:
/// the four quadrants of a cell, and neighbouring cells, paint the same
/// texture weights on the vertices they share far more often than any
/// swapped, flipped or turned reading would. The seams that remain are in
/// the data (most next to a quadrant full at five or six layers), not in
/// the reading. (Layer order is not tested: blending the layers by sum
/// instead of over one another agrees about as well.)
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn tamriel_layers_agree_across_quadrant_borders() {
    let world = World::open(data_dir(), &MASTERS).expect("world");
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");

    // Raw records: layers per quadrant and their numbers.
    let mut per_quad: BTreeMap<usize, usize> = BTreeMap::new();
    let (mut max_layer, mut duplicates, mut no_base, mut records) = (0u16, 0, 0, 0);
    for id in world.ids_with_signature(*b"LAND") {
        let rec = world.record(id).expect("record").expect("read");
        let body = RecordBody::new(&rec).expect("body");
        let Ok(land) = Land::decode(&body, false) else {
            continue;
        };
        records += 1;
        let mut layers: [Vec<u16>; 4] = Default::default();
        let mut base = [false; 4];
        for l in &land.layers {
            match l {
                LandLayer::Base { quadrant, .. } => {
                    if let Some(b) = base.get_mut(usize::from(*quadrant)) {
                        *b = true;
                    }
                }
                LandLayer::Alpha {
                    quadrant, layer, ..
                } => {
                    layers[usize::from(*quadrant)].push(*layer);
                    max_layer = max_layer.max(*layer);
                }
            }
        }
        for q in 0..4 {
            *per_quad.entry(layers[q].len()).or_default() += 1;
            let mut l = layers[q].clone();
            l.sort_unstable();
            l.dedup();
            duplicates += usize::from(l.len() != layers[q].len());
            no_base += usize::from(!base[q] && !land.layers.is_empty());
        }
    }
    println!("{records} LAND records; alpha layers per quadrant: {per_quad:?}");
    println!(
        "highest layer number {max_layer}, quadrants with a repeated layer {duplicates}, without BTXT {no_base}"
    );
    assert!(records > 50_000);
    // The renderer blends eight textures a cell (`MAX_TEXTURES`): a base
    // and up to seven layers.
    assert!(max_layer < 7, "layer {max_layer}");
    assert_eq!(duplicates, 0);

    let mut grids = Vec::new();
    let mut lands = Vec::new();
    for (x, y) in world.exterior_grids(tam).collect::<Vec<_>>() {
        if let Some(l) = world.exterior_land(tam, x, y).expect("land") {
            grids.push((x, y));
            lands.push(l);
        }
    }
    // A quadrant without BTXT shows the default landscape texture.
    assert!(
        lands
            .iter()
            .flat_map(|l| &l.quadrants)
            .filter(|q| q.base.ltex.is_none())
            .all(|q| q.base.diffuse == "textures/landscape/dirt02.dds")
    );

    let ident: fn(usize) -> usize = |p| p;
    let (n, current) = inner_seams(&lands, [0, 1, 2, 3], ident);
    println!(
        "{} Tamriel landscapes: {current} of {n} shared vertices differ",
        lands.len()
    );
    assert!(current * 100 < n, "{current} of {n}");
    for (name, quads, remap) in [
        ("SE and NW swapped", [0, 2, 1, 3], ident),
        // (Transposing each quadrant is the same, for inner seams, as
        // swapping SE and NW: it is a whole-cell transpose with that swap.)
        (
            "each quadrant rotated",
            [0, 1, 2, 3],
            (|p| (p % 17) * 17 + 16 - p / 17) as fn(usize) -> usize,
        ),
        ("rows flipped", [0, 1, 2, 3], |p| {
            (16 - p / 17) * 17 + p % 17
        }),
        ("columns flipped", [0, 1, 2, 3], |p| {
            (p / 17) * 17 + 16 - p % 17
        }),
    ] {
        let (_, bad) = inner_seams(&lands, quads, remap);
        println!("  {name}: {bad} differ");
        assert!(bad > current * 10, "{name}: {bad}");
    }

    // A whole cell's layers turned or flipped against its heights leaves
    // the seams inside it as they are; the borders between cells show it.
    let at: HashMap<(i32, i32), &Landscape> = grids.iter().copied().zip(&lands).collect();
    type Turn = fn(usize, usize) -> (usize, usize);
    let (n, current) = outer_seams(&at, |r, c| (r, c));
    println!("between cells: {current} of {n} shared vertices differ");
    assert!(current * 50 < n, "{current} of {n}");
    let turns: [(&str, Turn); 4] = [
        ("cells flipped north-south", |r, c| (32 - r, c)),
        ("cells flipped east-west", |r, c| (r, 32 - c)),
        ("cells transposed", |r, c| (c, r)),
        ("cells rotated", |r, c| (c, 32 - r)),
    ];
    for (name, turn) in turns {
        let (_, bad) = outer_seams(&at, turn);
        println!("  {name}: {bad} differ");
        assert!(bad > current * 5, "{name}: {bad}");
    }
}

/// Texture weights at vertex `(r, c)` (0..=32, row 0 south) of a whole
/// cell whose layers are read through `turn`.
fn cell_weights(
    land: &Landscape,
    r: usize,
    c: usize,
    turn: fn(usize, usize) -> (usize, usize),
) -> HashMap<&str, f32> {
    let (r, c) = turn(r, c);
    let q = usize::from(r >= 16) * 2 + usize::from(c >= 16);
    let (qr, qc) = (r - 16 * (q / 2), c - 16 * (q % 2));
    weights_at(land, q, qr * 17 + qc)
}

/// Vertices shared by neighbouring cells, and how many look clearly
/// different (> 0.5) from either side, every cell's layers read through
/// `turn`.
fn outer_seams(
    at: &HashMap<(i32, i32), &Landscape>,
    turn: fn(usize, usize) -> (usize, usize),
) -> (usize, usize) {
    let (mut n, mut bad) = (0, 0);
    for (&(x, y), land) in at {
        for i in 0..=32 {
            if let Some(east) = at.get(&(x + 1, y)) {
                n += 1;
                let d = distance(
                    &cell_weights(land, i, 32, turn),
                    &cell_weights(east, i, 0, turn),
                );
                bad += usize::from(d > 0.5);
            }
            if let Some(north) = at.get(&(x, y + 1)) {
                n += 1;
                let d = distance(
                    &cell_weights(land, 32, i, turn),
                    &cell_weights(north, 0, i, turn),
                );
                bad += usize::from(d > 0.5);
            }
        }
    }
    (n, bad)
}

fn hidden(land: &Landscape) -> [bool; 4] {
    std::array::from_fn(|q| land.quadrants[q].hidden)
}

/// Issue #148: Whiterun's city cells hide the land their ground meshes
/// (`wrterrain`) replace, through the `XCLC` land flags. The Plains
/// District cell with the Drunken Huntsman has no LAND of its own: it
/// shows Tamriel's, which rises hundreds of units above the street there
/// (the dark slab behind the wall), and hides all four quadrants of it.
/// Other city cells hide part of their own land; the cell under
/// Dragonsreach hides none (the castle's foundations stand over Tamriel's
/// land, as in the original). Tamriel itself hides nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_hides_the_land_under_its_city() {
    let world = World::open(data_dir(), &MASTERS).expect("world");
    let wr = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");
    let land = |ws, x, y| world.exterior_land(ws, x, y).expect("land");

    // Plains District 03: Tamriel's land, all of it hidden.
    let plains = land(wr, 5, -2).expect("(5, -2) shows land");
    let parent = land(tam, 5, -2).expect("Tamriel (5, -2)");
    assert_eq!(plains.id, parent.id, "inherited from Tamriel");
    assert_eq!(hidden(&plains), [true; 4]);
    assert_eq!(hidden(&parent), [false; 4], "hidden by the city cell only");
    // The street by the Drunken Huntsman is at about z -3520; the hidden
    // land rises far above it.
    let top = plains
        .heights
        .as_ref()
        .expect("heights")
        .iter()
        .copied()
        .fold(f32::MIN, f32::max);
    println!("Tamriel's land under the Plains District reaches z {top}");
    assert!(top > -3200.0, "{top}");

    // Plains District 01: its own land, the two northern quadrants hidden
    // (where the Drunken Huntsman's and Breezehome's bases stand).
    let own = land(wr, 5, -3).expect("(5, -3)");
    assert_ne!(Some(own.id), land(tam, 5, -3).map(|l| l.id));
    assert_eq!(hidden(&own), [false, false, true, true]);
    // The Skyforge cell hides its western half; Plains District 02 its
    // north-west quadrant.
    assert_eq!(
        hidden(&land(wr, 7, -1).expect("(7, -1)")),
        [true, false, true, false]
    );
    assert_eq!(
        hidden(&land(wr, 6, -3).expect("(6, -3)")),
        [false, false, true, false]
    );
    // Under Dragonsreach: Tamriel's land, nothing hidden.
    let castle = land(wr, 6, 0).expect("(6, 0)");
    assert_eq!(Some(castle.id), land(tam, 6, 0).map(|l| l.id));
    assert_eq!(hidden(&castle), [false; 4]);

    let mut census = Vec::new();
    for (x, y) in world.exterior_grids(wr).collect::<Vec<_>>() {
        if let Some(l) = land(wr, x, y)
            && l.quadrants.iter().any(|q| q.hidden)
        {
            census.push(((x, y), hidden(&l)));
        }
    }
    census.sort();
    println!("WhiterunWorld cells hiding land: {census:?}");
    assert_eq!(census.len(), 7);
    let tamriel_hides = world
        .exterior_grids(tam)
        .collect::<Vec<_>>()
        .into_iter()
        .filter_map(|(x, y)| land(tam, x, y))
        .filter(|l| l.quadrants.iter().any(|q| q.hidden))
        .count();
    assert_eq!(tamriel_hides, 0);
}
