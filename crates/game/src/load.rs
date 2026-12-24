//! Load-order and virtual-filesystem setup for the viewer.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sky_loadorder::{IMPLICIT_PLUGINS, implicit_plugins, parse_plugins_txt, read_ccc};
use sky_vfs::{DataView, Vfs};

/// The plugins the game loads, as the original does: the five masters,
/// then the Creation Club plugins of `ccc` (the text of `Skyrim.ccc`, if
/// any), then the active plugins of `plugins_txt` (if given); only those
/// that satisfy `exists` (the masters always), without duplicates
/// (case-insensitive).
pub fn plugin_names(
    plugins_txt: Option<&str>,
    ccc: Option<&str>,
    exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut out = implicit_plugins(ccc, &exists);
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

/// Reads `plugins_txt` (if any) and `Skyrim.ccc` (see
/// [`sky_loadorder::read_ccc`]) and resolves the plugins to load.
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
    let ccc = read_ccc(data);
    let out = plugin_names(text.as_deref(), ccc.as_deref(), |n| {
        names.contains(&n.to_lowercase())
    });
    for m in IMPLICIT_PLUGINS {
        if !exists_in(data, m) {
            bail!("{m} not found in {}", data.display());
        }
    }
    Ok(out)
}

pub use sky_vfs::{DEFAULT_ARCHIVES, parse_ini_archives, vanilla_archive_names};

/// Archive mount order, lowest priority first: the vanilla list in the
/// game's INI order (files that do not exist are skipped), then each
/// plugin's own archives in load order.
pub fn archive_paths(
    data: &Path,
    plugins: &[String],
    ini_text: Option<&str>,
) -> Result<Vec<PathBuf>> {
    Ok(DataView::new([data])?.archive_order(plugins, ini_text)?)
}

/// Where the game's files come from: the Data folder alone, or a launcher
/// instance's Data with its enabled mods and Overwrite layered over it.
#[derive(Debug, Clone)]
pub struct Sources {
    /// The game's own Data folder.
    pub data: PathBuf,
    /// Loose roots, lowest priority first; the first is `data`.
    pub roots: Vec<PathBuf>,
    /// Plugins in load order, masters first.
    pub plugins: Vec<String>,
    /// INI whose archive list gives the vanilla archive order.
    pub ini: Option<PathBuf>,
}

impl Sources {
    /// The Data folder alone, with the active plugins of `plugins_txt`
    /// (see [`resolve_plugins`]).
    pub fn from_data(data: &Path, plugins_txt: Option<&Path>, ini: Option<&Path>) -> Result<Self> {
        Ok(Sources {
            data: data.to_path_buf(),
            roots: vec![data.to_path_buf()],
            plugins: resolve_plugins(data, plugins_txt)?,
            ini: ini.map(Path::to_path_buf),
        })
    }

    /// A launcher instance's merged view: the same roots, plugins and INI
    /// the launcher shows. `ini` overrides the instance's INI.
    pub fn from_resolved(r: &sky_launcher::Resolved, ini: Option<&Path>) -> Result<Self> {
        let s = Sources {
            data: r.game_data.clone(),
            roots: r.root_paths(),
            plugins: r.plugins.clone(),
            ini: ini.map(Path::to_path_buf).or_else(|| r.ini.clone()),
        };
        let view = s.data_view()?;
        for m in IMPLICIT_PLUGINS {
            if view.file(m).is_none() {
                bail!("{m} not found in {} or its mods", s.data.display());
            }
        }
        Ok(s)
    }

    /// The top level of the merged Data folder.
    pub fn data_view(&self) -> Result<DataView> {
        Ok(DataView::new(&self.roots)?)
    }

    /// The text of [`ini`](Self::ini), if any.
    pub fn ini_text(&self) -> Result<Option<String>> {
        self.ini
            .as_ref()
            .map(|p| std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display())))
            .transpose()
    }

    /// Mounts the archives for the plugins, then the loose files of every
    /// root over them (as the game does).
    pub fn build_vfs(&self) -> Result<Vfs> {
        let builder = self
            .data_view()?
            .vfs_builder(&self.plugins, self.ini_text()?.as_deref())?;
        Ok(builder.build()?)
    }

    /// Each plugin with the file the merged Data folder has for it.
    pub fn plugin_files(&self) -> Result<Vec<(String, PathBuf)>> {
        let view = self.data_view()?;
        Ok(self
            .plugins
            .iter()
            .map(|n| {
                let path = view
                    .file(n)
                    .map_or_else(|| self.data.join(n), Path::to_path_buf);
                (n.clone(), path)
            })
            .collect())
    }

    /// Opens and indexes the plugins.
    pub fn open_world(&self) -> Result<sky_world::World<'static>> {
        let files = self.plugin_files()?;
        sky_world::World::open_files(&files).context("indexing plugins")
    }
}

