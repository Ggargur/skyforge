//! What a camera can see: the boxes of the things to draw against its
//! frustum ([`crate::Scene::frame_plan_seen`]). A thing whose box is
//! wholly outside one side of the view gives no pixel, so leaving it out
//! changes nothing in the picture.
//!
//! A skinned shape moves with its bones. Each bone keeps the box of the
//! vertices it weighs on (at both ends of the weight morph), and a vertex
//! is a weighted mean of where its bones put it, so the bones' boxes,
//! each moved by its palette matrix, hold the shape in any pose.

use glam::{Mat3, Mat4, Vec3, Vec4};

use crate::mesh::{Aabb, Vertex};
use crate::skin::SkinVertex;

/// Units added around every box: float error, far from the origin.
const SLACK: f32 = 1.0;

/// Units added around a posed actor shape, for what moves its vertices
/// besides the bones: a moving face's offsets (`face.rs`). Ours: the
/// largest single morph of the vanilla character `.tri` files moves a
/// vertex 9.8 units, and a face holds a few at once.
pub(crate) const SKIN_SLACK: f32 = 32.0;

/// The sides of a view: its left, right, bottom, top and near planes (the
/// projection has no far one), each `(normal, distance)` facing inward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum {
    planes: [Vec4; 5],
    /// The sides of a part of the view that is not asked for
    /// ([`Frustum::without`]).
    hole: Option<[Vec4; 4]>,
}

impl Frustum {
    /// The frustum of a reverse-Z view projection
    /// ([`crate::FlyCamera::view_projection`]).
    pub fn of(view_projection: Mat4) -> Frustum {
        let [x, y, z, w] = [0, 1, 2, 3].map(|i| view_projection.row(i));
        Frustum {
            planes: [w + x, w - x, w + y, w - y, w - z],
            hole: None,
        }
    }

    /// The left, right, bottom and top sides alone, whatever the depth
    /// convention: for what tests its distance itself (grass, LOD).
    pub fn sides(view_projection: Mat4) -> Frustum {
        let [x, y, w] = [0, 1, 3].map(|i| view_projection.row(i));
        Frustum {
            planes: [w + x, w - x, w + y, w - y, Vec4::ZERO],
            hole: None,
        }
    }

    /// This view without what lies wholly between the sides of `inner`.
    pub fn without(self, inner: &Frustum) -> Frustum {
        let [left, right, bottom, top, _] = inner.planes;
        Frustum {
            hole: Some([left, right, bottom, top]),
            ..self
        }
    }

    /// Whether any of `local` under `transform` may be in view. A box or
    /// transform that is not finite counts as seen.
    pub fn sees(&self, local: &Aabb, transform: &Mat4) -> bool {
        self.sees_box(&moved(local, transform))
    }

    /// [`sees`](Self::sees) for a box already in the world.
    pub fn sees_box(&self, b: &Aabb) -> bool {
        let (centre, half) = (b.center(), (b.max - b.min) * 0.5 + SLACK);
        // How far inside a side the box's centre is, and how far it reaches.
        let to = |p: &Vec4| {
            let n = p.truncate();
            (n.dot(centre) + p.w, n.abs().dot(half))
        };
        let within = |p: &Vec4| {
            let (inside, reach) = to(p);
            inside - reach > 0.0
        };
        !self.planes.iter().any(|p| {
            let (inside, reach) = to(p);
            inside + reach < 0.0
        }) && !self.hole.is_some_and(|h| h.iter().all(within))
    }
}

/// The box around `b` under `m` (as [`Aabb::transformed`] for an affine
/// `m`, without walking the corners).
fn moved(b: &Aabb, m: &Mat4) -> Aabb {
    let centre = m.transform_point3(b.center());
    let r = Mat3::from_mat4(*m);
    let abs = Mat3::from_cols(r.x_axis.abs(), r.y_axis.abs(), r.z_axis.abs());
    let half = abs * ((b.max - b.min) * 0.5);
    Aabb {
        min: centre - half,
        max: centre + half,
    }
}

