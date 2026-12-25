//! The first person view model on the vanilla data: its skeleton, the
//! arms of every playable race, the first person models of the playable
//! armor, the first person behavior project, and the camera settings;
//! never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it first_person_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::animation::vfs_projects;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::player::Act;
use sky_game::player_body::{CAMERA_NODE, VIEW_MODEL_KEY};
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::actors::{
    ActorRecords, AppearanceOptions, FIRST_PERSON_BEHAVIOR, FIRST_PERSON_SKELETON, Form, NpcInfo,
    PartKind, resolve_appearance_with,
};

use crate::common::Headless;

fn data() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn vfs(data: &std::path::Path) -> Arc<Vfs> {
    Arc::new(
        Vfs::builder()
            .archives(
                [
                    "Skyrim - Meshes0.bsa",
                    "Skyrim - Meshes1.bsa",
                    "Skyrim - Animations.bsa",
                    "Skyrim - Misc.bsa",
                    "Update.bsa",
                ]
                .iter()
                .map(|n| data.join(n))
                .filter(|p| p.exists()),
            )
            .build()
            .expect("vfs"),
    )
}

const PLAYABLE: [&str; 10] = [
    "NordRace",
    "ImperialRace",
    "BretonRace",
    "RedguardRace",
    "HighElfRace",
    "DarkElfRace",
    "WoodElfRace",
    "OrcRace",
    "KhajiitRace",
    "ArgonianRace",
];

/// The playable races and their vampire forms, by `EDID`.
fn playable_races(world: &World<'_>) -> Vec<(String, GlobalFormId)> {
    let mut out: Vec<(String, GlobalFormId)> = world
        .ids_with_signature(*b"RACE")
        .into_iter()
        .filter_map(|id| Some((world.edid_of(id)?, id)))
        .filter(|(e, _)| {
            PLAYABLE.iter().any(|p| {
                e.eq_ignore_ascii_case(p) || e.eq_ignore_ascii_case(&format!("{p}Vampire"))
            })
        })
        .collect();
    out.sort();
    out
}

/// The world, with one more NPC: a naked one of a given race and sex.
struct WithNpc<'a> {
    world: &'a World<'a>,
    npc: NpcInfo,
}

const FAKE: GlobalFormId = GlobalFormId(0xFE00_0001);

impl ActorRecords for WithNpc<'_> {
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        if id == FAKE {
            return Some(Form::Npc(self.npc.clone()));
        }
        self.world.form(id)
    }
    fn exists(&self, path: &str) -> bool {
        self.world.exists(path)
    }
}

/// Every playable race, male and female, has first person arms: the
/// skin's addons give first-person models that exist, on the
/// `_1stperson` skeleton, and no head.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_playable_race_has_first_person_arms() {
    let Some(dir) = data() else { return };
    let world = World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world");
    let v = vfs(&dir);
    assert!(v.exists(FIRST_PERSON_SKELETON), "{FIRST_PERSON_SKELETON}");
    let skel = sky_render::skin::Skeleton::from_nif_bytes(&v.read(FIRST_PERSON_SKELETON).unwrap())
        .expect("the first person skeleton");
    for node in [
        sky_game::player_body::CAMERA_NODE,
        "weapon",
        "shield",
        "npc r hand [rhnd]",
    ] {
        assert!(skel.bones.contains_key(node), "no {node} in the skeleton");
    }
    let cam = skel.bones[sky_game::player_body::CAMERA_NODE].w_axis;
    println!("camera node at rest: {cam}");
    let races = playable_races(&world);
    assert_eq!(races.len(), 20, "{races:?}");
    let opts = AppearanceOptions {
        worn: Some(Vec::new()),
        first_person: true,
        ..AppearanceOptions::default()
    };
    for (edid, race) in &races {
        for female in [false, true] {
            let db = WithNpc {
                world: &world,
                npc: NpcInfo {
                    race: Some(*race),
                    female,
                    height: 1.0,
                    weight: 50.0,
                    ..NpcInfo::default()
                },
            };
            let a = resolve_appearance_with(&db, FAKE, 0, &opts).expect("appearance");
            assert_eq!(a.skeleton, FIRST_PERSON_SKELETON);
            assert_eq!(a.behavior.as_deref(), Some(FIRST_PERSON_BEHAVIOR));
            assert!(a.parts.iter().all(|p| p.kind == PartKind::Skin), "{edid}");
            let models: Vec<&str> = a.parts.iter().map(|p| p.model.as_str()).collect();
            println!("{edid} female={female}: {models:?}");
            assert!(!models.is_empty(), "{edid} female={female}: no arms");
            for p in &a.parts {
                let on_disk = if p.weighted {
                    sky_render::skin::weight_sibling(&p.model)
                        .map_or(p.model.clone(), |(other, _)| other)
                } else {
                    p.model.clone()
                };
                assert!(
                    v.exists(&p.model) || v.exists(&on_disk),
                    "{edid}: {} missing",
                    p.model
                );
            }
            assert!(
                models.iter().any(|m| m.contains("hand")),
                "{edid} female={female}: no hands in {models:?}"
            );
        }
    }
}

