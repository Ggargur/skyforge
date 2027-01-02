//! The merged view of an instance and profile: which folders the game
//! sees, in which order, and which plugins it loads.

use std::path::{Path, PathBuf};

use sky_loadorder::{Issue, LoadOrder, PluginInfo, implicit_plugins, read_ccc};
use sky_vfs::{DataView, VfsBuilder};

use crate::error::{Result, io};
use crate::instance::{Instance, Profile};

/// Where a file of the merged view comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    /// The game's own Data folder.
    Data,
    /// The mod of this name.
    Mod(String),
    /// The instance's Overwrite folder.
    Overwrite,
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Data => f.write_str("<Data>"),
            Origin::Mod(m) => f.write_str(m),
            Origin::Overwrite => f.write_str("<Overwrite>"),
        }
    }
}

/// One loose root of the merged view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// What it is.
    pub origin: Origin,
    /// Its folder.
    pub path: PathBuf,
}

/// Everything the game needs to start from an instance and profile.
///
/// The merged view is: every archive the game loads (the vanilla archive
/// list, then each loaded plugin's own archives, found through the merged
/// top level), under every loose root in [`roots`](Self::roots) order (the
/// game's Data, enabled mods lowest priority first, Overwrite). As in the
/// original game, loose files beat archives whatever the mod priority.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The instance's name.
    pub instance: String,
    /// The instance folder.
    pub instance_dir: PathBuf,
    /// The profile's name.
    pub profile: String,
    /// The game's Data folder.
    pub game_data: PathBuf,
    /// Loose roots, lowest priority first.
    pub roots: Vec<Root>,
    /// The plugins the game loads whatever the profile says: the official
    /// masters, then the Creation Club plugins `Skyrim.ccc` lists that the
    /// merged view has, in that order.
    pub implicit: Vec<String>,
    /// Plugins to load in order: [`implicit`](Self::implicit), then the
    /// profile's enabled plugins that exist in the merged view, masters before other
    /// plugins (the order [`LoadOrder::build`] gives, so plugin archives
    /// mount in the order their plugins load).
    pub plugins: Vec<String>,
    /// The INI with the archive list (`Skyrim.ini` in the INI folder), if
    /// it exists.
    pub ini: Option<PathBuf>,
    /// Where saves go.
    pub saves: PathBuf,
    /// Enabled mods whose folder is gone.
    pub missing_mods: Vec<String>,
    /// Enabled plugins no root provides.
    pub missing_plugins: Vec<String>,
}

impl Instance {
    /// Resolves profile `profile` (or the default) into the game's view.
    pub fn resolve(&self, profile: Option<&str>) -> Result<Resolved> {
        let profile = self.profile(profile)?;
        self.resolve_profile(&profile)
    }

    /// [`resolve`](Self::resolve) for an opened profile.
    pub fn resolve_profile(&self, profile: &Profile) -> Result<Resolved> {
        let installed = self.installed_mods()?;
        let mods_dir = self.mods_dir();
        let mut roots = vec![Root {
            origin: Origin::Data,
            path: self.game_data().to_path_buf(),
        }];
        let mut missing_mods = Vec::new();
        for m in profile.config().mods.iter().filter(|m| m.enabled) {
            match installed.iter().find(|i| i.eq_ignore_ascii_case(&m.name)) {
                Some(real) => {
                    if !roots.iter().any(|r| r.origin == Origin::Mod(real.clone())) {
                        roots.push(Root {
                            origin: Origin::Mod(real.clone()),
                            path: mods_dir.join(real),
                        });
                    }
                }
                None => missing_mods.push(m.name.clone()),
            }
        }
        let overwrite = self.overwrite_dir();
        if overwrite.is_dir() {
            roots.push(Root {
                origin: Origin::Overwrite,
                path: overwrite,
            });
        }
        let view = DataView::new(roots.iter().map(|r| &r.path))?;
        let ccc = read_ccc(self.game_data());
        let implicit = implicit_plugins(ccc.as_deref(), |n| view.file(n).is_some());
        let mut plugins = implicit.clone();
        let mut missing_plugins = Vec::new();
        for p in profile.config().plugins.iter().filter(|p| p.enabled) {
            if plugins.iter().any(|o| o.eq_ignore_ascii_case(&p.name)) {
                continue;
            }
            if view.file(&p.name).is_some() {
                plugins.push(p.name.clone());
            } else {
                missing_plugins.push(p.name.clone());
            }
        }
        // Masters first, as the game loads them; a stable sort keeps the
        // profile's order otherwise. A header that cannot be read counts by
        // its extension.
        plugins.sort_by_cached_key(|n| {
            let info = view
                .file(n)
                .and_then(|p| PluginInfo::from_path(p).ok())
                .unwrap_or_else(|| PluginInfo::new(n.as_str(), Vec::new(), false, false));
            !info.is_master
        });
        let ini = Some(self.ini_dir(profile).join("Skyrim.ini")).filter(|p| p.is_file());
        Ok(Resolved {
            instance: self.name().to_owned(),
            instance_dir: self.dir().to_path_buf(),
            profile: profile.name().to_owned(),
            game_data: self.game_data().to_path_buf(),
            roots,
            implicit,
            plugins,
            ini,
            saves: self.saves_dir(profile),
            missing_mods,
            missing_plugins,
        })
    }
}

