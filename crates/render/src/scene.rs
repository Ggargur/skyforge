//! Streams placed models and their textures through the VFS onto the GPU.
//!
//! Parsing, packing and texture preparation run on worker threads
//! ([`AssetCache`]); [`Scene::update`] only uploads finished assets, within
//! a per-frame byte budget, and instances whose model is not resident yet
//! are skipped. Textures arrive after their meshes: materials start with
//! neutral fallbacks and are rebound when the real textures land.
//!
//! Memory: once an asset is on the GPU its CPU copy is dropped
//! ([`AssetCache::take`]). GPU residency is bounded by a byte budget
//! ([`Scene::set_gpu_budget`]); models and textures not used by the current
//! instances are evicted least-recently-used first and re-read from the VFS
//! if they are needed again.
//!
//! Prefetch: [`Scene::set_prefetch`] names models and textures that are
//! not drawn yet but soon will be (the destination of a load door). They
//! load at a lower priority than the drawn ones: their loads are queued
//! only while everything drawn is resident, so a prefetch never delays the
//! current view. Once resident they are kept from eviction while named and
//! the GPU budget allows (over it they go before anything drawn), so a swap
//! to them draws complete in its first frame;
//! [`StreamStats::prefetch_pending`] says how many are still loading.
//!
//! Picking: every resident model keeps its triangles ([`PickMesh`]) for
//! [`Scene::ray_hit`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use sky_dds::Dds;
use sky_vfs::{Vfs, normalize_path};

use crate::CloseUp;
use crate::actor::ActorRecipe;
use crate::actor::{BonePose, ClipMix};
use crate::alternate::{AlternateTextures, ShapeKey};
use crate::anim::{Layer, PoseScratch, Rig, RigProject};
use crate::batch::{
    ActorTint, DrawItem, FramePlan, Instance, MaterialId, MeshId, SkinnedItem, plan_frame,
};
use crate::body::BodyMesh;
use crate::cache::{AssetCache, AssetState};
use crate::gpu::Renderer;
use crate::material::Material;
use crate::mesh::Aabb;
use crate::model::{Model, ModelOptions};
use crate::pick::PickMesh;
use crate::residency::Lru;
use crate::skin::{
    PaletteBone, Section, ShapeSkin, Skeleton, extend_palette, morph_factor, palette_bones,
    section_ranges, visible_ranges, weight_sibling,
};
use crate::texture::TextureUpload;
use crate::view_cull::{self, Frustum};
pub use face::{FaceExpression, HeadLook};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::{ClipSample, MAX_CLIPS};

#[path = "scene_alpha.rs"]
mod alpha;
#[path = "scene_body.rs"]
mod body;
#[path = "scene_doors.rs"]
mod doors;
pub use doors::LeafPose;
#[path = "scene_effects.rs"]
mod effects;
mod face;
#[path = "scene_grass.rs"]
mod grass;
#[path = "scene_item.rs"]
mod item;
#[path = "scene_lod.rs"]
mod lod;
#[path = "scene_terrain.rs"]
mod terrain;
#[path = "scene_water.rs"]
mod water;
pub use effects::{
    MAX_ADDON_MODELS, MAX_ADDON_SETS, MAX_EFFECTS, MAX_MODEL_MEMBRANES, MAX_PLACED_EFFECTS,
    PLACED_EFFECT_DISTANCE, SkinAddons,
};
pub use grass::GRASS_UPLOADS_PER_UPDATE;
pub use lod::LOD_UPLOADS_PER_UPDATE;

/// Per NIF block of a shape, how far it has moved in model space.
pub type NodePoses = Arc<Vec<(u32, Mat4)>>;

/// The model sequences a placed object plays ([`Scene::set_playing`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    /// Their names; none plays nothing.
    pub sequences: Vec<String>,
    /// Seconds each had run when told, by the same index; none for one
    /// that starts now.
    pub at: Vec<f32>,
    /// Changed each time what plays does.
    pub cue: u32,
}

impl Playing {
    /// The seconds into sequence `i`, `since` seconds after it was told.
    pub(crate) fn seconds(&self, i: usize, since: f64) -> f64 {
        let at = self.at.get(i).copied().filter(|a| a.is_finite());
        f64::from(at.unwrap_or(0.0).max(0.0)) + since.max(0.0)
    }
}

/// Animated actors farther than this from the camera (game units, about
/// one exterior cell) are not re-posed; they keep their last pose. A
/// viewer choice (the original throttles distant animation in its own
/// way); the animation clock is absolute, so an actor coming back in range
/// resumes at the current time, in phase with the others.
pub const ANIMATION_DISTANCE: f32 = 4096.0;

/// Whether an actor at `position` is re-posed for a camera at `eye`.
fn animated_at(position: Vec3, eye: Option<Vec3>) -> bool {
    eye.is_none_or(|e| e.distance_squared(position) <= ANIMATION_DISTANCE * ANIMATION_DISTANCE)
}

/// Default GPU budget for streamed meshes and textures.
pub const DEFAULT_GPU_BUDGET: u64 = 2 << 30;

#[derive(Clone)]
struct ResidentShape {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
    blended: bool,
    no_sort: bool,
    center: Vec3,
    /// Textures the shader binds for this shape's material.
    textures: Vec<String>,
    /// Skinned shapes: bones, bind and partitions (no vertices).
    skin: Option<Arc<ShapeSkin>>,
    /// A skinned shape a blow can land on: solid (not blended, no effect).
    body: Option<Arc<BodyMesh>>,
    index_count: u32,
    /// The model's weight morph: whether it is the heavy (`_1`) file.
    heavy: Option<bool>,
    /// The material as loaded (variants replace its textures).
    source: Arc<Material>,
    /// The shape's NIF name (alternate textures name shapes).
    name: Option<Arc<str>>,
    /// Its 3D index ([`crate::model::ModelShape::index`]).
    index: u32,
    /// The names of the nodes above it ([`crate::model::ModelShape::nodes`]).
    nodes: Arc<[String]>,
    /// Its model's [`crate::Model::hangs_from`].
    hangs_from: Option<Arc<str>>,
    /// A weapon's scabbard ([`crate::model::ModelShape::scabbard`]).
    scabbard: bool,
    /// The arrow on the string, not the quiver ([`crate::ActorPart::ammo`]).
    arrow: bool,
    /// Its NIF block and whether it is effect-shaded
    /// ([`crate::model::ModelShape::effect`]).
    block: u32,
    effect: bool,
    /// The centre in its own space (before `local`).
    local_center: Vec3,
    /// The mesh's box in that space (`None`: always drawn).
    bounds: Option<Aabb>,
    /// Skinned shapes: the box of each bone's vertices
    /// ([`crate::view_cull`]).
    bone_boxes: Option<Arc<[Option<Aabb>]>>,
}

/// Whether any of `actors` wears the model `key` (normalised path).
fn actors_wear<'a>(mut actors: impl Iterator<Item = &'a ActorRecipe>, key: &str) -> bool {
    actors.any(|r| r.parts.iter().any(|p| p.model == key))
}

/// GPU bytes of a skinned shape's second vertex stream.
fn skin_stream_bytes(skin: Option<&ShapeSkin>) -> u64 {
    skin.map_or(0, |k| {
        (k.vertices.len() * size_of::<crate::skin::SkinVertex>()) as u64
    })
}

/// Whether `shape` is part of an ammunition model's quiver.
fn in_quiver(shape: &crate::model::ModelShape) -> bool {
    (shape.nodes.iter()).any(|n| n.eq_ignore_ascii_case("ArrowQuiver"))
}

/// Where an unskinned shape of an actor hangs: the skeleton node its
/// model names ([`Model::hangs_from`]: a shield's `SHIELD`), else the
/// actor's root.
fn attached_node(name: Option<&str>, skeleton: &Skeleton) -> Option<usize> {
    skeleton.index.get(name?).copied()
}

/// A skeleton node by lowercase name and its rest node-to-root
/// transform (identity when the skeleton lacks it).
fn rest_node(name: Option<&str>, skeleton: &Skeleton) -> (Option<usize>, Mat4) {
    let node = attached_node(name, skeleton);
    let xf = name
        .filter(|_| node.is_some())
        .and_then(|n| skeleton.bones.get(n))
        .copied()
        .unwrap_or(Mat4::IDENTITY);
    (node, xf)
}

/// An unskinned actor draw: its shape's local transform and model-space
/// centre, the skeleton node it hangs from and that node's last
/// node-to-root transform.
#[derive(Debug, Clone, Copy)]
struct StaticLocal {
    local: Mat4,
    center: Vec3,
    node: Option<usize>,
    node_xf: Mat4,
    /// A weapon blade: its node and rest transform sheathed and drawn.
    weapon: Option<[(Option<usize>, Mat4); 2]>,
    /// Which of the actor's weapons it belongs to
    /// ([`crate::WeaponAttach::slot`]).
    slot: u8,
    /// The arrow on the string: in the hand only nocked.
    arrow: bool,
    /// A shield's [`crate::ActorPart::stowed_for`]: `weapon`'s second place
    /// is nowhere, taken while one of those weapons is held.
    stowed_for: u8,
    /// The mesh's box, under the item's transform.
    bounds: Option<Aabb>,
}

impl StaticLocal {
    /// Which of `weapon`'s two places it is in, the actor holding the
    /// weapon `held` with an arrow `nocked` or not.
    fn hand(&self, held: Option<u8>, nocked: bool) -> usize {
        if self.stowed_for != 0 {
            let both = |s| self.stowed_for & effects::slot_bit(s) != 0;
            return usize::from(held.is_some_and(both));
        }
        usize::from(held == Some(self.slot) && (nocked || !self.arrow))
    }

    fn place(&self, item: &mut DrawItem, actor: Mat4) {
        let m = actor * self.node_xf;
        item.transform = m * self.local;
        item.center = m.transform_point3(self.center);
    }
}

/// The shapes of a model drawn with replaced textures (an actor's head
/// part with a texture set, a placed model's alternate textures): the base
/// model's meshes, own materials.
struct Variant {
    /// The model the variant is made from.
    base: String,
    shapes: Vec<ResidentShape>,
}

/// A GPU-resident resource tracked by the LRU.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Res {
    Model(String),
    Texture(String),
}

/// Load counters for diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub models_resident: usize,
    pub models_pending: usize,
    pub models_failed: usize,
    pub models_evicted: usize,
    pub textures_resident: usize,
    pub textures_pending: usize,
    pub textures_failed: usize,
    pub textures_evicted: usize,
    /// Bytes of meshes and textures currently on the GPU.
    pub gpu_bytes: u64,
    /// Prefetched models and textures not on the GPU yet (failed ones do
    /// not count), including the textures of prefetched models.
    pub prefetch_pending: usize,
    /// Drawn models and their textures not on the GPU yet (failed ones do
    /// not count): 0 once everything the current instances use is
    /// resident. Prefetch loads are queued only then.
    pub drawn_pending: usize,
    /// Actors placed, and those with at least one part drawn.
    pub actors: usize,
    pub actors_drawn: usize,
    /// Bone matrices in the palette.
    pub palette_bones: usize,
    /// Time the last palette rebuild took, in microseconds.
    pub palette_build_us: u64,
    /// Drawn actors playing an animation.
    pub actors_animated: usize,
    /// Actors posed by the last posing pass (animated ones beyond
    /// [`ANIMATION_DISTANCE`] are skipped), and the time it took
    /// (sampling, node transforms, palette upload), in microseconds.
    pub actors_posed: usize,
    pub pose_us: u64,
    /// Frames the scene's assets were looked over, what they use marked
    /// and what they lack asked for ([`Scene::update`]).
    pub residency_passes: u64,
}

/// The palette of one drawn actor: its skeleton, its rig when animated,
/// and the palette entries of its skinned shapes, in palette order.
struct PosedActor {
    key: String,
    /// Its draws in `actor_skinned` and `actor_static`.
    skinned: std::ops::Range<usize>,
    statics: std::ops::Range<usize>,
    /// Where it is drawn.
    transform: Mat4,
    skeleton: Arc<Skeleton>,
    rig: Option<Rig>,
    /// The behavior project of an animated actor, and the clips of it
    /// resident so far (by animation index).
    project: Option<Arc<RigProject>>,
    clips: HashMap<u32, Arc<AnimationContainer>>,
    bones: Vec<PaletteBone>,
    /// Where the actor stands (for the animation distance).
    position: Vec3,
    /// Its entries in the palette: `bones`, then `head_bones`.
    range: std::ops::Range<usize>,
    /// The palette entries of the shapes drawn with a severed head
    /// (posed by [`Scene::set_severed_head`]).
    head_bones: Vec<PaletteBone>,
    /// Dead: posed once, lying down (see [`crate::actor::dead_pose`]).
    dead: bool,
    /// Its nodes as last posed (node → actor transforms).
    pose: Vec<Mat4>,
}

/// Whether most of the pose `clips` blend to is in clips not resident
/// yet. Additive clips only lean on a pose, so they are not counted.
fn mostly_loading(
    clips: &[ClipSample],
    resident: impl Fn(u32) -> bool,
    additive: impl Fn(u32) -> bool,
) -> bool {
    let (mut here, mut total) = (0.0, 0.0);
    for c in clips.iter().filter(|c| !additive(c.animation)) {
        total += c.weight;
        if resident(c.animation) {
            here += c.weight;
        }
    }
    here < 0.5 * total
}

/// A severed head ([`Scene::set_severed_head`]).
#[derive(Debug, Clone)]
struct Severed {
    /// The actor's nodes when the head came off (node → actor), and the
    /// head's node.
    frozen: Vec<Mat4>,
    head: usize,
    /// Where the head is now (head node → world).
    world: Option<Mat4>,
}

/// A ragdoll's bones and the skeleton nodes they move.
#[derive(Debug, Clone, Default)]
struct RagdollBones {
    pose: BonePose,
    /// Node of each of `pose`'s bones, for the name list (by address)
    /// and skeleton (by address) it was worked out for.
    nodes: Vec<Option<usize>>,
    matched: Option<(usize, usize)>,
}

/// A model read and translated on a worker, with its pick triangles.
struct LoadedModel {
    model: Model,
    pick: Arc<PickMesh>,
}

/// Materials to rebind when a texture lands.
#[derive(Debug, Default)]
pub(crate) struct TextureWaiters(HashMap<String, Vec<MaterialId>>);

impl TextureWaiters {
    /// Makes `material` wait for `tex` unless the texture is already on the
    /// GPU (`resident`) or can never arrive. Queues the load when needed.
    /// A texture that finished loading but is still queued for upload
    /// (`Ready`) counts as arriving. Returns whether it now waits.
    pub(crate) fn wait_for<T: Send + Sync + 'static>(
        &mut self,
        cache: &mut AssetCache<T>,
        tex: &str,
        resident: bool,
        material: MaterialId,
    ) -> bool {
        if resident {
            return false;
        }
        match cache.request(tex) {
            AssetState::Pending | AssetState::Ready(_) => {
                let list = self.0.entry(tex.to_owned()).or_default();
                if !list.contains(&material) {
                    list.push(material);
                }
                true
            }
            // Failed, or consumed by an upload that failed: never arrives.
            _ => false,
        }
    }

    /// Materials waiting on `tex`, which just arrived.
    pub(crate) fn take(&mut self, tex: &str) -> Vec<MaterialId> {
        self.0.remove(tex).unwrap_or_default()
    }

    /// Drops a material that no longer exists.
    pub(crate) fn forget_material(&mut self, m: MaterialId) {
        for list in self.0.values_mut() {
            list.retain(|&x| x != m);
        }
    }
}

/// Textures the current shader binds for `m`.
fn bound_textures(m: &Material) -> Vec<String> {
    [
        m.textures.diffuse.as_deref(),
        m.textures.normal.as_deref(),
        m.mask_texture(),
        m.face_tint_texture(),
        m.face_detail_texture(),
        m.env_map().map(|(cube, _)| cube),
        m.env_map().and_then(|(_, mask)| mask),
        m.height_texture(),
    ]
    .into_iter()
    .flatten()
    .map(str::to_owned)
    .collect()
}

/// Parsed halves of `_0`/`_1` weight pairs, kept for the other half's load
/// so each file of a pair is parsed once when both are drawn. Bounded
/// (oldest first out): a pair whose other half is never asked for costs
/// a re-parse at worst.
#[derive(Default)]
struct WeightPairs(std::sync::Mutex<VecDeque<(String, Model)>>);

impl WeightPairs {
    const CAPACITY: usize = 8;

    fn take(&self, path: &str) -> Option<Model> {
        let mut q = self.0.lock().ok()?;
        let i = q.iter().position(|(k, _)| k == path)?;
        q.remove(i).map(|(_, m)| m)
    }

    fn put(&self, path: &str, model: Model) {
        if let Ok(mut q) = self.0.lock() {
            q.retain(|(k, _)| k != path);
            while q.len() >= Self::CAPACITY {
                q.pop_front();
            }
            q.push_back((path.to_owned(), model));
        }
    }
}

/// Parses the model at `path` and, when it is skinned and has a `_0`/`_1`
/// sibling, attaches the weight morph toward it (on the loading worker).
/// A missing or mismatched sibling leaves the model unmorphed.
fn load_weighted(
    pairs: &WeightPairs,
    path: &str,
    parse: impl Fn(&str) -> Result<Model, String>,
) -> Result<Model, String> {
    let mut model = match pairs.take(path) {
        Some(m) => m,
        None => parse(path)?,
    };
    if !model.is_skinned() {
        return Ok(model);
    }
    let Some((other, heavy)) = weight_sibling(path) else {
        return Ok(model);
    };
    let Some(sibling) = pairs.take(&other).or_else(|| parse(&other).ok()) else {
        return Ok(model);
    };
    pairs.put(path, model.clone());
    model.set_weight_sibling(&sibling, heavy);
    pairs.put(&other, sibling);
    Ok(model)
}

