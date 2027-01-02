//! The merged Data folder: the game's Data directory with mod folders
//! layered over it, and the archives the game mounts from it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{Result, VfsBuilder, VfsError};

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

/// The text of an ini file. One that is not UTF-8 was written in the
/// system's 8-bit code page by an older editor (an accent in a comment):
/// its bytes are read as Latin-1, so that nothing is refused.
pub fn read_ini(path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

/// Vanilla archive names in mount order: the INI's lists when `ini_text`
/// has them, else [`DEFAULT_ARCHIVES`].
pub fn vanilla_archive_names(ini_text: Option<&str>) -> Vec<String> {
    ini_text
        .and_then(parse_ini_archives)
        .unwrap_or_else(|| DEFAULT_ARCHIVES.iter().map(|s| (*s).to_owned()).collect())
}

/// The top level of a merged Data folder: loose roots layered lowest
/// first (the game's Data, then mod folders in priority order). A file name
/// that several roots hold resolves to the highest root, ignoring case;
/// inside one root, the last name in byte order wins, as it does in the
/// loose-file index a [`VfsBuilder`] builds.
///
/// This is where plugins and archives are found, and what
/// [`vfs_builder`](Self::vfs_builder) mounts, so the game and any tool that
/// shows the merged view resolve files the same way.
#[derive(Debug, Clone)]
pub struct DataView {
    roots: Vec<PathBuf>,
    /// Lowercase file name -> (root index, real path).
    files: HashMap<String, (usize, PathBuf)>,
}

impl DataView {
    /// Lists the top level of every root. A root that cannot be read is an
    /// error.
    pub fn new<I, P>(roots: I) -> Result<Self>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let roots: Vec<PathBuf> = roots
            .into_iter()
            .map(|p| p.as_ref().to_path_buf())
            .collect();
        let mut files = HashMap::new();
        for (i, root) in roots.iter().enumerate() {
            let io = |source| VfsError::Io {
                path: root.clone(),
                source,
            };
            let mut entries: Vec<_> = fs::read_dir(root)
                .map_err(io)?
                .filter_map(std::result::Result::ok)
                .collect();
            // Byte order, the order the loose-file walk visits names in: a
            // later name (and a later root) replaces an earlier one.
            entries.sort_by_key(fs::DirEntry::file_name);
            for e in entries {
                let path = e.path();
                // Files, and links to files.
                if !fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                    continue;
                }
                let key = e.file_name().to_string_lossy().to_lowercase();
                files.insert(key, (i, path));
            }
        }
        Ok(DataView { roots, files })
    }

    /// The roots, lowest priority first.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The file the merged Data folder has under `name` (top level only,
    /// case-insensitive).
    pub fn file(&self, name: &str) -> Option<&Path> {
        self.files
            .get(&name.to_lowercase())
            .map(|(_, p)| p.as_path())
    }

    /// Index into [`roots`](Self::roots) of the root `path` lies in, the
    /// last matching root when roots nest.
    pub fn root_of(&self, path: &Path) -> Option<usize> {
        self.roots.iter().rposition(|r| path.starts_with(r))
    }

    /// Every top-level file as (lowercase name, real path), in unspecified
    /// order.
    pub fn files(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.files
            .iter()
            .map(|(k, (_, p))| (k.as_str(), p.as_path()))
    }

    /// Archives the game loads for a plugin: `<Plugin>.bsa` then
    /// `<Plugin> - Textures.bsa`, those that exist.
    pub fn plugin_archives(&self, plugin_name: &str) -> Vec<PathBuf> {
        let stem = Path::new(plugin_name)
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        [format!("{stem}.bsa"), format!("{stem} - Textures.bsa")]
            .iter()
            .filter_map(|n| self.file(n).map(Path::to_path_buf))
            .collect()
    }

    /// Archive mount order, lowest priority first: the vanilla list in the
    /// game's INI order (names that do not exist are skipped), then each
    /// plugin's own archives in load order. Errors when no vanilla archive
    /// exists.
    pub fn archive_order(
        &self,
        plugins: &[String],
        ini_text: Option<&str>,
    ) -> Result<Vec<PathBuf>> {
        let mut out: Vec<PathBuf> = vanilla_archive_names(ini_text)
            .iter()
            .filter_map(|n| self.file(n).map(Path::to_path_buf))
            .collect();
        if out.is_empty() {
            return Err(VfsError::NoVanillaArchives(
                self.roots.first().cloned().unwrap_or_default(),
            ));
        }
        for p in plugins {
            for a in self.plugin_archives(p) {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        }
        Ok(out)
    }

    /// A [`VfsBuilder`] with the game's archives for `plugins` (see
    /// [`archive_order`](Self::archive_order)) and every root's loose files
    /// over them, later roots winning.
    pub fn vfs_builder(&self, plugins: &[String], ini_text: Option<&str>) -> Result<VfsBuilder> {
        let archives = self.archive_order(plugins, ini_text)?;
        Ok(VfsBuilder::default()
            .archives(archives)
            .loose_dirs(&self.roots))
    }
}
