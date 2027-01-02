//! Distant LOD inside a [`Scene`]: meshes are built by the caller (on
//! worker threads), queued here and uploaded a few per
//! [`Scene::update`]; their textures stream through the scene's texture
//! cache. A block is drawn only once shown ([`Scene::show_lod`]), and
//! [`Scene::lod_ready`] says when showing it would draw it with every
//! texture, so the caller can swap LOD levels without flashing
//! placeholder colours. Textures a resident LOD binds are touched in every
//! frame that may evict (`Scene::residency_due_now`), so they are never
//! evicted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use super::{Res, Scene};
use crate::cache::AssetState;
use crate::gpu::{LOD_NOISE_TEXTURE, LodId, LodMaskUniform, Renderer, TreeLodId};
use crate::lod::{Fade, Grid, LodFades, LodMesh, visible_ranges};

/// LOD meshes uploaded per [`Scene::update`], so a burst of arrivals is
/// spread over frames instead of stalling one.
pub const LOD_UPLOADS_PER_UPDATE: usize = 6;

struct ResidentShape {
    id: LodId,
    cells: Vec<(Grid, Range<u32>)>,
    index_count: u32,
    /// Its textures: indices into [`ResidentLod::textures`].
    textures: Vec<usize>,
    /// How many of `textures` were on the GPU when it was last bound.
    bound: usize,
}

struct ResidentTrees {
    id: TreeLodId,
    /// Index of the atlas in [`ResidentLod::textures`].
    atlas: usize,
    /// The atlas was on the GPU when last bound.
    bound: bool,
}

/// A texture a resident LOD binds: its cache key (built once, so touching
/// it every frame allocates nothing) and whether it is on the GPU.
struct LodTexture {
    key: Res,
    on_gpu: bool,
}

impl LodTexture {
    fn path(&self) -> &str {
        match &self.key {
            Res::Texture(p) | Res::Model(p) => p,
        }
    }
}

struct ResidentLod {
    textures: Vec<LodTexture>,
    shapes: Vec<ResidentShape>,
    trees: Option<ResidentTrees>,
    /// Every texture is on the GPU or failed to load.
    ready: bool,
}

/// LOD state of a scene.
#[derive(Default)]
pub(super) struct LodState {
    resident: HashMap<u64, ResidentLod>,
    queued: VecDeque<(u64, LodMesh)>,
    removed: Vec<u64>,
    shown: HashSet<u64>,
    hidden: HashSet<Grid>,
    /// Those of them whose models are still loading.
    waiting: HashSet<Grid>,
    /// Blocks fading in (shown) or out (hidden, still drawn).
    fades: LodFades,
    /// Fades finished this update (kept to reuse its allocation).
    fades_done: Vec<(u64, bool)>,
    /// Cache key of the noise texture.
    noise: Option<Res>,
    /// Shown set or hidden cells changed: recompute the draw ranges.
    dirty: bool,
    mask_dirty: bool,
}

impl Scene {
    /// Queues LOD `mesh` under `key` (replacing any with that key) and
    /// starts loading its textures. Not drawn until shown; never blocks.
    pub fn add_lod(&mut self, key: u64, mesh: LodMesh) {
        for t in mesh.texture_paths() {
            self.textures.request(&t);
        }
        if mesh.kind == crate::lod::LodKind::Terrain {
            self.textures.request(LOD_NOISE_TEXTURE);
        }
        self.lod.queued.retain(|(k, _)| *k != key);
        if self.lod.resident.contains_key(&key) {
            self.lod.removed.push(key);
        }
        self.lod.queued.push_back((key, mesh));
    }

    /// Drops the LOD stored under `key` (freed in the next update).
    pub fn remove_lod(&mut self, key: u64) {
        self.lod.queued.retain(|(k, _)| *k != key);
        self.lod.removed.push(key);
        self.lod.shown.remove(&key);
        self.lod.fades.remove(key);
    }

