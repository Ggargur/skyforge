//! The scene's part of finding a blow's place on a body (see
//! [`crate::body`]).

use glam::Vec3;
use sky_vfs::normalize_path;

use super::Scene;
use crate::body::{Surface, wound_on};

impl Scene {
    /// Where a blow struck from `from` lands on the actor `key` as it is
    /// posed now ([`wound_on`]); `None` when no skinned shape of it is
    /// drawn.
    pub fn actor_wound(&self, key: &str, from: Vec3, stray: (f32, f32)) -> Option<Vec3> {
        let a = self
            .posed
            .get(*self.posed_index.get(&normalize_path(key))?)?;
        let surfaces: Vec<Surface> = a
            .skinned
            .clone()
            .filter_map(|k| {
                let item = self.actor_skinned.get(k)?;
                let mesh = self.skinned_body.get(k)?.as_ref()?;
                let bones = self.palette.get(item.palette as usize..)?;
                let vertices = mesh
                    .posed(bones, item.morph)
                    .into_iter()
                    .map(|p| item.transform.transform_point3(p))
                    .collect();
                let triangles = item
                    .ranges
                    .iter()
                    .filter_map(|r| mesh.indices.get(r.start as usize..r.end as usize))
                    .flat_map(|i| i.as_chunks::<3>().0.iter().copied())
                    .collect();
                Some(Surface {
                    vertices,
                    triangles,
                })
            })
            .collect();
        wound_on(&surfaces, from, stray)
    }
}
