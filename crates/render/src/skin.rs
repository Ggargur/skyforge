//! Skinned shapes and skeletons: what GPU skinning needs from the NIFs.
//!
//! # Binding
//!
//! A skinned shape (`NiSkinInstance` / `BSDismemberSkinInstance`) names its
//! bones by node; `NiSkinData` gives one transform per bone that takes a
//! vertex from the shape into that bone's space at bind time. With the bone
//! placed at `B` (bone → model root), the vertex lands at
//! `sum_i w_i * B_i * S_i * p`. Measured over vanilla body and armor NIFs,
//! with `B` the bone nodes the NIF itself carries this reproduces the shape
//! where its own node transform puts it (`tests/it/skinning_real.rs`),
//! so the shape's node transform and `NiSkinData`'s overall skin transform
//! are not applied on top. An actor's palette takes `B` from its skeleton
//! (bones matched by name, case-insensitively) and falls back to the NIF's
//! own node for bones the skeleton lacks.
//!
//! In SSE files the packed vertex data's bone indices already index the
//! skin instance's bone list: skinning with them as they are reproduces
//! the shapes (see `tests/it/skinning_real.rs`), although most partitions' own
//! bone palettes are not the identity (29246 of 37123 vanilla ones are
//! not), so the partition palettes are not applied on top. Legacy shapes
//! without packed weights take them from `NiSkinData` (the four heaviest
//! per vertex).
//!
//! # Placed skinned shapes
//!
//! A reference draws its model's skinned shapes still, without a palette.
//! Where the bones put them is still the bones' business, not the shape
//! node's: the hanging banners (`citybannerwhiterun01insidetall.nif`)
//! lean their bones 37 degrees from the frame the vertices are in, and the
//! node transform alone threw them across the room (#386). So when each
//! skinned shape of a model has bones that agree on one transform, the
//! loaded shapes take theirs in place of their nodes'
//! ([`ShapeSkin::rest_placement`]). A model with a shape whose bones
//! differ keeps the node transforms, all of them, so that its pieces stay
//! together: it needs posing vertex by vertex, not done yet.
//!
//! # Partitions and slots
//!
//! `BSDismemberSkinInstance` gives every skin partition a body part;
//! [`slot_bit`] maps it to a biped slot and [`visible_ranges`] drops the
//! partitions whose slot another worn item covers. The mapping (`n`,
//! `100 + n` and `200 + n` all mean slot `n` for `n` in 30..=61) is
//! inferred from nif.xml's `BSDismemberBodyPartType` names and vanilla
//! data (hair is 131 on hair meshes, the head 230 and 130); unverified.
//!
//! # Weight morph
//!
//! Addons with the weight slider ship `_0` (thin) and `_1` (heavy) NIFs
//! with the same vertices; [`weight_sibling`] names the other one and the
//! renderer morphs between them per actor ([`morph_factor`]): positions
//! blend linearly, normals and tangents blend and are renormalised (the
//! bitangent sign stays the loaded file's). TODO(unverified): that the
//! original blends normals this way rather than recomputing them.
//!
//! # Drawing (viewer choices, unverified against the original)
//!
//! Skinned draws run after static opaque geometry and before blended
//! geometry. Hair colour multiplies the diffuse texture by the actor's
//! hair colour (`HCLF`, for heads built from head parts) or else the
//! `HairTint` shader colour the FaceGen NIF carries.
//!
//! Skin takes a tint blended over the diffuse map with the overlay blend
//! ([`crate::material::overlay`], gamma space): a FaceGen head (shader
//! type 4) uses its baked face tint map (texture slot 6, per NPC, which
//! already contains the skin tone), bodies, hands, feet (type 5) and head
//! parts (type 4 without a tint map) use the NPC's skin tone (`QNAM`, 0.5
//! grey in creatures: neutral; all zero: unset). The NIF's own skin tint
//! colour is ignored: 750 of the 1631 vanilla type 5 shapes carry a
//! non-white one, and it equals the NPC's `QNAM` there (baked by the
//! FaceGen export), so the actor's tone already covers it. Overlay rather
//! than multiply because vanilla skin maps and tints are both dark; see
//! the function for the numbers. Face shapes then scale the result by
//! their detail map (slot 3) relative to the shipped blank one, whose
//! constant value is (66, 65, 66)/255 (see
//! [`crate::material::Material::face_detail_texture`]). Both blends work
//! on gamma values in either shading space. Unverified against the
//! original.
//!
//! Skin with model-space normals takes its specular mask from texture slot
//! 7 (red channel); without that texture it has no specular at all (the
//! vanilla female hands have none, and a full mask drew bright specks). An
//! actor's scale is the reference scale times `NAM6` height times the
//! race's height for its sex.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use sky_nif::{Mesh, NiNode, NiSkinData, NiSkinInstance, NiSkinPartition, Nif};

