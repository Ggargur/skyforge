//! A NIF file decoded into GPU-ready shapes (CPU side, runs on workers).

use glam::Mat4;
use sky_nif::{Mesh, Nif};

use crate::error::Result;
use crate::material::Material;
use crate::mesh::{Aabb, PackedMesh, pack_mesh};

/// Shapes named `EditorMarker` are editor-only helpers inside otherwise
/// visible models (catapult `fireweaponmarker.nif`, `impactmarker01.nif`
/// ...); the game never draws them.
pub fn is_editor_marker_shape(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.eq_ignore_ascii_case("EditorMarker"))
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
        let nif = Nif::parse(bytes)?;
        Model::from_nif(&nif)
    }

    /// Editor markers are hidden per reference by the base record's
    /// "Is Marker" flag (`sky_world::Instance::is_marker`), never by NIF
    /// content: `BSXFlags` bit 0x20 is also set on visible meshes (traps,
    /// effects).
    pub fn from_nif(nif: &Nif) -> Result<Model> {
        let mut parts = Vec::new();
        for mesh in nif.meshes() {
            let mesh = mesh?;
            let hidden = nif
                .block(mesh.block)
                .and_then(|b| b.av_object())
                .is_some_and(|av| av.flags & 1 != 0);
            if hidden || is_editor_marker_shape(mesh.name.as_deref()) {
                continue;
            }
            let material = Material::for_mesh(nif, &mesh);
            parts.push((mesh, material));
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
    fn editor_marker_shapes_are_recognised_by_name() {
        assert!(is_editor_marker_shape(Some("EditorMarker")));
        assert!(is_editor_marker_shape(Some("editormarker")));
        assert!(!is_editor_marker_shape(Some("EditorMarkerless")));
        assert!(!is_editor_marker_shape(None));
    }

    #[test]
    fn garbage_bytes_fail_cleanly() {
        assert!(Model::from_nif_bytes(b"not a nif").is_err());
    }
}
