//! Distant LOD inside a [`Scene`]: meshes are built by the caller (on
//! worker threads), queued here and uploaded a few per
//! [`Scene::update`]; their textures stream through the scene's texture
//! cache. A block is drawn only once shown ([`Scene::show_lod`]), and
//! [`Scene::lod_ready`] says when showing it would draw it with every
//! texture, so the caller can swap LOD levels without flashing
//! placeholder colours. Textures a resident LOD binds are touched every
//! frame, so they are never evicted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use super::{Res, Scene};
use crate::cache::AssetState;
use crate::gpu::{LodId, LodMaskUniform, Renderer, TreeLodId};
use crate::lod::{Grid, LodMesh, visible_ranges};

/// LOD meshes uploaded per [`Scene::update`], so a burst of arrivals is
/// spread over frames instead of stalling one.
pub const LOD_UPLOADS_PER_UPDATE: usize = 6;

struct ResidentShape {
    id: LodId,
    cells: Vec<(Grid, Range<u32>)>,
    index_count: u32,
    textures: Vec<String>,
    /// How many of `textures` were on the GPU when it was last bound.
    bound: usize,
}

struct ResidentTrees {
    id: TreeLodId,
    atlas: String,
    /// The atlas was on the GPU when last bound.
    bound: bool,
}

struct ResidentLod {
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
    }

    /// Starts or stops drawing the LOD under `key` (from the next update).
    pub fn show_lod(&mut self, key: u64, shown: bool) {
        let changed = if shown {
            self.lod.shown.insert(key)
        } else {
            self.lod.shown.remove(&key)
        };
        self.lod.dirty |= changed;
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

    /// LOD meshes uploaded and not removed, and how many are queued.
    pub fn lod_counts(&self) -> (usize, usize) {
        (self.lod.resident.len(), self.lod.queued.len())
    }

    pub(super) fn update_lod(&mut self, r: &mut Renderer) {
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
            let shapes = mesh
                .shapes
                .iter()
                .map(|s| {
                    let textures: Vec<String> =
                        s.diffuse.iter().chain(&s.normal).cloned().collect();
                    let bound = textures.iter().filter(|t| r.has_texture(t)).count();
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
                atlas: t.atlas.clone(),
                bound: r.has_texture(&t.atlas),
            });
            self.lod.resident.insert(
                key,
                ResidentLod {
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
        for l in self.lod.resident.values_mut() {
            let mut settled = true;
            if let Some(t) = &mut l.trees {
                self.lru.touch(&Res::Texture(t.atlas.clone()), self.frame);
                let now = r.has_texture(&t.atlas);
                if !now {
                    match self.textures.get(&t.atlas) {
                        AssetState::Failed(_) => {}
                        AssetState::Unknown => {
                            self.textures.request(&t.atlas);
                            settled = false;
                        }
                        _ => settled = false,
                    }
                }
                if now != t.bound {
                    t.bound = now;
                    rebind_trees.push(t.id);
                }
            }
            for s in &mut l.shapes {
                let mut now = 0;
                for t in &s.textures {
                    self.lru.touch(&Res::Texture(t.clone()), self.frame);
                    if r.has_texture(t) {
                        now += 1;
                        continue;
                    }
                    match self.textures.get(t) {
                        AssetState::Failed(_) => {}
                        AssetState::Unknown => {
                            // Evicted while unused, needed again.
                            self.textures.request(t);
                            settled = false;
                        }
                        _ => settled = false,
                    }
                }
                if now != s.bound {
                    s.bound = now;
                    rebind.push(s.id);
                }
            }
            l.ready = settled;
        }
        r.refresh_lod(rebind);
        r.refresh_tree_lod(rebind_trees);
        if std::mem::take(&mut self.lod.dirty) {
            let hidden = &self.lod.hidden;
            for (key, l) in &self.lod.resident {
                let shown = self.lod.shown.contains(key);
                for s in &l.shapes {
                    let ranges = if shown {
                        visible_ranges(&s.cells, s.index_count, |c| hidden.contains(&c))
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
            r.set_lod_mask(&LodMaskUniform::new(
                mask_centre(&self.lod.hidden),
                self.lod.hidden.iter().copied(),
            ));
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