/// Parsed morph files shared by the model loaders (actors of one race
/// share them); past [`TriCache::MAX`] files the least recently used one
/// is dropped.
#[derive(Default, Clone)]
struct TriCache(Arc<std::sync::Mutex<TriFiles>>);

#[derive(Default)]
struct TriFiles {
    /// File → (parsed file, last use).
    files: HashMap<String, (Arc<sky_tri::Tri>, u64)>,
    clock: u64,
}

impl TriCache {
    const MAX: usize = 256;

    /// The parsed file at `path`; `None` when it is missing or invalid.
    fn get(&self, vfs: &Vfs, path: &str) -> Option<Arc<sky_tri::Tri>> {
        self.get_or_load(path, || {
            Some(Arc::new(sky_tri::Tri::parse(&vfs.read(path).ok()?).ok()?))
        })
    }

    /// Whether the file at `path` is cached.
    fn has(&self, path: &str) -> bool {
        self.0.lock().is_ok_and(|c| c.files.contains_key(path))
    }

    /// The cached file at `path`, else `load`'s (cached when `Some`).
    fn get_or_load(
        &self,
        path: &str,
        load: impl FnOnce() -> Option<Arc<sky_tri::Tri>>,
    ) -> Option<Arc<sky_tri::Tri>> {
        {
            let mut c = self.0.lock().ok()?;
            c.clock += 1;
            let now = c.clock;
            if let Some((t, used)) = c.files.get_mut(path) {
                *used = now;
                return Some(Arc::clone(t));
            }
        }
        // Parsed without the lock: other loaders keep going meanwhile.
        let tri = load()?;
        let mut c = self.0.lock().ok()?;
        if c.files.len() >= Self::MAX
            && let Some(oldest) = c
                .files
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
        {
            c.files.remove(&oldest);
        }
        c.clock += 1;
        let now = c.clock;
        c.files.insert(path.to_owned(), (Arc::clone(&tri), now));
        Some(tri)
    }
}

/// A head part NIF with its morphs applied (on the loading worker). A
/// missing or broken morph file is skipped: the part keeps those vertices.
fn load_morphed(
    vfs: &Vfs,
    tris: &TriCache,
    model: &str,
    morphs: &[crate::actor::PartMorph],
    opts: ModelOptions,
) -> std::result::Result<Model, String> {
    let bytes = vfs.read(model).map_err(|e| e.to_string())?;
    let files: Vec<_> = morphs
        .iter()
        .filter_map(|m| Some((tris.get(vfs, &m.tri)?, m.weights.as_slice())))
        .collect();
    let refs: Vec<_> = files.iter().map(|(t, w)| (t.as_ref(), *w)).collect();
    Model::from_nif_bytes_morphed(&bytes, opts, &refs).map_err(|e| e.to_string())
}

/// The rest sequences of behavior projects by their path (None: one that
/// does not load), for the loader threads: many models share a project.
#[derive(Default)]
struct Rests(std::sync::Mutex<RestsByPath>);

type RestsByPath = HashMap<String, Option<Arc<Vec<Vec<String>>>>>;

impl Rests {
    /// Gives a model with a behavior graph and sequences what the graph
    /// plays at rest ([`crate::effect_model::EffectGraph::set_rest`]).
    fn apply(&self, vfs: &Vfs, model: &mut Model) {
        let Some(effects) = model.effects.as_mut().and_then(Arc::get_mut) else {
            return;
        };
        let Some(file) = effects.behavior.as_deref() else {
            return;
        };
        if effects.sequences.is_empty() {
            return;
        }
        let path = sky_vfs::normalize_path(&format!("meshes/{file}"));
        let known = self.0.lock().ok().and_then(|m| m.get(&path).cloned());
        let stages = known.unwrap_or_else(|| {
            let read = |p: &str| vfs.read(p).ok().map(|d| d.to_vec());
            let stages = sky_hkx::graph::Project::load_shared(&path, &read)
                .map(|p| Arc::new(p.rest_sequences()))
                .ok();
            if let Ok(mut m) = self.0.lock() {
                m.insert(path, stages.clone());
            }
            stages
        });
        if let Some(stages) = stages {
            effects.set_rest(&stages);
        }
    }
}

/// What the scene's loader threads do with a model key, without a GPU:
/// reads the file through the VFS and builds the [`Model`]. A key is a
/// normalised model path, or one of the derived keys the scene draws
/// under: a morphed head part ([`crate::actor::parse_morph_key`]) or one
/// part of a jointed model ([`crate::model::parse_part_key`]). Skinned
/// models with a `_0`/`_1` sibling get their weight morph.
///
/// [`Scene`] loads every model through one; tools and tests use one to
/// check that a key loads exactly as the scene would load it.
pub struct ModelLoader {
    vfs: Arc<Vfs>,
    opts: ModelOptions,
    pairs: WeightPairs,
    tris: TriCache,
    rests: Rests,
}

impl ModelLoader {
    pub fn new(vfs: Arc<Vfs>, opts: ModelOptions) -> ModelLoader {
        ModelLoader {
            vfs,
            opts,
            pairs: WeightPairs::default(),
            tris: TriCache::default(),
            rests: Rests::default(),
        }
    }

    /// The model under `key`, or why it does not load (the message the
    /// scene logs and counts as a failure).
    pub fn load(&self, key: &str) -> std::result::Result<Model, String> {
        let mut model = self.read_model(key)?;
        self.rests.apply(&self.vfs, &mut model);
        Ok(model)
    }

    fn read_model(&self, key: &str) -> std::result::Result<Model, String> {
        let (v, opts) = (&self.vfs, self.opts);
        let parse = |p: &str| {
            let bytes = v.read(p).map_err(|e| e.to_string())?;
            Model::from_nif_bytes_with(&bytes, opts).map_err(|e| e.to_string())
        };
        if let Some(quad) = crate::decal::model_for_key(key) {
            // A generated decal or sprite quad.
            quad
        } else if let Some((base, morphs)) = crate::actor::parse_morph_key(key) {
            load_morphed(v, &self.tris, &base, &morphs, opts)
        } else if let (path, Some(tree)) = crate::model::split_harvested_key(key) {
            let bytes = v.read(path).map_err(|e| e.to_string())?;
            let opts = ModelOptions {
                harvested: Some(tree),
                ..opts
            };
            Model::from_nif_bytes_with(&bytes, opts).map_err(|e| e.to_string())
        } else if let Some((base, node, nodes)) = crate::model::parse_part_key(key) {
            // One part of a jointed model, drawn by its body's pose.
            let bytes = v.read(base).map_err(|e| e.to_string())?;
            Model::from_nif_bytes_part(&bytes, opts, node, &nodes).map_err(|e| e.to_string())
        } else {
            load_weighted(&self.pairs, key, parse)
        }
    }
}

/// A placed instance as the scene keeps it.
struct Placed {
    /// Model key.
    key: String,
    transform: Mat4,
    /// Emittance source ([`Instance::emittance`]).
    emittance: Option<u64>,
    /// The key of the variant drawn in place of the model (alternate
    /// textures).
    variant: Option<Arc<str>>,
    /// Water type ([`Instance::water`]).
    water: Option<u64>,
    /// A model played as an effect at the instance
    /// ([`crate::AlternateTextures::attach`]).
    attach: Option<Arc<str>>,
    /// Never reused in a scene: names the instance's effect
    /// ([`effects::placed_effect_id`]).
    uid: u64,
    /// A door told its state ([`Scene::set_door`]).
    door: Option<doors::Door>,
    /// Nodes its behavior graph moved ([`Scene::set_posed`]).
    posed: Option<NodePoses>,
    /// The sequences its graph's state plays and when they started
    /// ([`Scene::set_playing`]).
    playing: Option<(Arc<Playing>, f64)>,
}

/// Frames between two looks over what the scene's assets use and lack while
/// nothing says one is due ([`Scene::residency_due_now`]).
const RESIDENCY_TURN: u64 = 32;

