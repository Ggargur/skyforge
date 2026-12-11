//! Real-data census of the lit materials around Whiterun (#17): how many
//! shapes (and placed shapes) use each `BSLightingShaderProperty` type,
//! which of them reflect a cube map or follow a height map, and that every
//! cube map and height map they name resolves to the right kind of
//! texture. Also lists what the Creation Club plugins of `Skyrim.ccc` add
//! or change in the same cells (#168).
//!
//! The cells are the ones `textures_real` checks: the Tamriel cells around
//! the city, every WhiterunWorld cell, the Bannered Mare and the interiors
//! their load doors lead to. Needs the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test materials_real -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sky_dds::Dds;
use sky_game::adapt::CellRef;
use sky_game::exterior::{load_cell_with_refs, open_worldspace};
use sky_game::setup::assemble_interior;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_render::material::{Parallax, Shading, slsf1};
use sky_render::{ModelLoader, ModelOptions};
use sky_world::{CellSpace, World, grid_of};

/// Tamriel cells around Whiterun, as `textures_real` loads them.
const TAMRIEL: (std::ops::RangeInclusive<i32>, std::ops::RangeInclusive<i32>) = (1..=10, -8..=2);

/// `BSLightingShaderType` names, from nif.xml.
const TYPES: [&str; 21] = [
    "Default",
    "EnvironmentMap",
    "GlowShader",
    "Parallax",
    "FaceTint",
    "SkinTint",
    "HairTint",
    "ParallaxOcc",
    "MultitextureLandscape",
    "LODLandscape",
    "Snow",
    "MultiLayerParallax",
    "TreeAnim",
    "LODObjects",
    "SparkleSnow",
    "LODObjectsHD",
    "EyeEnvmap",
    "Cloud",
    "LODLandscapeNoise",
    "MultitextureLandscapeLODBlend",
    "FO4Dismemberment",
];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

fn exterior(
    world: &World<'_>,
    edid: &str,
    xs: std::ops::RangeInclusive<i32>,
    ys: std::ops::RangeInclusive<i32>,
    out: &mut Vec<(CellRef, String)>,
) {
    let ws = world.worldspace_id(edid).expect("worldspace");
    for x in xs {
        for y in ys.clone() {
            let cell = load_cell_with_refs(world, ws, x, y, true).expect("load cell");
            let space = format!("{edid} ({x},{y})");
            out.extend(cell.refs.into_iter().map(|r| (r, space.clone())));
        }
    }
}

/// Every reference of the census cells, with the space it is in.
fn placed(world: &World<'_>) -> Vec<(CellRef, String)> {
    let mut refs = Vec::new();
    exterior(world, "Tamriel", TAMRIEL.0, TAMRIEL.1, &mut refs);
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let ([x0, y0], [x1, y1]) = world
        .worldspace(ws)
        .expect("worldspace")
        .bounds
        .expect("WhiterunWorld bounds");
    let (lo, hi) = (grid_of(x0, y0), grid_of(x1, y1));
    exterior(
        world,
        "WhiterunWorld",
        lo.0.min(hi.0)..=lo.0.max(hi.0),
        lo.1.min(hi.1)..=lo.1.max(hi.1),
        &mut refs,
    );
    let mut interiors: BTreeSet<GlobalFormId> = refs
        .iter()
        .filter_map(|(r, _)| r.teleport)
        .filter_map(|t| world.reference_cell(t.door))
        .filter(|&c| world.cell_space(c) == Some(CellSpace::Interior))
        .collect();
    interiors.insert(world.interior_id("WhiterunBanneredMare").expect("the Mare"));
    for &cell in &interiors {
        let d = assemble_interior(world, cell, WaterOptions::default()).expect("interior");
        refs.extend(d.refs.into_iter().map(|r| (r, d.edid.clone())));
    }
    println!(
        "{} references in {} interiors and the exteriors",
        refs.len(),
        interiors.len()
    );
    refs
}

/// Shapes of one kind: unique (per model) and placed (per reference).
#[derive(Default, Debug, Clone, Copy)]
struct Count {
    shapes: usize,
    placed: usize,
}

impl Count {
    fn add(&mut self, uses: usize) {
        self.shapes += 1;
        self.placed += uses;
    }
}

