//! A NIF file decoded into GPU-ready shapes (CPU side, runs on workers).
//!
//! A shape with no shader property is not drawn ([`Model::unshaded`]). nif.xml
//! (NifTools) has `Shader Property` as a reference, which may be none, and
//! says nothing of how such a shape is drawn. In the masters' archives and the
//! Creation Club's, none of them has texture coordinates or an alpha property,
//! and most carry the NIF's hidden bit. Those without the bit are mostly
//! collision and trigger volumes, bone markers, particle emitter meshes and
//! the `CurrentPlane` sheets across waterfalls; a few are whole untextured
//! meshes (morph targets and a plane in load screen models, a hand in the
//! knuckles').
//! TODO(unverified): that the original draws none of them.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use sky_nif::{BSSkyShaderProperty, BSWaterShaderProperty, Block, Mesh, Nif};

use crate::error::Result;
use crate::material::{Material, Shading};
use crate::mesh::{Aabb, Indices, PackedMesh, Vertex, pack_mesh};
use crate::skin::{MorphVertex, ShapeSkin};

/// Objects named `EditorMarker` are editor-only helpers inside otherwise
/// visible models (catapult `fireweaponmarker.nif`, `impactmarker01.nif`
/// ...). The game culls them together with their whole subtree.
pub fn is_editor_marker_name(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.eq_ignore_ascii_case("EditorMarker"))
}

/// Particle system blocks: simulated at runtime, never static geometry.
pub fn is_particle_system(type_name: &str) -> bool {
    matches!(
        type_name,
        "NiParticleSystem" | "BSStripParticleSystem" | "NiMeshParticleSystem"
    )
}

/// What a model load includes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelOptions {
    /// Debug: draw the effect shapes (`BSEffectShaderProperty`) of
    /// placed references still, from the instances, and keep the pure
    /// distortion shapes. Effect shapes are always loaded
    /// ([`ModelShape::effect`]). By default the scene plays the effects
    /// of placed references near the camera like any effect model
    /// ([`crate::Scene::set_effect`]: sequences, billboards, animated
    /// shaders, particles) and hides the still shapes; with this set it
    /// does not play them.
    pub draw_effects: bool,
    /// Keep `BSSkyShaderProperty` shapes (atmosphere, clouds, stars) and
    /// describe them in [`ModelShape::sky`]. Only the sky dome sets this;
    /// everywhere else sky shapes stay hidden like any effect shape.
    pub sky_dome: bool,
    /// A harvested plant, and whether it is a tree ([`harvested_key`]).
    pub harvested: Option<bool>,
}

/// Whether a shape's shader property (by block type) needs a shader path
/// this renderer lacks: anything but `BSLightingShaderProperty`
/// (`BSEffectShaderProperty`, `BSWaterShaderProperty`, sky...). Shapes
/// without a shader property are ordinary geometry.
pub fn is_effect_shader(shader_type: Option<&str>) -> bool {
    shader_type.is_some_and(|t| t != "BSLightingShaderProperty")
}

/// Whether a shape's material needs the effect path: an effect shader
/// property, or a pure-distortion refraction (heat shimmer) surface.
pub fn is_effect_material(material: &Material, shader_type: Option<&str>) -> bool {
    material.shading == Shading::Effect
        || material.is_pure_distortion()
        || is_effect_shader(shader_type)
}

/// The water pass fades a water shape by its vertex alpha; only shapes
/// whose shader has `Vertex_Alpha` (SLSF1 bit 3) mean it, so the alpha of
/// the others is reset to opaque. Stream meshes (`tundrastreambend01waterb`)
/// carry alpha 0 along their banks.
fn water_vertex_alpha(mesh: &mut sky_nif::Mesh, shader: &BSWaterShaderProperty) {
    if shader.shader_flags1 & crate::material::slsf1::VERTEX_ALPHA == 0 {
        for c in &mut mesh.colors {
            c[3] = 255;
        }
    }
}

/// Vertex colour red of a water shape whose noise flows along its UVs
/// (0; planes and other water shapes keep 255). The water shader reads it
/// (`flowing` in `water.wgsl`); a water shape's vertex colour has no other
/// use than its alpha.
pub const WATER_FLOW_RED: u8 = 0;

/// Whether the noise of a water shape follows its mesh UVs (the flow of a
/// stream) rather than world XY: the shape has a water direction
/// (`BSWaterShaderProperty` "Water Direction": 1 or 3 on every vanilla
/// stream, creek and waterfall pool mesh, 0 on the flat sheets).
/// TODO(unverified): that field is not documented beyond its name, and
/// #209 named bit 8 of the water shader flags ("Vertex_UV"), which no
/// vanilla water shape sets (checked over every `BSWaterShaderProperty`
/// of the five masters).
pub fn water_flows_along_uvs(shader: &BSWaterShaderProperty) -> bool {
    shader.water_direction != 0
}

/// World units one UV unit spans on average over the triangles of a mesh
/// (total edge length over total UV edge length), `None` without UVs or
/// when no edge has a UV extent. Hostile meshes (indices out of range,
/// NaN) are skipped, not trusted.
pub fn world_units_per_uv(
    positions: &[sky_nif::Vec3],
    uvs: &[[f32; 2]],
    indices: &[u16],
) -> Option<f32> {
    if uvs.len() != positions.len() {
        return None;
    }
    let (mut world, mut uv_len) = (0.0f64, 0.0f64);
    for t in indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (usize::from(a), usize::from(b));
            let (Some(pa), Some(pb)) = (positions.get(a), positions.get(b)) else {
                continue;
            };
            let du = f64::from(uvs[b][0] - uvs[a][0]).hypot(f64::from(uvs[b][1] - uvs[a][1]));
            let dw = f64::from(glam::Vec3::from(*pb).distance(glam::Vec3::from(*pa)));
            if du.is_finite() && dw.is_finite() && du > 1e-6 {
                world += dw;
                uv_len += du;
            }
        }
    }
    (uv_len > 0.0).then(|| (world / uv_len) as f32)
}

/// Prepares a water shape whose noise flows along its UVs: the UVs are
/// scaled to world units (so a noise texture's repeat is as long on the
/// stream as on a plane) and the shape is marked with
/// [`WATER_FLOW_RED`]. Shapes without usable UVs keep flowing along
/// world XY.
fn water_flow_uvs(mesh: &mut sky_nif::Mesh, shader: &BSWaterShaderProperty) {
    // Authored red means nothing to the water pass (two vanilla shapes,
    // `apocontrolring01water` and `apofakewater`, author it below half):
    // only the mark below may set it low.
    for c in &mut mesh.colors {
        c[0] = 255;
    }
    if !water_flows_along_uvs(shader) {
        return;
    }
    let Some(units) = world_units_per_uv(&mesh.positions, &mesh.uvs, &mesh.indices)
        .filter(|u| u.is_finite() && *u > 0.0)
    else {
        return;
    };
    // Not past the range the vertex format and the noise can hold.
    let units = units.min(1.0e5);
    for uv in &mut mesh.uvs {
        uv[0] *= units;
        uv[1] *= units;
    }
    if mesh.colors.is_empty() {
        mesh.colors = vec![[255; 4]; mesh.positions.len()];
    }
    for c in &mut mesh.colors {
        c[0] = WATER_FLOW_RED;
    }
}

/// Whether a shape is loaded: never under an `EditorMarker`; pure
/// distortion (heat shimmer) or particle shapes only with
/// [`ModelOptions::draw_effects`]. Effect-shaded shapes are loaded and
/// marked ([`ModelShape::effect`]).
pub fn keep_shape(
    under_marker: bool,
    under_particles: bool,
    distortion: bool,
    opts: ModelOptions,
) -> bool {
    !under_marker && (opts.draw_effects || (!under_particles && !distortion))
}

