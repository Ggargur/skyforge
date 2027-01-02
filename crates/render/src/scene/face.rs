//! Faces that move: the morphs of an actor's head files (`.tri`) at
//! weights the caller sets every frame (lip sync phonemes, blinks, brows,
//! the emotion of a spoken line), and the head turning toward something.
//!
//! # Morphs
//!
//! [`Scene::set_actor_face`] gives the morphs wanted with their weights;
//! the files they come from are the base morph files of the actor's head
//! parts ([`crate::ActorRecipe::face_tris`]). The head shapes of the actor
//! are drawn from forks of
//! their meshes ([`crate::Renderer::fork_skinned_mesh`]): the same
//! vertices with a skin stream of their own whose per-vertex morph offset
//! is the weighted sum of the morphs' deltas, drawn at full morph factor.
//! A shape takes the first file with as many vertices as it has (a head
//! part NIF's vertices are in the order of its file's, as for
//! [`crate::model::morph_meshes`]). Normals and tangents keep the rest
//! pose's.
//!
//! # Looking
//!
//! [`Scene::set_actor_look`] turns the head (and, a little, the neck) by
//! yaw, pitch and roll radians in the actor's frame on top of whatever its
//! animation does: the head node and everything under it rotate about the
//! node's own origin.

use glam::{Mat4, Quat};
use sky_tri::Tri;

use super::{Arc, Scene};
use crate::batch::MeshId;
use crate::gpu::Renderer;
use crate::skin::SkinVertex;

/// What an actor's face is doing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FaceExpression {
    /// `(morph name, weight)`; names a file lacks are skipped.
    pub morphs: Vec<(String, f32)>,
}

/// Where the head points, radians in the actor's frame (z up, y ahead):
/// yaw turns left about z, pitch looks up about x, roll tilts about y.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HeadLook {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
}

/// Share of a head look the neck takes (the head takes the rest).
const NECK_SHARE: f32 = 0.35;

impl HeadLook {
    fn rotation(&self, share: f32) -> Quat {
        Quat::from_rotation_z(self.yaw * share)
            * Quat::from_rotation_x(self.pitch * share)
            * Quat::from_rotation_y(self.roll * share)
    }
}

/// A head shape drawn from a mesh of its own.
pub(super) struct Fork {
    /// Index of the part in the actor's recipe, and of the shape in it.
    part: usize,
    shape: usize,
    mesh: MeshId,
    tri: Arc<Tri>,
    /// The shape's skin stream as loaded, and what is written.
    base: Vec<SkinVertex>,
    scratch: Vec<SkinVertex>,
}

#[derive(Default)]
pub(super) struct Face {
    pub(super) wanted: FaceExpression,
    forks: Vec<Fork>,
    built: bool,
    /// The weights changed since the last write.
    stale: bool,
}

impl Face {
    /// Lets the forks go, to be made again; the meshes to free.
    pub(super) fn forget_forks(&mut self) -> impl Iterator<Item = MeshId> + use<> {
        self.built = false;
        std::mem::take(&mut self.forks).into_iter().map(|f| f.mesh)
    }

    /// The fork mesh of shape `shape` of part `part`, if made.
    pub(super) fn mesh_of(&self, part: usize, shape: usize) -> Option<MeshId> {
        self.forks
            .iter()
            .find(|f| f.part == part && f.shape == shape)
            .map(|f| f.mesh)
    }
}

/// The offsets of `weights` over `tri`'s morphs, one per vertex.
pub(super) fn offsets(tri: &Tri, weights: &[(String, f32)], out: &mut [[f32; 3]]) {
    out.fill([0.0; 3]);
    for (name, w) in weights {
        if *w == 0.0 || !w.is_finite() {
            continue;
        }
        let Some(m) = tri.morphs().iter().find(|m| &m.name == name) else {
            continue;
        };
        for (i, o) in out.iter_mut().enumerate() {
            let d = m.delta(i);
            for k in 0..3 {
                o[k] += d[k] * w;
            }
        }
    }
}

/// `world` (node → root) with the subtree under `node` rotated by `rot`
/// about the node's origin. Parents come before their children.
pub(super) fn rotate_subtree(
    world: &mut [Mat4],
    parents: &[Option<usize>],
    node: usize,
    rot: Quat,
) {
    let Some(pivot) = world.get(node).map(|m| m.w_axis.truncate()) else {
        return;
    };
    let about =
        Mat4::from_translation(pivot) * Mat4::from_quat(rot) * Mat4::from_translation(-pivot);
    let mut inside = vec![false; world.len()];
    for i in node..world.len() {
        let under = i == node || parents.get(i).copied().flatten().is_some_and(|p| inside[p]);
        if under {
            inside[i] = true;
            world[i] = about * world[i];
        }
    }
}

