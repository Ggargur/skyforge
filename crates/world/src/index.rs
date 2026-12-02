//! The load-order-wide record index.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use sky_esp::{Entries, Entry, Group, GroupLabel, GroupType, Plugin, Record, Signature};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};

use crate::error::{Error, Result};

/// Fast non-cryptographic hasher for already well-distributed integer keys.
#[derive(Default)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub(crate) type IdMap<V> = HashMap<GlobalFormId, V, BuildHasherDefault<IdHasher>>;

/// Resolves a raw FormID found in plugin `idx`.
///
/// A mod index above the plugin's master count is read as the plugin itself,
/// as xEdit and the game's loader do. The vanilla Anniversary Edition
/// `Skyrim.esm` relies on this: it has no masters yet contains FormIDs
/// with mod index 1.
pub(crate) fn resolve(order: &LoadOrder, idx: usize, raw: u32) -> Result<GlobalFormId> {
    match order.resolve(idx, raw) {
        Err(sky_loadorder::Error::BadModIndex { .. }) => {
            let own = order.get(idx).map_or(0, |p| p.masters.len() as u32);
            Ok(order.resolve(idx, own << 24 | (raw & 0x00FF_FFFF))?)
        }
        r => Ok(r?),
    }
}

/// Where a record lives: plugin position in the load order and the byte
/// offset of its header inside that plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Loc {
    pub plugin: u32,
    pub offset: u32,
}

/// Which kind of cell child group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildKind {
    Persistent,
    Temporary,
}

/// One persistent/temporary group of an interior cell, in some plugin.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChildGroup {
    pub loc: Loc,
    pub kind: ChildKind,
}

#[derive(Debug)]
struct CellEntry {
    id: GlobalFormId,
    edid: String,
}

struct PluginIndex {
    records: Vec<(GlobalFormId, u32)>,
    cells: Vec<CellEntry>,
    children: Vec<(GlobalFormId, ChildKind, u32)>,
}

/// Counts reported by [`World::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldStats {
    pub plugins: usize,
    /// Distinct FormIDs (after override resolution).
    pub records: usize,
    pub interior_cells: usize,
}

/// Index over a whole load order. Build once, query many times.
pub struct World<'a> {
    pub(crate) order: LoadOrder,
    pub(crate) plugins: Vec<Plugin<'a>>,
    pub(crate) records: IdMap<Loc>,
    /// Lowercase EditorID to (cell id, EditorID as written).
    pub(crate) cells: HashMap<String, (GlobalFormId, String)>,
    pub(crate) children: IdMap<Vec<ChildGroup>>,
}

impl std::fmt::Debug for World<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World")
            .field("stats", &self.stats())
            .finish()
    }
}