/// Whether a sky-shader shape is kept: only for the sky dome, never under an
/// `EditorMarker`.
pub fn keep_sky_shape(under_marker: bool, opts: ModelOptions) -> bool {
    opts.sky_dome && !under_marker
}

/// `BSSkyShaderProperty` object types (nif.xml `SkyObjectType`) the sky
/// pass draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyKind {
    /// Type 2: the gradient dome, coloured by vertex colour weights
    /// (red horizon, green lower, blue upper, alpha fades below the horizon).
    Atmosphere,
    /// Type 3: a cloud layer; the texture comes from the weather.
    Clouds,
    /// Type 5: stars, galaxy and constellations (own texture, additive).
    Stars,
    /// Anything else (sun glare, sky quad, moon mask): not drawn yet.
    Other(u32),
}

impl SkyKind {
    pub fn from_object_type(t: u32) -> SkyKind {
        match t {
            2 => SkyKind::Atmosphere,
            3 => SkyKind::Clouds,
            5 => SkyKind::Stars,
            o => SkyKind::Other(o),
        }
    }
}

/// What a sky-shader shape asks of the sky pass.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyShape {
    pub kind: SkyKind,
    /// Normalised texture path (empty for atmosphere and clouds).
    pub texture: Option<String>,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
}

impl SkyShape {
    fn from_property(p: &BSSkyShaderProperty) -> SkyShape {
        SkyShape {
            kind: SkyKind::from_object_type(p.sky_object_type),
            texture: crate::material::texture_path(&p.source_texture),
            uv_offset: p.uv_offset,
            uv_scale: p.uv_scale,
        }
    }
}

/// What the model of a harvested plant is told apart by: its key
/// ([`harvested_key`]) ends in one of these.
const PICKED: &str = "|picked";
const GONE: &str = "|gone";

/// The model key of a harvested plant with `model`. A `NiSwitchNode` draws
/// its second child then (nifxml: only the active child is drawn; the
/// meshes of the game's plants have the picked-over one second). A model
/// with no switch keeps its look (UESP "Skyrim:Chaurus Eggs": the sacs
/// have no harvested state), a tree's goes (UESP "Skyrim:Ingredients":
/// "some or all of its flowers and stems disappear"; TODO(unverified):
/// that this is what tells them apart).
pub fn harvested_key(model: &str, tree: bool) -> String {
    format!("{model}{}", if tree { GONE } else { PICKED })
}

/// The model's path, and for a harvested plant's key whether it is a
/// tree's.
pub fn split_harvested_key(key: &str) -> (&str, Option<bool>) {
    if let Some(model) = key.strip_suffix(PICKED) {
        (model, Some(false))
    } else if let Some(model) = key.strip_suffix(GONE) {
        (model, Some(true))
    } else {
        (key, None)
    }
}

/// Per block: (inside an `EditorMarker` subtree, inside a particle system),
/// along the first path that reaches it.
fn cull_flags(nif: &Nif) -> Vec<Option<(bool, bool)>> {
    let mut out: Vec<Option<(bool, bool)>> = vec![None; nif.blocks().len()];
    for v in nif.walk() {
        let parent = v
            .parent
            .and_then(|p| out.get(p as usize).copied().flatten())
            .unwrap_or((false, false));
        let name = v.block.av_object().and_then(|a| a.name());
        let ty = nif.type_name(v.index).unwrap_or("");
        let here = (
            parent.0 || is_editor_marker_name(name),
            parent.1 || is_particle_system(ty),
        );
        if let Some(slot @ None) = out.get_mut(v.index as usize) {
            *slot = Some(here);
        }
    }
    out
}

/// One drawable shape of a model.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelShape {
    pub name: Option<String>,
    /// The shape's "3D index": its place among the NIF's shapes
    /// ([`sky_nif::Nif::shape_blocks`]), counting the ones not drawn;
    /// alternate textures name shapes by it and by name. For a model made
    /// without a NIF, its place among the meshes given.
    pub index: u32,
    /// Names of the nodes above the shape, nearest first (alternate
    /// textures may name a node: they apply to the shapes under it).
    pub nodes: Vec<String>,
    pub mesh: PackedMesh,
    pub material: Material,
    /// Set for sky-shader shapes of a [`ModelOptions::sky_dome`] load.
    pub sky: Option<SkyShape>,
    /// Set for skinned shapes (see [`crate::skin`]).
    pub skin: Option<ShapeSkin>,
    /// Under a node named `Scb` (a weapon's scabbard): it stays on the
    /// sheath node when the weapon is drawn.
    pub scabbard: bool,
    /// Its NIF block (`u32::MAX` for a model made without a NIF).
    pub block: u32,
    /// Effect-shaded: on placed references the scene plays it as an effect
    /// (or, with [`ModelOptions::draw_effects`], draws it still); always
    /// drawn when the model is itself an effect.
    pub effect: bool,
}

/// Per block: whether it is a node named `Scb` or lies under one (a
/// weapon model's scabbard).
fn scabbard_blocks(nif: &Nif) -> Vec<bool> {
    let mut out = vec![false; nif.blocks().len()];
    for v in nif.walk() {
        let parent = v
            .parent
            .and_then(|p| out.get(p as usize).copied())
            .unwrap_or(false);
        let named = v
            .block
            .av_object()
            .and_then(|a| a.name())
            .is_some_and(|n| n.eq_ignore_ascii_case("Scb"));
        if let Some(slot) = out.get_mut(v.index as usize) {
            *slot |= parent || named;
        }
    }
    out
}

/// Whether the shape at `block` names no shader property (a null or
/// dangling reference). One of a type unknown here still counts as named.
fn is_unshaded(nif: &Nif, block: u32) -> bool {
    let shader = match nif.block(block) {
        Some(Block::TriShape(s)) => s.shader_property,
        Some(Block::Geometry(g)) => g.shader_property,
        _ => return false,
    };
    nif.resolve(shader).is_none()
}

/// Puts a model's skinned shapes where their bones do
/// ([`ShapeSkin::rest_placement`]): all of them, or none when one has no
/// single place. The pieces of a model fit together by their nodes or by
/// their bones, not half and half: in `hermaeusmorasface01.nif` the eye's
/// socket bends and the eye does not, 160 units apart that way.
fn place_skinned(shapes: &mut [ModelShape]) {
    let placed: Option<Vec<_>> = (shapes.iter().enumerate())
        .filter_map(|(i, s)| Some((i, s.skin.as_ref()?, s.mesh.bounds?)))
        .map(|(i, skin, bounds)| Some((i, skin.rest_placement(&bounds)?)))
        .collect();
    for (i, transform) in placed.into_iter().flatten() {
        shapes[i].mesh.transform = transform;
    }
}

/// All drawable shapes of a NIF, in model-root space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub shapes: Vec<ModelShape>,
    /// The NIF's shapes with no shader property: collision and trigger
    /// volumes, bone markers, particle emitter meshes. Nothing draws them
    /// (see the module docs); the crosshair's ray and the bounds take them.
    pub unshaded: Vec<ModelShape>,
    /// The corners of the triangles of the shapes the NIF hides (editor
    /// markers aside): no part of the model to draw or to size it by.
    pub hidden: Vec<[Vec3; 3]>,
    /// Model-space bounds of every shape, those of `unshaded` included.
    pub bounds: Option<Aabb>,
    /// Set once [`Model::set_weight_sibling`] attached a weight morph:
    /// whether this file is the heavy (`_1`) one.
    pub weight_heavy: Option<bool>,
    /// For an unskinned actor part, the skeleton node it hangs from,
    /// lowercase: the root's `Prn` string extra data, else its own name.
    pub hangs_from: Option<String>,
    /// Its moving parts (sequences, billboards, particles), when it has
    /// any.
    pub effects: Option<std::sync::Arc<crate::effect_model::EffectGraph>>,
    /// How the item menus pose it, when it says (`BSInvMarker`).
    pub inv_marker: Option<InvMarker>,
}

