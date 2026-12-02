use std::collections::HashMap;
use std::path::Path;

use sky_esp::{Plugin, PluginHeader};

use crate::{Error, GlobalFormId, Result};

const MAX_FULL: usize = 254;
const MAX_LIGHT: usize = 4096;
const LIGHT_ID_MASK: u32 = 0xFFF;
const FULL_ID_MASK: u32 = 0x00FF_FFFF;

fn ext_is(name: &str, ext: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// What the load order needs to know about one plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInfo {
    pub name: String,
    pub masters: Vec<String>,
    /// ESM flag or `.esm`/`.esl` extension.
    pub is_master: bool,
    /// Light flag or `.esl` extension.
    pub is_light: bool,
}

impl PluginInfo {
    /// Builds info from header facts; the file extension is folded in.
    pub fn new(
        name: impl Into<String>,
        masters: Vec<String>,
        master_flag: bool,
        light_flag: bool,
    ) -> Self {
        let name = name.into();
        let esl = ext_is(&name, "esl");
        PluginInfo {
            is_master: master_flag || esl || ext_is(&name, "esm"),
            is_light: light_flag || esl,
            masters,
            name,
        }
    }

    pub fn from_header(name: impl Into<String>, h: &PluginHeader) -> Self {
        Self::new(name, h.masters.clone(), h.is_master(), h.is_light())
    }

    pub fn from_bytes(name: impl Into<String>, data: &[u8]) -> Result<Self> {
        let p = Plugin::from_bytes(data)?;
        Ok(Self::from_header(name, p.header()))
    }

    /// Opens the plugin at `path`; the name is the file name.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let p = Plugin::open(path)?;
        Ok(Self::from_header(name, p.header()))
    }
}

/// A problem found while validating masters. Non-fatal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// `master` is not in the load order at all.
    MissingMaster { plugin: String, master: String },
    /// `master` is loaded at or after `plugin`.
    MisorderedMaster { plugin: String, master: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

/// An ordered set of plugins with FormID mapping.
#[derive(Debug, Clone)]
pub struct LoadOrder {
    plugins: Vec<PluginInfo>,
    by_name: HashMap<String, usize>,
    /// Per plugin: each master slot resolved to a load-order position, computed
    /// once so `resolve` (the hot path) does no hashing or allocation.
    master_slots: Vec<Vec<Option<usize>>>,
    /// Vanilla-style index per plugin (full index or light index).
    legacy_index: Vec<u32>,
    legacy_fits: bool,
}

impl LoadOrder {
    /// Orders `infos` following `preferred` (names, case-insensitive; unlisted
    /// plugins go last in input order), with masters before non-masters, then
    /// validates masters. Duplicate names keep the first.
    pub fn build(infos: Vec<PluginInfo>, preferred: &[String]) -> (LoadOrder, Report) {
        let rank: HashMap<String, usize> = preferred
            .iter()
            .enumerate()
            .rev()
            .map(|(i, n)| (n.to_ascii_lowercase(), i))
            .collect();
        let mut seen = HashMap::new();
        let mut plugins: Vec<PluginInfo> = infos
            .into_iter()
            .filter(|p| seen.insert(p.name.to_ascii_lowercase(), ()).is_none())
            .collect();
        plugins.sort_by_key(|p| {
            (
                !p.is_master,
                rank.get(&p.name.to_ascii_lowercase()).copied().unwrap_or(usize::MAX),
            )
        });

        let by_name: HashMap<String, usize> = plugins
            .iter()
            .enumerate()
            .map(|(i, p)| (p.name.to_ascii_lowercase(), i))
            .collect();

        let mut issues = Vec::new();
        for (i, p) in plugins.iter().enumerate() {
            for m in &p.masters {
                match by_name.get(&m.to_ascii_lowercase()) {
                    None => issues.push(Issue::MissingMaster {
                        plugin: p.name.clone(),
                        master: m.clone(),
                    }),
                    Some(&j) if j >= i => issues.push(Issue::MisorderedMaster {
                        plugin: p.name.clone(),
                        master: m.clone(),
                    }),
                    Some(_) => {}
                }
            }
        }

        let (mut full, mut light) = (0u32, 0u32);
        let legacy_index = plugins
            .iter()
            .map(|p| {
                let c = if p.is_light { &mut light } else { &mut full };
                let v = *c;
                *c += 1;
                v
            })
            .collect();
        let legacy_fits = full as usize <= MAX_FULL && light as usize <= MAX_LIGHT;

        (
            LoadOrder {
                master_slots: plugins
                    .iter()
                    .map(|p| {
                        p.masters
                            .iter()
                            .map(|m| by_name.get(&m.to_ascii_lowercase()).copied())
                            .collect()
                    })
                    .collect(),
                plugins,
                by_name,
                legacy_index,
                legacy_fits,
            },
            Report { issues },
        )
    }

    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    pub fn plugins(&self) -> &[PluginInfo] {
        &self.plugins
    }

    pub fn get(&self, idx: usize) -> Option<&PluginInfo> {
        self.plugins.get(idx)
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.by_name.get(&name.to_ascii_lowercase()).copied()
    }

    /// Whether the whole order fits vanilla limits (254 full, 4096 light).
    pub fn legacy_fits(&self) -> bool {
        self.legacy_fits
    }

    fn check_local(&self, idx: usize, id: u32) -> Result<u32> {
        let p = &self.plugins[idx];
        if p.is_light && id > LIGHT_ID_MASK {
            return Err(Error::LightIdOutOfRange {
                plugin: p.name.clone(),
                id,
            });
        }
        Ok(id)
    }

    /// Resolves a raw on-disk FormID found in plugin `plugin_idx`. The high
    /// byte indexes that plugin's masters; `masters.len()` means itself.
    pub fn resolve(&self, plugin_idx: usize, raw: u32) -> Result<GlobalFormId> {
        let plugin = self
            .plugins
            .get(plugin_idx)
            .ok_or(Error::NoSuchPlugin(plugin_idx))?;
        if raw == 0 {
            return Ok(GlobalFormId::NULL);
        }
        let slot = (raw >> 24) as u8;
        let local = raw & FULL_ID_MASK;
        let target = match usize::from(slot).cmp(&plugin.masters.len()) {
            std::cmp::Ordering::Less => {
                self.master_slots[plugin_idx][usize::from(slot)].ok_or_else(|| {
                    Error::MissingMaster {
                        plugin: plugin.name.clone(),
                        master: plugin.masters[usize::from(slot)].clone(),
                    }
                })?
            }
            std::cmp::Ordering::Equal => plugin_idx,
            std::cmp::Ordering::Greater => {
                return Err(Error::BadModIndex {
                    plugin: plugin.name.clone(),
                    index: slot,
                    masters: plugin.masters.len(),
                });
            }
        };
        let local = self.check_local(target, local)?;
        Ok(GlobalFormId::new(target as u32, local))
    }

    /// The vanilla runtime FormID for `id`, if the whole order fits vanilla
    /// limits. Full plugins map to `0x00..=0xFD`, light to `0xFE` + 12-bit
    /// light index + 12-bit object id.
    pub fn to_legacy(&self, id: GlobalFormId) -> Option<u32> {
        if !self.legacy_fits {
            return None;
        }
        let idx = id.plugin_index() as usize;
        let p = self.plugins.get(idx)?;
        let n = self.legacy_index[idx];
        let local = id.local_id();
        if p.is_light {
            (local <= LIGHT_ID_MASK).then_some(0xFE00_0000 | n << 12 | local)
        } else {
            (local <= FULL_ID_MASK).then_some(n << 24 | local)
        }
    }
}
