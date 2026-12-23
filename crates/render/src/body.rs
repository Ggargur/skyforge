//! Blows on an actor's body as it is posed, and the blood they leave on it.
//!
//! Where a blow lands is found once per blow: the skinned shapes are posed
//! on the CPU, as the vertex shader poses them ([`wound_on`]). The decal is
//! a box in the space of the skeleton's rest pose ([`decal_box`]); a
//! shape's vertices are taken there by its rest palette (`B_rest * S`, see
//! [`crate::skin`]), and the vertex shader works out each vertex's place in
//! the box (`vs_blood`), so it follows every pose with no work per vertex
//! on the CPU.

use glam::{Mat4, Quat, Vec3};

use crate::mesh::{Aabb, Indices, PackedMesh};
use crate::skin::SkinVertex;

/// What of a skinned shape the CPU needs to pose it.
#[derive(Debug)]
pub struct BodyMesh {
    positions: Vec<Vec3>,
    morph: Vec<Vec3>,
    bones: Vec<[u8; 4]>,
    weights: Vec<[f32; 4]>,
    pub(crate) indices: Vec<u32>,
    /// Of the positions, in the shape's own space.
    pub(crate) bounds: Aabb,
    /// The bone most of the weight is on.
    pub(crate) main_bone: usize,
}

impl BodyMesh {
    /// `None` without vertices or with a skin of another size than the mesh.
    pub fn new(mesh: &PackedMesh, skin: &[SkinVertex]) -> Option<BodyMesh> {
        if mesh.vertices.len() != skin.len() {
            return None;
        }
        let positions: Vec<Vec3> = mesh.vertices.iter().map(|v| v.position.into()).collect();
        let bounds = Aabb::from_points(positions.iter().copied())?;
        let mut total = [0.0f32; 256];
        for v in skin {
            for (b, w) in v.bones.iter().zip(v.weights) {
                total[usize::from(*b)] += w.max(0.0);
            }
        }
        let main_bone = (0..256)
            .max_by(|&a, &b| total[a].total_cmp(&total[b]))
            .unwrap_or(0);
        Some(BodyMesh {
            positions,
            bounds,
            main_bone,
            morph: skin.iter().map(|v| v.morph.into()).collect(),
            bones: skin.iter().map(|v| v.bones).collect(),
            weights: skin.iter().map(|v| v.weights).collect(),
            indices: match &mesh.indices {
                Indices::U16(v) => v.iter().map(|&i| u32::from(i)).collect(),
                Indices::U32(v) => v.clone(),
            },
        })
    }

    /// Vertex `i` in the shape's own space (morphed).
    pub(crate) fn shape_position(&self, i: u32, morph: f32) -> Option<Vec3> {
        let i = i as usize;
        Some(*self.positions.get(i)? + *self.morph.get(i)? * morph)
    }

    /// Every vertex posed by `palette` (from the shape's first bone on),
    /// as the vertex shader does it, in actor space.
    pub(crate) fn posed(&self, palette: &[Mat4], morph: f32) -> Vec<Vec3> {
        let bone = |i: u8| {
            palette
                .get(usize::from(i))
                .copied()
                .unwrap_or(Mat4::IDENTITY)
        };
        self.positions
            .iter()
            .zip(&self.morph)
            .zip(self.bones.iter().zip(&self.weights))
            .map(|((p, m), (bones, weights))| {
                let p = *p + *m * morph;
                let mut sum = Vec3::ZERO;
                let mut total = 0.0;
                for (b, &w) in bones.iter().zip(weights) {
                    if w > 0.0 {
                        sum += bone(*b).transform_point3(p) * w;
                        total += w;
                    }
                }
                if total > 0.0 {
                    sum
                } else {
                    bone(0).transform_point3(p)
                }
            })
            .collect()
    }
}