/// The pose a model asks of the item menus, from its root's `BSInvMarker`
/// (nifxml): three turns, stored in thousandths of a radian, and a zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InvMarker {
    /// Radians about X, Y and Z.
    pub rotation: [f32; 3],
    pub zoom: f32,
}

fn inv_marker(nif: &Nif) -> Option<InvMarker> {
    let (i, _) = nif.roots().next()?;
    let av = &nif.get::<sky_nif::NiNode>(i)?.av;
    av.net
        .extra_data
        .iter()
        .find_map(|&r| match nif.get_ref::<sky_nif::ExtraData>(r)?.value {
            sky_nif::ExtraValue::InvMarker { rotation, zoom } => Some(InvMarker {
                rotation: rotation.map(|a| f32::from(a) / 1000.0),
                zoom,
            }),
            _ => None,
        })
}

impl Model {
    /// Packs shapes, dropping ones with no triangles.
    pub fn from_meshes(parts: impl IntoIterator<Item = (Mesh, Material)>) -> Result<Model> {
        Model::from_parts(parts.into_iter().map(|(m, mat)| (m, mat, None)), None, true)
    }

    /// Without `draw_effects`, effect shapes stay out of
    /// [`Model::bounds`]: placed references do not draw them, so they must
    /// not size or block anything either.
    fn from_parts(
        parts: impl IntoIterator<Item = (Mesh, Material, Option<SkyShape>)>,
        nif: Option<&Nif>,
        draw_effects: bool,
    ) -> Result<Model> {
        let mut shapes = Vec::new();
        let scabbards = nif.map(scabbard_blocks).unwrap_or_default();
        let order: HashMap<u32, u32> = nif
            .map(|n| (0..).zip(n.shape_blocks()).map(|(i, b)| (b, i)).collect())
            .unwrap_or_default();
        let up = nif.map(parents).unwrap_or_default();
        for (place, (mesh, material, sky)) in (0..).zip(parts) {
            let index = match nif {
                Some(_) => order.get(&mesh.block).copied().unwrap_or(u32::MAX),
                None => place,
            };
            let packed = pack_mesh(&mesh)?;
            if packed.indices.is_empty() {
                continue;
            }
            let skin = nif.and_then(|n| ShapeSkin::from_nif(n, &mesh, packed.indices.len()));
            let effect = material.shading == Shading::Effect;
            let block = if nif.is_some() { mesh.block } else { u32::MAX };
            let scabbard = scabbards.get(mesh.block as usize).copied() == Some(true);
            let nodes = nif
                .map(|n| node_names(n, &up, mesh.block))
                .unwrap_or_default();
            shapes.push(ModelShape {
                scabbard,
                index,
                nodes,
                name: mesh.name,
                mesh: packed,
                material,
                sky,
                skin,
                block,
                effect,
            });
        }
        place_skinned(&mut shapes);
        let (unshaded, shapes): (Vec<_>, Vec<_>) = shapes
            .into_iter()
            .partition(|s| nif.is_some_and(|n| is_unshaded(n, s.block)));
        let bounds = shapes
            .iter()
            .chain(&unshaded)
            .filter(|s| draw_effects || !s.effect)
            .filter_map(|s| Some(s.mesh.bounds?.transformed(&s.mesh.transform)))
            .reduce(|a, b| a.union(&b));
        let hangs_from = nif.and_then(hangs_from);
        let effects = nif
            .and_then(crate::effect_model::EffectGraph::from_nif)
            .map(std::sync::Arc::new);
        Ok(Model {
            shapes,
            unshaded,
            hidden: Vec::new(),
            bounds,
            weight_heavy: None,
            hangs_from,
            effects,
            inv_marker: nif.and_then(inv_marker),
        })
    }

    /// Parses a NIF and translates every visible shape. Hidden shapes
    /// (`NiAVObject` flag bit 0, e.g. editor markers) are skipped.
    pub fn from_nif_bytes(bytes: &[u8]) -> Result<Model> {
        Model::from_nif_bytes_with(bytes, ModelOptions::default())
    }

    /// [`from_nif_bytes`](Self::from_nif_bytes) with explicit options.
    pub fn from_nif_bytes_with(bytes: &[u8], opts: ModelOptions) -> Result<Model> {
        let nif = Nif::parse(bytes)?;
        Model::from_nif_with(&nif, opts)
    }

    /// Editor markers are hidden per reference by the base record's
    /// "Is Marker" flag (`sky_world::Instance::is_marker`), never by NIF
    /// content: `BSXFlags` bit 0x20 is also set on visible meshes (traps,
    /// effects).
    pub fn from_nif(nif: &Nif) -> Result<Model> {
        Model::from_nif_with(nif, ModelOptions::default())
    }

    /// [`from_nif`](Self::from_nif) with explicit options: `EditorMarker`
    /// subtrees are always culled, effect shapes unless `draw_effects`.
    pub fn from_nif_with(nif: &Nif, opts: ModelOptions) -> Result<Model> {
        Model::from_nif_edited(nif, opts, &[], &|_| true)
    }

    /// [`from_nif_bytes_with`](Self::from_nif_bytes_with) with `morphs`
    /// added to the vertices first (see [`morph_meshes`]); normals and
    /// tangents keep the NIF's.
    pub fn from_nif_bytes_morphed(
        bytes: &[u8],
        opts: ModelOptions,
        morphs: &[(&sky_tri::Tri, &[(String, f32)])],
    ) -> Result<Model> {
        let nif = Nif::parse(bytes)?;
        Model::from_nif_edited(&nif, opts, morphs, &|_| true)
    }

    /// One part of a jointed model (see [`parse_part_key`]): the shapes
    /// whose nearest ancestor among `nodes` is `node` (`None`: the shapes
    /// under none of them, the model's fixed rest).
    pub fn from_nif_bytes_part(
        bytes: &[u8],
        opts: ModelOptions,
        node: Option<u32>,
        nodes: &[u32],
    ) -> Result<Model> {
        let nif = Nif::parse(bytes)?;
        let parents = parents(&nif);
        Model::from_nif_edited(&nif, opts, &[], &|block| {
            part_of(&parents, block, nodes) == node
        })
    }

