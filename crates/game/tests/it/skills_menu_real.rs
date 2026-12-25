//! Taking a perk in the skills menu asks first (`sStatsPerkConfirm`).
//! Needs `SKYRIM_DATA` and a GPU.

use std::path::PathBuf;

use sky_game::keys::KeyAction;
use sky_game::session::Input;
use sky_game::sink::UiTarget;
use winit::keyboard::KeyCode;

use crate::common;
use crate::lockpicking_real::by_edid;

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_perk_is_taken_only_on_yes() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let cell = by_edid(&setup.world, "WhiterunBanneredMare");
    let mut r = common::boot_in(setup.world.clone(), cell, 0, |c| {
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
    r.session.runtime_mut().expect("runtime").set_perk_points(2);
    let press = |r: &mut common::Headless, key| {
        r.step(&Input::press(key));
        r.step(&Input::release(key));
        for _ in 0..5 {
            r.step(&Input::default());
        }
    };
    let question = |r: &mut common::Headless| {
        let ui = r.session.ui_mut().expect("ui");
        let shown = ui.message_box().and_then(|m| m.current().cloned());
        shown.map(|m| m.text)
    };
    let points = |r: &mut common::Headless| r.session.runtime_mut().expect("runtime").perk_points();
    let skills = |r: &mut common::Headless| {
        r.step(&Input::action(KeyAction::Skills));
        for _ in 0..5 {
            r.step(&Input::default());
        }
    };
    skills(&mut r);
    assert!(r.session.ui_mut().expect("ui").stats_open());
    // Enchanting is faced; open its tree, on its first perk.
    press(&mut r, KeyCode::Enter);
    press(&mut r, KeyCode::Enter);
    let asked = question(&mut r).expect("a question");
    eprintln!("{asked:?}");
    assert!(!asked.is_empty() && !asked.starts_with('$'));
    assert_eq!(points(&mut r), 2, "asked, not yet taken");
    // Tab is No.
    press(&mut r, KeyCode::Tab);
    assert_eq!(question(&mut r), None);
    assert_eq!(points(&mut r), 2);
    assert!(r.session.ui_mut().expect("ui").stats_open());
    // Escape too.
    press(&mut r, KeyCode::Enter);
    press(&mut r, KeyCode::Escape);
    assert_eq!((question(&mut r), points(&mut r)), (None, 2));
    // The menu gone while the question is up: Yes takes nothing.
    press(&mut r, KeyCode::Enter);
    r.session
        .ui_mut()
        .expect("ui")
        .stats()
        .expect("menu")
        .close();
    press(&mut r, KeyCode::Enter);
    assert_eq!((question(&mut r), points(&mut r)), (None, 2));
    // Yes takes the perk and one point; its next rank asks for a level
    // not reached, so nothing more is asked.
    skills(&mut r);
    press(&mut r, KeyCode::Enter);
    press(&mut r, KeyCode::Enter);
    assert!(question(&mut r).is_some());
    press(&mut r, KeyCode::Enter);
    assert_eq!((question(&mut r), points(&mut r)), (None, 1));
    press(&mut r, KeyCode::Enter);
    assert_eq!((question(&mut r), points(&mut r)), (None, 1));
}
