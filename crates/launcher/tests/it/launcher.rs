//! Instances, profiles, the merged view, conflicts, installs, MO2 import
//! and launch commands, on temporary folders.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sky_bsa::{ArchiveWriter, Version};
use sky_esp::testutil::tes4;
use sky_launcher::config::{INSTANCE_FILE, PROFILE_FILE};
use sky_launcher::{
    Error, Home, InstallOptions, Mo2Options, Origin, add_to_profiles, conflicts, describe,
    import_mo2, install, launch_command, plugin_report,
};
use sky_loadorder::{IMPLICIT_PLUGINS, Issue};
use tempfile::TempDir;

const ESM: u32 = 0x1;

fn put(dir: &Path, rel: &str, data: &[u8]) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, data).expect("write");
}

fn bsa(dir: &Path, name: &str, files: &[(&str, &[u8])]) {
    let mut w = ArchiveWriter::new(Version::V105);
    for (p, d) in files {
        w.add(p, d.to_vec()).expect("add");
    }
    put(dir, name, &w.write_to_vec().expect("bsa"));
}

/// A game Data folder: the five masters, a vanilla archive and a loose
/// file.
fn game_data(root: &Path) -> PathBuf {
    let data = root.join("Game/Data");
    for m in IMPLICIT_PLUGINS {
        put(&data, m, &tes4(ESM, 0, &[], None));
    }
    bsa(
        &data,
        "Skyrim - Misc.bsa",
        &[
            ("meshes/vanilla.nif", b"vanilla bsa"),
            ("meshes/shared.nif", b"vanilla bsa"),
        ],
    );
    put(&data, "textures/data_loose.dds", b"data loose");
    data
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
    let data = game_data(&root);
    Fixture {
        home: Home::at(root.join("home")),
        root,
        data,
        _t: t,
    }
}

#[test]
fn instances_are_created_listed_cloned_renamed_and_deleted() {
    let f = fixture();
    let a = f.home.create("Main", &f.data).expect("create");
    assert_eq!(a.name(), "Main");
    assert_eq!(a.game_data(), f.data);
    assert!(a.dir().join(INSTANCE_FILE).is_file());
    assert_eq!(a.profiles().expect("profiles"), ["Default"]);
    assert!(a.mods_dir().is_dir() && a.overwrite_dir().is_dir());

    // Names collide ignoring case, and must be valid folder names.
    assert!(matches!(
        f.home.create("main", &f.data),
        Err(Error::InstanceExists(_))
    ));
    assert!(matches!(
        f.home.create("a/b", &f.data),
        Err(Error::InvalidName { .. })
    ));
    assert!(matches!(
        f.home.create("CON", &f.data),
        Err(Error::InvalidName { .. })
    ));

    put(&a.mods_dir(), "ModA/meshes/a.nif", b"a");
    let b = f.home.clone_instance("Main", "Copy").expect("clone");
    assert!(b.mods_dir().join("ModA/meshes/a.nif").is_file());
    let c = f.home.rename("Copy", "Renamed").expect("rename");
    assert_eq!(c.name(), "Renamed");
    let names: Vec<String> = f
        .home
        .list()
        .expect("list")
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(names, ["Main", "Renamed"]);
    f.home.delete("Renamed").expect("delete");
    assert!(matches!(
        f.home.instance("Renamed"),
        Err(Error::NoInstance(_))
    ));
    // The original's files and the game's Data are untouched.
    assert!(a.mods_dir().join("ModA/meshes/a.nif").is_file());
    assert!(f.data.join("Skyrim.esm").is_file());
    // Lookup ignores case; by path works too.
    assert_eq!(f.home.instance("MAIN").expect("open").name(), "Main");
    let by_path = f.home.find(&a.dir().to_string_lossy()).expect("by path");
    assert_eq!(by_path.dir(), a.dir());
    // A case-only rename is allowed.
    assert_eq!(
        f.home.rename("Main", "MAIN").expect("rename").name(),
        "MAIN"
    );
}

