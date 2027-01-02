//! How the lock and the pick lie and move, against the game's own models
//! and records (#453, #150): the constants of `sky_game::lockpicking`.
//! Needs `SKYRIM_DATA`.

use std::path::PathBuf;
use std::sync::Arc;

use glam::{Mat3, Vec3};
use sky_game::lockpicking::*;
use sky_game::session::Input;
use sky_game::sink::UiTarget;
use sky_nif::{Block, ControllerSequence, Nif, Transform};
use sky_render::effect_model::EffectGraph;
use winit::keyboard::KeyCode;

use crate::common;

/// The node `name`'s transform from its space to the file's.
fn node(nif: &Nif, name: &str) -> Transform {
    nif.walk_with_roots()
        .find(|v| v.block.av_object().and_then(|a| a.name()) == Some(name))
        .unwrap_or_else(|| panic!("no node {name}"))
        .transform
}

fn mat(t: Transform) -> (Mat3, Vec3) {
    let m = Mat3::from_cols_array_2d(&t.rotation).transpose();
    (m, Vec3::from(t.translation))
}

fn sequence<'a>(nif: &'a Nif, name: &str) -> &'a ControllerSequence {
    let found = nif.blocks().iter().find_map(|b| match b {
        Block::Sequence(s) if s.name.as_deref() == Some(name) => Some(s),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no sequence {name}"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_lock_and_the_pick_lie_and_move_as_their_models_say() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("archives");
    let read = |path: &str| Nif::parse(&vfs.read(path).expect(path)).expect(path);
    let wrench = read(WRENCH_MODEL);
    let pick = read(PICK_MODEL);
    for (nif, name, seconds) in [
        (&wrench, "Intro", WRENCH_INTRO_SECONDS),
        (&wrench, "Rotate", ROTATE_SECONDS),
        (&pick, "Intro", PICK_INTRO_SECONDS),
        (&pick, "PickDamage", PICK_DAMAGE_SECONDS),
        (&pick, "PickBreak", PICK_BREAK_SECONDS),
    ] {
        let s = sequence(nif, name);
        assert!((s.stop_time - seconds).abs() < 1e-3, "{name}");
    }

    // The renderer's poses of the models: what is drawn.
    let graph = |nif: &Nif| Arc::new(EffectGraph::from_nif(nif).expect("moves"));
    let (wrench_graph, pick_graph) = (graph(&wrench), graph(&pick));
    let at = |g: &EffectGraph, node: &str, seq: &str, seconds: f32| {
        let pose = g.pose(
            g.sequence(seq),
            f64::from(seconds),
            glam::Mat4::IDENTITY,
            Vec3::ZERO,
        );
        let i = g
            .nodes
            .iter()
            .position(|n| n.name.as_deref() == Some(node))
            .expect(node);
        pose.world[i]
    };
    let end =
        |g, node| at(g, node, "Intro", PICK_INTRO_SECONDS.max(1.333)).transform_point3(Vec3::ZERO);
    let core = end(&wrench_graph, "LockPickLockTumble");
    assert!(core.abs_diff_eq(CORE, 1e-3), "{core}");
    let pivot = end(&pick_graph, "LockPick01");
    assert!(pivot.abs_diff_eq(PICK_NODE, 1e-3), "{pivot}");
    // The pick's handle is upright at the end of its `Intro`.
    let body = at(&pick_graph, "LockPickBody", "Intro", PICK_INTRO_SECONDS);
    let mid = body.transform_point3(Vec3::new(0.0, -42.94, 0.56)) - pivot;
    assert!(mid.x.abs() < 1.0 && mid.z > 30.0 && mid.y < 0.0, "{mid}");

    // `PickDamage` is played once: it clamps, and `PickBreak` goes on from
    // its last pose.
    assert_eq!(sequence(&pick, "PickDamage").cycle_type, 2);
    let body_at = |seq, t| at(&pick_graph, "LockPickBody", seq, t);
    let last = body_at("PickDamage", PICK_DAMAGE_SECONDS);
    assert!(last.abs_diff_eq(body_at("PickBreak", 0.0), 1e-2), "{last}");
    // Seen with the view's projection, the handle's end grows and shrinks
    // against the core by little all through it.
    let cam = sky_render::FlyCamera::default();
    let (f, seen) = (cam.forward(), VIEW_CLOSE_UP.camera(&cam));
    let eye_to = |depth: f32| (cam.position + f * depth - seen.position).dot(f);
    let lock_space = |p: Vec3| (p - CORE) * VIEW_SCALE;
    let ratios: Vec<f32> = (0..=29)
        .map(|i| {
            let body = body_at("PickDamage", i as f32 / 30.0);
            let end = body.transform_point3(Vec3::new(0.0, -130.0, 0.0));
            eye_to(VIEW_DISTANCE) / eye_to(VIEW_DISTANCE + lock_space(end).y)
        })
        .collect();
    let (low, high) = ratios
        .iter()
        .fold((f32::MAX, 0.0f32), |(a, b), r| (a.min(*r), b.max(*r)));
    assert!(low > 1.0 && high < 1.2 && high - low < 0.1, "{low} {high}");

    // `Rotate` turns the core about the axis into the lock, clockwise to
    // the eye, by the table's degrees; played at the table's time for an
    // angle, it is that far round.
    let turned = |seconds| {
        let m = at(&wrench_graph, "LockPickLockTumble", "Rotate", seconds);
        let rest = at(&wrench_graph, "LockPickLockTumble", "Rotate", 0.0);
        let (_, q, _) = (m * rest.inverse()).to_scale_rotation_translation();
        let (axis, angle) = q.to_axis_angle();
        assert!(angle < 0.02 || axis.abs_diff_eq(Vec3::Y, 1e-3), "{axis}");
        angle.to_degrees()
    };
    let step = ROTATE_SECONDS / (ROTATE_CORE.len() - 1) as f32;
    for (i, want) in ROTATE_CORE.iter().enumerate().take(ROTATE_CORE.len() - 1) {
        let got = turned(i as f32 * step);
        assert!((got - want).abs() < 0.1, "{i}: {got} {want}");
    }
    for want in [5.0, 30.0, 45.0, 60.0, 88.0] {
        let got = turned(rotate_seconds(want));
        assert!((got - want).abs() < 0.6, "{got} {want}");
    }
    // The wrench's own lock carries the half turn the lock model's root
    // has, so it is drawn as it is.
    let (m, _) = mat(node(&wrench, "LockPickLock01"));
    let half_turn = Mat3::from_rotation_y(std::f32::consts::PI);
    assert!(m.abs_diff_eq(half_turn, 1e-4), "{m}");
}

/// The view's statics and sounds are the records the constants name.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_statics_and_the_sounds_are_the_masters() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let id = |local| sky_loadorder::GlobalFormId::new(0, local);
    let (wrench, pick) = models(&setup.world);
    let norm = sky_vfs::normalize_path;
    assert_eq!(norm(&wrench), norm(WRENCH_MODEL));
    assert_eq!(norm(&pick), norm(PICK_MODEL));
    // The record's signature and its first subrecord, the editor ID.
    let editor_id = |local| {
        setup
            .world
            .with_record(id(local), |info, body| {
                let d = body.data();
                assert_eq!(&d[..4], b"EDID");
                let n = usize::from(u16::from_le_bytes([d[4], d[5]]));
                let text = String::from_utf8_lossy(&d[6..6 + n]);
                (info.signature.0, text.trim_end_matches('\0').to_owned())
            })
            .expect("record")
            .expect("read")
    };
    for (local, name) in [
        (Cue::Enter.sound(), "Enter"),
        (Cue::PickMovement.sound(), "PickMovement"),
        (Cue::CylinderTurn.sound(), "CylinderTurn"),
        (Cue::CylinderStop.sound(), "CylinderStop"),
        (Cue::PickBreak.sound(), "PickBreak"),
        (Cue::Unlock.sound(), "Unlock"),
        (TENSION_SOUND, "PickTensionLPM"),
    ] {
        let (signature, edid) = editor_id(local);
        assert_eq!(&signature, b"SNDR");
        assert_eq!(edid, format!("UILockpicking{name}"));
    }
}

