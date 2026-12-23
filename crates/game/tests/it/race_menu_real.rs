//! Character creation in a running game, headless: the script's call opens
//! the movie, the keys choose, the body is made again, the mouse turns it,
//! and a load takes the menu down.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it race_menu_real:: -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::common::Headless;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::keys::KeyAction;
use sky_game::player_body::PLAYER_KEY;
use sky_game::session::{Input, Key, Pointer, PointerButton, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_records::actors::HeadPartType;
use sky_render::Model;
use sky_runtime::Runtime;
use sky_runtime::character::{Feature, Look};
use sky_world::actors::{AppearanceOptions, PartKind};
use winit::keyboard::KeyCode;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// A key that types `c`, pressed (`repeat` for the system's) or let go.
fn typed(code: KeyCode, c: char, pressed: bool, repeat: bool) -> Input {
    Input {
        keys: vec![Key {
            code,
            pressed,
            repeat,
            text: pressed.then_some(c),
        }],
        ..Input::default()
    }
}

fn run(r: &mut Headless, frames: usize) {
    for _ in 0..frames {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn press(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
    run(r, 60);
}

fn race(r: &mut Headless) -> Option<sky_loadorder::GlobalFormId> {
    let rt = r.session.runtime_mut().expect("runtime");
    rt.player_look().map(|l| l.race)
}

fn body_of(scene: &RecordingScene) -> String {
    let player = scene.instances.iter().find(|i| i.model == PLAYER_KEY);
    format!("{:?}", player.and_then(|i| i.actor.as_ref()))
}

fn target(gpu: &sky_render::Gpu) -> UiTarget {
    UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    }
}

/// The player in the Bannered Mare, with no menus yet.
fn in_the_mare() -> Option<Headless> {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let mut c = SessionConfig::<FakeAudio>::default();
    c.saves.dir = dir.path().to_path_buf();
    c.saves.autosave = false;
    c.scripts = Some(GameLog::new(None).expect("log"));
    c.audio = Some(Box::new(|_| FakeAudio::default()));
    c.ui.data_dir = data.clone();
    c.lod = false;
    let r = Headless {
        session: Session::interior(cell, c),
        scene: RecordingScene::default(),
        dir,
    };
    Some(r)
}

/// `--race-menu` asks before the movies are in, which the window reads one
/// a frame: the menu waits for its own.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_menu_asked_before_its_movie_is_in_opens_later() {
    let Some(mut r) = in_the_mare() else { return };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.until("the scripts to start", 120, |s, _| s.runtime().is_some());
    r.session.ask_race_menu();
    r.until("the menu", 60, |s, _| {
        s.step_ui(target(&gpu));
        s.menu_open()
    });
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_scripts_call_makes_a_character_and_a_load_takes_the_menu_down() {
    let Some(mut r) = in_the_mare() else { return };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(target(&gpu));
    r.until("the scripts to start", 120, |s, _| s.runtime().is_some());
    run(&mut r, 200);
    r.step(&Input::action(KeyAction::QuickSave));
    run(&mut r, 60);
    let was = race(&mut r);

    // As the opening's stage 75 does.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut()
        .call_static("Game", "ShowRaceMenu", Vec::new())
        .expect("the native");
    r.until("the menu", 120, |s, _| s.menu_open());
    run(&mut r, 60);

    // Another race: the script hears of it and the body is made again.
    let body = |r: &Headless| body_of(&r.scene);
    let shown = body(&r);
    press(&mut r, KeyCode::ArrowUp);
    assert_ne!(race(&mut r), was);
    assert_ne!(body(&r), shown, "the body was not made again");

    // The weight on the body tab and the hair on the head tab, by the
    // arrow beside the tabs: the body is made again for each.
    let tab = |r: &mut Headless| {
        let ui = r.session.ui_mut().expect("ui");
        let menu = ui.race_sex().expect("menu").menu_mut();
        assert!(menu.click("_root.RaceSexMenuBaseInstance.RightClickInstance"));
        run(r, 60);
    };
    let features = |r: &mut Headless| r.session.runtime_mut().expect("runtime").player_features();
    tab(&mut r);
    let shown = body(&r);
    press(&mut r, KeyCode::ArrowDown);
    press(&mut r, KeyCode::ArrowLeft);
    assert_eq!(features(&mut r).weight, Some(95));
    r.until("the lighter body", 600, |_, scene| body_of(scene) != shown);
    // The skin tone under it paints the face again and tints the body.
    let shown = body(&r);
    assert!(shown.contains("textures/facetint:"), "no painted face");
    press(&mut r, KeyCode::ArrowDown);
    // One way or the other: the worn tone may be at an end of the list.
    press(&mut r, KeyCode::ArrowLeft);
    if features(&mut r).tints.is_empty() {
        press(&mut r, KeyCode::ArrowRight);
    }
    assert_eq!(features(&mut r).tints.len(), 1);
    r.until("the other skin", 60, |_, scene| body_of(scene) != shown);
    // The preset under that: what was chosen goes, and its head shows.
    let shown = body(&r);
    press(&mut r, KeyCode::ArrowDown);
    press(&mut r, KeyCode::ArrowRight);
    let taken = features(&mut r);
    assert!(taken.preset.is_some() && taken.weight.is_none() && taken.tints.is_empty());
    r.until("the preset's head", 600, |_, scene| body_of(scene) != shown);
    tab(&mut r);
    let shown = body(&r);
    // Either way: the worn hair may be at an end of the list.
    press(&mut r, KeyCode::ArrowRight);
    press(&mut r, KeyCode::ArrowLeft);
    assert_eq!(features(&mut r).head_parts.len(), 1);
    r.until("the other hair", 600, |_, scene| body_of(scene) != shown);

    // Dragging with the right button turns the figure, not the camera.
    let button = |pressed| Input {
        pointer: vec![Pointer::Button {
            button: PointerButton::Right,
            pressed,
        }],
        ..Input::default()
    };
    let cursor = |x| Input {
        pointer: vec![Pointer::Cursor { x, y: 360.0 }],
        ..Input::default()
    };
    r.step(&cursor(900.0));
    let before = r.step(&Input::default());
    let facing = r.scene.motions.get(PLAYER_KEY).map(|m| m.0);
    r.step(&button(true));
    r.step(&cursor(1000.0));
    r.step(&button(false));
    let after = r.step(&cursor(1100.0));
    assert_eq!(before.camera.position, after.camera.position);
    let turned = r.scene.motions.get(PLAYER_KEY).map(|m| m.0);
    let angle = |m: Option<glam::Mat4>| m.expect("shown").transform_vector3(glam::Vec3::X);
    let by = angle(facing).angle_between(angle(turned));
    assert!((by - 1.0).abs() < 0.05, "100 pixels turned it by {by}");

    // R asks the name; held on, it types nothing.
    r.step(&typed(KeyCode::KeyR, 'r', true, false));
    run(&mut r, 30);
    for _ in 0..3 {
        r.step(&typed(KeyCode::KeyR, 'r', true, true));
    }
    r.step(&typed(KeyCode::KeyR, 'r', false, false));
    for (code, c) in [(KeyCode::KeyA, 'A'), (KeyCode::KeyL, 'l')] {
        r.step(&typed(code, c, true, false));
        r.step(&typed(code, c, false, false));
    }
    press(&mut r, KeyCode::Enter);
    assert!(!r.session.menu_open());
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.character().name, "Al");

    // A load with the menu up takes it down, and the choice with it.
    r.session.ask_race_menu();
    r.until("the menu again", 120, |s, _| s.menu_open());
    r.step(&Input::action(KeyAction::QuickLoad));
    r.until("the load", 600, |s, _| {
        !s.menu_open()
            && s.runtime()
                .is_some_and(|rt| rt.character() == Default::default())
    });
    assert_eq!(race(&mut r), was);

    // A save made after a preset loads with the same face.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.choose_preset(2);
    let chosen = rt.player_features();
    assert!(chosen.preset.is_some());
    run(&mut r, 60);
    r.step(&Input::action(KeyAction::QuickSave));
    run(&mut r, 60);
    r.session.runtime_mut().expect("runtime").choose_preset(0);
    r.step(&Input::action(KeyAction::QuickLoad));
    r.until("the saved face", 120, |s, _| {
        let loaded = s.runtime().map(|rt| rt.player_features());
        loaded.as_ref() == Some(&chosen)
    });
}

/// Every part, colour and complexion character creation offers to every
/// race and sex: the body wears it, its models parse and its textures are
/// there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn everything_offered_to_every_race_and_sex_loads() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let (world, vfs) = (cell.world.clone(), cell.vfs.clone());
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    let player = sky_loadorder::GlobalFormId::new(0, 0x7);
    let mut models = BTreeSet::new();
    let mut textures = BTreeSet::new();
    let mut tried = 0;
    let races = rt.playable_races();
    assert_eq!(races.len(), 10);
    for (race, female) in races.iter().flat_map(|&r| [(r, false), (r, true)]) {
        rt.set_player_look(Look { race, female });
        let choices = rt.character_choices();
        for wanted in [Feature::Part(HeadPartType::Hair), Feature::HairColor] {
            let listed = choices.iter().any(|c| c.feature == wanted);
            assert!(listed, "{race:?} {female}: {wanted:?}");
        }
        for list in &choices {
            for &form in &list.forms {
                rt.choose_feature(list.feature, form);
                let opts = AppearanceOptions {
                    look: Some((race, female)),
                    features: rt.player_features(),
                    ..Default::default()
                };
                let a = world
                    .actor_appearance_with(player, player, &opts)
                    .expect("appearance");
                if list.feature == Feature::HairColor {
                    assert!(a.hair_color.is_some(), "{form:?}");
                }
                for part in &a.parts {
                    models.insert(part.model.clone());
                    textures.extend(part.textures.iter().map(|t| t.1.clone()));
                }
                tried += 1;
            }
        }
    }
    let bad: Vec<&String> = models
        .iter()
        .filter(|m| {
            let model = vfs.read(m).ok().map(|b| Model::from_nif_bytes(&b));
            !matches!(model, Some(Ok(_)))
        })
        .collect();
    let gone: Vec<&String> = textures.iter().filter(|t| !vfs.exists(t)).collect();
    eprintln!(
        "{tried} choices, {} models, {} textures; missing textures: {gone:?}",
        models.len(),
        textures.len()
    );
    assert!(bad.is_empty(), "{bad:?}");
    assert!(gone.is_empty(), "{gone:?}");
}