use crate::mesh::{Aabb, transform_to_mat4};

/// Per-vertex skinning data (second vertex stream of skinned meshes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkinVertex {
    /// Indices into the shape's bone list.
    pub bones: [u8; 4],
    /// Weights, summing to 1 (all zero: the vertex follows bone 0).
    pub weights: [f32; 4],
    /// Offset to the weight sibling's position (zero without one).
    pub morph: [f32; 3],
    /// Offsets to the sibling's normal and tangent, halved and packed as
    /// snorm16 pairs: `(n.x, n.y)`, `(n.z, t.x)`, `(t.y, t.z)` (one vertex
    /// attribute; the pipeline is at the 16-attribute limit).
    pub morph_dirs: [u32; 3],
}

/// What a weight morph reads of one vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
}

/// Two values in -2..=2 (a difference of unit vectors) as one snorm16 pair.
fn pack_dirs(a: f32, b: f32) -> u32 {
    let q = |x: f32| ((x * 0.5).clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 as u32;
    q(a) | (q(b) << 16)
}

fn unpack_dirs(p: u32) -> (f32, f32) {
    let f = |x: u32| (x as u16 as i16 as f32 / 32767.0).max(-1.0) * 2.0;
    (f(p & 0xffff), f(p >> 16))
}

impl SkinVertex {
    /// Attributes at shader locations 9..=11 and 15.
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        9 => Uint8x4,
        10 => Float32x4,
        11 => Float32x3,
        15 => Uint32x3,
    ];

    /// The normal and tangent offsets toward the weight sibling.
    pub fn morph_directions(&self) -> (Vec3, Vec3) {
        let (nx, ny) = unpack_dirs(self.morph_dirs[0]);
        let (nz, tx) = unpack_dirs(self.morph_dirs[1]);
        let (ty, tz) = unpack_dirs(self.morph_dirs[2]);
        (Vec3::new(nx, ny, nz), Vec3::new(tx, ty, tz))
    }

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<SkinVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One dismemberment partition: its body part and its triangles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinPartitionRange {
    pub body_part: u16,
    /// Range in the packed index buffer (indices, not triangles).
    pub indices: Range<u32>,
}

/// How far apart, in units, the bones of a shape may put a corner of its
/// box and still count as agreeing ([`ShapeSkin::rest_placement`]). Ours:
/// vanilla's hanging banners agree within 0.1.
pub const RIGID_TOLERANCE: f32 = 1.0;

/// Everything needed to skin one shape.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeSkin {
    /// Bone names, lowercase, in skin-instance order.
    pub bones: Vec<String>,
    /// `NiSkinData` per-bone transforms (shape → bone at bind).
    pub bind: Vec<Mat4>,
    /// The NIF's own bone nodes (bone → model root), the fallback pose.
    pub rest: Vec<Mat4>,
    /// Empty without dismemberment data.
    pub partitions: Vec<SkinPartitionRange>,
    pub vertices: Vec<SkinVertex>,
}

impl ShapeSkin {
    /// Reads the skin of `mesh`; `None` when it is not skinned or its skin
    /// blocks are missing. `index_count` is the packed index count, which
    /// the partition ranges must add up to (else they are dropped).
    pub fn from_nif(nif: &Nif, mesh: &Mesh, index_count: usize) -> Option<ShapeSkin> {
        let inst = nif.get_ref::<NiSkinInstance>(mesh.skin)?;
        let data = nif.get_ref::<NiSkinData>(inst.data)?;
        let mut bones = Vec::with_capacity(inst.bones.len());
        let mut rest = Vec::with_capacity(inst.bones.len());
        for b in &inst.bones {
            let name = b
                .and_then(|i| nif.get::<NiNode>(i))
                .and_then(|n| n.av.name())
                .unwrap_or_default();
            bones.push(name.to_ascii_lowercase());
            let tf = b.and_then(|i| nif.transform_of(i)).unwrap_or_default();
            rest.push(transform_to_mat4(&tf));
        }
        let bind: Vec<Mat4> = (0..bones.len())
            .map(|i| {
                data.bones
                    .get(i)
                    .map_or(Mat4::IDENTITY, |b| transform_to_mat4(&b.skin_transform))
            })
            .collect();
        let n = mesh.positions.len();
        let vertices = if mesh.bone_weights.len() == n && mesh.bone_indices.len() == n {
            mesh.bone_indices
                .iter()
                .zip(&mesh.bone_weights)
                .map(|(&b, &w)| skin_vertex(b, w))
                .collect()
        } else {
            weights_from_data(data, n)
        };
        let partitions = nif
            .get_ref::<NiSkinPartition>(inst.skin_partition)
            .zip(inst.dismember_partitions.as_ref())
            .map(|(p, parts)| {
                let counts = p.partitions.iter().map(|q| q.global_triangles().len() * 3);
                partition_ranges(parts.iter().map(|b| b.body_part), counts, index_count)
            })
            .unwrap_or_default();
        Some(ShapeSkin {
            bones,
            bind,
            rest,
            partitions,
            vertices,
        })
    }

