//! A launcher instance on the real game data mounts exactly what the game
//! mounts from the Data folder.
//!
//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test launcher_real -- --ignored --nocapture`

use std::path::{Path, PathBuf};

use sky_game::load::{Sources, build_vfs, resolve_plugins};
use sky_launcher::{Home, Origin, conflicts};
use sky_vfs::{Source, Vfs};
use tempfile::TempDir;

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
        .expect("ls")
        .map(|e| {
            let e = e.expect("entry");
            let len = e.metadata().map_or(0, |m| m.len());
            (e.file_name().to_string_lossy().into_owned(), len)
        })
        .collect();
    v.sort();
    v
}

/// Every path has the same provider in both views; a sample is read and
/// compared byte for byte.
fn assert_same(what: &str, want: &Vfs, got: &Vfs) {
    assert_eq!(want.len(), got.len(), "{what}: path count");
    let mut paths: Vec<&str> = want.list("").collect();
    paths.sort_unstable();
    for p in &paths {
        let (a, b) = (want.source(p), got.source(p));
        let same = match (a, b) {
            (Some(Source::Archive(x)), Some(Source::Archive(y))) => x == y,
            (Some(Source::Loose(x)), Some(Source::Loose(y))) => x == y,
            _ => false,
        };
        assert!(same, "{what}: {p}: {a:?} vs {b:?}");
    }
    for p in paths.iter().step_by(4999) {
        assert_eq!(
            want.read(p).expect("read"),
            got.read(p).expect("read"),
            "{what}: {p}"
        );
    }
    println!("{what}: {} paths agree", paths.len());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_instance_on_the_real_data_mounts_what_the_game_mounts() {
    let data = data_dir();
    let before = listing(&data);
    let t = TempDir::new().expect("tmp");
    let home = Home::at(t.path().join("home"));
    let instance = home.create("Vanilla", &data).expect("create");

    // The default profile: the five masters, like the game without
    // plugins.txt.
    let r = instance.resolve(None).expect("resolve");
    let game =
        build_vfs(&data, &resolve_plugins(&data, None).expect("plugins"), None).expect("game");
    let launcher = r.vfs_builder().expect("builder").build().expect("launcher");
    assert_same("masters, launcher", &game, &launcher);
    let started = Sources::from_resolved(&r, None).expect("sources");
    assert_same(
        "masters, --instance",
        &game,
        &started.build_vfs().expect("vfs"),
    );

    // Every plugin in Data enabled, against the same plugins.txt.
    let mut names: Vec<String> = std::fs::read_dir(&data)
        .expect("ls")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let l = n.to_lowercase();
            l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
        })
        .collect();
    names.sort();
    let plugins_txt = t.path().join("plugins.txt");
    let text: String = names.iter().map(|n| format!("*{n}\n")).collect();
    std::fs::write(&plugins_txt, text).expect("write");
    let mut profile = instance.profile(None).expect("profile");
    for n in &names {
        profile.set_plugin_enabled(n, true);
    }
    profile.save().expect("save");
    let r = instance.resolve(None).expect("resolve");
    let plugins = resolve_plugins(&data, Some(&plugins_txt)).expect("plugins");
    assert_eq!(r.plugins, plugins);
    let game = build_vfs(&data, &plugins, None).expect("game");
    let launcher = r.vfs_builder().expect("builder").build().expect("launcher");
    assert_same("all plugins, launcher", &game, &launcher);
    let started = Sources::from_resolved(&r, None).expect("sources");
    assert_same(
        "all plugins, --instance",
        &game,
        &started.build_vfs().expect("vfs"),
    );
    let world = started.open_world().expect("world");
    assert_eq!(world.load_order().len(), plugins.len());
    drop(world);

    // A mod's loose file wins over the vanilla archive, and the conflict
    // view says so.
    let skeleton = "meshes/actors/character/character assets/skeleton.nif";
    let modded = instance.mods_dir().join("Skeleton Fix");
    let file = modded.join(skeleton);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&file, b"modded").expect("write");
    let mut profile = instance.profile(None).expect("profile");
    profile.sync_mods(&instance.installed_mods().expect("mods"));
    profile
        .set_mod_enabled("Skeleton Fix", true)
        .expect("enable");
    profile.save().expect("save");
    let r = instance.resolve(None).expect("resolve");
    let vfs = Sources::from_resolved(&r, None)
        .expect("sources")
        .build_vfs()
        .expect("vfs");
    assert_eq!(&*vfs.read(skeleton).expect("read"), b"modded");
    let c = conflicts(&r).expect("conflicts");
    let m = c.of(&Origin::Mod("Skeleton Fix".into())).expect("mod");
    assert_eq!(m.wins.len(), 1);
    assert_eq!(m.wins[0].path, skeleton);
    assert_eq!(m.wins[0].losers[0].origin, Origin::Data);
    println!("{skeleton} won over {}", m.wins[0].losers[0]);

    assert_eq!(listing(&data), before, "the game's Data folder was changed");
}
