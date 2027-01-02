//! Synthetic LAND / LTEX / WRLD fixtures (a child of `tests`, which owns
//! the record builders).

use super::*;
use crate::land::*;

/// VHGT payload: anchor, 1089 deltas, 3 padding bytes.
fn vhgt(offset: f32, deltas: &[i8; LAND_POINTS]) -> Vec<u8> {
    let mut v = offset.to_le_bytes().to_vec();
    v.extend(deltas.iter().map(|&d| d as u8));
    v.extend([0xAA, 0xBB, 0xCC]);
    v
}

#[test]
fn vhgt_accumulates_columns_then_rows_and_scales_by_eight() {
    let mut d = [0i8; LAND_POINTS];
    // Column 0 of row 1 raises row 1 and every row north of it by 2 steps.
    d[LAND_GRID] = 2;
    // Row 0: +1 at col 1 lifts cols 1.. of row 0 only.
    d[1] = 1;
    // Row 2: -3 at col 10 lowers cols 10.. of row 2 only.
    d[2 * LAND_GRID + 10] = -3;
    let rec_bytes = rec(b"LAND", 0x10, &[sub(b"VHGT", &vhgt(5.0, &d))]);
    let b = body(&rec_bytes);
    let land = Land::decode(b, false).unwrap();
    let h = land.heights.unwrap().heights();
    let at = |r: usize, c: usize| h[r * LAND_GRID + c];
    assert_eq!(at(0, 0), 40.0); // anchor * 8
    assert_eq!(at(0, 1), 48.0);
    assert_eq!(at(0, 32), 48.0);
    assert_eq!(at(1, 0), 56.0); // row start follows the row to the south
    assert_eq!(at(1, 32), 56.0); // row 0's +1 does not carry north
    assert_eq!(at(2, 9), 56.0);
    assert_eq!(at(2, 10), 32.0);
    assert_eq!(at(32, 32), 56.0);
    assert_eq!(land.subrecords_raw(), b.data());
}

#[test]
fn vhgt_deltas_are_signed() {
    let mut d = [0i8; LAND_POINTS];
    for r in 0..LAND_GRID {
        d[r * LAND_GRID] = -128;
        d[r * LAND_GRID + 1] = 127;
    }
    let bytes = rec(b"LAND", 1, &[sub(b"VHGT", &vhgt(0.0, &d))]);
    let h = Land::decode(body(&bytes), false)
        .unwrap()
        .heights
        .unwrap()
        .heights();
    assert_eq!(h[0], -1024.0);
    assert_eq!(h[1], -8.0);
    assert_eq!(h[32 * LAND_GRID], -1024.0 * 33.0);
}

#[test]
fn land_layers_normals_and_colours() {
    let mut vnml = vec![0u8; LAND_POINTS * 3];
    vnml[0..3].copy_from_slice(&[0, 0x81, 127]); // (0, -127, 127)
    let mut vclr = vec![255u8; LAND_POINTS * 3];
    vclr[3..6].copy_from_slice(&[1, 2, 3]);
    let mut btxt = 0x0000_0C16u32.to_le_bytes().to_vec();
    btxt.extend([2, 0, 0, 0]);
    let mut atxt = 0x0000_0D00u32.to_le_bytes().to_vec();
    atxt.extend([3, 0x7F]);
    atxt.extend(4u16.to_le_bytes());
    let mut vtxt = Vec::new();
    for (pos, op) in [(0u16, 1.0f32), (288, 0.25)] {
        vtxt.extend(pos.to_le_bytes());
        vtxt.extend([9, 8]);
        vtxt.extend(op.to_le_bytes());
    }
    let bytes = rec(
        b"LAND",
        2,
        &[
            sub(b"DATA", &0x1Fu32.to_le_bytes()),
            sub(b"VNML", &vnml),
            sub(b"VCLR", &vclr),
            sub(b"BTXT", &btxt),
            sub(b"ATXT", &atxt),
            sub(b"VTXT", &vtxt),
        ],
    );
    let b = body(&bytes);
    let land = Land::decode(b, false).unwrap();
    assert_eq!(land.flags, Some(0x1F));
    assert_eq!(land.normal(0), Some([0, -127, 127]));
    assert_eq!(land.color(1), Some([1, 2, 3]));
    assert_eq!(
        land.layers[0],
        LandLayer::Base {
            texture: FormRef(0xC16),
            quadrant: 2,
            unknown: [0; 3]
        }
    );
    let LandLayer::Alpha {
        texture,
        quadrant,
        unknown,
        layer,
        points,
    } = &land.layers[1]
    else {
        panic!("expected a layer");
    };
    assert_eq!(
        (*texture, *quadrant, *unknown, *layer),
        (FormRef(0xD00), 3, 0x7F, 4)
    );
    assert_eq!(points.len(), 2);
    assert_eq!(points[1].position, 288);
    assert_eq!(points[1].unknown, [9, 8]);
    assert_eq!(points[1].opacity, 0.25);
    let t = decode(b, false).unwrap().expect("LAND is supported");
    assert_eq!(t.subrecords_raw(), b.data());
}

