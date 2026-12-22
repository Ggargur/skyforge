//! The game's own `controlmap.txt` (needs `SKYRIM_DATA`).

use sky_game::controls::{CONTROLMAP_PATH, ControlMap, Device};
use sky_game::session::Input;
use sky_game::sink::UiTarget;
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::{self, boot_from};

/// A message box stops the world and takes the keys that would end an
/// auto-move, which does not walk on once it closes; a load takes it down.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_message_box_stops_the_auto_move() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut r = boot_from(0, |c| {
        c.ui.on = true;
        c.ui.data_dir = data.into();
    });
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    for _ in 0..30 {
        r.step(&Input::default());
    }
    let travel = |r: &mut common::Headless| {
        let a = r.step(&Input::default()).camera.position;
        let mut b = a;
        for _ in 0..5 {
            b = r.step(&Input::default()).camera.position;
        }
        (b - a).truncate().length()
    };
    r.step(&Input::press(KeyCode::KeyC));
    assert!(travel(&mut r) > 1.0);
    assert!(r.session.show_message("Halt."), "the menus are up");
    let at = r.step(&Input::default());
    assert!(r.session.menu_open() && r.session.world_paused());
    travel(&mut r);
    assert!(travel(&mut r) < 1.0);
    assert_eq!(r.step(&Input::default()).anim_time, at.anim_time);
    r.step(&Input::press(KeyCode::Enter));
    for _ in 0..30 {
        r.step(&Input::default());
    }
    assert!(!r.session.world_paused(), "answered");
    travel(&mut r);
    assert!(travel(&mut r) < 1.0);
    // A box still up when a save loads was the old game's.
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    // The load is read on a worker: the box opens before it applies.
    r.step(&Input::press(KeyCode::F9));
    assert!(r.session.show_message("Again."));
    assert!(r.session.world_paused());
    r.until("the box to go with the load", 60, |s, _| !s.world_paused());
}

/// Alt-tab with A, D or an arrow down in the lockpicking menu: X11 and
/// Windows send the release after the focus is lost, Wayland none.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_lock_stops_turning_when_the_focus_is_lost() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut r = boot_from(0, |c| {
        c.ui.on = true;
        c.ui.data_dir = data.into();
    });
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    for _ in 0..30 {
        r.step(&Input::default());
    }
    fn menu(r: &mut common::Headless) -> &mut sky_ui::LockpickingMenu {
        r.session
            .ui_mut()
            .and_then(|u| u.lockpicking())
            .expect("lockpicking menu")
    }
    menu(&mut r).open(&sky_ui::LockInfo {
        skill: 15,
        percent: 0.0,
        level: "Novice".into(),
        picks_left: 5,
    });
    let held = |r: &mut common::Headless| (menu(r).turning(), menu(r).arrow_turn());
    for code in [KeyCode::KeyD, KeyCode::KeyA, KeyCode::ArrowLeft] {
        for release_follows in [true, false] {
            r.step(&Input::press(code));
            assert_ne!(held(&mut r), (false, 0.0), "{code:?}");
            let mut input = if release_follows {
                Input::release(code)
            } else {
                Input::default()
            };
            input.focus_lost();
            r.step(&input);
            assert_eq!(held(&mut r), (false, 0.0), "{code:?} {release_follows}");
        }
    }
    // A box opens over the lock while a key is down: the release reaches
    // the lock too.
    r.step(&Input::press(KeyCode::KeyD));
    assert!(r.session.show_message("Halt."));
    r.step(&Input::release(KeyCode::KeyD));
    assert!(!menu(&mut r).turning());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_defaults_are_the_games_own_bindings() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = std::path::PathBuf::from(data);
    let vfs = Vfs::builder()
        .archives(vec![data.join("Skyrim - Interface.bsa")])
        .build()
        .expect("vfs");
    let bytes = vfs.read(CONTROLMAP_PATH).expect("controlmap.txt");
    let parsed = ControlMap::parse(&String::from_utf8_lossy(&bytes));
    assert_eq!(parsed.contexts.len(), 18);
    assert_eq!(parsed, parsed.clone().or_defaults());
    for (context, defaults) in ControlMap::default().contexts.iter().enumerate() {
        for d in defaults {
            let found = parsed
                .context(context)
                .iter()
                .find(|b| b.event == d.event)
                .unwrap_or_else(|| panic!("{context}: no {}", d.event));
            // The file's menu contexts name more alternatives than some
            // defaults need (the lockpicking mouse column's references).
            for device in [Device::Keyboard, Device::Mouse] {
                let mut ours = d.chords(device).to_vec();
                let mut theirs = found.chords(device).to_vec();
                ours.sort();
                theirs.sort();
                assert_eq!(ours, theirs, "{context} {} {device:?}", d.event);
            }
        }
    }
    // Every gameplay event is in the defaults (but the debug ones).
    for b in parsed.context(0) {
        let debug = [
            "Move",
            "Look",
            "Screenshot",
            "Multi-Screenshot",
            "Console",
            "CameraPath",
        ];
        assert!(
            debug.contains(&b.event.as_str())
                || ControlMap::default()
                    .context(0)
                    .iter()
                    .any(|d| d.event == b.event),
            "{}",
            b.event
        );
    }
}

/// #343: Tab opens the tween menu and Tab closes it, as many times as
/// asked; the world stops only while it is up.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn tab_closes_the_tween_menu_every_time_it_opens_it() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut r = boot_from(0, |c| {
        c.ui.on = true;
        c.ui.data_dir = data.into();
    });
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    let settle = |r: &mut common::Headless| {
        for _ in 0..60 {
            r.step(&Input::default());
        }
    };
    settle(&mut r);
    for round in 0..4 {
        r.step(&Input::press(KeyCode::Tab));
        r.step(&Input::release(KeyCode::Tab));
        settle(&mut r);
        assert!(
            r.session.menu_open() && r.session.world_paused(),
            "round {round}: not up"
        );
        r.step(&Input::press(KeyCode::Tab));
        r.step(&Input::release(KeyCode::Tab));
        settle(&mut r);
        assert!(
            !r.session.menu_open() && !r.session.world_paused(),
            "round {round}: still up"
        );
    }
}