/// Character creation's races are the playable ones, and each, male and
/// female, in place of the player's record gives a whole body: skeleton,
/// behavior, and head, torso and hands that exist.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_race_character_creation_offers_has_a_drawn_body() {
    let Some(dir) = data() else { return };
    let world = Arc::new(World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world"));
    let v = vfs(&dir);
    let rt = sky_runtime::Runtime::new(
        world.clone(),
        sky_papyrus::MemorySource::default(),
        sky_papyrus::MemoryLog::default(),
    );
    let mut offered: Vec<String> = rt
        .playable_races()
        .into_iter()
        .filter_map(|r| world.edid_of(r))
        .collect();
    offered.sort();
    let mut vanilla = PLAYABLE.map(str::to_owned);
    vanilla.sort();
    assert_eq!(offered, vanilla);
    for race in rt.playable_races() {
        for female in [false, true] {
            let opts = AppearanceOptions {
                look: Some((race, female)),
                ..AppearanceOptions::default()
            };
            let base = GlobalFormId::new(0, sky_game::player_body::PLAYER_BASE);
            let a = world
                .actor_appearance_with(base, base, &opts)
                .expect("appearance");
            assert_eq!((a.race, a.female), (race, female));
            assert!(a.behavior.is_some(), "{race:?}");
            for kind in [PartKind::Head, PartKind::Skin] {
                assert!(a.parts.iter().any(|p| p.kind == kind), "{race:?} {female}");
            }
            for p in &a.parts {
                let other = p
                    .weighted
                    .then(|| sky_render::skin::weight_sibling(&p.model))
                    .flatten();
                assert!(
                    world.exists(&p.model) || other.is_some_and(|(o, _)| world.exists(&o)),
                    "{race:?} {female}: {} missing",
                    p.model
                );
            }
            v.read(&a.skeleton).expect("skeleton");
        }
    }
}

/// The vanilla addons with no first person model to draw: one whose
/// file is not in the archives, the Jarl clothes' torsos (no first-person
/// model) and the Companions' gauntlets (no first-person model, and
/// slots past the hands and forearms).
const VANILLA_GAPS: [&str; 5] = [
    "ThievesGuildVariantCuirassAA",
    "YarlTorso01AA",
    "YarlTorso01_var1AA",
    "YarlTorso01_var2AA",
    "WolfGlovesAA",
];

