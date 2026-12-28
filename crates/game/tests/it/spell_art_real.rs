//! Real-data checks of what spells show (#197): every `EFSH` of the five
//! masters decodes and its textures exist; every `ARTO`, `EXPL` and `PROJ`
//! model loads as the scene loads it, and the art models play (their
//! sequences and particle systems are read). Needs the game data; never
//! runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it spell_art_real:: -- --ignored --nocapture`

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

/// The addon models of every effect shader and the art and shader of
/// every enchantment resolve through the records, and their models load
/// as the scene loads them; enchanted weapons on the ground have art.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn shader_addons_and_enchantment_art_resolve_and_load() {
    let (world, vfs) = open();
    let mut art = sky_game::spell_art::SpellArt::default();
    // Addon models of the effect shaders.
    let mut models: BTreeMap<String, String> = BTreeMap::new();
    let mut with_addons = 0;
    for id in world.ids_with_signature(*b"EFSH") {
        let Some(def) = art.addons(&world, id) else {
            continue;
        };
        with_addons += 1;
        for (m, pct) in &def.models {
            assert!(*pct <= 100, "{id:?}");
            models.insert(m.clone(), format!("addon of {id:?}"));
        }
        // The curves are numbers over the whole life.
        for (t, left) in [(0.0, None), (0.5, Some(0.2)), (9.0, Some(0.0))] {
            let (s, f) = (
                sky_game::spell_art::addon_scale(&def, t, left),
                sky_game::spell_art::addon_fade(&def, t, left),
            );
            assert!(s.is_finite() && s >= 0.0, "{id:?} scale {s}");
            assert!((0.0..=1.0).contains(&f), "{id:?} fade {f}");
        }
    }
    let addon_models = models.len();
    let (loaded, _, _, problems) = load_all(&vfs, &models);
    println!("{with_addons} shaders with addons, {addon_models} models, {loaded} loaded");
    for p in &problems {
        println!("  {p}");
    }
    assert!(with_addons >= 3, "Ice Form's shaders and the tentacle's");
    assert!(problems.is_empty(), "{} addon problems", problems.len());

    // The art and shader of the enchantments.
    let mut arts: BTreeMap<String, String> = BTreeMap::new();
    let (mut enchants, mut with_art, mut with_shader) = (0, 0, 0);
    for id in world.ids_with_signature(*b"ENCH") {
        enchants += 1;
        let (shader, art_id) = art.enchant_forms(&world, id);
        let look = art.enchant_look(&world, shader, art_id);
        if let Some(model) = look.art {
            with_art += 1;
            arts.insert(model, format!("enchant art of {id:?}"));
        }
        with_shader += usize::from(look.shader.is_some());
    }
    let (loaded, animated, particles, problems) = load_all(&vfs, &arts);
    println!(
        "{enchants} enchantments: {with_art} with art ({} models: {loaded} loaded, \
         {animated} with sequences, {particles} with particles), {with_shader} with a shader",
        arts.len()
    );
    for p in &problems {
        println!("  {p}");
    }
    assert!(enchants > 200, "{enchants}");
    assert!(with_art > 20, "{with_art}");
    assert!(with_shader > 100, "{with_shader}");
    assert!(
        problems.is_empty(),
        "{} enchant art problems",
        problems.len()
    );
    assert!(particles >= 1, "enchant art plays particles: {particles}");

    // Weapons on the ground: those with an enchantment that has art.
    let ground = world
        .ids_with_signature(*b"WEAP")
        .into_iter()
        .filter(|id| art.ground_art(&world, *id).is_some())
        .count();
    println!("{ground} weapon bases play enchant art on the ground");
    assert!(ground > 10, "{ground}");
}

/// The ghost's shader and a visual effect with art and shader (the absorb
/// spells'), played by a script on an actor and on a thing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_scripts_play_is_drawn_on_actors_and_things_and_stops() {
    use glam::{Mat4, Vec3};
    use sky_game::sink::RecordingScene;
    use sky_game::spell_art::SpellArt;
    use sky_game::spell_fx::{FxFrame, SpellFx};
    use sky_loadorder::GlobalFormId;
    use sky_runtime::Runtime;
    use sky_runtime::script_effects::ScriptEffect;

    let (world, _) = open();
    let world = Arc::new(world);
    let mut rt = Runtime::new(
        world.clone(),
        sky_papyrus::MemorySource::default(),
        sky_papyrus::MemoryLog::default(),
    );
    let (ghost, absorb) = (GlobalFormId(0x0003_B6CB), GlobalFormId(0x000A_BEFB));
    let (actor, thing) = (GlobalFormId(0x0001_A696), GlobalFormId(0x0001_A697));
    let effect = |target, form| ScriptEffect {
        target,
        form,
        facing: None,
        elapsed: 3.0,
        duration: None,
    };
    let mut snapshot = rt.snapshot();
    snapshot.script_effects = vec![
        effect(actor, ghost),
        effect(actor, absorb),
        effect(thing, ghost),
        effect(thing, absorb),
        // Neither drawn nor shown: nothing is drawn for it.
        effect(GlobalFormId(0x0001_A698), ghost),
    ];
    rt.restore(&snapshot);

    let mut art = SpellArt::default();
    let visual = art.visual(&world, absorb).expect("an RFCT");
    assert!(
        visual.art.is_some() && visual.shader.is_some(),
        "{visual:?}"
    );
    assert!(art.visual(&world, ghost).is_none(), "an EFSH");

    let mut combat = sky_game::combat::Combat::new(Default::default());
    let mut scene = RecordingScene::default();
    // The actor is drawn.
    scene.instances.push(sky_render::Instance {
        actor: Some(Default::default()),
        model: sky_game::adapt::actor_key(actor),
        transform: Mat4::IDENTITY,
        emittance: None,
        alternate: None,
        water: None,
        still: false,
    });
    let mut fx = SpellFx::default();
    let draw = |rt: &Runtime,
                combat: &mut sky_game::combat::Combat,
                art: &mut SpellArt,
                fx: &mut SpellFx,
                scene: &mut RecordingScene| {
        let at = Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0));
        let frame = FxFrame {
            world: &world,
            rt: Some(rt),
            combat,
            art,
            place: &|id| (id == actor).then_some((Vec3::ZERO, 0.0, 128.0)),
            thing: &move |id| (id == thing).then(|| ("meshes/clutter/bucket02a.nif".into(), at)),
            clock: 1.0,
        };
        fx.update(frame, scene);
    };
    draw(&rt, &mut combat, &mut art, &mut fx, &mut scene);
    // The actor: a membrane for each shader; the thing: over its model.
    assert_eq!(scene.membranes.len(), 2, "{:?}", scene.membranes.keys());
    assert_eq!(scene.model_membranes.len(), 2);
    assert_eq!(scene.effects.len(), 2, "the visual effect's art, twice");
    let there = Vec3::new(10.0, 20.0, 30.0);
    assert!(
        scene
            .effects
            .values()
            .any(|(_, m, _)| m.w_axis.truncate() == there)
    );

    let mut snapshot = rt.snapshot();
    snapshot.script_effects.clear();
    rt.restore(&snapshot);
    draw(&rt, &mut combat, &mut art, &mut fx, &mut scene);
    assert!(scene.membranes.is_empty() && scene.effects.is_empty());
}