/// For each of `bones` bones, the box of the vertices it moves. `None`
/// (the shape is always drawn) for a skin that does not fit its mesh or
/// names a bone it does not have.
pub(crate) fn bone_boxes(
    vertices: &[Vertex],
    skin: &[SkinVertex],
    bones: usize,
) -> Option<Vec<Option<Aabb>>> {
    if skin.len() != vertices.len() {
        return None;
    }
    let mut out: Vec<Option<Aabb>> = vec![None; bones];
    for (v, s) in vertices.iter().zip(skin) {
        let p = Vec3::from(v.position);
        let q = p + Vec3::from(s.morph);
        let point = Aabb {
            min: p.min(q),
            max: p.max(q),
        };
        let mut weighed = false;
        let mut add = |bone: u8| {
            let slot = out.get_mut(usize::from(bone))?;
            *slot = Some(slot.map_or(point, |b| b.union(&point)));
            Some(())
        };
        for (&bone, &w) in s.bones.iter().zip(&s.weights) {
            if w > 0.0 {
                add(bone)?;
                weighed = true;
            }
        }
        // Without weights a vertex follows the first bone.
        if !weighed {
            add(0)?;
        }
    }
    Some(out)
}

/// The box of a shape posed by `palette`, its bones' matrices from the
/// first on. `None` when the palette is too short or nothing is weighed.
pub(crate) fn posed_box(boxes: &[Option<Aabb>], palette: &[Mat4]) -> Option<Aabb> {
    let palette = palette.get(..boxes.len())?;
    boxes
        .iter()
        .zip(palette)
        .filter_map(|(b, m)| Some(moved(b.as_ref()?, m)))
        .reduce(|a, b| a.union(&b))
        .map(|b| Aabb {
            min: b.min - SKIN_SLACK,
            max: b.max + SKIN_SLACK,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::FlyCamera;
    use glam::Quat;

    fn cube(at: Vec3, half: f32) -> Aabb {
        Aabb {
            min: at - half,
            max: at + half,
        }
    }

    /// From the origin looking along +X, 65 degrees high, square.
    fn view() -> Frustum {
        let camera = FlyCamera {
            fov_y: 65f32.to_radians(),
            ..FlyCamera::default()
        };
        Frustum::of(camera.view_projection(1.0))
    }

    #[test]
    fn a_box_wholly_outside_one_side_is_not_seen() {
        let v = view();
        let sees = |at| v.sees(&cube(at, 10.0), &Mat4::IDENTITY);
        assert!(sees(Vec3::new(500.0, 0.0, 0.0)));
        assert!(sees(Vec3::new(1.0e6, 0.0, 0.0)), "no far plane");
        for out in [
            Vec3::new(-500.0, 0.0, 0.0),
            Vec3::new(500.0, 900.0, 0.0),
            Vec3::new(500.0, -900.0, 0.0),
            Vec3::new(500.0, 0.0, 900.0),
            Vec3::new(500.0, 0.0, -900.0),
        ] {
            assert!(!sees(out), "{out}");
        }
        // Half in: tan(32.5 degrees) * 500 is 318.5.
        assert!(sees(Vec3::new(500.0, 325.0, 0.0)));
        assert!(v.sees(&cube(Vec3::ZERO, 5000.0), &Mat4::IDENTITY), "around");
    }

    #[test]
    fn a_hole_leaves_out_what_is_wholly_in_it() {
        let wide = view();
        let narrow = Frustum::sides(
            FlyCamera {
                fov_y: 20f32.to_radians(),
                ..FlyCamera::default()
            }
            .view_projection(1.0),
        );
        let ring = wide.without(&narrow);
        let sees = |y, half| ring.sees_box(&cube(Vec3::new(500.0, y, 0.0), half));
        assert!(!sees(0.0, 10.0), "in the hole");
        assert!(sees(88.0, 10.0), "across its edge");
        assert!(sees(200.0, 10.0), "beside it");
        assert!(sees(0.0, 200.0), "around it");
        assert!(!sees(900.0, 10.0), "out of view");
    }

    #[test]
    fn the_box_is_taken_through_the_transform() {
        let v = view();
        let ahead = cube(Vec3::new(500.0, 0.0, 0.0), 10.0);
        let turned = Mat4::from_rotation_z(std::f32::consts::PI);
        assert!(!v.sees(&ahead, &turned), "turned behind the eye");
        assert!(v.sees(&cube(Vec3::new(-500.0, 0.0, 0.0), 10.0), &turned));
        assert!(!v.sees(&ahead, &Mat4::from_translation(Vec3::Y * 5000.0)));
    }

    #[test]
    fn a_box_or_transform_that_is_not_finite_is_seen() {
        let v = view();
        let behind = cube(Vec3::new(-500.0, 0.0, 0.0), 10.0);
        for bad in [f32::NAN, f32::INFINITY] {
            let m = Mat4::from_translation(Vec3::splat(bad));
            assert!(v.sees(&behind, &m), "{bad}");
        }
        let endless = cube(Vec3::ZERO, f32::INFINITY);
        assert!(v.sees(&endless, &Mat4::IDENTITY));
    }

    fn vertex(p: [f32; 3]) -> Vertex {
        Vertex {
            position: p,
            normal: [0.0, 0.0, 1.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            uv: [0.0; 2],
            color: [255; 4],
        }
    }

    fn weighed(bones: [u8; 4], weights: [f32; 4], morph: [f32; 3]) -> SkinVertex {
        SkinVertex {
            bones,
            weights,
            morph,
            morph_dirs: [0; 3],
        }
    }

    #[test]
    fn a_posed_shape_stays_in_its_box() {
        let vertices = [
            vertex([0.0, 0.0, 0.0]),
            vertex([30.0, 0.0, 0.0]),
            vertex([0.0, 0.0, 80.0]),
        ];
        let skin = [
            weighed([0; 4], [0.0; 4], [0.0; 3]),
            weighed([0, 1, 0, 0], [0.4, 0.6, 0.0, 0.0], [0.0, 50.0, 0.0]),
            weighed([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0], [0.0; 3]),
        ];
        let boxes = bone_boxes(&vertices, &skin, 2).expect("fits");
        let palette = [
            Mat4::from_rotation_translation(Quat::from_rotation_y(1.3), Vec3::splat(900.0)),
            Mat4::from_rotation_translation(Quat::from_rotation_x(-2.0), Vec3::X * -700.0),
        ];
        let b = posed_box(&boxes, &palette).expect("posed");
        for (v, s) in vertices.iter().zip(&skin) {
            for morph in [0.0, 0.5, 1.0] {
                let p = crate::skin::skin_point(&palette, s, Vec3::from(v.position), morph);
                assert!(p.cmpge(b.min).all() && p.cmple(b.max).all(), "{p} {b:?}");
            }
        }
    }

    #[test]
    fn a_skin_that_does_not_fit_has_no_box() {
        let v = [vertex([0.0; 3])];
        let far_bone = [weighed([7, 0, 0, 0], [1.0, 0.0, 0.0, 0.0], [0.0; 3])];
        assert_eq!(bone_boxes(&v, &far_bone, 2), None);
        assert_eq!(bone_boxes(&v, &[], 2), None, "too few");
        assert_eq!(
            bone_boxes(&v, &[weighed([0; 4], [0.0; 4], [0.0; 3])], 0),
            None
        );
        let empty = bone_boxes(&[], &[], 1).expect("fits");
        assert_eq!(posed_box(&empty, &[Mat4::IDENTITY]), None);
        assert_eq!(posed_box(&empty, &[]), None, "palette too short");
    }
}
