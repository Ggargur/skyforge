//! The census of the events the masters' scripts handle: every name an
//! engine script declares, the number of scripts with a handler of it, and
//! whether anything here sends it. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it events_census:: -- --ignored --nocapture`.
//!
//! "Sent" is read from the sources: the name stands in quotes in
//! `sky-runtime` or `sky-game`. It does not say that every case the
//! original sends it in is covered.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use sky_pex::Pex;

use crate::natives_census::ARCHIVES;

/// Not the engine's to send: the `GotoState` the compiler writes into the
/// scripts calls them.
const STATE_EVENTS: [&str; 2] = ["onbeginstate", "onendstate"];

/// The events handled by some script and sent by nothing, in lower case
/// (#514). A change that sends one takes it off.
const NOT_SENT: &[&str] = &[
    "onattachedtocell",
    "ondetachedfromcell",
    "ongetup",
    "ongrab",
    "onplayerbowshot",
    "onplayerloadgame",
    "onsit",
    "onspellcast",
    "onstoryaddtoplayer",
    "onstoryassaultactor",
    "onstorychangelocation",
    "onstorycrimegold",
    "onstoryincreaseskill",
    "onstorykillactor",
    "onstoryscript",
    "ontrackedstatsevent",
    "ontranslationalmostcomplete",
    "ontranslationcomplete",
    "ontranslationfailed",
    "onwardhit",
];

/// The quoted `On...` names of the sources below `dir`, in lower case.
fn quoted(dir: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("sources") {
        let path = entry.expect("source").path();
        if path.is_dir() {
            quoted(&path, out);
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("source");
        for part in text.split("\"On").skip(1) {
            let rest: String = part.chars().take_while(char::is_ascii_alphabetic).collect();
            if part[rest.len()..].starts_with('"') {
                out.insert(format!("on{}", rest.to_ascii_lowercase()));
            }
        }
    }
}

#[test]
#[ignore]
fn events_the_masters_handle() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let names: Vec<String> = vfs
        .list("scripts/")
        .filter(|p| p.ends_with(".pex"))
        .map(str::to_owned)
        .collect();
    // Events are what the engine's scripts (those that declare natives)
    // declare by a name that begins with "On"; the others handle them.
    let mut declared = BTreeSet::new();
    let mut handlers: Vec<BTreeSet<String>> = Vec::new();
    for path in names {
        let Ok(bytes) = vfs.read(&path) else { continue };
        let pex = Pex::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        for o in &pex.objects {
            let functions: Vec<_> = o.states.iter().flat_map(|s| &s.functions).collect();
            let engine = functions.iter().any(|f| f.function.is_native());
            let on: BTreeSet<String> = functions
                .iter()
                .map(|f| pex.name(f.name).to_ascii_lowercase())
                .filter(|n| n.starts_with("on") && !STATE_EVENTS.contains(&n.as_str()))
                .collect();
            if engine {
                declared.extend(on);
            } else {
                handlers.push(on);
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sent = BTreeSet::new();
    for name in ["runtime/src", "game/src"] {
        quoted(&crates.join(name), &mut sent);
    }
    let mut scripts: BTreeMap<&str, usize> = BTreeMap::new();
    for on in &handlers {
        for name in on.iter().filter(|n| declared.contains(*n)) {
            *scripts.entry(name).or_default() += 1;
        }
    }
    let mut rows: Vec<_> = scripts.iter().collect();
    rows.sort_by_key(|&(&name, &n)| (std::cmp::Reverse(n), name));
    println!("| Event | Scripts | Sent |\n|---|---|---|");
    for &(&name, &n) in &rows {
        println!("| `{name}` | {n} | {} |", sent.contains(name));
    }
    let missing: Vec<&str> = scripts
        .keys()
        .copied()
        .filter(|n| !sent.contains(*n))
        .collect();
    assert!(sent.contains("onactivate"), "the sources were read");
    assert_eq!(missing, NOT_SENT, "events handled and never sent");
}
