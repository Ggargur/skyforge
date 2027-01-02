//! Test-only writer for synthetic SSE NIFs with Havok collision.
//! Blocks get indices in the order they are added.

use sky_nif::Nif;

#[derive(Default)]
pub struct Bytes(pub Vec<u8>);

impl Bytes {
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32s(&mut self, v: &[f32]) -> &mut Self {
        for f in v {
            self.0.extend_from_slice(&f.to_le_bytes());
        }
        self
    }
    pub fn zeros(&mut self, n: usize) -> &mut Self {
        self.0.extend(std::iter::repeat_n(0u8, n));
        self
    }
    pub fn refs(&mut self, r: &[i32]) -> &mut Self {
        self.u32(r.len() as u32);
        for &x in r {
            self.i32(x);
        }
        self
    }
}

/// What a synthetic `bhkRigidBody(T)` carries.
#[derive(Clone, Copy)]
pub struct Body {
    pub shape: i32,
    pub layer: u8,
    /// The filter's flags byte (0x40: no collision; 0x80: linked group).
    pub flags: u8,
    /// Whether the body has a constraint (a hinge, a rope, ...).
    pub constrained: bool,
    /// The authored centre of mass (body space, Havok units).
    pub center: [f32; 3],
    pub translation: [f32; 3],
    pub mass: f32,
    pub motion: u8,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_factor: f32,
}

impl Body {
    pub fn new(shape: i32, layer: u8, mass: f32, motion: u8) -> Body {
        Body {
            shape,
            layer,
            flags: 0,
            constrained: false,
            center: [0.0; 3],
            translation: [0.0; 3],
            mass,
            motion,
            friction: 0.5,
            restitution: 0.4,
            linear_damping: 0.1,
            angular_damping: 0.05,
            gravity_factor: 1.0,
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut w = Bytes::default();
        w.i32(self.shape)
            .u8(self.layer)
            .u8(self.flags)
            .u16(0)
            .zeros(20);
        w.u8(1).u8(0).u16(0xffff);
        w.u32(0).u8(self.layer).u8(self.flags).u16(0).zeros(8);
        w.u8(1).u8(0).u16(0xffff);
        w.f32s(&self.translation).f32s(&[0.0]);
        w.f32s(&[0.0, 0.0, 0.0, 1.0]);
        w.f32s(&[0.0; 8]).f32s(&[0.0; 12]);
        w.f32s(&self.center).f32s(&[0.0]);
        w.f32s(&[
            self.mass,
            self.linear_damping,
            self.angular_damping,
            1.0,
            self.gravity_factor,
            self.friction,
            0.0,
            self.restitution,
            104.4,
            31.57,
            0.15,
        ]);
        w.u8(self.motion).u8(1).u8(1).u8(4).zeros(4).zeros(12);
        w.refs(if self.constrained { &[0] } else { &[] }).u16(0);
        w.0
    }
}

/// A `bhkRigidBody(T)` body: shape, layer, translation (Havok units),
/// mass and motion system; identity rotation.
pub fn rigid_body(shape: i32, layer: u8, t: [f32; 3], mass: f32, motion: u8) -> Vec<u8> {
    Body {
        translation: t,
        ..Body::new(shape, layer, mass, motion)
    }
    .bytes()
}

#[derive(Default)]
pub struct NifWriter {
    blocks: Vec<(String, Vec<u8>)>,
    strings: Vec<String>,
}

impl NifWriter {
    pub fn new() -> Self {
        NifWriter {
            blocks: Vec::new(),
            strings: Vec::new(),
        }
    }

    /// A string of the header's table: its index.
    pub fn string(&mut self, s: &str) -> i32 {
        self.strings.push(s.to_owned());
        self.strings.len() as i32 - 1
    }

    pub fn block(&mut self, t: &str, data: Vec<u8>) -> i32 {
        self.blocks.push((t.to_owned(), data));
        self.blocks.len() as i32 - 1
    }

    /// An `NiNode` with identity rotation.
    pub fn node(&mut self, children: &[i32], collision: i32, t: [f32; 3], scale: f32) -> i32 {
        self.node_of(-1, children, collision, t, scale)
    }

