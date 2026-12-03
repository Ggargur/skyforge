//! SSE packed vertex format (nif.xml `BSVertexDesc` / `BSVertexDataSSE`).

use crate::error::{NifError, Result};
use crate::half::f16_to_f32;
use crate::math::Vec3;

/// Vertex attribute flags (bits 44..56 of the vertex descriptor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VertexAttributes(pub u16);

impl VertexAttributes {
    pub const VERTEX: u16 = 0x001;
    pub const UVS: u16 = 0x002;
    pub const UVS_2: u16 = 0x004;
    pub const NORMALS: u16 = 0x008;
    pub const TANGENTS: u16 = 0x010;
    pub const VERTEX_COLORS: u16 = 0x020;
    pub const SKINNED: u16 = 0x040;
    pub const LAND_DATA: u16 = 0x080;
    pub const EYE_DATA: u16 = 0x100;
    pub const INSTANCE: u16 = 0x200;
    pub const FULL_PRECISION: u16 = 0x400;

    /// `true` if every bit of `flag` is set.
    pub fn has(self, flag: u16) -> bool {
        self.0 & flag == flag
    }
}

/// The 64-bit vertex descriptor: stride, per-attribute offsets and flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VertexDesc(pub u64);

impl VertexDesc {
    fn nibble(self, shift: u32) -> usize {
        ((self.0 >> shift) & 0xf) as usize
    }
    /// Bytes per vertex.
    pub fn vertex_size(self) -> usize {
        self.nibble(0) * 4
    }
    /// Byte offset of the first UV set.
    pub fn uv_offset(self) -> usize {
        self.nibble(8) * 4
    }
    pub fn uv2_offset(self) -> usize {
        self.nibble(12) * 4
    }
    pub fn normal_offset(self) -> usize {
        self.nibble(16) * 4
    }
    pub fn tangent_offset(self) -> usize {
        self.nibble(20) * 4
    }
    pub fn color_offset(self) -> usize {
        self.nibble(24) * 4
    }
    pub fn skinning_offset(self) -> usize {
        self.nibble(28) * 4
    }
    pub fn eye_offset(self) -> usize {
        self.nibble(36) * 4
    }
    /// Attribute flags.
    pub fn attributes(self) -> VertexAttributes {
        VertexAttributes(((self.0 >> 44) & 0xfff) as u16)
    }
}

/// Decoded vertices in structure-of-arrays form. A vector is empty when
/// the attribute is absent from the vertex format. Landscape data
/// (`LAND_DATA`, unused by mesh files) is not decoded.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VertexBuffer {
    /// Number of vertices (positions may be absent, e.g. for dynamic shapes).
    pub count: usize,
    pub positions: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set (`UVS_2`).
    pub uvs2: Vec<[f32; 2]>,
    pub normals: Vec<Vec3>,
    pub tangents: Vec<Vec3>,
    /// Bitangent assembled from the spare components of position, normal and tangent.
    pub bitangents: Vec<Vec3>,
    pub colors: Vec<[u8; 4]>,
    pub bone_weights: Vec<[f32; 4]>,
    pub bone_indices: Vec<[u8; 4]>,
    pub eye_data: Vec<f32>,
}

impl VertexBuffer {
    /// Number of vertices.
    pub fn len(&self) -> usize {
        self.count
    }
    /// `true` when there are no vertices.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Maps a byte in `0..=255` to `-1.0..=1.0`.
fn norm_byte(b: u8) -> f32 {
    f32::from(b) / 255.0 * 2.0 - 1.0
}

fn h(v: &[u8], o: usize) -> f32 {
    f16_to_f32(u16::from_le_bytes([v[o], v[o + 1]]))
}

fn f(v: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]])
}