#[test]
fn broken_and_future_instances_are_reported_not_fatal() {
    let f = fixture();
    f.home.create("Good", &f.data).expect("create");
    let broken = f.home.instances_dir().join("Broken");
    put(&broken, INSTANCE_FILE, b"this is [not toml");
    let future = f.home.instances_dir().join("Future");
    put(
        &future,
        INSTANCE_FILE,
        b"format_version = 99\ngame_data = \"x\"\n",
    );
    let list = f.home.list().expect("list");
    let state: Vec<(&str, bool)> = list
        .iter()
        .map(|l| (l.name.as_str(), l.instance.is_ok()))
        .collect();
    assert_eq!(
        state,
        [("Broken", false), ("Future", false), ("Good", true)]
    );
    assert!(matches!(
        f.home.instance("Future"),
        Err(Error::FutureVersion { found: 99, .. })
    ));
    assert!(matches!(
        f.home.instance("Broken"),
        Err(Error::Malformed { .. })
    ));
    // A broken profile is an error too, not a panic.
    let good = f.home.instance("Good").expect("open");
    put(
        &good.dir().join("profiles/Default"),
        PROFILE_FILE,
        b"format_version = 1\nmods = \"no\"\n",
    );
    assert!(matches!(good.profile(None), Err(Error::Malformed { .. })));
}

#[test]
fn settings_survive_a_reopen() {
    let f = fixture();
    let mut i = f.home.create("Main", &f.data).expect("create");
    i.config_mut().launch.args = vec!["--no-lod".into()];
    i.config_mut().launch.env.insert("K".into(), "V".into());
    i.save().expect("save");
    let mut p = i.profile(None).expect("profile");
    p.config_mut().local_saves = true;
    p.set_plugin_enabled("A.esp", true);
    p.save().expect("save");
    let i = f.home.instance("Main").expect("open");
    assert_eq!(i.config().launch.args, ["--no-lod"]);
    assert_eq!(i.config().launch.env["K"], "V");
    let p = i.profile(Some("default")).expect("profile");
    assert!(p.config().local_saves);
    assert_eq!(i.saves_dir(&p), p.dir().join("saves"));
    assert_eq!(p.config().plugins[0].name, "A.esp");
}

#[test]
fn profiles_order_enable_and_sync_mods() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    for m in ["A", "B", "C"] {
        fs::create_dir_all(i.mods_dir().join(m)).expect("mkdir");
    }
    let mut p = i.profile(None).expect("profile");
    p.config_mut().mods = vec![
        sky_launcher::config::ModEntry {
            name: "c".into(),
            enabled: true,
        },
        sky_launcher::config::ModEntry {
            name: "Gone".into(),
            enabled: true,
        },
    ];
    p.sync_mods(&i.installed_mods().expect("mods"));
    let names: Vec<&str> = p.config().mods.iter().map(|m| m.name.as_str()).collect();
    // Known mods keep their place (with the folder's case), gone ones are
    // dropped, new ones are added disabled on top.
    assert_eq!(names, ["C", "A", "B"]);
    p.set_mod_enabled("a", true).expect("enable");
    p.move_mod("B", 0).expect("order");
    p.move_mod("C", 99).expect("order");
    let state: Vec<(&str, bool)> = p
        .config()
        .mods
        .iter()
        .map(|m| (m.name.as_str(), m.enabled))
        .collect();
    assert_eq!(state, [("B", false), ("A", true), ("C", true)]);
    assert!(matches!(
        p.set_mod_enabled("Nope", true),
        Err(Error::NoMod(_))
    ));

    p.save().expect("save");
    let copy = i.create_profile("Copy", Some("Default")).expect("copy");
    assert_eq!(copy.config().mods, p.config().mods);
    assert!(matches!(
        i.create_profile("copy", None),
        Err(Error::ProfileExists(_))
    ));
    assert_eq!(i.profiles().expect("profiles"), ["Copy", "Default"]);
}