    /// The model-space transform the NIF's own bone nodes put the whole
    /// shape through (`bone node * NiSkinData`), when every bone a vertex
    /// weighs on agrees on it within [`RIGID_TOLERANCE`] over `bounds`
    /// (the shape's own box). `None` when they differ (the shape is bent),
    /// when the skin is unusable, and for shapes on an actor's skeleton,
    /// whose pose the actor gives.
    pub fn rest_placement(&self, bounds: &Aabb) -> Option<Mat4> {
        if self.bones.iter().any(|b| b.starts_with("npc ")) {
            return None;
        }
        let mut used = [false; 256];
        for v in &self.vertices {
            for (b, w) in v.bones.iter().zip(v.weights) {
                used[usize::from(*b)] |= w > 0.0;
            }
        }
        let corners = (0..8).map(|i| {
            Vec3::select(
                glam::BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0),
                bounds.max,
                bounds.min,
            )
        });
        let mut first: Option<Mat4> = None;
        for (b, _) in used.iter().enumerate().filter(|(_, u)| **u) {
            let m = *self.rest.get(b)? * *self.bind.get(b)?;
            let f = *first.get_or_insert(m);
            let agrees = corners
                .clone()
                .all(|c| m.transform_point3(c).distance(f.transform_point3(c)) <= RIGID_TOLERANCE);
            if !m.is_finite() || !agrees {
                return None;
            }
        }
        first
    }

    /// Sets each vertex's morph to `other - this` when both have the same
    /// vertex count; returns whether it did.
    pub fn set_morph(&mut self, this: &[MorphVertex], other: &[MorphVertex]) -> bool {
        if this.len() != other.len() || this.len() != self.vertices.len() {
            return false;
        }
        for ((v, a), b) in self.vertices.iter_mut().zip(this).zip(other) {
            v.morph = (b.position - a.position).to_array();
            let n = b.normal - a.normal;
            let t = b.tangent - a.tangent;
            v.morph_dirs = [
                pack_dirs(n.x, n.y),
                pack_dirs(n.z, t.x),
                pack_dirs(t.y, t.z),
            ];
        }
        true
    }
}

/// Normalised weights (zero bones dropped to weight 0).
fn skin_vertex(bones: [u8; 4], weights: [f32; 4]) -> SkinVertex {
    let w = weights.map(|x| if x.is_finite() && x > 0.0 { x } else { 0.0 });
    let sum: f32 = w.iter().sum();
    SkinVertex {
        bones,
        weights: if sum > 0.0 { w.map(|x| x / sum) } else { w },
        morph: [0.0; 3],
        morph_dirs: [0; 3],
    }
}

/// Per-vertex four heaviest influences from `NiSkinData`'s per-bone lists.
fn weights_from_data(data: &NiSkinData, n: usize) -> Vec<SkinVertex> {
    let mut all: Vec<Vec<(u8, f32)>> = vec![Vec::new(); n];
    for (b, bone) in data.bones.iter().enumerate() {
        let Ok(b) = u8::try_from(b) else { break };
        for &(v, w) in &bone.vertex_weights {
            if let Some(list) = all.get_mut(usize::from(v)) {
                list.push((b, w));
            }
        }
    }
    all.into_iter()
        .map(|mut l| {
            l.sort_by(|a, b| b.1.total_cmp(&a.1));
            let (mut bones, mut weights) = ([0u8; 4], [0f32; 4]);
            for (i, (b, w)) in l.into_iter().take(4).enumerate() {
                bones[i] = b;
                weights[i] = w;
            }
            skin_vertex(bones, weights)
        })
        .collect()
}

/// Index ranges of consecutive partitions; empty when the counts do not
/// add up to `total` (some triangles were dropped while packing).
pub fn partition_ranges(
    body_parts: impl IntoIterator<Item = u16>,
    index_counts: impl IntoIterator<Item = usize>,
    total: usize,
) -> Vec<SkinPartitionRange> {
    let mut out = Vec::new();
    let mut at = 0u32;
    for (body_part, count) in body_parts.into_iter().zip(index_counts) {
        let end = at + count as u32;
        out.push(SkinPartitionRange {
            body_part,
            indices: at..end,
        });
        at = end;
    }
    if at as usize == total {
        out
    } else {
        Vec::new()
    }
}

