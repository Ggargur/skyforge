//! Integration tests against a real Skyrim SE `Data/` directory.
//!
//! Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test -p sky-bsa -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use sky_bsa::{Archive, Version, hash};

fn data_dir() -> PathBuf {
    PathBuf::from(
        std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the game's Data directory"),
    )
}

fn latin1(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| u8::try_from(c).expect("non latin-1 char in name"))
        .collect()
}

/// Open an archive, check every stored hash against its name, then extract
/// and decompress every file. Returns (file count, stored bytes, output bytes).
fn verify_archive(name: &str) -> (usize, u64, u64) {
    let path = data_dir().join(name);
    let t0 = Instant::now();
    let a = Archive::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    let open_time = t0.elapsed();
    assert_eq!(a.header().version, Version::V105, "{name}");
    assert_eq!(a.len(), a.header().file_count as usize);

    let mut bad_hashes = Vec::new();
    for e in a.files() {
        let p = e.path();
        assert_eq!(p, p.to_lowercase(), "path not lowercase");
        assert!(!p.contains('\\'), "path has backslash");
        let (dir, file) = p.rsplit_once('/').unwrap_or(("", p));
        let dir = dir.replace('/', "\\");
        if hash::hash_folder_bytes(&latin1(&dir)) != e.folder_hash()
            || hash::hash_file_bytes(&latin1(file)) != e.name_hash()
        {
            bad_hashes.push(p.to_owned());
        }
        // Lookup must find this exact entry, with any case/separator style.
        let upper = p.to_uppercase().replace('/', "\\");
        assert!(std::ptr::eq(a.get(p).expect("get"), e), "{p}");
        assert!(
            std::ptr::eq(a.get(&upper).expect("get upper"), e),
            "{upper}"
        );
    }
    assert!(
        bad_hashes.is_empty(),
        "{name}: hash mismatches: {:?}",
        &bad_hashes[..bad_hashes.len().min(10)]
    );

    let t1 = Instant::now();
    let (mut stored, mut out, mut compressed, mut touched) = (0u64, 0u64, 0usize, 0u64);
    for e in a.files() {
        let d = a
            .read(e)
            .unwrap_or_else(|err| panic!("{name}: {}: {err}", e.path()));
        stored += u64::from(e.stored_size());
        out += d.len() as u64;
        // Touch every page so zero-copy (borrowed) reads are actually faulted in.
        touched = d
            .iter()
            .step_by(4096)
            .fold(touched, |acc, &b| acc.wrapping_add(u64::from(b)));
        compressed += usize::from(e.is_compressed());
    }
    let secs = t1.elapsed().as_secs_f64();
    std::hint::black_box(touched);
    println!(
        "{name}: flags {:#x} file_flags {:#x}, {} folders, {} files ({compressed} compressed), \
         open {:.1} ms, extracted {:.1} MiB stored -> {:.1} MiB in {:.2} s = {:.0} MiB/s out ({:.0} MiB/s in)",
        a.header().archive_flags.0,
        a.header().file_flags.0,
        a.header().folder_count,
        a.len(),
        open_time.as_secs_f64() * 1e3,
        stored as f64 / 1048576.0,
        out as f64 / 1048576.0,
        secs,
        out as f64 / 1048576.0 / secs,
        stored as f64 / 1048576.0 / secs,
    );
    (a.len(), stored, out)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn meshes0() {
    verify_archive("Skyrim - Meshes0.bsa");
    let a = Archive::open(data_dir().join("Skyrim - Meshes0.bsa")).expect("open");
    let e = a
        .get("Meshes\\Actors\\Character\\Character Assets\\skeleton.nif")
        .expect("skeleton.nif present");
    let d = a.read(e).expect("read");
    assert!(
        d.starts_with(b"Gamebryo File Format"),
        "{:?}",
        &d[..d.len().min(40)]
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn textures0() {
    verify_archive("Skyrim - Textures0.bsa");
    let a = Archive::open(data_dir().join("Skyrim - Textures0.bsa")).expect("open");
    let e = a
        .files()
        .find(|e| e.path().ends_with(".dds"))
        .expect("a dds");
    assert!(a.read(e).expect("read").starts_with(b"DDS "));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn misc() {
    verify_archive("Skyrim - Misc.bsa");
}

/// Every vanilla `Skyrim - *.bsa`, with an aggregate throughput figure.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn all_vanilla_archives() {
    let mut names: Vec<String> = std::fs::read_dir(data_dir())
        .expect("read Data")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("Skyrim - ") && n.to_ascii_lowercase().ends_with(".bsa"))
        .collect();
    names.sort();
    assert!(!names.is_empty());
    // The largest first, two at a time: each one read is mapped whole.
    names.sort_by_key(|n| {
        std::cmp::Reverse(std::fs::metadata(data_dir().join(n)).map_or(0, |m| m.len()))
    });
    let t = Instant::now();
    let next = AtomicUsize::new(0);
    let totals: Vec<(usize, u64, u64)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..2)
            .map(|_| {
                s.spawn(|| {
                    let mut sum = (0, 0, 0);
                    while let Some(n) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let (f, st, o) = verify_archive(n);
                        sum = (sum.0 + f, sum.1 + st, sum.2 + o);
                    }
                    sum
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let (files, stored, out) = totals
        .iter()
        .fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2));
    let secs = t.elapsed().as_secs_f64();
    println!(
        "TOTAL {} archives, {files} files, {:.1} MiB stored -> {:.1} MiB in {:.1} s ({:.0} MiB/s out)",
        names.len(),
        stored as f64 / 1048576.0,
        out as f64 / 1048576.0,
        secs,
        out as f64 / 1048576.0 / secs
    );
}
