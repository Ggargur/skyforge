//! Placement over synthetic landscapes.

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_records::grass::{GRASS_FIT_TO_SLOPE, GRASS_UNIFORM_SCALING};

use super::*;
use crate::exterior::{LandTexture, Quadrant};
use crate::testutil::{gid, world_of};

const TEX_A: GlobalFormId = GlobalFormId(0x10);
const TEX_B: GlobalFormId = GlobalFormId(0x11);

fn tex(id: GlobalFormId) -> LandTexture {
    LandTexture {
        ltex: Some(id),
        diffuse: "textures/t.dds".into(),
        normal: None,
    }
}

/// A landscape of constant slope `dz` per unit of X, textured with `TEX_A`.
fn land(dz: f32) -> Landscape {
    let heights = (0..LAND_GRID * LAND_GRID)
        .map(|i| (i % LAND_GRID) as f32 * VERTEX_SPACING * dz)
        .collect();
    let quad = Quadrant {
        base: tex(TEX_A),
        layers: Vec::new(),
        hidden: false,
    };
    Landscape {
        id: GlobalFormId(1),
        heights: Some(heights),
        normals: None,
        colors: None,
        quadrants: [quad.clone(), quad.clone(), quad.clone(), quad],
    }
}

fn data(density: u8) -> GrassData {
    GrassData {
        density,
        max_slope: 90,
        ..GrassData::default()
    }
}

fn grass(id: u64, data: GrassData) -> GrassType {
    GrassType {
        id: GlobalFormId(id),
        edid: format!("G{id}"),
        model: format!("meshes/g{id}.nif"),
        data,
    }
}

/// Places with `TEX_A` scattering `a` and `TEX_B` scattering `b`.
fn place(land: &Landscape, water: Option<f32>, a: &[GrassType], b: &[GrassType]) -> GrassCell {
    place_grass(
        land,
        (2, -3),
        water,
        &GrassSettings::default(),
        |t| {
            if t == TEX_A { a.to_vec() } else { b.to_vec() }
        },
        |id| id.0,
    )
}

#[test]
fn full_density_fills_the_grid_inside_the_cell() {
    let g = grass(100, data(100));
    let cell = place(&land(0.0), None, std::slice::from_ref(&g), &[]);
    let n = (CELL_SIZE / DEFAULT_MIN_GRASS_SIZE).floor() as usize;
    assert_eq!(cell.instances.len(), n * n);
    assert_eq!(cell.types, vec![g]);
    for i in &cell.instances {
        assert!((2.0 * CELL_SIZE..=3.0 * CELL_SIZE).contains(&i.position[0]));
        assert!((-3.0 * CELL_SIZE..=-2.0 * CELL_SIZE).contains(&i.position[1]));
        assert_eq!(i.position[2], 0.0);
        assert_eq!(
            (i.up, i.scale, i.color),
            ([0.0, 0.0, 1.0], [1.0; 3], [1.0; 3])
        );
    }
}

/// A quadrant the cell hides grows nothing (#148).
#[test]
fn hidden_quadrants_grow_no_grass() {
    let g = grass(100, data(100));
    let mut l = land(0.0);
    l.hide([false, true, true, false]);
    let cell = place(&l, None, std::slice::from_ref(&g), &[]);
    let n = (CELL_SIZE / DEFAULT_MIN_GRASS_SIZE).floor() as usize;
    assert_eq!(cell.instances.len(), n * n / 2);
    let (x0, y0) = (2.0 * CELL_SIZE, -3.0 * CELL_SIZE);
    for i in &cell.instances {
        let east = i.position[0] - x0 >= CELL_SIZE / 2.0;
        let north = i.position[1] - y0 >= CELL_SIZE / 2.0;
        assert_eq!(east, north, "{:?} is in a hidden quadrant", i.position);
    }
}

#[test]
fn placement_is_deterministic_and_differs_between_cells() {
    let g = [grass(100, data(40))];
    let l = land(0.0);
    let a = place(&l, None, &g, &[]);
    assert_eq!(a, place(&l, None, &g, &[]));
    let other = place_grass(
        &l,
        (2, -2),
        None,
        &GrassSettings::default(),
        |_| g.to_vec(),
        |id| id.0,
    );
    let offsets = |c: &GrassCell, y: f32| -> Vec<[f32; 2]> {
        c.instances
            .iter()
            .take(50)
            .map(|i| [i.position[0], i.position[1] - y * CELL_SIZE])
            .collect()
    };
    assert_ne!(offsets(&a, -3.0), offsets(&other, -2.0));
}

