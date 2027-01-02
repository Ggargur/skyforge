//! The launcher window, driven headless with egui_kittest: the instance
//! list and its dialogs, and the instance view's drag-and-drop, toggles
//! and conflicts. Nothing is rendered except in the ignored real-data test,
//! which writes screenshots.
#![cfg(feature = "gui")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use sky_bsa::{ArchiveWriter, Version};
use sky_esp::testutil::tes4;
use sky_launcher::gui::model::InstanceDialog;
use sky_launcher::gui::{GuiOptions, LauncherApp, Tab};
use sky_launcher::{Home, Instance, Origin};
use sky_loadorder::IMPLICIT_PLUGINS;
use tempfile::TempDir;

const ESM: u32 = 0x1;

fn put(dir: &Path, rel: &str, data: &[u8]) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, data).expect("write");
}

struct Fixture {
    _t: TempDir,
    root: PathBuf,
    home: Home,
    data: PathBuf,
}

fn fixture() -> Fixture {
    let t = TempDir::new().expect("tmp");
    let root = t.path().to_path_buf();
    let data = root.join("Game/Data");
    for m in IMPLICIT_PLUGINS {
        put(&data, m, &tes4(ESM, 0, &[], None));
    }
    // A vanilla archive, as the merged view needs one.
    let mut w = ArchiveWriter::new(Version::V105);
    w.add("meshes/vanilla.nif", b"vanilla".to_vec())
        .expect("add");
    put(&data, "Skyrim - Misc.bsa", &w.write_to_vec().expect("bsa"));
    Fixture {
        home: Home::at(root.join("home")),
        root,
        data,
        _t: t,
    }
}

/// Instance `Main` with mods Alpha < Beta < Gamma, all enabled; Alpha and
/// Beta both ship `meshes/shared.nif`.
fn modded(f: &Fixture) -> Instance {
    let i = f.home.create("Main", &f.data).expect("create");
    let mods = i.mods_dir();
    put(&mods.join("Alpha"), "meshes/shared.nif", b"alpha");
    put(
        &mods.join("Alpha"),
        "Alpha.esp",
        &tes4(0, 0, &["Skyrim.esm"], None),
    );
    put(&mods.join("Beta"), "meshes/shared.nif", b"beta");
    put(&mods.join("Gamma"), "textures/gamma.dds", b"gamma");
    let mut p = i.profile(None).expect("profile");
    p.sync_mods(&i.installed_mods().expect("mods"));
    for m in ["Alpha", "Beta", "Gamma"] {
        p.set_mod_enabled(m, true).expect("enable");
    }
    p.set_plugin_enabled("Alpha.esp", true);
    p.save().expect("save");
    i
}

fn app(home: &Home, open: Option<&str>) -> LauncherApp {
    LauncherApp::new(GuiOptions {
        home: home.clone(),
        open: open.map(str::to_owned),
        screenshot: None,
    })
}

fn harness(app: LauncherApp) -> Harness<'static, LauncherApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .build_ui_state(|ui, app: &mut LauncherApp| app.show(ui), app)
}

