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

/// SSE `Skyrim_Default.ini` `sResourceArchiveList`, then
/// `sResourceArchiveList2`, in the game's order (later archives win).
pub const DEFAULT_ARCHIVES: [&str; 18] = [
    "Skyrim - Misc.bsa",
    "Skyrim - Shaders.bsa",
    "Skyrim - Interface.bsa",
    "Skyrim - Animations.bsa",
    "Skyrim - Meshes0.bsa",
    "Skyrim - Meshes1.bsa",
    "Skyrim - Sounds.bsa",
    "Skyrim - Voices_en0.bsa",
    "Skyrim - Textures0.bsa",
    "Skyrim - Textures1.bsa",
    "Skyrim - Textures2.bsa",
    "Skyrim - Textures3.bsa",
    "Skyrim - Textures4.bsa",
    "Skyrim - Textures5.bsa",
    "Skyrim - Textures6.bsa",
    "Skyrim - Textures7.bsa",
    "Skyrim - Textures8.bsa",
    "Skyrim - Patch.bsa",
];

/// Reads `sResourceArchiveList` and `sResourceArchiveList2` from an INI's
/// text (any section; keys case-insensitive), concatenated in that order.
/// `None` when neither key is present.
pub fn parse_ini_archives(text: &str) -> Option<Vec<String>> {
    let mut lists: [Option<Vec<String>>; 2] = [None, None];
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let slot = match k.trim().to_ascii_lowercase().as_str() {
            "sresourcearchivelist" => 0,
            "sresourcearchivelist2" => 1,
            _ => continue,
        };
        lists[slot] = Some(
            v.split(',')
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
                .collect(),
        );
    }
    if lists.iter().all(Option::is_none) {
        return None;
    }
    Some(lists.into_iter().flatten().flatten().collect())
}

/// Vanilla archive names in mount order: the INI's lists when `ini_text`
/// has them, else [`DEFAULT_ARCHIVES`].
pub fn vanilla_archive_names(ini_text: Option<&str>) -> Vec<String> {
    ini_text
        .and_then(parse_ini_archives)
        .unwrap_or_else(|| DEFAULT_ARCHIVES.iter().map(|s| (*s).to_owned()).collect())
}

/// Archive mount order, lowest priority first: the vanilla list in the
/// game's INI order (files that do not exist are skipped), then each
/// plugin's own archives in load order.
pub fn archive_paths(
    data: &Path,
    plugins: &[String],
    ini_text: Option<&str>,
) -> Result<Vec<PathBuf>> {
    let files: Vec<(String, PathBuf)> = std::fs::read_dir(data)
        .with_context(|| format!("reading {}", data.display()))?
        .filter_map(|e| e.ok())
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
        .collect();
    let mut out: Vec<PathBuf> = vanilla_archive_names(ini_text)
        .iter()
        .filter_map(|n| {
            let n = n.to_lowercase();
            files.iter().find(|(f, _)| *f == n).map(|(_, p)| p.clone())
        })
        .collect();
    if out.is_empty() {
        bail!(
            "no vanilla archives from the archive list found in {}",
            data.display()
        );
    }
    for p in plugins {
        for a in archives_for_plugin(data, p) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    Ok(out)
}

/// The asset probe of a world (see `sky_world::World::with_asset_probe`):
/// whether a normalised path exists in the mounted files.
pub fn asset_probe(vfs: &std::sync::Arc<Vfs>) -> sky_world::AssetProbe {
    let vfs = std::sync::Arc::clone(vfs);
    std::sync::Arc::new(move |path: &str| vfs.exists(path))
}

/// Mounts the archives for `plugins`, then loose files from `data` over
/// them (as the game does).
pub fn build_vfs(data: &Path, plugins: &[String], ini: Option<&Path>) -> Result<Vfs> {
    let text = ini
        .map(|p| std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display())))
        .transpose()?;
    let archives = archive_paths(data, plugins, text.as_deref())?;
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

    #[test]
    fn default_order_puts_patch_last_and_textures_before_it() {
        let v = vanilla_archive_names(None);
        assert_eq!(v.first().map(String::as_str), Some("Skyrim - Misc.bsa"));
        assert_eq!(v.last().map(String::as_str), Some("Skyrim - Patch.bsa"));
        let t8 = v.iter().position(|n| n.ends_with("Textures8.bsa"));
        assert_eq!(t8, Some(v.len() - 2));
    }

    #[test]
    fn ini_lists_override_the_defaults_in_order() {
        let ini = "[Archive]\nsResourceArchiveList=A.bsa, B.bsa\nSRESOURCEARCHIVELIST2 = C.bsa\n";
        assert_eq!(
            vanilla_archive_names(Some(ini)),
            ["A.bsa", "B.bsa", "C.bsa"]
        );
        assert_eq!(vanilla_archive_names(Some("[General]\n")).len(), 18);
    }
}