/// Biped slot bit (`1 << (slot - 30)`) of a dismemberment body part; see
/// the module docs. `None` for parts that are no slot.
pub fn slot_bit(body_part: u16) -> Option<u32> {
    let slot = match body_part {
        30..=61 => body_part,
        130..=161 => body_part - 100,
        230..=261 => body_part - 200,
        _ => return None,
    };
    Some(1 << (slot - 30))
}

/// Whether the dismemberment body part goes with a severed head: the
/// "section" parts 130 to 199 (on the vanilla heads 130 the head, 131
/// the hair, 141 long hair, 142 circlet, 143 the ears, 150 the severed
/// head's blood cap), while 230 (the neck of a head mesh) and the rest
/// stay with the body. Inferred from nif.xml's `BSDismemberBodyPartType`
/// names (`SBP_130_HEAD`, `SBP_150_DECAPITATEDHEAD`, `SBP_230_HEAD`) and
/// the vanilla meshes (`malehead.nif`: 230, 130, 143;
/// `decapitatedheadgorehumanoidmale_1.nif`: 150;
/// `decapitatedneck_1.nif`: 51); unverified against the original.
pub fn severed_with_head(body_part: u16) -> bool {
    (130..200).contains(&body_part)
}

/// Which side of a cut a draw shows ([`section_ranges`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// What stays on the body.
    Body,
    /// What goes with the severed head.
    Head,
}

/// [`visible_ranges`] of one side of a beheading: the partitions that
/// go with the head ([`severed_with_head`]) or the others. A shape
/// without partitions goes with the head when its part is a head part
/// (`head_part`: eyes, mouth, brows), else stays with the body.
pub fn section_ranges(
    skin: &ShapeSkin,
    index_count: u32,
    hidden_slots: u32,
    section: Section,
    head_part: bool,
) -> Vec<Range<u32>> {
    let want_head = section == Section::Head;
    if skin.partitions.is_empty() {
        return if head_part == want_head {
            std::iter::once(0..index_count).collect()
        } else {
            Vec::new()
        };
    }
    let mut out: Vec<Range<u32>> = Vec::new();
    for p in &skin.partitions {
        if severed_with_head(p.body_part) != want_head
            || slot_bit(p.body_part).is_some_and(|b| b & hidden_slots != 0)
        {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == p.indices.start => last.end = p.indices.end,
            _ => out.push(p.indices.clone()),
        }
    }
    out
}

/// Index ranges to draw: every partition whose slot is not in
/// `hidden_slots`, adjacent ranges merged; the whole buffer when the shape
/// has no partition data.
pub fn visible_ranges(skin: &ShapeSkin, index_count: u32, hidden_slots: u32) -> Vec<Range<u32>> {
    if skin.partitions.is_empty() {
        return std::iter::once(0..index_count).collect();
    }
    let mut out: Vec<Range<u32>> = Vec::new();
    for p in &skin.partitions {
        if slot_bit(p.body_part).is_some_and(|b| b & hidden_slots != 0) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == p.indices.start => last.end = p.indices.end,
            _ => out.push(p.indices.clone()),
        }
    }
    out
}

/// One node of a skeleton NIF.
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletonNode {
    /// Lowercase name (empty for unnamed nodes).
    pub name: String,
    /// Index of the parent node (parents come first); `None` for roots.
    pub parent: Option<usize>,
    /// Node → parent transform.
    pub local: Mat4,
}

/// A skeleton NIF: its node tree, and bone name → bone-to-root transform
/// in the rest pose.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skeleton {
    pub bones: HashMap<String, Mat4>,
    /// Every node at its first path from the root, parents first.
    pub nodes: Vec<SkeletonNode>,
    /// Lowercase name → index in `nodes` (the first node of that name).
    pub index: HashMap<String, usize>,
}

