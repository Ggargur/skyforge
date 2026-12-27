//! Real-data check that every texture the viewer can ask for around
//! Whiterun resolves and decodes (#175, #178): the textures of every model
//! the references of the Tamriel cells around the city, of every
//! WhiterunWorld cell, of the Bannered Mare and of the interiors their
//! load doors lead to draw (loaded through the scene's own
//! [`sky_render::ModelLoader`]), the texture sets their actors' parts and
//! their bases' alternate textures (`MODS`) swap in, the landscape's
//! (`LTEX` → `TXST`), and the sky's: the climates' sun, glare and dome,
//! and every cloud layer and precipitation of every weather the climates
//! and regions there can pick.
//!
//! A texture that does not resolve is put down to one cause: a path
//! normalisation slip (a variant of the path resolves), an archive the
//! load order does not mount (another archive in Data has it), or a file
//! vanilla never shipped (then it must be listed in [`ABSENT`] with what
//! the game does). Needs the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it textures_real:: -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sky_dds::Dds;
use sky_game::adapt::{self, CellRef};
use sky_game::exterior::{load_cell_with_refs, open_worldspace};
use sky_game::setup::assemble_interior;
use sky_game::sky::{open_sky, read_sky_assets, weather_precipitation};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::armature::alternate_textures;
use sky_records::items::Txst;
use sky_render::{ModelLoader, ModelOptions, TextureUpload};
use sky_vfs::Vfs;
use sky_world::{CellSpace, World, grid_of, normalize_texture_path};

/// Tamriel cells around Whiterun, as `models_real` loads them.
const TAMRIEL: (std::ops::RangeInclusive<i32>, std::ops::RangeInclusive<i32>) = (1..=10, -8..=2);

/// Textures referenced around Whiterun that the game never shipped, with
/// what the game does about them.
const ABSENT: &[(&str, &str)] = &[(
    // Creation Club Goldenhills Plantation's harvestable cotton names a
    // normal map at the top of `textures/` that no archive or loose file
    // has. The shape draws with the flat normal the renderer binds for a
    // missing one.
    "textures/tundracotton01_n.dds",
    "ccEEJSSE001-Hstead's eej_harvestablecotton.nif: drawn with a flat normal",
)];

const NOT_IN_DATA: &str = "absent from the Data folder";

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

/// Where each texture is referenced (the first place seen).
#[derive(Default)]
struct Refs(BTreeMap<String, String>);

impl Refs {
    fn add(&mut self, texture: String, from: impl FnOnce() -> String) {
        self.0.entry(texture).or_insert_with(from);
    }
}

/// What the loaded cells hold, each with the space it came from.
#[derive(Default)]
struct Placed {
    refs: Vec<(CellRef, String)>,
    terrain: Vec<(String, String)>,
    weathers: BTreeSet<GlobalFormId>,
}

fn exterior(
    world: &World<'_>,
    edid: &str,
    xs: std::ops::RangeInclusive<i32>,
    ys: std::ops::RangeInclusive<i32>,
    out: &mut Placed,
) {
    let ws = world.worldspace_id(edid).expect("worldspace");
    for x in xs {
        for y in ys.clone() {
            let cell = load_cell_with_refs(world, ws, x, y, true).expect("load cell");
            let space = format!("{edid} ({x},{y})");
            if let Some(t) = &cell.terrain {
                for p in t.texture_paths() {
                    out.terrain.push((p, format!("landscape of {space}")));
                }
            }
            out.weathers.extend(
                world
                    .weather_choices(ws, x, y)
                    .into_iter()
                    .map(|c| c.weather),
            );
            out.refs
                .extend(cell.refs.into_iter().map(|r| (r, space.clone())));
        }
    }
}

/// The interiors the load doors of `refs` lead to.
fn door_interiors(world: &World<'_>, refs: &[(CellRef, String)]) -> BTreeSet<GlobalFormId> {
    refs.iter()
        .filter_map(|(r, _)| r.teleport)
        .filter_map(|t| world.reference_cell(t.door))
        .filter(|&c| world.cell_space(c) == Some(CellSpace::Interior))
        .collect()
}

