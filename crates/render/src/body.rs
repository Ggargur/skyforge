//! Where a blow lands on an actor's body as it is posed: its skinned shapes
//! are posed on the CPU, as the vertex shader poses them, once per blow.

use glam::{Mat4, Vec3};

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
}

impl BodyMesh {
    /// `None` with a skin of another size than the mesh.
    pub fn new(mesh: &PackedMesh, skin: &[SkinVertex]) -> Option<BodyMesh> {
        if mesh.vertices.len() != skin.len() {
            return None;
        }
        Some(BodyMesh {
            positions: mesh.vertices.iter().map(|v| v.position.into()).collect(),
            morph: skin.iter().map(|v| v.morph.into()).collect(),
            bones: skin.iter().map(|v| v.bones).collect(),
            weights: skin.iter().map(|v| v.weights).collect(),
            indices: match &mesh.indices {
                Indices::U16(v) => v.iter().map(|&i| u32::from(i)).collect(),
                Indices::U32(v) => v.clone(),
            },
        })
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

/// How far up the body, of its posed height, a blow aims. TODO(unverified):
/// the original puts the impact where the weapon's collision met the body.
pub const AIM_HEIGHT: f32 = 0.65;
/// How far the aim strays from blow to blow: up and down, and sideways,
/// as fractions of the body's height and width. TODO(unverified).
const STRAY: (f32, f32) = (0.12, 0.2);

/// Möller-Trumbore, either side: the distance along the ray.
fn triangle_hit(o: Vec3, d: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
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
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

/// Where a blow struck from `from` lands on the body `surfaces`: the first
/// triangle on the way to a point of the body (strayed from by `stray`,
/// two numbers in 0..1), or the vertex nearest that way when it passes
/// between the limbs. `None` for a body with no usable triangle.
pub fn wound_on(surfaces: &[Surface], from: Vec3, stray: (f32, f32)) -> Option<Vec3> {
    let triangles = || {
        surfaces.iter().flat_map(|s| {
            s.triangles.iter().filter_map(|t| {
                let get = |i: u32| s.vertices.get(i as usize).copied();
                let t = [get(t[0])?, get(t[1])?, get(t[2])?];
                // A head that is cut off and gone is collapsed to a
                // point at the actor's feet: not part of the body.
                let area = (t[1] - t[0]).cross(t[2] - t[0]).length_squared();
                (t.iter().all(|p| p.is_finite()) && area > 1e-8).then_some(t)
            })
        })
    };
    let bounds = Aabb::from_points(triangles().flatten())?;
    let size = bounds.max - bounds.min;
    let mut aim = bounds.center();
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
    aim.z = bounds.min.z + size.z * (AIM_HEIGHT + off(stray.0) * STRAY.0);
    aim += Vec3::new(-dir.y, dir.x, 0.0) * (off(stray.1) * STRAY.1 * 0.5 * size.x.min(size.y));
    let origin = aim - dir * (size.length() + 64.0);
    let first = triangles()
        .filter_map(|t| triangle_hit(origin, dir, t))
        .min_by(f32::total_cmp);
    let point = match first {
        Some(t) => origin + dir * t,
        None => triangles().flatten().min_by(|a, b| {
            let beside = |p: Vec3| (p - origin).reject_from_normalized(dir).length_squared();
            beside(*a).total_cmp(&beside(*b))
        })?,
    };
    point.is_finite().then_some(point)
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
        let w = wound_on(&[square(0.0, 40.0, 500.0)], FROM, (0.5, 0.5)).unwrap();
        assert!(w.abs_diff_eq(Vec3::new(0.0, 0.0, 565.0), 0.01), "{w}");
        // Blows do not all land on one spot.
        let other = wound_on(&[square(0.0, 40.0, 500.0)], FROM, (1.0, 1.0)).unwrap();
        assert!(other.distance(w) > 5.0, "{other}");
    }

    #[test]
    fn a_blow_between_two_limbs_finds_the_nearest_of_the_body() {
        let legs = [square(-30.0, 4.0, 0.0), square(31.0, 4.0, 0.0)];
        let w = wound_on(&legs, FROM, (0.5, 0.5)).unwrap();
        assert!(w.y.abs() >= 27.0, "{w}");
    }

    #[test]
    fn a_shape_collapsed_to_a_point_is_no_part_of_the_body() {
        let mut head = square(0.0, 40.0, 0.0);
        head.vertices.fill(Vec3::new(0.0, 0.0, -5000.0));
        let w = wound_on(&[square(0.0, 40.0, 0.0), head], FROM, (0.5, 0.5)).unwrap();
        assert!(w.abs_diff_eq(Vec3::new(0.0, 0.0, 65.0), 0.01), "{w}");
    }

    #[test]
    fn hostile_bodies_give_no_wound_or_a_finite_one() {
        assert!(wound_on(&[], Vec3::ZERO, (0.0, 0.0)).is_none());
        let mut s = square(0.0, 40.0, 0.0);
        s.triangles.push([0, 1, 99]);
        s.vertices[3] = Vec3::splat(f32::NAN);
        let w = wound_on(&[s], Vec3::splat(f32::NAN), (f32::NAN, 1e30));
        assert!(w.is_some_and(Vec3::is_finite), "{w:?}");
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
