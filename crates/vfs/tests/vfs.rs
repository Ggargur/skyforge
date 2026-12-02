use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sky_bsa::{ArchiveWriter, Version};
use sky_vfs::{Source, Vfs, VfsError, archives_for_plugin, normalize_path};
use tempfile::TempDir;

fn make_bsa(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let mut w = ArchiveWriter::new(Version::V105);
    for (p, d) in files {
        w.add(p, d.to_vec()).expect("add");
    }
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
fn normalize_handles_case_slashes_and_data_prefix() {
    assert_eq!(
        normalize_path("Meshes\\Actors\\Character\\Skeleton.NIF"),
        "meshes/actors/character/skeleton.nif"
    );
    assert_eq!(normalize_path("Data/Textures/a.dds"), "textures/a.dds");
    assert_eq!(normalize_path("\\data\\textures//a.dds"), "textures/a.dds");
    assert_eq!(normalize_path("/textures/a.dds"), "textures/a.dds");
    assert_eq!(normalize_path("database/x"), "database/x");
}

#[test]
fn reads_from_archive_case_insensitively() {
    let t = TempDir::new().expect("tmp");
    let a = make_bsa(t.path(), "a.bsa", &[("meshes/foo.nif", b"one")]);
    let vfs = Vfs::builder().archive(&a).build().expect("build");
    assert!(vfs.exists("Meshes\\FOO.nif"));
    assert!(vfs.exists("data/meshes/foo.nif"));
    assert!(!vfs.exists("meshes/bar.nif"));
    assert_eq!(&*vfs.read("MESHES/foo.NIF").expect("read"), b"one");
}

#[test]
fn later_archive_wins() {
    let t = TempDir::new().expect("tmp");
    let a = make_bsa(
        t.path(),
        "a.bsa",
        &[("x/f.txt", b"low"), ("x/only_a.txt", b"a")],
    );
    let b = make_bsa(t.path(), "b.bsa", &[("x/f.txt", b"high")]);
    let vfs = Vfs::builder()
        .archive(&a)
        .archive(&b)
        .build()
        .expect("build");
    assert_eq!(&*vfs.read("x/f.txt").expect("read"), b"high");
    assert_eq!(&*vfs.read("x/only_a.txt").expect("read"), b"a");
    assert_eq!(vfs.source("x/f.txt"), Some(Source::Archive(b.as_path())));
    assert_eq!(
        vfs.source("x/only_a.txt"),
        Some(Source::Archive(a.as_path()))
    );
}

#[test]
fn loose_overrides_archives_regardless_of_builder_order() {
    let t = TempDir::new().expect("tmp");
    let data = t.path().join("Data");
    put(&data, "Meshes/Foo.NIF", b"loose");
    let a = make_bsa(t.path(), "a.bsa", &[("meshes/foo.nif", b"packed")]);
    let vfs = Vfs::builder()
        .loose_dir(&data)
        .archive(&a)
        .build()
        .expect("build");
    assert_eq!(&*vfs.read("meshes/foo.nif").expect("read"), b"loose");
    assert_eq!(
        vfs.source("meshes/foo.nif"),
        Some(Source::Loose(data.join("Meshes/Foo.NIF").as_path()))
    );
}

#[test]
fn loose_index_is_recursive_and_mixed_case() {
    let t = TempDir::new().expect("tmp");
    put(t.path(), "Textures/Sub/Deep.DDS", b"d");
    let vfs = Vfs::builder().loose_dir(t.path()).build().expect("build");
    assert!(vfs.exists("textures/sub/deep.dds"));
    assert_eq!(&*vfs.read("TEXTURES\\SUB\\deep.dds").expect("read"), b"d");
}

#[test]
fn missing_file_is_not_found_error() {
    let vfs = Vfs::builder().build().expect("build");
    assert!(matches!(vfs.read("nope.txt"), Err(VfsError::NotFound(p)) if p == "nope.txt"));
    assert_eq!(vfs.source("nope.txt"), None);
}

#[test]
fn missing_archive_is_error() {
    let t = TempDir::new().expect("tmp");
    let r = Vfs::builder().archive(t.path().join("missing.bsa")).build();
    assert!(matches!(r, Err(VfsError::Archive { .. })));
}

#[test]
fn list_merges_dedups_and_filters_by_prefix() {
    let t = TempDir::new().expect("tmp");
    let data = t.path().join("d");
    put(&data, "Meshes/Actors/Wolf/wolf.nif", b"l");
    put(&data, "meshes/actors/bear.nif", b"l");
    let a = make_bsa(
        t.path(),
        "a.bsa",
        &[
            ("meshes/actors/bear.nif", b"p"),
            ("meshes/actors/draugr.nif", b"p"),
            ("meshes/armor/x.nif", b"p"),
        ],
    );
    let vfs = Vfs::builder()
        .archive(&a)
        .loose_dir(&data)
        .build()
        .expect("build");
    let mut got: Vec<&str> = vfs.list("Meshes\\Actors\\").collect();
    got.sort_unstable();
    assert_eq!(
        got,
        [
            "meshes/actors/bear.nif",
            "meshes/actors/draugr.nif",
            "meshes/actors/wolf/wolf.nif"
        ]
    );
    // Prefix without trailing slash must not match sibling folders.
    assert_eq!(vfs.list("meshes/act").count(), 0);
    assert_eq!(vfs.list("").count(), vfs.len());
    assert_eq!(vfs.len(), 4);
}

#[test]
fn archives_for_plugin_finds_case_insensitive() {
    let t = TempDir::new().expect("tmp");
    put(t.path(), "MyMod.BSA", b"x");
    put(t.path(), "mymod - textures.bsa", b"x");
    put(t.path(), "Other.bsa", b"x");
    let got = archives_for_plugin(t.path(), "MyMod.esp");
    assert_eq!(
        got,
        vec![
            t.path().join("MyMod.BSA"),
            t.path().join("mymod - textures.bsa")
        ]
    );
    assert!(archives_for_plugin(t.path(), "Nothing.esm").is_empty());
    assert!(archives_for_plugin(&t.path().join("nodir"), "MyMod.esp").is_empty());
}

#[test]
fn concurrent_reads() {
    let t = TempDir::new().expect("tmp");
    let files: Vec<(String, Vec<u8>)> = (0..32)
        .map(|i| (format!("f/{i}.bin"), vec![i as u8; 100 + i]))
        .collect();
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, d)| (p.as_str(), d.as_slice()))
        .collect();
    let a = make_bsa(t.path(), "a.bsa", &refs);
    put(t.path(), "loose/g/x.bin", b"loose");
    let vfs = Arc::new(
        Vfs::builder()
            .archive(&a)
            .loose_dir(t.path().join("loose"))
            .build()
            .expect("build"),
    );
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let vfs = Arc::clone(&vfs);
            let files = files.clone();
            std::thread::spawn(move || {
                for (p, d) in &files {
                    assert_eq!(&*vfs.read(p).expect("read"), d.as_slice());
                }
                assert_eq!(&*vfs.read("g/x.bin").expect("read"), b"loose");
            })
        })
        .collect();
    for h in handles {
        h.join().expect("thread");
    }
}

#[test]
fn vfs_is_send_sync() {
    fn assert_ss<T: Send + Sync>() {}
    assert_ss::<Vfs>();
}