/// One shape of a body for [`wound_on`]: its vertices in the world and
/// the triangles drawn.
pub struct Surface {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// How far a blow aims from the mean of the body's surface toward its top.
/// TODO(unverified): the original puts the impact where the weapon's
/// collision met the body.
pub const AIM_HEIGHT: f32 = 0.25;
/// How far the aim strays from blow to blow: up and down, as a fraction of
/// the body's height, and sideways, as a fraction of half its width.
/// TODO(unverified).
const STRAY: (f32, f32) = (0.12, 0.2);

/// Möller-Trumbore, either side: the distance along the ray, and the second
/// and third corners' weights.
fn triangle_hit(o: Vec3, d: Vec3, [a, b, c]: [Vec3; 3]) -> Option<(f32, f32, f32)> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 {
        return None;
    }
    let s = o - a;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let t = e2.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some((t, u, v))
}

/// A blow's place on a body: the point and its normal (toward the one who
/// struck) as posed, and the triangle (of which surface) with its corners'
/// weights, to find the same place in another pose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub point: Vec3,
    pub normal: Vec3,
    pub surface: usize,
    pub corners: [u32; 3],
    pub weights: [f32; 3],
    /// The normal is against the triangle's winding.
    pub flipped: bool,
}

/// Where a blow struck from `from` lands on the body `surfaces`: the first
/// triangle past the striker (else the first of all) on the way to a point
/// of the body (the mean of its surface, a little up, strayed from by
/// `stray`, two numbers in 0..1), or the vertex nearest that way when it
/// passes between the limbs. `None` for a body with no usable triangle.
pub fn wound_on(surfaces: &[Surface], from: Vec3, stray: (f32, f32)) -> Option<Hit> {
    let triangles = || {
        surfaces.iter().enumerate().flat_map(|(n, s)| {
            s.triangles.iter().filter_map(move |c| {
                let get = |i: u32| s.vertices.get(i as usize).copied();
                let t = [get(c[0])?, get(c[1])?, get(c[2])?];
                // A head that is cut off and gone is collapsed to a
                // point at the actor's feet: not part of the body.
                let area = (t[1] - t[0]).cross(t[2] - t[0]).length_squared();
                (t.iter().all(|p| p.is_finite()) && area > 1e-8).then_some((n, *c, t))
            })
        })
    };
    let bounds = Aabb::from_points(triangles().flat_map(|t| t.2))?;
    let size = bounds.max - bounds.min;
    // The mean of the surface: tails and wings pull the box off the torso.
    let (sum, area) = triangles().fold((Vec3::ZERO, 0.0), |(sum, area), (_, _, [a, b, c])| {
        let weight = (b - a).cross(c - a).length();
        (sum + (a + b + c) / 3.0 * weight, area + weight)
    });
    let mut aim = sum / area;
    if !aim.is_finite() {
        aim = bounds.center();
    }
    let dir = (aim - from)
        .truncate()
        .try_normalize()
        .unwrap_or(glam::Vec2::X)
        .extend(0.0);
    let off = |t: f32| {
        if t.is_finite() {
            t.clamp(0.0, 1.0) * 2.0 - 1.0
        } else {
            0.0
        }
    };
    aim.z += (bounds.max.z - aim.z) * AIM_HEIGHT + size.z * off(stray.0) * STRAY.0;
    aim += Vec3::new(-dir.y, dir.x, 0.0) * (off(stray.1) * STRAY.1 * 0.5 * size.x.min(size.y));
    let origin = aim - dir * (size.length() + 64.0);
    // A mesh can reach behind the striker (a mammoth's past its capsule).
    let striker = (from - origin).dot(dir);
    let first = triangles()
        .filter_map(|(n, c, t)| {
            let (d, u, v) = triangle_hit(origin, dir, t)?;
            Some((d, n, c, t, [1.0 - u - v, u, v]))
        })
        .min_by(|a, b| {
            (a.0 < striker, a.0)
                .partial_cmp(&(b.0 < striker, b.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    let (point, surface, corners, t, weights) = match first {
        Some((d, n, c, t, w)) => (origin + dir * d, n, c, t, w),
        None => triangles()
            .flat_map(|(n, c, t)| {
                [0, 1, 2].map(|k| {
                    let mut w = [0.0; 3];
                    w[k] = 1.0;
                    (t[k], n, c, t, w)
                })
            })
            .min_by(|a, b| {
                let beside = |p: Vec3| (p - origin).reject_from_normalized(dir).length_squared();
                beside(a.0).total_cmp(&beside(b.0))
            })?,
    };
    let face = (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()?;
    let flipped = face.dot(dir) > 0.0;
    point.is_finite().then_some(Hit {
        point,
        normal: if flipped { -face } else { face },
        surface,
        corners,
        weights,
        flipped,
    })
}

/// Where a blow landed on a body: in the world as it is posed, and in the
/// space of the skeleton's rest pose (where the decal is held).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorWound {
    pub point: Vec3,
    pub normal: Vec3,
    pub bind_point: Vec3,
    pub bind_normal: Vec3,
}

/// The matrix taking the rest pose to the box of a decal of `size` (width,
/// height) on `wound`, turned `spin` radians: inside it each coordinate is
/// within half of 0, `x` and `y` across the decal and `z` along its
/// normal. `None` for a size that is not positive and finite.
///
/// TODO(unverified): the box is as deep as the decal is across on average,
/// so that it wraps a limb.
pub fn decal_box(wound: &ActorWound, size: (f32, f32), spin: f32) -> Option<Mat4> {
    let (w, h) = size;
    if !(w.is_finite() && h.is_finite() && spin.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let n = wound.bind_normal.try_normalize()?;
    let turn = Quat::from_rotation_arc(Vec3::Z, n) * Quat::from_rotation_z(spin);
    let to = Mat4::from_scale_rotation_translation(
        Vec3::new(w, h, (w + h) * 0.5),
        turn,
        wound.bind_point,
    );
    Some(to.inverse()).filter(Mat4::is_finite)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square facing -x at x = 0, `width` wide about `y`, 100 high from
    /// `floor`.
    fn square(y: f32, width: f32, floor: f32) -> Surface {
        let at = |dy: f32, z: f32| Vec3::new(0.0, y + dy * width, floor + z);
        Surface {
            vertices: vec![at(-0.5, 0.0), at(-0.5, 100.0), at(0.5, 100.0), at(0.5, 0.0)],
            triangles: vec![[0, 2, 1], [0, 3, 2]],
        }
    }

    const FROM: Vec3 = Vec3::new(-100.0, 0.0, 0.0);

    #[test]
    fn a_blow_lands_on_the_posed_surface_at_a_share_of_its_height() {
        let hit = wound_on(&[square(0.0, 40.0, 500.0)], FROM, (0.5, 0.5)).unwrap();
        // The square's mean is half way up; the aim a quarter of the rest above.
        let w = hit.point;
        assert!(w.abs_diff_eq(Vec3::new(0.0, 0.0, 562.5), 0.01), "{w}");
        assert!(hit.normal.x < -0.99, "toward the striker: {hit:?}");
        // The weighted corners are the point.
        let v = square(0.0, 40.0, 500.0).vertices;
        let at: Vec3 = (0..3)
            .map(|k| v[hit.corners[k] as usize] * hit.weights[k])
            .sum();
        assert!(at.abs_diff_eq(w, 0.01), "{at}");
        // Blows do not all land on one spot.
        let other = wound_on(&[square(0.0, 40.0, 500.0)], FROM, (1.0, 1.0))
            .unwrap()
            .point;
        assert!(other.distance(w) > 5.0, "{other}");
    }

    #[test]
    fn a_blow_between_two_limbs_finds_the_nearest_of_the_body() {
        let legs = [square(-30.0, 4.0, 0.0), square(31.0, 4.0, 0.0)];
        let w = wound_on(&legs, FROM, (0.5, 0.5)).unwrap().point;
        assert!(w.y.abs() >= 27.0, "{w}");
    }

    #[test]
    fn a_wing_far_to_one_side_does_not_pull_the_aim_off_the_torso() {
        let torso = square(0.0, 40.0, 0.0);
        let tip = square(300.0, 1.0, 0.0);
        let w = wound_on(&[torso, tip], FROM, (0.5, 0.5)).unwrap();
        assert!(w.surface == 0 && w.point.y.abs() < 10.0, "{w:?}");
    }

    #[test]
    fn a_mesh_behind_the_striker_is_not_where_the_blow_lands() {
        // A trunk that reaches past one who stands at x = -100.
        let mut tail = square(0.0, 40.0, 0.0);
        for v in &mut tail.vertices {
            v.x = -150.0;
        }
        let surfaces = [tail, square(0.0, 40.0, 0.0)];
        let w = wound_on(&surfaces, FROM, (0.5, 0.5)).unwrap();
        assert_eq!((w.surface, w.point.x), (1, 0.0));
        // With nothing past the striker, the first of all.
        let w = wound_on(&surfaces, Vec3::new(100.0, 0.0, 0.0) * -1.0, (0.5, 0.5)).unwrap();
        assert_eq!(w.surface, 1);
        let w = wound_on(&surfaces, Vec3::new(-1.0, 0.0, 0.0) * -1.0, (0.5, 0.5)).unwrap();
        assert!(w.point.is_finite());
    }

    #[test]
    fn the_box_holds_the_wound_and_little_else() {
        let w = ActorWound {
            point: Vec3::ZERO,
            normal: Vec3::NEG_X,
            bind_point: Vec3::new(3.0, 4.0, 60.0),
            bind_normal: Vec3::NEG_X,
        };
        let b = decal_box(&w, (10.0, 20.0), 0.0).unwrap();
        assert!(b.transform_point3(w.bind_point).length() < 1e-3);
        let off = b.transform_point3(w.bind_point + w.bind_normal * 30.0);
        assert!(off.z > 0.5, "{off}");
        for bad in [
            (0.0, 1.0),
            (-1.0, 1.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            assert!(decal_box(&w, bad, 0.0).is_none());
        }
        assert!(decal_box(&w, (1.0, 1.0), f32::NAN).is_none());
    }

    #[test]
    fn a_shape_collapsed_to_a_point_is_no_part_of_the_body() {
        let mut head = square(0.0, 40.0, 0.0);
        head.vertices.fill(Vec3::new(0.0, 0.0, -5000.0));
        let w = wound_on(&[square(0.0, 40.0, 0.0), head], FROM, (0.5, 0.5))
            .unwrap()
            .point;
        assert!(w.abs_diff_eq(Vec3::new(0.0, 0.0, 62.5), 0.01), "{w}");
    }

    #[test]
    fn hostile_bodies_give_no_wound_or_a_finite_one() {
        assert!(wound_on(&[], Vec3::ZERO, (0.0, 0.0)).is_none());
        let mut s = square(0.0, 40.0, 0.0);
        s.triangles.push([0, 1, 99]);
        s.vertices[3] = Vec3::splat(f32::NAN);
        let w = wound_on(&[s], Vec3::splat(f32::NAN), (f32::NAN, 1e30));
        assert!(
            w.is_some_and(|w| w.point.is_finite() && w.normal.is_finite()),
            "{w:?}"
        );
        let gone = Surface {
            vertices: vec![Vec3::splat(f32::INFINITY); 3],
            triangles: vec![[0, 1, 2]],
        };
        assert!(wound_on(&[gone], Vec3::X, (0.0, 0.0)).is_none());
    }

    #[test]
    fn a_vertex_is_posed_as_the_shader_poses_it() {
        let mesh = BodyMesh {
            positions: vec![Vec3::X; 2],
            morph: vec![Vec3::Y, Vec3::ZERO],
            bones: vec![[0, 1, 0, 0], [1, 0, 0, 0]],
            weights: vec![[0.5, 0.5, 0.0, 0.0], [0.0; 4]],
            indices: Vec::new(),
            bounds: Aabb {
                min: Vec3::X,
                max: Vec3::X,
            },
            main_bone: 0,
        };
        let palette = [
            Mat4::from_translation(Vec3::Z * 10.0),
            Mat4::from_translation(Vec3::Z * 20.0),
        ];
        // Blended and morphed; without weights, the shape's first bone.
        assert_eq!(
            mesh.posed(&palette, 2.0),
            [Vec3::new(1.0, 2.0, 15.0), Vec3::new(1.0, 0.0, 10.0)]
        );
    }
}