/// An instance with mods `Low` < `High` (both enabled) and `Off`
/// (disabled), and a file in Overwrite.
fn modded(f: &Fixture) -> sky_launcher::Instance {
    let i = f.home.create("Main", &f.data).expect("create");
    let mods = i.mods_dir();
    put(&mods.join("Low"), "meshes/shared.nif", b"low loose");
    put(&mods.join("Low"), "meshes/low.nif", b"low");
    put(
        &mods.join("Low"),
        "Low.esp",
        &tes4(0, 0, &["Skyrim.esm"], None),
    );
    bsa(
        &mods.join("Low"),
        "Low.bsa",
        &[
            ("meshes/vanilla.nif", b"low bsa"),
            ("meshes/lowbsa.nif", b"low bsa"),
        ],
    );
    put(&mods.join("High"), "meshes/shared.nif", b"high loose");
    put(&mods.join("High"), "textures/data_loose.dds", b"high loose");
    put(
        &mods.join("High"),
        "High.esp",
        &tes4(0, 0, &["Skyrim.esm", "Missing.esm"], None),
    );
    put(&mods.join("Off"), "meshes/shared.nif", b"off");
    put(&mods.join("Off"), "Off.esp", &tes4(0, 0, &[], None));
    put(&i.overwrite_dir(), "meshes/low.nif", b"overwrite");
    let mut p = i.profile(None).expect("profile");
    p.sync_mods(&i.installed_mods().expect("mods"));
    // Installed sorted: High, Low, Off; put Low below High.
    p.move_mod("Low", 0).expect("order");
    p.set_mod_enabled("Low", true).expect("enable");
    p.set_mod_enabled("High", true).expect("enable");
    p.add_mod("Vanished", true);
    p.set_plugin_enabled("Low.esp", true);
    p.set_plugin_enabled("High.esp", true);
    p.set_plugin_enabled("Off.esp", true);
    p.set_plugin_enabled("Gone.esp", false);
    p.save().expect("save");
    i
}

#[test]
fn resolve_layers_data_enabled_mods_and_overwrite() {
    let f = fixture();
    let i = modded(&f);
    let r = i.resolve(None).expect("resolve");
    let origins: Vec<&Origin> = r.roots.iter().map(|root| &root.origin).collect();
    assert_eq!(
        origins,
        [
            &Origin::Data,
            &Origin::Mod("Low".into()),
            &Origin::Mod("High".into()),
            &Origin::Overwrite
        ]
    );
    assert_eq!(r.roots[0].path, f.data);
    assert_eq!(r.missing_mods, ["Vanished"]);
    // Masters first; Off.esp is enabled but its mod is not.
    let mut want: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| (*s).to_owned()).collect();
    want.extend(["Low.esp".into(), "High.esp".into()]);
    assert_eq!(r.plugins, want);
    assert_eq!(r.missing_plugins, ["Off.esp"]);
    assert_eq!(r.saves, i.dir().join("saves"));
    assert_eq!(r.ini, None);
}

#[test]
fn the_merged_view_follows_priority_with_loose_files_over_archives() {
    let f = fixture();
    let i = modded(&f);
    let vfs = i
        .resolve(None)
        .expect("resolve")
        .vfs_builder()
        .expect("builder")
        .build()
        .expect("vfs");
    let read = |p: &str| vfs.read(p).expect(p).into_owned();
    assert_eq!(read("meshes/shared.nif"), b"high loose");
    assert_eq!(read("meshes/low.nif"), b"overwrite");
    // Low.esp is loaded, so Low.bsa is mounted above the vanilla archive.
    assert_eq!(read("meshes/vanilla.nif"), b"low bsa");
    assert_eq!(read("meshes/lowbsa.nif"), b"low bsa");
    assert_eq!(read("textures/data_loose.dds"), b"high loose");
    // The game's Data folder was never written.
    let mut names: Vec<_> = fs::read_dir(&f.data)
        .expect("ls")
        .map(|e| e.expect("e").file_name())
        .collect();
    names.sort();
    assert_eq!(names.len(), 7);
}

#[test]
fn plugin_archives_mount_in_load_order_with_masters_first() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    let m = i.mods_dir().join("Pack");
    put(&m, "Early.esp", &tes4(0, 0, &["Skyrim.esm"], None));
    bsa(&m, "Early.bsa", &[("meshes/x.nif", b"esp bsa")]);
    put(&m, "Late.esm", &tes4(ESM, 0, &["Skyrim.esm"], None));
    bsa(&m, "Late.bsa", &[("meshes/x.nif", b"esm bsa")]);
    let mut p = i.profile(None).expect("profile");
    p.sync_mods(&i.installed_mods().expect("mods"));
    p.set_mod_enabled("Pack", true).expect("enable");
    // The profile lists the ESP before the ESM; the game loads the ESM
    // first, so its archive mounts first and the ESP's archive wins.
    p.set_plugin_enabled("Early.esp", true);
    p.set_plugin_enabled("Late.esm", true);
    p.save().expect("save");
    let r = i.resolve(None).expect("resolve");
    assert_eq!(r.plugins[5..], ["Late.esm", "Early.esp"]);
    let vfs = r.vfs_builder().expect("builder").build().expect("vfs");
    assert_eq!(&*vfs.read("meshes/x.nif").expect("read"), b"esp bsa");
}

