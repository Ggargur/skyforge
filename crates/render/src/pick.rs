//! Exact ray tests against a model's triangles, for the crosshair.
//!
//! A [`PickMesh`] keeps the positions and triangles of every shape of a
//! model in model space (shape transforms applied). [`PickMesh::ray`]
//! returns where a ray first crosses a triangle, either side (a wall seen
//! from inside a room shell still stops the ray). It stands in for the
//! original's collision geometry until physics exists: render geometry
//! differs from collision in places (foliage, thin decals).

use glam::{Mat4, Vec3};

use crate::mesh::{Aabb, Indices};
use crate::model::Model;

/// Triangles of a model in model space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickMesh {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    bounds: Option<Aabb>,
    /// The model's hidden shapes, kept when it has no other triangle.
    hidden: Option<Box<PickMesh>>,
}

fn index_list(i: &Indices) -> Vec<u32> {
    match i {
        Indices::U16(v) => v.iter().map(|&x| u32::from(x)).collect(),
        Indices::U32(v) => v.clone(),
    }
}

impl PickMesh {
    /// Every triangle of every shape of `model`, the ones with no shader
    /// ([`Model::unshaded`]) too; effect shapes only with
    /// `draw_effects` (placed references do not draw them, so a ray must
    /// not stop on them either).
    pub fn from_model(model: &Model, draw_effects: bool) -> PickMesh {
        let mut out = PickMesh::default();
        let shapes = model.shapes.iter().chain(&model.unshaded);
        for s in shapes.filter(|s| draw_effects || !s.effect) {
            let base = out.positions.len() as u32;
            let m = s.mesh.transform;
            out.positions.extend(
                s.mesh
                    .vertices
                    .iter()
                    .map(|v| m.transform_point3(Vec3::from(v.position))),
            );
            let n = s.mesh.vertices.len() as u32;
            for t in index_list(&s.mesh.indices).as_chunks::<3>().0 {
                if t.iter().all(|&i| i < n) {
                    out.triangles.push([base + t[0], base + t[1], base + t[2]]);
                }
            }
        }
        out.bounds = Aabb::from_points(out.positions.iter().copied());
        if out.triangles.is_empty() && !model.hidden.is_empty() {
            let positions: Vec<Vec3> = model.hidden.iter().flatten().copied().collect();
            let triangles = (0..model.hidden.len() as u32)
                .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
                .collect();
            out.hidden = Some(Box::new(PickMesh::from_triangles(positions, triangles)));
        }
        out
    }

    /// [`PickMesh::ray_placed`] against the hidden shapes of a model that
    /// has nothing else for a ray to meet; `None` for any other.
    pub fn ray_hidden(&self, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.hidden.as_ref()?.ray_placed(xf, origin, dir)
    }