/// The asset reader of a world (see `sky_world::World::with_asset_reader`).
pub fn asset_reader(vfs: &std::sync::Arc<Vfs>) -> sky_world::AssetReader {
    let vfs = std::sync::Arc::clone(vfs);
    std::sync::Arc::new(move |path: &str| vfs.read(path).ok().map(|b| b.to_vec()))
}

/// The asset probe of a world (see `sky_world::World::with_asset_probe`):
/// whether a normalised path exists in the mounted files.
pub fn asset_probe(vfs: &std::sync::Arc<Vfs>) -> sky_world::AssetProbe {
    let vfs = std::sync::Arc::clone(vfs);
    std::sync::Arc::new(move |path: &str| vfs.exists(path))
}

/// Opens a launcher instance (by name, or the path of its folder) and
/// resolves `profile` (default: the instance's), warning about enabled
/// mods and plugins that are missing.
pub fn resolve_instance(
    name_or_path: &str,
    profile: Option<&str>,
) -> Result<sky_launcher::Resolved> {
    let instance = sky_launcher::find_instance(name_or_path)
        .with_context(|| format!("opening instance {name_or_path}"))?;
    let r = instance
        .resolve(profile)
        .with_context(|| format!("resolving instance {}", instance.name()))?;
    for m in &r.missing_mods {
        eprintln!("warning: enabled mod {m} is not installed");
    }
    for p in &r.missing_plugins {
        eprintln!("warning: enabled plugin {p} is in no enabled mod or Data");
    }
    Ok(r)
}

/// Mounts the archives for `plugins`, then loose files from `data` over
/// them (as the game does).
pub fn build_vfs(data: &Path, plugins: &[String], ini: Option<&Path>) -> Result<Vfs> {
    Sources {
        data: data.to_path_buf(),
        roots: vec![data.to_path_buf()],
        plugins: plugins.to_vec(),
        ini: ini.map(Path::to_path_buf),
    }
    .build_vfs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masters_first_then_active_existing_plugins() {
        let txt = "# comment\n*Mod.esp\nInactive.esp\n*Missing.esp\n*skyrim.esm\n";
        let v = plugin_names(Some(txt), None, |n| n != "Missing.esp");
        assert_eq!(v[..5], IMPLICIT_PLUGINS);
        assert_eq!(v[5..], ["Mod.esp"]);
    }

    #[test]
    fn no_plugins_txt_gives_just_the_masters() {
        assert_eq!(plugin_names(None, None, |_| true).len(), 5);
    }

    #[test]
    fn creation_club_plugins_in_data_load_right_after_the_masters() {
        let ccc = "ccFish.esm\nccGone.esl\nccSurvival.esl\n";
        let txt = "*Mod.esp\n*ccsurvival.esl\n";
        let v = plugin_names(Some(txt), Some(ccc), |n| n != "ccGone.esl");
        assert_eq!(v[..5], IMPLICIT_PLUGINS);
        assert_eq!(v[5..], ["ccFish.esm", "ccSurvival.esl", "Mod.esp"]);
    }

    #[test]
    fn resolve_reads_skyrim_ccc_beside_data() {
        let t = tempfile::TempDir::new().expect("tmp");
        let data = t.path().join("Data");
        std::fs::create_dir(&data).expect("mkdir");
        for n in IMPLICIT_PLUGINS.iter().chain(&["ccA.esl"]) {
            std::fs::write(data.join(n), b"").expect("write");
        }
        std::fs::write(t.path().join("Skyrim.ccc"), "ccA.esl\nccB.esl").expect("ccc");
        let v = resolve_plugins(&data, None).expect("resolve");
        assert_eq!(v[5..], ["ccA.esl"]);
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