/// Turns the neck and head nodes of a posed skeleton by `look`.
pub(super) fn apply_look(
    world: &mut [Mat4],
    parents: &[Option<usize>],
    neck: Option<usize>,
    head: Option<usize>,
    look: HeadLook,
) {
    if let Some(n) = neck {
        rotate_subtree(world, parents, n, look.rotation(NECK_SHARE));
    }
    if let Some(h) = head {
        let share = if neck.is_some() {
            1.0 - NECK_SHARE
        } else {
            1.0
        };
        rotate_subtree(world, parents, h, look.rotation(share));
    }
}

/// The neck and head node names of the vanilla skeleton.
pub(super) const NECK: &str = "npc neck [neck]";
pub(super) const HEAD: &str = "npc head [head]";

impl Scene {
    /// Moves the face of the actor `key`: the morphs of `face` at their
    /// weights, or (`None`) back to the rest face. Cheap to call every
    /// frame; the head shapes get meshes of their own the first time (see
    /// the module docs).
    pub fn set_actor_face(&mut self, key: &str, face: Option<FaceExpression>) {
        let key = sky_vfs::normalize_path(key);
        match face {
            Some(f) => {
                let e = self.faces.entry(key).or_default();
                if e.wanted.morphs != f.morphs {
                    e.stale = true;
                }
                e.wanted = f;
            }
            None => {
                if let Some(old) = self.faces.remove(&key) {
                    self.dead_forks
                        .extend(old.forks.into_iter().map(|f| f.mesh));
                    self.actors_dirty = true;
                }
            }
        }
    }

    /// Reads the morph files of the actor `key`'s face on a thread of
    /// their own, so the first [`Scene::set_actor_face`] does not parse
    /// them in a frame. Cheap when they are cached already.
    pub fn warm_actor_face(&self, key: &str) {
        let key = sky_vfs::normalize_path(key);
        let Some((_, _, recipe)) = self.actors.iter().find(|(k, _, _)| *k == key) else {
            return;
        };
        let paths: Vec<String> = recipe
            .face_tris
            .iter()
            .filter(|p| !self.face_tris.has(p))
            .cloned()
            .collect();
        if paths.is_empty() {
            return;
        }
        let (cache, vfs) = (self.face_tris.clone(), Arc::clone(&self.face_vfs));
        std::thread::spawn(move || {
            for p in &paths {
                cache.get(&vfs, p);
            }
        });
    }

    /// Whether the actor `key` has a moving face now (its head shapes are
    /// drawn from forks).
    pub fn actor_face_ready(&self, key: &str) -> bool {
        self.faces
            .get(&sky_vfs::normalize_path(key))
            .is_some_and(|f| f.built && !f.forks.is_empty())
    }

    /// Points the head of the actor `key` (see [`HeadLook`]); `None`
    /// lets it go.
    pub fn set_actor_look(&mut self, key: &str, look: Option<HeadLook>) {
        let key = sky_vfs::normalize_path(key);
        match look {
            Some(l) => {
                if self.looks.insert(key.clone(), l) != Some(l) {
                    self.pose_dirty.insert(key);
                }
            }
            None => {
                if self.looks.remove(&key).is_some() {
                    self.pose_dirty.insert(key);
                }
            }
        }
    }

    /// Makes the forks of faces whose head shapes are resident and writes
    /// the weights that changed; frees the meshes of dropped faces.
    pub(super) fn update_faces(&mut self, r: &mut Renderer) {
        for mesh in std::mem::take(&mut self.dead_forks) {
            r.remove_mesh(mesh);
        }
        if self.faces.is_empty() {
            return;
        }
        let mut faces = std::mem::take(&mut self.faces);
        faces.retain(|key, face| {
            if !self.has_actor(key) {
                for f in face.forks.drain(..) {
                    r.remove_mesh(f.mesh);
                }
                self.actors_dirty = true;
                return false;
            }
            if !face.built && self.build_forks(r, key, face) {
                face.stale = true;
                self.actors_dirty = true;
            }
            if face.stale {
                face.stale = false;
                for f in &mut face.forks {
                    f.write(r, &face.wanted.morphs);
                }
            }
            true
        });
        self.faces = faces;
    }