    fn from_nif_edited(
        nif: &Nif,
        opts: ModelOptions,
        morphs: &[(&sky_tri::Tri, &[(String, f32)])],
        keep: &dyn Fn(u32) -> bool,
    ) -> Result<Model> {
        let flags = cull_flags(nif);
        let off = nif.undrawn(opts.harvested);
        let mut parts = Vec::new();
        let mut hidden_triangles = Vec::new();
        let mut meshes = nif.meshes().collect::<std::result::Result<Vec<_>, _>>()?;
        morph_meshes(&mut meshes, morphs);
        for mut mesh in meshes {
            let hidden = nif
                .block(mesh.block)
                .and_then(|b| b.av_object())
                .is_some_and(|av| av.flags & 1 != 0);
            if !keep(mesh.block) || off.get(mesh.block as usize) == Some(&true) {
                continue;
            }
            let (marker, particles) = flags
                .get(mesh.block as usize)
                .copied()
                .flatten()
                .unwrap_or((is_editor_marker_name(mesh.name.as_deref()), false));
            if hidden {
                if !marker {
                    hidden_triangles.extend(corners(&mesh));
                }
                continue;
            }
            if let Some(sky) = nif.get_ref::<BSSkyShaderProperty>(mesh.shader_property) {
                if keep_sky_shape(marker, opts) {
                    let shape = SkyShape::from_property(sky);
                    parts.push((mesh, Material::default(), Some(shape)));
                }
                continue;
            }
            if let Some(w) = nif.get_ref::<BSWaterShaderProperty>(mesh.shader_property) {
                // Water surfaces (streams, pools): drawn by the water pass
                // when the renderer has a style for them, else hidden.
                if !marker {
                    water_vertex_alpha(&mut mesh, w);
                    water_flow_uvs(&mut mesh, w);
                    parts.push((mesh, Material::water(), None));
                }
                continue;
            }
            let material = Material::for_mesh(nif, &mesh);
            let distortion = material.is_pure_distortion();
            if keep_shape(marker, particles, distortion, opts) {
                parts.push((mesh, material, None));
            }
        }
        let mut model = Model::from_parts(parts, Some(nif), opts.draw_effects)?;
        model.hidden = hidden_triangles;
        Ok(model)
    }

    /// Whether any shape is skinned.
    pub fn is_skinned(&self) -> bool {
        self.shapes.iter().any(|s| s.skin.is_some())
    }

    /// Attaches the weight morph toward `other` (this model's `_0`/`_1`
    /// sibling; `heavy`: this one is `_1`). Shapes are paired in order and
    /// must agree in vertex count; returns how many got a morph.
    ///
    /// Vertices pair by number when the two shapes have the same index
    /// buffer. Some shipped pairs do not (the same vertices in another
    /// order, the arms of the male ragged robes in first person among
    /// them): there each vertex takes the sibling's vertex of the same UV
    /// that is nearest by place and normal. That departs from the original
    /// on purpose, which very likely shows these garments torn too
    /// (inferred from players' reports, see `docs/actors.md`).
    pub fn set_weight_sibling(&mut self, other: &Model, heavy: bool) -> usize {
        let mut n = 0;
        for (s, o) in self.shapes.iter_mut().zip(&other.shapes) {
            let Some(skin) = s.skin.as_mut() else {
                continue;
            };
            let morph = |v: &Vertex| MorphVertex {
                position: v.position.into(),
                normal: v.normal.into(),
                tangent: glam::Vec3::from_slice(&v.tangent[..3]),
            };
            let this: Vec<MorphVertex> = s.mesh.vertices.iter().map(morph).collect();
            let reordered =
                s.mesh.indices != o.mesh.indices && s.mesh.vertices.len() == o.mesh.vertices.len();
            let sibling: Vec<MorphVertex> = if reordered {
                sibling_order(&s.mesh.vertices, &o.mesh.vertices)
                    .into_iter()
                    .map(|j| morph(&o.mesh.vertices[j]))
                    .collect()
            } else {
                o.mesh.vertices.iter().map(morph).collect()
            };
            if skin.set_morph(&this, &sibling) {
                n += 1;
            }
        }
        if n > 0 {
            self.weight_heavy = Some(heavy);
        }
        n
    }

    /// Every texture path any shape references (deduplicated).
    pub fn texture_paths(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .shapes
            .iter()
            .flat_map(|s| s.material.textures.iter().map(str::to_owned))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Bounds after placing the model with `m`.
    pub fn world_bounds(&self, m: &Mat4) -> Option<Aabb> {
        self.bounds.map(|b| b.transformed(m))
    }
}

/// The corners of `mesh`'s triangles, in model space.
fn corners(mesh: &Mesh) -> Vec<[Vec3; 3]> {
    let Ok(packed) = pack_mesh(mesh) else {
        return Vec::new();
    };
    let at = |i: usize| {
        let v = packed.vertices.get(i)?;
        Some(packed.transform.transform_point3(Vec3::from(v.position)))
    };
    let indices: Vec<usize> = match &packed.indices {
        Indices::U16(v) => v.iter().map(|&i| usize::from(i)).collect(),
        Indices::U32(v) => v.iter().map(|&i| i as usize).collect(),
    };
    let triangles = indices.as_chunks::<3>().0.iter();
    triangles
        .filter_map(|&[a, b, c]| Some([at(a)?, at(b)?, at(c)?]))
        .collect()
}

/// The most vertices [`sibling_order`] compares for one shape. Ours: a
/// bound for a mesh whose vertices share one UV; no shipped shape comes
/// near it.
const PAIRING_BUDGET: usize = 4_000_000;

/// For each vertex of `this`, the number of the vertex of `other` (as many
/// vertices) it morphs toward: among those with the same UV, the least
/// squared distance of places plus squared distance of unit normals (which
/// tells apart the two sides of doubled cloth), its own number on a tie.
/// Its own number too when no vertex has its UV, or past
/// [`PAIRING_BUDGET`].
fn sibling_order(this: &[Vertex], other: &[Vertex]) -> Vec<usize> {
    let key = |v: &Vertex| v.uv.map(f32::to_bits);
    let mut by_uv: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
    for (j, v) in other.iter().enumerate() {
        by_uv.entry(key(v)).or_default().push(j);
    }
    let mut budget = PAIRING_BUDGET;
    this.iter()
        .enumerate()
        .map(|(i, v)| {
            let Some(same) = by_uv.get(&key(v)) else {
                return i;
            };
            let Some(rest) = budget.checked_sub(same.len()) else {
                return i;
            };
            budget = rest;
            let apart = |j: usize| {
                let w = &other[j];
                let squared =
                    |a: [f32; 3], b: [f32; 3]| glam::Vec3::from(a).distance_squared(b.into());
                squared(v.position, w.position) + squared(v.normal, w.normal)
            };
            same.iter()
                .map(|&j| (apart(j), j != i, j))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map_or(i, |(_, _, j)| j)
        })
        .collect()
}

/// Adds each morph file's named morphs to `mesh` when the file has as
/// many vertices as the shape (a head part NIF's vertices are in the order
/// of its morph files'). Returns how many files applied.
pub fn morph_mesh(mesh: &mut Mesh, morphs: &[(&sky_tri::Tri, &[(String, f32)])]) -> usize {
    morphs
        .iter()
        .filter(|(tri, weights)| tri.apply(weights, &mut mesh.positions).is_ok())
        .count()
}

/// Adds each morph file to the first of `meshes` it fits (as many
/// vertices). Shape names cannot pick the shape: they do not name the head
/// part (`EyesMale` in the part `MaleEyesHumanAmber`), and every vanilla
/// head part NIF has a single shape. Returns how many files applied.
pub fn morph_meshes(meshes: &mut [Mesh], morphs: &[(&sky_tri::Tri, &[(String, f32)])]) -> usize {
    morphs
        .iter()
        .filter(|(tri, weights)| {
            meshes
                .iter_mut()
                .find(|m| m.positions.len() == tri.vertex_count())
                .is_some_and(|m| tri.apply(weights, &mut m.positions).is_ok())
        })
        .count()
}

/// Reads a part key of a jointed model, `model|node|n1,n2,...` (`node` is
/// `-` for the fixed rest; the physics writes them,
/// `sky_physics::world::part_model`): the model, the part's node and the
/// nodes the model's bodies move. `None` for any other key.
pub fn parse_part_key(key: &str) -> Option<(&str, Option<u32>, Vec<u32>)> {
    let mut it = key.rsplitn(3, '|');
    let (list, node, model) = (it.next()?, it.next()?, it.next()?);
    let node = match node {
        "-" => None,
        n => Some(n.parse().ok()?),
    };
    let nodes = list
        .split(',')
        .map(|n| n.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    Some((model, node, nodes))
}

/// The skeleton node an actor's unskinned part with this model hangs
/// from, lowercase: the root's `Prn` string extra data (most shields have
/// a root named after the shield and `Prn` = `SHIELD`), else the root's
/// own name.
fn hangs_from(nif: &Nif) -> Option<String> {
    let (i, _) = nif.roots().next()?;
    let av = &nif.get::<sky_nif::NiNode>(i)?.av;
    let prn = av.net.extra_data.iter().find_map(|&r| {
        let e = nif.get_ref::<sky_nif::ExtraData>(r)?;
        match &e.value {
            sky_nif::ExtraValue::String(Some(node))
                if !node.is_empty()
                    && e.name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case("Prn")) =>
            {
                Some(node.as_str())
            }
            _ => None,
        }
    });
    prn.or(av.name())
        .filter(|n| !n.is_empty())
        .map(str::to_ascii_lowercase)
}

/// The parent of each block of `nif` (the first node listing it as a
/// child).
fn parents(nif: &Nif) -> Vec<Option<u32>> {
    let n = nif.blocks().len();
    let mut out = vec![None; n];
    for i in 0..n as u32 {
        for &c in nif.children(i).iter().flatten() {
            if let Some(slot @ None) = out.get_mut(c as usize) {
                *slot = Some(i);
            }
        }
    }
    out
}

/// The names of the ancestors of `block`, nearest first (unnamed ones
/// skipped).
fn node_names(nif: &Nif, parents: &[Option<u32>], block: u32) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = parents.get(block as usize).copied().flatten();
    // Bounded: a malformed file may loop.
    for _ in 0..parents.len() {
        let Some(b) = at else {
            break;
        };
        if let Some(name) = nif
            .block(b)
            .and_then(|b| b.av_object())
            .and_then(|a| a.name())
            && !name.is_empty()
        {
            out.push(name.to_owned());
        }
        at = parents.get(b as usize).copied().flatten();
    }
    out
}

