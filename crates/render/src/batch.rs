//! Placed instances → instanced draw batches.
//!
//! Opaque and alpha-tested draws are grouped by `(material, mesh)` so each
//! group is one instanced draw. Blended draws are sorted back to front by
//! distance from the eye; only *adjacent* draws sharing a key are merged,
//! which keeps the painter's order intact. Blended draws whose
//! `NiAlphaProperty` sets "No Sorter" are not sorted: they follow the
//! sorted ones in submission order.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// A model placed in the world. The input contract for world streaming:
/// `model` is a VFS path (`meshes/...nif`), `transform` model → world.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// For an actor, only the key it is added and removed by.
    pub model: String,
    pub transform: Mat4,
    /// Set for actors: drawn from these parts, skinned to the skeleton.
    pub actor: Option<std::sync::Arc<crate::actor::ActorRecipe>>,
    /// The emittance source (a caller-chosen id, e.g. the global FormID of
    /// the reference's `XEMI`) whose colour
    /// ([`crate::Scene::set_emittance`]) multiplies the emissive colour
    /// of the model's `External_Emittance` shapes. `None`: they keep the
    /// NIF's own colour.
    pub emittance: Option<u64>,
    /// The base record's alternate textures (see [`crate::alternate`]):
    /// the model draws some shapes with other texture sets. `None` (or no
    /// sets): the NIF's own.
    pub alternate: Option<std::sync::Arc<crate::alternate::AlternateTextures>>,
    /// The water type (a caller-chosen id, e.g. the global FormID of a
    /// water activator's `WNAM`) whose style ([`crate::Scene::set_water_type`])
    /// the model's `BSWaterShaderProperty` shapes are drawn with. `None`
    /// (or an id with no style): the scene's mesh water style.
    pub water: Option<u64>,
    /// The reference of a `STAT`: nothing of it moves, whatever bodies
    /// its model has. The renderer does not read it.
    pub still: bool,
}

impl Instance {
    /// A placed model.
    pub fn new(model: impl Into<String>, transform: Mat4) -> Instance {
        Instance {
            model: model.into(),
            transform,
            actor: None,
            emittance: None,
            alternate: None,
            water: None,
            still: false,
        }
    }
}

/// Identifies uploaded geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

/// Identifies an uploaded material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MaterialId(pub u32);

/// One shape to draw once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem {
    pub mesh: MeshId,
    pub material: MaterialId,
    /// Shape → world.
    pub transform: Mat4,
    /// Drawn in the sorted transparent pass.
    pub blended: bool,
    /// World-space point used for back-to-front sorting.
    pub center: Vec3,
    /// Blended but exempt from sorting (`NiAlphaProperty` "No Sorter").
    pub no_sort: bool,
    /// The instance's external emittance colour (gamma encoded, as
    /// stored), if it has one.
    pub emittance: Option<[f32; 3]>,
    /// Water shapes: the renderer's slot of the instance's water style
    /// (see [`Instance::water`]); `None` for the mesh water style.
    pub water: Option<u32>,
}

/// Per-instance vertex data: the model matrix, column-major, and the
/// external emittance colour (alpha 1 when set, else all zero).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct InstanceRaw {
    pub model: [[f32; 4]; 4],
    pub emittance: [f32; 4],
}

impl InstanceRaw {
    /// An instance without emittance.
    pub fn new(model: Mat4) -> InstanceRaw {
        InstanceRaw {
            model: model.to_cols_array_2d(),
            emittance: [0.0; 4],
        }
    }

    pub const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4,
        9 => Float32x4,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<InstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Skin tone and hair colour of an actor, each packed as RGBA8 (gamma
/// encoded, alpha 255) or 0 when not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActorTint {
    pub skin: u32,
    pub hair: u32,
}

impl ActorTint {
    /// An all-zero skin tone counts as unset: a `QNAM` left at zero would
    /// otherwise overlay the skin to black.
    pub fn new(skin: Option<[f32; 3]>, hair: Option<[f32; 3]>) -> ActorTint {
        let skin = skin.filter(|c| *c != [0.0; 3]);
        ActorTint {
            skin: Self::pack(skin),
            hair: Self::pack(hair),
        }
    }

