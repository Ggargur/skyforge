//! The preferences file and the order its values win in.

use sky_game::audio::bank::MUSIC_CATEGORY;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::settings::*;
use sky_game::sink::{RecordingScene, UiTarget};
use winit::keyboard::KeyCode;

const INI: &str = "[GamePlay]\niDifficulty=4\n[Controls]\nbInvertYValues=1 ; mine\n\
                   [AudioMenu]\nfVal3=0.25\nuID3=466532\n";

#[test]
fn the_players_value_wins_over_the_inis_and_the_command_line_over_both() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join(FILE_NAME);
    let mut s = Settings::load(Some(path.clone()), Some(INI));
    s.add_volume("Music", 466532, 0.5);
    s.add_volume("Voice", 554685, 0.8);
    assert_eq!((s.get(DIFFICULTY), s.get(INVERT_Y)), (4.0, 1.0));
    assert_eq!((s.get("volume.Music"), s.get("volume.Voice")), (0.25, 0.8));
    // Nothing changed: no file.
    s.save();
    assert!(!path.exists());
    assert!(s.set(DIFFICULTY, 1.0) && s.set("volume.Music", 0.75));
    assert!(!s.set(HUD_OPACITY, f32::NAN) && !path.exists());
    s.save();
    let mut s = Settings::load(Some(path.clone()), Some(INI));
    s.add_volume("Music", 466532, 0.5);
    assert_eq!((s.get(DIFFICULTY), s.get("volume.Music")), (1.0, 0.75));
    s.force(DIFFICULTY, 5.0);
    assert_eq!(s.get(DIFFICULTY), 5.0);
    // Back to the ini's value: forgotten.
    assert!(s.set(DIFFICULTY, s.base(DIFFICULTY)));
    drop(s);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "volume.Music = 0.75\n");
}

#[test]
fn a_damaged_file_gives_defaults_and_keeps_what_it_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let bad = "difficulty = 9\ninvert_y = NaN\nhud_opacity = 1e30\nlook_sensitivity = -1\n\
               later_thing = yes\n\u{0}garbage\ncrosshair = 0\n";
    std::fs::write(&path, bad).unwrap();
    let mut s = Settings::load(Some(path.clone()), None);
    assert_eq!((s.get(DIFFICULTY), s.get(INVERT_Y)), (2.0, 0.0));
    assert_eq!((s.get(HUD_OPACITY), s.get(SENSITIVITY)), (1.0, 0.0125));
    assert!(!s.on(CROSSHAIR));
    s.set(BRIGHTNESS, 7.0);
    s.save();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("later_thing = yes") && text.contains("brightness = 1\n"));
    // A file of noise, or one too large, is as none, and is left as it is.
    for noise in [vec![0xff; 100], vec![b'a'; 100_000]] {
        std::fs::write(&path, &noise).unwrap();
        let mut s = Settings::load(Some(path.clone()), None);
        assert!(s.on(CROSSHAIR) && s.set(CROSSHAIR, 0.0));
        s.save();
        drop(s);
        assert_eq!(std::fs::read(&path).unwrap(), noise);
    }
}

#[test]
fn comments_stay_where_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let text = "# mine\ncrosshair = 0\n  # about = this\nhud_opacity = 0.5\ncrosshair = 1\n";
    std::fs::write(&path, text).unwrap();
    let mut s = Settings::load(Some(path.clone()), None);
    s.set(CROSSHAIR, 0.0);
    s.set(HUD_OPACITY, 1.0);
    s.set(INVERT_Y, 1.0);
    s.save();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        "# mine\ncrosshair = 0\n  # about = this\ninvert_y = 1\n"
    );
}

#[test]
fn changes_that_could_not_be_written_are_kept_for_the_next_time() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the folder should be.
    let folder = dir.path().join("folder");
    std::fs::write(&folder, "").unwrap();
    let path = folder.join(FILE_NAME);
    let mut s = Settings::load(Some(path.clone()), None);
    s.set(INVERT_Y, 1.0);
    s.save();
    std::fs::remove_file(&folder).unwrap();
    s.save();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "invert_y = 1\n");
}

#[test]
fn an_ini_flag_other_than_0_or_1_is_on() {
    let ini = "[Controls]\nbInvertYValues=2\n[MAIN]\nbCrosshairEnabled=0\n";
    let s = Settings::load(None, Some(ini));
    assert!(s.on(INVERT_Y) && !s.on(CROSSHAIR));
}

#[test]
fn a_reset_forgets_the_players_value_under_the_command_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    std::fs::write(&path, "difficulty = 4\n").unwrap();
    let mut s = Settings::load(Some(path.clone()), None);
    // The command line's is the ini's own: reset asks for what shows.
    s.force(DIFFICULTY, 2.0);
    assert!(s.set(DIFFICULTY, s.base(DIFFICULTY)));
    s.save();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    assert!(!s.set(DIFFICULTY, 2.0));
}

#[test]
fn two_copies_keep_each_others_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let mut a = Settings::load(Some(path.clone()), None);
    let mut b = Settings::load(Some(path.clone()), None);
    a.set(INVERT_Y, 1.0);
    b.set(CROSSHAIR, 0.0);
    a.save();
    b.save();
    let s = Settings::load(Some(path), None);
    assert!(s.on(INVERT_Y) && !s.on(CROSSHAIR));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// The whole way on the game's movie and data: the pause key, the settings,
/// a change that works at once and is in the file after the list is left.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_change_in_the_journal_works_at_once_and_is_kept() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE_NAME);
    let mare =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.settings = Settings::load(Some(path.clone()), None);
    config.lod = false;
    config.ui.data_dir = data;
    let mut r = crate::common::Headless {
        session: Session::interior(mare, config),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the scripts to start", 600, |s, _| s.runtime().is_some());
    let tap = |r: &mut crate::common::Headless, key| {
        r.step(&Input::press(key));
        r.step(&Input::release(key));
        for _ in 0..40 {
            r.step(&Input::default());
        }
    };
    tap(&mut r, KeyCode::Escape);
    r.until("the journal", 120, |s, _| s.journal_open());
    // Music's slider starts at its record's default.
    let music = |r: &crate::common::Headless| {
        let audio = r.session.audio().expect("audio");
        audio.out.categories[&MUSIC_CATEGORY].0
    };
    assert!((music(&r) - 0.5).abs() < 1e-3);
    // Settings, then gameplay: invert Y is the first row.
    use KeyCode::{ArrowDown as Down, ArrowLeft as Left, Enter, Tab};
    for key in [Down, Down, Down, Down, Enter, Enter, Enter] {
        tap(&mut r, key);
    }
    assert!(r.session.settings().on(INVERT_Y));
    assert!(!path.exists(), "not on each step");
    // Audio, the last category: the master's slider, one step down.
    for key in [Tab, Down, Down, Enter, Left] {
        tap(&mut r, key);
    }
    assert!((music(&r) - 0.475).abs() < 1e-3, "{}", music(&r));
    // J closes at once: kept all the same.
    tap(&mut r, KeyCode::KeyJ);
    assert!(!r.session.journal_open());
    let text = std::fs::read_to_string(&path).expect("written");
    assert_eq!(text, "invert_y = 1\nvolume.master = 0.95\n");
}
