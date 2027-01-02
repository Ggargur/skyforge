//! Headless GPU render of vanilla spell art played as effects: the
//! models' sequences, billboards and particles, frame by frame. Needs a
//! GPU (or a software adapter) and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it effects_real:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory). `SKY_FX_MODELS` (comma-separated `model[:sequence]`)
//! renders others, `SKY_FX_DISTANCE` sets the camera's distance (units).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_render::effect_model::EffectGraph;
use sky_render::particles::emit_direction;
use sky_render::{
    FlyCamera, Gpu, Instance, Lighting, ModelLoader, ModelOptions, Offscreen, Renderer, Scene,
    ShadingSpace,
};
use sky_vfs::Vfs;

const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.02,
    g: 0.02,
    b: 0.03,
    a: 1.0,
};

pub(crate) fn vanilla_vfs() -> Arc<Vfs> {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Skyrim - ") && n.ends_with(".bsa"))
        })
        .collect();
    archives.sort();
    Arc::new(Vfs::builder().archives(archives).build().expect("mount"))
}

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save(pixels: &[u8], size: u32, name: &str) {
    let path = out_dir().join(format!("{name}.png"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(pixels).expect("png data");
}

/// Plays `model` (its `sequence`) for `seconds` at 30 frames a second,
/// the camera `distance` units away; returns the largest coverage of the
/// frames drawn (share of pixels lit above the clear colour) and saves
/// the last.
fn play(gpu: &Gpu, model: &str, sequence: Option<&str>, seconds: f64, distance: f32) -> f64 {
    let size = 384;
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let camera = FlyCamera {
        yaw: 90f32.to_radians(),
        pitch: 0.0,
        position: Vec3::new(0.0, -distance, 0.0),
        ..Default::default()
    };
    scene.set_animation_view(Some(camera.position));
    // Firebolt's impact model is an addon node of index 9; the masters'
    // `ADDN` 9 plays this (see sky-game's `spell_art_real`).
    scene.set_addon_models([(9, "meshes/mps/mpsfireboltimpact01.nif".to_owned())].into());
    scene.set_effect(1, model, Mat4::IDENTITY, sequence);
    let target = Offscreen::new(&gpu.device, size, size, renderer.color_format());
    let mut t = 0.0;
    let mut best = 0.0f64;
    let name = format!(
        "fx_{}",
        model
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(model)
            .trim_end_matches(".nif")
    );
    // Wait for the model and its textures before the clock starts.
    for _ in 0..600 {
        scene.update(&mut renderer, 64);
        if scene.wait_idle(&mut renderer, Duration::from_millis(50)) && scene.effect_count() > 0 {
            break;
        }
    }
    let frames = (seconds * 30.0) as usize;
    for f in 0..=frames {
        scene.set_animation_time(t);
        scene.update(&mut renderer, 64);
        if f % 5 == 0 || f == frames {
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                (size, size),
                &camera,
                &Lighting::default(),
                &plan,
                CLEAR,
            );
            let pixels = target
                .read_rgba8(&gpu.device, &gpu.queue)
                .expect("readback");
            let lit = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3].iter().any(|c| *c > 24))
                .count();
            best = best.max(lit as f64 / f64::from(size * size));
            if std::env::var_os("SKY_FX_ALL_FRAMES").is_some() || f == frames {
                save(&pixels, size, &format!("{name}_{f:03}"));
            }
        }
        t += 1.0 / 30.0;
    }
    println!("{name} ({sequence:?}): coverage up to {:.1}%", best * 100.0);
    best
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn spell_art_plays() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    if let Ok(list) = std::env::var("SKY_FX_MODELS") {
        for m in list.split(',') {
            let (model, seq) = match m.split_once(':') {
                Some((m, s)) => (m, Some(s)),
                None => (m, None),
            };
            let distance = std::env::var("SKY_FX_DISTANCE")
                .ok()
                .and_then(|d| d.parse().ok())
                .unwrap_or(120.0);
            play(&gpu, model, seq, 2.0, distance);
        }
        return;
    }
    // The fire in the hand, charged, and Firebolt's impact.
    let hand = play(
        &gpu,
        "meshes/magic/fireball01handeffects.nif",
        Some("mReady"),
        2.0,
        80.0,
    );
    assert!(hand > 0.005, "the hand's fire covers {:.2}%", hand * 100.0);
    let impact = play(
        &gpu,
        "meshes/effects/impacteffects/fireballimpact01.nif",
        None,
        1.0,
        200.0,
    );
    assert!(impact > 0.005, "the impact covers {:.2}%", impact * 100.0);
}

