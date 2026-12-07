//! The load-order-wide record index.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use sky_esp::{Entries, Entry, Group, GroupLabel, GroupType, Plugin, Record, Signature};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_records::RecordBody;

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
    worldspaces: Vec<CellEntry>,
    weathers: Vec<CellEntry>,
    /// (worldspace, grid x, grid y, cell).
    exteriors: Vec<(GlobalFormId, i32, i32, GlobalFormId)>,
    /// (worldspace, persistent cell).
    persistent: Vec<(GlobalFormId, GlobalFormId)>,
    /// (topic, its `INFO` records in group order).
    topics: Vec<(GlobalFormId, Vec<GlobalFormId>)>,
}

/// Counts reported by [`World::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldStats {
    pub plugins: usize,
    /// Distinct FormIDs (after override resolution).
    pub records: usize,
    pub interior_cells: usize,
    pub worldspaces: usize,
    /// Distinct exterior cells over every worldspace.
    pub exterior_cells: usize,
}

/// Header facts of a winning record, given by [`World::with_record`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordInfo {
    pub signature: Signature,
    /// Record header flags (e.g. 0x20 deleted, 0x400 persistent, 0x800
    /// initially disabled on references).
    pub flags: u32,
    /// Load-order position of the plugin holding the winning record; raw
    /// FormIDs inside the body resolve against it.
    pub plugin: usize,
    /// Whether that plugin stores strings in string tables.
    pub localized: bool,
}

/// Index over a whole load order. Build once, query many times.
pub struct World<'a> {
    pub(crate) order: LoadOrder,
    pub(crate) plugins: Vec<Plugin<'a>>,
    pub(crate) records: IdMap<Loc>,
    /// Earlier (overridden) versions of records, in load order.
    pub(crate) overridden: IdMap<Vec<Loc>>,
    /// Lowercase EditorID to (cell id, EditorID as written).
    pub(crate) cells: HashMap<String, (GlobalFormId, String)>,
    pub(crate) children: IdMap<Vec<ChildGroup>>,
    /// Lowercase EditorID to (worldspace id, EditorID as written).
    pub(crate) worldspaces: HashMap<String, (GlobalFormId, String)>,
    /// Lowercase EditorID to (weather id, EditorID as written).
    pub(crate) weathers: HashMap<String, (GlobalFormId, String)>,
    /// (worldspace, grid x, grid y) to exterior cell.
    pub(crate) exteriors: HashMap<(GlobalFormId, i32, i32), GlobalFormId>,
    /// Worldspace to its persistent cell(s), plus the lazily built map of
    /// persistent references by the grid cell their position falls in.
    pub(crate) persistent: IdMap<PersistentCells>,
    /// Built on first use by [`World::reference_cell`] and
    /// [`World::cell_space`].
    pub(crate) lookups: crate::cells::Lookups,
    /// Whether an asset (a normalised path) exists in the mounted
    /// archives; set by [`World::with_asset_probe`].
    pub(crate) asset_probe: Option<AssetProbe>,
    /// Game setting reads ([`crate::settings::float_settings`]).
    pub(crate) settings_reads: AtomicUsize,
    /// Topic (`DIAL`) to its `INFO` records, merged over the load order
    /// (see [`World::topic_infos`]).
    pub(crate) topics: IdMap<Vec<GlobalFormId>>,
}

/// Answers whether a game asset exists (see [`World::with_asset_probe`]).
pub type AssetProbe = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// The persistent cells of a worldspace (normally one, overridden by later
/// plugins) and their references bucketed by grid cell, built on first use.
#[derive(Debug, Default)]
pub(crate) struct PersistentCells {
    pub cells: Vec<GlobalFormId>,
    pub by_grid: std::sync::OnceLock<HashMap<(i32, i32), Vec<GlobalFormId>>>,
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
        worldspaces: Vec::new(),
        weathers: Vec::new(),
        exteriors: Vec::new(),
        persistent: Vec::new(),
        topics: Vec::new(),
    };
    for rec in plugin.records() {
        let rec = rec?;
        let id = order.resolve(idx, rec.form_id())?;
        out.records.push((id, offset32(rec.offset(), &name())?));
    }
    if let Some(top) = plugin.top_group(Signature(*b"CELL"))? {
        walk_cells(order, idx, top.entries(), &mut out)?;
    }
    if let Some(top) = plugin.top_group(Signature(*b"WRLD"))? {
        walk_worlds(order, idx, top.entries(), &mut out)?;
    }
    if let Some(top) = plugin.top_group(Signature(*b"DIAL"))? {
        walk_topics(order, idx, top.entries(), &mut out)?;
    }
    if let Some(top) = plugin.top_group(Signature(*b"WTHR"))? {
        for entry in top.entries() {
            if let Entry::Record(r) = entry?
                && let Some(edid) = record_edid(&r)?
            {
                out.weathers.push(CellEntry {
                    id: order.resolve(idx, r.form_id())?,
                    edid,
                });
            }
        }
    }
    Ok(out)
}