#[test]
fn density_is_the_share_of_candidates_kept() {
    let n = (CELL_SIZE / DEFAULT_MIN_GRASS_SIZE).floor().powi(2);
    for density in [10u8, 50, 79] {
        let cell = place(&land(0.0), None, &[grass(100, data(density))], &[]);
        let share = cell.instances.len() as f32 / n;
        assert!(
            (share - f32::from(density) / 100.0).abs() < 0.02,
            "{density}: {share}"
        );
    }
    assert!(
        place(&land(0.0), None, &[grass(100, data(0))], &[])
            .instances
            .is_empty()
    );
}

#[test]
fn a_layer_takes_the_ground_from_the_base_by_its_opacity() {
    let mut l = land(0.0);
    // The south-west quadrant is covered by TEX_B on its west half.
    let opacity = (0..QUAD_GRID * QUAD_GRID)
        .map(|i| if i % QUAD_GRID < 8 { 1.0 } else { 0.0 })
        .collect();
    l.quadrants[0].layers.push(TextureLayer {
        texture: tex(TEX_B),
        layer: 0,
        opacity,
    });
    let cell = place(&l, None, &[grass(100, data(100))], &[grass(200, data(100))]);
    let b = cell.types.iter().position(|t| t.id.0 == 200).expect("b") as u16;
    let x0 = 2.0 * CELL_SIZE;
    let y0 = -3.0 * CELL_SIZE;
    let (mut b_count, mut a_west) = (0, 0);
    for i in &cell.instances {
        let (x, y) = (i.position[0] - x0, i.position[1] - y0);
        if i.grass == b {
            b_count += 1;
            assert!(
                x < 8.0 * VERTEX_SPACING + 1.0 && y < CELL_SIZE / 2.0,
                "{x} {y}"
            );
        } else if x < 6.5 * VERTEX_SPACING && y < CELL_SIZE / 2.0 {
            a_west += 1;
        }
    }
    assert!(b_count > 1000, "{b_count}");
    assert_eq!(a_west, 0, "the base has no weight under an opaque layer");
}

#[test]
fn slope_limits_drop_grass() {
    // 45 degrees.
    let steep = land(1.0);
    let ok = GrassData {
        max_slope: 50,
        ..data(100)
    };
    let too_steep = GrassData {
        max_slope: 40,
        ..data(100)
    };
    let too_flat = GrassData {
        min_slope: 50,
        max_slope: 90,
        ..data(100)
    };
    assert!(
        !place(&steep, None, &[grass(1, ok)], &[])
            .instances
            .is_empty()
    );
    assert!(
        place(&steep, None, &[grass(1, too_steep)], &[])
            .instances
            .is_empty()
    );
    assert!(
        place(&steep, None, &[grass(1, too_flat)], &[])
            .instances
            .is_empty()
    );
    let (_, n) = ground(steep.heights.as_deref().expect("heights"), 2000.0, 2000.0);
    assert!((slope_degrees(n) - 45.0).abs() < 0.01);
}

#[test]
fn grass_follows_the_ground_height_and_slope() {
    let l = land(0.5);
    let fit = GrassData {
        flags: GRASS_FIT_TO_SLOPE | GRASS_UNIFORM_SCALING,
        height_range: 0.3,
        color_range: 0.2,
        position_range: 30.0,
        ..data(100)
    };
    let cell = place(&l, None, &[grass(1, fit)], &[]);
    let mut scales = (f32::MAX, f32::MIN);
    for i in &cell.instances {
        let x = i.position[0] - 2.0 * CELL_SIZE;
        assert!((i.position[2] - x * 0.5).abs() < 0.01, "on the ground");
        assert!(i.up[0] < -0.4 && i.up[2] > 0.8, "leans with the slope");
        assert!(i.scale[0] == i.scale[2], "uniform scaling");
        assert!((0.7..=1.3).contains(&i.scale[2]));
        assert!(i.color.iter().all(|c| (0.8..=1.0).contains(c)));
        scales = (scales.0.min(i.scale[2]), scales.1.max(i.scale[2]));
    }
    assert!(scales.0 < 0.75 && scales.1 > 1.25, "{scales:?}");
    // Without the flags only the height varies and it stands upright.
    let plain = GrassData { flags: 0, ..fit };
    let cell = place(&l, None, &[grass(1, plain)], &[]);
    assert!(
        cell.instances
            .iter()
            .all(|i| i.up == [0.0, 0.0, 1.0] && i.scale[0] == 1.0 && i.scale[1] == 1.0)
    );
}