/// Steps until the instance view's background work is done.
fn settle(h: &mut Harness<'_, LauncherApp>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        h.step();
        if h.state_mut().view().is_none_or(|v| v.settled()) {
            break;
        }
        assert!(Instant::now() < deadline, "background work did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run_steps(2);
}

fn mod_order(h: &mut Harness<'_, LauncherApp>) -> Vec<(String, bool)> {
    let v = h.state_mut().view().expect("view");
    v.mods()
        .iter()
        .map(|m| (m.name.clone(), m.enabled))
        .collect()
}

fn names(v: &[(&str, bool)]) -> Vec<(String, bool)> {
    v.iter().map(|(n, e)| ((*n).to_owned(), *e)).collect()
}

/// Presses on `from`, moves to `to` and releases there, as a mouse does.
fn drag(h: &mut Harness<'_, LauncherApp>, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    for k in 1..=4 {
        #[allow(clippy::cast_precision_loss)]
        let t = k as f32 / 4.0;
        h.hover_at(from + (to - from) * t);
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    h.remove_cursor();
    h.step();
}

#[test]
fn the_instance_list_creates_copies_renames_deletes_and_opens_instances() {
    let f = fixture();
    let mut h = harness(app(&f.home, None));
    h.run_steps(2);
    h.get_by_label("No instances yet");

    h.get_by_label("Create one…").click();
    h.run_steps(2);
    let Some(InstanceDialog::Create { name, data }) = h.state_mut().dialog_mut() else {
        panic!("no create dialog");
    };
    "Main".clone_into(name);
    *data = f.data.display().to_string();
    h.run_steps(2);
    h.get_by_label("Create").click();
    h.run_steps(3);
    assert_eq!(h.state().instance_names(), ["Main"]);
    assert_eq!(
        f.home.instance("Main").expect("on disk").game_data(),
        f.data
    );
    assert_eq!(h.state().selected(), Some("Main"));

    // A name in use cannot be confirmed: the button stays disabled.
    h.get_by_label("Clone…").click();
    h.run_steps(2);
    if let Some(InstanceDialog::Clone { name, .. }) = h.state_mut().dialog_mut() {
        "main".clone_into(name);
    }
    h.run_steps(2);
    h.get_by_label("Copy").click();
    h.run_steps(2);
    assert!(
        h.state().dialog().is_some(),
        "a clash keeps the dialog open"
    );
    if let Some(InstanceDialog::Clone { name, .. }) = h.state_mut().dialog_mut() {
        "Backup".clone_into(name);
    }
    h.run_steps(2);
    h.get_by_label("Copy").click();
    h.run_steps(3);
    assert_eq!(h.state().instance_names(), ["Backup", "Main"]);

    h.get_by_label("Rename…").click();
    h.run_steps(2);
    if let Some(InstanceDialog::Rename { name, .. }) = h.state_mut().dialog_mut() {
        "Old".clone_into(name);
    }
    h.run_steps(2);
    h.get_by_label("Rename").click();
    h.run_steps(3);
    assert_eq!(h.state().instance_names(), ["Main", "Old"]);
    assert_eq!(h.state().selected(), Some("Old"));

    h.get_by_label("Delete…").click();
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(h.state().instance_names(), ["Main", "Old"]);
    h.get_by_label("Delete…").click();
    h.run_steps(2);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    assert_eq!(h.state().instance_names(), ["Main"]);
    assert!(f.home.instance("Old").is_err());

    h.state_mut().select("Main");
    h.run_steps(2);
    h.get_by_label("Mods and plugins").click();
    settle(&mut h);
    let v = h.state_mut().view().expect("instance view");
    assert_eq!(v.instance().name(), "Main");
    h.get_by_label("« Instances").click();
    h.run_steps(2);
    assert!(h.state_mut().view().is_none());
}

#[test]
fn settings_are_saved_through_the_dialog() {
    let f = fixture();
    f.home.create("Main", &f.data).expect("create");
    let mut h = harness(app(&f.home, None));
    h.run_steps(2);
    h.get_by_label("Settings…").click();
    h.run_steps(2);
    let Some(InstanceDialog::Settings { draft, .. }) = h.state_mut().dialog_mut() else {
        panic!("no settings dialog");
    };
    draft.args = "--worldspace\nTamriel".into();
    draft.env = "BROKEN".into();
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert!(
        h.state().dialog().is_some(),
        "a bad environment line keeps it open"
    );
    if let Some(InstanceDialog::Settings { draft, .. }) = h.state_mut().dialog_mut() {
        draft.env = "RUST_LOG=info".into();
    }
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(h.state().dialog().is_none());
    let i = f.home.instance("Main").expect("instance");
    assert_eq!(i.config().launch.args, ["--worldspace", "Tamriel"]);
    assert_eq!(
        i.config().launch.env.get("RUST_LOG").map(String::as_str),
        Some("info")
    );
}

#[test]
fn mods_are_reordered_by_drag_and_drop_and_toggled_from_their_menu() {
    let f = fixture();
    let i = modded(&f);
    let mut h = harness(app(&f.home, Some("Main")));
    settle(&mut h);
    assert_eq!(
        mod_order(&mut h),
        names(&[("Alpha", true), ("Beta", true), ("Gamma", true)])
    );
    // Beta wins the shared mesh over Alpha.
    {
        let v = h.state_mut().view().expect("view");
        let c = v
            .conflicts()
            .unwrap_or_else(|| panic!("no conflicts: {:?}", v.message));
        let beta = c.of(&Origin::Mod("Beta".into())).expect("beta");
        assert_eq!(beta.wins.len(), 1);
        assert_eq!(beta.wins[0].path, "meshes/shared.nif");
    }

    // Gamma dropped on the upper half of Alpha goes to the lowest priority.
    let from = h.get_by_label("Gamma").rect().center();
    let alpha = h.get_by_label("Alpha").rect();
    drag(
        &mut h,
        from,
        egui::pos2(alpha.center().x, alpha.top() + 4.0),
    );
    assert_eq!(
        mod_order(&mut h),
        names(&[("Gamma", true), ("Alpha", true), ("Beta", true)])
    );
    // Alpha dropped on the lower half of Beta goes on top, and wins.
    let from = h.get_by_label("Alpha").rect().center();
    let beta = h.get_by_label("Beta").rect();
    drag(
        &mut h,
        from,
        egui::pos2(beta.center().x, beta.bottom() - 4.0),
    );
    assert_eq!(
        mod_order(&mut h),
        names(&[("Gamma", true), ("Beta", true), ("Alpha", true)])
    );
    // Saved: the CLI and the game see the same order.
    let saved: Vec<String> = i
        .profile(None)
        .expect("profile")
        .config()
        .mods
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(saved, ["Gamma", "Beta", "Alpha"]);
    settle(&mut h);
    {
        let v = h.state_mut().view().expect("view");
        let c = v.conflicts().expect("conflicts");
        assert_eq!(
            c.of(&Origin::Mod("Alpha".into()))
                .expect("alpha")
                .wins
                .len(),
            1
        );
    }

    // Disable Beta from its context menu.
    h.get_by_label("Beta").click_secondary();
    h.run_steps(2);
    h.get_by_label("Disable").click();
    h.run_steps(2);
    assert_eq!(
        mod_order(&mut h),
        names(&[("Gamma", true), ("Beta", false), ("Alpha", true)])
    );
    settle(&mut h);
    let v = h.state_mut().view().expect("view");
    assert!(
        v.conflicts()
            .expect("conflicts")
            .of(&Origin::Mod("Beta".into()))
            .is_none()
    );
}

#[test]
fn plugins_are_dragged_and_toggled_and_conflicts_follow_the_selection() {
    let f = fixture();
    let i = modded(&f);
    put(
        &i.mods_dir().join("Gamma"),
        "Gamma.esp",
        &tes4(0, 0, &["Missing.esm"], None),
    );
    let mut p = i.profile(None).expect("profile");
    p.set_plugin_enabled("Gamma.esp", true);
    p.save().expect("save");
    let mut h = harness(app(&f.home, Some("Main")));
    settle(&mut h);
    {
        let v = h.state_mut().view().expect("view");
        let rows: Vec<&str> = v
            .plugin_report()
            .expect("plugins")
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(rows[5..], ["Alpha.esp", "Gamma.esp"]);
    }
    // The missing master is reported.
    h.get_by_label("1 master problem(s)");

    let from = h.get_by_label("Gamma.esp").rect().center();
    let alpha = h.get_by_label("Alpha.esp").rect();
    drag(
        &mut h,
        from,
        egui::pos2(alpha.center().x, alpha.top() + 4.0),
    );
    let order: Vec<String> = i
        .profile(None)
        .expect("profile")
        .config()
        .plugins
        .iter()
        .map(|p| p.name.clone())
        .collect();
    assert_eq!(order, ["Gamma.esp", "Alpha.esp"]);
    settle(&mut h);
    // An official master cannot be moved.
    let from = h.get_by_label("Skyrim.esm").rect().center();
    let last = h.get_by_label("Alpha.esp").rect();
    drag(
        &mut h,
        from,
        egui::pos2(last.center().x, last.bottom() - 4.0),
    );
    settle(&mut h);
    let v = h.state_mut().view().expect("view");
    assert_eq!(
        v.plugin_report().expect("plugins").rows[0].name,
        "Skyrim.esm"
    );

    // Conflicts of the clicked mod.
    v.show_tab(Tab::Conflicts);
    h.run_steps(2);
    h.get_by_label("Beta").click();
    h.run_steps(3);
    h.get_by_label("Wins (1)");
    h.get_by_label("Loses (0)");
    h.get_by_label("Alpha").click();
    h.run_steps(3);
    h.get_by_label("Loses (1)");
    h.get_by_label("to Beta (loose)");
}

#[test]
fn a_mod_is_installed_from_the_dialog_in_the_background() {
    let f = fixture();
    modded(&f);
    let src = f.root.join("download/New Mod");
    put(&src, "Data/meshes/new.nif", b"new");
    put(&src, "Data/New.esp", &tes4(0, 0, &[], None));
    let mut h = harness(app(&f.home, Some("Main")));
    settle(&mut h);
    h.get_by_label("Install mod…").click();
    h.run_steps(2);
    let v = h.state_mut().view().expect("view");
    v.install_draft().expect("dialog").source = src.display().to_string();
    h.run_steps(2);
    h.get_by_label("Install").click();
    settle(&mut h);
    let v = h.state_mut().view().expect("view");
    assert_eq!(
        v.mods().last().map(|m| (m.name.as_str(), m.enabled)),
        Some(("New Mod", true))
    );
    assert!(
        v.message
            .as_ref()
            .is_some_and(|(m, err)| !err && m.starts_with("Installed New Mod"))
    );
    assert!(
        v.instance()
            .mods_dir()
            .join("New Mod/meshes/new.nif")
            .is_file()
    );
    let rows = &v.plugin_report().expect("plugins").rows;
    assert!(
        rows.iter()
            .any(|r| r.name == "New.esp" && r.index.is_some())
    );
}

/// A script that stands in for the game: `sh` on Unix, a batch file on
/// Windows.
fn fake_viewer(f: &Fixture, unix: &str, windows: &str) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = windows;
        let script = f.root.join("fake-viewer.sh");
        fs::write(&script, format!("#!/bin/sh\n{unix}")).expect("script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        script
    }
    #[cfg(windows)]
    {
        let _ = unix;
        let script = f.root.join("fake-viewer.bat");
        fs::write(&script, windows.replace('\n', "\r\n")).expect("script");
        script
    }
}