/// Walks the `DIAL` top group: each topic-children group gives its
/// topic's `INFO` records in file order.
fn walk_topics(
    order: &LoadOrder,
    idx: usize,
    entries: Entries<'_>,
    out: &mut PluginIndex,
) -> Result<()> {
    for entry in entries {
        let Entry::Group(g) = entry? else { continue };
        if g.header.group_type != GroupType::TopicChildren {
            continue;
        }
        let GroupLabel::Parent(raw) = g.header.label() else {
            continue;
        };
        let topic = order.resolve(idx, raw)?;
        let mut infos = Vec::new();
        for e in g.entries() {
            if let Entry::Record(r) = e?
                && r.signature() == Signature(*b"INFO")
            {
                infos.push(order.resolve(idx, r.form_id())?);
            }
        }
        out.topics.push((topic, infos));
    }
    Ok(())
}

/// Merges one plugin's `INFO` order for a topic into `list` (see
/// [`World::topic_infos`]).
pub(crate) fn merge_topic_infos(list: &mut Vec<GlobalFormId>, infos: &[GlobalFormId]) {
    let mut prev: Option<GlobalFormId> = None;
    for &info in infos {
        if !list.contains(&info) {
            let at = prev
                .and_then(|p| list.iter().position(|&x| x == p))
                .map_or(0, |i| i + 1);
            list.insert(at, info);
        }
        prev = Some(info);
    }
}

fn offset32(off: usize, name: &str) -> Result<u32> {
    u32::try_from(off).map_err(|_| Error::PluginTooLarge(name.to_owned()))
}

/// First `EDID` of a record, if any.
fn record_edid(r: &Record<'_>) -> Result<Option<String>> {
    let data = r.data()?;
    for s in sky_esp::Subrecords::new(&data) {
        let s = s?;
        if s.signature == Signature(*b"EDID") {
            return Ok(Some(s.as_zstring()));
        }
    }
    Ok(None)
}

/// `XCLC` grid of a CELL record, if any.
fn record_grid(r: &Record<'_>) -> Result<Option<(i32, i32)>> {
    let data = r.data()?;
    for s in sky_esp::Subrecords::new(&data) {
        let s = s?;
        if s.signature == Signature(*b"XCLC")
            && let (Some(x), Some(y)) = (s.data.get(0..4), s.data.get(4..8))
        {
            let i = |b: &[u8]| {
                let mut a = [0u8; 4];
                a.copy_from_slice(b);
                i32::from_le_bytes(a)
            };
            return Ok(Some((i(x), i(y))));
        }
    }
    Ok(None)
}

/// Records the persistent/temporary groups of a `CellChildren` group.
fn push_children(
    order: &LoadOrder,
    idx: usize,
    g: &Group<'_>,
    out: &mut PluginIndex,
) -> Result<()> {
    let GroupLabel::Parent(raw) = g.header.label() else {
        return Ok(());
    };
    let cell = order.resolve(idx, raw)?;
    for child in g.entries() {
        if let Entry::Group(c) = child? {
            let kind = match c.header.group_type {
                GroupType::CellPersistentChildren => ChildKind::Persistent,
                GroupType::CellTemporaryChildren => ChildKind::Temporary,
                _ => continue,
            };
            out.children
                .push((cell, kind, offset32(c.offset(), "plugin")?));
        }
    }
    Ok(())
}

/// Walks the `WRLD` top group: worldspaces, their persistent cell and the
/// exterior cells in block/sub-block groups.
fn walk_worlds(
    order: &LoadOrder,
    idx: usize,
    entries: Entries<'_>,
    out: &mut PluginIndex,
) -> Result<()> {
    for entry in entries {
        match entry? {
            Entry::Record(r) if r.signature() == Signature(*b"WRLD") => {
                if let Some(edid) = record_edid(&r)? {
                    out.worldspaces.push(CellEntry {
                        id: order.resolve(idx, r.form_id())?,
                        edid,
                    });
                }
            }
            Entry::Record(_) => {}
            Entry::Group(g) if g.header.group_type == GroupType::WorldChildren => {
                let GroupLabel::Parent(raw) = g.header.label() else {
                    continue;
                };
                let world = order.resolve(idx, raw)?;
                walk_world_children(order, idx, world, g.entries(), out)?;
            }
            Entry::Group(_) => {}
        }
    }
    Ok(())
}

