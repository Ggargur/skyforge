//! Virtual filesystem for Skyrim SE resources.
//!
//! Resolves asset paths the way the game does: paths are case-insensitive and
//! `\` / `/` equivalent; archives are layered in the order they are added
//! (later wins); loose files in the Data directory override every archive.
//!
//! The whole index is built in one pass into a single hash map, so lookups
//! are one hash probe and never touch the filesystem to resolve case.

mod path;

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use sky_bsa::Archive;

pub use path::normalize_path;

/// Errors produced by the VFS.
#[derive(Debug, thiserror::Error)]
pub enum VfsError {
    /// No archive or loose file provides this (normalized) path.
    #[error("resource not found: {0}")]
    NotFound(String),
    /// An archive failed to open or read.
    #[error("archive {path}: {source}")]
    Archive {
        path: PathBuf,
        #[source]
        source: sky_bsa::Error,
    },
    /// A loose file or directory could not be read.
    #[error("i/o error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Result alias for VFS operations.
pub type Result<T> = std::result::Result<T, VfsError>;

/// Which backing store provides a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    /// Packed in the archive that was opened from this path.
    Archive(&'a Path),
    /// A loose file at this real (on-disk case) path.
    Loose(&'a Path),
}

enum Entry {
    Archive(usize),
    Loose(PathBuf),
}

struct MountedArchive {
    path: PathBuf,
    archive: Archive,
}

/// Collects archives and loose directories, then builds a [`Vfs`].
#[derive(Default)]
pub struct VfsBuilder {
    archives: Vec<PathBuf>,
    loose: Vec<PathBuf>,
}

impl VfsBuilder {
    /// Add an archive. Archives added later take priority over earlier ones.
    #[must_use]
    pub fn archive(mut self, path: impl AsRef<Path>) -> Self {
        self.archives.push(path.as_ref().to_path_buf());
        self
    }

    /// Add several archives in priority order (last wins).
    #[must_use]
    pub fn archives<I, P>(mut self, paths: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        self.archives
            .extend(paths.into_iter().map(|p| p.as_ref().to_path_buf()));
        self
    }

    /// Add a loose-file root (normally the Data directory). Loose files
    /// always override archives; among loose roots, later wins.
    #[must_use]
    pub fn loose_dir(mut self, path: impl AsRef<Path>) -> Self {
        self.loose.push(path.as_ref().to_path_buf());
        self
    }

    /// Open the archives, walk the loose directories and build the index.
    pub fn build(self) -> Result<Vfs> {
        let mut mounted = Vec::with_capacity(self.archives.len());
        let mut index: HashMap<String, Entry> = HashMap::new();
        for (i, path) in self.archives.into_iter().enumerate() {
            let archive = Archive::open(&path).map_err(|source| VfsError::Archive {
                path: path.clone(),
                source,
            })?;
            index.reserve(archive.len());
            for f in archive.files() {
                index.insert(normalize_path(f.path()), Entry::Archive(i));
            }
            mounted.push(MountedArchive { path, archive });
        }
        for root in &self.loose {
            walk_loose(root, root, &mut index)?;
        }
        Ok(Vfs {
            archives: mounted,
            index,
        })
    }
}

fn walk_loose(root: &Path, dir: &Path, index: &mut HashMap<String, Entry>) -> Result<()> {
    let io = |source| VfsError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(io)?
        .collect::<std::io::Result<_>>()
        .map_err(io)?;
    // Deterministic winner if two files differ only by case.
    entries.sort_by_key(fs::DirEntry::file_name);
    for e in entries {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk_loose(root, &p, index)?;
            continue;
        }
        // Follow symlinks to files only (directory symlinks could loop).
        let is_file =
            ft.is_file() || (ft.is_symlink() && fs::metadata(&p).is_ok_and(|m| m.is_file()));
        if !is_file {
            continue;
        }
        if let Ok(rel) = p.strip_prefix(root) {
            let key = normalize_path(&rel.to_string_lossy());
            index.insert(key, Entry::Loose(p));
        }
    }
    Ok(())
}

/// Merged, case-insensitive view over archives and loose files.
///
/// Immutable after construction, hence `Send + Sync`.
pub struct Vfs {
    archives: Vec<MountedArchive>,
    index: HashMap<String, Entry>,
}

impl Vfs {
    /// Start building a VFS.
    pub fn builder() -> VfsBuilder {
        VfsBuilder::default()
    }

    /// Number of unique resource paths.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// True when no resources are mounted.
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Does a resource exist at `path`?
    pub fn exists(&self, path: &str) -> bool {
        self.index.contains_key(&normalize_path(path))
    }

    /// Which archive or loose file provides `path`.
    pub fn source(&self, path: &str) -> Option<Source<'_>> {
        match self.index.get(&normalize_path(path))? {
            Entry::Archive(i) => Some(Source::Archive(&self.archives[*i].path)),
            Entry::Loose(p) => Some(Source::Loose(p)),
        }
    }

    /// Read a resource. Archive data is borrowed when stored uncompressed.
    pub fn read(&self, path: &str) -> Result<Cow<'_, [u8]>> {
        let key = normalize_path(path);
        match self.index.get(&key) {
            None => Err(VfsError::NotFound(key)),
            Some(Entry::Loose(p)) => fs::read(p).map(Cow::Owned).map_err(|source| VfsError::Io {
                path: p.clone(),
                source,
            }),
            Some(Entry::Archive(i)) => {
                let m = &self.archives[*i];
                let archive_err = |source| VfsError::Archive {
                    path: m.path.clone(),
                    source,
                };
                match m.archive.get(&key) {
                    Some(entry) => m.archive.read(entry).map_err(archive_err),
                    None => Err(VfsError::NotFound(key)),
                }
            }
        }
    }

    /// Iterate all resource paths under a folder prefix (e.g.
    /// `"meshes/actors/"`), merged and deduplicated. Order is unspecified.
    /// An empty prefix lists everything.
    pub fn list(&self, prefix: &str) -> impl Iterator<Item = &str> {
        let mut p = normalize_path(prefix);
        if !p.is_empty() && !p.ends_with('/') {
            p.push('/');
        }
        self.index
            .keys()
            .map(String::as_str)
            .filter(move |k| k.starts_with(&p))
    }
}

/// Archives the game loads for a plugin: `<Plugin>.bsa` then
/// `<Plugin> - Textures.bsa`, matched case-insensitively inside `data_dir`.
/// Only existing files are returned, in load (priority) order.
pub fn archives_for_plugin(data_dir: &Path, plugin_name: &str) -> Vec<PathBuf> {
    let stem = Path::new(plugin_name)
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().to_lowercase());
    let wanted = [format!("{stem}.bsa"), format!("{stem} - textures.bsa")];
    let mut found: [Option<PathBuf>; 2] = [None, None];
    let Ok(rd) = fs::read_dir(data_dir) else {
        return Vec::new();
    };
    let mut names: Vec<_> = rd.filter_map(std::result::Result::ok).collect();
    names.sort_by_key(fs::DirEntry::file_name);
    for e in names {
        let lower = e.file_name().to_string_lossy().to_lowercase();
        for (slot, w) in found.iter_mut().zip(&wanted) {
            if slot.is_none() && lower == *w {
                *slot = Some(e.path());
            }
        }
    }
    found.into_iter().flatten().collect()
}