#[test]
fn vtxt_without_atxt_and_bad_sizes_are_errors() {
    let bad = rec(b"LAND", 3, &[sub(b"VTXT", &[0u8; 8])]);
    assert!(Land::decode(body(&bad), false).is_err());
    let bad = rec(b"LAND", 3, &[sub(b"VHGT", &[0u8; 100])]);
    assert!(Land::decode(body(&bad), false).is_err());
    let bad = rec(b"LAND", 3, &[sub(b"VNML", &[0u8; 30])]);
    assert!(Land::decode(body(&bad), false).is_err());
}

#[test]
fn ltex_fields() {
    let bytes = rec(
        b"LTEX",
        0x0D00,
        &[
            sub(b"EDID", &zs("LGrass01")),
            sub(b"TNAM", &0x1234u32.to_le_bytes()),
            sub(b"MNAM", &0x5678u32.to_le_bytes()),
            sub(b"HNAM", &[30, 40]),
            sub(b"SNAM", &[30]),
            sub(b"GNAM", &0x11u32.to_le_bytes()),
            sub(b"GNAM", &0x12u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let l = Ltex::decode(b, false).unwrap();
    assert_eq!(l.edid, "LGrass01");
    assert_eq!(l.texture_set, Some(FormRef(0x1234)));
    assert_eq!(l.material, Some(FormRef(0x5678)));
    assert_eq!(l.havok, Some([30, 40]));
    assert_eq!(l.specular_exponent, Some(30));
    assert_eq!(l.grasses, [FormRef(0x11), FormRef(0x12)]);
    assert_eq!(l.subrecords_raw(), b.data());
}

#[test]
fn wrld_fields() {
    let pair = |a: f32, b: f32| [a.to_le_bytes(), b.to_le_bytes()].concat();
    let bytes = rec(
        b"WRLD",
        0x3C,
        &[
            sub(b"EDID", &zs("Tamriel")),
            sub(b"WNAM", &0x99u32.to_le_bytes()),
            sub(b"PNAM", &3u16.to_le_bytes()),
            sub(b"DATA", &[0x10]),
            sub(b"NAM0", &pair(-233472.0, -167936.0)),
            sub(b"NAM9", &pair(229376.0, 192512.0)),
            sub(b"DNAM", &pair(-27000.0, -14000.0)),
            sub(b"NAM2", &0x18u32.to_le_bytes()),
            sub(b"ZNAM", &0x77u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let w = Wrld::decode(b, false).unwrap();
    assert_eq!(w.edid, "Tamriel");
    assert_eq!(w.parent, Some(FormRef(0x99)));
    assert_eq!(w.parent_flags, Some(3));
    assert_eq!(w.flags, Some(WRLD_NO_LANDSCAPE));
    assert_eq!(w.bounds_min, Some([-233472.0, -167936.0]));
    assert_eq!(w.bounds_max, Some([229376.0, 192512.0]));
    assert_eq!(w.land_data, Some([-27000.0, -14000.0]));
    assert_eq!(w.water, Some(FormRef(0x18)));
    assert_eq!(w.music, Some(FormRef(0x77)));
    assert!(w.unknown.is_empty());
    assert_eq!(w.subrecords_raw(), b.data());
}

/// Tamriel's `MNAM`; a shorter one has no camera.
#[test]
fn wrld_map_data() {
    let mut map = [0u32, 0].map(u32::to_le_bytes).concat();
    for cell in [-30i16, 15, 40, -40] {
        map.extend(cell.to_le_bytes());
    }
    for v in [50_000.0f32, 80_000.0, 50.0] {
        map.extend(v.to_le_bytes());
    }
    for (len, has) in [(28, true), (16, false)] {
        let bytes = rec(b"WRLD", 0x3C, &[sub(b"MNAM", &map[..len])]);
        let data = Wrld::decode(body(&bytes), false).unwrap().map_data;
        let want = has.then_some(WorldMapData {
            north_west: [-30, 15],
            south_east: [40, -40],
            heights: [50_000.0, 80_000.0],
            pitch: 50.0,
        });
        assert_eq!(data, want);
    }
}