/// Record header flag of a worldspace's persistent cell.
const FLAG_PERSISTENT_CELL: u32 = 0x400;

fn walk_world_children(
    order: &LoadOrder,
    idx: usize,
    world: GlobalFormId,
    entries: Entries<'_>,
    out: &mut PluginIndex,
) -> Result<()> {
    for entry in entries {
        match entry? {
            Entry::Record(r) if r.signature() == Signature(*b"CELL") => {
                let id = order.resolve(idx, r.form_id())?;
                match record_grid(&r)? {
                    // A cell with a grid is an exterior cell; the one flagged
                    // persistent (directly under the worldspace, no grid) is
                    // the worldspace's persistent cell.
                    Some((x, y)) if r.flags() & FLAG_PERSISTENT_CELL == 0 => {
                        out.exteriors.push((world, x, y, id));
                    }
                    _ => out.persistent.push((world, id)),
                }
            }
            Entry::Record(_) => {}
            Entry::Group(g) => match g.header.group_type {
                GroupType::ExteriorCellBlock | GroupType::ExteriorCellSubBlock => {
                    walk_world_children(order, idx, world, g.entries(), out)?;
                }
                GroupType::CellChildren => push_children(order, idx, &g, out)?,
                _ => {}
            },
        }
    }
    Ok(())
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
                if let Some(edid) = record_edid(&r)? {
                    out.cells.push(CellEntry {
                        id: order.resolve(idx, r.form_id())?,
                        edid,
                    });
                }
            }
            Entry::Record(_) => {}
            Entry::Group(g) => match g.header.group_type {
                GroupType::InteriorCellBlock | GroupType::InteriorCellSubBlock => {
                    walk_cells(order, idx, g.entries(), out)?;
                }
                GroupType::CellChildren => push_children(order, idx, &g, out)?,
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
        let mut overridden: IdMap<Vec<Loc>> = IdMap::default();
        let mut cells = HashMap::new();
        let mut children: IdMap<Vec<ChildGroup>> = IdMap::default();
        let mut worldspaces = HashMap::new();
        let mut weathers = HashMap::new();
        let mut exteriors = HashMap::new();
        let mut persistent: IdMap<PersistentCells> = IdMap::default();
        let mut topics: IdMap<Vec<GlobalFormId>> = IdMap::default();
        for (plugin, idx) in per_plugin.into_iter().zip(0u32..) {
            let p = plugin?;
            for (id, offset) in p.records {
                let loc = Loc {
                    plugin: idx,
                    offset,
                };
                if let Some(prev) = records.insert(id, loc) {
                    overridden.entry(id).or_default().push(prev);
                }
            }
            for c in p.cells {
                cells.insert(c.edid.to_ascii_lowercase(), (c.id, c.edid));
            }
            for w in p.worldspaces {
                worldspaces.insert(w.edid.to_ascii_lowercase(), (w.id, w.edid));
            }
            for w in p.weathers {
                weathers.insert(w.edid.to_ascii_lowercase(), (w.id, w.edid));
            }
            for (world, x, y, cell) in p.exteriors {
                exteriors.insert((world, x, y), cell);
            }
            for (world, cell) in p.persistent {
                let cells = &mut persistent.entry(world).or_default().cells;
                if !cells.contains(&cell) {
                    cells.push(cell);
                }
            }
            for (topic, infos) in p.topics {
                merge_topic_infos(topics.entry(topic).or_default(), &infos);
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
            overridden,
            cells,
            children,
            worldspaces,
            weathers,
            exteriors,
            persistent,
            topics,
            lookups: crate::cells::Lookups::default(),
            asset_probe: None,
            settings_reads: AtomicUsize::new(0),
        })
    }

    /// Gives the world a way to ask whether an asset exists, so actors
    /// without a FaceGen head file get one built from head parts (see
    /// [`crate::actors`]). Without one every FaceGen file is assumed to
    /// exist.
    pub fn with_asset_probe(mut self, probe: AssetProbe) -> World<'a> {
        self.asset_probe = Some(probe);
        self
    }

    /// Counts of what the index holds.
    pub fn stats(&self) -> WorldStats {
        WorldStats {
            plugins: self.plugins.len(),
            records: self.records.len(),
            interior_cells: self.cells.len(),
            worldspaces: self.worldspaces.len(),
            exterior_cells: self.exteriors.len(),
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

    /// FormID of the worldspace named `edid` (case-insensitive).
    pub fn worldspace_id(&self, edid: &str) -> Option<GlobalFormId> {
        self.worldspaces
            .get(&edid.to_ascii_lowercase())
            .map(|(id, _)| *id)
    }

    /// EditorIDs (as written) of every worldspace.
    pub fn worldspace_edids(&self) -> impl Iterator<Item = &str> {
        self.worldspaces.values().map(|(_, e)| e.as_str())
    }

    /// The exterior cell at grid `(x, y)` of `world`.
    pub fn exterior_id(&self, world: GlobalFormId, x: i32, y: i32) -> Option<GlobalFormId> {
        self.exteriors.get(&(world, x, y)).copied()
    }

    /// Grid coordinates of every exterior cell of `world`.
    pub fn exterior_grids(&self, world: GlobalFormId) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.exteriors
            .keys()
            .filter(move |(w, _, _)| *w == world)
            .map(|&(_, x, y)| (x, y))
    }

    /// The winning record for `id`, if any plugin defines it.
    pub fn record(&self, id: GlobalFormId) -> Option<Result<Record<'_>>> {
        self.records.get(&id).map(|&l| self.record_at(l))
    }

    /// Every FormID whose winning record has signature `sig`, sorted.
    /// Only the 4-byte header tag is read, so this is cheap even for refs.
    pub fn ids_with_signature(&self, sig: [u8; 4]) -> Vec<GlobalFormId> {
        let mut ids: Vec<GlobalFormId> = self
            .records
            .iter()
            .filter(|(_, l)| {
                self.plugins.get(l.plugin as usize).is_some_and(|p| {
                    let at = l.offset as usize;
                    p.bytes().get(at..at + 4) == Some(&sig[..])
                })
            })
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Runs `f` on the winning record of `id` (header facts and the
    /// decompressed body). `None` when no plugin defines `id`.
    pub fn with_record<T>(
        &self,
        id: GlobalFormId,
        f: impl FnOnce(RecordInfo, &RecordBody<'_>) -> T,
    ) -> Option<Result<T>> {
        let loc = *self.records.get(&id)?;
        Some(self.with_record_at(loc, f))
    }

    /// Like [`World::with_record`], for every version of `id` in load order
    /// (the defining plugin first, the winner last). For records whose
    /// overrides only carry their own changes, such as `LCTN` added lists.
    pub fn with_record_versions<T>(
        &self,
        id: GlobalFormId,
        mut f: impl FnMut(RecordInfo, &RecordBody<'_>) -> T,
    ) -> Option<Result<Vec<T>>> {
        let winner = *self.records.get(&id)?;
        let earlier = self
            .overridden
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        Some(
            earlier
                .iter()
                .chain(std::iter::once(&winner))
                .map(|&loc| self.with_record_at(loc, &mut f))
                .collect(),
        )
    }

    fn with_record_at<T>(
        &self,
        loc: Loc,
        f: impl FnOnce(RecordInfo, &RecordBody<'_>) -> T,
    ) -> Result<T> {
        let rec = self.record_at(loc)?;
        let body = RecordBody::new(&rec)?;
        let info = RecordInfo {
            signature: rec.signature(),
            flags: rec.flags(),
            plugin: loc.plugin as usize,
            localized: self
                .plugins
                .get(loc.plugin as usize)
                .is_some_and(|p| p.header().is_localized()),
        };
        Ok(f(info, &body))
    }

    /// Plugin position (load order) of the winning definition of `id`.
    pub fn winner(&self, id: GlobalFormId) -> Option<usize> {
        self.records.get(&id).map(|l| l.plugin as usize)
    }

    /// The `INFO` records of a topic, top to bottom. Each plugin's
    /// topic-children group lists them in order; a later plugin keeps the
    /// place of an `INFO` already listed and puts a new one right after
    /// the `INFO` before it in its own group (at the top when it is first
    /// there). The CK also writes `PNAM` (previous `INFO`), which this
    /// order agrees with in plugins it wrote; reading the group order
    /// instead of `PNAM` is an unverified choice.
    pub fn topic_infos(&self, topic: GlobalFormId) -> &[GlobalFormId] {
        self.topics
            .get(&topic)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Every topic with at least one `INFO`, unsorted.
    pub fn topics_with_infos(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.topics.keys().copied()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_plugins_infos_keep_their_place_or_follow_their_neighbour() {
        let g = |n: u32| GlobalFormId::new(0, n);
        let mut list = Vec::new();
        merge_topic_infos(&mut list, &[g(1), g(2), g(3)]);
        assert_eq!(list, [g(1), g(2), g(3)]);
        // 2 is overridden in place; 9 follows it; 8 comes first.
        merge_topic_infos(&mut list, &[g(8), g(2), g(9)]);
        assert_eq!(list, [g(8), g(1), g(2), g(9), g(3)]);
    }
}
