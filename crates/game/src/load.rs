//! Load-order and virtual-filesystem setup for the viewer.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sky_loadorder::{IMPLICIT_PLUGINS, parse_plugins_txt};
use sky_vfs::{Vfs, archives_for_plugin};

/// The five masters, then the active plugins of `plugins_txt` (if given)
/// that satisfy `exists`, without duplicates (case-insensitive).
pub fn plugin_names(plugins_txt: Option<&str>, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = IMPLICIT_PLUGINS.iter().map(|s| (*s).to_owned()).collect();
    for e in plugins_txt.map(parse_plugins_txt).unwrap_or_default() {
        if e.active && exists(&e.name) && !out.iter().any(|o| o.eq_ignore_ascii_case(&e.name)) {
            out.push(e.name);
        }
    }
    out
}

/// Whether `name` exists in `dir`, ignoring case.
fn exists_in(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.filter_map(std::result::Result::ok)
            .any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
    })
}

/// Reads `plugins_txt` (if any) and resolves the plugins to load.
pub fn resolve_plugins(data: &Path, plugins_txt: Option<&Path>) -> Result<Vec<String>> {
    let text = plugins_txt
        .map(|p| std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display())))
        .transpose()?;
    let names: Vec<String> = std::fs::read_dir(data)
        .with_context(|| format!("reading {}", data.display()))?
        .filter_map(|e| {
            e.ok()
                .map(|e| e.file_name().to_string_lossy().to_lowercase())
        })
        .collect();
    let out = plugin_names(text.as_deref(), |n| names.contains(&n.to_lowercase()));
    for m in IMPLICIT_PLUGINS {
        if !exists_in(data, m) {
            bail!("{m} not found in {}", data.display());
        }
    }
    Ok(out)
}

/// Archive mount order, lowest priority first: vanilla `Skyrim - *.bsa`,
/// then each plugin's own archives in load order.
pub fn archive_paths(data: &Path, plugins: &[String]) -> Result<Vec<PathBuf>> {
    let mut vanilla: Vec<PathBuf> = std::fs::read_dir(data)
        .with_context(|| format!("reading {}", data.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.to_lowercase().starts_with("skyrim - ") && n.to_lowercase().ends_with(".bsa")
            })
        })
        .collect();
    vanilla.sort();
    if vanilla.is_empty() {
        bail!("no `Skyrim - *.bsa` archives in {}", data.display());
    }
    let mut out = vanilla;
    for p in plugins {
        for a in archives_for_plugin(data, p) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    Ok(out)
}

/// Mounts the archives for `plugins`, then loose files from `data` over
/// them (as the game does).
pub fn build_vfs(data: &Path, plugins: &[String]) -> Result<Vfs> {
    let archives = archive_paths(data, plugins)?;
    Ok(Vfs::builder().archives(archives).loose_dir(data).build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masters_first_then_active_existing_plugins() {
        let txt = "# comment\n*Mod.esp\nInactive.esp\n*Missing.esp\n*skyrim.esm\n";
        let v = plugin_names(Some(txt), |n| n != "Missing.esp");
        assert_eq!(v[..5], IMPLICIT_PLUGINS);
        assert_eq!(v[5..], ["Mod.esp"]);
    }

    #[test]
    fn no_plugins_txt_gives_just_the_masters() {
        assert_eq!(plugin_names(None, |_| true).len(), 5);
    }
}