#[test]
fn relative_folders_are_made_absolute() {
    let home = Home::at("some/relative/home");
    assert!(home.root().is_absolute());
    assert!(home.root().ends_with("some/relative/home"));
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    assert!(i.dir().is_absolute() && i.game_data().is_absolute());
}

#[test]
fn conflicts_say_who_wins_and_who_loses() {
    let f = fixture();
    let i = modded(&f);
    let c = conflicts(&i.resolve(None).expect("resolve")).expect("conflicts");
    let high = c.of(&Origin::Mod("High".into())).expect("High");
    let wins: Vec<&str> = high.wins.iter().map(|w| w.path.as_str()).collect();
    assert_eq!(wins, ["meshes/shared.nif", "textures/data_loose.dds"]);
    let shared = &high.wins[0];
    let losers: Vec<String> = shared.losers.iter().map(ToString::to_string).collect();
    assert_eq!(losers, ["<Data> (Skyrim - Misc.bsa)", "Low (loose)"]);
    assert!(high.loses.is_empty());

    let low = c.of(&Origin::Mod("Low".into())).expect("Low");
    let lost: Vec<(&str, String)> = low
        .loses
        .iter()
        .map(|l| (l.path.as_str(), l.winner.to_string()))
        .collect();
    assert_eq!(
        lost,
        [
            ("meshes/low.nif", "<Overwrite> (loose)".to_owned()),
            ("meshes/shared.nif", "High (loose)".to_owned())
        ]
    );
    let low_wins: Vec<&str> = low.wins.iter().map(|w| w.path.as_str()).collect();
    assert_eq!(low_wins, ["meshes/vanilla.nif"]);
    assert_eq!(
        low.wins[0]
            .winner
            .archive
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .as_deref(),
        Some("Low.bsa")
    );
    assert!(
        c.of(&Origin::Mod("Off".into())).is_none(),
        "disabled mods are not in the view"
    );
    let data = c.of(&Origin::Data).expect("Data");
    assert!(data.wins.is_empty());
    assert_eq!(data.loses.len(), 3);
}

#[test]
fn the_plugin_view_shows_order_origins_and_missing_masters() {
    let f = fixture();
    let i = modded(&f);
    let p = i.profile(None).expect("profile");
    let r = i.resolve_profile(&p).expect("resolve");
    let report = plugin_report(&r, &p).expect("report");
    let rows: Vec<(&str, Option<usize>, bool)> = report
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.index, row.enabled))
        .collect();
    assert_eq!(
        rows[5..],
        [
            ("Low.esp", Some(5), true),
            ("High.esp", Some(6), true),
            ("Off.esp", None, true),
            ("Gone.esp", None, false),
        ]
    );
    assert_eq!(report.rows[5].origin, Some(Origin::Mod("Low".into())));
    assert_eq!(report.rows[0].origin, Some(Origin::Data));
    assert_eq!(
        report.rows[0].info.as_ref().map(|i| i.is_master),
        Some(true)
    );
    assert_eq!(report.rows[7].error.as_deref(), Some("not found"));
    assert_eq!(
        report.issues,
        [Issue::MissingMaster {
            plugin: "High.esp".into(),
            master: "Missing.esm".into()
        }]
    );
}