/// A placed reference rests as its model's behavior graph starts: the
/// sequences the graph names, none for the sharpening wheel.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn placed_models_rest_as_their_graphs_start() {
    let loader = ModelLoader::new(vanilla_vfs(), ModelOptions::default());
    let rest = |model: &str| -> Vec<String> {
        let loaded = loader.load(&format!("meshes/{model}.nif")).expect(model);
        let graph = loaded.effects.expect(model);
        let (playing, _) = graph.at_rest(0.0).expect(model);
        playing
            .iter()
            .map(|&s| graph.sequences[s].name.clone())
            .collect()
    };
    let wheel = "furniture/clutter/blacksmithsharpeningwheelanimating";
    assert_eq!(rest(wheel), [""; 0]);
    assert_eq!(rest("furniture/blacksmithforgemarker"), ["Wait"]);
    assert_eq!(
        rest("architecture/winterhold/winterholdsymbol02"),
        ["AnimIdle"]
    );
    assert_eq!(rest("dlc01/effects/powerwordgaan"), ["Waiting", "UVanim"]);
    assert_eq!(rest("clutter/beehive/beehive01"), ["AmIdle"]);
    // An intro that leads on by itself: the hand's loop follows it.
    let hand = loader.load("meshes/magic/healfxhand01.nif").expect("hand");
    let hand = hand.effects.expect("hand");
    let (first, _) = hand.at_rest(0.0).expect("graph");
    let (then, _) = hand.at_rest(60.0).expect("graph");
    assert_eq!(first, [hand.sequence("mIntro").expect("mIntro")]);
    assert_eq!(then, [hand.sequence("mIdle").expect("mIdle")]);
    // The waves' intro is a thirtieth of a second, beside a shader loop
    // of eight: the intro's end leads on.
    let waves = loader.load("meshes/water/dlc2oceanwavesstraight.nif");
    let waves = waves.expect("waves").effects.expect("waves");
    let (then, _) = waves.at_rest(1.0).expect("graph");
    let named = |n: &str| waves.sequence(n).expect("sequence");
    assert_eq!(then, [named("ShaderLoopIdle"), named("mLoop")]);
}

/// Placed, the sharpening wheel throws no sparks; played as an effect of
/// its own it sprays.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn an_idle_wheel_throws_no_sparks() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let wheel = "meshes/furniture/clutter/blacksmithsharpeningwheelanimating.nif";
    // The most particles drawn in a frame between 20 s and 24 s.
    let drawn = |model: &str, placed: bool| {
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        let mut scene = Scene::new(vanilla_vfs(), 4);
        let eye = Vec3::new(0.0, -200.0, 0.0);
        scene.set_animation_view(Some(eye));
        if placed {
            scene.add_instances([Instance::new(model, Mat4::IDENTITY)]);
        } else {
            scene.set_effect(1, model, Mat4::IDENTITY, None);
        }
        for _ in 0..600 {
            scene.update(&mut renderer, 64);
            if scene.wait_idle(&mut renderer, Duration::from_millis(50)) && scene.effect_count() > 0
            {
                break;
            }
        }
        assert!(scene.effect_count() > 0, "{model} plays");
        let mut most = 0;
        for f in 0..=24 * 30 {
            scene.set_animation_time(f64::from(f) / 30.0);
            scene.update(&mut renderer, 64);
            scene.wait_idle(&mut renderer, Duration::from_millis(5));
            if f >= 20 * 30 {
                most = most.max(scene.frame_plan(eye).particles.vertices.len() / 4);
            }
        }
        most
    };
    assert!(drawn(wheel, false) > 0, "the control sprays");
    assert_eq!(drawn(wheel, true), 0);
}

