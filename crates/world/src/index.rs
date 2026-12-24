//! The load-order-wide record index.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use sky_esp::{Entries, Entry, Group, GroupLabel, GroupType, Plugin, Record, Signature};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_records::RecordBody;

use crate::error::{Error, Result};
use crate::shared;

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
    /// (topic, its `INFO` records in group order, each with its `PNAM`).
    topics: Vec<(GlobalFormId, TopicInfos)>,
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

/// What a [`World`] reads and never writes: the plugins, the records'
/// places and the tables built from them on first use. Whatever goes here
/// depends on nothing but the plugins, as several worlds may stand over one
/// index.
pub struct Index<'a> {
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
    /// Topic (`DIAL`) to its `INFO` records, merged over the load order
    /// (see [`World::topic_infos`]).
    pub(crate) topics: IdMap<Vec<GlobalFormId>>,
    /// Ids by signature, built on first use (see
    /// [`World::ids_with_signature`]).
    pub(crate) by_signature: std::sync::OnceLock<HashMap<[u8; 4], Vec<GlobalFormId>>>,
    /// [`World::activate_children`].
    pub(crate) activate_children: std::sync::OnceLock<crate::parents::ActivateChildren>,
    /// [`World::persistent_references`].
    pub(crate) persistent_references: std::sync::OnceLock<Vec<GlobalFormId>>,
    /// [`World::unique_reference`]: each base's first actor.
    pub(crate) unique_references: std::sync::OnceLock<HashMap<GlobalFormId, GlobalFormId>>,
}

/// A load order to query: a shared [`Index`], and what one session writes
/// or hangs on it. Build once, query many times.
pub struct World<'a> {
    pub(crate) index: Arc<Index<'a>>,
    /// Whether an asset (a normalised path) exists in the mounted
    /// archives; set by [`World::with_asset_probe`].
    pub(crate) asset_probe: Option<AssetProbe>,
    /// Reads an asset ([`World::with_asset_reader`]).
    pub(crate) asset_reader: Option<AssetReader>,
    /// Game setting reads ([`crate::settings::float_settings`]).
    pub(crate) settings_reads: AtomicUsize,
    /// The player's level and the levels kept (see [`crate::leveling`]).
    pub(crate) leveling: crate::leveling::Leveling,
}

impl<'a> std::ops::Deref for World<'a> {
    type Target = Index<'a>;

    fn deref(&self) -> &Index<'a> {
        &self.index
    }
}

/// Answers whether a game asset exists (see [`World::with_asset_probe`]).
pub type AssetProbe = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Reads a game asset (see [`World::with_asset_reader`]).
pub type AssetReader = std::sync::Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// The persistent cells of a worldspace (normally one, overridden by later
/// plugins) and their references bucketed by grid cell, built on first use.
#[derive(Debug, Default)]
pub(crate) struct PersistentCells {
    pub cells: Vec<GlobalFormId>,
    pub built: std::sync::OnceLock<PersistentBuilt>,
    /// The worldspace's map markers, its parents' too
    /// ([`World::map_markers`]).
    pub markers: std::sync::OnceLock<std::sync::Arc<crate::MapMarkers>>,
}

/// What one pass over a worldspace's persistent references finds.
#[derive(Debug, Default)]
pub(crate) struct PersistentBuilt {
    pub by_grid: HashMap<(i32, i32), Vec<GlobalFormId>>,
    /// The map markers among them.
    pub markers: Vec<crate::MapMarker>,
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

/// Signatures [`World::ids_with_signature`] keeps no list of: placed
/// references, navmeshes and terrain are most of the records and are
/// reached through their cells instead.
pub const UNLISTED_SIGNATURES: [[u8; 4]; 4] = [*b"REFR", *b"ACHR", *b"NAVM", *b"LAND"];

/// The `INFO`s of a topic in one plugin, each with its `PNAM`.
type TopicInfos = Vec<(GlobalFormId, Option<GlobalFormId>)>;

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
                infos.push((
                    order.resolve(idx, r.form_id())?,
                    record_previous(order, idx, &r)?,
                ));
            }
        }
        out.topics.push((topic, infos));
    }
    Ok(())
}