impl Resolved {
    /// The loose roots' folders, lowest priority first.
    pub fn root_paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    /// The merged top level of Data.
    pub fn data_view(&self) -> Result<DataView> {
        Ok(DataView::new(self.roots.iter().map(|r| &r.path))?)
    }

    /// The text of [`ini`](Self::ini), if any.
    pub fn ini_text(&self) -> Result<Option<String>> {
        self.ini
            .as_ref()
            .map(|p| std::fs::read_to_string(p).map_err(io(p)))
            .transpose()
    }

    /// The merged view, ready to [`build`](VfsBuilder::build) or to list
    /// [`providers`](VfsBuilder::providers): the same builder the game
    /// mounts.
    pub fn vfs_builder(&self) -> Result<VfsBuilder> {
        let view = self.data_view()?;
        Ok(view.vfs_builder(&self.plugins, self.ini_text()?.as_deref())?)
    }

    /// Whether the game loads plugin `name` whatever the profile says.
    pub fn is_implicit(&self, name: &str) -> bool {
        self.implicit.iter().any(|p| p.eq_ignore_ascii_case(name))
    }

    /// The root `path` lies in (the highest when roots nest).
    pub fn origin_of(&self, path: &Path) -> Option<&Origin> {
        self.roots
            .iter()
            .rev()
            .find(|r| path.starts_with(&r.path))
            .map(|r| &r.origin)
    }
}

/// One row of the plugin view.
#[derive(Debug, Clone)]
pub struct PluginRow {
    /// File name.
    pub name: String,
    /// Loaded by the game.
    pub enabled: bool,
    /// Loaded whatever the profile says (an official master or a Creation
    /// Club plugin of `Skyrim.ccc`): it cannot be disabled or moved.
    pub implicit: bool,
    /// Position in the game's load order, when loaded.
    pub index: Option<usize>,
    /// Which root provides the file; `None` when missing.
    pub origin: Option<Origin>,
    /// Header facts, when the file could be read.
    pub info: Option<PluginInfo>,
    /// Why the header could not be read.
    pub error: Option<String>,
}

/// The plugin view of a resolved profile.
#[derive(Debug, Clone)]
pub struct PluginReport {
    /// Loaded plugins in load order, then the profile's disabled plugins,
    /// then plugins in the merged view the profile does not list.
    pub rows: Vec<PluginRow>,
    /// Missing and misordered masters among the loaded plugins.
    pub issues: Vec<Issue>,
}

fn is_plugin(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("esp")
            || e.eq_ignore_ascii_case("esm")
            || e.eq_ignore_ascii_case("esl")
    })
}

/// The plugin view: load order with flags, missing masters, and the
/// plugins available but not loaded.
pub fn plugin_report(resolved: &Resolved, profile: &Profile) -> Result<PluginReport> {
    let view = resolved.data_view()?;
    let row = |name: &str, enabled: bool| {
        let path = view.file(name);
        let (info, error) = match path.map(PluginInfo::from_path) {
            Some(Ok(mut i)) => {
                i.name = name.to_owned();
                (Some(i), None)
            }
            Some(Err(e)) => (None, Some(e.to_string())),
            None => (None, Some("not found".to_owned())),
        };
        PluginRow {
            name: name.to_owned(),
            enabled,
            implicit: resolved.is_implicit(name),
            index: None,
            origin: path.and_then(|p| resolved.origin_of(p)).cloned(),
            info,
            error,
        }
    };
    let loaded: Vec<PluginRow> = resolved.plugins.iter().map(|n| row(n, true)).collect();
    let infos: Vec<PluginInfo> = loaded.iter().filter_map(|r| r.info.clone()).collect();
    let (order, report) = LoadOrder::build(infos, &resolved.plugins);
    let mut rows: Vec<PluginRow> = loaded
        .into_iter()
        .map(|mut r| {
            r.index = order.index_of(&r.name);
            r
        })
        .collect();
    rows.sort_by_key(|r| r.index.unwrap_or(usize::MAX));
    let listed = |rows: &[PluginRow], n: &str| rows.iter().any(|r| r.name.eq_ignore_ascii_case(n));
    for p in &profile.config().plugins {
        if !listed(&rows, &p.name) {
            rows.push(row(&p.name, p.enabled));
        }
    }
    let mut available: Vec<&str> = view
        .files()
        .map(|(n, _)| n)
        .filter(|n| is_plugin(n))
        .collect();
    available.sort_unstable();
    for n in available {
        if !listed(&rows, n) {
            // The file's own case.
            let real = view
                .file(n)
                .and_then(Path::file_name)
                .map_or_else(|| n.to_owned(), |f| f.to_string_lossy().into_owned());
            rows.push(row(&real, false));
        }
    }
    Ok(PluginReport {
        rows,
        issues: report.issues,
    })
}