    /// A mesh from raw triangles (tests, tools).
    pub fn from_triangles(positions: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> PickMesh {
        let n = positions.len() as u32;
        let triangles = triangles
            .into_iter()
            .filter(|t| t.iter().all(|&i| i < n))
            .collect();
        let bounds = Aabb::from_points(positions.iter().copied());
        PickMesh {
            positions,
            triangles,
            bounds,
            hidden: None,
        }
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Parameter `t > 0` (in units of `dir`'s length) at which the ray
    /// `origin + t * dir` first crosses a triangle, either side.
    pub fn ray(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        Some(self.first(origin, dir)?.0)
    }

    /// The first triangle crossed: its `t` and its corners.
    fn first(&self, origin: Vec3, dir: Vec3) -> Option<(f32, [Vec3; 3])> {
        let b = self.bounds?;
        crate::mesh::ray_box(origin, dir, &b)?;
        let mut best: Option<(f32, [Vec3; 3])> = None;
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.positions[i as usize]);
            if let Some(d) = ray_triangle(origin, dir, a, b, c)
                && best.is_none_or(|x| d < x.0)
            {
                best = Some((d, [a, b, c]));
            }
        }
        best
    }

    /// [`ray`](Self::ray) for an instance placed at `xf`: the world ray is
    /// taken into model space, so `t` stays a distance along the world
    /// `dir` (a world distance when `dir` is a unit vector).
    pub fn ray_placed(&self, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        let inv = xf.inverse();
        if !inv.is_finite() {
            return None;
        }
        self.ray(inv.transform_point3(origin), inv.transform_vector3(dir))
    }
}

/// [`PickMesh::ray_placed`], with the normal of the triangle met, turned
/// toward the ray's origin.
impl PickMesh {
    pub fn hit_placed(&self, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)> {
        let inv = xf.inverse();
        if !inv.is_finite() {
            return None;
        }
        let (t, corners) = self.first(inv.transform_point3(origin), inv.transform_vector3(dir))?;
        let [a, b, c] = corners.map(|p| xf.transform_point3(p));
        let n = (b - a).cross(c - a).try_normalize()?;
        Some((t, if n.dot(dir) > 0.0 { -n } else { n }))
    }
}

/// Möller–Trumbore, two-sided: `t > 0` where the ray crosses triangle
/// `abc`.
pub fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 1e-6).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_names_the_normal_toward_the_ray() {
        // The wall turned a quarter: it lies in the plane y = 2.
        let xf = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let w = wall(2.0);
        let (t, n) = w.hit_placed(&xf, Vec3::ZERO, Vec3::Y).expect("the wall");
        assert!(
            (t - 2.0).abs() < 1e-5 && (n - Vec3::NEG_Y).length() < 1e-5,
            "{t} {n}"
        );
        let (_, n) = w
            .hit_placed(&xf, Vec3::new(0.0, 4.0, 0.0), Vec3::NEG_Y)
            .expect("from behind");
        assert!((n - Vec3::Y).length() < 1e-5, "{n}");
        assert_eq!(w.hit_placed(&xf, Vec3::ZERO, Vec3::X), None);
        assert_eq!(w.hit_placed(&Mat4::ZERO, Vec3::ZERO, Vec3::Y), None);
    }

    /// A unit square in the plane x = `x`, facing -X.
    fn wall(x: f32) -> PickMesh {
        PickMesh::from_triangles(
            vec![
                Vec3::new(x, -1.0, -1.0),
                Vec3::new(x, 1.0, -1.0),
                Vec3::new(x, 1.0, 1.0),
                Vec3::new(x, -1.0, 1.0),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
    }

    #[test]
    fn a_ray_hits_the_nearest_triangle_from_either_side() {
        let w = wall(5.0);
        let t = w.ray(Vec3::ZERO, Vec3::X).expect("hit");
        assert!((t - 5.0).abs() < 1e-5);
        // From behind.
        let t = w.ray(Vec3::new(9.0, 0.0, 0.0), Vec3::NEG_X).expect("hit");
        assert!((t - 4.0).abs() < 1e-5);
        // Past the edge, parallel, and pointing away: no hit.
        assert!(w.ray(Vec3::new(0.0, 1.5, 0.0), Vec3::X).is_none());
        assert!(w.ray(Vec3::ZERO, Vec3::Y).is_none());
        assert!(w.ray(Vec3::ZERO, Vec3::NEG_X).is_none());
    }

    #[test]
    fn placed_meshes_are_tested_in_world_space() {
        let w = wall(5.0);
        // Scaled by 10 and moved 100 along Y: the wall is at x = 50,
        // spanning y in 90..110.
        let xf = Mat4::from_translation(Vec3::new(0.0, 100.0, 0.0))
            * Mat4::from_scale(Vec3::splat(10.0));
        let t = w
            .ray_placed(&xf, Vec3::new(0.0, 100.0, 0.0), Vec3::X)
            .expect("hit");
        assert!((t - 50.0).abs() < 1e-3, "{t}");
        assert!(w.ray_placed(&xf, Vec3::ZERO, Vec3::X).is_none());
        // A degenerate transform is not a hit, not a panic.
        assert!(w.ray_placed(&Mat4::ZERO, Vec3::ZERO, Vec3::X).is_none());
    }

    #[test]
    fn out_of_range_indices_are_dropped() {
        let m = PickMesh::from_triangles(vec![Vec3::ZERO; 3], vec![[0, 1, 2], [0, 1, 9]]);
        assert_eq!(m.triangle_count(), 1);
    }

    #[test]
    fn model_shapes_keep_their_shape_transform() {
        use crate::material::Material;
        use crate::mesh::{PackedMesh, Vertex};
        use crate::model::ModelShape;
        let v = |x: f32, y: f32, z: f32| Vertex {
            position: [x, y, z],
            normal: [0.0; 3],
            tangent: [0.0; 4],
            uv: [0.0; 2],
            color: [0; 4],
        };
        let mesh = PackedMesh {
            vertices: vec![v(0.0, -1.0, -1.0), v(0.0, 1.0, -1.0), v(0.0, 0.0, 1.0)],
            indices: Indices::new([0, 1, 2], 3),
            bounds: None,
            // The shape sits 7 units along X inside the model.
            transform: Mat4::from_translation(Vec3::new(7.0, 0.0, 0.0)),
        };
        let model = Model {
            shapes: vec![ModelShape {
                scabbard: false,
                index: 0,
                nodes: Vec::new(),
                name: None,
                mesh,
                material: Material::water(),
                sky: None,
                skin: None,
                block: u32::MAX,
                effect: false,
            }],
            unshaded: Vec::new(),
            hidden: Vec::new(),
            bounds: None,
            weight_heavy: None,
            hangs_from: None,
            effects: None,
            inv_marker: None,
        };
        let p = PickMesh::from_model(&model, false);
        assert_eq!(p.triangle_count(), 1);
        let t = p.ray(Vec3::ZERO, Vec3::X).expect("hit");
        assert!((t - 7.0).abs() < 1e-5);
    }

    #[test]
    fn hidden_shapes_are_met_only_where_nothing_else_is() {
        let corners = [[5.0, -1.0, -1.0], [5.0, 1.0, -1.0], [5.0, 0.0, 1.0]];
        let mut model = Model {
            hidden: vec![corners.map(Vec3::from)],
            ..Model::default()
        };
        let p = PickMesh::from_model(&model, false);
        let at = |p: &PickMesh| p.ray_hidden(&Mat4::IDENTITY, Vec3::ZERO, Vec3::X);
        assert_eq!(p.triangle_count(), 0);
        assert_eq!(at(&p), Some(5.0));
        let solid = sky_nif::Mesh {
            positions: corners.map(Into::into).to_vec(),
            indices: vec![0, 1, 2],
            ..sky_nif::Mesh::default()
        };
        model.shapes = Model::from_meshes([(solid, crate::Material::water())])
            .unwrap()
            .shapes;
        assert_eq!(at(&PickMesh::from_model(&model, false)), None);
    }

    #[test]
    fn effect_shapes_block_rays_only_when_drawn() {
        let model = |effect: bool| {
            let mesh = sky_nif::Mesh {
                positions: vec![[0.0, -1.0, -1.0], [0.0, 1.0, -1.0], [0.0, 0.0, 1.0]],
                indices: vec![0, 1, 2],
                ..sky_nif::Mesh::default()
            };
            let mut m = Model::from_meshes([(mesh, crate::Material::water())]).unwrap();
            m.shapes[0].effect = effect;
            m
        };
        let solid = model(false);
        assert_eq!(PickMesh::from_model(&solid, false).triangle_count(), 1);
        let fx = model(true);
        assert_eq!(PickMesh::from_model(&fx, false).triangle_count(), 0);
        assert!(
            PickMesh::from_model(&fx, false)
                .ray(Vec3::NEG_X, Vec3::X)
                .is_none()
        );
        assert_eq!(PickMesh::from_model(&fx, true).triangle_count(), 1);
    }
}