/// Every playable armor that covers the body, the hands or the forearms
/// (slots 32, 33, 34) resolves a first person model for the playable
/// races: an addon's own (`MOD4`), else its third-person one (vanilla
/// gauntlets have no first-person model), and the file exists, but for
/// [`VANILLA_GAPS`].
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_playable_arm_addon_has_a_first_person_model() {
    let Some(dir) = data() else { return };
    let world = World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world");
    let v = vfs(&dir);
    let mut races: Vec<GlobalFormId> = playable_races(&world).into_iter().map(|r| r.1).collect();
    races.extend(
        world
            .ids_with_signature(*b"RACE")
            .into_iter()
            .filter(|&r| world.edid_of(r).as_deref() == Some("DefaultRace")),
    );
    const ARMS: u32 = (1 << 2) | (1 << 3) | (1 << 4);
    let (mut checked, mut missing, mut own) = (0, Vec::new(), 0);
    for armor in world.ids_with_signature(*b"ARMO") {
        if !world.item_info(armor).is_some_and(|i| i.playable) {
            continue;
        }
        let Some(Form::Armor(a)) = world.form(armor) else {
            continue;
        };
        if a.slots & ARMS == 0 {
            continue;
        }
        // Some armors draw the first person model from an addon of its
        // own (no third-person model): any addon of the armor counts.
        let mut names = Vec::new();
        let mut ok = false;
        for addon in &a.addons {
            let Some(Form::Addon(aa)) = world.form(*addon) else {
                continue;
            };
            let fits = aa.race.is_some_and(|r| races.contains(&r))
                || aa.additional_races.iter().any(|r| races.contains(r));
            if aa.slots & ARMS == 0 || !fits {
                continue;
            }
            names.push(world.edid_of(*addon).unwrap_or_default());
            // Without a first-person model the third-person one is worn
            // on the hands and forearms.
            let fallback = aa.slots & !sky_world::actors::FIRST_PERSON_FALLBACK_SLOTS == 0;
            let model = aa.first_person[0]
                .as_ref()
                .or(aa.models[0].as_ref().filter(|_| fallback));
            ok |= model.is_some_and(|m| {
                v.exists(m)
                    || sky_render::skin::weight_sibling(m).is_some_and(|(o, _)| v.exists(&o))
            });
            own += usize::from(aa.first_person[0].is_some());
        }
        if names.is_empty() {
            continue;
        }
        checked += 1;
        if !ok && !names.iter().all(|n| VANILLA_GAPS.contains(&n.as_str())) {
            missing.push(format!(
                "{}: {names:?}",
                world.edid_of(armor).unwrap_or_default()
            ));
        }
    }
    println!("{checked} armors checked, {own} addons with a first person model of their own");
    for m in &missing {
        println!("missing: {m}");
    }
    assert!(checked > 300, "only {checked}");
    assert!(
        missing.is_empty(),
        "{} without a first person model",
        missing.len()
    );
}

/// The first person project loads, knows the player's events, and plays
/// a sword drawn and swung.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_first_person_project_plays_a_drawn_sword_and_a_swing() {
    let Some(dir) = data() else { return };
    let v = vfs(&dir);
    let p = vfs_projects(Arc::clone(&v))(FIRST_PERSON_BEHAVIOR).expect("the first person project");
    println!(
        "{}: rig {}, {} animations, {} events",
        p.character.behavior,
        p.rig_path(),
        p.character.animations.len(),
        p.events.len()
    );
    for e in [
        "WeapEquip",
        "Unequip",
        "attackStart",
        "BeginCastRight",
        "blockStart",
        "JumpStandingStart",
        "IdleChairFrontEnter",
    ] {
        println!("{e}: {}", p.event(e).is_some());
    }
    for e in ["WeapEquip", "attackStart", "BeginCastRight"] {
        assert!(p.event(e).is_some(), "no {e}");
    }
    // The renderer's rest clip (what an actor is posed with before its
    // graph's clips load) is a first person one.
    let read = |path: &str| v.read(path).ok().map(|b| b.to_vec());
    let rig =
        sky_render::anim::RigProject::load(FIRST_PERSON_BEHAVIOR, &read).expect("rig project");
    let idle = rig.idle_path().expect("a rest clip");
    println!("rest clip: {idle}");
    assert!(v.exists(&idle), "{idle}");
    let mut g = PlayerGraph::first_person(Arc::clone(&p));
    let mut f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    for _ in 0..30 {
        g.update(&f, 1.0 / 30.0);
    }
    f.drawn = Some(Hands { right: 2, left: 0 });
    for _ in 0..60 {
        g.update(&f, 1.0 / 30.0);
    }
    let drawn = g.states();
    println!("drawn: {drawn:?}");
    g.act(PlayerAct::Attack {
        swing: sky_game::combat::Swing::Right,
        power: false,
    });
    let mut swung = Vec::new();
    for _ in 0..10 {
        g.update(&f, 1.0 / 30.0);
        swung.extend(g.clips().iter().map(|c| {
            p.character
                .animations
                .get(c.animation as usize)
                .cloned()
                .unwrap_or_default()
        }));
    }
    println!("swing clips: {swung:?}");
    assert!(
        swung
            .iter()
            .any(|c| c.to_ascii_lowercase().contains("attack")),
        "no attack clip: {swung:?}"
    );
}