/// The cell whose editor id is `edid`.
pub(crate) fn by_edid(world: &sky_world::World<'_>, edid: &str) -> sky_loadorder::GlobalFormId {
    let named = |id| {
        let found = world.with_record(id, |_, body| {
            let d = body.data();
            d.get(6..)
                .is_some_and(|d| d.starts_with(edid.as_bytes()) && d.get(edid.len()) == Some(&0))
        });
        found.and_then(Result::ok) == Some(true)
    };
    let cells = world.ids_with_signature(*b"CELL");
    cells.into_iter().find(|id| named(*id)).expect(edid)
}

/// Turns the pick far to one side and the lock with it held there, until
/// the tension loop starts: its voice.
fn strain(r: &mut common::Headless) -> sky_audio::VoiceId {
    let loops = |r: &common::Headless| {
        let played = &r.session.audio().expect("audio").out.played;
        let found = |p: &&(_, String)| p.1.to_lowercase().contains("picktension");
        played.iter().filter(found).map(|p| p.0).collect::<Vec<_>>()
    };
    let before = loops(r).len();
    for _ in 0..90 {
        r.step(&Input::press(KeyCode::ArrowLeft));
    }
    r.step(&Input::release(KeyCode::ArrowLeft));
    r.step(&Input::press(KeyCode::KeyD));
    for _ in 0..600 {
        r.step(&Input::default());
        if let Some(v) = loops(r).get(before) {
            return *v;
        }
    }
    panic!("no tension loop");
}

