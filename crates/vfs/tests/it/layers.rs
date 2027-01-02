//! Layered loose roots (a game Data folder plus mod folders), the merged
//! top level of Data, the game's archive order and the providers of every
//! path.

use std::fs;
use std::path::{Path, PathBuf};

use sky_bsa::{ArchiveWriter, Version};
use sky_vfs::{DEFAULT_ARCHIVES, DataView, Layer, Source, Vfs, VfsError, vanilla_archive_names};
use tempfile::TempDir;

fn make_bsa(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let mut w = ArchiveWriter::new(Version::V105);
    for (p, d) in files {
        w.add(p, d.to_vec()).expect("add");
    }
    fs::create_dir_all(dir).expect("mkdir");
    let path = dir.join(name);
    fs::write(&path, w.write_to_vec().expect("write")).expect("fs write");
    path
}

fn put(dir: &Path, rel: &str, data: &[u8]) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, data).expect("write");
}

#[test]
fn later_loose_dir_wins() {
    let t = TempDir::new().expect("tmp");
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    put(&a, "Meshes/x.nif", b"a");
    put(&a, "meshes/only_a.nif", b"a");
    put(&b, "meshes/X.NIF", b"b");
    let vfs = Vfs::builder().loose_dirs([&a, &b]).build().expect("build");
    assert_eq!(&*vfs.read("meshes/x.nif").expect("read"), b"b");
    assert_eq!(&*vfs.read("meshes/only_a.nif").expect("read"), b"a");
}

#[test]
fn providers_list_every_layer_lowest_first_and_agree_with_the_vfs() {
    let t = TempDir::new().expect("tmp");
    let (data, m) = (t.path().join("Data"), t.path().join("mod"));
    let bsa = make_bsa(
        t.path(),
        "a.bsa",
        &[("meshes/x.nif", b"packed"), ("meshes/p.nif", b"packed")],
    );
    put(&data, "meshes/x.nif", b"data");
    put(&m, "Meshes/X.nif", b"mod");
    put(&m, "textures/t.dds", b"mod");
    let builder = Vfs::builder().archive(&bsa).loose_dirs([&data, &m]);
    let providers = builder.providers().expect("providers");
    assert_eq!(
        providers.layers(),
        [
            Layer::Archive(bsa.clone()),
            Layer::Loose(data.clone()),
            Layer::Loose(m.clone())
        ]
    );
    assert_eq!(providers.of("MESHES\\x.nif"), [0, 1, 2]);
    assert_eq!(providers.of("meshes/p.nif"), [0]);
    assert_eq!(providers.of("textures/t.dds"), [2]);
    assert!(providers.of("nope").is_empty());
    assert_eq!(providers.len(), 3);

    let vfs = builder.build().expect("build");
    assert_eq!(vfs.len(), providers.len());
    for (path, layers) in providers.iter() {
        let winner = &providers.layers()[*layers.last().expect("non-empty")];
        match (vfs.source(path).expect("source"), winner) {
            (Source::Archive(a), Layer::Archive(b)) => assert_eq!(a, b),
            (Source::Loose(file), Layer::Loose(root)) => assert!(file.starts_with(root)),
            other => panic!("{path}: {other:?}"),
        }
    }
}

#[test]
fn data_view_merges_the_top_level_later_root_wins() {
    let t = TempDir::new().expect("tmp");
    let (data, m) = (t.path().join("Data"), t.path().join("mod"));
    put(&data, "Skyrim.esm", b"vanilla");
    put(&data, "Mod.esp", b"old");
    put(&m, "mod.ESP", b"new");
    put(&m, "Extra.esl", b"x");
    put(&m, "meshes/deep.nif", b"x");
    let view = DataView::new([&data, &m]).expect("view");
    assert_eq!(view.roots(), [data.clone(), m.clone()]);
    assert_eq!(
        view.file("skyrim.ESM"),
        Some(data.join("Skyrim.esm").as_path())
    );
    assert_eq!(view.file("Mod.esp"), Some(m.join("mod.ESP").as_path()));
    assert_eq!(view.file("meshes"), None, "directories are not files");
    assert_eq!(view.root_of(&m.join("mod.ESP")), Some(1));
    let mut names: Vec<&str> = view.files().map(|(n, _)| n).collect();
    names.sort_unstable();
    assert_eq!(names, ["extra.esl", "mod.esp", "skyrim.esm"]);
}

