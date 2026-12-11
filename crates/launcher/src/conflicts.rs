//! File conflicts between the Data folder, mods and Overwrite, from the
//! same providers list the game's VFS is built from.

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_vfs::Layer;

use crate::error::Result;
use crate::resolve::{Origin, Resolved};

/// One provider of a path: who, and whether as a loose file or from an
/// archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// The Data folder, a mod or Overwrite.
    pub origin: Origin,
    /// The archive holding the file; `None` for a loose file.
    pub archive: Option<PathBuf>,
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.archive {
            None => write!(f, "{} (loose)", self.origin),
            Some(a) => {
                let name = a.file_name().map(|n| n.to_string_lossy());
                write!(f, "{} ({})", self.origin, name.unwrap_or_default())
            }
        }
    }
}

/// A path that more than one origin provides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileConflict {
    /// Normalized path.
    pub path: String,
    /// The provider the game reads.
    pub winner: Provider,
    /// The other providers, lowest priority first.
    pub losers: Vec<Provider>,
}

/// The conflicts of one origin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginConflicts {
    /// Paths it provides in total.
    pub files: usize,
    /// Paths it provides and wins over another origin.
    pub wins: Vec<FileConflict>,
    /// Paths it provides but another origin wins.
    pub loses: Vec<FileConflict>,
}

impl OriginConflicts {
    /// Every file it provides is won by another origin: it changes nothing.
    pub fn is_redundant(&self) -> bool {
        self.files > 0 && self.loses.len() == self.files
    }
}

/// Conflicts of every origin of a resolved profile.
#[derive(Debug, Clone, Default)]
pub struct Conflicts {
    /// Per origin, in root order (Data, mods by priority, Overwrite).
    pub by_origin: Vec<(Origin, OriginConflicts)>,
}

impl Conflicts {
    /// The conflicts of `origin`.
    pub fn of(&self, origin: &Origin) -> Option<&OriginConflicts> {
        self.by_origin
            .iter()
            .find(|(o, _)| o == origin)
            .map(|(_, c)| c)
    }
}

/// Which files each origin wins and loses. Two providers from the same
/// origin (a mod's loose file and its own archive) are not a conflict.
pub fn conflicts(resolved: &Resolved) -> Result<Conflicts> {
    let providers = resolved.vfs_builder()?.providers()?;
    let layer_providers: Vec<Option<Provider>> = providers
        .layers()
        .iter()
        .map(|l| match l {
            Layer::Loose(root) => resolved
                .roots
                .iter()
                .rev()
                .find(|r| &r.path == root)
                .map(|r| Provider {
                    origin: r.origin.clone(),
                    archive: None,
                }),
            Layer::Archive(a) => resolved.origin_of(a).map(|o| Provider {
                origin: o.clone(),
                archive: Some(a.clone()),
            }),
        })
        .collect();
    let mut by_origin: BTreeMap<Origin, OriginConflicts> = resolved
        .roots
        .iter()
        .map(|r| (r.origin.clone(), OriginConflicts::default()))
        .collect();
    for (path, layers) in providers.iter() {
        let list: Vec<&Provider> = layers
            .iter()
            .filter_map(|&l| layer_providers.get(l).and_then(Option::as_ref))
            .collect();
        let Some(&winner) = list.last() else { continue };
        let mut origins: Vec<&Origin> = list.iter().map(|p| &p.origin).collect();
        origins.sort_unstable();
        origins.dedup();
        for o in &origins {
            if let Some(c) = by_origin.get_mut(o) {
                c.files += 1;
            }
        }
        if origins.len() < 2 {
            continue;
        }
        let losers: Vec<Provider> = list[..list.len() - 1]
            .iter()
            .filter(|p| p.origin != winner.origin)
            .map(|p| (*p).clone())
            .collect();
        let conflict = FileConflict {
            path: path.to_owned(),
            winner: winner.clone(),
            losers,
        };
        for o in origins {
            if let Some(c) = by_origin.get_mut(o) {
                if *o == winner.origin {
                    c.wins.push(conflict.clone());
                } else {
                    c.loses.push(conflict.clone());
                }
            }
        }
    }
    let mut out = Conflicts::default();
    for r in &resolved.roots {
        if let Some(mut c) = by_origin.remove(&r.origin) {
            c.wins.sort_by(|a, b| a.path.cmp(&b.path));
            c.loses.sort_by(|a, b| a.path.cmp(&b.path));
            out.by_origin.push((r.origin.clone(), c));
        }
    }
    Ok(out)
}