/// Runs `f(0..n)` over a small thread pool, returning results in index order.
fn par_map<R: Send>(n: usize, f: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(n.max(1));
    let mut all: Vec<(usize, R)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= n {
                            break out;
                        }
                        out.push((i, f(i)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

fn index_plugin(order: &LoadOrder, idx: usize, plugin: &Plugin<'_>) -> Result<PluginIndex> {
    let name = || order.get(idx).map(|p| p.name.clone()).unwrap_or_default();
    if u32::try_from(plugin.bytes().len()).is_err() {
        return Err(Error::PluginTooLarge(name()));
    }
    let mut out = PluginIndex {
        records: Vec::with_capacity(plugin.header().num_records as usize),
        cells: Vec::new(),
        children: Vec::new(),
    };
    for rec in plugin.records() {
        let rec = rec?;
        let id = resolve(order, idx, rec.form_id())?;
        out.records.push((id, rec.offset() as u32));
    }
    if let Some(top) = plugin.top_group(Signature(*b"CELL"))? {
        walk_cells(order, idx, top.entries(), &mut out)?;
    }
    Ok(out)
}

fn walk_cells(
    order: &LoadOrder,
    idx: usize,
    entries: Entries<'_>,
    out: &mut PluginIndex,
) -> Result<()> {
    for entry in entries {
        match entry? {
            Entry::Record(r) if r.signature() == Signature(*b"CELL") => {
                let mut edid = None;
                let data = r.data()?;
                for s in sky_esp::Subrecords::new(&data) {
                    let s = s?;
                    if s.signature == Signature(*b"EDID") {
                        edid = Some(s.as_zstring());
                        break;
                    }
                }
                if let Some(edid) = edid {
                    out.cells.push(CellEntry {
                        id: resolve(order, idx, r.form_id())?,
                        edid,
                    });
                }
            }
            Entry::Record(_) => {}
            Entry::Group(g) => match g.header.group_type {
                GroupType::InteriorCellBlock | GroupType::InteriorCellSubBlock => {
                    walk_cells(order, idx, g.entries(), out)?;
                }
                GroupType::CellChildren => {
                    let GroupLabel::Parent(raw) = g.header.label() else {
                        continue;
                    };
                    let cell = resolve(order, idx, raw)?;
                    for child in g.entries() {
                        if let Entry::Group(c) = child? {
                            let kind = match c.header.group_type {
                                GroupType::CellPersistentChildren => ChildKind::Persistent,
                                GroupType::CellTemporaryChildren => ChildKind::Temporary,
                                _ => continue,
                            };
                            out.children.push((cell, kind, c.offset() as u32));
                        }
                    }
                }
                _ => {}
            },
        }
    }
    Ok(())
}

impl<'a> World<'a> {
    /// Indexes `plugins`, which must be parallel to `order.plugins()`.
    pub fn build(order: LoadOrder, plugins: Vec<Plugin<'a>>) -> Result<Self> {
        if plugins.len() != order.len() {
            return Err(Error::PluginCountMismatch {
                plugins: plugins.len(),
                expected: order.len(),
            });
        }
        let per_plugin = par_map(plugins.len(), |i| index_plugin(&order, i, &plugins[i]));

        let total: usize = per_plugin
            .iter()
            .map(|r| r.as_ref().map_or(0, |p| p.records.len()))
            .sum();
        let mut records = IdMap::with_capacity_and_hasher(total, Default::default());
        let mut cells = HashMap::new();
        let mut children: IdMap<Vec<ChildGroup>> = IdMap::default();
        for (plugin, idx) in per_plugin.into_iter().zip(0u32..) {
            let p = plugin?;
            for (id, offset) in p.records {
                records.insert(
                    id,
                    Loc {
                        plugin: idx,
                        offset,
                    },
                );
            }
            for c in p.cells {
                cells.insert(c.edid.to_ascii_lowercase(), (c.id, c.edid));
            }
            for (cell, kind, offset) in p.children {
                children.entry(cell).or_default().push(ChildGroup {
                    loc: Loc {
                        plugin: idx,
                        offset,
                    },
                    kind,
                });
            }
        }
        Ok(World {
            order,
            plugins,
            records,
            cells,
            children,
        })
    }

    /// Counts of what the index holds.
    pub fn stats(&self) -> WorldStats {
        WorldStats {
            plugins: self.plugins.len(),
            records: self.records.len(),
            interior_cells: self.cells.len(),
        }
    }

    /// The load order this world was built over.
    pub fn load_order(&self) -> &LoadOrder {
        &self.order
    }

    /// EditorIDs (as written) of every interior cell.
    pub fn interior_edids(&self) -> impl Iterator<Item = &str> {
        self.cells.values().map(|(_, e)| e.as_str())
    }

    /// The winning record for `id`, if any plugin defines it.
    pub fn record(&self, id: GlobalFormId) -> Option<Result<Record<'_>>> {
        self.records.get(&id).map(|&l| self.record_at(l))
    }

    /// Plugin position (load order) of the winning definition of `id`.
    pub fn winner(&self, id: GlobalFormId) -> Option<usize> {
        self.records.get(&id).map(|l| l.plugin as usize)
    }

    /// The persistent and temporary child groups of an interior cell, as
    /// `(plugin position, kind)` in load order. Overriding plugins add their
    /// own groups.
    pub fn cell_groups(&self, cell: GlobalFormId) -> impl Iterator<Item = (usize, ChildKind)> + '_ {
        self.children
            .get(&cell)
            .into_iter()
            .flatten()
            .map(|g| (g.loc.plugin as usize, g.kind))
    }

    /// FormID of the interior cell named `edid` (case-insensitive).
    pub fn interior_id(&self, edid: &str) -> Option<GlobalFormId> {
        self.cells
            .get(&edid.to_ascii_lowercase())
            .map(|(id, _)| *id)
    }

    pub(crate) fn record_at(&self, loc: Loc) -> Result<Record<'_>> {
        let bytes = self
            .plugins
            .get(loc.plugin as usize)
            .map(|p| p.bytes())
            .unwrap_or_default();
        Ok(Record::parse(
            bytes.get(loc.offset as usize..).unwrap_or_default(),
        )?)
    }

    pub(crate) fn group_at(&self, loc: Loc) -> Result<Group<'_>> {
        let bytes = self
            .plugins
            .get(loc.plugin as usize)
            .map(|p| p.bytes())
            .unwrap_or_default();
        Ok(Group::parse(
            bytes.get(loc.offset as usize..).unwrap_or_default(),
        )?)
    }
}

impl World<'static> {
    /// Opens `names` from `data_dir` (memory-mapped, in parallel) and builds
    /// the index. `names` give the preferred load order; masters sort first
    /// as in the original game.
    pub fn open(data_dir: impl AsRef<Path>, names: &[&str]) -> Result<Self> {
        let dir = data_dir.as_ref();
        let opened = par_map(names.len(), |i| Plugin::open(dir.join(names[i])));
        let mut infos = Vec::with_capacity(names.len());
        let mut by_name = HashMap::new();
        for (name, p) in names.iter().zip(opened) {
            let p = p?;
            infos.push(PluginInfo::from_header(*name, p.header()));
            by_name.insert(name.to_ascii_lowercase(), p);
        }
        let preferred: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        let (order, report) = LoadOrder::build(infos, &preferred);
        if !report.is_clean() {
            return Err(Error::BadLoadOrder(format!("{:?}", report.issues)));
        }
        let plugins: Vec<Plugin<'static>> = order
            .plugins()
            .iter()
            .filter_map(|p| by_name.remove(&p.name.to_ascii_lowercase()))
            .collect();
        World::build(order, plugins)
    }
}