/// Two names that differ only by case in one root (possible on Linux):
/// the top-level view picks the same file the loose-file index does.
#[cfg(target_os = "linux")]
#[test]
fn data_view_and_loose_index_agree_on_case_duplicates() {
    let t = TempDir::new().expect("tmp");
    let data = t.path().join("Data");
    make_bsa(&data, "Skyrim - Misc.bsa", &[("a", b"x")]);
    put(&data, "Foo.esp", b"upper");
    put(&data, "foo.esp", b"lower");
    let view = DataView::new([&data]).expect("view");
    let vfs = view
        .vfs_builder(&[], None)
        .expect("builder")
        .build()
        .expect("build");
    let chosen = std::fs::read(view.file("FOO.ESP").expect("file")).expect("read");
    assert_eq!(chosen, &*vfs.read("foo.esp").expect("read"));
}

#[test]
fn data_view_of_a_missing_root_is_an_io_error() {
    let t = TempDir::new().expect("tmp");
    let r = DataView::new([t.path().join("missing")]);
    assert!(matches!(r, Err(VfsError::Io { .. })));
}

#[test]
fn archive_order_is_vanilla_list_then_plugin_archives_through_the_roots() {
    let t = TempDir::new().expect("tmp");
    let (data, m) = (t.path().join("Data"), t.path().join("mod"));
    let misc = make_bsa(&data, "Skyrim - Misc.bsa", &[("a", b"x")]);
    let patch = make_bsa(&data, "skyrim - patch.BSA", &[("a", b"x")]);
    let upd = make_bsa(&data, "Update.bsa", &[("a", b"x")]);
    let old_mod = make_bsa(&data, "Mod.bsa", &[("a", b"x")]);
    let new_mod = make_bsa(&m, "mod.bsa", &[("a", b"x")]);
    let mod_tex = make_bsa(&m, "Mod - Textures.bsa", &[("a", b"x")]);
    let _ = old_mod;
    let view = DataView::new([&data, &m]).expect("view");
    let plugins = ["Skyrim.esm", "Update.esm", "Mod.esp"].map(String::from);
    let order = view.archive_order(&plugins, None).expect("order");
    assert_eq!(order, [misc.clone(), patch.clone(), upd, new_mod, mod_tex]);
    // The INI's list replaces the defaults; names it gives that do not
    // exist are skipped.
    let ini = "[Archive]\nsResourceArchiveList=Skyrim - Patch.bsa, Gone.bsa\nsResourceArchiveList2=Skyrim - Misc.bsa\n";
    let order = view.archive_order(&[], Some(ini)).expect("order");
    assert_eq!(order, [patch, misc]);
}

#[test]
fn archive_order_without_vanilla_archives_is_an_error() {
    let t = TempDir::new().expect("tmp");
    let view = DataView::new([t.path()]).expect("view");
    assert!(matches!(
        view.archive_order(&[], None),
        Err(VfsError::NoVanillaArchives(_))
    ));
}

#[test]
fn vfs_builder_mounts_archives_then_every_root() {
    let t = TempDir::new().expect("tmp");
    let (data, m) = (t.path().join("Data"), t.path().join("mod"));
    make_bsa(
        &data,
        "Skyrim - Misc.bsa",
        &[("meshes/a.nif", b"packed"), ("meshes/b.nif", b"packed")],
    );
    make_bsa(&m, "Mod.bsa", &[("meshes/b.nif", b"mod bsa")]);
    put(&data, "meshes/a.nif", b"data");
    put(&m, "meshes/a.nif", b"mod");
    let view = DataView::new([&data, &m]).expect("view");
    let vfs = view
        .vfs_builder(&["Mod.esp".into()], None)
        .expect("builder")
        .build()
        .expect("build");
    assert_eq!(&*vfs.read("meshes/a.nif").expect("read"), b"mod");
    assert_eq!(&*vfs.read("meshes/b.nif").expect("read"), b"mod bsa");
}

#[test]
fn default_archive_list_puts_patch_last_and_ini_lists_override_it() {
    let v = vanilla_archive_names(None);
    assert_eq!(v.len(), DEFAULT_ARCHIVES.len());
    assert_eq!(v.first().map(String::as_str), Some("Skyrim - Misc.bsa"));
    assert_eq!(v.last().map(String::as_str), Some("Skyrim - Patch.bsa"));
    let ini = "[Archive]\nsResourceArchiveList=A.bsa, B.bsa\nSRESOURCEARCHIVELIST2 = C.bsa\n";
    assert_eq!(
        vanilla_archive_names(Some(ini)),
        ["A.bsa", "B.bsa", "C.bsa"]
    );
    assert_eq!(vanilla_archive_names(Some("[General]\n")).len(), 18);
}

#[test]
fn an_ini_that_is_not_utf8_is_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let ini = dir.path().join("Skyrim.ini");
    // "; café" as an older editor wrote it, then a setting.
    std::fs::write(&ini, b"; caf\xe9\r\n[Archive]\r\n").expect("write");
    let text = sky_vfs::read_ini(&ini).expect("read");
    assert_eq!(text, "; caf\u{e9}\r\n[Archive]\r\n");
}