#[test]
fn installing_a_folder_finds_the_data_and_updates_profiles() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    i.create_profile("Other", None).expect("profile");
    // Packed as `Wrapper/Data/...`.
    let src = f.root.join("download/Cool Mod");
    put(&src, "Wrapper/readme.txt", b"hi");
    put(&src, "Wrapper/Data/meshes/cool.nif", b"cool");
    put(&src, "Wrapper/Data/Cool.esp", &tes4(0, 0, &[], None));
    let done = install(&i, &src, &InstallOptions::default()).expect("install");
    assert_eq!(done.name, "Cool Mod");
    assert_eq!(done.files, 2);
    assert_eq!(done.plugins, ["Cool.esp"]);
    assert_eq!(done.data_root, Path::new("Wrapper").join("Data"));
    assert!(i.mods_dir().join("Cool Mod/meshes/cool.nif").is_file());
    add_to_profiles(&i, &done, Some("Default")).expect("profiles");
    let d = i.profile(None).expect("default");
    assert_eq!(d.config().mods[0].name, "Cool Mod");
    assert!(d.config().mods[0].enabled);
    assert!(d.config().plugins[0].enabled);
    let o = i.profile(Some("Other")).expect("other");
    assert!(!o.config().mods[0].enabled);
    assert!(o.config().plugins.is_empty());

    // Same name again: refused, unless replacing.
    assert!(matches!(
        install(&i, &src, &InstallOptions::default()),
        Err(Error::ModExists(_))
    ));
    put(&src, "Wrapper/Data/meshes/new.nif", b"new");
    let opts = InstallOptions {
        replace: true,
        ..Default::default()
    };
    install(&i, &src, &opts).expect("replace");
    assert!(i.mods_dir().join("Cool Mod/meshes/new.nif").is_file());
    // No staging folders are left behind.
    assert_eq!(i.installed_mods().expect("mods"), ["Cool Mod"]);
    let hidden = fs::read_dir(i.mods_dir()).expect("ls").count();
    assert_eq!(hidden, 1);
}

#[test]
fn fomod_installers_are_refused_unless_ignored() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    let src = f.root.join("download/Fomod");
    put(&src, "fomod/ModuleConfig.xml", b"<config/>");
    put(&src, "00 Core/meshes/x.nif", b"x");
    put(&src, "01 Option/meshes/x.nif", b"y");
    let r = install(&i, &src, &InstallOptions::default());
    assert!(matches!(r, Err(Error::Install(m)) if m.contains("FOMOD")));
    assert!(i.installed_mods().expect("mods").is_empty());
    let opts = InstallOptions {
        ignore_fomod: true,
        ..Default::default()
    };
    install(&i, &src, &opts).expect("install");
    assert!(i.mods_dir().join("Fomod/fomod/ModuleConfig.xml").is_file());
}

fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).expect("create"));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        z.start_file(*name, opts).expect("start");
        z.write_all(data).expect("write");
    }
    z.finish().expect("finish");
}

#[test]
fn installing_a_zip_extracts_it_safely() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    let zip = f.root.join("Zipped Mod-123-1-0.zip");
    write_zip(
        &zip,
        &[
            ("Zipped\\textures\\z.dds", b"z"),
            ("Zipped/Zipped.esp", b"TES4"),
        ],
    );
    let done = install(&i, &zip, &InstallOptions::default()).expect("install");
    assert_eq!(done.name, "Zipped Mod-123-1-0");
    assert!(
        i.mods_dir()
            .join("Zipped Mod-123-1-0/textures/z.dds")
            .is_file()
    );

    let evil = f.root.join("evil.zip");
    write_zip(
        &evil,
        &[("meshes/ok.nif", b"ok"), ("../../escaped.txt", b"bad")],
    );
    let r = install(&i, &evil, &InstallOptions::default());
    assert!(matches!(r, Err(Error::Install(_))));
    assert!(!f.root.join("escaped.txt").exists());
    assert!(!i.mods_dir().join("evil").exists());
    assert_eq!(i.installed_mods().expect("mods"), ["Zipped Mod-123-1-0"]);

    let not_zip = f.root.join("broken.zip");
    fs::write(&not_zip, b"garbage").expect("write");
    assert!(matches!(
        install(&i, &not_zip, &InstallOptions::default()),
        Err(Error::Install(_))
    ));
    let seven = f.root.join("m.7z");
    fs::write(&seven, b"7z").expect("write");
    assert!(matches!(
        install(&i, &seven, &InstallOptions::default()),
        Err(Error::Install(_))
    ));
}