    /// Forks the head shapes of the actor `key` that a file of `face`
    /// fits. False when the shapes are not resident yet (tried again).
    fn build_forks(&mut self, r: &mut Renderer, key: &str, face: &mut Face) -> bool {
        let Some((_, _, recipe)) = self.actors.iter().find(|(k, _, _)| k == key) else {
            return false;
        };
        let tris: Vec<Arc<Tri>> = recipe
            .face_tris
            .iter()
            .filter_map(|p| self.face_tris.get(&self.face_vfs, p))
            .collect();
        let mut used = vec![false; tris.len()];
        // (part, shape, mesh, file, vertices) of each shape a file fits.
        let mut plan = Vec::new();
        for (pi, part) in recipe.parts.iter().enumerate().filter(|(_, p)| p.head) {
            let shapes = match &part.variant {
                Some(k) => self.variants.get(k).map(|v| &v.shapes),
                None => self.resident.get(&part.model),
            };
            let Some(shapes) = shapes else {
                return false;
            };
            for (si, s) in shapes.iter().enumerate() {
                let Some(skin) = s.skin.as_ref().filter(|k| !k.vertices.is_empty()) else {
                    continue;
                };
                let n = skin.vertices.len();
                let Some(ti) = (0..tris.len()).find(|&t| !used[t] && tris[t].vertex_count() == n)
                else {
                    continue;
                };
                used[ti] = true;
                plan.push((pi, si, s.mesh, ti, skin.vertices.clone()));
            }
        }
        let mut forks = Vec::new();
        for (part, shape, mesh, ti, base) in plan {
            let Some(mesh) = r.fork_skinned_mesh(mesh, &base) else {
                continue;
            };
            forks.push(Fork {
                part,
                shape,
                mesh,
                tri: Arc::clone(&tris[ti]),
                scratch: base.clone(),
                base,
            });
        }
        face.built = true;
        face.forks = forks;
        true
    }
}

impl Fork {
    /// Writes the skin stream with `morphs` as the per-vertex offsets.
    fn write(&mut self, r: &mut Renderer, morphs: &[(String, f32)]) {
        let mut out = vec![[0.0f32; 3]; self.base.len()];
        offsets(&self.tri, morphs, &mut out);
        for ((s, b), o) in self.scratch.iter_mut().zip(&self.base).zip(&out) {
            *s = SkinVertex {
                morph: *o,
                morph_dirs: [0; 3],
                ..*b
            };
        }
        r.write_skin(self.mesh, &self.scratch);
    }
}

impl Scene {
    /// The forked mesh to draw shape `shape` of part `part` of the actor
    /// `key` with, and its morph factor.
    pub(super) fn face_mesh(&self, key: &str, part: usize, shape: usize) -> Option<MeshId> {
        self.faces.get(key)?.mesh_of(part, shape)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn tri() -> Tri {
        Tri::new(
            vec![[0.0; 3]; 3],
            vec![
                sky_tri::DiffMorph::new("Aah", 0.5, vec![[2, 0, 0], [0, 4, 0], [0, 0, 0]]),
                sky_tri::DiffMorph::new("Eee", 1.0, vec![[0, 0, 2]; 3]),
            ],
        )
    }

    #[test]
    fn offsets_add_the_named_morphs_by_weight() {
        let mut out = vec![[9.0; 3]; 3];
        offsets(
            &tri(),
            &[
                ("Aah".into(), 1.0),
                ("Eee".into(), 0.5),
                ("Nope".into(), 1.0),
            ],
            &mut out,
        );
        assert_eq!(out[0], [1.0, 0.0, 1.0]);
        assert_eq!(out[1], [0.0, 2.0, 1.0]);
        assert_eq!(out[2], [0.0, 0.0, 1.0]);
        offsets(
            &tri(),
            &[("Aah".into(), 0.0), ("Eee".into(), f32::NAN)],
            &mut out,
        );
        assert_eq!(out, vec![[0.0; 3]; 3]);
    }

    #[test]
    fn a_turned_head_takes_its_children_and_leaves_the_rest() {
        // 0 root, 1 neck at z=10, 2 head at (2, 0, 12) under it, 3 an eye
        // 1 ahead of the head, 4 a hand at x=5 under the root.
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let mut world = vec![
            Mat4::IDENTITY,
            at(0.0, 0.0, 10.0),
            at(2.0, 0.0, 12.0),
            at(2.0, 1.0, 12.0),
            at(5.0, 0.0, 0.0),
        ];
        let parents = [None, Some(0), Some(1), Some(2), Some(0)];
        let look = HeadLook {
            yaw: std::f32::consts::FRAC_PI_2,
            ..HeadLook::default()
        };
        apply_look(&mut world, &parents, Some(1), Some(2), look);
        // The hand and the neck's own origin stay.
        assert_eq!(world[4].w_axis.truncate(), Vec3::new(5.0, 0.0, 0.0));
        assert!((world[1].w_axis.truncate() - Vec3::new(0.0, 0.0, 10.0)).length() < 1e-4);
        // The head's origin only moves with the neck's share of the turn.
        let head = world[2].w_axis.truncate();
        assert!(head.y.abs() > 0.1 && head.z > 11.0, "{head}");
        // The eye, 1 ahead of the head, ends up to its left (-x) after a
        // quarter turn about z (y ahead turns to -x).
        let eye = world[3].w_axis.truncate() - world[2].w_axis.truncate();
        assert!((eye - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-4, "{eye}");
    }

    #[test]
    fn without_a_neck_the_head_takes_the_whole_turn() {
        let mut world = vec![
            Mat4::from_translation(Vec3::ZERO),
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        ];
        let look = HeadLook {
            yaw: std::f32::consts::PI,
            ..HeadLook::default()
        };
        apply_look(&mut world, &[None, Some(0)], None, Some(0), look);
        assert!((world[1].w_axis.truncate() - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-4);
    }
}
