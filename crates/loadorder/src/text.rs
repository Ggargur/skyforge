//! Parsing of `plugins.txt`, `loadorder.txt` and `Skyrim.ccc`.

/// One line of `plugins.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginEntry {
    pub name: String,
    pub active: bool,
}

/// Plugins the game always loads first, in this order.
pub const IMPLICIT_PLUGINS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Parses SSE `plugins.txt`: `*Name` is active, bare `Name` inactive.
pub fn parse_plugins_txt(text: &str) -> Vec<PluginEntry> {
    lines(text)
        .filter_map(|l| {
            let (active, name) = match l.strip_prefix('*') {
                Some(n) => (true, n.trim()),
                None => (false, l),
            };
            (!name.is_empty()).then(|| PluginEntry {
                name: name.to_string(),
                active,
            })
        })
        .collect()
}

/// Parses `loadorder.txt` (or `Skyrim.ccc`): one plugin name per line.
pub fn parse_loadorder_txt(text: &str) -> Vec<String> {
    lines(text)
        .map(|l| l.trim_start_matches('*').trim().to_string())
        .collect()
}

/// The implicitly active plugins: the official masters, then the Creation
/// Club plugins from `Skyrim.ccc` (if given) that satisfy `exists`.
pub fn implicit_plugins(ccc: Option<&str>, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| s.to_string()).collect();
    if let Some(ccc) = ccc {
        for n in parse_loadorder_txt(ccc) {
            if exists(&n) && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                out.push(n);
            }
        }
    }
    out
}

/// The text of `Skyrim.ccc` for the game whose Data folder is `data`:
/// the game reads it from its own folder (beside `SkyrimSE.exe`, the
/// parent of Data); a copy inside Data is used when there is none there.
/// `None` when neither exists.
pub fn read_ccc(data: &std::path::Path) -> Option<String> {
    data.parent()
        .map(|game| game.join("Skyrim.ccc"))
        .into_iter()
        .chain([data.join("Skyrim.ccc")])
        .find_map(|p| std::fs::read_to_string(p).ok())
}

/// `implicit` followed by the `listed` names that are not already implicit.
pub fn merge_order(implicit: &[String], listed: &[String]) -> Vec<String> {
    let mut out = implicit.to_vec();
    for n in listed {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.clone());
        }
    }
    out
}
