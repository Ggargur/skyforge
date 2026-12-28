//! The scene's part of blows and blood on bodies (see [`crate::body`]).

use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_vfs::normalize_path;

use super::Scene;
use crate::batch::{BloodDraw, BloodInstanceRaw, SkinnedItem};
use crate::body::{ActorWound, BodyMesh, Surface, decal_box, wound_on};
use crate::skin::{ShapeSkin, Skeleton, palette};

/// A skinned draw's shape, for blows: its vertices and the matrix taking
/// them to the skeleton's rest pose (and back).
#[derive(Clone)]
pub(super) struct SkinnedBody {
    mesh: Arc<BodyMesh>,
    to_rest: Mat4,
    to_shape: Mat4,
}

impl SkinnedBody {
    pub(super) fn new(mesh: &Arc<BodyMesh>, skin: &ShapeSkin, skeleton: &Skeleton) -> SkinnedBody {
        let to_rest = palette(skin, skeleton)
            .get(mesh.main_bone)
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        SkinnedBody {
            mesh: Arc::clone(mesh),
            to_rest,
            to_shape: to_rest.inverse(),
        }
    }
}

/// One decal on a body.
pub(super) struct BodyDecal {
    actor: String,
    pub(super) model: String,
    /// The rest pose to the decal's box.
    to_box: Mat4,
    /// The sphere of the rest pose that holds the box.
    centre: Vec3,
    reach: f32,
}

impl Scene {
    /// The shapes drawn of the actor `key` (a normalised path) that blows
    /// can land on, with their draws.
    fn body(&self, key: &str) -> impl Iterator<Item = (&SkinnedItem, &SkinnedBody)> {
        let a = self.posed_index.get(key).and_then(|&i| self.posed.get(i));
        let range = a.map_or(0..0, |a| a.skinned.clone());
        range.filter_map(|k| {
            Some((
                self.actor_skinned.get(k)?,
                self.skinned_body.get(k)?.as_ref()?,
            ))
        })
    }

    /// Where a blow struck from `from` lands on the actor `key` as it is
    /// posed now ([`wound_on`]); `None` when no skinned shape of it is
    /// drawn.
    pub fn actor_wound(&self, key: &str, from: Vec3, stray: (f32, f32)) -> Option<ActorWound> {
        let shapes: Vec<_> = self.body(&normalize_path(key)).collect();
        let surfaces: Vec<Surface> = shapes
            .iter()
            .map(|(item, body)| {
                let bones = self.palette.get(item.palette as usize..).unwrap_or(&[]);
                let vertices = body
                    .mesh
                    .posed(bones, item.morph)
                    .into_iter()
                    .map(|p| item.transform.transform_point3(p))
                    .collect();
                let triangles = item
                    .ranges
                    .iter()
                    .filter_map(|r| body.mesh.indices.get(r.start as usize..r.end as usize))
                    .flat_map(|i| i.as_chunks::<3>().0.iter().copied())
                    .collect();
                Surface {
                    vertices,
                    triangles,
                }
            })
            .collect();
        let hit = wound_on(&surfaces, from, stray)?;
        let (item, body) = shapes.get(hit.surface)?;
        let rest = |i: u32| {
            let p = body.mesh.shape_position(i, item.morph)?;
            Some(body.to_rest.transform_point3(p))
        };
        let [a, b, c] = hit.corners;
        let (a, b, c) = (rest(a)?, rest(b)?, rest(c)?);
        let face = (b - a).cross(c - a).try_normalize()?;
        Some(ActorWound {
            point: hit.point,
            normal: hit.normal,
            bind_point: a * hit.weights[0] + b * hit.weights[1] + c * hit.weights[2],
            bind_normal: if hit.flipped { -face } else { face },
        })
    }

    /// The skeleton of the actor drawn under `key`.
    pub fn actor_skeleton(&self, key: &str) -> Option<&str> {
        let key = normalize_path(key);
        let actor = self.actors.iter().find(|(k, _, _)| *k == key)?;
        Some(actor.2.skeleton.as_str())
    }

    /// Puts decal `id` of the model `model` (`crate::decal::decal_key`) on
    /// the actor `key` at `wound`, `size` across and turned `spin`
    /// radians, until [`Scene::remove_body_blood`].
    pub fn add_body_blood(
        &mut self,
        id: u64,
        key: &str,
        model: &str,
        wound: &ActorWound,
        size: (f32, f32),
        spin: f32,
    ) {
        let Some(to_box) = decal_box(wound, size, spin) else {
            return;
        };
        let model = normalize_path(model);
        self.models.request(&model);
        self.residency_due = true;
        self.body_blood.insert(
            id,
            BodyDecal {
                actor: normalize_path(key),
                model,
                to_box,
                centre: wound.bind_point,
                reach: size.0.max(size.1),
            },
        );
    }

    /// Takes decal `id` off (does nothing for an unknown id).
    pub fn remove_body_blood(&mut self, id: u64) {
        self.body_blood.remove(&id);
    }

    /// The draws of the blood on bodies: one per decal and shape it
    /// reaches.
    pub(super) fn blood_draws(&self) -> Vec<BloodDraw> {
        let mut out = Vec::new();
        for d in self.body_blood.values() {
            let Some(material) = self
                .resident
                .get(&d.model)
                .and_then(|s| s.first())
                .map(|s| s.material)
            else {
                continue;
            };
            for (item, body) in self.body(&d.actor) {
                // The decal in the shape's own space, to skip the shapes
                // it does not reach.
                let at = body.to_shape.transform_point3(d.centre);
                let reach = d.reach * body.to_shape.x_axis.truncate().length();
                let near = at.max(body.mesh.bounds.min).min(body.mesh.bounds.max);
                if item.blended || near.distance(at) > reach {
                    continue;
                }
                let m = (d.to_box * body.to_rest).transpose();
                // A broken bind would paint the whole shape.
                if !m.is_finite() {
                    continue;
                }
                out.push(BloodDraw {
                    mesh: item.mesh,
                    material,
                    ranges: item.ranges.clone(),
                    instance: BloodInstanceRaw {
                        model: item.transform.to_cols_array_2d(),
                        rows: [m.x_axis, m.y_axis, m.z_axis].map(|r| r.to_array()),
                        palette: item.palette,
                        morph: item.morph,
                    },
                });
            }
        }
        out
    }
}
