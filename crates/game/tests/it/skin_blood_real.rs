//! Blood on the bodies of actors, on the game's own bodies (issue #351):
//! the wound is found on the posed shapes and the decal shows there, on
//! the living and on the dead.
//!
//! `SKYRIM_DATA=... cargo test -p sky-game --test it skin_blood_real:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_game::adapt::actor_recipe;
use sky_game::impacts::Impacts;
use sky_game::setup::load_cell;
use sky_hkx::graph::ClipSample;
use sky_render::{
    ActorRecipe, ClipMix, FlyCamera, Gpu, Instance, Lighting, Offscreen, Renderer, Scene,
    ShadingSpace,
};
use sky_world::actors::resolve_appearance;

const SIZE: u32 = 640;
const KEY: &str = "actor";

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn find(
    world: &sky_world::World<'_>,
    signature: [u8; 4],
    edid: &str,
) -> sky_loadorder::GlobalFormId {
    world
        .ids_with_signature(signature)
        .into_iter()
        .find(|&id| {
            world
                .edid_of(id)
                .is_some_and(|e| e.eq_ignore_ascii_case(edid))
        })
        .unwrap_or_else(|| panic!("{edid}"))
}

/// Draws the scene seen from `eye` toward `at`, and saves it as `name`.
fn shot(
    gpu: &Gpu,
    renderer: &mut Renderer,
    scene: &Scene,
    (eye, at): (Vec3, Vec3),
    name: &str,
) -> Vec<u8> {
    let to = at - eye;
    let camera = FlyCamera {
        position: eye,
        yaw: to.y.atan2(to.x),
        pitch: (to.z / to.length()).asin(),
        ..FlyCamera::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, renderer.color_format());
    renderer.render(
        &target.view,
        (SIZE, SIZE),
        &camera,
        &Lighting::default(),
        &scene.frame_plan(eye),
        wgpu::Color::BLACK,
    );
    let pixels = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    let file = std::fs::File::create(out_dir().join(format!("{name}.png"))).expect("png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE, SIZE);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&pixels)
        .expect("png data");
    pixels
}

/// Pixels that are redder in `after` than in `before`.
fn reddened(before: &[u8], after: &[u8]) -> usize {
    let red = |p: &[u8; 4]| i32::from(p[0]) * 2 - i32::from(p[1]) - i32::from(p[2]);
    before
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b && red(b) > red(a))
        .count()
}

/// Draws `recipe` alone at the origin, loaded.
fn show(renderer: &mut Renderer, scene: &mut Scene, recipe: &ActorRecipe) {
    scene.retain_instances(|_, _| false);
    scene.add_instances([Instance {
        model: KEY.to_owned(),
        transform: Mat4::IDENTITY,
        actor: Some(Arc::new(recipe.clone())),
        alternate: None,
        water: None,
        emittance: None,
        still: false,
    }]);
    assert!(scene.wait_idle(renderer, Duration::from_secs(120)));
}