/// Where each emitter of the add-on model `addon` sends its particles when
/// the node `node` of a placed model names it: the direction, and the one
/// the emitter's own angles give in the node's frame alone.
fn emission(vfs: &Vfs, node: Mat4, addon: &str) -> Vec<(Vec3, Vec3)> {
    let nif = sky_nif::Nif::parse(&vfs.read(addon).expect(addon)).expect(addon);
    let graph = EffectGraph::from_nif(&nif).expect(addon);
    let pose = graph.pose(None, 0.0, Mat4::IDENTITY, Vec3::ZERO);
    let mut out = Vec::new();
    for (system, at) in &graph.systems {
        let shift = pose.world[*at] * system.frame.inverse();
        for e in &system.emitters {
            let d = emit_direction(e.declination, e.planar_angle);
            let sent = (node * shift * e.frame).transform_vector3(d);
            out.push((sent.normalize(), node.transform_vector3(d).normalize()));
        }
    }
    assert!(!out.is_empty(), "{addon} emits");
    out
}

/// An add-on model (root `BSMasterParticleSystem`) sends its particles by
/// the node that names it: the quarter turn many of them carry inside is
/// not added to it. Flames fell straight down, and the dragon's take-off
/// dust went straight up instead of out along the ground.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn addon_models_emit_along_the_node_that_names_them() {
    let vfs = vanilla_vfs();
    for (model, value, addon) in [
        ("magic/firesprayfx01", 34, "mpsflamesfire"),
        ("magic/icesprayprojectile01", 18, "mpsfrostmagicespray"),
        ("magic/fireballprojectile01", 35, "mpsfireboltfire01"),
        ("magic/magchaurusspitprojectile", 55, "mpschaurusspit"),
        (
            "effects/impacteffects/fxdragontakeoffdust",
            27,
            "mpsdragontakeoffdust",
        ),
        ("effects/ambient/fxmiststreet01", 58, "mpsmiststreet01"),
    ] {
        let path = format!("meshes/{model}.nif");
        let nif = sky_nif::Nif::parse(&vfs.read(&path).expect(&path)).expect(&path);
        let graph = EffectGraph::from_nif(&nif).expect(&path);
        let pose = graph.pose(None, 0.0, Mat4::IDENTITY, Vec3::ZERO);
        let nodes: Vec<Mat4> = graph
            .addons
            .iter()
            .filter(|a| a.1 == value)
            .map(|a| pose.world[a.0])
            .collect();
        assert!(!nodes.is_empty(), "{model} names add-on {value}");
        let mut ways = Vec::new();
        for node in nodes {
            for (sent, wanted) in emission(&vfs, node, &format!("meshes/mps/{addon}.nif")) {
                assert!(sent.distance(wanted) < 1e-3, "{model}: {sent} {wanted}");
                ways.push(sent);
            }
        }
        match value {
            // The mist leaves level, sideways from its upright node.
            58 => assert!(ways.iter().all(|w| w.z.abs() < 0.01), "{ways:?}"),
            // The dust: a ring along the ground.
            27 => assert!(ways.iter().all(|w| w.z.abs() < 0.2), "{ways:?}"),
            // A projectile or a spray flies along +Y.
            _ => assert!(ways.iter().all(|w| w.y > 0.99), "{model}: {ways:?}"),
        }
    }
}