/// The camera settings the load order sets.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_camera_settings_are_read() {
    let Some(dir) = data() else { return };
    let world = World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world");
    let values = sky_world::settings::float_settings(&world, &sky_game::view::SETTING_NAMES);
    for (n, v) in sky_game::view::SETTING_NAMES.iter().zip(&values) {
        println!("{n}: {v:?}");
    }
    let s = sky_game::view::CameraSettings::read(&world);
    println!("{s:?}");
    assert!(s.max_distance >= s.min_distance);
}

/// The vanilla first person idles hold the hands where the view model's
/// frustum (`fDefault1stPersonFOV`, a 16:9 screen) shows them, looking
/// level: the fists and the spell hands on screen, the one-handed idle's
/// hands and grip just below the bottom edge (the forearm and the blade
/// come up into view; the hand itself is not in it, as in the game, where
/// the sword's hilt sits at the bottom of the screen). The camera node is not animated by them, and
/// sits on the look node the graph's pitch twist turns
/// (`LookNodeRotateModifierFixed`), so the arms keep these places at any
/// pitch.
///
/// TODO(unverified): the 80 degrees of `fDefault1stPersonFOV` (read as
/// the horizontal angle at 4:3) is the community's `Skyrim.ini` default,
/// not a value in `Skyrim.esm` (the setting is in none of the load
/// order's `GMST`s: the first test above prints `None`), and no public
/// document consulted here states how the game reads it. What the
/// vanilla idles show is that it is wide: at 65 degrees the spell hands
/// (y -0.86 at 80) fall under the bottom edge (-1.13), and at 100 the
/// sword's grip (-1.08 at 80) comes into view (-0.76); only fields of
/// view near 80 give the layout the idles were authored for.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_vanilla_idles_hold_the_hands_in_view() {
    let Some(dir) = data() else { return };
    let v = vfs(&dir);
    let rig = v
        .read("meshes/actors/character/_1stperson/characterassets/skeletonfirst.hkx")
        .expect("the first person rig");
    let pf = sky_hkx::Packfile::parse(&rig).expect("rig packfile");
    let skeleton = sky_hkx::AnimationContainer::read(&pf)
        .expect("rig")
        .skeletons
        .remove(0);
    let bone = |name: &str| {
        skeleton
            .bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let (look, camera) = (bone("NPC LookNode [Look]"), bone("Camera1st [Cam1]"));
    let (right, left) = (bone("NPC R Hand [RHnd]"), bone("NPC L Hand [LHnd]"));
    hands_in_view(
        &v,
        &skeleton,
        [look, camera, right, left],
        bone("Weapon"),
        sky_game::view::DEFAULT_VIEW_MODEL_FOV,
    );
}