/// The nearest of `nodes` among `block` and its ancestors.
fn part_of(parents: &[Option<u32>], block: u32, nodes: &[u32]) -> Option<u32> {
    let mut at = Some(block);
    // Bounded: a malformed file may loop.
    for _ in 0..=parents.len() {
        let b = at?;
        if nodes.contains(&b) {
            return Some(b);
        }
        at = parents.get(b as usize).copied().flatten();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::TextureSlots;
    use glam::Vec3;
    use sky_nif::Transform;

    #[test]
    fn part_keys_name_the_model_the_part_and_the_moving_nodes() {
        assert_eq!(
            parse_part_key("meshes/sign.nif|4|4,9"),
            Some(("meshes/sign.nif", Some(4), vec![4, 9]))
        );
        assert_eq!(
            parse_part_key("meshes/sign.nif|-|4"),
            Some(("meshes/sign.nif", None, vec![4]))
        );
        assert_eq!(parse_part_key("meshes/sign.nif"), None);
        assert_eq!(parse_part_key("a|b|c"), None);
    }

    #[test]
    fn a_shape_belongs_to_its_nearest_moving_ancestor() {
        // 0 root -> 1 (moves) -> 2 (moves) -> 3 shape; 0 -> 4 shape.
        let parents = [None, Some(0), Some(1), Some(2), Some(0)];
        assert_eq!(part_of(&parents, 3, &[1, 2]), Some(2));
        assert_eq!(part_of(&parents, 3, &[1]), Some(1));
        assert_eq!(part_of(&parents, 4, &[1, 2]), None);
        // A loop ends.
        assert_eq!(part_of(&[Some(1), Some(0)], 0, &[5]), None);
    }

    fn tri(offset: f32) -> Mesh {
        Mesh {
            positions: vec![
                [offset, 0.0, 0.0],
                [offset + 1.0, 0.0, 0.0],
                [offset, 1.0, 0.0],
            ],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        }
    }

    /// One skinned shape of `(position, normal, uv)` vertices.
    fn skinned(vertices: &[([f32; 3], [f32; 3], [f32; 2])], indices: &[u16]) -> Model {
        let mesh = Mesh {
            positions: vertices.iter().map(|v| v.0).collect(),
            normals: vertices.iter().map(|v| v.1).collect(),
            uvs: vertices.iter().map(|v| v.2).collect(),
            indices: indices.to_vec(),
            ..Mesh::default()
        };
        let mut m = Model::from_meshes([(mesh, mat("a"))]).unwrap();
        m.shapes[0].skin = Some(ShapeSkin {
            vertices: vec![bytemuck::Zeroable::zeroed(); vertices.len()],
            ..ShapeSkin::default()
        });
        m
    }

    fn mat(diffuse: &str) -> Material {
        Material {
            textures: TextureSlots {
                diffuse: Some(diffuse.into()),
                normal: Some("textures/n.dds".into()),
                ..TextureSlots::default()
            },
            ..Material::default()
        }
    }

    /// Morph files apply to the shapes with as many vertices as they have;
    /// other shapes keep their positions.
    #[test]
    fn morphs_move_the_shapes_their_file_fits() {
        let t = sky_tri::Tri::new(
            vec![[0.0; 3]; 3],
            vec![
                sky_tri::DiffMorph::new("Nose", 0.5, vec![[2, 0, 0], [0, 0, 0], [0, 4, 0]]),
                sky_tri::DiffMorph::new("Skinny", 1.0, vec![[0, 0, 1]; 3]),
            ],
        );
        let weights = vec![("nose".to_owned(), 1.0), ("Skinny".to_owned(), 0.5)];
        let mut fits = tri(0.0);
        let mut other = tri(0.0);
        other.positions.push([5.0; 3]);
        let morphs = [(&t, weights.as_slice())];
        assert_eq!(morph_mesh(&mut fits, &morphs), 1);
        assert_eq!(morph_mesh(&mut other, &morphs), 0);
        assert_eq!(
            fits.positions,
            [[1.0, 0.0, 0.5], [1.0, 0.0, 0.5], [0.0, 3.0, 0.5]]
        );
        assert_eq!(other.positions, {
            let mut p = tri(0.0).positions;
            p.push([5.0; 3]);
            p
        });
    }

    /// A morph file belongs to one shape: in a NIF with two shapes of its
    /// size only the first moves.
    #[test]
    fn a_morph_file_moves_only_the_first_shape_it_fits() {
        let t = sky_tri::Tri::new(
            vec![[0.0; 3]; 3],
            vec![sky_tri::DiffMorph::new("Up", 1.0, vec![[0, 0, 1]; 3])],
        );
        let weights = vec![("up".to_owned(), 1.0)];
        let mut small = tri(0.0);
        small.positions.pop();
        let mut meshes = vec![small.clone(), tri(0.0), tri(0.0)];
        assert_eq!(morph_meshes(&mut meshes, &[(&t, weights.as_slice())]), 1);
        assert_eq!(meshes[0].positions, small.positions);
        assert!(meshes[1].positions.iter().all(|p| p[2] == 1.0));
        assert_eq!(meshes[2].positions, tri(0.0).positions);
    }

    /// A sibling file that holds its vertices in another order (its index
    /// buffer says so): each vertex morphs to the one of its UV that is
    /// nearest by place and normal, not to the one of its number.
    #[test]
    fn a_reordered_weight_sibling_is_paired_by_uv_place_and_normal() {
        // Vertices 0 and 1 share a UV at different places (a seam), 2 and
        // 3 a UV and a place with opposite normals (doubled cloth).
        let (up, down) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
        let this = [
            ([0.0, 0.0, 0.0], up, [0.1, 0.1]),
            ([9.0, 0.0, 0.0], up, [0.1, 0.1]),
            ([0.0, 9.0, 0.0], up, [0.5, 0.5]),
            ([0.0, 9.0, 0.0], down, [0.5, 0.5]),
        ];
        // The same, moved along x by a quarter, a half, and so on.
        let mut other = this;
        for (v, dx) in other.iter_mut().zip(1u8..) {
            v.0[0] += 0.25 * f32::from(dx);
        }
        let order = [3, 2, 0, 1];
        let permuted = order.map(|i| other[i]);
        let indices = [0, 1, 2, 0, 3, 1];
        let remapped =
            indices.map(|i| order.iter().position(|&o| o == usize::from(i)).unwrap() as u16);
        let moves = |sibling: &Model| {
            let mut m = skinned(&this, &indices);
            assert_eq!(m.set_weight_sibling(sibling, false), 1);
            let skin = m.shapes[0].skin.take().unwrap();
            for v in &skin.vertices {
                assert_eq!(v.morph_directions().0, Vec3::ZERO, "a twin turned it");
            }
            skin.vertices.iter().map(|v| v.morph[0]).collect::<Vec<_>>()
        };
        assert_eq!(
            moves(&skinned(&permuted, &remapped)),
            [0.25, 0.5, 0.75, 1.0]
        );
        // Equal index buffers: by number, wherever the UVs are.
        let shuffled = skinned(&permuted, &indices);
        let by_number: Vec<f32> = (0..4).map(|i| permuted[i].0[0] - this[i].0[0]).collect();
        let mut m = skinned(&this, &indices);
        assert_eq!(m.set_weight_sibling(&shuffled, false), 1);
        let got: Vec<f32> = m.shapes[0]
            .skin
            .as_ref()
            .unwrap()
            .vertices
            .iter()
            .map(|v| v.morph[0])
            .collect();
        assert_eq!(got, by_number);
    }

    /// Mod meshes: no vertex of the sibling has the UV (its own number is
    /// kept), and every vertex has one UV (the search stays bounded).
    #[test]
    fn an_unmatched_or_degenerate_sibling_keeps_the_numbers() {
        let at = |x: f32, uv: f32| ([x, 0.0, 0.0], [0.0, 0.0, 1.0], [uv, 0.0]);
        let mut m = skinned(&[at(0.0, 0.1), at(1.0, 0.2), at(2.0, f32::NAN)], &[0, 1, 2]);
        let other = skinned(&[at(5.0, 0.7), at(7.0, 0.8), at(f32::MAX, 0.9)], &[2, 1, 0]);
        assert_eq!(m.set_weight_sibling(&other, false), 1);
        let got: Vec<f32> = m.shapes[0]
            .skin
            .as_ref()
            .unwrap()
            .vertices
            .iter()
            .map(|v| v.morph[0])
            .collect();
        assert_eq!(got, [5.0, 6.0, f32::MAX]);

        let flat: Vec<_> = (0..60_000).map(|i| at(i as f32, 0.0)).collect();
        let mut m = skinned(&flat, &[0, 1, 2]);
        let other = skinned(&flat, &[2, 1, 0]);
        let start = std::time::Instant::now();
        assert_eq!(m.set_weight_sibling(&other, false), 1);
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
        let skin = m.shapes[0].skin.as_ref().unwrap();
        assert!(skin.vertices.iter().all(|v| v.morph == [0.0; 3]));
    }

    #[test]
    fn empty_shapes_are_dropped() {
        let m = Model::from_meshes([(tri(0.0), mat("a")), (Mesh::default(), mat("b"))]).unwrap();
        assert_eq!(m.shapes.len(), 1);
    }

    #[test]
    fn bounds_include_shape_transforms() {
        let mut moved = tri(0.0);
        moved.transform = Transform {
            translation: [0.0, 0.0, 10.0],
            ..Transform::IDENTITY
        };
        let m = Model::from_meshes([(tri(0.0), mat("a")), (moved, mat("a"))]).unwrap();
        let b = m.bounds.unwrap();
        assert_eq!(b.min, Vec3::ZERO);
        assert_eq!(b.max, Vec3::new(1.0, 1.0, 10.0));
        let w = m.world_bounds(&Mat4::from_translation(Vec3::X)).unwrap();
        assert_eq!(w.min, Vec3::X);
    }

    #[test]
    fn skinned_shapes_go_to_their_bones_together_or_not_at_all() {
        let up = |z| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        // Two bones, a vertex on each, and an unskinned shape beside it.
        let model = |bones: [[f32; 2]; 2]| {
            let mut m = Model::from_meshes([0.0; 3].map(|x| (tri(x), mat("a")))).unwrap();
            for (s, zs) in m.shapes.iter_mut().zip(bones) {
                let on = |b| crate::skin::SkinVertex {
                    bones: [b, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..bytemuck::Zeroable::zeroed()
                };
                s.skin = Some(ShapeSkin {
                    bones: vec!["a".into(), "b".into()],
                    bind: vec![Mat4::IDENTITY; 2],
                    rest: zs.map(up).to_vec(),
                    vertices: vec![on(0), on(1), on(1)],
                    ..ShapeSkin::default()
                });
            }
            place_skinned(&mut m.shapes);
            m.shapes
                .iter()
                .map(|s| s.mesh.transform)
                .collect::<Vec<_>>()
        };
        let stay = Mat4::IDENTITY;
        assert_eq!(model([[5.0; 2], [9.0; 2]]), [up(5.0), up(9.0), stay]);
        // The second bends: the first stays with it.
        assert_eq!(model([[5.0; 2], [9.0, 40.0]]), [stay; 3]);
    }

    /// A NIF of one node over two triangles: the first with no shader
    /// property, the second with one (a block of a type unknown here).
    fn nif_with_an_unshaded_shape() -> Vec<u8> {
        fn av(children: Option<&[i32]>, shader: i32, x: f32) -> Vec<u8> {
            let mut b = Vec::new();
            // Name, extra data, controller, flags; transform; collision.
            for v in [-1i32, 0, -1, 14] {
                b.extend(v.to_le_bytes());
            }
            for v in [0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1f32] {
                b.extend(v.to_le_bytes());
            }
            b.extend((-1i32).to_le_bytes());
            if let Some(c) = children {
                b.extend((c.len() as u32).to_le_bytes());
                c.iter().for_each(|c| b.extend(c.to_le_bytes()));
                b.extend(0u32.to_le_bytes()); // effects
                return b;
            }
            b.extend([0; 16]); // bounding sphere
            for v in [-1i32, shader, -1] {
                b.extend(v.to_le_bytes());
            }
            // Positions only, 4 words a vertex.
            b.extend(((1u64 << 44) | 4).to_le_bytes());
            b.extend(1u16.to_le_bytes());
            b.extend(3u16.to_le_bytes());
            b.extend((3 * 16 + 6u32).to_le_bytes());
            for p in [[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]] {
                p.iter().for_each(|v: &f32| b.extend(v.to_le_bytes()));
                b.extend([0; 4]);
            }
            [0u16, 1, 2].iter().for_each(|i| b.extend(i.to_le_bytes()));
            b.extend(0u32.to_le_bytes()); // particle data
            b
        }
        let blocks = [
            (0u16, av(Some(&[1, 2]), 0, 0.)),
            (1, av(None, -1, 10.)),
            (1, av(None, 3, 0.)),
            (2, Vec::new()),
        ];
        let mut f = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
        f.extend(0x1402_0007u32.to_le_bytes());
        f.push(1);
        for v in [12u32, blocks.len() as u32, 100] {
            f.extend(v.to_le_bytes());
        }
        f.extend([1, 0, 1, 0, 1, 0]); // three empty export strings
        f.extend(3u16.to_le_bytes());
        for t in ["NiNode", "BSTriShape", "TestShaderProperty"] {
            f.extend((t.len() as u32).to_le_bytes());
            f.extend(t.as_bytes());
        }
        blocks.iter().for_each(|b| f.extend(b.0.to_le_bytes()));
        blocks
            .iter()
            .for_each(|b| f.extend((b.1.len() as u32).to_le_bytes()));
        f.extend([0; 12]); // no strings, longest 0, no groups
        blocks.iter().for_each(|b| f.extend(&b.1));
        for v in [1u32, 0] {
            f.extend(v.to_le_bytes());
        }
        f
    }

    /// A NIF of one node named `root`, with a `Prn` extra data saying
    /// `prn` when there is one.
    fn nif_of_a_root(root: &str, prn: Option<&str>) -> Vec<u8> {
        let strings: Vec<&str> = [Some(root), Some("Prn"), prn]
            .into_iter()
            .flatten()
            .collect();
        let refs: &[i32] = if prn.is_some() { &[1] } else { &[] };
        let mut node = Vec::new();
        for v in [0, refs.len() as i32].iter().chain(refs).chain(&[-1, 14]) {
            node.extend(v.to_le_bytes());
        }
        for v in [0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1f32] {
            node.extend(v.to_le_bytes());
        }
        for v in [-1i32, 0, 0] {
            node.extend(v.to_le_bytes()); // collision, children, effects
        }
        let mut blocks = vec![node];
        if prn.is_some() {
            blocks.push([1i32, 2].iter().flat_map(|v| v.to_le_bytes()).collect());
        }
        let mut f = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
        f.extend(0x1402_0007u32.to_le_bytes());
        f.push(1);
        for v in [12u32, blocks.len() as u32, 100] {
            f.extend(v.to_le_bytes());
        }
        f.extend([1, 0, 1, 0, 1, 0]); // three empty export strings
        f.extend(2u16.to_le_bytes());
        for t in ["NiNode", "NiStringExtraData"] {
            f.extend((t.len() as u32).to_le_bytes());
            f.extend(t.as_bytes());
        }
        (0..blocks.len() as u16).for_each(|i| f.extend(i.to_le_bytes()));
        blocks
            .iter()
            .for_each(|b| f.extend((b.len() as u32).to_le_bytes()));
        f.extend((strings.len() as u32).to_le_bytes());
        f.extend(100u32.to_le_bytes());
        for t in &strings {
            f.extend((t.len() as u32).to_le_bytes());
            f.extend(t.as_bytes());
        }
        f.extend(0u32.to_le_bytes()); // groups
        blocks.iter().for_each(|b| f.extend(b));
        for v in [1u32, 0] {
            f.extend(v.to_le_bytes());
        }
        f
    }

    /// A shield's root is named after the shield; its `Prn` names the node.
    #[test]
    fn a_model_hangs_from_its_prn_and_else_from_its_roots_name() {
        let hangs = |prn| {
            let bytes = nif_of_a_root("IronShield", prn);
            Model::from_nif_bytes(&bytes).unwrap().hangs_from
        };
        assert_eq!(hangs(Some("SHIELD")).as_deref(), Some("shield"));
        assert_eq!(hangs(None).as_deref(), Some("ironshield"));
        assert_eq!(hangs(Some("")).as_deref(), Some("ironshield"));
    }

    #[test]
    fn a_shape_with_no_shader_is_not_drawn_but_is_still_met() {
        let m = Model::from_nif_bytes(&nif_with_an_unshaded_shape()).unwrap();
        assert_eq!(m.shapes.len(), 1);
        assert_eq!(m.shapes[0].index, 1, "the 3D index counts both");
        assert_eq!(m.unshaded.len(), 1);
        assert_eq!(m.unshaded[0].index, 0);
        // The box and the crosshair's triangles are those of both.
        assert_eq!(m.bounds.unwrap().max, Vec3::new(11.0, 1.0, 0.0));
        let pick = crate::PickMesh::from_model(&m, false);
        assert_eq!(pick.triangle_count(), 2);
    }

    fn effect_and_solid() -> Vec<(Mesh, Material, Option<SkyShape>)> {
        let fx = Material {
            shading: Shading::Effect,
            ..mat("fx")
        };
        vec![(tri(0.0), mat("a"), None), (tri(50.0), fx, None)]
    }

    #[test]
    fn effect_shapes_are_left_out_of_the_bounds_unless_drawn() {
        let hidden = Model::from_parts(effect_and_solid(), None, false).unwrap();
        assert_eq!(hidden.shapes.len(), 2);
        assert_eq!(hidden.bounds.unwrap().max, Vec3::new(1.0, 1.0, 0.0));
        let drawn = Model::from_parts(effect_and_solid(), None, true).unwrap();
        assert_eq!(drawn.bounds.unwrap().max, Vec3::new(51.0, 1.0, 0.0));
        // A model of effect shapes only has no box at all.
        let only = effect_and_solid().split_off(1);
        assert!(
            Model::from_parts(only, None, false)
                .unwrap()
                .bounds
                .is_none()
        );
    }

    #[test]
    fn texture_paths_are_deduplicated() {
        let m = Model::from_meshes([(tri(0.0), mat("a")), (tri(2.0), mat("b"))]).unwrap();
        assert_eq!(m.texture_paths(), ["a", "b", "textures/n.dds"]);
    }

    #[test]
    fn sky_shapes_are_kept_for_the_dome_only() {
        let dome = ModelOptions {
            sky_dome: true,
            ..ModelOptions::default()
        };
        assert!(keep_sky_shape(false, dome));
        assert!(!keep_sky_shape(true, dome));
        assert!(!keep_sky_shape(false, ModelOptions::default()));
        // The debug effect switch does not reveal sky shapes either.
        let dbg = ModelOptions {
            draw_effects: true,
            ..ModelOptions::default()
        };
        assert!(!keep_sky_shape(false, dbg));
        assert_eq!(SkyKind::from_object_type(2), SkyKind::Atmosphere);
        assert_eq!(SkyKind::from_object_type(3), SkyKind::Clouds);
        assert_eq!(SkyKind::from_object_type(5), SkyKind::Stars);
        assert_eq!(SkyKind::from_object_type(1), SkyKind::Other(1));
    }

    #[test]
    fn only_pure_distortion_refraction_shapes_are_effects() {
        let with = |diffuse: Option<&str>, refraction: bool| Material {
            refraction,
            textures: crate::material::TextureSlots {
                diffuse: diffuse.map(str::to_owned),
                ..Default::default()
            },
            ..Material::default()
        };
        // Heat shimmer: the "diffuse" is a normal map or a distortion tile.
        assert!(is_effect_material(
            &with(Some("textures/effects/vaportilenormal_n.dds"), true),
            None
        ));
        assert!(is_effect_material(
            &with(Some("textures/effects/vaportile01.dds"), true),
            None
        ));
        assert!(is_effect_material(
            &with(Some("textures/black.dds"), true),
            None
        ));
        assert!(is_effect_material(&with(None, true), None));
        // Refraction flag but a real colour map: drawn, without distortion.
        assert!(!is_effect_material(
            &with(Some("textures/architecture/windhelm/whoutwall.dds"), true),
            None
        ));
        // No refraction: ordinary.
        assert!(!is_effect_material(
            &with(Some("textures/effects/vaportilenormal_n.dds"), false),
            None
        ));
        assert!(is_effect_material(
            &Material::default(),
            Some("BSEffectShaderProperty")
        ));
    }

    #[test]
    fn editor_markers_are_recognised_by_exact_name() {
        assert!(is_editor_marker_name(Some("EditorMarker")));
        assert!(is_editor_marker_name(Some("editormarker")));
        assert!(!is_editor_marker_name(Some("EditorMarkerless")));
        assert!(!is_editor_marker_name(None));
    }

    #[test]
    fn distortion_and_particle_shapes_are_dropped_unless_opted_in() {
        let def = ModelOptions::default();
        let dbg = ModelOptions {
            draw_effects: true,
            ..ModelOptions::default()
        };
        assert!(keep_shape(false, false, false, def));
        // Heat shimmer needs a distortion pass: only in debug.
        assert!(!keep_shape(false, false, true, def));
        assert!(!keep_shape(false, true, false, def));
        assert!(keep_shape(false, false, true, dbg));
        assert!(keep_shape(false, true, false, dbg));
        // Editor markers stay hidden even in debug mode.
        assert!(!keep_shape(true, false, false, dbg));
        assert!(!is_effect_shader(Some("BSLightingShaderProperty")));
        assert!(!is_effect_shader(None));
        assert!(is_effect_shader(Some("BSEffectShaderProperty")));
        assert!(is_effect_shader(Some("BSWaterShaderProperty")));
        assert!(is_particle_system("NiParticleSystem"));
        assert!(is_particle_system("BSStripParticleSystem"));
        assert!(!is_particle_system("BSTriShape"));
    }

    #[test]
    fn water_shapes_keep_vertex_alpha_only_with_the_flag() {
        let water = |f1: u32| BSWaterShaderProperty {
            net: Default::default(),
            shader_flags1: f1,
            shader_flags2: 0x21,
            uv_offset: [0.0; 2],
            uv_scale: [1.0; 2],
            water_flags: 0xc4,
            water_direction: 1,
            unknown: 0,
        };
        let mesh = || sky_nif::Mesh {
            colors: vec![[10, 20, 30, 0], [10, 20, 30, 255]],
            ..Default::default()
        };
        // tundrastreambend01waterb: Vertex_Alpha | ZBuffer_Test.
        let mut m = mesh();
        water_vertex_alpha(&mut m, &water(0x8000_0008));
        assert_eq!(m.colors[0][3], 0);
        let mut m = mesh();
        water_vertex_alpha(&mut m, &water(0x8000_0000));
        assert!(m.colors.iter().all(|c| c[3] == 255));
    }

    fn stream_shader(direction: u8) -> BSWaterShaderProperty {
        BSWaterShaderProperty {
            net: Default::default(),
            shader_flags1: 0x8000_0008,
            shader_flags2: 0x21,
            uv_offset: [0.0; 2],
            uv_scale: [1.0; 2],
            water_flags: 0xc4,
            water_direction: direction,
            unknown: 0,
        }
    }

    /// A 500-unit-long strip whose V runs 0..2 along it (250 units per
    /// UV unit) and whose U runs 0..1 across 250 units.
    fn strip() -> sky_nif::Mesh {
        sky_nif::Mesh {
            positions: vec![
                [0.0, 0.0, 0.0],
                [250.0, 0.0, 0.0],
                [0.0, 500.0, 0.0],
                [250.0, 500.0, 0.0],
            ],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 2.0], [1.0, 2.0]],
            colors: vec![[255, 255, 255, 0]; 4],
            indices: vec![0, 1, 2, 1, 3, 2],
            ..Default::default()
        }
    }

    /// #209: stream meshes scroll their noise along the mesh UVs.
    #[test]
    fn stream_shapes_get_world_scaled_uvs_and_the_flow_mark() {
        let mut m = strip();
        water_flow_uvs(&mut m, &stream_shader(1));
        // 250 units per UV unit on both axes: the UVs are now in units.
        for (uv, want) in m.uvs.iter().zip([[0.0, 0.0], [250.0, 0.0], [0.0, 500.0]]) {
            assert!(
                (uv[0] - want[0]).abs() < 1.0 && (uv[1] - want[1]).abs() < 1.0,
                "{uv:?}"
            );
        }
        assert!(m.colors.iter().all(|c| c[0] == WATER_FLOW_RED));
        // The vertex alpha (the bank fade) is untouched.
        assert_eq!(m.colors[0][3], 0);
    }

    #[test]
    fn shapes_without_a_water_direction_keep_their_uvs_and_colours() {
        let mut m = strip();
        water_flow_uvs(&mut m, &stream_shader(0));
        assert_eq!(m.uvs, strip().uvs);
        assert!(m.colors.iter().all(|c| c[0] == 255));
    }

    /// Vanilla `apocontrolring01water` and `apofakewater` have no water
    /// direction and authored vertex red below 128: they must not read as
    /// flowing.
    #[test]
    fn authored_vertex_red_never_marks_a_shape_as_flowing() {
        for direction in [0, 1] {
            // Direction 1 with no UVs cannot flow either.
            let mut m = strip();
            if direction == 1 {
                m.uvs.clear();
            }
            m.colors = vec![[10, 255, 255, 255]; 4];
            water_flow_uvs(&mut m, &stream_shader(direction));
            assert!(m.colors.iter().all(|c| c[0] == 255), "{direction}");
            assert_eq!(m.colors[0][1..], [255, 255, 255]);
        }
    }

    #[test]
    fn a_stream_without_colours_gets_them_for_the_mark() {
        let mut m = strip();
        m.colors.clear();
        water_flow_uvs(&mut m, &stream_shader(3));
        assert_eq!(m.colors, vec![[WATER_FLOW_RED, 255, 255, 255]; 4]);
    }

    #[test]
    fn hostile_water_uvs_are_left_alone() {
        // Missing UVs, mismatched UVs, indices out of range, NaN, and a
        // mesh whose UVs are all one point: none can scale anything.
        let mut none = strip();
        none.uvs.clear();
        water_flow_uvs(&mut none, &stream_shader(1));
        assert!(none.uvs.is_empty() && none.colors.iter().all(|c| c[0] == 255));
        let mut short = strip();
        short.uvs.pop();
        let before = short.uvs.clone();
        water_flow_uvs(&mut short, &stream_shader(1));
        assert_eq!(short.uvs, before);
        let wild = [0u16, 9, 60000, 1, 2, 3];
        assert_eq!(
            world_units_per_uv(&strip().positions, &strip().uvs, &wild),
            Some(250.0)
        );
        let nan = vec![[f32::NAN, 0.0, 0.0]; 4];
        assert_eq!(
            world_units_per_uv(&nan, &strip().uvs, &strip().indices),
            None
        );
        let flat = vec![[0.5, 0.5]; 4];
        assert_eq!(
            world_units_per_uv(&strip().positions, &flat, &strip().indices),
            None
        );
        let mut m = strip();
        m.uvs = flat;
        water_flow_uvs(&mut m, &stream_shader(1));
        assert!(m.colors.iter().all(|c| c[0] == 255));
    }

    #[test]
    fn garbage_bytes_fail_cleanly() {
        assert!(Model::from_nif_bytes(b"not a nif").is_err());
    }
}