/// Poses the actor part way through a step of its walk.
fn walk(vfs: &sky_vfs::Vfs, renderer: &mut Renderer, scene: &mut Scene, recipe: &ActorRecipe) {
    let project = &recipe.animation.as_ref().expect("animated").project;
    let read = |p: &str| vfs.read(p).ok().map(|b| b.into_owned());
    let project = sky_hkx::graph::Project::load(project, &read).expect("project");
    let animation = project
        .character
        .animations
        .iter()
        .position(|a| a.to_ascii_lowercase().ends_with("mt_walkforward.hkx"))
        .expect("a walk") as u32;
    let mix = ClipMix::new(&[ClipSample {
        animation,
        time: 0.4,
        weight: 1.0,
        raw_weight: 1.0,
        mask: None,
        paced: false,
        mirrored: false,
    }]);
    // The first posing asks for the clip, the second has it.
    for _ in 0..2 {
        scene.set_actor_motion(KEY, Mat4::IDENTITY, Some(mix));
        assert!(scene.wait_idle(renderer, Duration::from_secs(120)));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn blood_shows_where_the_blow_lands_on_a_body() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let (world, vfs) = (setup.world, setup.vfs);
    let impact = Impacts::new(world.clone())
        .impact(find(&world, *b"IPCT", "WPNBlade1HandVsFleshImpact"))
        .expect("impact");
    let decal = impact.decal.as_ref().expect("a decal");
    let model = sky_render::decal::decal_key(&decal.diffuse, decal.normal.as_deref());
    let gpu = pollster::block_on(Gpu::headless()).expect("no GPU adapter");

    // A townswoman in her clothes, and a wolf.
    for (who, edid) in [("person", "Ysolda"), ("wolf", "EncWolf")] {
        let npc = find(&world, *b"NPC_", edid);
        let appearance = resolve_appearance(&*world, npc, 1).expect(edid);
        let mut recipe = actor_recipe(&appearance);
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        let mut scene = Scene::new(Arc::clone(&vfs), 4);
        show(&mut renderer, &mut scene, &recipe);
        // Struck three times from the front (actors face +y).
        let from = Vec3::new(0.0, 300.0, 0.0);
        let wound = scene.actor_wound(KEY, from, (0.5, 0.5)).expect("a wound");
        assert!((10.0..160.0).contains(&wound.point.z), "{wound:?}");
        let target = Vec3::new(0.0, 0.0, wound.point.z);
        let far = if who == "person" { 190.0 } else { 220.0 };
        let near = (wound.point + Vec3::Y * 110.0, wound.point);
        let front = (target + Vec3::new(0.0, far, 40.0), target);
        let behind = (target + Vec3::new(30.0, -far, 50.0), target);
        let name = |state: &str| format!("skin-{who}-{state}");
        let mut draw =
            |scene: &Scene, view, state: &str| shot(&gpu, &mut renderer, scene, view, &name(state));
        let clean = draw(&scene, near, "clean");
        // From the front and, for what third person shows, the back.
        let blows = [(from, 1), (-from, 4)];
        for (from, first) in blows {
            for (i, stray) in [(0.5, 0.5), (0.3, 0.3), (0.7, 0.8)].into_iter().enumerate() {
                let at = scene.actor_wound(KEY, from, stray).expect("a wound");
                let id = first + i as u64;
                scene.add_body_blood(id, KEY, &model, &at, (24.0, 24.0), id as f32);
            }
        }
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
        let mut draw =
            |scene: &Scene, view, state: &str| shot(&gpu, &mut renderer, scene, view, &name(state));
        let bloody = draw(&scene, near, "standing");
        let n = reddened(&clean, &bloody);
        println!("{who} standing: {n} pixels reddened");
        assert!(n > 200, "{who}: no blood drawn ({n})");
        draw(&scene, front, "standing-front");
        draw(&scene, behind, "standing-behind");
        if who == "person" {
            walk(&vfs, &mut renderer, &mut scene, &recipe);
            shot(&gpu, &mut renderer, &scene, front, &name("walking"));
        }
        // Dead: the same decals on the corpse.
        recipe.dead = true;
        show(&mut renderer, &mut scene, &recipe);
        // From above, both sides of the body's middle.
        let body = scene
            .actor_wound(KEY, from, (0.5, 0.5))
            .expect("a body")
            .point;
        let above = [
            (body + Vec3::new(120.0, 60.0, 110.0), body),
            (body + Vec3::new(-120.0, -60.0, 110.0), body),
        ];
        let mut draw =
            |scene: &Scene, view, state: &str| shot(&gpu, &mut renderer, scene, view, &name(state));
        let bloody = [
            draw(&scene, above[0], "dead"),
            draw(&scene, above[1], "dead-other"),
        ];
        for id in 1..=6 {
            scene.remove_body_blood(id);
        }
        let clean = [
            draw(&scene, above[0], "dead-clean"),
            draw(&scene, above[1], "dead-clean"),
        ];
        let n = reddened(&clean[0], &bloody[0]) + reddened(&clean[1], &bloody[1]);
        println!("{who} dead: {n} pixels reddened");
        assert!(n > 200, "{who}: no blood on the corpse ({n})");
    }
}