#[test]
fn water_rules() {
    let at = |water_type: u32, units: u16| GrassData {
        water_type,
        units_from_water: units,
        ..data(100)
    };
    // "Above at least" 100 units.
    assert!(water_ok(&at(0, 100), 150.0, Some(0.0)));
    assert!(!water_ok(&at(0, 100), 50.0, Some(0.0)));
    // "Below at least" 105 units: kelp.
    assert!(water_ok(&at(2, 105), -200.0, Some(0.0)));
    assert!(!water_ok(&at(2, 105), -50.0, Some(0.0)));
    assert!(!water_ok(&at(2, 105), 50.0, Some(0.0)));
    assert!(!water_ok(&at(2, 105), 50.0, None), "no water, no kelp");
    // The default rule (above at least 0) keeps dry land only.
    assert!(water_ok(&at(0, 0), 10.0, Some(0.0)));
    assert!(!water_ok(&at(0, 0), -10.0, Some(0.0)));
    assert!(water_ok(&at(0, 0), -10.0, None));
    // On a slope crossing the water plane, kelp grows only under it.
    let l = land(0.5);
    let cell = place(&l, Some(1000.0), &[grass(1, at(2, 105))], &[]);
    assert!(!cell.instances.is_empty());
    assert!(cell.instances.iter().all(|i| i.position[2] <= 895.0));
}

#[test]
fn vertex_colours_tint_the_grass() {
    let mut l = land(0.0);
    l.colors = Some(vec![[255, 128, 0]; LAND_GRID * LAND_GRID]);
    let cell = place(&l, None, &[grass(1, data(100))], &[]);
    let c = cell.instances[0].color;
    assert!(c[0] == 1.0 && (c[1] - 128.0 / 255.0).abs() < 1e-5 && c[2] == 0.0);
}

#[test]
fn a_texture_scatters_only_its_first_grasses() {
    let g: Vec<GrassType> = (1u64..=4).map(|i| grass(i, data(100))).collect();
    let cell = place(&land(0.0), None, &g, &[]);
    assert_eq!(cell.types.len(), DEFAULT_MAX_GRASS_TYPES);
    assert_eq!(cell.types[1].id.0, 2);
}

#[test]
fn nothing_grows_without_heights_or_grass() {
    let mut l = land(0.0);
    assert!(place(&l, None, &[], &[]).instances.is_empty());
    l.heights = None;
    assert!(
        place(&l, None, &[grass(1, data(100))], &[])
            .instances
            .is_empty()
    );
}