/// Sets the uncompressed size of the only entry of a zip, in its local
/// header and its central directory entry, to `size`.
fn lie_about_size(zip: &mut [u8], size: u32) {
    let find = |zip: &[u8], sig: &[u8]| {
        zip.windows(4)
            .position(|w| w == sig)
            .expect("zip signature")
    };
    let local = find(zip, b"PK\x03\x04");
    zip[local + 22..local + 26].copy_from_slice(&size.to_le_bytes());
    let central = find(zip, b"PK\x01\x02");
    zip[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
}

#[test]
fn zip_entries_are_streamed_and_held_to_their_declared_size() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    // A large entry arrives whole.
    let big: Vec<u8> = (0..6_000_000u32).map(|n| (n % 251) as u8).collect();
    let zip = f.root.join("Big.zip");
    {
        let mut z = zip::ZipWriter::new(fs::File::create(&zip).expect("create"));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        z.start_file("textures/big.dds", opts).expect("start");
        z.write_all(&big).expect("write");
        z.finish().expect("finish");
    }
    install(&i, &zip, &InstallOptions::default()).expect("install");
    assert_eq!(
        fs::read(i.mods_dir().join("Big/textures/big.dds")).expect("read"),
        big
    );

    // An entry that inflates past the size the archive declares (a zip
    // bomb's trick) is refused, and nothing is left behind.
    let bomb = f.root.join("Bomb.zip");
    {
        let mut z = zip::ZipWriter::new(fs::File::create(&bomb).expect("create"));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        z.start_file("textures/bomb.dds", opts).expect("start");
        z.write_all(&vec![0u8; 4_000_000]).expect("write");
        z.finish().expect("finish");
    }
    let mut bytes = fs::read(&bomb).expect("read");
    lie_about_size(&mut bytes, 1000);
    fs::write(&bomb, &bytes).expect("write");
    let r = install(&i, &bomb, &InstallOptions::default());
    assert!(matches!(r, Err(Error::Install(_))), "{r:?}");
    assert_eq!(i.installed_mods().expect("mods"), ["Big"]);
    let leftovers: Vec<_> = fs::read_dir(i.mods_dir())
        .expect("ls")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(leftovers, ["Big"]);
}

#[test]
fn an_mo2_profile_imports_mods_plugins_inis_and_saves() {
    let f = fixture();
    let mo2 = f.root.join("MO2");
    put(
        &mo2,
        "ModOrganizer.ini",
        b"[General]\ngameName=Skyrim Special Edition\ngamePath=@ByteArray(C:\\\\Nowhere)\n",
    );
    put(&mo2, "mods/Bottom/meshes/x.nif", b"bottom");
    put(&mo2, "mods/Top/meshes/x.nif", b"top");
    put(&mo2, "mods/Top/Top.esp", &tes4(0, 0, &["Skyrim.esm"], None));
    put(&mo2, "mods/Off/meshes/x.nif", b"off");
    put(&mo2, "overwrite/meshes/o.nif", b"o");
    let prof = mo2.join("profiles/Survival");
    put(&prof, "modlist.txt", b"# This file was automatically generated by Mod Organizer.\r\n+Top\r\n-Off\r\n+Stuff_separator\r\n*DLC: Dawnguard\r\n+Lost\r\n+Bottom\r\n");
    put(
        &prof,
        "plugins.txt",
        b"# comment\r\n*Top.esp\r\nOld.esp\r\n",
    );
    put(
        &prof,
        "loadorder.txt",
        b"Skyrim.esm\r\nOld.esp\r\nTop.esp\r\n",
    );
    put(
        &prof,
        "settings.ini",
        b"[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\n",
    );
    put(
        &prof,
        "Skyrim.ini",
        b"[Archive]\r\nsResourceArchiveList=Skyrim - Misc.bsa\r\n",
    );
    put(&prof, "saves/quicksave.ess", b"save");

    // The Windows game path does not exist here: the Data folder is needed.
    let mut opts = Mo2Options {
        name: "Imported".into(),
        ..Default::default()
    };
    assert!(matches!(
        import_mo2(&f.home, &prof, &opts),
        Err(Error::Mo2(_))
    ));
    assert!(
        f.home.list().expect("list").is_empty(),
        "nothing left after a failed import"
    );

    opts.game_data = Some(f.data.clone());
    let (i, report) = import_mo2(&f.home, &prof, &opts).expect("import");
    assert_eq!(report.mods, 3);
    assert_eq!(report.missing_mods, ["Lost"]);
    assert_eq!((report.inis, report.saves), (1, 1));
    assert_eq!(i.config().default_profile, "Survival");
    assert_eq!(i.profiles().expect("profiles"), ["Survival"]);
    // MO2's folders are used in place.
    assert_eq!(i.mods_dir(), mo2.join("mods"));
    let p = i.profile(None).expect("profile");
    let mods: Vec<(&str, bool)> = p
        .config()
        .mods
        .iter()
        .map(|m| (m.name.as_str(), m.enabled))
        .collect();
    assert_eq!(mods, [("Bottom", true), ("Off", false), ("Top", true)]);
    let plugins: Vec<(&str, bool)> = p
        .config()
        .plugins
        .iter()
        .map(|m| (m.name.as_str(), m.enabled))
        .collect();
    assert_eq!(
        plugins,
        [("Skyrim.esm", false), ("Old.esp", false), ("Top.esp", true)]
    );
    let r = i.resolve(None).expect("resolve");
    assert_eq!(r.ini, Some(p.dir().join("ini/Skyrim.ini")));
    assert!(r.saves.join("quicksave.ess").is_file());
    let vfs = r.vfs_builder().expect("builder").build().expect("vfs");
    assert_eq!(&*vfs.read("meshes/x.nif").expect("read"), b"top");
    assert_eq!(&*vfs.read("meshes/o.nif").expect("read"), b"o");

    // A copy owns its mods.
    let opts = Mo2Options {
        name: "Copied".into(),
        game_data: Some(f.data.clone()),
        copy: true,
    };
    let (c, _) = import_mo2(&f.home, &prof, &opts).expect("import");
    assert_eq!(c.mods_dir(), c.dir().join("mods"));
    assert!(c.mods_dir().join("Top/Top.esp").is_file());
    assert!(c.overwrite_dir().join("meshes/o.nif").is_file());
}