/// The vanilla weapons whose own shapes glow play them on the actor who
/// wears them (the Ghostblade has no other shape), until taken off.
#[test]
#[ignore]
fn a_worn_weapons_glow_plays_on_its_actor() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let weapon = |model: &str| sky_render::ActorPart {
        model: format!("meshes/weapons/{model}.nif"),
        attach: sky_render::WeaponAttach::for_animation_type(1),
        ..Default::default()
    };
    let recipe = |parts| {
        // A skinned body: an actor without one is not posed.
        let mut parts: Vec<sky_render::ActorPart> = parts;
        parts.push(sky_render::ActorPart {
            model: "meshes/actors/character/character assets/malebody_1.nif".into(),
            ..Default::default()
        });
        Arc::new(sky_render::ActorRecipe {
            skeleton: "meshes/actors/character/character assets/skeleton.nif".into(),
            parts,
            ..Default::default()
        })
    };
    scene.add_instances(vec![Instance {
        model: "actors/armed".into(),
        transform: Mat4::IDENTITY,
        actor: Some(recipe(vec![
            weapon("dawnbreaker/dawnbreaker"),
            weapon("daedric/daedricsword"),
            weapon("draugr/draugrmagicsword"),
            weapon("iron/longsword"),
            // Skinned to bones of its own: a weapon is drawn at rest.
            weapon("draugr/draugrmagicbowskinned"),
        ])),
        emittance: None,
        alternate: None,
        water: None,
        still: false,
    }]);
    let mut settle = |scene: &mut Scene| {
        for _ in 0..40 {
            scene.update(&mut renderer, 64);
            scene.wait_idle(&mut renderer, Duration::from_millis(50));
        }
    };
    settle(&mut scene);
    assert_eq!(scene.effect_count(), 4);
    scene.set_actor_weapon_drawn("actors/armed", Some(0));
    settle(&mut scene);
    assert_eq!(scene.effect_count(), 4);
    scene.set_actor_recipe("actors/armed", &recipe(Vec::new()));
    settle(&mut scene);
    assert_eq!(scene.effect_count(), 0);
}

/// An actor whose gear changes while its face moves (a follower traded
/// with in conversation) has its head's shapes forked anew: the old forks
/// are numbered by the parts of the old recipe (issue #602).
#[test]
#[ignore]
fn a_change_of_gear_forks_the_face_anew() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let part = |model: &str, head| sky_render::ActorPart {
        model: format!("meshes/actors/character/character assets/{model}.nif"),
        head,
        ..Default::default()
    };
    let recipe = |parts| {
        Arc::new(sky_render::ActorRecipe {
            skeleton: "meshes/actors/character/character assets/skeleton.nif".into(),
            parts,
            face_tris: vec!["meshes/actors/character/character assets/malehead.tri".into()],
            ..Default::default()
        })
    };
    let with_head = || recipe(vec![part("malehead", true), part("malebody_1", false)]);
    scene.add_instances(vec![Instance {
        model: "actors/face".into(),
        transform: Mat4::IDENTITY,
        actor: Some(with_head()),
        emittance: None,
        alternate: None,
        water: None,
        still: false,
    }]);
    let mut settle = |scene: &mut Scene| {
        for _ in 0..40 {
            scene.update(&mut renderer, 64);
            scene.wait_idle(&mut renderer, Duration::from_millis(50));
        }
    };
    settle(&mut scene);
    scene.set_actor_face("actors/face", Some(Default::default()));
    settle(&mut scene);
    assert!(scene.actor_face_ready("actors/face"), "forked");
    scene.set_actor_recipe("actors/face", &recipe(vec![part("malebody_1", false)]));
    settle(&mut scene);
    assert!(!scene.actor_face_ready("actors/face"), "no head, no forks");
    scene.set_actor_recipe("actors/face", &with_head());
    settle(&mut scene);
    assert!(scene.actor_face_ready("actors/face"), "forked again");
}