/// In a session: the view's models are held in their sequences, its sounds
/// play, and leaving takes all of it down, the tension loop with it.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_view_plays_and_sounds_in_a_session_and_leaves_nothing() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let cell = by_edid(&setup.world, "WhiterunBanneredMare");
    let (world, door) = (setup.world.clone(), setup.refs[0].id);
    let mut r = common::boot_in(world, cell, 0, |c| {
        c.ui.on = true;
        c.ui.data_dir = data;
    });
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the runtime", 60, |s, _| s.runtime().is_some());
    let rt = r.session.runtime_mut().expect("runtime");
    let (me, pick) = (rt.player(), rt.lockpick_form());
    rt.add_item(me, pick, 50);
    assert!(rt.set_locked(door, true));
    r.session.lockpick(door);
    r.until("the view and its sound", 30, |s, scene| {
        let played = &s.audio().expect("audio").out.played;
        scene.moving_sequences.contains_key(&LOCK_DRAW_KEY)
            && played
                .iter()
                .any(|p| p.1.to_lowercase().contains("lockpicking_enter"))
    });
    let norm = sky_vfs::normalize_path;
    assert_eq!(norm(&r.scene.moving[&LOCK_DRAW_KEY].0), norm(WRENCH_MODEL));
    assert_eq!(r.scene.moving_sequences[&LOCK_DRAW_KEY].0, "Intro");
    assert_eq!(r.scene.moving_sequences[&PICK_DRAW_KEY].0, "Intro");
    for key in [LOCK_DRAW_KEY, PICK_DRAW_KEY] {
        assert_eq!(r.scene.moving_close_up[&key], VIEW_CLOSE_UP);
    }
    let voice = strain(&mut r);
    assert_eq!(r.scene.moving_sequences[&PICK_DRAW_KEY].0, "PickDamage");
    assert_eq!(r.scene.moving_sequences[&LOCK_DRAW_KEY].0, "Rotate");
    r.step(&Input::press(KeyCode::Tab));
    r.step(&Input::default());
    assert!(!r.scene.moving.contains_key(&LOCK_DRAW_KEY));
    assert!(r.scene.moving_sequences.is_empty());
    assert!(r.scene.moving_close_up.is_empty());
    assert!(
        r.session
            .audio()
            .expect("audio")
            .out
            .stopped
            .contains(&voice)
    );

    // A second opening starts afresh, strains again and is left again.
    r.session.lockpick(door);
    r.step(&Input::release(KeyCode::Tab));
    r.step(&Input::default());
    assert_eq!(r.scene.moving_sequences[&LOCK_DRAW_KEY].0, "Intro");
    let again = strain(&mut r);
    assert_ne!(again, voice);
    r.step(&Input::press(KeyCode::Tab));
    r.step(&Input::default());
    assert!(r.scene.moving_sequences.is_empty());
    assert!(
        r.session
            .audio()
            .expect("audio")
            .out
            .stopped
            .contains(&again)
    );
}