/// Every place of every tint slider of every race and sex: it is taken, the
/// slider then stands on it, and the mask it paints is there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_tint_slider_place_is_taken_and_painted() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let (world, vfs) = (cell.world.clone(), cell.vfs.clone());
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    let player = sky_loadorder::GlobalFormId::new(0, 0x7);
    let (mut places, mut off, mut gone) = (0, Vec::new(), BTreeSet::new());
    for (race, female) in (rt.playable_races().iter()).flat_map(|&r| [(r, false), (r, true)]) {
        rt.set_player_look(Look { race, female });
        for (slot, count, _) in rt.tint_choices() {
            for at in 0..count {
                rt.choose_tint(slot, at);
                let now = rt.tint_choices().into_iter().find(|s| s.0 == slot);
                if now.is_none_or(|s| s.2 != at) {
                    off.push((race, female, slot, at, now));
                }
                let opts = AppearanceOptions {
                    look: Some((race, female)),
                    features: rt.player_features(),
                    paint_face: true,
                    ..Default::default()
                };
                let a = world
                    .actor_appearance_with(player, player, &opts)
                    .expect("appearance");
                let Some((_, paint)) = a.face_paint else {
                    panic!("no painted face: {race:?} {female} {slot:?} {at}");
                };
                assert!(a.skin_tone.is_some());
                gone.extend(paint.into_iter().map(|p| p.mask).filter(|m| !vfs.exists(m)));
                places += 1;
            }
        }
    }
    eprintln!("{places} places; off: {}; gone: {gone:?}", off.len());
    assert!(gone.is_empty(), "{gone:?}");
    assert!(off.is_empty(), "{:?}", &off[..off.len().min(10)]);
}