/// [`the_vanilla_idles_hold_the_hands_in_view`] at one field of view.
fn hands_in_view(
    v: &Vfs,
    skeleton: &sky_hkx::Skeleton,
    [look, camera, right, left]: [usize; 4],
    weapon: usize,
    degrees: f32,
) {
    use glam::{Mat4, Quat, Vec3};
    let half = sky_game::view::vertical_fov(degrees) * 0.5;
    let (tan_v, tan_h) = (half.tan(), half.tan() * 16.0 / 9.0);
    // Where on the screen (-1..1 each way) a point in front of the camera
    // node lands, looking level along +y.
    let screen = |p: Vec3, cam: Vec3| {
        let d = p - cam;
        (d.x / d.y / tan_h, d.z / d.y / tan_v, d.y)
    };
    for (clip, hands) in [
        ("h2h_idle", [true, true]),
        ("mlh_idle", [false, true]),
        ("mrh_idle", [true, false]),
        ("1hm_idle", [false, false]),
    ] {
        let path = format!("meshes/actors/character/_1stperson/animations/{clip}.hkx");
        let bytes = v.read(&path).expect("clip");
        let pf = sky_hkx::Packfile::parse(&bytes).expect("clip packfile");
        let c = sky_hkx::AnimationContainer::read(&pf).expect("clip");
        let (mut tracks, mut pose) = (Vec::new(), Vec::new());
        skeleton.pose(
            &c.animations[0],
            &c.bindings[0],
            0.0,
            &mut tracks,
            &mut pose,
        );
        let mut model = vec![Mat4::IDENTITY; pose.len()];
        for (i, q) in pose.iter().enumerate() {
            let local = Mat4::from_scale_rotation_translation(
                Vec3::from(q.scale),
                Quat::from_array(q.rotation),
                Vec3::from(q.translation),
            );
            model[i] = match skeleton.bones[i].parent {
                Some(p) => model[p] * local,
                None => local,
            };
        }
        let at = |b: usize| model[b].w_axis.truncate();
        let cam = at(camera);
        assert!(
            cam.distance(Vec3::new(0.0, 0.0, 120.5)) < 0.1,
            "{clip}: {cam}"
        );
        assert!(
            at(look).distance(cam) < 0.1,
            "{clip}: the look node is on the camera"
        );
        let r = screen(at(right), cam);
        let l = screen(at(left), cam);
        println!(
            "{degrees} deg {clip}: right hand {} -> {r:.2?}, left hand {} -> {l:.2?}",
            at(right),
            at(left)
        );
        for (shown, (x, y, depth), what) in [(hands[0], r, "right"), (hands[1], l, "left")] {
            if shown {
                // Well inside the screen, not on its edge.
                assert!(
                    depth > 0.0 && x.abs() < 0.9 && (-0.95..0.0).contains(&y),
                    "{clip}: the {what} hand is off screen: {x} {y}"
                );
            } else if clip == "1hm_idle" {
                // The hands under the bottom edge, the grip with them.
                assert!(y < -1.0, "{clip}: the {what} hand is in view: {x} {y}");
            }
        }
        if clip == "1hm_idle" {
            let grip = screen(at(weapon), cam);
            println!("{degrees} deg {clip}: grip -> {grip:.2?}");
            assert!(
                (-1.3..-1.0).contains(&grip.1) && grip.0.abs() < 0.9,
                "{clip}: grip {grip:?}"
            );
        }
    }
}

