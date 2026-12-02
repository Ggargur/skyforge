//! Test-only NIF writer used to build synthetic fixtures.

#![allow(dead_code)]

use crate::math::{Matrix33, Vec3};

/// Little-endian byte sink.
#[derive(Default, Clone)]
pub(crate) struct W(pub Vec<u8>);

impl W {
    pub fn new() -> Self {
        W(Vec::new())
    }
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
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32s(&mut self, v: &[f32]) -> &mut Self {
        for &f in v {
            self.f32(f);
        }
        self
    }
    pub fn vec3(&mut self, v: Vec3) -> &mut Self {
        self.f32s(&v)
    }
    pub fn mat33(&mut self, m: Matrix33) -> &mut Self {
        for row in m {
            self.vec3(row);
        }
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    pub fn sized_string(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32);
        self.bytes(s.as_bytes())
    }
    pub fn export_string(&mut self, s: &str) -> &mut Self {
        self.u8(s.len() as u8 + 1);
        self.bytes(s.as_bytes());
        self.u8(0)
    }
    /// A ref list: count then refs.
    pub fn refs(&mut self, r: &[i32]) -> &mut Self {
        self.u32(r.len() as u32);
        for &x in r {
            self.i32(x);
        }
        self
    }
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0)
    }

    /// NiObjectNET: name, extra data list, controller.
    pub fn object_net(&mut self, name: i32, extra: &[i32]) -> &mut Self {
        self.i32(name).refs(extra).i32(-1)
    }

    /// NiAVObject (SSE): NiObjectNET + flags, transform, collision.
    pub fn av_object(
        &mut self,
        name: i32,
        extra: &[i32],
        translation: Vec3,
        scale: f32,
    ) -> &mut Self {
        self.object_net(name, extra)
            .u32(14)
            .vec3(translation)
            .mat33(crate::math::IDENTITY33)
            .f32(scale)
            .i32(-1)
    }

    /// A full NiNode body.
    pub fn node(&mut self, name: i32, children: &[i32]) -> &mut Self {
        self.av_object(name, &[], [0.0; 3], 1.0)
            .refs(children)
            .refs(&[])
    }
}

/// Builds a complete NIF file from typed blocks.
pub(crate) struct NifBuilder {
    pub bs_version: u32,
    pub strings: Vec<String>,
    pub blocks: Vec<(String, Vec<u8>)>,
    pub roots: Vec<i32>,
}

impl NifBuilder {
    pub fn new() -> Self {
        NifBuilder {
            bs_version: 100,
            strings: Vec::new(),
            blocks: Vec::new(),
            roots: vec![0],
        }
    }

    /// Interns a string, returning its index.
    pub fn string(&mut self, s: &str) -> i32 {
        if let Some(i) = self.strings.iter().position(|x| x == s) {
            return i as i32;
        }
        self.strings.push(s.to_owned());
        (self.strings.len() - 1) as i32
    }

    pub fn block(&mut self, type_name: &str, data: Vec<u8>) -> i32 {
        self.blocks.push((type_name.to_owned(), data));
        (self.blocks.len() - 1) as i32
    }

    pub fn build(&self) -> Vec<u8> {
        let mut types: Vec<&str> = Vec::new();
        let mut index = Vec::new();
        for (t, _) in &self.blocks {
            let i = types.iter().position(|x| x == t).unwrap_or_else(|| {
                types.push(t);
                types.len() - 1
            });
            index.push(i as u16);
        }
        let mut w = W::new();
        w.bytes(b"Gamebryo File Format, Version 20.2.0.7\n");
        w.u32(0x1402_0007)
            .u8(1)
            .u32(12)
            .u32(self.blocks.len() as u32);
        w.u32(self.bs_version)
            .export_string("tester")
            .export_string("proc")
            .export_string("export");
        w.u16(types.len() as u16);
        for t in &types {
            w.sized_string(t);
        }
        for i in &index {
            w.u16(*i);
        }
        for (_, b) in &self.blocks {
            w.u32(b.len() as u32);
        }
        w.u32(self.strings.len() as u32);
        w.u32(self.strings.iter().map(String::len).max().unwrap_or(0) as u32);
        for s in &self.strings {
            w.sized_string(s);
        }
        w.u32(0); // groups
        for (_, b) in &self.blocks {
            w.bytes(b);
        }
        w.u32(self.roots.len() as u32);
        for r in &self.roots {
            w.i32(*r);
        }
        w.take()
    }
}
