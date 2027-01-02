//! `Actor.SetOutfit` on the game's own records: Jarl Balgruuf in his
//! armor, as `QF_CWAttackCity_0004F8BF` puts him, and in his own clothes
//! again. Needs SKYRIM_DATA.

use std::path::PathBuf;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `ArmorBalgruufSteelPlateNoHelmetOutfit` and `JarlClothesBalgruuf` in
/// `Skyrim.esm`.
const ARMOR: GlobalFormId = GlobalFormId(0x101D9F);
const CLOTHES: GlobalFormId = GlobalFormId(0xFBFF8);

fn set_outfit(r: &mut Headless, actor: GlobalFormId, outfit: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let actor = ObjRef::new(form_handle(actor), "Actor");
    let outfit = Value::Object(ObjRef::new(form_handle(outfit), "Outfit"));
    rt.vm_mut()
        .call_method(actor, "SetOutfit", vec![outfit, Value::Bool(false)]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_jarl_wears_the_outfit_a_script_sets_and_keeps_it_over_a_load() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell = sky_game::setup::load_cell(&PathBuf::from(data), None, None, "WhiterunDragonsreach")
        .expect("Dragonsreach");
    let world = cell.world.clone();
    let jarl = cell
        .refs
        .iter()
        .find(|r| {
            r.base
                .and_then(|b| world.edid_of(b))
                .is_some_and(|e| e.eq_ignore_ascii_case("BalgruuftheGreater"))
        })
        .expect("Balgruuf")
        .id;
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("him", 120, |s, _| !s.worn_by(jarl).is_empty());
    let own = r.session.worn_by(jarl);
    set_outfit(&mut r, jarl, ARMOR);
    r.until("his armor", 120, |s, _| s.worn_by(jarl) != own);
    let armor = r.session.worn_by(jarl);
    let rt = r.session.runtime().expect("runtime");
    let pieces = rt.outfit_pieces(jarl).expect("set");
    assert!(
        pieces.iter().all(|p| armor.contains(&p.0)),
        "{armor:x?} {pieces:x?}"
    );
    r.step(&Input::press(KeyCode::F5));
    r.step(&Input::release(KeyCode::F5));
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());
    set_outfit(&mut r, jarl, CLOTHES);
    r.until("his clothes", 120, |s, _| s.worn_by(jarl) != armor);
    let rt = r.session.runtime().expect("runtime");
    for (f, _) in &pieces {
        let kept = rt.outfit_pieces(jarl).expect("set");
        let carried = u32::from(kept.iter().any(|p| p.0 == *f));
        assert_eq!(rt.item_count(jarl, *f), carried, "{f:?}");
    }
    r.step(&Input::press(KeyCode::F9));
    r.step(&Input::release(KeyCode::F9));
    r.until("the load", 120, |s, _| {
        s.stands() && s.worn_by(jarl) == armor
    });
    eprintln!("own {own:x?}, armor {armor:x?}");
}