/// The morphed shapes of the model at `path` (a `_0` or `_1` file) moved
/// all the way to its sibling: each shape's indices, its places and the
/// angle of each normal from the file's own, as cosines.
fn morphed_whole(v: &Vfs, path: &str) -> Vec<(Vec<u32>, Vec<glam::Vec3>, Vec<f32>)> {
    let load = |p: &str| {
        let bytes = v.read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
        sky_render::Model::from_nif_bytes(&bytes).unwrap_or_else(|e| panic!("{p}: {e}"))
    };
    let (other, heavy) = sky_render::skin::weight_sibling(path).expect("a weighted path");
    let mut model = load(path);
    assert!(model.set_weight_sibling(&load(&other), heavy) > 0, "{path}");
    model
        .shapes
        .iter()
        .filter_map(|s| Some((s, s.skin.as_ref()?)))
        .map(|(s, skin)| {
            let indices = match &s.mesh.indices {
                sky_render::mesh::Indices::U16(i) => i.iter().map(|&i| u32::from(i)).collect(),
                sky_render::mesh::Indices::U32(i) => i.clone(),
            };
            let (mut places, mut turns) = (Vec::new(), Vec::new());
            for (v, m) in s.mesh.vertices.iter().zip(&skin.vertices) {
                places.push(glam::Vec3::from(v.position) + glam::Vec3::from(m.morph));
                let n = glam::Vec3::from(v.normal);
                turns.push((n + m.morph_directions().0).normalize_or_zero().dot(n));
            }
            (indices, places, turns)
        })
        .collect()
}

/// The first person torsos whose two weight files hold their vertices in
/// different orders are whole at the far end of the morph: no triangle
/// edge longer than 15 units. The files' own longest are 4.46 and 10.36;
/// paired by number the morphed ones reach 39.5 and 37.0.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn reordered_first_person_torsos_morph_whole() {
    let Some(dir) = data() else { return };
    let v = vfs(&dir);
    for path in [
        "meshes/clothes/beggarclothes/1stpersontorsom_0.nif",
        "meshes/clothes/thalmor/1stpersonthalmorrobesm_1.nif",
    ] {
        let longest = morphed_whole(&v, path)
            .iter()
            .flat_map(|(indices, places, _)| {
                indices.as_chunks::<3>().0.iter().flat_map(|t| {
                    [(0, 1), (1, 2), (2, 0)]
                        .map(|(a, b)| places[t[a] as usize].distance(places[t[b] as usize]))
                })
            })
            .fold(0.0, f32::max);
        println!("{path}: longest edge {longest}");
        assert!(longest < 15.0, "{path}: an edge of {longest}");
    }
}

/// Doubled cloth (the steel cuirass) keeps each side to itself: no normal
/// turns by more than 90 degrees over the morph.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_reordered_cuirass_keeps_its_two_sides_apart() {
    let Some(dir) = data() else { return };
    let v = vfs(&dir);
    let path = "meshes/armor/steel/1stpersoncuirass_1.nif";
    let turned = morphed_whole(&v, path)
        .iter()
        .flat_map(|(_, _, turns)| turns)
        .filter(|&&c| c < 0.0)
        .count();
    assert_eq!(turned, 0, "{path}: normals turned over");
}