/// A step of an update: its name, its time and how many things it took in.
pub type Lap = (&'static str, Duration, usize);

/// Placed instances plus the streaming state of their assets.
pub struct Scene {
    models: AssetCache<LoadedModel>,
    textures: AssetCache<TextureUpload>,
    /// The renderer cannot sample BC formats: the texture loaders decode
    /// them to RGBA8 (set from the renderer each [`update`](Self::update)).
    decode_bc: Arc<std::sync::atomic::AtomicBool>,
    /// Placed instances.
    instances: Vec<Placed>,
    /// Variants the instances draw (by variant key): their model and
    /// textures. Built once the model is resident.
    instance_variants: HashMap<Arc<str>, (String, Arc<AlternateTextures>)>,
    /// A model arrived or an instance with alternate textures came: the
    /// missing instance variants may be built.
    variants_dirty: bool,
    /// Emittance colour of each source ([`Scene::set_emittance`]).
    emittance: HashMap<u64, [f32; 3]>,
    /// Instances a simulation moves every frame, by caller-chosen id.
    moving: HashMap<u64, (String, Mat4)>,
    /// The sequence and the seconds into it some of them are held at.
    moving_sequences: HashMap<u64, (&'static str, f32)>,
    /// Those drawn close up ([`Scene::set_moving_close_up`]).
    moving_close_up: HashMap<u64, CloseUp>,
    /// The item menus' chosen item ([`Scene::set_item_view`]).
    item: Option<item::ItemShown>,
    /// The box and marker of each resident model, for the item view.
    item_poses: HashMap<String, item::ItemPose>,
    resident: HashMap<String, Vec<ResidentShape>>,
    /// Textured variants of resident actor parts, by
    /// [`crate::actor::ActorPart::variant_key`].
    variants: HashMap<String, Variant>,
    model_bounds: HashMap<String, Aabb>,
    waiters: TextureWaiters,
    /// Texture → resident materials that bind it. An arriving texture
    /// refreshes them all.
    users: HashMap<String, Vec<MaterialId>>,
    ready_models: VecDeque<String>,
    /// Head models asked for before their actor is added: their vertices
    /// are kept, as an actor's head's are.
    awaited_heads: HashSet<String>,
    ready_textures: VecDeque<String>,
    /// The time an update may spend taking models and textures in
    /// ([`Scene::set_take_time`]).
    take_time: Option<Duration>,
    /// What each step of the last update took, while asked for
    /// ([`Scene::set_timed`]).
    laps: Option<Vec<Lap>>,
    lru: Lru<Res>,
    budget: u64,
    /// Something changed since the assets were last looked over that may
    /// leave one drawn and not asked for.
    residency_due: bool,
    frame: u64,
    stats: StreamStats,
    failures: Vec<(String, String)>,
    terrain: terrain::TerrainState,
    water: water::WaterState,
    lod: lod::LodState,
    grass: grass::GrassState,
    picks: HashMap<String, Arc<PickMesh>>,
    prefetch_models: HashSet<String>,
    prefetch_textures: HashSet<String>,
    /// Everything drawn was resident at the last update: prefetch loads
    /// may be queued.
    prefetch_open: bool,
    /// Placed actors: key, transform, recipe (paths normalised).
    actors: Vec<(String, Mat4, Arc<ActorRecipe>)>,
    skeletons: AssetCache<Skeleton>,
    /// Havok skeletons and animations of the actors.
    hkx: AssetCache<AnimationContainer>,
    /// Behavior projects of the actors.
    projects: AssetCache<RigProject>,
    /// Rigs and idles asked for (normalised): their arrival rebuilds the
    /// actors. Other clips are picked up when posing.
    rig_files: HashSet<String>,
    /// Stand-in for missing and unused blend layers.
    empty_clip: Arc<AnimationContainer>,
    /// Draws of the actors, rebuilt when an actor or one of its assets
    /// changes (see [`crate::actor`]).
    actor_skinned: Vec<SkinnedItem>,
    actor_static: Vec<DrawItem>,
    actors_dirty: bool,
    /// Skeleton and project paths of removed actors, forgotten at the next
    /// update unless an actor uses them again.
    unused_rigs: Vec<String>,
    /// Palettes of the drawn actors, in palette order.
    posed: Vec<PosedActor>,
    palette: Vec<Mat4>,
    /// Animation clock (seconds) and the time the palette was posed at.
    anim_time: f64,
    posed_at: Option<f64>,
    /// Time spent posing since it was last asked ([`Scene::take_pose_time`]).
    pose_time: std::time::Duration,
    scratch: PoseScratch,
    world: Vec<Mat4>,
    pose_buf: Vec<Mat4>,
    /// Scratch: a ragdoll's bone per skeleton node, a severed head's
    /// node transforms.
    ragdoll_nodes: Vec<Option<Mat4>>,
    head_world: Vec<Mat4>,
    /// Camera position for the animation distance.
    anim_eye: Option<Vec3>,
    /// Ragdolled actors' bones ([`Scene::set_ragdoll`]).
    ragdolls: HashMap<String, RagdollBones>,
    /// Severed heads by actor key ([`Scene::set_severed_head`]).
    severed: HashMap<String, Severed>,
    /// Actors whose ragdoll or severed head moved since the last
    /// posing: only they are posed again for it.
    pose_dirty: HashSet<String>,
    /// Actors the AI drives: transform and clips, by key
    /// ([`Scene::set_actor_motion`]).
    motion: HashMap<String, (Mat4, Option<ClipMix>)>,
    /// Key → index in `posed`.
    posed_index: HashMap<String, usize>,
    /// Model-space centre of each `actor_skinned` item, and local
    /// transform and centre of each `actor_static` item.
    skinned_local: Vec<Vec3>,
    /// Each `actor_skinned` item's bone boxes, and its box as last posed
    /// (in the actor's frame; `None`: always drawn).
    skinned_boxes: Vec<Option<Arc<[Option<Aabb>]>>>,
    skinned_bounds: Vec<Option<Aabb>>,
    /// The shape of each `actor_skinned` item a blow can land on.
    skinned_body: Vec<Option<body::SkinnedBody>>,
    /// Blood on bodies by id ([`Scene::add_body_blood`]).
    body_blood: std::collections::BTreeMap<u64, body::BodyDecal>,
    static_local: Vec<StaticLocal>,
    /// A driven actor moved or changed clips since the last posing.
    motion_dirty: bool,
    /// Actors (by key) whose weapon is in hand.
    /// Actors holding a weapon, and which ([`crate::WeaponAttach::slot`]).
    weapons_drawn: HashMap<String, u8>,
    /// What idles have actors hold ([`Scene::set_held_objects`]): the
    /// models of each actor key that holds any.
    held: HashMap<String, Vec<String>>,
    /// Moving faces by actor key ([`Scene::set_actor_face`]), the files
    /// they read, and the forked meshes of faces dropped since the last
    /// update.
    faces: HashMap<String, face::Face>,
    face_tris: TriCache,
    face_vfs: Arc<Vfs>,
    dead_forks: Vec<MeshId>,
    /// Actors drawn see-through ([`Scene::set_actor_alphas`]).
    alphas: alpha::Alphas,
    /// Heads turned ([`Scene::set_actor_look`]).
    looks: HashMap<String, HeadLook>,
    /// The view model's draws in `actor_skinned` and `actor_static`
    /// ([`ActorRecipe::view_model`]).
    view_model: Option<(std::ops::Range<usize>, std::ops::Range<usize>)>,
    /// Effects and membranes ([`Scene::set_effect`],
    /// [`Scene::set_membrane`]), and effects removed whose materials are
    /// still to be dropped.
    fx: effects::EffectState,
    fx_garbage: Vec<effects::EffectInst>,
    /// The moving parts of the resident models that have any.
    effect_graphs: HashMap<String, Option<Arc<crate::effect_model::EffectGraph>>>,
    /// Effect shapes of placed references and actors are drawn
    /// ([`ModelOptions::draw_effects`]).
    draw_effects: bool,
    /// The models of the addon nodes (`ADDN` records by node index).
    addon_models: HashMap<i32, String>,
}

impl Scene {
    /// Starts `threads` loader threads per asset kind reading from `vfs`.
    pub fn new(vfs: Arc<Vfs>, threads: usize) -> Scene {
        Scene::with_options(vfs, threads, ModelOptions::default())
    }

    /// [`new`](Self::new) with explicit model options (e.g. the
    /// `draw_effects` debug switch).
    pub fn with_options(vfs: Arc<Vfs>, threads: usize, opts: ModelOptions) -> Scene {
        let loader = ModelLoader::new(Arc::clone(&vfs), opts);
        let draw_effects = opts.draw_effects;
        let models = AssetCache::new(threads, move |path: &str| {
            let model = loader.load(path)?;
            let pick = Arc::new(PickMesh::from_model(&model, draw_effects));
            Ok(LoadedModel { model, pick })
        });
        let s = Arc::clone(&vfs);
        let skeletons = AssetCache::new(1, move |path: &str| {
            let bytes = s.read(path).map_err(|e| e.to_string())?;
            Skeleton::from_nif_bytes(&bytes).map_err(|e| e.to_string())
        });
        let h = Arc::clone(&vfs);
        let hkx = AssetCache::new(1, move |path: &str| {
            let bytes = h.read(path).map_err(|e| e.to_string())?;
            AnimationContainer::parse(&bytes).map_err(|e| e.to_string())
        });
        let b = Arc::clone(&vfs);
        let projects = AssetCache::new(1, move |path: &str| {
            let read = |p: &str| b.read(p).ok().map(|d| d.to_vec());
            RigProject::load(path, &read)
        });
        let grass = grass::GrassState::new(Arc::clone(&vfs));
        let face_vfs = Arc::clone(&vfs);
        let decode_bc = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let decode = Arc::clone(&decode_bc);
        let textures = AssetCache::new(threads, move |path: &str| {
            if let Some(layers) = crate::face_tint::parse(path) {
                let read = |p: &str| vfs.read(p).ok().map(|d| d.to_vec());
                return crate::face_tint::upload(&layers, read).map_err(|e| e.to_string());
            }
            let bytes = vfs.read(path).map_err(|e| e.to_string())?;
            let dds = Dds::parse(&bytes).map_err(|e| e.to_string())?;
            let up = TextureUpload::from_dds(&dds).map_err(|e| e.to_string())?;
            if decode.load(std::sync::atomic::Ordering::Relaxed) {
                up.decompressed().map_err(|e| e.to_string())
            } else {
                Ok(up)
            }
        });
        Scene {
            models,
            textures,
            decode_bc,
            instances: Vec::new(),
            instance_variants: HashMap::new(),
            variants_dirty: false,
            emittance: HashMap::new(),
            moving: HashMap::new(),
            moving_sequences: HashMap::new(),
            moving_close_up: HashMap::new(),
            item: None,
            item_poses: HashMap::new(),
            resident: HashMap::new(),
            variants: HashMap::new(),
            model_bounds: HashMap::new(),
            waiters: TextureWaiters::default(),
            users: HashMap::new(),
            ready_models: VecDeque::new(),
            awaited_heads: HashSet::new(),
            ready_textures: VecDeque::new(),
            laps: None,
            take_time: None,
            lru: Lru::default(),
            budget: DEFAULT_GPU_BUDGET,
            frame: 0,
            residency_due: true,
            stats: StreamStats::default(),
            failures: Vec::new(),
            terrain: terrain::TerrainState::default(),
            water: water::WaterState::default(),
            lod: lod::LodState::default(),
            grass,
            picks: HashMap::new(),
            prefetch_models: HashSet::new(),
            prefetch_textures: HashSet::new(),
            prefetch_open: false,
            actors: Vec::new(),
            skeletons,
            hkx,
            projects,
            rig_files: HashSet::new(),
            empty_clip: Arc::default(),
            actor_skinned: Vec::new(),
            actor_static: Vec::new(),
            alphas: Default::default(),
            actors_dirty: false,
            unused_rigs: Vec::new(),
            posed: Vec::new(),
            palette: Vec::new(),
            anim_time: 0.0,
            posed_at: None,
            pose_time: Default::default(),
            scratch: PoseScratch::default(),
            world: Vec::new(),
            pose_buf: Vec::new(),
            ragdoll_nodes: Vec::new(),
            head_world: Vec::new(),
            anim_eye: None,
            ragdolls: HashMap::new(),
            severed: HashMap::new(),
            pose_dirty: HashSet::new(),
            motion: HashMap::new(),
            posed_index: HashMap::new(),
            skinned_local: Vec::new(),
            skinned_boxes: Vec::new(),
            skinned_bounds: Vec::new(),
            skinned_body: Vec::new(),
            body_blood: Default::default(),
            static_local: Vec::new(),
            motion_dirty: false,
            weapons_drawn: HashMap::new(),
            held: HashMap::new(),
            faces: HashMap::new(),
            face_tris: TriCache::default(),
            face_vfs,
            dead_forks: Vec::new(),
            looks: HashMap::new(),
            view_model: None,
            fx: Default::default(),
            fx_garbage: Vec::new(),
            effect_graphs: HashMap::new(),
            draw_effects: opts.draw_effects,
            addon_models: HashMap::new(),
        }
    }

    /// Models and textures to load and keep resident although nothing
    /// draws them yet; replaces the previous set (what leaves it becomes
    /// evictable again). See the module docs.
    pub fn set_prefetch(
        &mut self,
        models: impl IntoIterator<Item = String>,
        textures: impl IntoIterator<Item = String>,
    ) {
        self.prefetch_models = models.into_iter().map(|m| normalize_path(&m)).collect();
        self.prefetch_textures = textures.into_iter().map(|t| normalize_path(&t)).collect();
        self.residency_due = true;
        // Loads are queued by `update` once the drawn set is resident.
        // Until it recounts, assume every texture and every model not
        // resident is still coming: a stale 0 would let a swap draw an
        // incomplete destination.
        self.stats.prefetch_pending = self
            .prefetch_models
            .iter()
            .filter(|m| !self.resident.contains_key(*m))
            .count()
            + self.prefetch_textures.len();
    }

    /// Whether `model`'s triangles are known (it is resident).
    pub fn has_pick_mesh(&self, model: &str) -> bool {
        self.picks.contains_key(&normalize_path(model))
    }

    /// Where the ray `origin + t * dir` first crosses a triangle of
    /// `model` placed at `xf` (`t` in units of `dir`); `None` when it
    /// misses or the model is not resident.
    pub fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.picks
            .get(&normalize_path(model))?
            .ray_placed(xf, origin, dir)
    }

    /// [`PickMesh::ray_hidden`] of `model`.
    pub fn hidden_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.picks
            .get(&normalize_path(model))?
            .ray_hidden(xf, origin, dir)
    }

    /// [`Scene::ray_hit`], with the normal of the triangle met, turned
    /// toward the ray's origin: for what is to stay on the surface, so
    /// `None` on a model that swings open (a door).
    pub fn surface_hit(
        &self,
        model: &str,
        xf: &Mat4,
        origin: Vec3,
        dir: Vec3,
    ) -> Option<(f32, Vec3)> {
        let key = normalize_path(model);
        if self.swings(&key) {
            return None;
        }
        self.picks.get(&key)?.hit_placed(xf, origin, dir)
    }

    /// GPU bytes (meshes + textures) to keep resident before evicting
    /// assets the current instances do not use.
    pub fn set_gpu_budget(&mut self, bytes: u64) {
        self.budget = bytes;
    }

    /// Whether every model of `recipe` is resident (or failed to load),
    /// and its painted face map made;
    /// requests those that are not, so that the actor it replaces can stay
    /// until this one can be drawn whole.
    pub fn actor_ready(&mut self, recipe: &ActorRecipe) -> bool {
        let recipe = recipe.normalized();
        self.awaited_heads.clear();
        let mut ready = true;
        for (_, t) in recipe.parts.iter().flat_map(|p| &p.textures) {
            if crate::face_tint::parse(t).is_some() {
                let state = self.textures.request(t);
                ready &= !matches!(state, AssetState::Pending | AssetState::Ready(_));
            }
        }
        for p in &recipe.parts {
            if self.resident.contains_key(&p.model) {
                continue;
            }
            self.models.request(&p.model);
            if !matches!(self.models.get(&p.model), AssetState::Failed(_)) {
                ready = false;
                if p.head {
                    self.awaited_heads.insert(p.model.clone());
                }
            }
        }
        ready
    }

    /// Whether `model` is neither resident nor failed yet; asks for it
    /// when nothing has.
    pub fn model_coming(&mut self, model: &str) -> bool {
        let key = normalize_path(model);
        !self.resident.contains_key(&key)
            && matches!(
                self.models.request(&key),
                AssetState::Pending | AssetState::Ready(_)
            )
    }

    /// Places instances and queues their models.
    pub fn add_instances(&mut self, instances: impl IntoIterator<Item = Instance>) {
        self.residency_due = true;
        for inst in instances {
            let key = normalize_path(&inst.model);
            if let Some(recipe) = inst.actor {
                let recipe = Arc::new(recipe.normalized());
                self.skeletons.request(&recipe.skeleton);
                if let Some(a) = &recipe.animation {
                    self.projects.request(&a.project);
                }
                for p in &recipe.parts {
                    self.models.request(&p.model);
                }
                self.actors.push((key, inst.transform, recipe));
                self.actors_dirty = true;
                self.fx.placed.actors_dirty = true;
                continue;
            }
            self.models.request(&key);
            let attach = inst
                .alternate
                .as_ref()
                .and_then(|a| a.attach.as_deref())
                .map(|m| Arc::<str>::from(normalize_path(m)));
            if let Some(m) = &attach {
                self.models.request(m);
            }
            let variant = inst.alternate.filter(|a| !a.sets.is_empty()).map(|a| {
                let v: Arc<str> = Arc::from(a.variant_key(&key));
                self.instance_variants
                    .entry(Arc::clone(&v))
                    .or_insert_with(|| (key.clone(), a));
                self.variants_dirty = true;
                v
            });
            if let Some(w) = inst.water {
                self.water_type_used(w);
            }
            let uid = self.fx.placed.next_uid();
            self.instances.push(Placed {
                key,
                transform: inst.transform,
                emittance: inst.emittance,
                variant,
                water: inst.water,
                attach,
                uid,
                door: None,
                posed: None,
                playing: None,
            });
            self.fx.placed.dirty = true;
        }
    }

    /// The emittance sources of the placed instances, each once.
    pub fn emittance_sources(&self) -> Vec<u64> {
        let mut out: Vec<u64> = Vec::new();
        for Placed { emittance: e, .. } in &self.instances {
            if let Some(e) = e
                && !out.contains(e)
            {
                out.push(*e);
            }
        }
        out
    }

    /// Sets the colour of emittance source `source` (see
    /// [`Instance::emittance`]), gamma encoded as the records store it;
    /// `None` forgets it (its instances' shapes keep the NIF's colour).
    /// Cheap: call it every frame as the time of day moves.
    pub fn set_emittance(&mut self, source: u64, color: Option<[f32; 3]>) {
        match color {
            Some(c) => self.emittance.insert(source, c),
            None => self.emittance.remove(&source),
        };
    }

    /// Draws the actor `key` with `recipe` from now on where it is: it
    /// is not taken out, so what it lies as (its ragdoll's bones) stays.
    /// Nothing for an actor not placed.
    pub fn set_actor_recipe(&mut self, key: &str, recipe: &ActorRecipe) {
        let key = normalize_path(key);
        let Some(actor) = self.actors.iter_mut().find(|a| a.0 == key) else {
            return;
        };
        let recipe = Arc::new(recipe.normalized());
        self.skeletons.request(&recipe.skeleton);
        if let Some(a) = &recipe.animation {
            self.projects.request(&a.project);
        }
        for p in &recipe.parts {
            self.models.request(&p.model);
        }
        actor.2 = recipe;
        self.residency_due = true;
        // Its face is forked again from the new parts.
        if let Some(face) = self.faces.get_mut(&key) {
            self.dead_forks.extend(face.forget_forks());
        }
        self.actors_dirty = true;
        self.fx.placed.actors_dirty = true;
    }

    /// Keeps only the instances `keep` accepts (e.g. when cells unload);
    /// actors are matched by their key. Their assets stay resident until
    /// the budget needs the room.
    pub fn retain_instances(&mut self, mut keep: impl FnMut(&str, &Mat4) -> bool) {
        let before = self.instances.len();
        self.instances.retain(|p| keep(&p.key, &p.transform));
        // Their effects go with them at the next update.
        self.fx.placed.dirty |= self.instances.len() != before;
        if !self.instance_variants.is_empty() {
            let used: HashSet<&str> = self
                .instances
                .iter()
                .filter_map(|p| p.variant.as_deref())
                .chain(self.item.iter().filter_map(|s| s.variant.as_deref()))
                .collect();
            self.instance_variants
                .retain(|k, _| used.contains(k.as_ref()));
        }
        let mut gone = Vec::new();
        self.actors.retain(|(k, m, recipe)| {
            let kept = keep(k, m);
            if !kept {
                gone.push(Arc::clone(recipe));
            }
            kept
        });
        if !gone.is_empty() {
            self.actors_dirty = true;
            self.fx.placed.actors_dirty = true;
            let live: HashSet<&str> = self.actors.iter().map(|(k, _, _)| k.as_str()).collect();
            self.motion.retain(|k, _| live.contains(k.as_str()));
            self.weapons_drawn.retain(|k, _| live.contains(k.as_str()));
            // Their skeletons and behavior projects are dropped at the next
            // update if no actor uses them by then (a death is a remove and
            // an add in one frame: the rig stays).
            for r in &gone {
                self.unused_rigs.push(r.skeleton.clone());
                if let Some(a) = &r.animation {
                    self.unused_rigs.push(a.project.clone());
                }
            }
        }
    }

    /// Forgets the skeletons and behavior projects of removed actors that
    /// no actor uses (they reload if one comes back).
    fn forget_unused_rigs(&mut self) {
        if self.unused_rigs.is_empty() {
            return;
        }
        let mut used: HashSet<&str> = HashSet::new();
        for (_, _, r) in &self.actors {
            used.insert(r.skeleton.as_str());
            if let Some(a) = &r.animation {
                used.insert(a.project.as_str());
            }
        }
        for path in std::mem::take(&mut self.unused_rigs) {
            if !used.contains(path.as_str()) {
                self.skeletons.forget(&path);
                self.projects.forget(&path);
            }
        }
    }

    /// Moves the actor `key` to `transform` and, with `pose`, poses it
    /// from the clips of its behavior project that `pose` names (see
    /// [`crate::anim`]; they load on first use) instead of
    /// its plain idle. Costs a few writes per draw of the actor; the
    /// palette is re-posed by the next [`Scene::update`].
    pub fn set_actor_motion(&mut self, key: &str, transform: Mat4, pose: Option<ClipMix>) {
        let key = normalize_path(key);
        if let Some(&i) = self.posed_index.get(&key)
            && let Some(a) = self.posed.get_mut(i)
        {
            a.position = transform.w_axis.truncate();
            for k in a.skinned.clone() {
                if let (Some(item), Some(c)) =
                    (self.actor_skinned.get_mut(k), self.skinned_local.get(k))
                {
                    item.transform = transform;
                    item.center = transform.transform_point3(*c);
                }
            }
            a.transform = transform;
            for k in a.statics.clone() {
                if let (Some(item), Some(l)) =
                    (self.actor_static.get_mut(k), self.static_local.get(k))
                {
                    l.place(item, transform);
                }
            }
        }
        let was = self.arrow_nocked(&key);
        match self.motion.get_mut(&key) {
            Some(m) => *m = (transform, pose),
            None => drop(self.motion.insert(key.clone(), (transform, pose))),
        }
        self.motion_dirty = true;
        if self.arrow_nocked(&key) != was {
            self.rehang(&key);
        }
    }

    /// Whether the actor `key` has an arrow on its bow: its pose says so
    /// and it does not lie limp.
    fn arrow_nocked(&self, key: &str) -> bool {
        let pose = self.motion.get(key).and_then(|m| m.1);
        pose.is_some_and(|p| p.nocked()) && !self.ragdolls.contains_key(key)
    }

    /// Moves the weapons and the arrow of the actor `key` to the nodes
    /// they belong on now.
    fn rehang(&mut self, key: &str) {
        let held = self.weapons_drawn.get(key).copied();
        let nocked = self.arrow_nocked(key);
        let Some(a) = self.posed_index.get(key).and_then(|&i| self.posed.get(i)) else {
            return;
        };
        for k in a.statics.clone() {
            if let (Some(item), Some(l)) =
                (self.actor_static.get_mut(k), self.static_local.get_mut(k))
                && let Some(w) = l.weapon
            {
                let to = w[l.hand(held, nocked)];
                if (l.node, l.node_xf) != to {
                    (l.node, l.node_xf) = to;
                    l.place(item, a.transform);
                }
            }
        }
    }

    /// The skeleton node each unskinned draw of the actor `key` hangs
    /// from (a weapon, a shield, the quiver), in the order of its parts;
    /// `None` for one not shown.
    pub fn actor_hung(&self, key: &str) -> Vec<Option<String>> {
        let key = normalize_path(key);
        let Some(a) = self.posed_index.get(&key).and_then(|&i| self.posed.get(i)) else {
            return Vec::new();
        };
        a.statics
            .clone()
            .filter_map(|k| self.static_local.get(k))
            .map(|l| Some(a.skeleton.nodes.get(l.node?)?.name.clone()))
            .collect()
    }

    /// Puts the weapon `hand` of the actor `key` (its
    /// [`crate::WeaponAttach::slot`]: 0 melee, 1 ranged) in its hand and
    /// its other weapons in their sheaths; None sheathes them all. The
    /// scabbard stays. Costs a write per weapon draw; the next posing
    /// places it on the animated node.
    pub fn set_actor_weapon_drawn(&mut self, key: &str, hand: Option<u8>) {
        let key = normalize_path(key);
        let old = match hand {
            Some(h) => self.weapons_drawn.insert(key.clone(), h),
            None => self.weapons_drawn.remove(&key),
        };
        if old == hand {
            return;
        }
        self.rehang(&key);
        self.motion_dirty = true;
    }

    /// Draws in the hands of each actor of `held` (its key, the models)
    /// what its idle has it hold, each on the node its model names
    /// ([`crate::Model::hangs_from`]), and nothing on any other actor.
    /// Call with every holder each time: the models load on the workers,
    /// and only a change rebuilds the actors.
    pub fn set_held_objects(&mut self, held: &[(&str, Vec<String>)]) {
        let same = held.len() == self.held.len()
            && held
                .iter()
                .all(|(k, m)| self.held.get(*k).is_some_and(|h| h == m));
        if same {
            return;
        }
        self.held = held
            .iter()
            .map(|(k, m)| (normalize_path(k), m.clone()))
            .collect();
        for model in self.held.values().flatten() {
            self.models.request(model);
        }
        self.residency_due = true;
        self.actors_dirty = true;
        self.fx.placed.actors_dirty = true;
    }

    /// The models the actor `key` holds, as last told.
    pub fn held_objects(&self, key: &str) -> &[String] {
        self.held
            .get(&normalize_path(key))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether an actor is drawn under `key` (added and not removed).
    pub fn has_actor(&self, key: &str) -> bool {
        let key = normalize_path(key);
        self.actors.iter().any(|(k, _, _)| *k == key)
    }

    /// The weapon the actor `key` holds drawn, if any.
    pub fn actor_weapon_drawn(&self, key: &str) -> Option<u8> {
        self.weapons_drawn.get(&normalize_path(key)).copied()
    }

    /// Skinned draws of the actors (see [`crate::actor`]).
    pub fn skinned_items(&self) -> &[SkinnedItem] {
        &self.actor_skinned
    }

    /// Everything to draw this frame for a camera at `eye`: the instanced
    /// batches of [`Scene::draw_items`] plus the skinned actor draws.
    pub fn frame_plan(&self, eye: Vec3) -> FramePlan {
        self.plan(eye, None)
    }

    /// [`Scene::frame_plan`] without what `camera` cannot see: placed,
    /// moving and hung shapes and actors whose boxes are outside its view
    /// ([`crate::Frustum`]). The picture is the same. The view model, the
    /// close up, the item view, effects and particles are kept whole.
    pub fn frame_plan_seen(&self, camera: &crate::FlyCamera, aspect: f32) -> FramePlan {
        let view = Frustum::of(camera.view_projection(aspect));
        self.plan(camera.position, Some(&view))
    }

    fn plan(&self, eye: Vec3, view: Option<&Frustum>) -> FramePlan {
        let mut plan = plan_frame(&self.items(view), eye);
        let membranes = self.membrane_items();
        // The world's skinned shapes in view; a membrane lies over one.
        let seen = |i: &usize| self.skinned_seen(*i, view);
        let world = |r: std::ops::Range<usize>| r.filter(seen).map(|i| &self.actor_skinned[i]);
        match &self.view_model {
            Some((skinned, statics)) => {
                let s = &self.actor_skinned;
                plan.add_skinned(
                    world(0..skinned.start)
                        .chain(world(skinned.end..s.len()))
                        .chain(&membranes),
                    eye,
                );
                let held = &self.actor_static[statics.clone()];
                if self.fx.vm_draws.is_empty() {
                    plan.add_view_model(held, &s[skinned.clone()], eye);
                } else {
                    let mut held = held.to_vec();
                    held.extend_from_slice(&self.fx.vm_draws);
                    plan.add_view_model(&held, &s[skinned.clone()], eye);
                }
            }
            None => {
                let all = world(0..self.actor_skinned.len());
                plan.add_skinned(all.chain(&membranes), eye);
            }
        }
        if let Some(view) = self.moving_close_up.values().next() {
            let close = self.placed_items(self.draw_effects, true, None);
            plan.add_close_up(*view, &close, eye);
        }
        self.plan_item(&mut plan);
        plan.blood = self.blood_draws();
        plan.particles = self.fx.particles.clone();
        if self.view_model.is_none() && !plan.particles.view_model_draws.is_empty() {
            // No view model to draw them in.
            let late = std::mem::take(&mut plan.particles.view_model_draws);
            plan.particles.draws.extend(late);
            plan.particles.sort(eye);
        }
        plan
    }

    /// Adds the sun's shadow maps for `camera` to its frame's plan. Each is
    /// given what its own volume holds, so that what stands behind the eye
    /// still throws its shadow into view. Effects, particles, the view
    /// model and what is held close up throw none.
    pub fn add_sun_shadows(
        &self,
        plan: &mut FramePlan,
        shadows: &crate::SunShadows,
        camera: &crate::FlyCamera,
        aspect: f32,
    ) {
        plan.shadows.settings = shadows.settings;
        let held = self.view_model.as_ref().map(|(skinned, _)| skinned.clone());
        let mut nearer = None;
        for cascade in shadows.cascades(camera, aspect) {
            let volume = cascade.casters(nearer.as_ref());
            nearer = Some(cascade);
            let mut items = self.placed_items(false, false, Some(&volume));
            self.hung_items(Some(&volume), &mut items);
            let skinned = (0..self.actor_skinned.len())
                .filter(|i| held.as_ref().is_none_or(|h| !h.contains(i)))
                .filter(|i| self.skinned_seen(*i, Some(&volume)))
                .map(|i| &self.actor_skinned[i]);
            plan.add_shadow_map(cascade, &items, skinned);
        }
    }

    /// Whether `view`, when there is one, may see the skinned shape `i`.
    fn skinned_seen(&self, i: usize, view: Option<&Frustum>) -> bool {
        let bounds = self.skinned_bounds.get(i).copied().flatten();
        view.zip(bounds)
            .is_none_or(|(v, b)| v.sees(&b, &self.actor_skinned[i].transform))
    }

    /// Sets the animation clock (seconds; the caller advances it with the
    /// frame time). Animated actors are posed for it by the next
    /// [`Scene::update`].
    pub fn set_animation_time(&mut self, seconds: f64) {
        self.anim_time = seconds;
    }

    /// The behavior project of an actor, once loaded.
    fn project(&self, recipe: &ActorRecipe) -> Option<Arc<RigProject>> {
        let a = recipe.animation.as_ref()?;
        self.projects.get(&a.project).ready().cloned()
    }

    /// The rig of an actor whose project, rig and idle are resident.
    fn rig(&self, key: &str, project: Option<&RigProject>, skel: &Skeleton) -> Option<Rig> {
        let p = project?;
        let skeleton = self.hkx.get(&p.project.rig_path()).ready().cloned()?;
        let idle = self.hkx.get(&p.idle_path()?).ready().cloned()?;
        Rig::new(skel, skeleton, idle, key)
    }

    /// Havok files that finished loading: a rig or idle rebuilds the
    /// actors; any other clip re-poses the actors that wait for it.
    fn hkx_arrived(&mut self, paths: &[String]) {
        if paths.iter().any(|p| self.rig_files.contains(p)) {
            self.actors_dirty = true;
        }
        if !paths.is_empty() {
            self.motion_dirty = true;
        }
    }

    /// Asks for the rig and idle of every actor whose project is loaded.
    fn request_rigs(&mut self) {
        let mut want = Vec::new();
        for (_, _, recipe) in &self.actors {
            if let Some(p) = self.project(recipe) {
                want.push(p.project.rig_path());
                want.extend(p.idle_path());
            }
        }
        for path in want {
            let path = normalize_path(&path);
            if self.rig_files.insert(path.clone()) {
                self.hkx.request(&path);
            }
        }
    }

    /// Rebuilds the actors' draws and palette layout from what is
    /// resident (the palette itself is written by [`Scene::pose_actors`]).
    fn rebuild_actors(&mut self) {
        let t0 = Instant::now();
        self.request_rigs();
        self.alphas.spans.clear();
        self.alphas.rebuilt = true;
        let mut base = 0u32;
        let mut skinned = Vec::new();
        let mut statics = Vec::new();
        let mut posed = Vec::new();
        let mut drawn = 0;
        let mut skinned_local = Vec::new();
        let mut skinned_boxes = Vec::new();
        let mut skinned_body = Vec::new();
        let mut static_local = Vec::new();
        let mut view_model = None;
        for (key, xf, recipe) in &self.actors {
            let xf = &self.motion.get(key).map_or(*xf, |m| m.0);
            let lying = *xf * crate::actor::dead_pose();
            let xf = if recipe.dead { &lying } else { xf };
            let (skinned_start, statics_start) = (skinned.len(), statics.len());
            let Some(skel) = self.skeletons.get(&recipe.skeleton).ready().cloned() else {
                continue;
            };
            let mut bones = Vec::new();
            let mut head_bones: Vec<PaletteBone> = Vec::new();
            let mut head_items: Vec<(usize, u32)> = Vec::new();
            let mut any = false;
            let tint = ActorTint::new(recipe.skin_tone, recipe.hair_color);
            // Held things are parts that hang from a node, as a shield
            // does; a body that lies holds nothing.
            let limp = recipe.dead || self.ragdolls.contains_key(key);
            let held: Vec<crate::ActorPart> = (self.held.get(key).into_iter().flatten())
                .filter(|_| !limp)
                .map(|model| crate::ActorPart {
                    model: model.clone(),
                    ..Default::default()
                })
                .collect();
            for (part_index, part) in recipe.parts.iter().chain(&held).enumerate() {
                let shapes = match &part.variant {
                    Some(k) => self.variants.get(k).map(|v| &v.shapes),
                    None => self.resident.get(&part.model),
                };
                let Some(shapes) = shapes else {
                    continue;
                };
                any = true;
                for (shape_index, s) in shapes.iter().enumerate() {
                    if s.effect && !self.draw_effects {
                        continue;
                    }
                    let center = xf.transform_point3(s.center);
                    // A weapon is hung whole from its node: a bow's own
                    // bones (its string and limbs) are not the actor's, so
                    // it is drawn at rest, unskinned.
                    let skin =
                        (s.skin.as_ref()).filter(|_| part.attach.is_none() && part.ammo.is_none());
                    let Some(skin) = skin else {
                        // Hung from its skeleton node, at rest until posed;
                        // a weapon from its sheath or hand node.
                        // A weapon shown only in the hand collapses to a
                        // point sheathed.
                        let sheath = |a: &crate::WeaponAttach| {
                            if a.hidden_sheathed() {
                                (None, Mat4::ZERO)
                            } else {
                                rest_node(Some(&a.sheathed), &skel)
                            }
                        };
                        // Ammunition on a skeleton without its node is
                        // not drawn.
                        let ammo_on = |name| match rest_node(Some(name), &skel) {
                            (None, _) => (None, Mat4::ZERO),
                            on => on,
                        };
                        let arrow = part.ammo.is_some() && s.arrow;
                        let weapon = if arrow {
                            let string = if part.ammo == Some(crate::Ammunition::Arrows) {
                                ammo_on("weapon")
                            } else {
                                (None, Mat4::ZERO)
                            };
                            Some([(None, Mat4::ZERO), string])
                        } else if part.stowed_for != 0 {
                            let worn = rest_node(s.hangs_from.as_deref(), &skel);
                            Some([worn, (None, Mat4::ZERO)])
                        } else {
                            part.attach
                                .as_ref()
                                .filter(|_| !s.scabbard)
                                .map(|a| [sheath(a), rest_node(Some(&a.drawn), &skel)])
                        };
                        let mut l = StaticLocal {
                            local: s.local,
                            center: s.center,
                            node: None,
                            node_xf: Mat4::ZERO,
                            weapon,
                            // The arrow goes with the bow.
                            slot: part.attach.as_ref().map_or(u8::from(arrow), |a| a.slot),
                            arrow,
                            stowed_for: part.stowed_for,
                            bounds: s.bounds,
                        };
                        let held = self.weapons_drawn.get(key).copied();
                        (l.node, l.node_xf) = match (&part.attach, weapon) {
                            (_, Some(w)) => w[l.hand(held, self.arrow_nocked(key))],
                            (Some(a), None) => sheath(a),
                            // The first person's back is behind its eye.
                            (None, None) if part.ammo.is_some() && recipe.view_model => {
                                (None, Mat4::ZERO)
                            }
                            (None, None) if part.ammo.is_some() => ammo_on("quiver"),
                            (None, None) => rest_node(s.hangs_from.as_deref(), &skel),
                        };
                        let mut item = DrawItem {
                            mesh: s.mesh,
                            material: s.material,
                            transform: *xf * s.local,
                            blended: s.blended,
                            center,
                            no_sort: s.no_sort,
                            emittance: None,
                            water: None,
                        };
                        l.place(&mut item, *xf);
                        static_local.push(l);
                        statics.push(item);
                        continue;
                    };
                    // A moving face is drawn from its own mesh at full morph.
                    let forked = self.face_mesh(key, part_index, shape_index);
                    let morph = match (s.heavy, part.weighted) {
                        _ if forked.is_some() => 1.0,
                        (Some(heavy), true) => morph_factor(heavy, recipe.weight),
                        _ => 0.0,
                    };
                    // A beheaded actor draws each shape twice: what stays
                    // on the body, and what goes with the head (its own
                    // palette entries, placed after the body's).
                    let sides = if recipe.decapitated {
                        let cut = |side| {
                            section_ranges(skin, s.index_count, part.hidden_slots, side, part.head)
                        };
                        [Some(cut(Section::Body)), Some(cut(Section::Head))]
                    } else {
                        [
                            Some(visible_ranges(skin, s.index_count, part.hidden_slots)),
                            None,
                        ]
                    };
                    for (i, ranges) in sides.into_iter().enumerate() {
                        let Some(ranges) = ranges.filter(|r| !r.is_empty()) else {
                            continue;
                        };
                        let palette = if i == 0 {
                            let start = base + bones.len() as u32;
                            bones.extend(palette_bones(skin, &skel));
                            start
                        } else {
                            head_items.push((skinned.len(), head_bones.len() as u32));
                            head_bones.extend(palette_bones(skin, &skel));
                            0
                        };
                        skinned_local.push(s.center);
                        skinned_boxes.push(s.bone_boxes.clone());
                        let body = s.body.as_ref();
                        skinned_body.push(body.map(|m| body::SkinnedBody::new(m, skin, &skel)));
                        skinned.push(SkinnedItem {
                            mesh: forked.unwrap_or(s.mesh),
                            material: s.material,
                            transform: *xf,
                            palette,
                            morph,
                            tint,
                            ranges,
                            blended: s.blended,
                            center,
                        });
                    }
                }
            }
            drawn += usize::from(any);
            if self.alphas.of.contains_key(key) {
                let spans = (skinned_start..skinned.len(), statics_start..statics.len());
                self.alphas.spans.push((key.clone(), spans.0, spans.1));
            }
            if recipe.view_model {
                view_model = Some((skinned_start..skinned.len(), statics_start..statics.len()));
            }
            if !bones.is_empty() || !head_bones.is_empty() {
                let start = base as usize;
                let head_start = base + bones.len() as u32;
                for (item, offset) in head_items {
                    skinned[item].palette = head_start + offset;
                }
                base += (bones.len() + head_bones.len()) as u32;
                let project = self.project(recipe);
                // Clips already resident for this actor carry over, and
                // its last pose (held while a clip loads).
                let old = self.posed_index.get(key).and_then(|&i| self.posed.get(i));
                let clips = old.map(|p| p.clips.clone()).unwrap_or_default();
                let pose = old
                    .filter(|p| Arc::ptr_eq(&p.skeleton, &skel))
                    .map(|p| p.pose.clone())
                    .unwrap_or_default();
                posed.push(PosedActor {
                    key: key.clone(),
                    skinned: skinned_start..skinned.len(),
                    statics: statics_start..statics.len(),
                    transform: *xf,
                    rig: self.rig(key, project.as_deref(), &skel),
                    project,
                    clips,
                    skeleton: skel,
                    range: start..start + bones.len() + head_bones.len(),
                    position: xf.w_axis.truncate(),
                    bones,
                    head_bones,
                    dead: recipe.dead,
                    pose,
                });
            }
        }
        self.stats.actors = self.actors.len();
        self.stats.actors_drawn = drawn;
        self.stats.actors_animated = posed.iter().filter(|p| p.rig.is_some() && !p.dead).count();
        self.stats.palette_bones = base as usize;
        self.stats.palette_build_us = t0.elapsed().as_micros() as u64;
        self.actor_skinned = skinned;
        self.actor_static = statics;
        self.view_model = view_model;
        self.skinned_local = skinned_local;
        self.skinned_bounds = vec![None; skinned_boxes.len()];
        self.skinned_boxes = skinned_boxes;
        self.skinned_body = skinned_body;
        self.static_local = static_local;
        self.posed_index = posed
            .iter()
            .enumerate()
            .map(|(i, p): (usize, &PosedActor)| (p.key.clone(), i))
            .collect();
        self.posed = posed;
        self.posed_at = None;
        self.actors_dirty = false;
        // Its parts may have effects to play (creature glows).
        self.fx.placed.actors_dirty = true;
    }

    /// Where the camera is: animated actors farther than
    /// [`ANIMATION_DISTANCE`] keep their last pose (see [`crate::anim`]).
    /// Without a view point every animated actor is posed.
    pub fn set_animation_view(&mut self, eye: Option<Vec3>) {
        self.anim_eye = eye;
    }

    /// Poses the actor drawn under `key` by its ragdoll: `bones` are
    /// world transforms (game units) of the bones it names; the bones
    /// not named follow their parents at rest. `None` lets the actor be
    /// posed as before. Only that actor is posed again.
    pub fn set_ragdoll(&mut self, key: &str, bones: Option<BonePose>) {
        match bones {
            Some(b) => match self.ragdolls.get_mut(key) {
                Some(r) => {
                    if !Arc::ptr_eq(&r.pose.names, &b.names) {
                        r.matched = None;
                    }
                    r.pose = b;
                }
                None => {
                    self.ragdolls.insert(
                        key.to_owned(),
                        RagdollBones {
                            pose: b,
                            ..RagdollBones::default()
                        },
                    );
                }
            },
            None => {
                if self.ragdolls.remove(key).is_none() {
                    return;
                }
            }
        }
        // A limp hand holds no arrow. A write per draw, on a change only.
        self.rehang(key);
        if !self.pose_dirty.contains(key) {
            self.pose_dirty.insert(key.to_owned());
        }
    }

    /// The actor `key`'s bones as last posed: world transforms of its
    /// skeleton's named nodes (the pose it dies in, for its ragdoll).
    pub fn actor_pose(&self, key: &str) -> Option<BonePose> {
        let a = self.posed.get(*self.posed_index.get(key)?)?;
        if a.pose.len() != a.skeleton.nodes.len() {
            return None;
        }
        let (names, bones): (Vec<String>, Vec<Mat4>) = a
            .skeleton
            .nodes
            .iter()
            .zip(&a.pose)
            .filter(|(n, _)| !n.name.is_empty())
            .map(|(n, m)| (n.name.clone(), a.transform * *m))
            .unzip();
        Some(BonePose {
            names: names.into(),
            bones,
        })
    }

    /// The node `name` (lowercase) of the actor `key` as last posed, in
    /// the actor's own space (node → actor; its placement left out):
    /// where the first person camera node is in the clip playing.
    pub fn actor_node(&self, key: &str, name: &str) -> Option<Mat4> {
        let a = self
            .posed
            .get(*self.posed_index.get(&normalize_path(key))?)?;
        let i = *a.skeleton.index.get(name)?;
        a.pose.get(i).copied()
    }

    /// Cuts the head of the actor `key` off at its node `node`
    /// (lowercase): the actor's pose now is the severed head's from then
    /// on, moved by [`Scene::set_severed_head`]. Returns where the head
    /// is (node → world), `None` when the actor is not posed or has no
    /// such node.
    pub fn sever_head(&mut self, key: &str, node: &str) -> Option<Mat4> {
        let a = self.posed.get(*self.posed_index.get(key)?)?;
        let head = *a.skeleton.index.get(node)?;
        let at = a.transform * *a.pose.get(head)?;
        self.severed.insert(
            key.to_owned(),
            Severed {
                frozen: a.pose.clone(),
                head,
                world: Some(at),
            },
        );
        self.pose_dirty.insert(key.to_owned());
        Some(at)
    }

    /// Where the severed head of the actor `key` is (its head node →
    /// world); `None` forgets the head (it is no longer drawn).
    pub fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        match world {
            Some(w) => match self.severed.get_mut(key) {
                Some(s) => s.world = Some(w),
                None => return,
            },
            None => {
                if self.severed.remove(key).is_none() {
                    return;
                }
            }
        }
        if !self.pose_dirty.contains(key) {
            self.pose_dirty.insert(key.to_owned());
        }
    }

    /// Poses the drawn actors at the animation clock and uploads what
    /// changed. After a rebuild (`full`) every actor is posed (the rest
    /// pose without a rig) and the whole palette uploaded; otherwise only
    /// the animated actors within [`ANIMATION_DISTANCE`] are re-posed and
    /// only their palette ranges uploaded.
    fn pose_actors(&mut self, r: &mut Renderer, full: bool) {
        let t0 = Instant::now();
        let dirty = self.pose_palette(full);
        if full {
            r.set_palette(&self.palette);
        } else {
            for d in dirty {
                r.update_palette(d.start, &self.palette[d]);
            }
        }
        self.stats.pose_us = t0.elapsed().as_micros() as u64;
        self.pose_time += t0.elapsed();
    }

    /// The time spent posing actors since the last call.
    pub fn take_pose_time(&mut self) -> std::time::Duration {
        std::mem::take(&mut self.pose_time)
    }

    /// Poses the drawn actors into the palette (all of it when `full`;
    /// else the animated ones near the eye and those whose ragdoll or
    /// severed head moved). Returns the palette ranges that changed, for
    /// the upload.
    fn pose_palette(&mut self, full: bool) -> Vec<std::ops::Range<usize>> {
        if full {
            self.palette.clear();
        }
        let mut posed = 0;
        let mut changed: Vec<std::ops::Range<usize>> = Vec::new();
        // Clips a driven actor asked for that it does not hold yet.
        let mut missing: Vec<(usize, u32)> = Vec::new();
        for (index, a) in self.posed.iter_mut().enumerate() {
            let moved = self.pose_dirty.contains(&a.key);
            if !full
                && !moved
                && (a.rig.is_none() || a.dead || !animated_at(a.position, self.anim_eye))
            {
                continue;
            }
            let motion = self.motion.get(&a.key).and_then(|m| m.1);
            // The last pose again, its head already turned.
            let mut held = false;
            if let Some(r) = self.ragdolls.get_mut(&a.key) {
                // The ragdoll's bones matched to the skeleton's nodes once
                // per name list.
                let id = (
                    Arc::as_ptr(&r.pose.names) as *const String as usize,
                    Arc::as_ptr(&a.skeleton) as usize,
                );
                if r.matched != Some(id) {
                    r.nodes = r
                        .pose
                        .names
                        .iter()
                        .map(|n| a.skeleton.index.get(n).copied())
                        .collect();
                    r.matched = Some(id);
                }
                self.ragdoll_nodes.clear();
                self.ragdoll_nodes.resize(a.skeleton.nodes.len(), None);
                for (node, b) in r.nodes.iter().zip(&r.pose.bones) {
                    if let Some(slot) = node.and_then(|n| self.ragdoll_nodes.get_mut(n)) {
                        *slot = Some(*b);
                    }
                }
                // Bones in the frame the actor is drawn in.
                let inv = a.transform.inverse();
                self.world.clear();
                for (n, own) in a.skeleton.nodes.iter().zip(&self.ragdoll_nodes) {
                    let w = match own {
                        Some(b) => inv * *b,
                        None => match n.parent.and_then(|p| self.world.get(p)) {
                            Some(parent) => *parent * n.local,
                            None => n.local,
                        },
                    };
                    self.world.push(w);
                }
            } else {
                match (&a.rig, motion) {
                    // The idle's first frame, once.
                    (Some(rig), _) if a.dead => {
                        rig.pose(&a.skeleton, 0.0, &mut self.scratch, &mut self.world)
                    }
                    (Some(rig), Some(m)) => {
                        let mut layers = [Layer {
                            clip: &self.empty_clip,
                            time: 0.0,
                            weight: 0.0,
                            raw_weight: 0.0,
                            bones: None,
                        }; MAX_CLIPS];
                        let mut n = 0;
                        for c in m.clips() {
                            match a.clips.get(&c.animation) {
                                Some(clip) => {
                                    layers[n] = Layer {
                                        clip,
                                        time: c.time,
                                        weight: c.weight,
                                        raw_weight: c.raw_weight,
                                        bones: c.mask.and_then(|k| {
                                            Some(a.project.as_ref()?.project.bone_weights(k))
                                        }),
                                    };
                                    n += 1;
                                }
                                None => missing.push((index, c.animation)),
                            }
                        }
                        let project = a.project.as_ref().map(|p| &p.project);
                        if a.pose.len() == a.skeleton.nodes.len()
                            && mostly_loading(
                                m.clips(),
                                |i| a.clips.contains_key(&i),
                                |i| project.is_some_and(|p| p.is_additive(i)),
                            )
                        {
                            // Clips still loading: what was drawn last
                            // stays (the rest clip would drop a weapon
                            // out of a first person view).
                            self.world.clear();
                            self.world.extend_from_slice(&a.pose);
                            held = true;
                        } else if n == 0 {
                            // Nothing resident yet: the idle stands in.
                            rig.pose(
                                &a.skeleton,
                                self.anim_time,
                                &mut self.scratch,
                                &mut self.world,
                            );
                        } else {
                            rig.blend_side(
                                &a.skeleton,
                                &layers[..n],
                                m.support(),
                                &mut self.scratch,
                                &mut self.world,
                            );
                        }
                    }
                    (Some(rig), None) => rig.pose(
                        &a.skeleton,
                        self.anim_time,
                        &mut self.scratch,
                        &mut self.world,
                    ),
                    (None, _) => a.skeleton.world(&[], &mut self.world),
                }
            }
            if !held && let Some(look) = self.looks.get(&a.key) {
                let parents: Vec<Option<usize>> =
                    a.skeleton.nodes.iter().map(|n| n.parent).collect();
                face::apply_look(
                    &mut self.world,
                    &parents,
                    a.skeleton.index.get(face::NECK).copied(),
                    a.skeleton.index.get(face::HEAD).copied(),
                    *look,
                );
            }
            posed += 1;
            a.pose.clear();
            a.pose.extend_from_slice(&self.world);
            // The severed head's shapes: the pose it was cut in, moved
            // with the head; collapsed (not drawn) without one.
            self.head_world.clear();
            if !a.head_bones.is_empty() {
                match self.severed.get(&a.key) {
                    Some(sv) if sv.world.is_some() && sv.frozen.len() == a.pose.len() => {
                        let to = a.transform.inverse()
                            * sv.world.unwrap_or(Mat4::IDENTITY)
                            * sv.frozen
                                .get(sv.head)
                                .copied()
                                .unwrap_or(Mat4::IDENTITY)
                                .inverse();
                        self.head_world.extend(sv.frozen.iter().map(|m| to * *m));
                    }
                    _ => self.head_world.resize(a.pose.len(), Mat4::ZERO),
                }
            }
            // Unskinned parts follow their nodes.
            for k in a.statics.clone() {
                if let (Some(item), Some(l)) =
                    (self.actor_static.get_mut(k), self.static_local.get_mut(k))
                    && let Some(n) = l.node
                    && let Some(w) = self.world.get(n)
                {
                    l.node_xf = *w;
                    l.place(item, a.transform);
                }
            }
            if full {
                extend_palette(&a.bones, &self.world, &mut self.palette);
                extend_palette(&a.head_bones, &self.head_world, &mut self.palette);
            } else if let Some(dst) = self.palette.get_mut(a.range.clone()) {
                self.pose_buf.clear();
                extend_palette(&a.bones, &self.world, &mut self.pose_buf);
                extend_palette(&a.head_bones, &self.head_world, &mut self.pose_buf);
                dst.copy_from_slice(&self.pose_buf);
                // Neighbouring actors go up in one write.
                match changed.last_mut() {
                    Some(d) if d.end == a.range.start => d.end = a.range.end,
                    _ => changed.push(a.range.clone()),
                }
            }
            // Where its skinned shapes are now.
            for k in a.skinned.clone() {
                if let (Some(item), Some(boxes), Some(bounds)) = (
                    self.actor_skinned.get(k),
                    self.skinned_boxes.get(k),
                    self.skinned_bounds.get_mut(k),
                ) {
                    let palette = self.palette.get(item.palette as usize..);
                    *bounds = boxes
                        .as_ref()
                        .and_then(|b| view_cull::posed_box(b, palette?));
                }
            }
        }
        self.posed_at = Some(self.anim_time);
        self.motion_dirty = false;
        self.pose_dirty.clear();
        // Clips asked for: taken when resident (the actor is posed with
        // them next time), else loaded.
        for (index, animation) in missing {
            let Some(path) = self.posed[index]
                .project
                .as_ref()
                .and_then(|p| p.project.animation_path(animation))
            else {
                continue;
            };
            match self.hkx.request(&path) {
                AssetState::Ready(clip) => {
                    self.posed[index].clips.insert(animation, clip);
                    self.motion_dirty = true;
                }
                AssetState::Failed(_) | AssetState::Consumed => {
                    // Never resident: an empty clip blends nothing.
                    let empty = Arc::clone(&self.empty_clip);
                    self.posed[index].clips.insert(animation, empty);
                }
                AssetState::Unknown | AssetState::Pending => {}
            }
        }
        self.stats.actors_posed = posed;
        changed
    }

    /// Places or moves the instance `id` (one a simulation drives, such
    /// as clutter that physics pushes around): there is at most one per
    /// id, and moving it costs a map write, not a scan of the scene.
    pub fn set_moving(&mut self, id: u64, model: &str, transform: Mat4) {
        // The usual call moves what is there, under the name it was
        // placed by: nothing to normalise or allocate.
        if let Some((k, m)) = self.moving.get_mut(&id)
            && k == model
        {
            *m = transform;
            return;
        }
        let key = normalize_path(model);
        match self.moving.get_mut(&id) {
            Some((k, m)) if *k == key => *m = transform,
            _ => {
                self.models.request(&key);
                self.moving.insert(id, (key, transform));
                self.residency_due = true;
            }
        }
    }

    /// Removes the instance `id` (does nothing for an unknown id).
    pub fn remove_moving(&mut self, id: u64) {
        self.moving.remove(&id);
        self.moving_sequences.remove(&id);
        self.moving_close_up.remove(&id);
    }

    /// Draws the instance `id` of [`Scene::set_moving`] with a projection
    /// of its own, over the world ([`CloseUp`]), till it is removed. All
    /// drawn so share the first one's.
    pub fn set_moving_close_up(&mut self, id: u64, view: CloseUp) {
        if self.moving.contains_key(&id) {
            self.moving_close_up.insert(id, view);
        }
    }

    /// Instances placed through [`Scene::set_moving`].
    pub fn moving_count(&self) -> usize {
        self.moving.len()
    }

    /// How long each [`Scene::update`] may spend taking ready models and
    /// textures into the GPU; `None` (the default) takes every ready model
    /// and the textures its byte budget allows. With a time, models get
    /// half of it, and each update takes one model and one texture at
    /// least, so what waits always moves on.
    pub fn set_take_time(&mut self, time: Option<Duration>) {
        self.take_time = time;
    }

    /// Keeps what each step of [`Scene::update`] takes, or no longer.
    pub fn set_timed(&mut self, on: bool) {
        self.laps = on.then(Vec::new);
    }

    /// The steps of the last update, while timed.
    pub fn laps(&self) -> &[Lap] {
        self.laps.as_deref().unwrap_or_default()
    }

    /// Ends the step `name` of an update, which took in `count` things.
    fn lap(&mut self, at: &mut Option<Instant>, name: &'static str, count: usize) {
        if let Some(at) = at {
            let now = Instant::now();
            if let Some(laps) = &mut self.laps {
                laps.push((name, now - *at, count));
            }
            *at = now;
        }
    }

    /// Uploads finished assets (spending at most about `upload_budget`
    /// bytes of texture data), then evicts least-recently-used assets over
    /// the GPU budget. Returns the number of assets made resident.
    pub fn update(&mut self, r: &mut Renderer, upload_budget: usize) -> usize {
        let mut at = self.laps.is_some().then(Instant::now);
        if let Some(laps) = &mut self.laps {
            laps.clear();
        }
        self.frame += 1;
        self.decode_bc
            .store(!r.bc_supported, std::sync::atomic::Ordering::Relaxed);
        self.forget_unused_rigs();
        self.ready_models.extend(self.models.poll());
        self.ready_textures.extend(self.textures.poll());
        if !self.skeletons.poll().is_empty() | !self.projects.poll().is_empty() {
            self.actors_dirty = true;
        }
        let arrived = self.hkx.poll();
        self.hkx_arrived(&arrived);
        let loading = !self.ready_models.is_empty()
            || !self.ready_textures.is_empty()
            || self.models.pending() + self.textures.pending() > 0
            || self.stats.drawn_pending + self.stats.prefetch_pending > 0;
        self.lap(&mut at, "arrivals", 0);
        let mut uploaded = 0;
        // What a time is set for is taken in the order it was asked for,
        // nearest cells first; the rest waits for the next updates.
        let taking = self.take_time.map(|t| (Instant::now(), t));
        let late = |share: u32| taking.is_some_and(|(from, t)| from.elapsed() >= t / share);
        let mut models_taken = 0;
        while models_taken == 0 || !late(2) {
            let Some(key) = self.ready_models.pop_front() else {
                break;
            };
            models_taken += 1;
            if let Some(loaded) = self.models.take(&key) {
                self.picks.insert(key.clone(), Arc::clone(&loaded.pick));
                self.make_resident(r, &key, &loaded.model);
                uploaded += 1;
                self.actors_dirty |= self.is_actor_part(&key);
            } else if let AssetState::Failed(e) = self.models.get(&key) {
                self.stats.models_failed += 1;
                self.failures.push((key, e.to_string()));
            }
        }
        self.lap(&mut at, "models", uploaded);
        let models = uploaded;
        let mut spent = 0usize;
        let mut touched = Vec::new();
        let mut textures_taken = 0;
        while spent < upload_budget && (textures_taken == 0 || !late(1)) {
            textures_taken += 1;
            let Some(key) = self.ready_textures.pop_front() else {
                break;
            };
            if let Some(up) = self.textures.take(&key) {
                spent += up.byte_len();
                match r.upload_texture(&key, &up) {
                    Ok(bytes) => {
                        self.lru
                            .insert(Res::Texture(key.clone()), bytes, self.frame);
                        self.stats.textures_resident += 1;
                        uploaded += 1;
                    }
                    Err(e) => {
                        self.stats.textures_failed += 1;
                        self.failures.push((key.clone(), e.to_string()));
                    }
                }
            } else if let AssetState::Failed(e) = self.textures.get(&key) {
                self.stats.textures_failed += 1;
                self.failures.push((key.clone(), e.to_string()));
            }
            // Every material that binds it, not only those that asked
            // (all among them): after an eviction the others are on the
            // white fallback, and a later `wait_for` finds the texture
            // resident. Complete ones are skipped.
            self.waiters.take(&key);
            touched.extend(self.users.get(&key).into_iter().flatten().copied());
        }
        self.lap(&mut at, "textures", uploaded - models);
        let materials = touched.len();
        r.refresh_materials(touched);
        self.lap(&mut at, "materials", materials);
        let look = self.residency_due_now(loading);
        self.update_terrain(r, look);
        self.update_water(r, look);
        self.update_lod(r, look);
        self.update_grass(r);
        self.lap(&mut at, "land, water, LOD, grass", 0);
        if look {
            self.stats.residency_passes += 1;
            self.touch_and_restream(r);
        }
        self.lap(&mut at, "walk", usize::from(look));
        self.evict(r);
        self.lap(&mut at, "evictions", 0);
        if self.actors_dirty || self.variants_dirty {
            self.sync_variants(r);
            self.variants_dirty = false;
        }
        self.lap(&mut at, "variants", 0);
        self.update_faces(r);
        if self.actors_dirty {
            self.rebuild_actors();
        }
        self.fade_actors(r);
        self.lap(&mut at, "faces, actors", 0);
        match self.posed_at {
            None => self.pose_actors(r, true),
            Some(t)
                if ((t != self.anim_time || self.motion_dirty)
                    && self.stats.actors_animated > 0)
                    || !self.pose_dirty.is_empty() =>
            {
                self.pose_actors(r, false);
            }
            Some(_) => {}
        }
        self.lap(&mut at, "posing", 0);
        self.update_effects(r);
        self.stats.models_pending = self.models.pending() + self.ready_models.len();
        self.stats.textures_pending = self.textures.pending() + self.ready_textures.len();
        self.stats.gpu_bytes = self.lru.total();
        self.stats.prefetch_pending = self.prefetch_pending(r);
        self.lap(&mut at, "effects, counts", 0);
        uploaded
    }

    /// Whether this update looks over what the scene's assets use and
    /// lack: marks what is drawn as used and asks for what is missing.
    /// The walk hashes and copies the key of every instance's model and
    /// textures, so a scene at rest does it in turns. It is done each
    /// frame while anything loads and while over the budget, when what was
    /// not marked this frame may be evicted.
    fn residency_due_now(&mut self, loading: bool) -> bool {
        let due = std::mem::take(&mut self.residency_due);
        due || loading
            || self.lru.total() > self.budget
            || self.frame.is_multiple_of(RESIDENCY_TURN)
    }

    fn prefetch_pending(&self, r: &Renderer) -> usize {
        let mut n = 0;
        for m in &self.prefetch_models {
            match self.resident.get(m) {
                Some(shapes) => {
                    n += shapes
                        .iter()
                        .flat_map(|s| &s.textures)
                        .filter(|t| self.texture_coming(r, t))
                        .count();
                }
                None => n += usize::from(!matches!(self.models.get(m), AssetState::Failed(_))),
            }
        }
        n + self
            .prefetch_textures
            .iter()
            .filter(|t| self.texture_coming(r, t))
            .count()
    }

    /// A texture not on the GPU yet that is still on its way (not failed,
    /// not lost to a failed upload).
    fn texture_coming(&self, r: &Renderer, t: &str) -> bool {
        !r.has_texture(t)
            && matches!(
                self.textures.get(t),
                AssetState::Unknown | AssetState::Pending | AssetState::Ready(_)
            )
    }

    /// Whether `material` is still on the fallbacks for a texture that is
    /// on its way: bound to the white one, a particle is a flat square.
    fn textures_to_come(&self, r: &Renderer, material: MaterialId, textures: &[String]) -> bool {
        !r.material_complete(material) && textures.iter().any(|t| self.texture_coming(r, t))
    }

    /// Marks what the current instances use; re-requests evicted models
    /// and the missing textures of incomplete materials. The prefetch set
    /// is requested only when everything drawn is resident, and only kept
    /// (and loaded) while the GPU is within budget: over it, prefetched
    /// assets are evicted before anything drawn.
    fn touch_and_restream(&mut self, r: &Renderer) {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut drawn_pending = 0usize;
        let room = self.lru.total() < self.budget;
        let open = self.prefetch_open && room;
        for t in &self.prefetch_textures {
            if !room {
                break;
            }
            if r.has_texture(t) {
                self.lru.touch(&Res::Texture(t.clone()), self.frame);
            } else if open && matches!(self.textures.get(t), AssetState::Unknown) {
                self.textures.request(t);
            }
        }
        let drawn = self
            .instances
            .iter()
            .filter(|p| p.variant.is_none())
            .map(|p| (&p.key, true))
            .chain(self.moving.values().map(|(k, _)| (k, true)))
            .chain(self.item.iter().map(|s| (&s.key, true)))
            .chain(self.body_blood.values().map(|d| (&d.model, true)))
            .chain(self.fx.effects.values().map(|e| (e.model(), true)))
            .chain(
                self.actors
                    .iter()
                    .flat_map(|(_, _, a)| a.parts.iter().map(|p| (&p.model, true))),
            )
            .chain(self.held.values().flatten().map(|m| (m, true)));
        let prefetch = self.prefetch_models.iter().map(|k| (k, false));
        for (key, is_drawn) in drawn.chain(prefetch) {
            if !is_drawn && !room {
                break;
            }
            if !seen.insert(key) {
                continue;
            }
            let Some(shapes) = self.resident.get(key) else {
                let state = self.models.get(key);
                if is_drawn {
                    drawn_pending += usize::from(!matches!(state, AssetState::Failed(_)));
                }
                if (is_drawn || open) && matches!(state, AssetState::Unknown) {
                    self.models.request(key);
                }
                continue;
            };
            if is_drawn {
                drawn_pending += shapes
                    .iter()
                    .flat_map(|s| &s.textures)
                    .filter(|t| self.texture_coming(r, t))
                    .count();
            }
            if !is_drawn && !open {
                // Resident already: keep it, but queue none of its
                // missing textures yet.
                self.lru.touch(&Res::Model(key.clone()), self.frame);
                for s in shapes {
                    for t in &s.textures {
                        self.lru.touch(&Res::Texture(t.clone()), self.frame);
                    }
                }
                continue;
            }
            self.lru.touch(&Res::Model(key.clone()), self.frame);
            for s in shapes {
                for t in &s.textures {
                    self.lru.touch(&Res::Texture(t.clone()), self.frame);
                }
                if !r.material_complete(s.material) {
                    for t in &s.textures {
                        self.waiters
                            .wait_for(&mut self.textures, t, r.has_texture(t), s.material);
                    }
                }
            }
        }
        // Models drawn only through variants: their meshes are needed,
        // not their own textures.
        for key in self
            .instances
            .iter()
            .filter(|p| p.variant.is_some())
            .map(|p| &p.key)
        {
            if !seen.insert(key) {
                continue;
            }
            if self.resident.contains_key(key) {
                self.lru.touch(&Res::Model(key.clone()), self.frame);
                continue;
            }
            let state = self.models.get(key);
            drawn_pending += usize::from(!matches!(state, AssetState::Failed(_)));
            if matches!(state, AssetState::Unknown) {
                self.models.request(key);
            }
        }
        // Textured variants of the drawn actor parts and instances.
        let mut seen_variants: HashSet<&str> = HashSet::new();
        let parts = self
            .actors
            .iter()
            .flat_map(|(_, _, recipe)| recipe.parts.iter().filter_map(|p| p.variant.as_deref()));
        let placed = self.instances.iter().filter_map(|p| p.variant.as_deref());
        let item = self.item.iter().filter_map(|s| s.variant.as_deref());
        for key in parts.chain(placed).chain(item) {
            if !seen_variants.insert(key) {
                continue;
            }
            {
                let Some(v) = self.variants.get(key) else {
                    continue;
                };
                for s in &v.shapes {
                    drawn_pending += s
                        .textures
                        .iter()
                        .filter(|t| self.texture_coming(r, t))
                        .count();
                    for t in &s.textures {
                        self.lru.touch(&Res::Texture(t.clone()), self.frame);
                    }
                    if !r.material_complete(s.material) {
                        for t in &s.textures {
                            self.waiters.wait_for(
                                &mut self.textures,
                                t,
                                r.has_texture(t),
                                s.material,
                            );
                        }
                    }
                }
            }
        }
        for (material, textures) in self.fx.own_materials() {
            for t in textures {
                self.lru.touch(&Res::Texture(t.clone()), self.frame);
            }
            if r.material_complete(material) {
                continue;
            }
            for t in textures {
                self.waiters
                    .wait_for(&mut self.textures, t, r.has_texture(t), material);
                drawn_pending += usize::from(self.texture_coming(r, t));
            }
        }
        self.prefetch_open = drawn_pending == 0;
        self.stats.drawn_pending = drawn_pending;
    }

    fn evict(&mut self, r: &mut Renderer) {
        for res in self.lru.evict(self.budget, self.frame) {
            // What it leaves incomplete or prefetched is seen next frame.
            self.residency_due = true;
            match res {
                Res::Model(key) => {
                    for s in self.resident.remove(&key).unwrap_or_default() {
                        r.remove_mesh(s.mesh);
                        self.drop_material(r, &s);
                    }
                    // Variants are only dropped here, with their base model
                    // (they share its meshes): one no actor uses any more
                    // keeps its materials until the base model is evicted.
                    let stale: Vec<String> = self
                        .variants
                        .iter()
                        .filter(|(_, v)| v.base == key)
                        .map(|(k, _)| k.clone())
                        .collect();
                    for k in stale {
                        for s in self
                            .variants
                            .remove(&k)
                            .map(|v| v.shapes)
                            .unwrap_or_default()
                        {
                            self.drop_material(r, &s);
                        }
                    }
                    self.model_bounds.remove(&key);
                    self.item_poses.remove(&key);
                    self.effect_graphs.remove(&key);
                    self.actors_dirty |= self.is_actor_part(&key);
                    self.picks.remove(&key);
                    self.models.forget(&key);
                    self.stats.models_resident = self.stats.models_resident.saturating_sub(1);
                    self.stats.models_evicted += 1;
                }
                Res::Texture(path) => {
                    r.remove_texture(&path);
                    self.textures.forget(&path);
                    let users = self.users.get(&path).cloned().unwrap_or_default();
                    r.invalidate_materials(users);
                    self.stats.textures_resident = self.stats.textures_resident.saturating_sub(1);
                    self.stats.textures_evicted += 1;
                }
            }
        }
    }

    /// Uploads `m` as a material and queues its textures.
    fn bind_material(&mut self, r: &mut Renderer, m: &Material) -> (MaterialId, Vec<String>) {
        let material = r.add_material(m);
        let textures = bound_textures(m);
        for tex in &textures {
            self.users.entry(tex.clone()).or_default().push(material);
            self.waiters
                .wait_for(&mut self.textures, tex, r.has_texture(tex), material);
        }
        (material, textures)
    }

    /// Removes the material of `s` and what waits on it.
    fn drop_material(&mut self, r: &mut Renderer, s: &ResidentShape) {
        r.remove_material(s.material);
        self.waiters.forget_material(s.material);
        for t in &s.textures {
            if let Some(u) = self.users.get_mut(t) {
                u.retain(|&m| m != s.material);
            }
        }
    }

    /// Makes the textured variants of the actor parts whose models are
    /// resident: the model's shapes with the part's texture replacements
    /// (see [`crate::actor::ActorPart::textures`]), sharing the base meshes.
    fn sync_variants(&mut self, r: &mut Renderer) {
        let wanted: Vec<(String, crate::actor::ActorPart)> = self
            .actors
            .iter()
            .flat_map(|(_, _, recipe)| recipe.parts.iter())
            .filter(|p| {
                p.variant
                    .as_ref()
                    .is_some_and(|k| !self.variants.contains_key(k))
            })
            .filter_map(|p| Some((p.variant.clone()?, p.clone())))
            .collect();
        for (key, part) in wanted {
            let base = part.model.clone();
            if self.variants.contains_key(&key) {
                continue;
            }
            let Some(shapes) = self.resident.get(&base).cloned() else {
                continue;
            };
            let mut out = Vec::with_capacity(shapes.len());
            for s in shapes {
                let mut m = (*s.source).clone();
                for (slot, path) in part.textures_for(s.name.as_deref()) {
                    m.textures.set_slot(*slot, path.clone());
                }
                let (material, bound) = self.bind_material(r, &m);
                out.push(ResidentShape {
                    material,
                    textures: bound,
                    source: Arc::new(m),
                    ..s
                });
            }
            self.variants.insert(key, Variant { base, shapes: out });
        }
        self.sync_instance_variants(r);
    }

    /// Makes the variants of the instances with alternate textures whose
    /// models are resident (see [`crate::alternate`]).
    fn sync_instance_variants(&mut self, r: &mut Renderer) {
        let wanted: Vec<(Arc<str>, String, Arc<AlternateTextures>)> = self
            .instance_variants
            .iter()
            .filter(|(k, (base, _))| {
                !self.variants.contains_key(k.as_ref()) && self.resident.contains_key(base)
            })
            .map(|(k, (base, alt))| (Arc::clone(k), base.clone(), Arc::clone(alt)))
            .collect();
        for (key, base, alt) in wanted {
            let Some(shapes) = self.resident.get(&base).cloned() else {
                continue;
            };
            let keys: Vec<ShapeKey<'_>> = shapes
                .iter()
                .map(|s| ShapeKey {
                    name: s.name.as_deref(),
                    index: s.index,
                    nodes: &s.nodes,
                })
                .collect();
            let sets: Vec<_> = alt.assign(&keys).into_iter().map(|s| s.cloned()).collect();
            let mut out = Vec::with_capacity(shapes.len());
            for (s, set) in shapes.into_iter().zip(sets) {
                let mut m = (*s.source).clone();
                if let Some(set) = set {
                    set.apply(&mut m);
                }
                let (material, bound) = self.bind_material(r, &m);
                out.push(ResidentShape {
                    material,
                    textures: bound,
                    source: Arc::new(m),
                    ..s
                });
            }
            self.variants
                .insert(key.to_string(), Variant { base, shapes: out });
        }
    }

    /// Whether a loaded actor wears the model `key` (its upload or eviction
    /// changes that actor's draws).
    fn is_actor_part(&self, key: &str) -> bool {
        actors_wear(self.actors.iter().map(|(_, _, r)| r.as_ref()), key)
            || self.held.values().flatten().any(|m| m == key)
    }

    fn make_resident(&mut self, r: &mut Renderer, key: &str, model: &Model) {
        let mut shapes = Vec::with_capacity(model.shapes.len());
        let mut bytes = 0u64;
        let head = self
            .actors
            .iter()
            .any(|(_, _, r)| r.parts.iter().any(|p| p.head && p.model == key))
            || self.awaited_heads.contains(key);
        let quivered = model.shapes.iter().any(in_quiver);
        for s in &model.shapes {
            let mesh = match &s.skin {
                Some(skin) => r.upload_skinned_mesh(&s.mesh, &skin.vertices),
                None => r.upload_mesh(&s.mesh),
            };
            bytes += s.mesh.gpu_bytes() + skin_stream_bytes(s.skin.as_ref());
            let (material, textures) = self.bind_material(r, &s.material);
            let center = s
                .mesh
                .bounds
                .map_or(Vec3::ZERO, |b| b.transformed(&s.mesh.transform).center());
            shapes.push(ResidentShape {
                mesh,
                material,
                local: s.mesh.transform,
                blended: s.material.is_blended(),
                no_sort: s.material.alpha.no_sort,
                center,
                textures,
                skin: s.skin.as_ref().map(|k| {
                    Arc::new(ShapeSkin {
                        // A head shape keeps its vertices: its face may
                        // move (see [`face`]).
                        vertices: if head { k.vertices.clone() } else { Vec::new() },
                        ..k.clone()
                    })
                }),
                body: s
                    .skin
                    .as_ref()
                    .filter(|_| !s.effect && !s.material.is_blended())
                    .and_then(|k| BodyMesh::new(&s.mesh, &k.vertices))
                    .map(Arc::new),
                index_count: s.mesh.indices.len() as u32,
                heavy: model.weight_heavy,
                source: Arc::new(s.material.clone()),
                name: s.name.as_deref().map(Arc::from),
                index: s.index,
                nodes: s.nodes.clone().into(),
                hangs_from: model.hangs_from.as_deref().map(Arc::from),
                scabbard: s.scabbard,
                arrow: quivered && !in_quiver(s),
                block: s.block,
                effect: s.effect,
                local_center: s.mesh.bounds.map_or(Vec3::ZERO, |b| b.center()),
                bounds: s.mesh.bounds,
                bone_boxes: s.skin.as_ref().and_then(|k| {
                    let boxes = view_cull::bone_boxes(&s.mesh.vertices, &k.vertices, k.bones.len());
                    boxes.map(Arc::from)
                }),
            });
        }
        self.effect_graphs
            .insert(key.to_owned(), model.effects.clone());
        if let Some(b) = model.bounds {
            self.model_bounds.insert(key.to_owned(), b);
        }
        if let Some(pose) = item::pose_of(model) {
            self.item_poses.insert(key.to_owned(), pose);
        }
        if effects::has_effect_content(&shapes, model.effects.as_deref()) {
            self.fx.placed.dirty = true;
            self.fx.placed.actors_dirty = true;
        }
        self.resident.insert(key.to_owned(), shapes);
        self.lru
            .insert(Res::Model(key.to_owned()), bytes, self.frame);
        self.stats.models_resident += 1;
        self.variants_dirty |= !self.instance_variants.is_empty();
    }

    /// One draw per resident shape of every instance but those drawn close
    /// up; instances whose model is still loading are skipped.
    pub fn draw_items(&self) -> Vec<DrawItem> {
        self.items(None)
    }

    /// [`Scene::draw_items`], only those `view` may see when it is given.
    fn items(&self, view: Option<&Frustum>) -> Vec<DrawItem> {
        let mut out = self.placed_items(self.draw_effects, false, view);
        self.hung_items(view, &mut out);
        out.extend_from_slice(&self.fx.draws);
        if self.view_model.is_none() {
            // No view model to draw them in.
            out.extend_from_slice(&self.fx.vm_draws);
        }
        out
    }

    /// Adds what hangs on the actors (weapons, helmets) that `view` may see.
    fn hung_items(&self, view: Option<&Frustum>, out: &mut Vec<DrawItem>) {
        // The view model's are drawn apart ([`Scene::frame_plan`]).
        let held = match &self.view_model {
            Some((_, statics)) => statics.clone(),
            None => 0..0,
        };
        for (i, item) in self.actor_static.iter().enumerate() {
            let bounds = self.static_local.get(i).and_then(|l| l.bounds);
            let seen = view
                .zip(bounds)
                .is_none_or(|(v, b)| v.sees(&b, &item.transform));
            if seen && !held.contains(&i) {
                out.push(*item);
            }
        }
    }

    /// What the local map shows: the placed objects, with no actors and no
    /// effect shapes (mist and light shafts would hide the floor).
    pub fn map_plan(&self, eye: Vec3) -> FramePlan {
        plan_frame(&self.placed_items(false, false, None), eye)
    }

    /// The draws of the placed and moving instances; with `close_up`, of
    /// those drawn close up alone.
    fn placed_items(&self, effects: bool, close_up: bool, view: Option<&Frustum>) -> Vec<DrawItem> {
        let mut out = Vec::new();
        let placed = self
            .instances
            .iter()
            .filter(|_| !close_up)
            .map(|p| {
                (
                    &p.key,
                    &p.transform,
                    p.emittance,
                    p.variant.as_deref(),
                    p.water,
                    p.door.as_ref(),
                    p.posed.as_deref(),
                    None,
                    p.playing.as_ref(),
                )
            })
            .chain(
                self.moving
                    .iter()
                    .filter(|(id, _)| self.moving_close_up.contains_key(id) == close_up)
                    .map(|(id, (k, xf))| {
                        let held = self.moving_sequences.get(id);
                        (k, xf, None, None, None, None, None, held, None)
                    }),
            );
        for (key, xf, source, variant, water, door, posed, held, playing) in placed {
            // An instance with alternate textures waits for its variant:
            // its model's own textures are not what it shows.
            let shapes = match variant {
                Some(v) => self.variants.get(v).map(|v| &v.shapes),
                None => self.resident.get(key),
            };
            let Some(shapes) = shapes else {
                continue;
            };
            let emittance = source.and_then(|s| self.emittance.get(&s).copied());
            let water = water.and_then(|w| self.water_slot(w));
            // A door swinging, or standing open, has its leaves moved, and
            // a moving model held in a sequence its nodes.
            let graph = || self.effect_graphs.get(key)?.as_ref();
            let swing = door
                .and_then(|d| d.pose(graph()?, self.anim_time))
                .or_else(|| {
                    let (name, seconds) = *held?;
                    doors::DoorPose::held(graph()?, name, seconds)
                })
                .or_else(|| {
                    let (playing, since) = playing?;
                    doors::DoorPose::playing(graph()?, playing, self.anim_time - since)
                });
            for s in shapes {
                if s.effect && !effects {
                    continue;
                }
                let by_clips = || {
                    let mut moved = posed?.iter();
                    let &(_, delta) = moved.find(|&&(block, _)| block == s.block)?;
                    Some(delta * s.local)
                };
                let local = (swing.as_ref())
                    .and_then(|p| p.moved(s.block, s.local))
                    .or_else(by_clips)
                    .unwrap_or(s.local);
                let transform = *xf * local;
                if let (Some(v), Some(b)) = (view, &s.bounds)
                    && !v.sees(b, &transform)
                {
                    continue;
                }
                out.push(DrawItem {
                    mesh: s.mesh,
                    material: s.material,
                    transform,
                    blended: s.blended,
                    center: xf.transform_point3(s.center),
                    no_sort: s.no_sort,
                    emittance,
                    water,
                });
            }
        }
        out
    }

    /// World bounds of every resident instance.
    pub fn bounds(&self) -> Option<Aabb> {
        self.instances
            .iter()
            .map(|p| (&p.key, &p.transform))
            .chain(self.moving.values().map(|(k, xf)| (k, xf)))
            .filter_map(|(k, xf)| Some(self.model_bounds.get(k)?.transformed(xf)))
            .reduce(|a, b| a.union(&b))
    }

    /// Local bounds of a resident model (`None` while it loads or when it
    /// failed); the box of one instance is this box under its transform.
    pub fn model_aabb(&self, model: &str) -> Option<Aabb> {
        self.model_bounds.get(&normalize_path(model)).copied()
    }

    pub fn stats(&self) -> StreamStats {
        self.stats
    }

    /// How many materials bind `texture`, resident or not.
    pub fn texture_users(&self, texture: &str) -> usize {
        self.users.get(&normalize_path(texture)).map_or(0, Vec::len)
    }

    /// Assets that failed to load or upload, with the reason.
    pub fn failures(&self) -> &[(String, String)] {
        &self.failures
    }

    /// Blocks until every queued model and texture is resident or failed,
    /// or `timeout` passes (tools and tests; the viewer never calls this).
    pub fn wait_idle(&mut self, r: &mut Renderer, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.update(r, usize::MAX);
            let s = self.stats;
            if s.models_pending == 0
                && s.textures_pending == 0
                && self.skeletons.pending() == 0
                && self.hkx.pending() == 0
                && self.projects.pending() == 0
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let slice = left.min(Duration::from_millis(5));
            let (m, _) = self.models.wait_idle(slice);
            self.ready_models.extend(m);
            let (t, _) = self.textures.wait_idle(slice);
            self.ready_textures.extend(t);
            if !self.skeletons.wait_idle(slice).0.is_empty() {
                self.actors_dirty = true;
            }
            let (h, _) = self.hkx.wait_idle(slice);
            self.hkx_arrived(&h);
            if !self.projects.wait_idle(slice).0.is_empty() {
                self.actors_dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_secs(5);

    /// Loading both halves of a weight pair parses each file once, and
    /// both get the morph toward the other.
    #[test]
    fn weight_pairs_are_parsed_once() {
        use crate::mesh::{Indices, PackedMesh};
        let parsed = std::sync::Mutex::new(Vec::new());
        let skinned = |x: f32| {
            let mut m = Model::default();
            let mesh = PackedMesh {
                vertices: vec![crate::mesh::Vertex {
                    position: [x, 0.0, 0.0],
                    ..bytemuck::Zeroable::zeroed()
                }],
                indices: Indices::new([0, 0, 0], 1),
                bounds: None,
                transform: Mat4::IDENTITY,
            };
            m.shapes.push(crate::model::ModelShape {
                index: 0,
                nodes: Vec::new(),
                mesh,
                material: Default::default(),
                name: None,
                sky: None,
                scabbard: false,
                block: u32::MAX,
                effect: false,
                skin: Some(ShapeSkin {
                    vertices: vec![bytemuck::Zeroable::zeroed()],
                    ..ShapeSkin::default()
                }),
            });
            m
        };
        let parse = |p: &str| {
            parsed.lock().unwrap().push(p.to_owned());
            Ok(skinned(if p.ends_with("_1.nif") { 2.0 } else { 0.0 }))
        };
        let pairs = WeightPairs::default();
        let heavy = load_weighted(&pairs, "meshes/a_1.nif", parse).unwrap();
        let thin = load_weighted(&pairs, "meshes/a_0.nif", parse).unwrap();
        assert_eq!(
            *parsed.lock().unwrap(),
            ["meshes/a_1.nif", "meshes/a_0.nif"]
        );
        let morph = |m: &Model| m.shapes[0].skin.as_ref().unwrap().vertices[0].morph[0];
        assert_eq!((morph(&heavy), heavy.weight_heavy), (-2.0, Some(true)));
        assert_eq!((morph(&thin), thin.weight_heavy), (2.0, Some(false)));
    }

    /// Streaming a model only rebuilds the actors when one of them wears
    /// it (clutter arriving leaves the palette alone).
    #[test]
    fn only_worn_models_touch_the_actors() {
        let r = ActorRecipe {
            parts: vec![crate::actor::ActorPart {
                model: "meshes/armor/a_1.nif".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(actors_wear([&r].into_iter(), "meshes/armor/a_1.nif"));
        assert!(!actors_wear([&r].into_iter(), "meshes/clutter/barrel.nif"));
        assert!(!actors_wear(std::iter::empty(), "meshes/armor/a_1.nif"));
    }

    /// The residency budget counts the skin stream too.
    #[test]
    fn skinned_shapes_count_their_skin_stream() {
        let skin = ShapeSkin {
            vertices: vec![bytemuck::Zeroable::zeroed(); 10],
            ..ShapeSkin::default()
        };
        assert_eq!(skin_stream_bytes(Some(&skin)), 440);
        assert_eq!(skin_stream_bytes(None), 0);
    }

    fn cache() -> AssetCache<u32> {
        AssetCache::new(1, |_: &str| Ok(7))
    }

    /// An unskinned part hangs from the skeleton node its model names (a
    /// shield's `SHIELD`) and follows it as it is posed.
    #[test]
    fn unskinned_parts_hang_from_their_node() {
        let mut skel = Skeleton::default();
        skel.index.insert("shield".into(), 3);
        assert_eq!(attached_node(Some("shield"), &skel), Some(3));
        assert_eq!(attached_node(Some("cuirassm"), &skel), None);
        assert_eq!(attached_node(None, &skel), None);
        let l = StaticLocal {
            local: Mat4::from_translation(Vec3::X),
            center: Vec3::ZERO,
            node: Some(3),
            node_xf: Mat4::from_translation(Vec3::new(0.0, 10.0, 100.0)),
            weapon: None,
            slot: 0,
            arrow: false,
            stowed_for: 0,
            bounds: None,
        };
        let mut item = DrawItem {
            mesh: MeshId(0),
            material: MaterialId(0),
            transform: Mat4::IDENTITY,
            blended: false,
            center: Vec3::ZERO,
            no_sort: false,
            emittance: None,
            water: None,
        };
        l.place(
            &mut item,
            Mat4::from_translation(Vec3::new(500.0, 0.0, 0.0)),
        );
        assert_eq!(
            item.transform.w_axis.truncate(),
            Vec3::new(501.0, 10.0, 100.0)
        );
        assert_eq!(item.center, Vec3::new(500.0, 10.0, 100.0));
    }

    /// A weapon hangs from its sheath node until drawn, then from the
    /// hand; its scabbard stays on the body.
    #[test]
    fn weapons_hang_sheathed_or_in_hand() {
        use crate::actor::WeaponAttach;
        let a = WeaponAttach::for_animation_type(1).expect("sword");
        assert_eq!(a.node(false, false), "weaponsword");
        assert_eq!(a.node(false, true), "weapon");
        assert_eq!(a.node(true, true), "weaponsword", "scabbard");
        let back = WeaponAttach::for_animation_type(6).expect("warhammer");
        assert_eq!(back.sheathed, "weaponback");
        let staff = WeaponAttach::for_animation_type(8).expect("staff");
        assert_eq!(staff.sheathed, "weaponstaff");
        // A bow is the second weapon, held in the left hand.
        let bow = WeaponAttach::for_animation_type(7).expect("bow");
        assert_eq!((bow.sheathed.as_str(), bow.slot), ("weaponbow", 1));
        assert_eq!(bow.node(false, true), "shield");
        assert_eq!((a.slot, back.slot), (0, 0));
        let crossbow = WeaponAttach::for_animation_type(9).expect("crossbow");
        assert_eq!((crossbow.drawn.as_str(), crossbow.slot), ("weapon", 1));
        assert_eq!(WeaponAttach::for_animation_type(0), None);
        // A left-hand sword shows only drawn, in the left hand.
        let left = WeaponAttach::left_hand(1).expect("left sword");
        assert!(left.hidden_sheathed());
        assert_eq!(left.node(false, true), "shield");
        assert_eq!(WeaponAttach::left_hand(5), None, "no two-handed left");
        let mut skel = Skeleton::default();
        skel.index.insert("weapon".into(), 4);
        skel.bones
            .insert("weapon".into(), Mat4::from_translation(Vec3::Z));
        assert_eq!(
            rest_node(Some("weapon"), &skel),
            (Some(4), Mat4::from_translation(Vec3::Z))
        );
        assert_eq!(
            rest_node(Some("weaponsword"), &skel),
            (None, Mat4::IDENTITY)
        );
    }

    #[test]
    fn texture_ready_but_not_uploaded_still_gets_its_waiter() {
        // The race: the texture finished loading but sits behind the upload
        // budget when a model using it becomes resident.
        let mut c = cache();
        c.request("textures/a.dds");
        c.wait_idle(T);
        assert!(c.get("textures/a.dds").ready().is_some());
        let mut w = TextureWaiters::default();
        assert!(w.wait_for(&mut c, "textures/a.dds", false, MaterialId(3)));
        assert_eq!(w.take("textures/a.dds"), [MaterialId(3)]);
    }

    #[test]
    fn pending_and_unknown_textures_get_waiters() {
        let mut c = cache();
        let mut w = TextureWaiters::default();
        // Unknown: requested now, so it waits.
        assert!(w.wait_for(&mut c, "textures/b.dds", false, MaterialId(1)));
        assert!(w.wait_for(&mut c, "textures/b.dds", false, MaterialId(1)));
        assert_eq!(w.take("textures/b.dds"), [MaterialId(1)], "no duplicates");
    }

    #[test]
    fn resident_failed_and_consumed_textures_do_not_wait() {
        let mut c: AssetCache<u32> = AssetCache::new(1, |p: &str| {
            if p.contains("bad") {
                Err("no".into())
            } else {
                Ok(1)
            }
        });
        let mut w = TextureWaiters::default();
        assert!(!w.wait_for(&mut c, "textures/up.dds", true, MaterialId(1)));
        c.request("textures/bad.dds");
        c.request("textures/gone.dds");
        c.wait_idle(T);
        c.take("textures/gone.dds");
        assert!(!w.wait_for(&mut c, "textures/bad.dds", false, MaterialId(1)));
        assert!(!w.wait_for(&mut c, "textures/gone.dds", false, MaterialId(1)));
        assert!(w.take("textures/bad.dds").is_empty());
    }

    #[test]
    fn forgotten_materials_stop_waiting() {
        let mut c = cache();
        let mut w = TextureWaiters::default();
        w.wait_for(&mut c, "textures/c.dds", false, MaterialId(1));
        w.wait_for(&mut c, "textures/c.dds", false, MaterialId(2));
        w.forget_material(MaterialId(1));
        assert_eq!(w.take("textures/c.dds"), [MaterialId(2)]);
    }

    #[test]
    fn distant_actors_are_not_reposed() {
        let at = Vec3::new(100.0, 0.0, 0.0);
        assert!(animated_at(at, None), "no view point: everything");
        assert!(animated_at(at, Some(Vec3::ZERO)));
        let far = Vec3::new(ANIMATION_DISTANCE + 1.0, 100.0, 0.0);
        assert!(!animated_at(far, Some(Vec3::new(0.0, 100.0, 0.0))));
        let edge = Vec3::new(ANIMATION_DISTANCE, 0.0, 0.0);
        assert!(animated_at(edge, Some(Vec3::ZERO)));
    }

    /// An actor removed and added back in one frame (a death) keeps its
    /// skeleton; one gone for good has it forgotten.
    #[test]
    fn a_redrawn_actor_keeps_its_skeleton() {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let actor = |key: &str| Instance {
            alternate: None,
            water: None,
            model: key.into(),
            transform: Mat4::IDENTITY,
            emittance: None,
            actor: Some(Arc::new(ActorRecipe {
                skeleton: "meshes/s.nif".into(),
                ..Default::default()
            })),
            still: false,
        };
        scene.add_instances([actor("a")]);
        scene.skeletons.wait_idle(T);
        let loaded = |s: &Scene| !matches!(s.skeletons.get("meshes/s.nif"), AssetState::Unknown);
        assert!(loaded(&scene));
        scene.retain_instances(|_, _| false);
        assert!(loaded(&scene), "not forgotten before the frame's adds");
        scene.add_instances([actor("a")]);
        scene.forget_unused_rigs();
        assert!(loaded(&scene), "kept for the redrawn actor");
        scene.retain_instances(|_, _| false);
        scene.forget_unused_rigs();
        assert!(!loaded(&scene), "forgotten");
    }

    /// The actor the player's replaces stays until the new face map is up.
    #[test]
    fn an_actor_waits_for_its_painted_face() {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let part = crate::ActorPart {
            textures: vec![(6, crate::face_tint::path(&[]))],
            model: "meshes/gone.nif".into(),
            ..Default::default()
        };
        let recipe = ActorRecipe {
            parts: vec![part],
            ..Default::default()
        };
        scene.actor_ready(&recipe);
        scene.models.wait_idle(T);
        scene.textures.wait_idle(T);
        assert!(!scene.actor_ready(&recipe), "painted but not uploaded");
    }

    #[test]
    fn placed_emittance_sources_are_listed_once() {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let at = |x: f32, emittance| Instance {
            emittance,
            ..Instance::new("meshes/house.nif", Mat4::from_translation(Vec3::X * x))
        };
        scene.add_instances([at(0.0, Some(7)), at(1.0, Some(7)), at(2.0, None)]);
        scene.add_instances([at(3.0, Some(9))]);
        let mut s = scene.emittance_sources();
        s.sort_unstable();
        assert_eq!(s, [7, 9]);
        scene.retain_instances(|_, m| m.w_axis.x < 2.5);
        assert_eq!(scene.emittance_sources(), [7]);
    }

    /// Instances with alternate textures draw a variant of their model,
    /// one per distinct set (shared by the instances that have it), known
    /// until the last of them goes.
    #[test]
    fn alternate_textures_name_a_variant_per_set() {
        use crate::alternate::{AlternateTextures, ShapeTextureSet};
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let alt = |diffuse: &str| {
            let mut textures: [Option<String>; 8] = Default::default();
            textures[0] = Some(diffuse.to_owned());
            Arc::new(AlternateTextures {
                sets: vec![ShapeTextureSet {
                    shape: "RockSkirt".into(),
                    index: 1,
                    textures,
                    no_specular: false,
                }],
                ..Default::default()
            })
        };
        let at = |x: f32, a: Option<Arc<AlternateTextures>>| Instance {
            alternate: a,
            ..Instance::new(
                "Meshes\\Landscape\\Trim.nif",
                Mat4::from_translation(Vec3::X * x),
            )
        };
        let empty = Arc::new(AlternateTextures::default());
        scene.add_instances([
            at(0.0, Some(alt("textures/a.dds"))),
            at(1.0, Some(alt("textures/a.dds"))),
            at(2.0, Some(alt("textures/b.dds"))),
            at(3.0, None),
            at(4.0, Some(empty)),
        ]);
        let variants: Vec<Option<&str>> = scene
            .instances
            .iter()
            .map(|p| p.variant.as_deref())
            .collect();
        assert_eq!(scene.instance_variants.len(), 2);
        assert_eq!(variants[0], variants[1], "one variant per set");
        assert_ne!(variants[0], variants[2]);
        assert_eq!(variants[3], None);
        assert_eq!(variants[4], None, "no sets: the plain model");
        for (k, (base, _)) in &scene.instance_variants {
            assert_eq!(base, "meshes/landscape/trim.nif");
            assert!(k.starts_with("meshes/landscape/trim.nif#"), "{k}");
        }
        // Removal matches by the model, as for any instance.
        let mut seen = Vec::new();
        scene.retain_instances(|k, m| {
            seen.push(k.to_owned());
            m.w_axis.x < 1.5
        });
        assert!(seen.iter().all(|k| k == "meshes/landscape/trim.nif"));
        assert_eq!(
            scene.instance_variants.len(),
            1,
            "b's variant is no longer wanted"
        );
        scene.retain_instances(|_, _| false);
        assert!(scene.instance_variants.is_empty());
    }

    #[test]
    fn moving_instances_are_replaced_by_id_and_count_in_the_bounds() {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        scene.model_bounds.insert(
            "meshes/a.nif".into(),
            Aabb {
                min: Vec3::splat(-1.0),
                max: Vec3::splat(1.0),
            },
        );
        assert!(scene.bounds().is_none());
        scene.set_moving(7, "Meshes\\A.nif", Mat4::from_translation(Vec3::X * 10.0));
        let b = scene.bounds().expect("one instance");
        assert_eq!(b.min.x, 9.0);
        // Moving the same id again replaces it.
        scene.set_moving(7, "meshes/a.nif", Mat4::from_translation(Vec3::X * 20.0));
        assert_eq!(scene.moving_count(), 1);
        assert_eq!(scene.bounds().expect("moved").min.x, 19.0);
        scene.set_moving(8, "meshes/a.nif", Mat4::IDENTITY);
        assert_eq!(scene.moving_count(), 2);
        scene.remove_moving(7);
        scene.remove_moving(99);
        assert_eq!(scene.moving_count(), 1);
        assert_eq!(scene.bounds().expect("left").min.x, -1.0);
    }

    #[test]
    fn glow_is_bound_only_with_the_glow_flag() {
        let mut m = Material::default();
        m.textures.diffuse = Some("textures/d.dds".into());
        m.textures.glow = Some("textures/g.dds".into());
        assert_eq!(bound_textures(&m), ["textures/d.dds"]);
        m.glow_map = true;
        assert_eq!(bound_textures(&m), ["textures/d.dds", "textures/g.dds"]);
    }

    /// A two-node skeleton (root, head 100 units up), lowercase names.
    fn head_skeleton() -> Arc<Skeleton> {
        let node = |name: &str, parent, z: f32| crate::skin::SkeletonNode {
            name: name.into(),
            parent,
            local: Mat4::from_translation(Vec3::new(0.0, 0.0, z)),
        };
        let nodes = vec![
            node("npc root [root]", None, 0.0),
            node("npc head [head]", Some(0), 100.0),
        ];
        let index = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.name.clone(), i))
            .collect();
        Arc::new(Skeleton {
            bones: HashMap::new(),
            nodes,
            index,
        })
    }

    /// Puts posed actors `keys` in a scene, each one palette entry for
    /// its head (and one more for its severed head when `cut`).
    fn posed_scene(keys: &[&str], cut: bool) -> Scene {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let skeleton = head_skeleton();
        let head = PaletteBone {
            node: Some(1),
            fallback: Mat4::IDENTITY,
            bind: Mat4::IDENTITY,
        };
        for (i, key) in keys.iter().enumerate() {
            let n = 1 + usize::from(cut);
            scene.posed_index.insert((*key).to_owned(), i);
            scene.posed.push(PosedActor {
                key: (*key).to_owned(),
                skinned: 0..0,
                statics: 0..0,
                transform: Mat4::from_translation(Vec3::new(i as f32 * 1000.0, 0.0, 0.0)),
                skeleton: Arc::clone(&skeleton),
                rig: None,
                project: None,
                clips: HashMap::new(),
                bones: vec![head],
                position: Vec3::ZERO,
                range: i * n..i * n + n,
                head_bones: if cut { vec![head] } else { Vec::new() },
                dead: true,
                pose: Vec::new(),
            });
        }
        scene.pose_palette(true);
        scene
    }

    fn at(m: &Mat4) -> Vec3 {
        m.w_axis.truncate()
    }

    /// One skinned shape for each posed actor, its box a 10 unit cube
    /// about the bone.
    fn give_shapes(scene: &mut Scene) {
        let cube = Aabb {
            min: Vec3::splat(-5.0),
            max: Vec3::splat(5.0),
        };
        for (i, a) in scene.posed.iter_mut().enumerate() {
            a.skinned = i..i + 1;
            scene.actor_skinned.push(SkinnedItem {
                mesh: MeshId(i as u32),
                material: MaterialId(0),
                transform: a.transform,
                palette: a.range.start as u32,
                morph: 0.0,
                tint: ActorTint::default(),
                ranges: std::iter::once(0..3).collect(),
                blended: false,
                center: a.transform.w_axis.truncate(),
            });
            let boxes: Arc<[Option<Aabb>]> = Arc::from(vec![Some(cube)]);
            scene.skinned_boxes.push(Some(boxes));
            scene.skinned_bounds.push(None);
        }
        scene.pose_palette(true);
    }

    fn drawn(plan: &FramePlan) -> Vec<u32> {
        let mut out: Vec<u32> = plan.skinned.iter().map(|b| b.mesh.0).collect();
        out.sort_unstable();
        out
    }

    /// Actors 1000 units apart along +X: from between the first two,
    /// looking on, the first is behind; a ragdoll carried back comes into
    /// view though its actor's place is not in it. The view model is
    /// drawn wherever it is.
    #[test]
    fn a_camera_leaves_out_the_actors_it_cannot_see() {
        let mut scene = posed_scene(&["a", "b", "c"], false);
        give_shapes(&mut scene);
        let camera = crate::FlyCamera {
            position: Vec3::new(500.0, 0.0, 100.0),
            ..crate::FlyCamera::default()
        };
        let seen = |s: &Scene| drawn(&s.frame_plan_seen(&camera, 1.0));
        assert_eq!(seen(&scene), [1, 2]);
        assert_eq!(drawn(&scene.frame_plan(camera.position)), [0, 1, 2]);
        let names: Arc<[String]> = vec!["npc head [head]".to_owned()].into();
        scene.set_ragdoll(
            "a",
            Some(BonePose {
                names,
                bones: vec![Mat4::from_translation(Vec3::new(1500.0, 0.0, 100.0))],
            }),
        );
        scene.pose_palette(false);
        assert_eq!(seen(&scene), [0, 1, 2], "the fallen bones are ahead");
        let shadows = crate::SunShadows {
            settings: crate::ShadowSettings::default(),
            // Low, from behind the eye.
            to_sun: Vec3::new(-1.0, 0.0, 0.2).normalize(),
        };
        let cast = |s: &Scene| {
            let mut plan = s.frame_plan_seen(&camera, 1.0);
            s.add_sun_shadows(&mut plan, &shadows, &camera, 1.0);
            let maps = plan.shadows.maps.iter();
            maps.map(|m| {
                let mut of: Vec<u32> = m.skinned.iter().map(|b| b.mesh.0).collect();
                of.sort_unstable();
                of
            })
            .collect::<Vec<_>>()
        };
        scene.set_ragdoll("a", None);
        scene.pose_palette(true);
        assert_eq!(seen(&scene), [1, 2]);
        let none = Vec::new();
        assert_eq!(cast(&scene), [vec![0, 1, 2], none.clone()], "from behind");
        scene.view_model = Some((0..1, 0..0));
        assert_eq!(cast(&scene), [vec![1, 2], none], "not the view model");
        scene.pose_palette(true);
        let plan = scene.frame_plan_seen(&camera, 1.0);
        assert_eq!(plan.view_model.skinned.len(), 1, "kept whole");
        assert_eq!(drawn(&plan), [1, 2]);
    }

    /// A placed object behind the eye is left out, its box taken where
    /// the instance stands.
    #[test]
    fn a_camera_leaves_out_the_objects_it_cannot_see() {
        let mut scene = Scene::new(Arc::new(Vfs::builder().build().unwrap()), 1);
        let shape = ResidentShape {
            mesh: MeshId(0),
            material: MaterialId(0),
            local: Mat4::IDENTITY,
            blended: false,
            no_sort: false,
            center: Vec3::ZERO,
            textures: Vec::new(),
            skin: None,
            body: None,
            index_count: 3,
            heavy: None,
            source: Arc::new(Material::default()),
            name: None,
            index: 0,
            nodes: Arc::from(Vec::new()),
            hangs_from: None,
            scabbard: false,
            arrow: false,
            block: 0,
            effect: false,
            local_center: Vec3::ZERO,
            bounds: Some(Aabb {
                min: Vec3::splat(-5.0),
                max: Vec3::splat(5.0),
            }),
            bone_boxes: None,
        };
        scene.resident.insert("a.nif".into(), vec![shape]);
        let at = |x| Instance::new("a.nif", Mat4::from_translation(Vec3::X * x));
        scene.add_instances([at(500.0), at(-500.0)]);
        scene.set_moving(1, "a.nif", Mat4::from_translation(Vec3::X * -900.0));
        let camera = crate::FlyCamera::default();
        let plan = scene.frame_plan_seen(&camera, 1.0);
        assert_eq!(plan.instances.len(), 1);
        assert_eq!(plan.instances[0].model[3][0], 500.0);
        assert_eq!(scene.frame_plan(camera.position).instances.len(), 3);
        let mut plan = plan;
        let shadows = crate::SunShadows {
            settings: crate::ShadowSettings::default(),
            // Low, from behind the eye.
            to_sun: Vec3::new(-1.0, 0.0, 0.2).normalize(),
        };
        scene.add_sun_shadows(&mut plan, &shadows, &camera, 1.0);
        let maps = &plan.shadows.maps;
        assert_eq!(maps[0].opaque[0].instances, 1..4, "the ones behind cast");
        assert!(maps[1].opaque.is_empty(), "the near map has them");
        assert_eq!(plan.instances.len(), 1 + 3);
        assert_eq!(
            scene.map_plan(camera.position).instances.len(),
            3,
            "from above"
        );
    }

    /// A ragdoll that moves re-poses its own actor alone, its bones
    /// found by name once.
    #[test]
    fn a_moving_ragdoll_reposes_only_its_actor() {
        let mut scene = posed_scene(&["a", "b", "c"], false);
        assert_eq!(scene.palette.len(), 3);
        // Palettes are in the frame the actor is drawn in.
        assert_eq!(at(&scene.palette[1]), Vec3::new(0.0, 0.0, 100.0));
        assert!(scene.pose_palette(false).is_empty(), "nothing moved");
        let names: Arc<[String]> = vec!["npc head [head]".to_owned()].into();
        let fallen = Mat4::from_translation(Vec3::new(1050.0, 0.0, 10.0));
        scene.set_ragdoll(
            "b",
            Some(BonePose {
                names: Arc::clone(&names),
                bones: vec![fallen],
            }),
        );
        assert_eq!(scene.pose_palette(false), vec![1..2]);
        assert_eq!(scene.stats.actors_posed, 1);
        assert_eq!(at(&scene.palette[1]), Vec3::new(50.0, 0.0, 10.0));
        assert_eq!(at(&scene.palette[0]), Vec3::new(0.0, 0.0, 100.0));
        // The same names again: no matching anew, the new place taken.
        let matched = scene.ragdolls["b"].matched;
        let rolled = Mat4::from_translation(Vec3::new(1060.0, 0.0, 10.0));
        scene.set_ragdoll(
            "b",
            Some(BonePose {
                names,
                bones: vec![rolled],
            }),
        );
        assert_eq!(scene.pose_palette(false), vec![1..2]);
        assert_eq!(scene.ragdolls["b"].matched, matched);
        assert_eq!(at(&scene.palette[1]), Vec3::new(60.0, 0.0, 10.0));
        // Its last pose, in the world, for the ragdoll it gets next.
        let pose = scene.actor_pose("b").unwrap();
        assert_eq!(
            at(&pose.get("npc head [head]").unwrap()),
            Vec3::new(1060.0, 0.0, 10.0)
        );
        assert!(scene.actor_pose("nobody").is_none());
    }

    /// A severed head is drawn where its body puts it, posed as it was
    /// cut; with none, its shapes are not drawn.
    #[test]
    fn a_severed_head_follows_its_body() {
        let mut scene = posed_scene(&["a"], true);
        assert_eq!(scene.palette[1], Mat4::ZERO, "no head cut yet");
        let cut = scene.sever_head("a", "npc head [head]").unwrap();
        assert_eq!(at(&cut), Vec3::new(0.0, 0.0, 100.0));
        assert!(scene.sever_head("a", "no such node").is_none());
        let rolled = Mat4::from_translation(Vec3::new(40.0, 5.0, 8.0));
        scene.set_severed_head("a", Some(rolled));
        assert_eq!(scene.pose_palette(false), vec![0..2]);
        // The body's head stays (its shapes there are the neck's), the
        // severed one is where the body lies.
        assert_eq!(at(&scene.palette[0]), Vec3::new(0.0, 0.0, 100.0));
        assert_eq!(at(&scene.palette[1]), Vec3::new(40.0, 5.0, 8.0));
        scene.set_severed_head("a", None);
        scene.pose_palette(false);
        assert_eq!(scene.palette[1], Mat4::ZERO);
    }

    /// While the clips of a new state load, the actor keeps the pose it
    /// was drawn in instead of falling to its rest clip (#290).
    #[test]
    fn a_clip_still_loading_holds_the_last_pose() {
        let mut scene = posed_scene(&["a"], false);
        let skeleton = head_skeleton();
        // The arm of a two-bone rig stands in for the head: it turns a
        // quarter over the clip, the rest clip starting unturned.
        let (hk, clip) = crate::anim::tests::files();
        let mut nif = (*skeleton).clone();
        nif.nodes[0].name = "root".into();
        nif.nodes[1].name = "arm".into();
        nif.index = [("root".to_owned(), 0), ("arm".to_owned(), 1)].into();
        let a = &mut scene.posed[0];
        a.rig = crate::anim::Rig::new(&nif, hk, Arc::clone(&clip), "a");
        a.skeleton = Arc::new(nif);
        a.clips.insert(0, clip);
        a.dead = false;
        let mix = |animation| {
            Some(ClipMix::new(&[ClipSample {
                animation,
                time: 1.0,
                weight: 1.0,
                raw_weight: 1.0,
                mask: None,
                paced: false,
                mirrored: false,
            }]))
        };
        scene.set_actor_motion("a", Mat4::IDENTITY, mix(0));
        scene.pose_palette(false);
        let turned = scene.posed[0].pose[1];
        assert!(turned.x_axis.y > 0.9, "a quarter turn: {turned:?}");
        // Clip 1 is not there yet.
        scene.set_actor_motion("a", Mat4::IDENTITY, mix(1));
        scene.pose_palette(false);
        assert_eq!(scene.posed[0].pose[1], turned);
    }

    #[test]
    fn a_pose_is_loading_when_its_weight_is() {
        let sample = |animation, weight| ClipSample {
            animation,
            time: 0.0,
            weight,
            raw_weight: weight,
            mask: None,
            paced: false,
            mirrored: false,
        };
        let loading = |clips: &[ClipSample]| mostly_loading(clips, |i| i == 0, |i| i == 9);
        assert!(!loading(&[sample(0, 1.0)]));
        assert!(loading(&[sample(1, 1.0)]));
        // A blend mostly there is posed; one mostly missing is not.
        assert!(!loading(&[sample(0, 0.7), sample(1, 0.3)]));
        assert!(loading(&[sample(0, 0.0), sample(1, 1.0)]));
        // An additive clip alone is no pose.
        assert!(loading(&[sample(1, 1.0), sample(9, 1.0)]));
        assert!(!loading(&[]));
    }

    #[test]
    fn environment_and_height_maps_are_bound_by_their_shader_types() {
        let mut m = Material::default();
        m.textures.diffuse = Some("textures/d.dds".into());
        m.textures.height = Some("textures/h.dds".into());
        m.textures.envmap = Some("textures/cube.dds".into());
        m.textures.env_mask = Some("textures/m.dds".into());
        assert_eq!(bound_textures(&m), ["textures/d.dds"]);
        m.shader_type = crate::material::SHADER_ENVMAP;
        assert_eq!(
            bound_textures(&m),
            ["textures/d.dds", "textures/cube.dds", "textures/m.dds"]
        );
        m.shader_type = crate::material::SHADER_PARALLAX;
        assert_eq!(bound_textures(&m), ["textures/d.dds", "textures/h.dds"]);
    }
}