    /// Starts or stops drawing the LOD under `key` (from the next update).
    /// It fades in or out over [`crate::lod::LOD_FADE_FRAMES`] updates; a
    /// block shown while another is hidden in the same update dissolves
    /// into it.
    pub fn show_lod(&mut self, key: u64, shown: bool) {
        let changed = if shown {
            self.lod.shown.insert(key)
        } else {
            self.lod.shown.remove(&key)
        };
        if changed {
            if shown {
                self.lod.fades.fade_in(key, self.frame);
            } else if self.lod.resident.contains_key(&key) {
                self.lod.fades.fade_out(key, self.frame);
            } else {
                self.lod.fades.remove(key);
            }
        }
        self.lod.dirty |= changed;
    }

    /// Ends every dissolve in the next update: what is shown draws whole,
    /// what is hidden not at all.
    pub fn cut_lod_fades(&mut self) {
        self.lod.fades.end_all();
    }

    /// Whether any LOD is still fading in or out.
    pub fn lod_fading(&self) -> bool {
        !self.lod.fades.is_empty()
    }

    /// Whether the LOD under `key` is uploaded with every texture on the
    /// GPU (or failed): showing it draws its final look.
    pub fn lod_ready(&self, key: u64) -> bool {
        self.lod.resident.get(&key).is_some_and(|l| l.ready)
    }

    /// The cells drawn at full detail: LOD object and water segments over
    /// them are left out and terrain LOD is discarded there.
    pub fn set_lod_hidden(&mut self, cells: impl IntoIterator<Item = Grid>) {
        let cells: HashSet<Grid> = cells.into_iter().collect();
        if cells != self.lod.hidden {
            self.lod.hidden = cells;
            self.lod.dirty = true;
            self.lod.mask_dirty = true;
        }
    }

    /// The cells among the hidden ones whose models are still loading:
    /// their LOD objects and trees are drawn until they are in.
    pub fn set_lod_waiting(&mut self, cells: &HashSet<Grid>) {
        if *cells != self.lod.waiting {
            self.lod.waiting.clone_from(cells);
            self.lod.dirty = true;
            self.lod.mask_dirty = true;
        }
    }

    /// LOD meshes uploaded and not removed, and how many are queued.
    pub fn lod_counts(&self) -> (usize, usize) {
        (self.lod.resident.len(), self.lod.queued.len())
    }

    /// `look`: the blocks' textures are marked, asked for and bound, as
    /// they are after an upload.
    pub(super) fn update_lod(&mut self, r: &mut Renderer, look: bool) {
        for key in std::mem::take(&mut self.lod.removed) {
            let Some(l) = self.lod.resident.remove(&key) else {
                continue;
            };
            for s in l.shapes {
                r.remove_lod(s.id);
            }
            if let Some(t) = l.trees {
                r.remove_tree_lod(t.id);
            }
        }
        let mut uploaded = 0;
        while uploaded < LOD_UPLOADS_PER_UPDATE {
            let Some((key, mesh)) = self.lod.queued.pop_front() else {
                break;
            };
            let paths = mesh.texture_paths();
            let index = |p: &String| paths.binary_search(p).unwrap_or(0);
            let shapes = mesh
                .shapes
                .iter()
                .map(|s| {
                    let textures: Vec<usize> =
                        s.diffuse.iter().chain(&s.normal).map(index).collect();
                    let bound = textures
                        .iter()
                        .filter(|&&i| r.has_texture(&paths[i]))
                        .count();
                    ResidentShape {
                        id: r.upload_lod(s),
                        cells: s.cells.clone(),
                        index_count: s.mesh.indices.len() as u32,
                        textures,
                        bound,
                    }
                })
                .collect();
            let trees = mesh.trees.as_ref().map(|t| ResidentTrees {
                id: r.upload_tree_lod(t),
                atlas: index(&t.atlas),
                bound: r.has_texture(&t.atlas),
            });
            let textures = paths
                .into_iter()
                .map(|p| LodTexture {
                    key: Res::Texture(p),
                    on_gpu: false,
                })
                .collect();
            self.lod.resident.insert(
                key,
                ResidentLod {
                    textures,
                    shapes,
                    trees,
                    ready: false,
                },
            );
            self.lod.dirty = true;
            uploaded += 1;
        }
        let mut rebind = Vec::new();
        let mut rebind_trees = Vec::new();
        let blocks = (look || uploaded > 0).then(|| self.lod.resident.values_mut());
        for l in blocks.into_iter().flatten() {
            let mut settled = true;
            for t in &mut l.textures {
                self.lru.touch(&t.key, self.frame);
                t.on_gpu = r.has_texture(t.path());
                if t.on_gpu {
                    continue;
                }
                match self.textures.get(t.path()) {
                    AssetState::Failed(_) => {}
                    AssetState::Unknown => {
                        // Evicted while unused, needed again.
                        self.textures.request(t.path());
                        settled = false;
                    }
                    _ => settled = false,
                }
            }
            let on = |i: &usize| l.textures.get(*i).is_some_and(|t| t.on_gpu);
            if let Some(t) = &mut l.trees {
                let now = on(&t.atlas);
                if now != t.bound {
                    t.bound = now;
                    rebind_trees.push(t.id);
                }
            }
            for s in &mut l.shapes {
                let now = s.textures.iter().filter(|i| on(i)).count();
                if now != s.bound {
                    s.bound = now;
                    rebind.push(s.id);
                }
            }
            l.ready = settled;
        }
        self.update_lod_fades(r);
        self.update_lod_noise(r);
        r.refresh_lod(rebind);
        r.refresh_tree_lod(rebind_trees);
        if std::mem::take(&mut self.lod.dirty) {
            let (hidden, waiting) = (&self.lod.hidden, &self.lod.waiting);
            for (key, l) in &self.lod.resident {
                let shown = self.lod.shown.contains(key) || self.lod.fades.fading_out(*key);
                for s in &l.shapes {
                    let ranges = if shown {
                        visible_ranges(&s.cells, s.index_count, |c| {
                            hidden.contains(&c) && !waiting.contains(&c)
                        })
                    } else {
                        Vec::new()
                    };
                    r.set_lod_ranges(s.id, ranges);
                }
                if let Some(t) = &l.trees {
                    r.show_tree_lod(t.id, shown);
                }
            }
        }
        if std::mem::take(&mut self.lod.mask_dirty) {
            let mask = LodMaskUniform::new(
                mask_centre(&self.lod.hidden),
                self.lod.hidden.iter().copied(),
            );
            r.set_lod_mask(&mask.waiting(self.lod.waiting.iter().copied()));
        }
    }
}

