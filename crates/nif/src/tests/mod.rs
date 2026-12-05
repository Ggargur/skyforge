//! Unit tests over synthetic fixtures built with [`crate::testutil`].

mod anim;
mod blocks;
mod corrupt;
mod havok;
mod header;
mod scene;
mod shapes;
mod skin;

use crate::blocks::VertexAttributes as A;
use crate::testutil::{W, vertex_desc};

/// Flags of the simple static vertex format used by the fixtures:
/// full-precision position, UV, normal (24 bytes per vertex).
pub(crate) const STATIC_FLAGS: u16 = A::VERTEX | A::UVS | A::NORMALS | A::FULL_PRECISION;

/// Packs one vertex in [`STATIC_FLAGS`] layout; `uv` as half-float bits.
pub(crate) fn static_vertex(w: &mut W, p: [f32; 3], uv: [u16; 2], n: [u8; 3]) {
    w.vec3(p).f32(0.0).u16(uv[0]).u16(uv[1]).bytes(&n).u8(128);
}

/// Shape header fields shared by all `BSTriShape` fixtures.
pub(crate) struct ShapeSpec<'a> {
    pub name: i32,
    pub translation: [f32; 3],
    pub skin: i32,
    pub shader: i32,
    pub alpha: i32,
    pub flags: u16,
    pub num_vertices: u16,
    pub vertex_bytes: &'a [u8],
    pub triangles: &'a [[u16; 3]],
    /// Write the vertex/triangle data inline (false for SSE skinned shapes).
    pub inline: bool,
}

impl Default for ShapeSpec<'_> {
    fn default() -> Self {
        ShapeSpec {
            name: -1,
            translation: [0.0; 3],
            skin: -1,
            shader: -1,
            alpha: -1,
            flags: STATIC_FLAGS,
            num_vertices: 0,
            vertex_bytes: &[],
            triangles: &[],
            inline: true,
        }
    }
}

/// Encodes a `BSTriShape` body (without subclass trailing fields).
pub(crate) fn tri_shape(s: &ShapeSpec) -> W {
    let desc = vertex_desc(s.flags);
    let mut w = W::new();
    w.av_object(s.name, &[], s.translation, 1.0);
    w.vec3([0.0; 3]).f32(1.0); // bounding sphere
    w.i32(s.skin).i32(s.shader).i32(s.alpha);
    w.u64(desc.0);
    w.u16(s.triangles.len() as u16).u16(s.num_vertices);
    if s.inline {
        let size = s.vertex_bytes.len() + 6 * s.triangles.len();
        w.u32(size as u32).bytes(s.vertex_bytes);
        for t in s.triangles {
            w.u16(t[0]).u16(t[1]).u16(t[2]);
        }
    } else {
        w.u32(0);
    }
    w.u32(0); // particle data size
    w
}

/// A unit right triangle in the [`STATIC_FLAGS`] format.
pub(crate) fn triangle_vertices() -> Vec<u8> {
    let mut w = W::new();
    static_vertex(&mut w, [0.0, 0.0, 0.0], [0x0000, 0x0000], [128, 128, 255]);
    static_vertex(&mut w, [1.0, 0.0, 0.0], [0x3c00, 0x0000], [128, 128, 255]);
    static_vertex(&mut w, [0.0, 1.0, 0.0], [0x0000, 0x3c00], [128, 128, 255]);
    w.take()
}