#[test]
fn launch_passes_the_instance_options_and_extra_arguments() {
    let f = fixture();
    let mut i = f.home.create("Main", &f.data).expect("create");
    i.config_mut().launch.args = vec!["--worldspace".into(), "Tamriel".into(), "--no-lod".into()];
    i.config_mut()
        .launch
        .env
        .insert("RUST_LOG".into(), "info".into());
    i.save().expect("save");
    let program = Path::new("/opt/skyforge/skyforge-viewer");
    let cmd = launch_command(&i, "Default", program, &["--fly".into()]);
    assert_eq!(cmd.get_program(), program.as_os_str());
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let dir = i.dir().to_string_lossy().into_owned();
    assert_eq!(
        args,
        [
            "--instance",
            &dir,
            "--profile",
            "Default",
            "--worldspace",
            "Tamriel",
            "--no-lod",
            "--fly"
        ]
    );
    let envs: Vec<_> = cmd.get_envs().collect();
    assert_eq!(envs.len(), 1);
    assert_eq!(cmd.get_current_dir(), Some(i.dir()));
    assert!(describe(&cmd).starts_with("RUST_LOG=info /opt/skyforge/skyforge-viewer --instance"));
}

#[test]
fn creation_club_plugins_load_after_the_masters_with_their_archives() {
    let f = fixture();
    put(&f.data, "ccFish.esm", &tes4(ESM, 0, &["Skyrim.esm"], None));
    put(
        &f.data,
        "ccSurvival.esl",
        &tes4(ESM | 0x200, 0, &["Skyrim.esm"], None),
    );
    bsa(&f.data, "ccFish.bsa", &[("meshes/fish.nif", b"fish bsa")]);
    put(
        &f.root,
        "Game/Skyrim.ccc",
        b"ccSurvival.esl\nccGone.esl\nccFish.esm\n",
    );
    let i = f.home.create("CC", &f.data).expect("create");
    let mut p = i.profile(None).expect("profile");
    // The profile cannot turn a Creation Club plugin off.
    p.set_plugin_enabled("ccSurvival.esl", false);
    p.save().expect("save");
    let r = i.resolve(None).expect("resolve");
    let mut want: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| (*s).to_owned()).collect();
    want.extend(["ccSurvival.esl".into(), "ccFish.esm".into()]);
    assert_eq!(r.implicit, want);
    assert_eq!(r.plugins, want);
    assert!(r.missing_plugins.is_empty());
    let vfs = r.vfs_builder().expect("builder").build().expect("vfs");
    assert_eq!(&*vfs.read("meshes/fish.nif").expect("fish"), b"fish bsa");

    let report = plugin_report(&r, &p).expect("report");
    let implicit: Vec<(&str, bool)> = report
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.implicit))
        .collect();
    assert_eq!(
        implicit[5..],
        [("ccSurvival.esl", true), ("ccFish.esm", true)]
    );
    assert!(implicit[..5].iter().all(|(_, i)| *i));
}