/// Every face slider of every race and sex: its ends are taken, the slider
/// then stands there, and the built head is morphed by it. Another race
/// starts with a plain face.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_face_slider_shapes_the_head() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let world = cell.world.clone();
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    let player = sky_loadorder::GlobalFormId::new(0, 0x7);
    let (mut ends, mut unmorphed) = (0, Vec::new());
    for (race, female) in (rt.playable_races().iter()).flat_map(|&r| [(r, false), (r, true)]) {
        rt.set_player_look(Look { race, female });
        assert!(rt.player_features().face.is_empty());
        let sliders = rt.face_choices();
        assert_eq!(sliders.len(), 21, "{race:?} {female}: {sliders:?}");
        for (slider, count, _) in sliders {
            for at in [count - 1, 0] {
                rt.choose_face(slider, at);
                let now = rt.face_choices().into_iter().find(|s| s.0 == slider);
                assert_eq!(now, Some((slider, count, at)));
                let opts = AppearanceOptions {
                    look: Some((race, female)),
                    features: rt.player_features(),
                    paint_face: true,
                    ..Default::default()
                };
                let a = world
                    .actor_appearance_with(player, player, &opts)
                    .expect("appearance");
                let morphs: Vec<_> = (a.parts.iter())
                    .flat_map(|p| &p.morphs)
                    .flat_map(|m| &m.weights)
                    .map(|(name, _)| name.as_str())
                    .collect();
                // The plain type, place 0, has no morph.
                if slider < 18 || at > 0 {
                    ends += 1;
                    let kind = ["NoseType", "EyesType", "LipType"];
                    let moved = match usize::from(slider).checked_sub(18) {
                        Some(k) => morphs.iter().any(|m| m.starts_with(kind[k])),
                        None => a
                            .face_morphs
                            .is_some_and(|m| m[usize::from(slider)].abs() == 1.0),
                    };
                    if !moved {
                        unmorphed.push((race, female, slider, at));
                    }
                }
            }
        }
    }
    eprintln!("{ends} slider ends");
    assert!(unmorphed.is_empty(), "{unmorphed:?}");
}

