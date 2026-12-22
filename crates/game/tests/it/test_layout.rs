//! The layout of the workspace's tests: one integration test binary per
//! crate, and no test file that nothing compiles.

use std::fs;
use std::path::{Path, PathBuf};

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|e| e.expect("directory entry").path())
        .collect();
    all.sort();
    all
}

fn crates() -> Vec<PathBuf> {
    let all = entries(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    assert!(all.len() > 10, "the workspace's crates: {all:?}");
    all
}

fn is_rust(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "rs")
}

/// Cargo makes a binary of each `tests/*.rs` and each `tests/*/main.rs`.
#[test]
fn a_crate_has_one_integration_test_binary() {
    for krate in crates() {
        let binaries: Vec<_> = entries(&krate.join("tests"))
            .into_iter()
            .filter(|p| is_rust(p) || p.join("main.rs").is_file())
            .collect();
        assert!(
            binaries.len() <= 1,
            "each test binary links the whole engine again; put the tests in tests/it: {binaries:?}"
        );
    }
}

/// A file `main.rs` has no `mod` line for is never compiled: its tests
/// would pass by not running.
#[test]
fn every_file_of_a_test_binary_is_part_of_it() {
    let mut files = 0;
    for krate in crates() {
        let it = krate.join("tests/it");
        // No main.rs: none of the directory's files is compiled.
        let main = fs::read_to_string(it.join("main.rs")).unwrap_or_default();
        for p in entries(&it) {
            let name = p.file_stem().and_then(|n| n.to_str()).expect("a name");
            if name == "main" || !(is_rust(&p) || p.join("mod.rs").is_file()) {
                continue;
            }
            files += 1;
            let line = format!("mod {name};");
            assert!(
                main.lines().any(|l| l.trim() == line),
                "{} has no `{line}` in the main.rs beside it",
                p.display()
            );
        }
    }
    assert!(files > 100, "only {files} test files found");
}