/// Decodes `count` packed vertices. `sse` selects the Skyrim SE layout
/// (`BSVertexDataSSE` in nif.xml), whose positions are always 32-bit floats
/// whatever the `FULL_PRECISION` flag says; otherwise (FO4-style streams)
/// that flag chooses between float and half positions.
pub(crate) fn decode(
    desc: VertexDesc,
    data: &[u8],
    count: usize,
    sse: bool,
) -> Result<VertexBuffer> {
    let stride = desc.vertex_size();
    let a = desc.attributes();
    let invalid = || NifError::Invalid {
        what: "vertex descriptor",
        value: desc.0,
    };
    if count > 0 && stride == 0 {
        return Err(invalid());
    }
    let full = sse || a.has(VertexAttributes::FULL_PRECISION);
    let has_tangents = a.has(VertexAttributes::TANGENTS);
    // Every present attribute must fit inside the stride.
    let mut fields: Vec<(usize, usize)> = Vec::new();
    if a.has(VertexAttributes::VERTEX) {
        fields.push((0, if full { 16 } else { 8 }));
    }
    if a.has(VertexAttributes::UVS) {
        fields.push((desc.uv_offset(), 4));
    }
    if a.has(VertexAttributes::UVS_2) {
        fields.push((desc.uv2_offset(), 4));
    }
    if a.has(VertexAttributes::NORMALS) {
        fields.push((desc.normal_offset(), 4));
    }
    if a.has(VertexAttributes::NORMALS) && has_tangents {
        fields.push((desc.tangent_offset(), 4));
    }
    if a.has(VertexAttributes::VERTEX_COLORS) {
        fields.push((desc.color_offset(), 4));
    }
    if a.has(VertexAttributes::SKINNED) {
        fields.push((desc.skinning_offset(), 12));
    }
    if a.has(VertexAttributes::EYE_DATA) {
        fields.push((desc.eye_offset(), 4));
    }
    if fields.iter().any(|&(o, n)| o + n > stride) {
        return Err(invalid());
    }
    let need = stride.checked_mul(count).ok_or_else(invalid)?;
    if data.len() < need {
        return Err(NifError::Truncated {
            what: "vertex data",
            offset: 0,
        });
    }

    let mut vb = VertexBuffer {
        count,
        ..VertexBuffer::default()
    };
    let with = |flag: u16| if a.has(flag) { count } else { 0 };
    vb.positions.reserve(with(VertexAttributes::VERTEX));
    let tangent_space = a.has(VertexAttributes::NORMALS) && has_tangents;
    for v in data.chunks_exact(stride.max(1)).take(count) {
        let mut bitangent = [0.0f32; 3];
        if a.has(VertexAttributes::VERTEX) {
            if full {
                vb.positions.push([f(v, 0), f(v, 4), f(v, 8)]);
                bitangent[0] = f(v, 12);
            } else {
                vb.positions.push([h(v, 0), h(v, 2), h(v, 4)]);
                bitangent[0] = h(v, 6);
            }
        }
        if a.has(VertexAttributes::UVS) {
            let o = desc.uv_offset();
            vb.uvs.push([h(v, o), h(v, o + 2)]);
        }
        if a.has(VertexAttributes::UVS_2) {
            let o = desc.uv2_offset();
            vb.uvs2.push([h(v, o), h(v, o + 2)]);
        }
        if a.has(VertexAttributes::NORMALS) {
            let o = desc.normal_offset();
            vb.normals
                .push([norm_byte(v[o]), norm_byte(v[o + 1]), norm_byte(v[o + 2])]);
            bitangent[1] = norm_byte(v[o + 3]);
        }
        if tangent_space {
            let o = desc.tangent_offset();
            vb.tangents
                .push([norm_byte(v[o]), norm_byte(v[o + 1]), norm_byte(v[o + 2])]);
            bitangent[2] = norm_byte(v[o + 3]);
            vb.bitangents.push(bitangent);
        }
        if a.has(VertexAttributes::VERTEX_COLORS) {
            let o = desc.color_offset();
            vb.colors.push([v[o], v[o + 1], v[o + 2], v[o + 3]]);
        }
        if a.has(VertexAttributes::SKINNED) {
            let o = desc.skinning_offset();
            vb.bone_weights
                .push([h(v, o), h(v, o + 2), h(v, o + 4), h(v, o + 6)]);
            vb.bone_indices
                .push([v[o + 8], v[o + 9], v[o + 10], v[o + 11]]);
        }
        if a.has(VertexAttributes::EYE_DATA) {
            vb.eye_data.push(f(v, desc.eye_offset()));
        }
    }
    Ok(vb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::vertex_desc as desc;

    #[test]
    fn descriptor_fields() {
        let d = desc(
            VertexAttributes::VERTEX
                | VertexAttributes::UVS
                | VertexAttributes::NORMALS
                | VertexAttributes::FULL_PRECISION,
        );
        assert_eq!(d.vertex_size(), 24);
        assert_eq!(d.uv_offset(), 16);
        assert_eq!(d.normal_offset(), 20);
        assert!(d.attributes().has(VertexAttributes::FULL_PRECISION));
    }

    #[test]
    fn decodes_second_uv_set() {
        let d = desc(VertexAttributes::VERTEX | VertexAttributes::UVS | VertexAttributes::UVS_2);
        assert_eq!(d.vertex_size(), 24);
        assert_eq!(d.uv2_offset(), 20);
        // pos (0,0,0) + w as floats, uv (0, 1), uv2 (0.5, 2)
        let mut v = vec![0u8; 16];
        for x in [0u16, 0x3c00, 0x3800, 0x4000] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        let vb = decode(d, &v, 1, true).unwrap();
        assert_eq!(vb.uvs, vec![[0.0, 1.0]]);
        assert_eq!(vb.uvs2, vec![[0.5, 2.0]]);
    }

    #[test]
    fn sse_positions_are_full_precision_without_the_flag() {
        // SSE (BS 100) always stores `Vector3 + Bitangent X` as floats
        // (nif.xml BSVertexDataSSE); the FULL_PRECISION flag is often clear.
        let flags = VertexAttributes::VERTEX | VertexAttributes::UVS;
        // stride 20, uv at offset 16
        let d = VertexDesc((u64::from(flags) << 44) | (4 << 8) | 5);
        let mut v = Vec::new();
        for x in [1.0f32, -2.0, 57.5, 0.25] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&0x3800u16.to_le_bytes());
        v.extend_from_slice(&0x3c00u16.to_le_bytes());
        let vb = decode(d, &v, 1, true).unwrap();
        assert_eq!(vb.positions, vec![[1.0, -2.0, 57.5]]);
        assert_eq!(vb.uvs, vec![[0.5, 1.0]]);
    }

    /// The descriptor of vanilla `meshes/clutter/barrel01.nif`: position,
    /// UV, normal, tangent; FULL_PRECISION clear; stride 28 with the UV at
    /// byte 16. Reading it through the FO4 half path (the original bug)
    /// turns a vertex at (24, 0, 16) into garbage.
    #[test]
    fn vanilla_descriptor_decodes_float_positions() {
        let d = VertexDesc(0x1b00000650407);
        let a = d.attributes();
        assert!(a.has(VertexAttributes::VERTEX) && !a.has(VertexAttributes::FULL_PRECISION));
        assert_eq!((d.vertex_size(), d.uv_offset()), (28, 16));
        assert_eq!(desc(a.0), d, "test helper must follow the SSE layout");
        let mut v = Vec::new();
        for x in [24.0f32, 0.0, 16.0, -0.3] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&[0x00, 0x3e, 0x00, 0x3c]); // uv (1.5, 1.0)
        v.extend_from_slice(&[255, 127, 108, 255]); // normal + bitangent y
        v.extend_from_slice(&[108, 126, 0, 126]); // tangent + bitangent z
        let vb = decode(d, &v, 1, true).unwrap();
        assert_eq!(vb.positions, vec![[24.0, 0.0, 16.0]]);
        assert_eq!(vb.uvs, vec![[1.5, 1.0]]);
        assert_eq!(vb.bitangents[0][0], -0.3);
        let wrong = decode(d, &v, 1, false).unwrap();
        assert_ne!(wrong.positions, vb.positions);
    }

    #[test]
    fn decodes_half_precision_positions() {
        // FO4-style stream: 8-byte half positions, uv at offset 8, stride 12.
        let flags = VertexAttributes::VERTEX | VertexAttributes::UVS;
        let d = VertexDesc((u64::from(flags) << 44) | (2 << 8) | 3);
        // pos (1, -2, 0.5) as halves, w unused, uv (0.5, 1)
        let v: Vec<u8> = [0x3c00u16, 0xc000, 0x3800, 0, 0x3800, 0x3c00]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let vb = decode(d, &v, 1, false).unwrap();
        assert_eq!(vb.positions, vec![[1.0, -2.0, 0.5]]);
        assert_eq!(vb.uvs, vec![[0.5, 1.0]]);
        assert!(vb.normals.is_empty());
    }

    #[test]
    fn decodes_full_vertex() {
        let flags = VertexAttributes::VERTEX
            | VertexAttributes::UVS
            | VertexAttributes::NORMALS
            | VertexAttributes::TANGENTS
            | VertexAttributes::VERTEX_COLORS
            | VertexAttributes::SKINNED
            | VertexAttributes::FULL_PRECISION;
        let d = desc(flags);
        assert_eq!(d.vertex_size(), 16 + 4 + 4 + 4 + 4 + 12);
        let mut v = Vec::new();
        for x in [1.0f32, 2.0, 3.0, 0.25] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&0x3c00u16.to_le_bytes());
        v.extend_from_slice(&0x0000u16.to_le_bytes());
        v.extend_from_slice(&[255, 0, 255, 255]); // normal (1,-1,1), bitangent y 1
        v.extend_from_slice(&[0, 0, 255, 0]); // tangent (-1,-1,1), bitangent z -1
        v.extend_from_slice(&[10, 20, 30, 40]);
        for w in [0x3c00u16, 0, 0, 0] {
            v.extend_from_slice(&w.to_le_bytes());
        }
        v.extend_from_slice(&[7, 0, 0, 0]);
        let vb = decode(d, &v, 1, false).unwrap();
        assert_eq!(vb.positions, vec![[1.0, 2.0, 3.0]]);
        assert_eq!(vb.uvs, vec![[1.0, 0.0]]);
        assert_eq!(vb.normals, vec![[1.0, -1.0, 1.0]]);
        assert_eq!(vb.tangents, vec![[-1.0, -1.0, 1.0]]);
        assert_eq!(vb.bitangents, vec![[0.25, 1.0, -1.0]]);
        assert_eq!(vb.colors, vec![[10, 20, 30, 40]]);
        assert_eq!(vb.bone_weights, vec![[1.0, 0.0, 0.0, 0.0]]);
        assert_eq!(vb.bone_indices, vec![[7, 0, 0, 0]]);
    }

    #[test]
    fn rejects_offsets_outside_stride() {
        // UVs flagged at offset 16 but stride only 8 bytes.
        let d = VertexDesc(
            2 | (4 << 8) | (u64::from(VertexAttributes::VERTEX | VertexAttributes::UVS) << 44),
        );
        assert!(decode(d, &[0; 64], 2, false).is_err());
    }

    #[test]
    fn rejects_short_data() {
        let d = desc(VertexAttributes::VERTEX | VertexAttributes::FULL_PRECISION);
        assert!(decode(d, &[0; 20], 2, false).is_err());
    }
}