impl Scene {
    /// Applies this update's fades; a block that faded out stops drawing.
    fn update_lod_fades(&mut self, r: &mut Renderer) {
        if self.lod.fades.is_empty() {
            return;
        }
        let set = |r: &mut Renderer, l: &ResidentLod, fade: Fade| {
            for s in &l.shapes {
                r.set_lod_fade(s.id, fade);
            }
            if let Some(t) = &l.trees {
                r.set_tree_lod_fade(t.id, fade);
            }
        };
        for (key, fade) in self.lod.fades.iter(self.frame) {
            if let Some(l) = self.lod.resident.get(&key) {
                set(r, l, fade);
            }
        }
        let mut done = std::mem::take(&mut self.lod.fades_done);
        self.lod.fades.finish(self.frame, &mut done);
        for (key, faded_in) in done.drain(..) {
            if let Some(l) = self.lod.resident.get(&key) {
                set(r, l, Fade::OPAQUE);
            }
            if !faded_in {
                self.lod.dirty = true;
            }
        }
        self.lod.fades_done = done;
    }

    /// Keeps the landscape noise bound while any LOD is resident.
    fn update_lod_noise(&mut self, r: &mut Renderer) {
        if self.lod.resident.is_empty() {
            return;
        }
        let path = LOD_NOISE_TEXTURE;
        if r.has_texture(path) {
            let key = self
                .lod
                .noise
                .get_or_insert_with(|| Res::Texture(path.to_owned()));
            self.lru.touch(key, self.frame);
            if r.lod_noise().is_none() {
                r.set_lod_noise(Some(path));
            }
        } else {
            if r.lod_noise().is_some() {
                r.set_lod_noise(None);
            }
            if matches!(self.textures.get(path), AssetState::Unknown) {
                self.textures.request(path);
            }
        }
    }
}

/// Centre of the cells' bounding box (the mask window is centred there).
fn mask_centre(cells: &HashSet<Grid>) -> Grid {
    let mut it = cells.iter();
    let Some(&first) = it.next() else {
        return (0, 0);
    };
    let (lo, hi) = it.fold((first, first), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    ((lo.0 + hi.0).div_euclid(2), (lo.1 + hi.1).div_euclid(2))
}