/// Every preset of every playable race and sex: the head built for the
/// player is the one built for that `NPC_` from its parts, and the sliders
/// stand on what it wears.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_preset_builds_its_npcs_head() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let (world, vfs) = (cell.world.clone(), cell.vfs.clone());
    // The same world with no FaceGen heads: NPCs' are built from parts.
    let probe = vfs.clone();
    let built = sky_world::World::open(&data, &MASTERS)
        .expect("world")
        .with_asset_probe(std::sync::Arc::new(move |p: &str| {
            probe.exists(p) && !p.contains("/facegeom/")
        }));
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    let player = sky_loadorder::GlobalFormId::new(0, 0x7);
    let head = |a: &sky_world::actors::Appearance| {
        let parts: Vec<_> = (a.parts.iter())
            .filter(|p| p.kind == PartKind::Head)
            .map(|p| format!("{p:?}"))
            .collect();
        let paint = a.face_paint.as_ref().map(|p| format!("{:?}", p.1));
        (parts, a.hair_color, a.skin_tone, a.weight, paint)
    };
    let (mut tried, mut wrong) = (0, Vec::new());
    for (race, female) in (rt.playable_races().iter()).flat_map(|&r| [(r, false), (r, true)]) {
        rt.set_player_look(Look { race, female });
        let (places, at) = rt.preset_choice();
        assert!(places > 1 && at == 0, "{race:?} {female}: {places}");
        for at in 1..places {
            rt.choose_preset(at);
            assert_eq!(rt.preset_choice(), (places, at));
            let features = rt.player_features();
            let preset = features.preset.expect("a preset");
            let opts = |features| AppearanceOptions {
                look: Some((race, female)),
                features,
                paint_face: true,
                // Neither's gear hides a part of the head.
                worn: Some(Vec::new()),
                ..Default::default()
            };
            let mine = world
                .actor_appearance_with(player, player, &opts(features))
                .expect("appearance");
            let theirs = built
                .actor_appearance_with(preset, preset, &opts(Default::default()))
                .expect("the preset");
            if head(&mine) != head(&theirs) {
                wrong.push((race, female, preset));
            }
            let sliders = rt.face_choices();
            assert_eq!(sliders.len(), 21, "{preset:?}");
            tried += 1;
        }
    }
    eprintln!("{tried} presets");
    assert_eq!(tried, 200);
    assert!(wrong.is_empty(), "{wrong:?}");
}
