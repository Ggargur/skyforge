//! Real-data checks of what spells show (#197): every `EFSH` of the five
//! masters decodes and its textures exist; every `ARTO`, `EXPL` and `PROJ`
//! model loads as the scene loads it, and the art models play (their
//! sequences and particle systems are read). Needs the game data; never
//! runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test spell_art_real -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use sky_game::load::build_vfs;
use sky_loadorder::IMPLICIT_PLUGINS;
use sky_records::{Arto, Efsh, Expl, RecordView};
use sky_render::{ModelLoader, ModelOptions};
use sky_world::actors::{ActorRecords, Form};
use sky_world::{World, normalize_model_path};

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

fn open() -> (World<'static>, Arc<sky_vfs::Vfs>) {
    let data = data_dir();
    let names: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| (*s).to_owned()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let world = World::open(&data, &refs).expect("open the masters");
    let vfs = Arc::new(build_vfs(&data, &names, None).expect("vfs"));
    (world, vfs)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_effect_shader_decodes_and_its_textures_exist() {
    let (world, vfs) = open();
    let mut count = 0usize;
    let mut membranes = 0usize;
    let mut problems = Vec::new();
    for id in world.ids_with_signature(*b"EFSH") {
        let r = world
            .with_record(id, |info, body| {
                let e = Efsh::decode(body, info.localized).map_err(|e| format!("{id:?}: {e}"))?;
                let mut missing = Vec::new();
                for t in [
                    &e.fill_texture,
                    &e.particle_texture,
                    &e.holes_texture,
                    &e.membrane_palette,
                    &e.particle_palette,
                ]
                .into_iter()
                .flatten()
                {
                    match sky_render::material::texture_path(t) {
                        Some(p) if vfs.exists(&p) => {}
                        Some(p) => missing.push(p),
                        None => missing.push(format!("{t:?} (not a path)")),
                    }
                }
                let data = e.data.ok_or_else(|| format!("{}: no DATA", e.edid))?;
                let membrane = data.flags & sky_records::shout::efsh_flags::NO_MEMBRANE_SHADER == 0;
                Ok::<_, String>((e.edid.to_string(), missing, membrane))
            })
            .expect("a record")
            .expect("a readable record");
        match r {
            Ok((edid, missing, membrane)) => {
                count += 1;
                membranes += usize::from(membrane);
                for m in missing {
                    problems.push(format!("{edid}: {m} not found"));
                }
            }
            Err(e) => problems.push(e),
        }
    }
    println!("{count} effect shaders, {membranes} with a membrane");
    for p in &problems {
        println!("  {p}");
    }
    assert!(count > 250, "the masters have 276 EFSH, got {count}");
    assert!(problems.is_empty(), "{} problems", problems.len());
}

/// Models the masters name that no archive has (unused test and cut
/// effects).
const KNOWN_MISSING: &[&str] = &[
    "meshes/actors/dlc02/stormatronachash/ashguardiansmokecloak.nif",
    "meshes/actors/horse/character assets/jamshadowmerefx.nif",
    "meshes/actors/icewraith/fxicewraithexplosion01.nif",
    "meshes/actors/icewraith/fxicewraithexplosion02.nif",
    "meshes/dlc01/effects/dlc1shieldgloweffect01.nif",
    "meshes/dlc01/effects/fxcameraattachrefractest1.nif",
    "meshes/dlc01/effects/testsoulcairnfog.nif",
    "meshes/dlc02/effects/dlc02volcashfxcameraattachash01.nif",
    "meshes/dlc02/effects/dlc2miraakpowerabsorb.nif",
    "meshes/dlc02/effects/dlc2miraakpowerabsorbman.nif",
    "meshes/dlc02/effects/morasgraspfloorart.nif",
    "meshes/actors/dlc02/spider_poison/characterassets/albinospiderprojectilethrown.nif",
    "meshes/actors/frostbitespider/character assets/frostbitespiderpoisonammo.nif",
    "meshes/effects/fireballprojectile01.nif",
    "meshes/effects/fxdragonfireexplosion.nif",
    "meshes/magic/magspiderspitexplosion.nif",
    "meshes/weapons/dwarven/soulstealerarrowprojectile.nif",
];

/// Loads every model of `models` as the scene does: (loaded, with
/// sequences, with particle systems, problems).
fn load_all(
    vfs: &Arc<sky_vfs::Vfs>,
    models: &BTreeMap<String, String>,
) -> (usize, usize, usize, Vec<String>) {
    let loader = ModelLoader::new(Arc::clone(vfs), ModelOptions::default());
    let (mut loaded, mut animated, mut particles) = (0, 0, 0);
    let mut problems = Vec::new();
    for (model, edid) in models {
        if !vfs.exists(model) {
            if KNOWN_MISSING.contains(&model.as_str()) {
                continue;
            }
            problems.push(format!("{edid}: {model} not found"));
            continue;
        }
        match loader.load(model) {
            Ok(m) => {
                loaded += 1;
                if let Some(g) = &m.effects {
                    animated += usize::from(!g.sequences.is_empty());
                    particles += usize::from(!g.systems.is_empty());
                }
            }
            Err(e) => problems.push(format!("{edid}: {model}: {e}")),
        }
    }
    (loaded, animated, particles, problems)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_art_explosion_and_projectile_model_loads() {
    let (world, vfs) = open();
    let mut models: BTreeMap<String, String> = BTreeMap::new();
    let mut arts = 0usize;
    for id in world.ids_with_signature(*b"ARTO") {
        let m = world
            .with_record(id, |info, body| {
                let a = Arto::decode(body, info.localized).ok()?;
                Some((a.edid.to_string(), a.model?.to_string()))
            })
            .and_then(Result::ok)
            .flatten();
        if let Some((edid, m)) = m.filter(|(_, m)| !m.is_empty()) {
            arts += 1;
            models.insert(normalize_model_path(&m), edid);
        }
    }
    let (loaded, animated, particles, problems) = load_all(&vfs, &models);
    println!(
        "{arts} art objects with a model, {} models: {loaded} loaded, {animated} with sequences, {particles} with particles",
        models.len()
    );
    for p in &problems {
        println!("  {p}");
    }
    assert!(
        arts > 300,
        "the masters have 317 ARTO with a model, got {arts}"
    );
    assert!(animated > 50, "art models with sequences: {animated}");
    assert!(particles > 50, "art models with particles: {particles}");
    assert!(problems.is_empty(), "{} art problems", problems.len());

    let mut others: BTreeMap<String, String> = BTreeMap::new();
    for id in world.ids_with_signature(*b"EXPL") {
        let m = world
            .with_record(id, |info, body| {
                let e = Expl::decode(body, info.localized).ok()?;
                Some((e.edid.to_string(), e.model?.to_string()))
            })
            .and_then(Result::ok)
            .flatten();
        if let Some((edid, m)) = m.filter(|(_, m)| !m.is_empty()) {
            others.insert(normalize_model_path(&m), edid);
        }
    }
    let explosions = others.len();
    for id in world.ids_with_signature(*b"PROJ") {
        if let Some(Form::Projectile(p)) = world.form(id)
            && let Some(m) = p.model
        {
            others.insert(m, format!("PROJ {id:?}"));
        }
    }
    let (loaded, animated, particles, problems) = load_all(&vfs, &others);
    println!(
        "{explosions} explosion models, {} with projectiles: {loaded} loaded, {animated} with sequences, {particles} with particles",
        others.len()
    );
    for p in &problems {
        println!("  {p}");
    }
    assert!(
        problems.is_empty(),
        "{} explosion/projectile problems",
        problems.len()
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_addon_node_model_loads_and_firebolt_lands_on_one() {
    let (world, vfs) = open();
    let addons = sky_game::spell_art::addon_models(&world);
    let models: BTreeMap<String, String> = addons
        .iter()
        .map(|(i, m)| (m.clone(), format!("ADDN {i}")))
        .collect();
    let (loaded, animated, particles, problems) = load_all(&vfs, &models);
    println!(
        "{} addon nodes, {} models: {loaded} loaded, {animated} with sequences, {particles} with particles",
        addons.len(),
        models.len()
    );
    for p in &problems {
        println!("  {p}");
    }
    assert!(addons.len() > 50, "addon nodes: {}", addons.len());
    assert!(problems.is_empty(), "{} addon problems", problems.len());
    // Firebolt's impact is an addon node of its impact model.
    let loader = ModelLoader::new(Arc::clone(&vfs), ModelOptions::default());
    let impact = loader
        .load("meshes/effects/impacteffects/fireballimpact01.nif")
        .expect("Firebolt's impact model");
    let g = impact.effects.as_ref().expect("an addon node is an effect");
    let (_, value) = g.addons.first().expect("an addon node");
    let model = addons.get(value).expect("its ADDN");
    println!("Firebolt's impact plays addon {value}: {model}");
    let m = loader.load(model).expect("the addon loads");
    assert!(
        m.effects.is_some_and(|g| !g.systems.is_empty()),
        "the addon has particles"
    );
}