/// What the Creation Club plugins add (new references) and change
/// (overridden vanilla references) in the census cells.
fn creation_club(world: &World<'_>, refs: &[(CellRef, String)]) {
    let plugins = world.load_order().plugins();
    let is_cc = |i: usize| {
        plugins
            .get(i)
            .is_some_and(|p| p.name.to_lowercase().starts_with("cc"))
    };
    let cc_loaded: Vec<&str> = plugins
        .iter()
        .map(|p| p.name.as_str())
        .filter(|n| n.to_lowercase().starts_with("cc"))
        .collect();
    println!("{} Creation Club plugins loaded", cc_loaded.len());
    let mut added: BTreeMap<&str, BTreeMap<String, usize>> = BTreeMap::new();
    let mut changed: BTreeMap<&str, BTreeMap<String, usize>> = BTreeMap::new();
    for (r, space) in refs {
        let origin = r.id.plugin_index() as usize;
        let winner = world
            .with_record(r.id, |info, _| info.plugin)
            .and_then(Result::ok);
        let base = r
            .base
            .and_then(|b| world.edid_of(b))
            .unwrap_or_else(|| "?".into());
        let what = format!("{base} in {space}");
        if is_cc(origin) {
            *added
                .entry(&plugins[origin].name)
                .or_default()
                .entry(what)
                .or_default() += 1;
        } else if let Some(w) = winner.filter(|&w| is_cc(w)) {
            *changed
                .entry(&plugins[w].name)
                .or_default()
                .entry(what)
                .or_default() += 1;
        }
    }
    for (label, map) in [("adds", &added), ("changes", &changed)] {
        for (plugin, things) in map {
            let n: usize = things.values().sum();
            println!("{plugin} {label} {n} references:");
            for (what, k) in things.iter().take(12) {
                println!("    {k} x {what}");
            }
            if things.len() > 12 {
                println!("    ... {} more kinds", things.len() - 12);
            }
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn census_of_lit_materials_around_whiterun() {
    let data = data_dir();
    let setup = open_worldspace(&data, None, None, "Tamriel", (5, -3)).expect("open");
    let world = &setup.world;
    let refs = placed(world);
    creation_club(world, &refs);

    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for (r, _) in &refs {
        if let Some(d) = &r.draw
            && d.actor.is_none()
        {
            *uses.entry(d.model.clone()).or_default() += 1;
        }
    }
    let loader = ModelLoader::new(std::sync::Arc::clone(&setup.vfs), ModelOptions::default());
    let mut by_type: BTreeMap<u32, Count> = BTreeMap::new();
    let mut env = Count::default();
    let mut scales: Vec<f32> = Vec::new();
    let uses_in_warmaidens: BTreeSet<String> = refs
        .iter()
        .filter(|(_, space)| space.contains("Warmaiden"))
        .filter_map(|(r, _)| r.draw.as_ref().map(|d| d.model.clone()))
        .collect();
    let mut env_masked = Count::default();
    let mut env_flag_only = Count::default();
    let mut env_type_without_flag = Count::default();
    let mut env_without_cube = Count::default();
    let mut parallax = Count::default();
    let mut occlusion = Count::default();
    let mut parallax_flag_only = Count::default();
    let mut cubes: BTreeMap<String, String> = BTreeMap::new();
    let mut heights: BTreeMap<String, String> = BTreeMap::new();
    let mut examples: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (model, &n) in &uses {
        if sky_world::is_primitive_model(model) {
            continue;
        }
        let Ok(m) = loader.load(model) else { continue };
        for s in m
            .shapes
            .iter()
            .filter(|s| s.material.shading == Shading::Lit)
        {
            let mat = &s.material;
            by_type.entry(mat.shader_type).or_default().add(n);
            let flag_env = mat.shader_flags[0] & slsf1::ENVIRONMENT_MAPPING != 0;
            let flag_parallax = mat.shader_flags[0] & slsf1::PARALLAX != 0;
            let env_type = matches!(mat.shader_type, 1 | 16);
            match mat.env_map() {
                Some((cube, mask)) => {
                    env.add(n);
                    scales.push(mat.envmap_scale);
                    if model.contains("warmaiden") || uses_in_warmaidens.contains(model) {
                        println!("  {model}: {cube} mask {mask:?} scale {}", mat.envmap_scale);
                    }
                    if mask.is_some() {
                        env_masked.add(n);
                    }
                    cubes
                        .entry(cube.to_owned())
                        .or_insert_with(|| model.clone());
                    examples.entry("envmap").or_default().insert(model.clone());
                }
                None if env_type => env_without_cube.add(n),
                None => {}
            }
            if env_type && !flag_env {
                env_type_without_flag.add(n);
            }
            if flag_env && !env_type {
                env_flag_only.add(n);
            }
            match mat.parallax() {
                Some(Parallax::Offset) => {
                    parallax.add(n);
                    examples
                        .entry("parallax")
                        .or_default()
                        .insert(model.clone());
                }
                Some(Parallax::Occlusion { .. }) => {
                    occlusion.add(n);
                    examples
                        .entry("parallax occlusion")
                        .or_default()
                        .insert(model.clone());
                }
                None => {}
            }
            if let Some(h) = mat.height_texture() {
                heights.entry(h.to_owned()).or_insert_with(|| model.clone());
            }
            if flag_parallax && mat.parallax().is_none() {
                parallax_flag_only.add(n);
            }
        }
    }
    scales.sort_by(f32::total_cmp);
    if !scales.is_empty() {
        println!(
            "envmap scale: min {}, median {}, max {}",
            scales[0],
            scales[scales.len() / 2],
            scales[scales.len() - 1]
        );
    }
    println!("{} models placed (not actors)", uses.len());
    println!("shapes (unique / placed) by shader type:");
    for (t, c) in &by_type {
        let name = TYPES.get(*t as usize).copied().unwrap_or("?");
        println!("  {t:2} {name:<22} {:6} / {:7}", c.shapes, c.placed);
    }
    for (what, c) in [
        ("reflect a cube map", env),
        ("  of them with an environment mask", env_masked),
        ("envmap types without a cube map", env_without_cube),
        (
            "envmap types without the Environment_Mapping flag",
            env_type_without_flag,
        ),
        ("Environment_Mapping flag on other types", env_flag_only),
        ("parallax (height offset)", parallax),
        ("parallax occlusion", occlusion),
        (
            "Parallax flag without a parallax type and height map",
            parallax_flag_only,
        ),
    ] {
        println!("{what}: {} / {}", c.shapes, c.placed);
    }
    for (what, list) in &examples {
        let v: Vec<&String> = list.iter().take(15).collect();
        println!("{what}, e.g.: {v:?}");
    }

    // Every cube map is a six-face cube; every height map a 2D texture.
    let mut bad = Vec::new();
    for (path, model) in &cubes {
        match setup.vfs.read(path).ok().and_then(|b| {
            Dds::parse(&b)
                .ok()
                .map(|d| d.is_cubemap() && d.faces() == 6)
        }) {
            Some(true) => {}
            other => bad.push(format!("cube {path} (from {model}): {other:?}")),
        }
    }
    for (path, model) in &heights {
        match setup.vfs.read(path).ok().and_then(|b| {
            Dds::parse(&b)
                .ok()
                .map(|d| !d.is_cubemap() && d.depth() <= 1)
        }) {
            Some(true) => {}
            other => bad.push(format!("height {path} (from {model}): {other:?}")),
        }
    }
    println!("{} cube maps, {} height maps", cubes.len(), heights.len());
    // Which face holds the sky: the brightest face of each cube map, in
    // DDS face order (+X, -X, +Y, -Y, +Z, -Z).
    for path in cubes.keys() {
        let Ok(b) = setup.vfs.read(path) else {
            continue;
        };
        let Ok(d) = Dds::parse(&b) else { continue };
        let means: Vec<u32> = (0..d.faces())
            .map(|f| {
                d.decode_rgba8(f, 0).map_or(0, |px| {
                    let n = (px.len() / 4).max(1) as u64;
                    let sum: u64 = px
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
                        .sum();
                    (sum / (3 * n)) as u32
                })
            })
            .collect();
        println!("  {path}: face means {means:?}");
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(
        env.shapes > 0,
        "no environment-mapped shapes around Whiterun"
    );
}

/// Every mesh the load order mounts: which use the parallax, parallax
/// occlusion, multilayer parallax and eye types at all (none do around
/// Whiterun).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn census_of_parallax_and_eye_types_in_every_mesh() {
    let data = data_dir();
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    let vfs = std::sync::Arc::new(sources.build_vfs().expect("vfs"));
    let loader = ModelLoader::new(std::sync::Arc::clone(&vfs), ModelOptions::default());
    let meshes: Vec<String> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .map(str::to_owned)
        .collect();
    let mut by_type: BTreeMap<u32, (usize, BTreeSet<String>)> = BTreeMap::new();
    let (mut parallax, mut occlusion) = (0usize, 0usize);
    let mut heights: BTreeMap<String, String> = BTreeMap::new();
    for path in &meshes {
        let Ok(m) = loader.load(path) else { continue };
        for s in m
            .shapes
            .iter()
            .filter(|s| s.material.shading == Shading::Lit)
        {
            let t = s.material.shader_type;
            if matches!(t, 3 | 7 | 11 | 16) {
                let e = by_type.entry(t).or_default();
                e.0 += 1;
                e.1.insert(path.clone());
            }
            match s.material.parallax() {
                Some(Parallax::Offset) => parallax += 1,
                Some(Parallax::Occlusion { .. }) => occlusion += 1,
                None => {}
            }
            if let Some(h) = s.material.height_texture() {
                heights.entry(h.to_owned()).or_insert_with(|| path.clone());
            }
        }
    }
    println!("{} meshes", meshes.len());
    for (t, (n, files)) in &by_type {
        let v: Vec<&String> = files.iter().take(10).collect();
        println!(
            "type {t} ({}): {n} shapes in {} files, e.g. {v:?}",
            TYPES[*t as usize],
            files.len()
        );
    }
    println!("parallax shapes with a height map: {parallax}; parallax occlusion: {occlusion}");
    let bad: Vec<_> = heights
        .iter()
        .filter(|(h, _)| {
            vfs.read(h)
                .ok()
                .and_then(|b| Dds::parse(&b).ok().map(|d| d.is_cubemap()))
                != Some(false)
        })
        .collect();
    println!("{} height maps", heights.len());
    assert!(bad.is_empty(), "height maps that do not resolve: {bad:?}");
}