    fn pack(c: Option<[f32; 3]>) -> u32 {
        c.map_or(0, |c| {
            let b = c.map(|x| {
                if x.is_finite() {
                    (x.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            });
            u32::from_le_bytes([b[0], b[1], b[2], 255])
        })
    }
}

/// One skinned shape of an actor to draw once.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinnedItem {
    pub mesh: MeshId,
    pub material: MaterialId,
    /// Actor → world.
    pub transform: Mat4,
    /// First matrix of the shape's bones in the bone palette.
    pub palette: u32,
    /// Weight morph factor (see [`crate::skin::morph_factor`]).
    pub morph: f32,
    pub tint: ActorTint,
    /// Index ranges to draw (visible partitions).
    pub ranges: Vec<Range<u32>>,
    pub blended: bool,
    /// World-space point used for back-to-front sorting.
    pub center: Vec3,
}

/// Per-instance data of a skinned draw: model matrix, palette base, morph
/// factor and the packed skin tone and hair colour (80 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkinnedInstanceRaw {
    pub model: [[f32; 4]; 4],
    pub palette: u32,
    pub morph: f32,
    pub skin: u32,
    pub hair: u32,
}

impl SkinnedInstanceRaw {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4,
        12 => Uint32,
        13 => Float32,
        14 => Uint32x2,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<SkinnedInstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Per-instance data of a blood draw (`vs_blood`): the actor's transform,
/// the rows taking the shape's vertices into the decal's box, and the
/// shape's palette and weight morph.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct BloodInstanceRaw {
    pub model: [[f32; 4]; 4],
    pub rows: [[f32; 4]; 3],
    pub palette: u32,
    pub morph: f32,
}

impl BloodInstanceRaw {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        12 => Uint32,
        13 => Float32,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<BloodInstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One decal over one skinned shape.
#[derive(Debug, Clone, PartialEq)]
pub struct BloodDraw {
    pub mesh: MeshId,
    pub material: MaterialId,
    pub ranges: Vec<Range<u32>>,
    pub instance: BloodInstanceRaw,
}

/// One skinned draw: `instance` indexes [`FramePlan::skinned_instances`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinnedBatch {
    pub mesh: MeshId,
    pub material: MaterialId,
    pub instance: u32,
    pub ranges: Vec<Range<u32>>,
}

/// One instanced draw: `instances` indexes [`FramePlan::instances`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub mesh: MeshId,
    pub material: MaterialId,
    pub instances: Range<u32>,
    /// Water shapes: the water style slot of every instance of the batch
    /// ([`DrawItem::water`]).
    pub water: Option<u32>,
}

/// Everything to draw this frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FramePlan {
    pub instances: Vec<InstanceRaw>,
    pub opaque: Vec<Batch>,
    /// In draw order: sorted far to near, then "No Sorter" draws in
    /// submission order.
    pub blended: Vec<Batch>,
    pub skinned_instances: Vec<SkinnedInstanceRaw>,
    /// Drawn after the opaque batches, before the blended ones: opaque
    /// shapes grouped by material, then blended ones far to near.
    pub skinned: Vec<SkinnedBatch>,
    /// Blood on the skinned shapes, drawn right after them.
    pub blood: Vec<BloodDraw>,
    /// The first person view model ([`crate::ActorRecipe::view_model`]):
    /// drawn last, after a depth clear, with the view model's camera.
    /// Its instances follow the others' in [`FramePlan::instances`] and
    /// [`FramePlan::skinned_instances`].
    pub view_model: ViewModelPlan,
    /// What is held close before the eye with its own projection
    /// ([`crate::Scene::set_moving_close_up`]): drawn over the world, under
    /// the view model, after a depth clear of its own.
    pub close_up: Option<(crate::CloseUp, ViewModelPlan)>,
    /// Particle quads (world space), drawn after the blended batches.
    pub particles: ParticleFrame,
    /// The item menus' chosen item, in the space of
    /// [`crate::item_view`]: drawn last over the finished frame, with that
    /// view's eye and light.
    pub item: ViewModelPlan,
    /// The sun's shadow maps ([`crate::Scene::add_sun_shadows`]), drawn
    /// before all else.
    pub shadows: crate::shadow::ShadowPlan,
}

impl FramePlan {
    /// Adds the instanced draws of `over` after this plan's own, in the
    /// same pass: what a second scene draws comes over the first's
    /// without being sorted among its blended shapes (a menu's stars over
    /// its sky, whose domes would otherwise sort nearer). Only the
    /// instanced batches are taken (not skinned actors, the view model or
    /// particles).
    pub fn append_over(&mut self, over: FramePlan) {
        let shift = u32::try_from(self.instances.len()).unwrap_or(u32::MAX);
        let moved = |b: Batch| Batch {
            instances: b.instances.start.saturating_add(shift)
                ..b.instances.end.saturating_add(shift),
            ..b
        };
        self.instances.extend(over.instances);
        self.opaque.extend(over.opaque.into_iter().map(moved));
        self.blended.extend(over.blended.into_iter().map(moved));
    }
}