/// Issue #525, point 16: the first person view goes down with the view
/// model's camera node (which the sneaking clips hold low), the arms
/// keeping their place before it; `camera()`, which the feet are taken
/// from, stays, and third person is as before.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_session_s_eye_follows_the_view_model_s_camera_node() {
    let Some(dir) = data() else { return };
    let setup = open_worldspace(&dir, None, None, "Tamriel", (1, 1)).expect("Tamriel");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir: saves,
    };
    r.until("the view model", 120, |s, scene| {
        // The scripts up, or an act is dropped.
        s.runtime().is_some()
            && s.player_grounded()
            && !s.world_paused()
            && scene.has_actor(VIEW_MODEL_KEY)
    });
    use sky_game::sink::SceneSink;
    let drop = |r: &mut Headless| {
        let view = r.step(&Input::default());
        view.camera.position.z - r.session.camera().position.z
    };
    // Not posed yet: at rest.
    assert_eq!(drop(&mut r), 0.0);
    let at = (VIEW_MODEL_KEY.to_owned(), CAMERA_NODE.to_owned());
    let node = glam::Vec3::new(0.0, 0.0, 86.4);
    r.scene
        .model_nodes
        .insert(at.clone(), glam::Mat4::from_translation(node));
    r.step(&Input::default());
    assert!((drop(&mut r) + 34.1).abs() < 0.2, "{}", drop(&mut r));
    let view = r.step(&Input::default());
    let model = r.scene.motions[VIEW_MODEL_KEY].0;
    let on = model.transform_point3(node);
    assert!(on.distance(view.camera.position) < 0.1, "{on} {view:?}");
    // A node no skeleton can have leaves the eye alone or above the feet.
    for (z, least) in [(f32::NAN, 0.0), (-1e30, -128.0), (f32::INFINITY, 0.0)] {
        let bad = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, z));
        r.scene.model_nodes.insert(at.clone(), bad);
        r.step(&Input::default());
        let got = drop(&mut r);
        assert!((least..=0.0).contains(&got), "{z}: {got}");
    }
    // Sneaking, the eye comes down and stays down whatever is posed (a
    // raised guard has the standing node); standing again it goes by the
    // node alone.
    let standing = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 120.5));
    r.scene.model_nodes.insert(at.clone(), standing);
    r.step(&Input::default());
    assert_eq!(drop(&mut r), 0.0);
    r.step(&Input::act(Act::Sneak));
    for _ in 0..30 {
        r.step(&Input::default());
    }
    assert!((drop(&mut r) + 34.1).abs() < 0.2, "{}", drop(&mut r));
    // The standing node was posed all along (as under a guard): the eye
    // comes up by steps, not in a frame.
    r.step(&Input::act(Act::Sneak));
    let rising = drop(&mut r);
    assert!((-34.0..-1.0).contains(&rising), "{rising}");
    for _ in 0..30 {
        r.step(&Input::default());
    }
    assert!(drop(&mut r).abs() < 0.2, "{}", drop(&mut r));
    r.scene
        .model_nodes
        .insert(at, glam::Mat4::from_translation(node));
    r.step(&Input::act(Act::View));
    r.step(&Input::default());
    assert!(!r.scene.has_actor(VIEW_MODEL_KEY), "third person");
    // Behind and above, as far as the third person camera goes: the
    // crouched node does not move it.
    let third = r.step(&Input::default()).camera.position;
    r.scene.model_nodes.clear();
    r.step(&Input::default());
    let plain = r.step(&Input::default()).camera.position;
    assert!(third.distance(plain) < 0.1, "{third} {plain}");
}

/// Issue #525, point 17: the session has the HUD put the stealth eye in
/// the crosshair's place while the player sneaks, standing and after a
/// load as the save left him (standing: a save keeps no crouch).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_session_shows_the_stealth_eye_while_sneaking() {
    let Some(dir) = data() else { return };
    let setup = open_worldspace(&dir, None, None, "Tamriel", (1, 1)).expect("Tamriel");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.data_dir = dir.clone();
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir: saves,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(sky_game::sink::UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the player to stand", 120, |s, _| {
        s.runtime().is_some() && s.player_grounded() && !s.world_paused()
    });
    // The eye's clip: faded in by frame 5, out by 10.
    let eye = |r: &mut Headless, input: Input| {
        r.step(&input);
        for _ in 0..90 {
            r.step(&Input::default());
        }
        let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
        let at = "_root.HUDMovieBaseInstance.StealthMeterInstance._currentframe";
        hud.menu_mut().get(at)
    };
    let (faded_in, faded_out) = (sky_ui::Value::Number(5.0), sky_ui::Value::Number(10.0));
    assert_eq!(eye(&mut r, Input::default()), faded_out);
    assert_eq!(eye(&mut r, Input::act(Act::Sneak)), faded_in);
    r.step(&Input::press(winit::keyboard::KeyCode::F5));
    r.step(&Input::release(winit::keyboard::KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.step(&Input::press(winit::keyboard::KeyCode::F9));
    r.step(&Input::release(winit::keyboard::KeyCode::F9));
    // The load: read and restored on a worker.
    for _ in 0..150 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(eye(&mut r, Input::default()), faded_out, "loaded standing");
}
