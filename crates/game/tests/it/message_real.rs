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
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common;

/// `dunMiddenNamesMenuMSG`: four names, each shown while the player has its
/// finger, and a fifth button that always is.
const NAMES_MENU: u32 = 0x075AD4;

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_scripts_box_opens_and_its_key_answers_it() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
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
    c.ui.on = true;
    c.ui.data_dir = data;
    let mut r = common::Headless {
        session: Session::interior(mare, c),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the scripts", 120, |s, _| s.runtime().is_some());
    for _ in 0..30 {
        r.step(&Input::default());
    }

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