/// The view model's draws (see [`FramePlan::view_model`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewModelPlan {
    pub opaque: Vec<Batch>,
    pub skinned: Vec<SkinnedBatch>,
    pub blended: Vec<Batch>,
}

impl ViewModelPlan {
    pub fn is_empty(&self) -> bool {
        self.opaque.is_empty() && self.skinned.is_empty() && self.blended.is_empty()
    }
}

/// The particles of a frame: quads in world space and the draws over
/// them, far to near.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParticleFrame {
    pub vertices: Vec<crate::mesh::Vertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<ParticleDraw>,
    /// Draws over the same quads, made in the view model pass: the first
    /// person hand art ([`crate::Scene::set_view_model_effect`]).
    pub view_model_draws: Vec<ParticleDraw>,
}

/// One particle system's quads.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleDraw {
    pub material: MaterialId,
    pub indices: Range<u32>,
    /// World-space centre, for sorting.
    pub center: Vec3,
}

impl ParticleFrame {
    /// Sorts the draws far to near from `eye`.
    pub fn sort(&mut self, eye: Vec3) {
        for draws in [&mut self.draws, &mut self.view_model_draws] {
            draws.sort_by(|a, b| {
                b.center
                    .distance_squared(eye)
                    .total_cmp(&a.center.distance_squared(eye))
            });
        }
    }
}

impl FramePlan {
    pub fn draw_count(&self) -> usize {
        let v = &self.view_model;
        self.opaque.len()
            + self.blended.len()
            + self.skinned.len()
            + v.opaque.len()
            + v.skinned.len()
            + v.blended.len()
            + self.item.opaque.len()
            + self.item.blended.len()
            + self
                .close_up
                .as_ref()
                .map_or(0, |(_, c)| c.opaque.len() + c.blended.len())
    }

    /// Adds skinned draws (see [`FramePlan::skinned`]) for a camera at
    /// `eye`; items with nothing visible are dropped.
    pub fn add_skinned<'a, I>(&mut self, items: I, eye: Vec3)
    where
        I: IntoIterator<Item = &'a SkinnedItem>,
        I::IntoIter: Clone,
    {
        let batches = self.skinned_batches(items, eye);
        self.skinned.extend(batches);
    }

    /// Adds a shadow map with what is drawn into it (see
    /// [`FramePlan::shadows`]). Blended shapes that throw none are left out
    /// by the renderer, which knows their materials.
    pub fn add_shadow_map<'a, I>(
        &mut self,
        cascade: crate::shadow::Cascade,
        items: &[DrawItem],
        skinned: I,
    ) where
        I: IntoIterator<Item = &'a SkinnedItem>,
        I::IntoIter: Clone,
    {
        let mut order: Vec<&DrawItem> = items.iter().collect();
        order.sort_by_key(|d| (d.material, d.mesh));
        let opaque = push_runs(&mut self.instances, order.into_iter());
        let skinned = self.skinned_batches(skinned, Vec3::ZERO);
        self.shadows.maps.push(crate::shadow::CascadePlan {
            cascade,
            opaque,
            skinned,
        });
    }

    /// Adds the view model's draws: its unskinned shapes (`items`, a
    /// held weapon) and its skinned ones, for a camera at `eye`.
    pub fn add_view_model(&mut self, items: &[DrawItem], skinned: &[SkinnedItem], eye: Vec3) {
        self.view_model = self.own_pass(items, skinned, eye);
    }

    /// Adds the close up's draws (see [`FramePlan::close_up`]); nothing to
    /// draw leaves none.
    pub fn add_close_up(&mut self, view: crate::CloseUp, items: &[DrawItem], eye: Vec3) {
        let list = self.own_pass(items, &[], eye);
        self.close_up = (!list.is_empty()).then_some((view, list));
    }

    /// Adds the item view's draws (see [`FramePlan::item`]).
    pub fn add_item(&mut self, items: &[DrawItem]) {
        self.item = self.own_pass(items, &[], glam::Vec3::ZERO);
    }

    /// The draws of a pass of its own, far to near from `eye`.
    fn own_pass(
        &mut self,
        items: &[DrawItem],
        skinned: &[SkinnedItem],
        eye: Vec3,
    ) -> ViewModelPlan {
        let mut opaque: Vec<&DrawItem> = items.iter().filter(|d| !d.blended).collect();
        opaque.sort_by_key(|d| (d.material, d.mesh));
        let mut blended: Vec<(f32, &DrawItem)> = items
            .iter()
            .filter(|d| d.blended)
            .map(|d| (d.center.distance_squared(eye), d))
            .collect();
        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        ViewModelPlan {
            opaque: push_runs(&mut self.instances, opaque.into_iter()),
            blended: push_runs(&mut self.instances, blended.into_iter().map(|(_, d)| d)),
            skinned: self.skinned_batches(skinned, eye),
        }
    }

    fn skinned_batches<'a, I>(&mut self, items: I, eye: Vec3) -> Vec<SkinnedBatch>
    where
        I: IntoIterator<Item = &'a SkinnedItem>,
        I::IntoIter: Clone,
    {
        let items = items.into_iter();
        let mut out = Vec::new();
        let mut opaque: Vec<&SkinnedItem> = items.clone().filter(|d| !d.blended).collect();
        opaque.sort_by_key(|d| (d.material, d.mesh));
        let mut blended: Vec<(f32, &SkinnedItem)> = items
            .filter(|d| d.blended)
            .map(|d| (d.center.distance_squared(eye), d))
            .collect();
        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        for d in opaque
            .into_iter()
            .chain(blended.into_iter().map(|(_, d)| d))
        {
            if d.ranges.iter().all(|r| r.is_empty()) {
                continue;
            }
            let instance = self.skinned_instances.len() as u32;
            self.skinned_instances.push(SkinnedInstanceRaw {
                model: d.transform.to_cols_array_2d(),
                palette: d.palette,
                morph: d.morph,
                skin: d.tint.skin,
                hair: d.tint.hair,
            });
            out.push(SkinnedBatch {
                mesh: d.mesh,
                material: d.material,
                instance,
                ranges: d.ranges.clone(),
            });
        }
        out
    }
}