/// The `TXST` paths (`TX00..TX07`) of texture set `id`.
fn texture_set(world: &World<'_>, id: GlobalFormId) -> Vec<String> {
    world
        .with_record(id, |_, body| {
            Txst::decode(body, false)
                .map(|t| {
                    t.textures
                        .iter()
                        .flatten()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| normalize_texture_path(s))
                        .collect()
                })
                .unwrap_or_default()
        })
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// The texture sets the `MODS` alternate textures of base `base` name.
fn alternate_sets(world: &World<'_>, base: GlobalFormId) -> Vec<GlobalFormId> {
    world
        .with_record(base, |info, body| {
            let mut out = Vec::new();
            for s in sky_esp::Subrecords::new(body.data()).flatten() {
                if &s.signature.0 != b"MODS" {
                    continue;
                }
                for t in alternate_textures(s.data).unwrap_or_default() {
                    if let Ok(id) = world.load_order().resolve(info.plugin, t.texture_set.raw()) {
                        out.push(id);
                    }
                }
            }
            out
        })
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// Why `path` does not resolve in `vfs`, judged against `all` (every
/// archive and loose file in Data).
fn cause(path: &str, vfs: &Vfs, all: &Vfs) -> String {
    let mut variants = vec![
        path.replacen("textures/textures/", "textures/", 1),
        Path::new(path)
            .with_extension("dds")
            .to_string_lossy()
            .into_owned(),
    ];
    if let Some(p) = path.strip_suffix(".dds").filter(|p| p.ends_with(".dds")) {
        variants.push(p.to_owned());
    }
    if Path::new(path).extension().is_none() {
        variants.push(format!("{path}.dds"));
    }
    if let Some(v) = variants
        .iter()
        .find(|v| v.as_str() != path && vfs.exists(v))
    {
        return format!("path normalisation: {v} resolves");
    }
    if let Some(src) = all.source(path) {
        return format!("not mounted: {src:?} has it");
    }
    NOT_IN_DATA.to_owned()
}

/// Every `.bsa` in Data plus the loose files.
fn everything(data: &Path) -> Vfs {
    let mut bsas: Vec<PathBuf> = std::fs::read_dir(data)
        .expect("Data")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bsa")))
        .collect();
    bsas.sort();
    Vfs::builder()
        .archives(bsas)
        .loose_dir(data)
        .build()
        .expect("mount everything")
}

/// The textures of the models, actor parts and alternate texture sets of
/// the placed references.
fn reference_textures(world: &World<'_>, vfs: &Arc<Vfs>, placed: &Placed, refs: &mut Refs) {
    let mut models: BTreeMap<String, String> = BTreeMap::new();
    let mut bases: BTreeMap<GlobalFormId, String> = BTreeMap::new();
    for (r, space) in &placed.refs {
        let Some(d) = &r.draw else { continue };
        for k in adapt::model_files(&d.model, d.actor.as_deref()) {
            models.entry(k).or_insert_with(|| space.clone());
        }
        if let Some(a) = &d.actor {
            for p in &a.parts {
                let swapped = p.shape_textures.iter().flat_map(|(_, t)| t);
                for (_, t) in p.textures.iter().chain(swapped) {
                    refs.add(t.clone(), || format!("actor part {} in {space}", p.model));
                }
            }
        } else if let Some(b) = r.base {
            bases.entry(b).or_insert_with(|| space.clone());
        }
    }
    let loader = ModelLoader::new(Arc::clone(vfs), ModelOptions::default());
    let mut failed = 0;
    for (k, space) in &models {
        if sky_world::is_primitive_model(k) {
            continue;
        }
        // Also as a harvested plant: a switch node's other child has its
        // own textures.
        let picked = sky_render::harvested_key(k, false);
        for key in [k, &picked] {
            match loader.load(key) {
                Ok(m) => {
                    for t in m.texture_paths() {
                        refs.add(t, || format!("{key} in {space}"));
                    }
                }
                Err(_) => failed += usize::from(key == k),
            }
        }
    }
    let mut sets = 0;
    for (&b, space) in &bases {
        for set in alternate_sets(world, b) {
            sets += 1;
            for t in texture_set(world, set) {
                refs.add(t, || format!("MODS of {b:?} (TXST {set:?}) in {space}"));
            }
        }
    }
    println!(
        "{} references: {} models ({failed} fail to load, see models_real), {sets} \
         alternate texture sets",
        placed.refs.len(),
        models.len(),
    );
}

/// The sky's textures: the climates' dome, sun and glare, and the clouds
/// and precipitation of every weather they and the regions can pick.
fn sky_textures(world: &World<'_>, vfs: &Vfs, placed: &mut Placed, refs: &mut Refs) {
    for name in ["Tamriel", "WhiterunWorld"] {
        let ws = world.worldspace_id(name).expect("worldspace");
        let Some(sky) = open_sky(world, ws, None).expect("sky") else {
            continue;
        };
        let assets = read_sky_assets(&sky, vfs);
        let dome = assets
            .models
            .iter()
            .flat_map(|m| &m.shapes)
            .filter_map(|s| s.sky.as_ref()?.texture.clone());
        for t in dome {
            refs.add(t, || format!("sky dome of {name}"));
        }
        for t in [&sky.climate.sun_texture, &sky.climate.glare_texture]
            .into_iter()
            .flatten()
        {
            refs.add(t.clone(), || format!("climate {}", sky.climate.edid));
        }
        placed
            .weathers
            .extend(sky.climate.weathers.iter().map(|w| w.weather));
    }
    for &id in &placed.weathers {
        let w = world.weather(id).expect("weather");
        for c in &w.clouds {
            refs.add(c.texture.clone(), || {
                format!("{} cloud layer {}", w.edid, c.layer)
            });
        }
        if let Some(p) = weather_precipitation(world, &w) {
            refs.add(p.texture, || format!("{} precipitation", w.edid));
        }
    }
    println!("{} weathers", placed.weathers.len());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_texture_around_whiterun_resolves_and_decodes() {
    let data = data_dir();
    let setup = open_worldspace(&data, None, None, "Tamriel", (5, -3)).expect("open");
    let world = &setup.world;
    let mut placed = Placed::default();
    exterior(world, "Tamriel", TAMRIEL.0, TAMRIEL.1, &mut placed);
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
        &mut placed,
    );
    let mut interiors = door_interiors(world, &placed.refs);
    interiors.insert(world.interior_id("WhiterunBanneredMare").expect("the Mare"));
    for &cell in &interiors {
        let d = assemble_interior(world, cell, WaterOptions::default()).expect("interior");
        placed
            .refs
            .extend(d.refs.into_iter().map(|r| (r, d.edid.clone())));
    }
    println!("{} interiors", interiors.len());

    let mut refs = Refs::default();
    reference_textures(world, &setup.vfs, &placed, &mut refs);
    for (t, from) in std::mem::take(&mut placed.terrain) {
        refs.add(t, || from);
    }
    sky_textures(world, &setup.vfs, &mut placed, &mut refs);
    println!("{} textures", refs.0.len());

    // Resolve and decode, as the scene's texture loader does.
    let all = std::sync::OnceLock::new();
    let mut by_cause: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    for (t, from) in &refs.0 {
        let why = match setup.vfs.read(t) {
            Ok(bytes) => match Dds::parse(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|d| TextureUpload::from_dds(&d).map_err(|e| e.to_string()))
            {
                Ok(_) => continue,
                Err(e) => format!("does not decode: {e}"),
            },
            Err(_) => cause(t, &setup.vfs, all.get_or_init(|| everything(&data))),
        };
        by_cause.entry(why).or_default().push((t, from));
    }
    let mut unexplained = Vec::new();
    for (why, list) in &by_cause {
        println!("{why}: {}", list.len());
        for (t, from) in list {
            let known = ABSENT.iter().find(|(a, _)| a == t);
            match known {
                Some((_, what)) => println!("    {t} (from {from}): {what}"),
                None => println!("    {t} (from {from})"),
            }
            if known.is_none() || why != NOT_IN_DATA {
                unexplained.push(*t);
            }
        }
    }
    let stale: Vec<_> = ABSENT
        .iter()
        .filter(|(a, _)| !by_cause.values().flatten().any(|(t, _)| t == a))
        .collect();
    assert!(
        unexplained.is_empty(),
        "{} of {} textures fail: {unexplained:?}",
        unexplained.len(),
        refs.0.len()
    );
    assert!(
        stale.is_empty(),
        "ABSENT entries that now resolve: {stale:?}"
    );
}