impl Skeleton {
    /// Every named node of `nif`, at its first path from the root.
    pub fn from_nif(nif: &Nif) -> Skeleton {
        let mut bones = HashMap::new();
        let mut nodes = Vec::new();
        let mut index = HashMap::new();
        let mut by_block: HashMap<u32, usize> = HashMap::new();
        for v in nif.walk() {
            let Some(node) = nif.get::<NiNode>(v.index) else {
                continue;
            };
            if by_block.contains_key(&v.index) {
                continue;
            }
            let name = node.av.name().unwrap_or_default().to_ascii_lowercase();
            let parent = v.parent.and_then(|p| by_block.get(&p).copied());
            by_block.insert(v.index, nodes.len());
            if !name.is_empty() {
                index.entry(name.clone()).or_insert(nodes.len());
                bones
                    .entry(name.clone())
                    .or_insert_with(|| transform_to_mat4(&v.transform));
            }
            nodes.push(SkeletonNode {
                name,
                parent,
                // The engine replaces a root's own transform with the
                // placement's (see `Nif::walk`), as `bones` has it.
                local: if v.parent.is_none() {
                    Mat4::IDENTITY
                } else {
                    transform_to_mat4(&node.av.transform)
                },
            });
        }
        Skeleton {
            bones,
            nodes,
            index,
        }
    }

    pub fn from_nif_bytes(bytes: &[u8]) -> crate::Result<Skeleton> {
        Ok(Skeleton::from_nif(&Nif::parse(bytes)?))
    }

    /// A skeleton of `nodes` (parents first), its rest pose computed.
    pub fn from_nodes(nodes: Vec<SkeletonNode>) -> Skeleton {
        let mut s = Skeleton {
            nodes,
            ..Skeleton::default()
        };
        let mut world = Vec::new();
        s.world(&[], &mut world);
        for (i, (n, w)) in s.nodes.iter().zip(world).enumerate() {
            if !n.name.is_empty() {
                s.index.entry(n.name.clone()).or_insert(i);
                s.bones.entry(n.name.clone()).or_insert(w);
            }
        }
        s
    }

    /// Node → root transforms of every node from node → parent ones
    /// (`local[i]` for node `i`).
    pub fn world(&self, local: &[Mat4], out: &mut Vec<Mat4>) {
        out.clear();
        for (i, n) in self.nodes.iter().enumerate() {
            let l = local.get(i).copied().unwrap_or(n.local);
            let w = match n.parent.and_then(|p| out.get(p)) {
                Some(parent) => *parent * l,
                None => l,
            };
            out.push(w);
        }
    }
}

/// One palette entry of a skinned shape: its skeleton node (or, when the
/// skeleton lacks the bone, the shape's own bone) times the bind matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaletteBone {
    pub node: Option<usize>,
    pub fallback: Mat4,
    pub bind: Mat4,
}

/// The palette entries of `skin` against `skeleton`'s nodes.
pub fn palette_bones(skin: &ShapeSkin, skeleton: &Skeleton) -> Vec<PaletteBone> {
    skin.bones
        .iter()
        .enumerate()
        .map(|(i, name)| PaletteBone {
            node: skeleton.index.get(name).copied(),
            fallback: skin.rest.get(i).copied().unwrap_or(Mat4::IDENTITY),
            bind: skin.bind.get(i).copied().unwrap_or(Mat4::IDENTITY),
        })
        .collect()
}

/// Appends the bone matrices of `bones` posed by node → root transforms
/// `world` to `out`.
pub fn extend_palette(bones: &[PaletteBone], world: &[Mat4], out: &mut Vec<Mat4>) {
    out.extend(bones.iter().map(|b| {
        let bone = b
            .node
            .and_then(|n| world.get(n))
            .copied()
            .unwrap_or(b.fallback);
        bone * b.bind
    }));
}

/// Bone matrices of `skin` posed by `skeleton`: `B_i * S_i` (see the
/// module docs), the shape's own bone where the skeleton lacks it.
pub fn palette(skin: &ShapeSkin, skeleton: &Skeleton) -> Vec<Mat4> {
    skin.bones
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let bone = skeleton
                .bones
                .get(name)
                .or_else(|| skin.rest.get(i))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            bone * skin.bind.get(i).copied().unwrap_or(Mat4::IDENTITY)
        })
        .collect()
}

/// Skins one vertex on the CPU, as the shader does (tests, bounds).
pub fn skin_point(palette: &[Mat4], v: &SkinVertex, p: Vec3, morph: f32) -> Vec3 {
    let p = p + Vec3::from(v.morph) * morph;
    let mut out = Vec3::ZERO;
    let mut total = 0.0;
    for (&b, &w) in v.bones.iter().zip(&v.weights) {
        if w > 0.0 {
            let m = palette
                .get(usize::from(b))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            out += m.transform_point3(p) * w;
            total += w;
        }
    }
    if total > 0.0 {
        out
    } else {
        palette
            .first()
            .copied()
            .unwrap_or(Mat4::IDENTITY)
            .transform_point3(p)
    }
}

