//! The arrow on the string: shown from the graph's `arrowAttach` to its
//! `arrowRelease` or `arrowDetach`; and the quiver on the back.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Mat4;
use sky_game::animation::vfs_projects;
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_render::{
    ActorPart, ActorRecipe, Ammunition, BonePose, ClipMix, Gpu, Instance, Offscreen, Renderer,
    Scene, ShadingSpace, WeaponAttach,
};
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;

fn projects() -> Option<[Arc<sky_hkx::graph::Project>; 2]> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let archives = [
        "Skyrim - Meshes0.bsa",
        "Skyrim - Meshes1.bsa",
        "Skyrim - Animations.bsa",
        "Skyrim - Misc.bsa",
        "Update.bsa",
    ];
    let v = Vfs::builder()
        .archives(
            archives
                .map(|n| data.join(n))
                .into_iter()
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let load = vfs_projects(Arc::new(v));
    Some([
        load("meshes/actors/character/defaultmale.hkx").expect("third"),
        load(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first"),
    ])
}

/// Runs `seconds` of standing.
fn stand(g: &mut PlayerGraph, f: &PlayerFrame, seconds: f32) {
    for _ in 0..(seconds / DT) as usize {
        g.update(f, DT);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_is_on_the_string_from_the_draw_to_the_shot() {
    let Some([third, first]) = projects() else {
        return;
    };
    for (view, mut g) in [
        ("third", PlayerGraph::new(third)),
        ("first", PlayerGraph::first_person(first)),
    ] {
        let mut f = PlayerFrame {
            grounded: true,
            drawn: Some(Hands { right: 7, left: 0 }),
            ..PlayerFrame::default()
        };
        stand(&mut g, &f, 2.0);
        assert!(
            !g.mix().nocked(),
            "{view}: drawn bow, nothing on the string"
        );
        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 0.1);
        assert!(!g.mix().nocked(), "{view}: not taken from the quiver yet");
        stand(&mut g, &f, 2.0);
        assert!(g.mix().nocked(), "{view}: at full draw");
        g.act(PlayerAct::BowRelease);
        stand(&mut g, &f, 0.3);
        assert!(!g.mix().nocked(), "{view}: shot");
        stand(&mut g, &f, 3.0);

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        assert!(g.mix().nocked());
        g.act(PlayerAct::BowCancel);
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: the draw called off");

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        g.send_event("staggerStart");
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: staggered out of the draw");

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        f.drawn = None;
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: put away");

        f.drawn = Some(Hands { right: 12, left: 0 });
        stand(&mut g, &f, 4.0);
        assert!(g.mix().nocked(), "{view}: a crossbow is equipped loaded");
        g.act(PlayerAct::BowDraw { crossbow: true });
        stand(&mut g, &f, 1.0);
        g.act(PlayerAct::BowRelease);
        stand(&mut g, &f, 0.2);
        assert!(!g.mix().nocked(), "{view}: the bolt is shot");
        stand(&mut g, &f, 4.0);
        assert!(g.mix().nocked(), "{view}: reloaded");
    }
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_quiver_is_on_the_back_and_the_arrow_in_the_hand_only_nocked() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let archives = [
        "Skyrim - Meshes0.bsa",
        "Skyrim - Meshes1.bsa",
        "Skyrim - Textures0.bsa",
    ];
    let v = Vfs::builder()
        .archives(archives.map(|n| data.join(n)))
        .build()
        .expect("vfs");
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(Arc::new(v), 4);
    let part = |model: &str| ActorPart {
        model: model.to_owned(),
        ..ActorPart::default()
    };
    let bow = ActorPart {
        attach: WeaponAttach::for_animation_type(7),
        ..part("meshes/weapons/wooden/woodenbow.nif")
    };
    let arrow = ActorPart {
        ammo: Some(Ammunition::Arrows),
        ..part("meshes/weapons/iron/ironarrow.nif")
    };
    // A skinned part: only such an actor is posed.
    let hands = part("meshes/actors/character/character assets/malehands_1.nif");
    let skeleton = |view: &str| format!("meshes/actors/{view}/skeleton.nif");
    let actor = |key: &str, view: &str, view_model: bool| Instance {
        alternate: None,
        water: None,
        model: key.to_owned(),
        transform: Mat4::IDENTITY,
        emittance: None,
        actor: Some(Arc::new(ActorRecipe {
            skeleton: skeleton(view),
            parts: vec![hands.clone(), bow.clone(), arrow.clone()],
            view_model,
            ..ActorRecipe::default()
        })),
        still: false,
    };
    // Bolts: the quiver alone, nothing on the crossbow.
    let mut bolts = actor("actors/b", "character/character assets", false);
    bolts.actor = Some(Arc::new(ActorRecipe {
        skeleton: skeleton("character/character assets"),
        parts: vec![
            hands.clone(),
            ActorPart {
                ammo: Some(Ammunition::QuiverOnly),
                ..part("meshes/dlc01/weapons/crossbow/steelbolt.nif")
            },
        ],
        ..ActorRecipe::default()
    }));
    scene.add_instances([
        actor("actors/a", "character/character assets", false),
        actor("actors/v", "character/_1stperson", true),
        bolts,
    ]);
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    scene.update(&mut renderer, 0);
    // The bow, the quiver's six shapes and the arrow.
    let shown = |scene: &Scene, key: &str| {
        let hung = scene.actor_hung(key);
        assert_eq!(hung.len(), 8, "{hung:?}");
        let on = |node: &str| (hung.iter()).filter(|n| n.as_deref() == Some(node)).count();
        (on("weaponbow"), on("shield"), on("quiver"), on("weapon"))
    };
    assert_eq!(shown(&scene, "actors/a"), (1, 0, 6, 0), "sheathed");
    assert_eq!(shown(&scene, "actors/v"), (1, 0, 0, 0), "first person");
    let mix = |nocked| Some(ClipMix::default().with_nocked(nocked));
    scene.set_actor_motion("actors/b", Mat4::IDENTITY, mix(true));
    scene.set_actor_weapon_drawn("actors/b", Some(1));
    let hung = scene.actor_hung("actors/b");
    let quivered = hung.iter().filter(|n| n.as_deref() == Some("quiver"));
    assert_eq!((hung.len(), quivered.count()), (6, 5), "{hung:?}");
    for key in ["actors/a", "actors/v"] {
        let quiver = if key == "actors/a" { 6 } else { 0 };
        scene.set_actor_motion(key, Mat4::IDENTITY, mix(true));
        assert_eq!(shown(&scene, key).3, 0, "no arrow with the bow away");
        scene.set_actor_weapon_drawn(key, Some(1));
        assert_eq!(shown(&scene, key), (0, 1, quiver, 1), "nocked");
        scene.set_actor_motion(key, Mat4::IDENTITY, mix(false));
        assert_eq!(shown(&scene, key), (0, 1, quiver, 0), "shot");
        scene.set_actor_motion(key, Mat4::IDENTITY, mix(true));
        scene.set_ragdoll(key, Some(BonePose::default()));
        assert_eq!(shown(&scene, key).3, 0, "limp");
        scene.set_ragdoll(key, None);
        assert_eq!(shown(&scene, key).3, 1, "up again");
        scene.set_actor_weapon_drawn(key, Some(0));
        assert_eq!(shown(&scene, key).3, 0, "another weapon in hand");
    }
    // Redressed with the arrow on the string: it stays there.
    scene.set_actor_weapon_drawn("actors/a", Some(1));
    scene.set_actor_motion("actors/a", Mat4::IDENTITY, mix(true));
    let again = actor("actors/a", "character/character assets", false);
    scene.set_actor_recipe("actors/a", &again.actor.unwrap());
    scene.update(&mut renderer, 0);
    assert_eq!(shown(&scene, "actors/a").3, 1, "redressed");
    // A model with no quiver node is all on the back; a skeleton without
    // the node draws none of it; a missing model is nothing.
    let odd = |model: &str| ActorPart {
        ammo: Some(Ammunition::Arrows),
        ..part(model)
    };
    for (key, skel, model) in [
        (
            "actors/s",
            "character/character assets",
            "meshes/dlc01/weapons/elderscroll/elderscrollback.nif",
        ),
        (
            "actors/w",
            "canine/character assets wolf",
            "meshes/weapons/iron/ironarrow.nif",
        ),
        ("actors/m", "character/character assets", "meshes/gone.nif"),
    ] {
        let mut i = actor(key, skel, false);
        let body = if key == "actors/w" {
            part("meshes/actors/canine/character assets wolf/wolf.nif")
        } else {
            hands.clone()
        };
        i.actor = Some(Arc::new(ActorRecipe {
            skeleton: skeleton(skel),
            parts: vec![body, odd(model)],
            ..ActorRecipe::default()
        }));
        scene.add_instances([i]);
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(60)));
        scene.update(&mut renderer, 0);
        scene.set_actor_weapon_drawn(key, Some(1));
        scene.set_actor_motion(key, Mat4::IDENTITY, mix(true));
        let hung = scene.actor_hung(key);
        match key {
            "actors/s" => assert_eq!(hung, [Some("quiver".to_owned())]),
            "actors/w" => assert!(!hung.is_empty() && hung.iter().all(Option::is_none)),
            _ => assert!(hung.is_empty(), "{hung:?}"),
        }
    }
}
