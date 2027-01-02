//! The wound of a blow on the game's own bodies as they are posed
//! (issue #351).
//!
//! `SKYRIM_DATA=... cargo test -p sky-game --test it wound_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_game::adapt::actor_recipe;
use sky_game::setup::load_cell;
use sky_render::{Gpu, Instance, Offscreen, Renderer, Scene, ShadingSpace};
use sky_world::actors::resolve_appearance;

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn a_blow_lands_on_the_body_as_it_is_posed() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let (world, vfs) = (setup.world, setup.vfs);
    let npc = |edid: &str| {
        world
            .ids_with_signature(*b"NPC_")
            .into_iter()
            .find(|&id| {
                world
                    .edid_of(id)
                    .is_some_and(|e| e.eq_ignore_ascii_case(edid))
            })
            .unwrap_or_else(|| panic!("{edid}"))
    };
    let gpu = pollster::block_on(Gpu::headless()).expect("no GPU adapter");
    // The height of the wound, standing and dead.
    for (edid, standing, dead) in [
        ("Ysolda", 70.0..100.0, 0.0..40.0),
        ("EncWolf", 30.0..70.0, 0.0..50.0),
    ] {
        let appearance = resolve_appearance(&*world, npc(edid), 1).expect(edid);
        let mut recipe = actor_recipe(&appearance);
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        let mut scene = Scene::new(Arc::clone(&vfs), 4);
        for (is_dead, height) in [(false, standing), (true, dead)] {
            recipe.dead = is_dead;
            scene.retain_instances(|_, _| false);
            scene.add_instances([Instance {
                model: "actor".to_owned(),
                transform: Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0)),
                actor: Some(Arc::new(recipe.clone())),
                alternate: None,
                water: None,
                emittance: None,
                still: false,
            }]);
            assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
            let from = Vec3::new(1000.0, 300.0, 0.0);
            let wound = scene
                .actor_wound("actor", from, (0.5, 0.5))
                .expect("a wound on the body")
                .point;
            println!("{edid}, dead {is_dead}: {wound}");
            assert!(height.contains(&wound.z), "{edid}, dead {is_dead}: {wound}");
            assert!((wound.x - 1000.0).abs() < 80.0, "where it is placed");
        }
        assert_eq!(scene.actor_wound("nobody", Vec3::ZERO, (0.5, 0.5)), None);
    }
}