/// Merges one plugin's `INFO`s of a topic (each with its `PNAM`, the
/// `INFO` before it) into `list` (see [`World::topic_infos`]).
pub(crate) fn merge_topic_infos(
    list: &mut Vec<GlobalFormId>,
    infos: &[(GlobalFormId, Option<GlobalFormId>)],
) {
    let mut prev: Option<GlobalFormId> = None;
    for &(info, pnam) in infos {
        let at = list.iter().position(|&x| x == info);
        let after = pnam
            .filter(|p| *p != info)
            .and_then(|p| list.iter().position(|&x| x == p));
        match (at, after) {
            // Listed where its `PNAM` says, or without one to follow.
            (Some(at), Some(p)) if at == p + 1 => {}
            (Some(_), None) => {}
            (Some(at), Some(_)) => {
                list.remove(at);
                let p = pnam
                    .and_then(|p| list.iter().position(|&x| x == p))
                    .unwrap_or(0);
                list.insert(p + 1, info);
            }
            (None, Some(p)) => list.insert(p + 1, info),
            (None, None) => {
                let at = prev
                    .and_then(|p| list.iter().position(|&x| x == p))
                    .map_or(0, |i| i + 1);
                list.insert(at, info);
            }
        }
        prev = Some(info);
    }
}

/// `PNAM` (the previous `INFO`) of an `INFO` record, if it names one.
fn record_previous(order: &LoadOrder, idx: usize, r: &Record<'_>) -> Result<Option<GlobalFormId>> {
    let data = r.data()?;
    for s in sky_esp::Subrecords::new(&data) {
        let s = s?;
        if s.signature == Signature(*b"PNAM") {
            let Some(raw) = s.data.get(0..4) else {
                return Ok(None);
            };
            let raw = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            // A null or unresolvable `PNAM` places nothing.
            return Ok((raw != 0).then(|| order.resolve(idx, raw).ok()).flatten());
        }
    }
    Ok(None)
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

impl<'a> Index<'a> {
    fn build(order: LoadOrder, plugins: Vec<Plugin<'a>>) -> Result<Self> {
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
        let mut info_topic: IdMap<GlobalFormId> = IdMap::default();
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
                // A plugin may move an `INFO` to another topic.
                for &(info, _) in &infos {
                    if let Some(old) = info_topic.insert(info, topic)
                        && old != topic
                        && let Some(list) = topics.get_mut(&old)
                    {
                        list.retain(|x| *x != info);
                    }
                }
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
        Ok(Index {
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
            by_signature: std::sync::OnceLock::new(),
            activate_children: std::sync::OnceLock::new(),
            persistent_references: Default::default(),
            unique_references: Default::default(),
            lookups: crate::cells::Lookups::default(),
        })
    }
}

impl<'a> World<'a> {
    /// Indexes `plugins`, which must be parallel to `order.plugins()`.
    pub fn build(order: LoadOrder, plugins: Vec<Plugin<'a>>) -> Result<Self> {
        Ok(World::over(Arc::new(Index::build(order, plugins)?)))
    }

    /// A world over `index`, with nothing written yet.
    pub(crate) fn over(index: Arc<Index<'a>>) -> World<'a> {
        World {
            index,
            asset_probe: None,
            asset_reader: None,
            settings_reads: AtomicUsize::new(0),
            leveling: Default::default(),
        }
    }

    /// Gives the world a way to ask whether an asset exists, so actors
    /// without a FaceGen head file get one built from head parts (see
    /// [`crate::actors`]). Without one every FaceGen file is assumed to
    /// exist.
    pub fn with_asset_probe(mut self, probe: AssetProbe) -> World<'a> {
        self.asset_probe = Some(probe);
        self
    }

    /// Gives whoever reads cells the mounted files of the game.
    pub fn with_asset_reader(mut self, reader: AssetReader) -> World<'a> {
        self.asset_reader = Some(reader);
        self
    }

    /// The bytes of the asset at `path`; `None` without a reader.
    pub fn read_asset(&self, path: &str) -> Option<Vec<u8>> {
        self.asset_reader.as_ref().and_then(|r| r(path))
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
    ///
    /// The first call for any signature but the bulky ones
    /// (`UNLISTED_SIGNATURES`) reads the header tag of every record
    /// once and keeps the ids of each signature (about 0.1 s on the full
    /// game); later calls copy a list. The bulky ones scan every time.
    pub fn ids_with_signature(&self, sig: [u8; 4]) -> Vec<GlobalFormId> {
        if UNLISTED_SIGNATURES.contains(&sig) {
            let mut ids: Vec<GlobalFormId> = self
                .records
                .iter()
                .filter(|(_, l)| self.signature_at(**l) == Some(sig))
                .map(|(&id, _)| id)
                .collect();
            ids.sort_unstable();
            return ids;
        }
        self.by_signature
            .get_or_init(|| {
                let mut map: HashMap<[u8; 4], Vec<GlobalFormId>> = HashMap::new();
                for (&id, &l) in &self.records {
                    if let Some(s) = self.signature_at(l)
                        && !UNLISTED_SIGNATURES.contains(&s)
                    {
                        map.entry(s).or_default().push(id);
                    }
                }
                for ids in map.values_mut() {
                    ids.sort_unstable();
                    ids.shrink_to_fit();
                }
                map
            })
            .get(&sig)
            .cloned()
            .unwrap_or_default()
    }

    /// The header tag of the record at `l`.
    fn signature_at(&self, l: Loc) -> Option<[u8; 4]> {
        let at = l.offset as usize;
        self.plugins
            .get(l.plugin as usize)?
            .bytes()
            .get(at..at + 4)?
            .try_into()
            .ok()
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

    /// The `INFO` records of a topic, top to bottom, merged over the
    /// load order. An `INFO` with a `PNAM` (the `INFO` before it, which
    /// the CK writes) that is listed goes right after it, also when a
    /// later plugin's override changes it: this is how a plugin puts a
    /// response into a master's topic. Without a usable `PNAM` an `INFO`
    /// already listed keeps its place and a new one follows the `INFO`
    /// before it in its plugin's topic-children group (at the top when
    /// it is first there). An `INFO` a later plugin lists under another
    /// topic leaves the old one. That `PNAM` wins over the group order
    /// where they disagree is an unverified choice (the official DLC
    /// disagree in 21 topics, where the `PNAM` chain is the consistent
    /// one).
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
    /// as in the original game. While a world over the same files is held
    /// (same names, paths, sizes and times, in the same order), the new one
    /// shares its index.
    pub fn open(data_dir: impl AsRef<Path>, names: &[&str]) -> Result<Self> {
        let dir = data_dir.as_ref();
        let files: Vec<(&str, PathBuf)> = names.iter().map(|n| (*n, dir.join(n))).collect();
        Self::open_files(&files)
    }

    /// [`open`](Self::open) with each plugin at its own path, as
    /// `(name, path)` in preferred load order: plugins from mod folders
    /// layered over the Data folder. Names are what masters refer to.
    pub fn open_files<N: AsRef<str> + Sync, P: AsRef<Path> + Sync>(
        files: &[(N, P)],
    ) -> Result<Self> {
        let index = match shared::key(files) {
            Some(key) => shared::index_of(key, || Index::open_files(files))?,
            None => Arc::new(Index::open_files(files)?),
        };
        Ok(World::over(index))
    }
}

impl Index<'static> {
    fn open_files<N: AsRef<str> + Sync, P: AsRef<Path> + Sync>(files: &[(N, P)]) -> Result<Self> {
        let opened = par_map(files.len(), |i| Plugin::open(files[i].1.as_ref()));
        let mut infos = Vec::with_capacity(files.len());
        let mut by_name = HashMap::new();
        for ((name, _), p) in files.iter().zip(opened) {
            let (name, p) = (name.as_ref(), p?);
            infos.push(PluginInfo::from_header(name, p.header()));
            by_name.insert(name.to_ascii_lowercase(), p);
        }
        let preferred: Vec<String> = files.iter().map(|(n, _)| n.as_ref().to_owned()).collect();
        let (order, report) = LoadOrder::build(infos, &preferred);
        if !report.is_clean() {
            return Err(Error::BadLoadOrder(format!("{:?}", report.issues)));
        }
        let plugins: Vec<Plugin<'static>> = order
            .plugins()
            .iter()
            .filter_map(|p| by_name.remove(&p.name.to_ascii_lowercase()))
            .collect();
        Index::build(order, plugins)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_plugins_infos_keep_their_place_or_follow_their_neighbour() {
        let g = |n: u32| GlobalFormId::new(0, n);
        let plain = |ids: &[u32]| ids.iter().map(|&n| (g(n), None)).collect::<Vec<_>>();
        let mut list = Vec::new();
        merge_topic_infos(&mut list, &plain(&[1, 2, 3]));
        assert_eq!(list, [g(1), g(2), g(3)]);
        // Without `PNAM`: 2 is overridden in place; 9 follows it; 8
        // comes first.
        merge_topic_infos(&mut list, &plain(&[8, 2, 9]));
        assert_eq!(list, [g(8), g(1), g(2), g(9), g(3)]);
    }

    #[test]
    fn pnam_places_an_info_whatever_its_place_in_the_group() {
        let g = |n: u32| GlobalFormId::new(0, n);
        let mut list = vec![g(1), g(2), g(3)];
        // 7 is new and first in its group, but follows 2; 3 is
        // overridden to follow 7.
        merge_topic_infos(&mut list, &[(g(7), Some(g(2))), (g(3), Some(g(7)))]);
        assert_eq!(list, [g(1), g(2), g(7), g(3)]);
        // An override whose `PNAM` changed moves.
        merge_topic_infos(&mut list, &[(g(1), Some(g(3)))]);
        assert_eq!(list, [g(2), g(7), g(3), g(1)]);
        // A `PNAM` naming an `INFO` that is not listed, or itself, is
        // not followed.
        merge_topic_infos(&mut list, &[(g(9), Some(g(99))), (g(2), Some(g(2)))]);
        assert_eq!(list, [g(9), g(2), g(7), g(3), g(1)]);
    }

    /// A topic and its `INFO`s (`(id, PNAM)`), as the CK writes them.
    fn topic(id: u32, infos: &[(u32, Option<u32>)]) -> Vec<u8> {
        use sky_esp::testutil::{group, record, sub};
        let mut out = record(b"DIAL", 0, id, &[]);
        let mut children = Vec::new();
        for &(info, pnam) in infos {
            let body = pnam.map_or(Vec::new(), |p| sub(b"PNAM", &p.to_le_bytes()));
            children.extend(record(b"INFO", 0, info, &body));
        }
        out.extend(group(id.to_le_bytes(), 7, &children));
        out
    }

    #[test]
    fn a_dlc_info_follows_the_master_info_its_pnam_names() {
        use sky_esp::testutil::{group, tes4};
        let mut master = tes4(1, 0, &[], None);
        master.extend(group(
            *b"DIAL",
            0,
            &topic(
                0x100,
                &[
                    (0x201, None),
                    (0x202, Some(0x201)),
                    (0x203, Some(0x202)),
                    (0x204, Some(0x203)),
                ],
            ),
        ));
        // The DLC lists its new response first in the group, after 202
        // by `PNAM`, re-chains 203 behind it, and moves 204 to a topic
        // of its own.
        let mut dlc = tes4(1, 0, &["Master.esm"], None);
        let mut topics = topic(
            0x100,
            &[(0x0100_0801, Some(0x202)), (0x203, Some(0x0100_0801))],
        );
        topics.extend(topic(0x0100_0900, &[(0x204, None)]));
        dlc.extend(group(*b"DIAL", 0, &topics));
        let w = crate::testutil::world_of(vec![("Master.esm", master), ("Dlc.esm", dlc)])
            .expect("world");
        let g = GlobalFormId::new;
        assert_eq!(
            w.topic_infos(g(0, 0x100)),
            [g(0, 0x201), g(0, 0x202), g(1, 0x801), g(0, 0x203)]
        );
        assert_eq!(w.topic_infos(g(1, 0x900)), [g(0, 0x204)]);
    }

    #[test]
    fn ids_by_signature_come_from_one_pass_and_agree_with_a_scan() {
        let w = crate::testutil::doors_world().expect("world");
        for sig in [*b"DOOR", *b"CELL", *b"REFR", *b"XXXX"] {
            let mut scan: Vec<GlobalFormId> = w
                .records
                .iter()
                .filter(|(_, l)| w.signature_at(**l) == Some(sig))
                .map(|(&id, _)| id)
                .collect();
            scan.sort_unstable();
            assert_eq!(w.ids_with_signature(sig), scan, "{sig:?}");
        }
        assert!(!w.ids_with_signature(*b"DOOR").is_empty());
        assert!(!w.ids_with_signature(*b"REFR").is_empty());
        // The lists exist now and hold no placed references.
        let lists = w.by_signature.get().expect("built");
        assert!(lists.contains_key(b"DOOR") && !lists.contains_key(b"REFR"));
    }
}