fn gras_data(density: u8) -> Vec<u8> {
    let mut d = vec![density, 0, 40, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for f in [16.0f32, 0.3, 0.2, 7.5] {
        d.extend(f.to_le_bytes());
    }
    d.extend([6, 0, 0, 0]);
    d
}

#[test]
fn the_world_resolves_the_grasses_of_a_land_texture() {
    let gras = |id: u32, name: &str, model: Option<&str>| {
        let mut body = sub(b"EDID", &zstr(name));
        if let Some(m) = model {
            body.extend(sub(b"MODL", &zstr(m)));
        }
        body.extend(sub(b"DATA", &gras_data(60)));
        record(b"GRAS", 0, id, &body)
    };
    let mut grasses = gras(0x800, "Field", Some("Landscape\\Grass\\Field01.nif"));
    grasses.extend(gras(0x801, "NoModel", None));
    let mut ltex = sub(b"EDID", &zstr("LField"));
    for g in [0x800u32, 0x801, 0x8FF, 0x800] {
        ltex.extend(sub(b"GNAM", &g.to_le_bytes()));
    }
    let mut f = tes4(1, 3, &[], None);
    f.extend(group(*b"GRAS", 0, &grasses));
    f.extend(group(*b"LTEX", 0, &record(b"LTEX", 0, 0x810, &ltex)));
    let world = world_of(vec![("Test.esm", f)]).expect("world");
    let got = world.land_grasses(gid(0x810));
    assert_eq!(
        got.len(),
        2,
        "the grass without a model and the missing one are skipped"
    );
    assert_eq!(got[0].id, gid(0x800));
    assert_eq!(got[0].edid, "Field");
    assert_eq!(got[0].model, "meshes/landscape/grass/field01.nif");
    assert_eq!(got[0].data.density, 60);
    assert!(got[0].data.fit_to_slope());
    assert!(world.land_grasses(gid(0x800)).is_empty(), "not an LTEX");
    assert!(world.grass_type(gid(0x810)).is_none());
    let cell = world.cell_grass(
        &Landscape {
            quadrants: {
                let q = Quadrant {
                    base: tex(gid(0x810)),
                    layers: Vec::new(),
                    hidden: false,
                };
                [q.clone(), q.clone(), q.clone(), q]
            },
            ..land(0.0)
        },
        (0, 0),
        None,
        &GrassSettings::default(),
    );
    assert_eq!(
        cell.types.len(),
        1,
        "the same grass listed twice is one type"
    );
    assert!(cell.instances.len() > 10_000);
}

#[test]
fn two_textures_scattering_one_grass_draw_apart() {
    let mut l = land(0.0);
    // Half TEX_B over TEX_A in every quadrant; both scatter the same grass.
    for q in &mut l.quadrants {
        q.layers.push(TextureLayer {
            texture: tex(TEX_B),
            layer: 0,
            opacity: vec![0.5; QUAD_GRID * QUAD_GRID],
        });
    }
    let g = [grass(100, data(100))];
    let cell = place(&l, None, &g, &g);
    // Each texture keeps half of its candidates, independently: about a
    // whole grid in all, not the half one shared draw would give.
    let n = (CELL_SIZE / DEFAULT_MIN_GRASS_SIZE).floor() as usize;
    let total = (n * n) as f32;
    let share = cell.instances.len() as f32 / total;
    assert!((share - 1.0).abs() < 0.05, "{share}");
    // And a point both keep holds two different instances.
    let mut seen = std::collections::HashSet::new();
    for i in &cell.instances {
        let key = (i.position.map(f32::to_bits), i.yaw.to_bits());
        assert!(seen.insert(key), "two instances on one spot: {i:?}");
    }
}

#[test]
fn jitter_past_the_cell_is_dropped_not_piled_on_the_border() {
    let mut d = data(100);
    d.position_range = 64.0;
    let cell = place(&land(0.0), None, &[grass(100, d)], &[]);
    let n = (CELL_SIZE / DEFAULT_MIN_GRASS_SIZE).floor() as usize;
    assert!(cell.instances.len() < n * n, "some left the cell");
    assert!(cell.instances.len() > n * n * 9 / 10);
    let (x0, y0) = (2.0 * CELL_SIZE, -3.0 * CELL_SIZE);
    for i in &cell.instances {
        let (x, y) = (i.position[0] - x0, i.position[1] - y0);
        assert!((0.0..=CELL_SIZE).contains(&x) && (0.0..=CELL_SIZE).contains(&y));
    }
    let on_border = cell
        .instances
        .iter()
        .filter(|i| {
            let (x, y) = (i.position[0] - x0, i.position[1] - y0);
            x == 0.0 || y == 0.0 || x == CELL_SIZE || y == CELL_SIZE
        })
        .count();
    assert!(
        on_border <= 1,
        "{on_border} instances exactly on the border"
    );
}

#[test]
fn placement_keys_do_not_depend_on_the_load_order() {
    let plugin = |masters: u32| {
        let mut f = tes4(masters, 3, &[], None);
        f.extend(group(
            *b"GRAS",
            0,
            &record(b"GRAS", 0, 0x800, &sub(b"EDID", &zstr("G"))),
        ));
        f
    };
    let alone = world_of(vec![("Grass.esm", plugin(1))]).expect("world");
    let second = world_of(vec![("Other.esm", plugin(1)), ("Grass.esm", plugin(1))]).expect("world");
    let a = alone.stable_key(GlobalFormId::new(0, 0x800));
    let b = second.stable_key(GlobalFormId::new(1, 0x800));
    assert_eq!(a, b, "the same form after its plugin moved");
    assert_ne!(a, second.stable_key(GlobalFormId::new(0, 0x800)));
    assert_ne!(a, alone.stable_key(GlobalFormId::new(0, 0x801)));
}

#[test]
fn a_worldspace_can_say_no_grass() {
    let wrld = |id: u32, name: &str, flags: Option<u8>| {
        let mut body = sub(b"EDID", &zstr(name));
        if let Some(f) = flags {
            body.extend(sub(b"DATA", &[f]));
        }
        record(b"WRLD", 0, id, &body)
    };
    let mut worlds = wrld(0x900, "City", Some(0x81));
    worlds.extend(wrld(0x901, "Wild", Some(0x01)));
    worlds.extend(wrld(0x902, "Bare", None));
    let mut f = tes4(1, 3, &[], None);
    f.extend(group(*b"WRLD", 0, &worlds));
    let world = world_of(vec![("Test.esm", f)]).expect("world");
    assert!(world.worldspace_no_grass(gid(0x900)));
    assert!(!world.worldspace_no_grass(gid(0x901)));
    assert!(!world.worldspace_no_grass(gid(0x902)));
    assert!(!world.worldspace_no_grass(gid(0x999)), "no such record");
}