/// The weight sibling of a model path and whether `path` is the heavy
/// (`_1`) one: `x_1.nif` ↔ `x_0.nif`. `None` for other paths.
pub fn weight_sibling(path: &str) -> Option<(String, bool)> {
    let stem = path.strip_suffix(".nif")?;
    if let Some(base) = stem.strip_suffix("_1") {
        Some((format!("{base}_0.nif"), true))
    } else {
        stem.strip_suffix("_0")
            .map(|base| (format!("{base}_1.nif"), false))
    }
}

/// How far to move toward the sibling for actor weight `w` (0..=1):
/// the morph goes from the loaded file to its sibling, so a `_1` file
/// moves `1 - w` toward `_0` and a `_0` file `w` toward `_1`.
pub fn morph_factor(heavy: bool, weight: f32) -> f32 {
    let w = weight.clamp(0.0, 1.0);
    if heavy { 1.0 - w } else { w }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use glam::Quat;

    fn v(bones: [u8; 4], weights: [f32; 4]) -> SkinVertex {
        skin_vertex(bones, weights)
    }

    #[test]
    fn skin_vertex_is_44_bytes_and_weights_normalise() {
        assert_eq!(size_of::<SkinVertex>(), 44);
        assert_eq!(SkinVertex::layout().array_stride, 44);
        let s = v([0, 1, 0, 0], [2.0, 2.0, 0.0, f32::NAN]);
        assert_eq!(s.weights, [0.5, 0.5, 0.0, 0.0]);
    }

    /// A shape bound in bind pose to two bones: posing the skeleton exactly
    /// as at bind time gives back the shape's bind positions.
    #[test]
    fn bind_pose_round_trips() {
        let bone_a = Mat4::from_translation(Vec3::new(0.0, 0.0, 100.0));
        let bone_b = Mat4::from_rotation_translation(
            Quat::from_rotation_z(0.7),
            Vec3::new(10.0, 0.0, 120.0),
        );
        let skin = ShapeSkin {
            bones: vec!["a".into(), "b".into()],
            bind: vec![bone_a.inverse(), bone_b.inverse()],
            rest: vec![bone_a, bone_b],
            ..ShapeSkin::default()
        };
        let skel = Skeleton {
            bones: HashMap::from([("a".into(), bone_a), ("b".into(), bone_b)]),
            ..Skeleton::default()
        };
        let pal = palette(&skin, &skel);
        let p = Vec3::new(3.0, -2.0, 110.0);
        let q = skin_point(&pal, &v([0, 1, 0, 0], [0.3, 0.7, 0.0, 0.0]), p, 0.0);
        assert!((q - p).length() < 1e-3, "{q} vs {p}");
    }

    #[test]
    fn a_shape_whose_bones_agree_is_placed_by_them() {
        let pose = Mat4::from_rotation_translation(
            Quat::from_rotation_y(-0.64),
            Vec3::new(250.0, 72.0, -128.0),
        );
        let bone = |z| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        let mut skin = ShapeSkin {
            bones: vec!["banner_top".into(), "banner_bot".into(), "spare".into()],
            bind: vec![bone(-10.0), bone(-90.0), Mat4::IDENTITY],
            rest: vec![pose * bone(10.0), pose * bone(90.0), bone(500.0)],
            vertices: vec![
                v([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                v([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
            ],
            ..ShapeSkin::default()
        };
        let bounds = Aabb {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
        };
        // The bone no vertex weighs on has no say.
        let placed = skin.rest_placement(&bounds).expect("rigid");
        assert!(placed.abs_diff_eq(pose, 1e-3), "{placed}");

        // Bones apart: no one transform places the shape.
        let mut bent = skin.clone();
        bent.rest[1] = pose * bone(95.0);
        assert_eq!(bent.rest_placement(&bounds), None);
        // An actor's skeleton poses these; the NIF's nodes stand in.
        let mut worn = skin.clone();
        worn.bones[0] = "npc head [head]".into();
        assert_eq!(worn.rest_placement(&bounds), None);
        // Hostile data: a bone out of range, a non-finite node, no weights.
        let mut bad = skin.clone();
        bad.vertices.push(v([9, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
        assert_eq!(bad.rest_placement(&bounds), None);
        let mut nan = skin.clone();
        nan.rest[0] = Mat4::from_translation(Vec3::splat(f32::NAN));
        assert_eq!(nan.rest_placement(&bounds), None);
        skin.vertices.clear();
        assert_eq!(skin.rest_placement(&bounds), None);
    }

    #[test]
    fn skeleton_bones_move_their_vertices_and_missing_bones_fall_back() {
        let bind_a = Mat4::from_translation(Vec3::new(0.0, 0.0, 100.0));
        let skin = ShapeSkin {
            bones: vec!["npc head".into(), "extra".into()],
            bind: vec![bind_a.inverse(), Mat4::IDENTITY],
            rest: vec![bind_a, Mat4::from_translation(Vec3::X * 5.0)],
            ..ShapeSkin::default()
        };
        // The skeleton's head is 20 units higher than the shape's bind.
        let skel = Skeleton {
            bones: HashMap::from([(
                "npc head".into(),
                Mat4::from_translation(Vec3::new(0.0, 0.0, 120.0)),
            )]),
            ..Skeleton::default()
        };
        let pal = palette(&skin, &skel);
        let p = Vec3::new(1.0, 2.0, 105.0);
        let head = skin_point(&pal, &v([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]), p, 0.0);
        assert!((head - Vec3::new(1.0, 2.0, 125.0)).length() < 1e-4);
        let extra = skin_point(&pal, &v([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]), p, 0.0);
        assert!(
            (extra - (p + Vec3::X * 5.0)).length() < 1e-4,
            "own rest pose"
        );
        // Blending two bones half and half lands in between.
        let mid = skin_point(&pal, &v([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]), p, 0.0);
        assert!((mid - (head + extra) * 0.5).length() < 1e-4);
    }

    #[test]
    fn node_palette_matches_the_rest_palette_and_follows_posed_nodes() {
        let node = |name: &str, parent, local| SkeletonNode {
            name: name.into(),
            parent,
            local,
        };
        let skel = Skeleton::from_nodes(vec![
            node("root", None, Mat4::from_translation(Vec3::Z * 10.0)),
            node("spine", Some(0), Mat4::from_rotation_z(0.5)),
            node("head", Some(1), Mat4::from_translation(Vec3::Z * 50.0)),
        ]);
        let head = skel.bones["head"];
        assert!((head.transform_point3(Vec3::ZERO) - Vec3::Z * 60.0).length() < 1e-5);
        let skin = ShapeSkin {
            bones: vec!["head".into(), "spine".into(), "gone".into()],
            bind: vec![head.inverse(), Mat4::IDENTITY, Mat4::IDENTITY],
            rest: vec![head, Mat4::IDENTITY, Mat4::from_translation(Vec3::X)],
            ..ShapeSkin::default()
        };
        let refs = palette_bones(&skin, &skel);
        assert_eq!(refs[2].node, None);
        let mut world = Vec::new();
        skel.world(&[], &mut world);
        let mut pal = Vec::new();
        extend_palette(&refs, &world, &mut pal);
        assert_eq!(pal, palette(&skin, &skel));
        // Bend the spine a quarter turn about x: the head's vertices
        // follow, about the spine.
        let local: Vec<Mat4> = skel
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if i == 1 {
                    Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
                } else {
                    n.local
                }
            })
            .collect();
        skel.world(&local, &mut world);
        pal.clear();
        extend_palette(&refs, &world, &mut pal);
        let p = skin_point(&pal, &v([0; 4], [1.0, 0.0, 0.0, 0.0]), Vec3::Z * 60.0, 0.0);
        assert!((p - Vec3::new(0.0, -50.0, 10.0)).length() < 1e-4, "{p}");
    }

    #[test]
    fn unweighted_vertices_follow_the_first_bone() {
        let pal = [Mat4::from_translation(Vec3::Z)];
        let q = skin_point(&pal, &v([0; 4], [0.0; 4]), Vec3::ZERO, 0.0);
        assert_eq!(q, Vec3::Z);
    }

    #[test]
    fn morph_moves_toward_the_sibling() {
        let mut skin = ShapeSkin {
            vertices: vec![v([0; 4], [1.0, 0.0, 0.0, 0.0])],
            ..ShapeSkin::default()
        };
        let n = |x: f32, y: f32, z: f32| MorphVertex {
            position: Vec3::ZERO,
            normal: Vec3::new(x, y, z),
            tangent: Vec3::new(y, z, x),
        };
        let at = |p: Vec3| MorphVertex {
            position: p,
            ..n(0.0, 0.0, 1.0)
        };
        assert!(skin.set_morph(&[at(Vec3::ZERO)], &[at(Vec3::new(2.0, 0.0, 0.0))]));
        assert!(
            !skin.set_morph(&[at(Vec3::ZERO)], &[]),
            "vertex counts differ"
        );
        let pal = [Mat4::IDENTITY];
        let half = skin_point(&pal, &skin.vertices[0], Vec3::ZERO, 0.5);
        assert_eq!(half, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(morph_factor(true, 1.0), 0.0, "a heavy actor keeps _1");
        assert_eq!(morph_factor(true, 0.25), 0.75);
        assert_eq!(morph_factor(false, 0.25), 0.25);
        assert_eq!(morph_factor(false, 7.0), 1.0);
    }

    #[test]
    fn morph_turns_normals_and_tangents_toward_the_sibling() {
        let mut skin = ShapeSkin {
            vertices: vec![v([0; 4], [1.0, 0.0, 0.0, 0.0])],
            ..ShapeSkin::default()
        };
        let this = MorphVertex {
            position: Vec3::ZERO,
            normal: Vec3::Z,
            tangent: Vec3::X,
        };
        let other = MorphVertex {
            position: Vec3::ZERO,
            normal: Vec3::Y,
            tangent: -Vec3::Z,
        };
        assert!(skin.set_morph(&[this], &[other]));
        let (dn, dt) = skin.vertices[0].morph_directions();
        assert!((dn - (Vec3::Y - Vec3::Z)).length() < 1e-3, "{dn}");
        assert!((dt - (-Vec3::Z - Vec3::X)).length() < 1e-3, "{dt}");
        let half = (Vec3::Z + dn * 0.5).normalize();
        assert!((half - Vec3::new(0.0, 1.0, 1.0).normalize()).length() < 1e-3);
    }

    #[test]
    fn weight_siblings() {
        assert_eq!(
            weight_sibling("meshes/a/malebody_1.nif"),
            Some(("meshes/a/malebody_0.nif".into(), true))
        );
        assert_eq!(
            weight_sibling("meshes/a/torsom_0.nif"),
            Some(("meshes/a/torsom_1.nif".into(), false))
        );
        assert_eq!(weight_sibling("meshes/a/helmet.nif"), None);
        assert_eq!(weight_sibling("meshes/a/x_2.nif"), None);
    }

    #[test]
    fn body_parts_map_to_slots() {
        assert_eq!(slot_bit(32), Some(1 << 2));
        assert_eq!(slot_bit(131), Some(1 << 1), "hair");
        assert_eq!(slot_bit(230), Some(1), "head");
        assert_eq!(slot_bit(61), Some(1 << 31));
        assert_eq!(slot_bit(0), None);
        assert_eq!(slot_bit(1000), None);
    }

    #[test]
    fn a_cut_splits_the_head_section_from_the_neck_and_body() {
        let part = |body_part: u16, a: u32, b: u32| SkinPartitionRange {
            body_part,
            indices: a..b,
        };
        // A head mesh: the neck (230), the head (130), the ears (143).
        let head = ShapeSkin {
            partitions: vec![part(230, 0, 30), part(130, 30, 90), part(143, 90, 99)],
            ..ShapeSkin::default()
        };
        assert_eq!(section_ranges(&head, 99, 0, Section::Body, true), [0..30]);
        assert_eq!(section_ranges(&head, 99, 0, Section::Head, true), [30..99]);
        // Eyes (no partitions) go with a head part, stay with anything else.
        let eyes = ShapeSkin::default();
        assert_eq!(section_ranges(&eyes, 12, 0, Section::Head, true), [0..12]);
        assert!(section_ranges(&eyes, 12, 0, Section::Body, true).is_empty());
        assert_eq!(section_ranges(&eyes, 12, 0, Section::Body, false), [0..12]);
        // The blood caps: the neck's (51) on the body, the head's (150).
        let neck = ShapeSkin {
            partitions: vec![part(51, 0, 6)],
            ..ShapeSkin::default()
        };
        assert_eq!(section_ranges(&neck, 6, 0, Section::Body, false), [0..6]);
        assert!(section_ranges(&neck, 6, 0, Section::Head, false).is_empty());
        assert!(severed_with_head(150) && !severed_with_head(230));
    }

    #[test]
    fn hidden_slots_drop_partitions_and_merge_the_rest() {
        let skin = ShapeSkin {
            partitions: partition_ranges([230, 131, 130, 143], [6, 9, 12, 3], 30),
            ..ShapeSkin::default()
        };
        assert_eq!(visible_ranges(&skin, 30, 0), [0..30]);
        assert_eq!(visible_ranges(&skin, 30, 1 << 1), [0..6, 15..30], "hair");
        assert_eq!(
            visible_ranges(&skin, 30, 1 | 2 | (1 << 13)),
            Vec::<Range<u32>>::new()
        );
        let whole = ShapeSkin::default();
        assert_eq!(visible_ranges(&whole, 9, u32::MAX), [0..9]);
    }

    #[test]
    fn partition_counts_must_cover_the_buffer() {
        assert_eq!(partition_ranges([32, 34], [6, 3], 9).len(), 2);
        assert!(partition_ranges([32, 34], [6, 3], 12).is_empty());
    }
}