#[test]
fn a_launched_game_shows_its_output_in_the_log_panel() {
    let f = fixture();
    let mut i = f.home.create("Main", &f.data).expect("create");
    let script = fake_viewer(
        &f,
        "echo \"viewer got $*\"\necho 'WARN something odd' >&2\nexit 7\n",
        "@echo viewer got %*\n@echo WARN something odd 1>&2\n@exit /b 7\n",
    );
    i.config_mut().launch.executable = Some(script);
    i.save().expect("save");
    let mut h = harness(app(&f.home, None));
    h.run_steps(2);
    h.get_by_label("Launch").click();
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.query_all_by_label("exited with code 7").next().is_none() {
        assert!(Instant::now() < deadline, "no exit shown");
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    // cmd's echo keeps the space before a redirection.
    h.get_by_label_contains("WARN something odd");
    h.get_by_label_contains("viewer got --instance");
    let log = fs::read_to_string(i.logs_dir().join("latest.log")).expect("log file");
    assert!(log.contains("WARN something odd"));
}

#[test]
fn mods_cannot_be_installed_or_removed_while_the_game_runs() {
    use egui_kittest::kittest::NodeT;
    let f = fixture();
    let mut i = modded(&f);
    let script = fake_viewer(
        &f,
        "echo waiting\nexec sleep 30\n",
        "@echo waiting\n@ping -n 31 127.0.0.1 >nul\n",
    );
    i.config_mut().launch.executable = Some(script);
    i.save().expect("save");
    let mut h = harness(app(&f.home, Some("Main")));
    settle(&mut h);
    h.get_by_label("Launch").click();
    h.run_steps(2);
    let disabled = |h: &Harness<'_, LauncherApp>, label: &str| {
        h.get_by_label(label).accesskit_node().is_disabled()
    };
    assert!(disabled(&h, "Install mod…"));
    h.get_by_label("Install mod…").click();
    h.run_steps(2);
    assert!(
        h.state_mut()
            .view()
            .expect("view")
            .install_draft()
            .is_none()
    );
    h.get_by_label("Alpha").click_secondary();
    h.run_steps(2);
    assert!(disabled(&h, "Remove…"));
    h.key_press(egui::Key::Escape);
    h.run_steps(2);

    // Once the game has stopped, both work again.
    h.get_by_label("Stop").click();
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.query_all_by_label("Close").next().is_none() {
        assert!(Instant::now() < deadline, "the game did not stop");
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(!disabled(&h, "Install mod…"));
    h.get_by_label("Alpha").click_secondary();
    h.run_steps(2);
    assert!(!disabled(&h, "Remove…"));
}

/// Renders the window on the real game data and writes PNGs to
/// `$SKYFORGE_SHOTS` (default: the system's temporary folder). With
/// `$SKYFORGE_VIEWER` it also starts the game and shows its log.
#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn screenshots_on_the_real_data() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set");
        return;
    };
    let out = std::env::var_os("SKYFORGE_SHOTS").map_or_else(std::env::temp_dir, PathBuf::from);
    fs::create_dir_all(&out).expect("shots folder");
    let t = TempDir::new().expect("tmp");
    let home = Home::at(t.path().join("home"));
    let i = home.create("Main", &data).expect("create");
    home.create("Survival", &data).expect("create");
    let mods = i.mods_dir();
    put(
        &mods.join("Test Mod"),
        "TestMod.esp",
        &tes4(0, 0, &["Skyrim.esm", "Missing.esm"], None),
    );
    put(&mods.join("Test Mod"), "meshes/test/marker.nif", b"a");
    put(
        &mods.join("Test Mod"),
        "interface/controls/360/gamepad.txt",
        b"x",
    );
    put(&mods.join("Test Mod Patch"), "meshes/test/marker.nif", b"b");
    put(
        &mods.join("Test Mod Patch"),
        "interface/controls/360/gamepad.txt",
        b"y",
    );
    put(&mods.join("Disabled Mod"), "textures/x.dds", b"x");
    put(&i.overwrite_dir(), "SKSE/test.log", b"x");
    let mut p = i.profile(None).expect("profile");
    p.sync_mods(&i.installed_mods().expect("mods"));
    p.move_mod("Disabled Mod", 99).expect("order");
    p.move_mod("Test Mod", 0).expect("order");
    p.set_mod_enabled("Test Mod", true).expect("enable");
    p.set_mod_enabled("Test Mod Patch", true).expect("enable");
    p.set_plugin_enabled("TestMod.esp", true);
    p.set_plugin_enabled("ccbgssse001-fish.esm", true);
    p.save().expect("save");

    let save = |h: &mut Harness<'_, LauncherApp>, name: &str| {
        let img = h.render().expect("render");
        let path = out.join(name);
        let file = std::io::BufWriter::new(fs::File::create(&path).expect("create"));
        let mut enc = png::Encoder::new(file, img.width(), img.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("header")
            .write_image_data(img.as_raw())
            .expect("png");
        eprintln!("wrote {}", path.display());
    };
    let mut h = harness(app(&home, None));
    h.run_steps(3);
    save(&mut h, "launcher-list.png");
    h.get_by_label("Mods and plugins").click();
    let t0 = Instant::now();
    settle(&mut h);
    eprintln!(
        "plugins and conflicts in {:.2} s",
        t0.elapsed().as_secs_f32()
    );
    save(&mut h, "launcher-plugins.png");
    h.get_by_label("Test Mod").click();
    h.run_steps(2);
    h.state_mut().view().expect("view").show_tab(Tab::Conflicts);
    h.run_steps(3);
    save(&mut h, "launcher-conflicts.png");
    h.get_by_label("Install mod…").click();
    h.run_steps(2);
    h.state_mut()
        .view()
        .expect("view")
        .install_draft()
        .expect("dialog")
        .source = "/downloads/Cool Mod.zip".into();
    h.run_steps(3);
    save(&mut h, "launcher-install.png");

    // With $SKYFORGE_VIEWER, start the real game from the window and show
    // its log once it has run 300 frames.
    if std::env::var_os("SKYFORGE_VIEWER").is_some() {
        let mut i = home.instance("Main").expect("instance");
        i.config_mut().launch.args = [
            "--worldspace",
            "Tamriel",
            "--at",
            "4",
            "-3",
            "--max-frames",
            "300",
        ]
        .map(String::from)
        .to_vec();
        i.save().expect("save");
        // The test mod's plugin lacks a master; the game refuses that.
        let mut p = i.profile(None).expect("profile");
        p.set_plugin_enabled("TestMod.esp", false);
        p.save().expect("save");
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        h.get_by_label("« Instances").click();
        h.run_steps(2);
        h.get_by_label("Launch").click();
        let deadline = Instant::now() + Duration::from_secs(300);
        while h
            .query_all_by_label_contains("exited with code")
            .next()
            .is_none()
            && h.query_all_by_label_contains("ended:").next().is_none()
        {
            assert!(Instant::now() < deadline, "the game did not exit");
            h.step();
            std::thread::sleep(Duration::from_millis(50));
        }
        h.run_steps(3);
        save(&mut h, "launcher-log.png");
    }
}
