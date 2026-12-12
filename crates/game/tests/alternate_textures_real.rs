//! Real-data check of the alternate textures (`MODS`, `MO2S`, `MO4S`) of
//! every base record of the five masters (#114): each entry's texture set
//! resolves to a `TXST` whose textures exist, and names a shape the model
//! has, by name and by 3D index; and the renderer's model, as the scene
//! loads it, gives the entry exactly the shape it names.
//!
//! Vanilla is not spotless: the entries that name nothing in their model
//! are listed in [`KNOWN_MISMATCHES`] with what the data says, and any
//! other fails the test. Entries naming a node (the wayshrine portals'
//! `PORTAL`) and those whose 3D index disagrees with their name are
//! printed. Needs the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test alternate_textures_real -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use sky_game::adapt::alternate_textures;
use sky_game::load::build_vfs;
use sky_loadorder::IMPLICIT_PLUGINS;
use sky_nif::Nif;
use sky_records::world_model;
use sky_render::{ModelLoader, ModelOptions, ShapeKey};
use sky_world::{World, normalize_model_path};

/// Base record types with a world model.
const BASES: [&[u8; 4]; 20] = [
    b"STAT", b"MSTT", b"FURN", b"DOOR", b"CONT", b"LIGH", b"ACTI", b"FLOR", b"TREE", b"MISC",
    b"WEAP", b"ALCH", b"BOOK", b"INGR", b"AMMO", b"KEYM", b"SCRL", b"SLGM", b"APPA", b"ARMO",
];