/// Groups and orders draw items for a camera at `eye`.
pub fn plan_frame(items: &[DrawItem], eye: Vec3) -> FramePlan {
    let mut opaque: Vec<&DrawItem> = items.iter().filter(|d| !d.blended).collect();
    opaque.sort_by_key(|d| (d.material, d.mesh, d.water));
    let mut blended: Vec<(f32, &DrawItem)> = items
        .iter()
        .filter(|d| d.blended && !d.no_sort)
        .map(|d| (d.center.distance_squared(eye), d))
        .collect();
    blended.sort_by(|a, b| b.0.total_cmp(&a.0));
    let unsorted = items.iter().filter(|d| d.blended && d.no_sort);

    let mut plan = FramePlan::default();
    plan.opaque = push_runs(&mut plan.instances, opaque.into_iter());
    plan.blended = push_runs(
        &mut plan.instances,
        blended.into_iter().map(|(_, d)| d).chain(unsorted),
    );
    plan
}

/// Appends instances in order, merging consecutive items with equal keys.
fn push_runs<'a>(
    out: &mut Vec<InstanceRaw>,
    items: impl Iterator<Item = &'a DrawItem>,
) -> Vec<Batch> {
    let mut batches: Vec<Batch> = Vec::new();
    for d in items {
        let i = out.len() as u32;
        out.push(InstanceRaw {
            model: d.transform.to_cols_array_2d(),
            emittance: d.emittance.map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0]),
        });
        match batches.last_mut() {
            Some(b) if b.mesh == d.mesh && b.material == d.material && b.water == d.water => {
                b.instances.end = i + 1
            }
            _ => batches.push(Batch {
                mesh: d.mesh,
                material: d.material,
                instances: i..i + 1,
                water: d.water,
            }),
        }
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(mesh: u32, material: u32, x: f32, blended: bool) -> DrawItem {
        let transform = Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        DrawItem {
            mesh: MeshId(mesh),
            material: MaterialId(material),
            transform,
            blended,
            center: Vec3::new(x, 0.0, 0.0),
            no_sort: false,
            emittance: None,
            water: None,
        }
    }

    /// #110: instances of one water mesh with different water types are
    /// drawn as separate batches, each with its style.
    #[test]
    fn water_styles_split_batches() {
        let with = |x: f32, w: Option<u32>| DrawItem {
            water: w,
            ..item(1, 0, x, false)
        };
        let items = [
            with(0.0, Some(2)),
            with(1.0, None),
            with(2.0, Some(2)),
            with(3.0, Some(5)),
        ];
        let p = plan_frame(&items, Vec3::ZERO);
        let mut runs: Vec<(Option<u32>, usize)> = p
            .opaque
            .iter()
            .map(|b| (b.water, b.instances.len()))
            .collect();
        runs.sort();
        assert_eq!(runs, [(None, 1), (Some(2), 2), (Some(5), 1)]);
    }

    #[test]
    fn the_view_model_is_planned_apart_after_the_world() {
        let mut p = plan_frame(&[item(1, 0, 0.0, false)], Vec3::ZERO);
        let skinned = SkinnedItem {
            mesh: MeshId(3),
            material: MaterialId(1),
            transform: Mat4::IDENTITY,
            palette: 0,
            morph: 0.0,
            tint: ActorTint::default(),
            ranges: std::iter::once(0..3).collect(),
            blended: false,
            center: Vec3::ZERO,
        };
        p.add_skinned(std::slice::from_ref(&skinned), Vec3::ZERO);
        assert!(p.view_model.is_empty());
        p.add_view_model(
            &[item(2, 0, 5.0, false), item(4, 0, 6.0, true)],
            &[SkinnedItem {
                mesh: MeshId(5),
                ..skinned
            }],
            Vec3::ZERO,
        );
        assert_eq!(p.opaque.len(), 1, "the world's draws stay");
        assert_eq!(p.skinned.len(), 1);
        let v = &p.view_model;
        assert_eq!(v.opaque[0].mesh, MeshId(2));
        assert_eq!(v.blended[0].mesh, MeshId(4));
        assert_eq!(v.skinned[0].mesh, MeshId(5));
        assert_eq!(v.opaque[0].instances, 1..2, "after the world's instances");
        assert_eq!(v.skinned[0].instance, 1);
        assert_eq!(p.draw_count(), 5);
    }

    #[test]
    fn instances_carry_their_emittance_colour() {
        let mut lit = item(1, 0, 0.0, false);
        lit.emittance = Some([0.9, 0.7, 0.2]);
        let p = plan_frame(&[lit, item(1, 0, 1.0, false)], Vec3::ZERO);
        assert_eq!(p.opaque.len(), 1, "emittance does not split a batch");
        let e: Vec<[f32; 4]> = p.instances.iter().map(|i| i.emittance).collect();
        assert!(e.contains(&[0.9, 0.7, 0.2, 1.0]));
        assert!(e.contains(&[0.0; 4]), "none: all zero");
    }

    #[test]
    fn no_sorter_draws_follow_sorted_ones_in_submission_order() {
        let mut near = item(7, 0, 1.0, true);
        near.no_sort = true;
        let mut far = item(8, 0, 90.0, true);
        far.no_sort = true;
        let items = [near, item(1, 0, 10.0, true), far, item(2, 0, 50.0, true)];
        let p = plan_frame(&items, Vec3::ZERO);
        let order: Vec<u32> = p.blended.iter().map(|b| b.mesh.0).collect();
        assert_eq!(order, [2, 1, 7, 8]);
    }

    #[test]
    fn a_plan_appended_over_another_draws_after_it_with_its_own_instances() {
        let mut under = plan_frame(
            &[item(1, 0, 90.0, true), item(2, 0, 0.0, false)],
            Vec3::ZERO,
        );
        let over = plan_frame(&[item(7, 0, 1.0, true), item(8, 0, 2.0, true)], Vec3::ZERO);
        let (n, m) = (under.instances.len(), over.instances.len());
        let first = under.blended[0].clone();
        under.append_over(over.clone());
        // Drawn after, though nearer than the first plan's shapes.
        let order: Vec<u32> = under.blended.iter().map(|b| b.mesh.0).collect();
        assert_eq!(order, [1, 8, 7]);
        assert_eq!(under.blended[0], first);
        assert_eq!(under.instances.len(), n + m);
        // Each batch still reads its own instance's matrix.
        for (b, from) in under.blended[1..].iter().zip(&over.blended) {
            let (i, j) = (b.instances.start as usize, from.instances.start as usize);
            assert_eq!(under.instances[i], over.instances[j]);
        }
    }

    fn skinned(mesh: u32, material: u32, x: f32, blended: bool) -> SkinnedItem {
        SkinnedItem {
            mesh: MeshId(mesh),
            material: MaterialId(material),
            transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            palette: mesh * 10,
            morph: 0.5,
            tint: ActorTint::new(Some([1.0, 0.5, 0.0]), None),
            ranges: std::iter::once(0..3).collect(),
            blended,
            center: Vec3::new(x, 0.0, 0.0),
        }
    }

    #[test]
    fn skinned_draws_opaque_by_material_then_blended_far_to_near() {
        let mut hidden = skinned(9, 0, 0.0, false);
        hidden.ranges = std::iter::once(3..3).collect();
        let items = [
            skinned(1, 2, 0.0, false),
            skinned(2, 0, 5.0, true),
            skinned(3, 1, 0.0, false),
            skinned(4, 0, 50.0, true),
            hidden,
        ];
        let mut p = FramePlan::default();
        p.add_skinned(&items, Vec3::ZERO);
        let order: Vec<u32> = p.skinned.iter().map(|b| b.mesh.0).collect();
        assert_eq!(order, [3, 1, 4, 2], "fully hidden shapes are dropped");
        let first = &p.skinned_instances[p.skinned[0].instance as usize];
        assert_eq!((first.palette, first.morph), (30, 0.5));
        assert_eq!(size_of::<SkinnedInstanceRaw>(), 80);
        assert_eq!(
            (first.skin.to_le_bytes(), first.hair),
            ([255, 128, 0, 255], 0),
            "skin tone packed as RGBA8, no hair colour"
        );
        assert_eq!(p.draw_count(), 4);
    }

    #[test]
    fn tints_pack_as_rgba8_and_unset_is_zero() {
        assert_eq!(ActorTint::new(None, None), ActorTint::default());
        let t = ActorTint::new(Some([2.0, -1.0, f32::NAN]), Some([0.0, 0.2, 1.0]));
        assert_eq!(t.skin.to_le_bytes(), [255, 0, 0, 255], "clamped, NaN is 0");
        assert_eq!(t.hair.to_le_bytes(), [0, 51, 255, 255]);
        // An all-zero skin tone (QNAM left empty) is no tone, not black.
        assert_eq!(ActorTint::new(Some([0.0; 3]), None).skin, 0);
    }

    #[test]
    fn instance_layout_is_a_mat4_and_a_colour() {
        assert_eq!(size_of::<InstanceRaw>(), 80);
        assert_eq!(
            InstanceRaw::layout().step_mode,
            wgpu::VertexStepMode::Instance
        );
    }

    #[test]
    fn opaque_items_group_by_mesh_and_material() {
        let items = [
            item(1, 0, 0.0, false),
            item(2, 0, 1.0, false),
            item(1, 0, 2.0, false),
            item(1, 1, 3.0, false),
        ];
        let p = plan_frame(&items, Vec3::ZERO);
        assert_eq!(p.opaque.len(), 3);
        let b = p
            .opaque
            .iter()
            .find(|b| b.mesh == MeshId(1) && b.material == MaterialId(0))
            .unwrap();
        assert_eq!(b.instances.len(), 2);
        let xs: Vec<f32> = b
            .instances
            .clone()
            .map(|i| p.instances[i as usize].model[3][0])
            .collect();
        assert_eq!(xs, [0.0, 2.0]);
        assert_eq!(p.instances.len(), 4);
    }

    #[test]
    fn blended_items_sort_far_to_near() {
        let items = [
            item(1, 0, 5.0, true),
            item(2, 0, 50.0, true),
            item(3, 0, 20.0, true),
        ];
        let p = plan_frame(&items, Vec3::ZERO);
        let order: Vec<u32> = p.blended.iter().map(|b| b.mesh.0).collect();
        assert_eq!(order, [2, 3, 1]);
        assert!(p.opaque.is_empty());
    }

    #[test]
    fn blended_merge_only_adjacent_equal_keys() {
        // Same key at 30 and 20 with a different key at 25 between them.
        let items = [
            item(1, 0, 30.0, true),
            item(2, 0, 25.0, true),
            item(1, 0, 20.0, true),
            item(1, 0, 19.0, true),
        ];
        let p = plan_frame(&items, Vec3::ZERO);
        let runs: Vec<(u32, usize)> = p
            .blended
            .iter()
            .map(|b| (b.mesh.0, b.instances.len()))
            .collect();
        assert_eq!(runs, [(1, 1), (2, 1), (1, 2)]);
    }

    #[test]
    fn instance_ranges_index_shared_buffer() {
        let items = [item(1, 0, 0.0, false), item(1, 0, 9.0, true)];
        let p = plan_frame(&items, Vec3::ZERO);
        assert_eq!(p.opaque[0].instances, 0..1);
        assert_eq!(p.blended[0].instances, 1..2);
        assert_eq!(p.draw_count(), 2);
    }
}
