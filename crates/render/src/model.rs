//! A NIF file decoded into GPU-ready shapes (CPU side, runs on workers).

use glam::Mat4;
use sky_nif::{Mesh, Nif};

use crate::error::Result;
use crate::material::{Material, Shading};
use crate::mesh::{Aabb, PackedMesh, pack_mesh};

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
    /// Debug: also draw effect shapes (`BSEffectShaderProperty`, particle
    /// systems). Off by default: without the effect shader's controllers
    /// and billboarding (#9) they show as static white or pink geometry.
    pub draw_effects: bool,
}

/// Whether a shape's shader property (by block type) needs a shader path
/// this renderer lacks: anything but `BSLightingShaderProperty`
/// (`BSEffectShaderProperty`, `BSWaterShaderProperty`, sky...). Shapes
/// without a shader property are ordinary geometry.
pub fn is_effect_shader(shader_type: Option<&str>) -> bool {
    shader_type.is_some_and(|t| t != "BSLightingShaderProperty")
}

/// Whether a shape is drawn: never under an `EditorMarker`; effect-shaded
/// or particle shapes only with [`ModelOptions::draw_effects`].
pub fn keep_shape(
    under_marker: bool,
    under_particles: bool,
    effect: bool,
    opts: ModelOptions,
) -> bool {
    !under_marker && (opts.draw_effects || (!under_particles && !effect))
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
    pub mesh: PackedMesh,
    pub material: Material,
}

/// All drawable shapes of a NIF, in model-root space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub shapes: Vec<ModelShape>,
    /// Model-space bounds of every shape.
    pub bounds: Option<Aabb>,
}

impl Model {
    /// Packs shapes, dropping ones with no triangles.
    pub fn from_meshes(parts: impl IntoIterator<Item = (Mesh, Material)>) -> Result<Model> {
        let mut shapes = Vec::new();
        for (mesh, material) in parts {
            let packed = pack_mesh(&mesh)?;
            if packed.indices.is_empty() {
                continue;
            }
            shapes.push(ModelShape {
                name: mesh.name,
                mesh: packed,
                material,
            });
        }
        let bounds = shapes
            .iter()
            .filter_map(|s| Some(s.mesh.bounds?.transformed(&s.mesh.transform)))
            .reduce(|a, b| a.union(&b));
        Ok(Model { shapes, bounds })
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
        let flags = cull_flags(nif);
        let mut parts = Vec::new();
        for mesh in nif.meshes() {
            let mesh = mesh?;
            let hidden = nif
                .block(mesh.block)
                .and_then(|b| b.av_object())
                .is_some_and(|av| av.flags & 1 != 0);
            if hidden {
                continue;
            }
            let (marker, particles) = flags
                .get(mesh.block as usize)
                .copied()
                .flatten()
                .unwrap_or((is_editor_marker_name(mesh.name.as_deref()), false));
            let material = Material::for_mesh(nif, &mesh);
            let shader_type = mesh.shader_property.and_then(|i| nif.type_name(i));
            let effect = material.shading == Shading::Effect || is_effect_shader(shader_type);
            if keep_shape(marker, particles, effect, opts) {
                parts.push((mesh, material));
            }
        }
        Model::from_meshes(parts)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::TextureSlots;
    use glam::Vec3;
    use sky_nif::Transform;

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
    fn texture_paths_are_deduplicated() {
        let m = Model::from_meshes([(tri(0.0), mat("a")), (tri(2.0), mat("b"))]).unwrap();
        assert_eq!(m.texture_paths(), ["a", "b", "textures/n.dds"]);
    }

    #[test]
    fn editor_markers_are_recognised_by_exact_name() {
        assert!(is_editor_marker_name(Some("EditorMarker")));
        assert!(is_editor_marker_name(Some("editormarker")));
        assert!(!is_editor_marker_name(Some("EditorMarkerless")));
        assert!(!is_editor_marker_name(None));
    }

    #[test]
    fn effect_and_particle_shapes_are_dropped_unless_opted_in() {
        let def = ModelOptions::default();
        let dbg = ModelOptions { draw_effects: true };
        assert!(keep_shape(false, false, false, def));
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
    fn garbage_bytes_fail_cleanly() {
        assert!(Model::from_nif_bytes(b"not a nif").is_err());
    }
}