    /// An `NiNode` named by the string `name`.
    pub fn named_node(&mut self, name: i32, children: &[i32], collision: i32, t: [f32; 3]) -> i32 {
        self.node_of(name, children, collision, t, 1.0)
    }

    fn node_of(
        &mut self,
        name: i32,
        children: &[i32],
        collision: i32,
        t: [f32; 3],
        scale: f32,
    ) -> i32 {
        let mut w = Bytes::default();
        w.i32(name).refs(&[]).i32(-1).u32(14);
        w.f32s(&t)
            .f32s(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        w.f32s(&[scale]).i32(collision);
        w.refs(children).refs(&[]);
        self.block("NiNode", w.0)
    }

    /// An `NiControllerSequence` named `name` that moves the node named
    /// `node` with the interpolator `interpolator`.
    pub fn sequence(&mut self, name: i32, node: i32, interpolator: i32) -> i32 {
        let mut w = Bytes::default();
        w.i32(name).u32(1).u32(1);
        w.i32(interpolator).i32(-1).u8(0).i32(node);
        w.i32(-1).i32(-1).i32(-1).i32(-1);
        w.f32s(&[1.0]).i32(-1).u32(2).f32s(&[1.0, 0.0, 1.0]);
        w.i32(-1).i32(-1).u16(0);
        self.block("NiControllerSequence", w.0)
    }

    pub fn transform_interpolator(&mut self, data: i32) -> i32 {
        let mut w = Bytes::default();
        w.f32s(&[0.0; 3]).f32s(&[1.0, 0.0, 0.0, 0.0]).f32s(&[1.0]);
        w.i32(data);
        self.block("NiTransformInterpolator", w.0)
    }

    /// An `NiTransformData` with linear translation keys a second apart.
    pub fn translation_data(&mut self, keys: &[[f32; 3]]) -> i32 {
        let mut w = Bytes::default();
        w.u32(0).u32(keys.len() as u32).u32(1);
        for (i, k) in keys.iter().enumerate() {
            w.f32s(&[i as f32]).f32s(k);
        }
        w.u32(0);
        self.block("NiTransformData", w.0)
    }

    pub fn collision_object(&mut self, target: i32, body: i32) -> i32 {
        let mut w = Bytes::default();
        w.i32(target).u16(0x81).i32(body);
        self.block("bhkCollisionObject", w.0)
    }

    pub fn sp_collision_object(&mut self, target: i32, body: i32) -> i32 {
        let mut w = Bytes::default();
        w.i32(target).u16(0x81).i32(body);
        self.block("bhkSPCollisionObject", w.0)
    }

    pub fn phantom(&mut self, shape: i32, layer: u8) -> i32 {
        let mut w = Bytes::default();
        w.i32(shape).u8(layer).u8(0).u16(0).zeros(20).zeros(8);
        w.f32s(&[
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        self.block("bhkSimpleShapePhantom", w.0)
    }

    pub fn box_shape(&mut self, half: [f32; 3], radius: f32) -> i32 {
        self.box_shape_of(half, radius, 0)
    }

    /// A `bhkBoxShape` of the Havok material `material`.
    pub fn box_shape_of(&mut self, half: [f32; 3], radius: f32, material: u32) -> i32 {
        let mut w = Bytes::default();
        w.u32(material)
            .f32s(&[radius])
            .zeros(8)
            .f32s(&half)
            .f32s(&[0.0]);
        self.block("bhkBoxShape", w.0)
    }

    /// A `bhkConvexVerticesShape` over `points` with convex radius
    /// `radius` (no face planes).
    pub fn convex_vertices(&mut self, points: &[[f32; 3]], radius: f32) -> i32 {
        let mut w = Bytes::default();
        w.u32(0).f32s(&[radius]).zeros(24);
        w.u32(points.len() as u32);
        for p in points {
            w.f32s(p).f32s(&[0.0]);
        }
        w.u32(0);
        self.block("bhkConvexVerticesShape", w.0)
    }

    /// An empty `NiSkinInstance`: the model counts as skinned.
    pub fn skin_instance(&mut self) -> i32 {
        let mut w = Bytes::default();
        w.i32(-1).i32(-1).i32(-1).refs(&[]);
        self.block("NiSkinInstance", w.0)
    }

    pub fn sphere(&mut self, radius: f32) -> i32 {
        let mut w = Bytes::default();
        w.u32(0).f32s(&[radius]);
        self.block("bhkSphereShape", w.0)
    }

    pub fn capsule(&mut self, a: [f32; 3], b: [f32; 3], radius: f32) -> i32 {
        let mut w = Bytes::default();
        w.u32(0).f32s(&[radius]).zeros(8);
        w.f32s(&a).f32s(&[radius]).f32s(&b).f32s(&[radius]);
        self.block("bhkCapsuleShape", w.0)
    }

    pub fn transform_shape(&mut self, shape: i32, m: [f32; 16]) -> i32 {
        let mut w = Bytes::default();
        w.i32(shape).u32(0).f32s(&[0.0]).zeros(8).f32s(&m);
        self.block("bhkConvexTransformShape", w.0)
    }

    pub fn list(&mut self, shapes: &[i32]) -> i32 {
        let mut w = Bytes::default();
        w.refs(shapes).u32(0).zeros(24).u32(0);
        self.block("bhkListShape", w.0)
    }

    pub fn mopp(&mut self, shape: i32) -> i32 {
        let mut w = Bytes::default();
        w.i32(shape).zeros(12).f32s(&[1.0]).u32(0);
        w.f32s(&[0.0, 0.0, 0.0, 1.0]).u8(1);
        self.block("bhkMoppBvTreeShape", w.0)
    }

    /// A `bhkNiTriStripsShape` over the `NiTriStripsData` blocks `strips`.
    pub fn tri_strips_shape(&mut self, strips: &[i32], scale: [f32; 3]) -> i32 {
        let mut w = Bytes::default();
        w.u32(0).f32s(&[0.1]).zeros(20).u32(1);
        w.f32s(&[scale[0], scale[1], scale[2], 0.0]);
        w.refs(strips).u32(1).u8(1).u8(0).u16(0);
        self.block("bhkNiTriStripsShape", w.0)
    }

    /// An `NiTriStripsData` with one strip over `verts`.
    pub fn tri_strips_data(&mut self, verts: &[[f32; 3]]) -> i32 {
        let mut w = Bytes::default();
        w.i32(0).u16(verts.len() as u16).u8(0).u8(0).u8(1);
        for v in verts {
            w.f32s(v);
        }
        w.u16(0).u32(0).u8(0); // vector flags, material crc, no normals
        w.f32s(&[0.0, 0.0, 0.0, 0.0]); // centre, radius
        w.u8(0); // no vertex colours
        w.u16(0).i32(-1); // consistency flags, additional data
        let n = verts.len() as u16;
        w.u16(n.saturating_sub(2)).u16(1).u16(n).u8(1);
        for i in 0..n {
            w.u16(i);
        }
        self.block("NiTriStripsData", w.0)
    }

    pub fn cms(&mut self, data: i32) -> i32 {
        self.cms_scaled(data, [1.0, 1.0, 1.0])
    }

    pub fn cms_scaled(&mut self, data: i32, scale: [f32; 3]) -> i32 {
        let mut w = Bytes::default();
        w.i32(0)
            .u32(0)
            .f32s(&[0.005, 0.0, scale[0], scale[1], scale[2], 0.0]);
        w.f32s(&[0.005, 1.0, 1.0, 1.0, 0.0]).i32(data);
        self.block("bhkCompressedMeshShape", w.0)
    }

    /// Compressed mesh data: one chunk holding a 1 m quad (two triangles
    /// in a strip) at the origin.
    pub fn cms_data_quad(&mut self) -> i32 {
        self.cms_data_grid(
            &[[0, 0, 0], [1000, 0, 0], [0, 1000, 0], [1000, 1000, 0]],
            &[4],
            &[0, 1, 2, 3],
        )
    }

    pub fn cms_data_grid(&mut self, verts: &[[u16; 3]], strips: &[u16], indices: &[u16]) -> i32 {
        self.cms_data_grid_layer(verts, strips, indices, 1, 0)
    }

    /// Like [`NifWriter::cms_data_grid`] with the chunk's material filter
    /// on `layer` with `flags`.
    pub fn cms_data_grid_layer(
        &mut self,
        verts: &[[u16; 3]],
        strips: &[u16],
        indices: &[u16],
        layer: u8,
        flags: u8,
    ) -> i32 {
        self.cms_data_grid_of(verts, strips, indices, (layer, flags), 0)
    }

    /// Like [`NifWriter::cms_data_grid_layer`] with the chunk's Havok
    /// material.
    pub fn cms_data_grid_of(
        &mut self,
        verts: &[[u16; 3]],
        strips: &[u16],
        indices: &[u16],
        (layer, flags): (u8, u8),
        material: u32,
    ) -> i32 {
        let mut w = Bytes::default();
        w.u32(17).u32(18).u32(0x3ffff).u32(0x1ffff).f32s(&[0.001]);
        w.f32s(&[0.0; 4]).f32s(&[1.0; 4]).u8(0).u8(1);
        w.u32(0).u32(0).u32(0);
        w.u32(1).u32(material).u8(layer).u8(flags).u16(0);
        w.u32(0);
        w.u32(1).f32s(&[0.0; 4]).f32s(&[0.0, 0.0, 0.0, 1.0]);
        w.u32(0).u32(0);
        w.u32(1).f32s(&[0.0; 4]).u32(0).u16(0xffff).u16(0);
        w.u32(verts.len() as u32 * 3);
        for v in verts {
            w.u16(v[0]).u16(v[1]).u16(v[2]);
        }
        w.u32(indices.len() as u32);
        for &i in indices {
            w.u16(i);
        }
        w.u32(strips.len() as u32);
        for &s in strips {
            w.u16(s);
        }
        w.u32(0).u32(0);
        self.block("bhkCompressedMeshShapeData", w.0)
    }

    /// `bhkConstraintCInfo` between the body blocks `a` and `b`.
    fn constraint_cinfo(w: &mut Bytes, a: i32, b: i32) {
        w.u32(2).i32(a).i32(b).u32(1);
    }

    /// A hinge frame (Havok 2010 order) around `axis` at `pivot`.
    fn hinge_frame(w: &mut Bytes, axis: [f32; 3], perp: [f32; 3], pivot: [f32; 3]) {
        let a = glam::Vec3::from(axis);
        let p = glam::Vec3::from(perp);
        let p2 = a.cross(p);
        w.f32s(&axis).f32s(&[0.0]);
        w.f32s(&perp).f32s(&[0.0]);
        w.f32s(&p2.to_array()).f32s(&[0.0]);
        w.f32s(&pivot).f32s(&[0.0]);
    }

    /// A `bhkBallAndSocketConstraint` (`b` -1: the world).
    pub fn ball_and_socket(&mut self, a: i32, b: i32, pivot_a: [f32; 3], pivot_b: [f32; 3]) -> i32 {
        let mut w = Bytes::default();
        Self::constraint_cinfo(&mut w, a, b);
        w.f32s(&pivot_a).f32s(&[0.0]).f32s(&pivot_b).f32s(&[0.0]);
        self.block("bhkBallAndSocketConstraint", w.0)
    }

    /// A `bhkLimitedHingeConstraint` about `axis` (zero angle along
    /// `perp`), pivots given in each body's space.
    #[allow(clippy::too_many_arguments)]
    pub fn limited_hinge(
        &mut self,
        a: i32,
        b: i32,
        axis: [f32; 3],
        perp: [f32; 3],
        pivot_a: [f32; 3],
        pivot_b: [f32; 3],
        limits: [f32; 2],
        friction: f32,
    ) -> i32 {
        let mut w = Bytes::default();
        Self::constraint_cinfo(&mut w, a, b);
        Self::hinge_frame(&mut w, axis, perp, pivot_a);
        Self::hinge_frame(&mut w, axis, perp, pivot_b);
        w.f32s(&[limits[0], limits[1], friction]).u8(0);
        self.block("bhkLimitedHingeConstraint", w.0)
    }

    /// A free `bhkHingeConstraint` wrapped in a `bhkBreakableConstraint`
    /// that breaks past `threshold`.
    pub fn breakable_hinge(
        &mut self,
        a: i32,
        b: i32,
        axis: [f32; 3],
        perp: [f32; 3],
        pivot: [f32; 3],
        threshold: f32,
    ) -> i32 {
        let mut w = Bytes::default();
        Self::constraint_cinfo(&mut w, a, b);
        w.u32(1);
        Self::constraint_cinfo(&mut w, a, b);
        Self::hinge_frame(&mut w, axis, perp, pivot);
        Self::hinge_frame(&mut w, axis, perp, pivot);
        w.f32s(&[threshold]).u8(1);
        self.block("bhkBreakableConstraint", w.0)
    }

    /// A `bhkRagdollConstraint` twisting about `twist` (plane `plane`).
    pub fn ragdoll(
        &mut self,
        a: i32,
        b: i32,
        twist: [f32; 3],
        plane: [f32; 3],
        pivot: [f32; 3],
        cone: f32,
    ) -> i32 {
        let mut w = Bytes::default();
        Self::constraint_cinfo(&mut w, a, b);
        for _ in 0..2 {
            w.f32s(&twist).f32s(&[0.0]);
            w.f32s(&plane).f32s(&[0.0]);
            w.f32s(&[0.0; 4]);
            w.f32s(&pivot).f32s(&[0.0]);
        }
        w.f32s(&[cone, -0.3, 0.3, -0.2, 0.2, 0.0]).u8(0);
        self.block("bhkRagdollConstraint", w.0)
    }

    /// A `bhkStiffSpringConstraint`.
    pub fn stiff_spring(
        &mut self,
        a: i32,
        b: i32,
        pivot_a: [f32; 3],
        pivot_b: [f32; 3],
        length: f32,
    ) -> i32 {
        let mut w = Bytes::default();
        Self::constraint_cinfo(&mut w, a, b);
        w.f32s(&pivot_a).f32s(&[0.0]).f32s(&pivot_b).f32s(&[0.0]);
        w.f32s(&[length]);
        self.block("bhkStiffSpringConstraint", w.0)
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut types: Vec<&str> = Vec::new();
        let mut index = Vec::new();
        for (t, _) in &self.blocks {
            let i = match types.iter().position(|x| x == t) {
                Some(i) => i,
                None => {
                    types.push(t);
                    types.len() - 1
                }
            };
            index.push(i as u16);
        }
        let mut w = Bytes::default();
        w.0.extend_from_slice(b"Gamebryo File Format, Version 20.2.0.7\n");
        w.u32(0x1402_0007)
            .u8(1)
            .u32(12)
            .u32(self.blocks.len() as u32);
        w.u32(100);
        for s in ["t", "p", "e"] {
            w.u8(2);
            w.0.extend_from_slice(s.as_bytes());
            w.u8(0);
        }
        w.u16(types.len() as u16);
        for t in &types {
            w.u32(t.len() as u32);
            w.0.extend_from_slice(t.as_bytes());
        }
        for i in &index {
            w.u16(*i);
        }
        for (_, b) in &self.blocks {
            w.u32(b.len() as u32);
        }
        let longest = self.strings.iter().map(String::len).max().unwrap_or(0);
        w.u32(self.strings.len() as u32).u32(longest as u32);
        for s in &self.strings {
            w.u32(s.len() as u32);
            w.0.extend_from_slice(s.as_bytes());
        }
        w.u32(0); // groups
        for (_, b) in &self.blocks {
            w.0.extend_from_slice(b);
        }
        w.u32(1).i32(0); // root: block 0
        w.0
    }

    pub fn parse(&self) -> Nif {
        let nif = Nif::parse(&self.bytes()).expect("synthetic nif parses");
        assert!(nif.warnings().is_empty(), "{:?}", nif.warnings());
        nif
    }
}