/// Entries of the masters that name nothing in their model (base
/// EditorID, shape name), each with what the shipped mesh has instead:
/// meshes re-exported after their records were made. They change nothing
/// (an entry applies by name, never by its 3D index alone).
const KNOWN_MISMATCHES: &[(&str, &str, &str)] = &[
    (
        "RockShelf01ReachMoss01",
        "RockShelf01:8",
        "shapes :0, :9, :3",
    ),
    (
        "RockShelf01RiverMud01",
        "RockShelf01:8",
        "shapes :0, :9, :3",
    ),
    (
        "StonewallTerraceLong01FieldGrass01",
        "StonewallTerraceLong01:11",
        "shapes :1, :4",
    ),
    (
        "StonewallTerraceEndL01FieldGrass01",
        "StonewallTerraceEndL01:11",
        "no :11",
    ),
    (
        "StonewallTerraceEndR01FieldGrass01",
        "StonewallTerraceEndR01:11",
        "no :11",
    ),
    (
        "sc_mausoleumplatformarch03_Gray",
        "sc_mausoleumPlatformArch03:0",
        "only :6",
    ),
    (
        "sc_mausoleumplatformcapCL_Gray",
        "sc_mausoleumplatformCapCL:0",
        "only :6",
    ),
    (
        "sc_mausoleumplatformcapCR_Gray",
        "sc_mausoleumplatformCapCR:0",
        "only :6",
    ),
    (
        "DragonMoundBaseCaveDirt",
        "DragonMoundBase:3",
        "shapes Base01:0 to :4",
    ),
];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_alternate_texture_names_a_shape_and_a_texture_set() {
    let data = data_dir();
    let names: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| (*s).to_owned()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let world = World::open(&data, &refs).expect("open the masters");
    let vfs = Arc::new(build_vfs(&data, &names, None).expect("vfs"));
    let loader = ModelLoader::new(Arc::clone(&vfs), ModelOptions::default());

    let mut bases = 0usize;
    let mut entries = 0usize;
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut index_off = Vec::new();
    let mut by_node = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut mismatches: Vec<(String, String, String)> = Vec::new();
    for sig in BASES {
        for id in world.ids_with_signature(*sig) {
            let list = world.alternate_textures(id);
            if list.is_empty() {
                continue;
            }
            bases += 1;
            *by_type
                .entry(String::from_utf8_lossy(sig).into_owned())
                .or_default() += list.len();
            let (edid, model) = world
                .with_record(id, |_, body| {
                    let model = world_model(body)
                        .ok()
                        .flatten()
                        .map(|m| normalize_model_path(&m));
                    let edid = sky_esp::Subrecords::new(body.data())
                        .flatten()
                        .find(|s| &s.signature.0 == b"EDID")
                        .map(|s| {
                            String::from_utf8_lossy(s.data)
                                .trim_end_matches('\0')
                                .to_owned()
                        })
                        .unwrap_or_default();
                    (edid, model)
                })
                .and_then(Result::ok)
                .expect("a base record");
            let Some(model) = model else {
                problems.push(format!("{edid} ({id:?}): alternate textures but no model"));
                continue;
            };
            let Ok(bytes) = vfs.read(&model) else {
                problems.push(format!("{edid}: model {model} not found"));
                continue;
            };
            let nif = Nif::parse(&bytes).expect("vanilla NIF parses");
            let shapes: Vec<String> = nif
                .shape_blocks()
                .into_iter()
                .map(|b| {
                    nif.block(b)
                        .and_then(|b| b.av_object())
                        .and_then(|a| a.name())
                        .unwrap_or("")
                        .to_owned()
                })
                .collect();
            let drawn = loader.load(&model).expect("the scene loads the model");
            let alt = alternate_textures(&list);
            let keys: Vec<ShapeKey<'_>> = drawn
                .shapes
                .iter()
                .map(|s| ShapeKey {
                    name: s.name.as_deref(),
                    index: s.index,
                    nodes: &s.nodes,
                })
                .collect();
            let assigned = alt.assign(&keys);
            for t in &list {
                entries += 1;
                let Some(set) = &t.set else {
                    problems.push(format!(
                        "{edid}: {} names {:?}, not a TXST",
                        t.shape, t.texture_set
                    ));
                    continue;
                };
                for p in set.textures.iter().flatten() {
                    if !vfs.exists(p) {
                        problems.push(format!("{edid}: {} texture {p} not found", t.shape));
                    }
                }
                // The drawn shapes the entry gives its set.
                let applied = assigned
                    .iter()
                    .filter(|a| a.is_some_and(|a| a.shape == t.shape))
                    .count();
                let named: Vec<usize> = (0..shapes.len())
                    .filter(|&i| shapes[i].eq_ignore_ascii_case(&t.shape))
                    .collect();
                if named.is_empty() {
                    if applied > 0 {
                        by_node.push(format!("{edid}: node {:?} of {model}", t.shape));
                    } else {
                        mismatches.push((edid.clone(), t.shape.clone(), model.clone()));
                    }
                    continue;
                }
                if !named.contains(&(t.index as usize)) {
                    index_off.push(format!(
                        "{edid}: {} has 3D index {} but is geometry {:?} of {model}",
                        t.shape, t.index, named
                    ));
                }
                let drawn_named = keys
                    .iter()
                    .filter(|k| k.name.is_some_and(|n| n.eq_ignore_ascii_case(&t.shape)))
                    .count();
                if drawn_named > 0 && applied == 0 {
                    problems.push(format!("{edid}: {} not applied to {model}", t.shape));
                }
            }
        }
    }
    println!("{bases} bases with alternate textures, {entries} entries: {by_type:?}");
    println!(
        "{} entries whose 3D index is not their shape's:",
        index_off.len()
    );
    for l in &index_off {
        println!("  {l}");
    }
    println!("{} entries naming a node of their model:", by_node.len());
    for l in &by_node {
        println!("  {l}");
    }
    println!(
        "{} entries naming nothing in their model:",
        mismatches.len()
    );
    for (e, s, m) in &mismatches {
        println!("  {e}: {s:?} in {m}");
    }
    let unknown: Vec<_> = mismatches
        .iter()
        .filter(|(e, s, _)| {
            !KNOWN_MISMATCHES
                .iter()
                .any(|(ke, ks, _)| ke == e && ks == s)
        })
        .collect();
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
    assert!(unknown.is_empty(), "unlisted mismatches: {unknown:?}");
    assert!(
        bases > 2000,
        "the masters have 2138 such bases, got {bases}"
    );
    assert!(
        KNOWN_MISMATCHES
            .iter()
            .all(|(ke, ks, _)| mismatches.iter().any(|(e, s, _)| e == ke && s == ks)),
        "a known mismatch is gone: update the list"
    );
}
