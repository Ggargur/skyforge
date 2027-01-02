//! A script's `Message.Show` in the game's own message box. Needs a GPU and
//! `SKYRIM_DATA`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, StackId, Value};
use sky_runtime::{SaveRequest, form_handle};
use winit::keyboard::KeyCode;

use crate::common;

/// `dunMiddenNamesMenuMSG`: four names, each shown while the player has its
/// finger, and a fifth button that always is.
const NAMES_MENU: u32 = 0x075AD4;
/// `doomLordMSG`: "Accept Sign" and "Cancel".
const DOOM_LORD: u32 = 0x016838;
/// "Leave." and "Eat.".
const VERULUS: &str = "DA11CorpseofVerulusMessage";

/// The Bannered Mare with its scripts running, with the menus or none.
fn boot(menus: bool) -> Option<(common::Headless, Arc<sky_world::World<'static>>)> {
    let data = std::env::var_os("SKYRIM_DATA").map(PathBuf::from)?;
    let dir = tempfile::tempdir().expect("temp dir");
    let mare =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let world = Arc::clone(&mare.world);
    let mut c = SessionConfig::<FakeAudio>::default();
    c.saves.dir = dir.path().to_path_buf();
    c.saves.autosave = false;
    c.scripts = Some(GameLog::new(Some(&dir.path().join("papyrus.log"))).expect("log"));
    c.audio = Some(Box::new(|_| FakeAudio::default()));
    c.lod = false;
    c.ui.on = menus;
    c.ui.data_dir = data;
    let mut r = common::Headless {
        session: Session::interior(mare, c),
        scene: RecordingScene::default(),
        dir,
    };
    if menus {
        let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
        r.session.start_ui(UiTarget {
            gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
            format: wgpu::TextureFormat::Rgba8Unorm,
            size: (1280, 720),
        });
    }
    r.until("the scripts", 120, |s, _| s.runtime().is_some());
    for _ in 0..30 {
        r.step(&Input::default());
    }

    Some((r, world))
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_scripts_box_opens_and_its_key_answers_it() {
    let Some((mut r, world)) = boot(true) else {
        return;
    };
    let message = GlobalFormId::new(0, NAMES_MENU);
    assert!(world.ids_with_signature(*b"MESG").contains(&message));
    let show = |r: &mut common::Headless| -> StackId {
        let rt = r.session.runtime_mut().expect("runtime");
        let form = ObjRef::new(form_handle(message), "Message");
        rt.vm_mut().call_method(form, "Show", Vec::new())
    };
    let stack = show(&mut r);
    r.until("the box", 60, |s, _| {
        s.ui_mut().is_some_and(|u| u.message_open())
    });
    let asked = r
        .session
        .ui_mut()
        .and_then(|u| u.message_box())
        .and_then(|m| m.current().cloned())
        .expect("a box");
    eprintln!("{asked:?}");
    assert!(asked.ticket.is_some());
    assert!(!asked.text.is_empty() && !asked.text.starts_with('<'));
    // No fingers: only the last button, with its text.
    assert_eq!(asked.buttons.len(), 1);
    assert!(!asked.buttons[0].is_empty());
    for _ in 0..30 {
        r.step(&Input::default());
    }
    let waits = |r: &common::Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.vm().stack_status(stack) == Some(sky_papyrus::StackStatus::Suspended)
    };
    assert!(waits(&r), "nothing was chosen yet");
    // Saved while the box is up, answered, then loaded: asked again.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.request_save(SaveRequest::Save);
    let quick = r.save_path();
    let saved = || {
        std::fs::read_dir(quick.parent()?)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension() == quick.extension())
    };
    r.until("the save", 30, |_, _| saved().is_some());
    std::fs::rename(saved().expect("a save"), &quick).expect("quicksave");
    r.step(&Input::press(KeyCode::Enter));
    r.step(&Input::release(KeyCode::Enter));
    for _ in 0..30 {
        r.step(&Input::default());
    }
    r.step(&Input::press(KeyCode::F9));
    r.until("the box again", 60, |s, _| {
        s.ui_mut().is_some_and(|u| u.message_open())
    });
    for _ in 0..30 {
        r.step(&Input::default());
    }
    r.step(&Input::press(KeyCode::Enter));
    for _ in 0..30 {
        r.step(&Input::default());
    }
    assert!(!r.session.world_paused());
    let rt = r.session.runtime_mut().expect("runtime");
    let result = rt.vm_mut().take_result(stack);
    // The fifth of the record's buttons.
    assert!(matches!(result, Some(Value::Int(4))), "{result:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn without_menus_a_box_is_declined_at_once() {
    let Some((mut r, _)) = boot(false) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let form = ObjRef::new(form_handle(GlobalFormId::new(0, DOOM_LORD)), "Message");
    let stack = rt.vm_mut().call_method(form, "Show", Vec::new());
    for _ in 0..30 {
        r.step(&Input::default());
    }
    let rt = r.session.runtime_mut().expect("runtime");
    // "Cancel", the second of two.
    let result = rt.vm_mut().take_result(stack);
    assert!(matches!(result, Some(Value::Int(1))), "{result:?}");
}

/// The last button is not always the one that declines: Escape must not
/// choose it for the player.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn escape_does_not_take_the_last_button_of_a_scripts_box() {
    let Some((mut r, world)) = boot(true) else {
        return;
    };
    let edid = format!("{VERULUS}\0");
    let named = |id: &GlobalFormId| {
        let found = world.with_record(*id, |_, body| {
            let edid_at = body.data().get(6..);
            edid_at.is_some_and(|d| d.starts_with(edid.as_bytes()))
        });
        found.is_some_and(|f| f.is_ok_and(|b| b))
    };
    let messages = world.ids_with_signature(*b"MESG");
    let message = *messages.iter().find(|id| named(id)).expect("the message");
    let rt = r.session.runtime_mut().expect("runtime");
    let form = ObjRef::new(form_handle(message), "Message");
    let stack = rt.vm_mut().call_method(form, "Show", Vec::new());
    r.until("the box", 60, |s, _| {
        s.ui_mut().is_some_and(|u| u.message_open())
    });
    let mut tap = |code| {
        for input in [Input::press(code), Input::release(code)] {
            r.step(&input);
        }
        for _ in 0..30 {
            r.step(&Input::default());
        }
        let rt = r.session.runtime_mut().expect("runtime");
        rt.vm_mut().take_result(stack)
    };
    assert!(tap(KeyCode::Escape).is_none(), "the box stays");
    let result = tap(KeyCode::Enter);
    assert!(matches!(result, Some(Value::Int(0))), "{result:?}");
}
