//! Talking to people (issue #374) on the real game data: everyone in the
//! Bannered Mare shows a prompt and starts to talk, through the collision
//! world, the running AI and the posed actors of the render scene, in
//! first person and at the nearest and farthest zoom in third. Needs a
//! GPU (the poses) and the data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it talk_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_ai::{AiConfig, GameTime};
use sky_game::adapt::{EYE_HEIGHT, actor_key};
use sky_game::boot::{GameLog, boot};
use sky_game::live::{LiveAi, LiveConfig, LiveFrame};
use sky_game::names::Names;
use sky_game::physics::{PhysicsData, PhysicsSink, collision_layers, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::sink::SceneSink;
use sky_game::sky::SkyClock;
use sky_game::travel::SpaceKey;
use sky_game::view::{CameraSettings, crosshair_origin, third_person_camera};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::RecordView;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
use sky_runtime::{Approach, DefaultAction};

const DT: f32 = 1.0 / 30.0;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The camera's ray and where it looks, the player's feet at `feet`
/// looking so that the crosshair is on `target`: first person, or third
/// at `zoom` behind the body.
fn aim(
    collision: &CollisionWorld,
    settings: &CameraSettings,
    feet: Vec3,
    target: Vec3,
    zoom: Option<f32>,
) -> (Vec3, Vec3) {
    let eye = feet + Vec3::Z * EYE_HEIGHT;
    let mut origin = eye;
    let mut forward = (target - eye).normalize();
    // The camera stands off to the side: a few rounds find the look that
    // puts its centre on the target.
    for _ in 0..6 {
        let look = FlyCamera {
            position: eye,
            yaw: forward.y.atan2(forward.x),
            pitch: forward.z.asin(),
            ..FlyCamera::default()
        };
        forward = look.forward();
        origin = match zoom {
            None => eye,
            Some(z) => {
                let wall = |from: Vec3, dir: Vec3, max: f32| collision.camera_ray(from, dir, max);
                let camera = third_person_camera(&look, feet, settings, z, false, &wall);
                crosshair_origin(camera.position, eye, forward)
            }
        };
        forward = (target - origin).normalize();
    }
    (origin, forward)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn everyone_in_the_bannered_mare_shows_a_prompt_and_starts_to_talk() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = Arc::clone(&setup.world);
    let cell = setup.interior.cell;
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let settings = CameraSettings::read(&world);
    let booted = boot(
        Arc::clone(&world),
        Arc::clone(&setup.vfs),
        GameLog::new(None).expect("log"),
    )
    .expect("scripts");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(booted.runtime);
    let mut collision = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        4,
        collision_layers(&world).unwrap_or_default(),
    );
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    let mut ai = LiveAi::for_world(
        Arc::clone(&world),
        Some(sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs))),
        LiveConfig {
            ai: AiConfig::default(),
            capsule: PhysicsData::read(&world).player(),
            ..LiveConfig::default()
        },
    )
    .expect("ai");
    ai.attach(&mut host);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let player = setup.spawn.position - Vec3::Z * EYE_HEIGHT;
    let mut clock = SkyClock::new(20.0, 20.0);
    // Ninety seconds of the evening: patrons sit, the staff goes about.
    for k in 0..90 * 30 {
        clock.advance(DT);
        collision.update(Duration::from_millis(4));
        collision.set_focus(player);
        collision.step();
        let mut sink = PhysicsSink {
            scene: &mut scene,
            world: Some(&mut collision),
        };
        host.frame(
            &mut sink,
            &FrameInput {
                dt: Duration::from_secs_f32(DT),
                clock,
                player,
                yaw: 0.0,
            },
        );
        let days = host.game_days().unwrap_or(20.0 / 24.0);
        ai.update(LiveFrame {
            world: &world,
            host: Some(&mut host),
            scene: &mut scene,
            collision: Some(&mut collision),
            here: Some(SpaceKey::Interior(cell)),
            cells: &[(cell, CellKey::Interior)],
            player,
            view: Vec3::ZERO,
            dt: DT,
            time: GameTime::from_days_since_start(days),
            ground_ready: &|_| true,
        });
        if k < 30 {
            assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
            std::thread::sleep(Duration::from_millis(30));
        } else if k % 30 == 0 {
            scene.update(&mut renderer, usize::MAX);
        }
    }
    assert!(collision.settle(Duration::from_secs(120)));
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));

    let people: Vec<GlobalFormId> = ai
        .driver
        .ai
        .actors()
        .iter()
        .map(|a| a.reference)
        .filter(|&r| host.is_shown(r) && !host.runtime().is_some_and(|rt| rt.is_dead(r)))
        .collect();
    assert!(people.len() >= 6, "{} in the inn", people.len());
    let mut failed = Vec::new();
    for &who in &people {
        let base = host.base_of(who).expect("a base");
        let name = names.full(&world, base).unwrap_or_default();
        let pose = scene.actor_pose(&actor_key(who)).expect("posed");
        let chest = pose.get("npc spine2 [spn2]").expect("chest");
        let target = chest.w_axis.truncate();
        let feet = ai.driver.ai.actor(who).expect("running").feet();
        let furniture = SceneSink::actor_pose(&scene, &actor_key(who))
            .and_then(|p| p.get("npc pelvis [pelv]"))
            .map_or(0.0, |m| m.w_axis.z - feet.z);
        eprintln!(
            "{name:?} {:08x}: pelvis {furniture:.0} over the feet",
            who.local_id()
        );
        for (view, zoom) in [("first", None), ("near", Some(0.0)), ("far", Some(1.0))] {
            // Someone, a counter or a wall may be on one side: around them.
            let seen = (0..16).find_map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                let stand = target.truncate() + glam::Vec2::new(a.cos(), a.sin()) * 90.0;
                let stand = stand.extend(target.z - 90.0);
                let (origin, forward) = aim(&collision, &settings, stand, target, zoom);
                let p = host.prompt_with(origin, forward, &scene, &collision, &world, &names)?;
                (p.target == who).then_some((p.text, origin, forward))
            });
            let Some((text, origin, forward)) = seen else {
                failed.push(format!("{name} ({view}): no prompt"));
                continue;
            };
            if !text.starts_with("Talk") {
                failed.push(format!("{name} ({view}): {text:?}"));
                continue;
            }
            let a = host
                .activate_with(origin, forward, &scene, &collision)
                .expect("activates");
            let rt = host.runtime_mut().expect("runtime");
            assert_eq!((a.target, a.action), (who, DefaultAction::Talk), "{name}");
            assert_eq!(rt.approach(who), Some(Approach::Talk), "{name}");
            if rt.dialogue_start(who).is_empty() {
                failed.push(format!("{name} ({view}): says nothing"));
            }
            rt.dialogue_close(who);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// "Allow PC Dialogue" is what people's races have and beasts' have not.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_vanilla_races_that_allow_the_player_s_dialogue_are_people_s() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = &setup.world;
    let mut talk = std::collections::BTreeMap::new();
    for id in world.ids_with_signature(*b"RACE") {
        let race = world.with_record(id, |info, body| {
            let r = sky_records::actors::Race::decode(body, info.localized).ok()?;
            Some((r.edid.into_owned(), r.data?.flags))
        });
        if let Some(Ok(Some((edid, flags)))) = race {
            talk.insert(edid, (flags & 0x0020_0000 != 0, flags & 0x0080_0000 != 0));
        }
    }
    for (race, (dialogue, pickpocket)) in &talk {
        eprintln!("{race}: talk {dialogue}, pickpocket {pickpocket}");
    }
    for race in [
        "NordRace",
        "ImperialRace",
        "RedguardRace",
        "BretonRace",
        "DarkElfRace",
        "HighElfRace",
        "WoodElfRace",
        "OrcRace",
        "KhajiitRace",
        "ArgonianRace",
        "ElderRace",
        "NordRaceChild",
    ] {
        assert_eq!(talk.get(race).map(|t| t.0), Some(true), "{race}");
    }
    for race in ["WolfRace", "ChickenRace", "MudcrabRace", "SkeeverRace"] {
        assert_eq!(talk.get(race), Some(&(false, false)), "{race}");
    }
}
