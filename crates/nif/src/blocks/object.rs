//! `NiObjectNET` and `NiAVObject`, the common prefixes of most blocks.

use super::Ctx;
use crate::error::Result;
use crate::math::Transform;
use crate::reader::{Reader, Ref};

/// `NiObjectNET`: name, extra data and controller.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ObjectNet {
    pub name: Option<String>,
    pub extra_data: Vec<Ref>,
    pub controller: Ref,
}

impl ObjectNet {
    pub(crate) fn parse(r: &mut Reader, ctx: &Ctx) -> Result<ObjectNet> {
        Ok(ObjectNet {
            name: ctx.string(r, "name")?,
            extra_data: r.ref_list("extra data")?,
            controller: r.block_ref("controller")?,
        })
    }
}

/// `NiAVObject`: a positioned scene-graph object.
#[derive(Debug, Clone, PartialEq)]
pub struct AvObject {
    pub net: ObjectNet,
    pub flags: u32,
    /// Transform relative to the parent node.
    pub transform: Transform,
    /// Property list (only present in pre-Skyrim streams, empty for SSE).
    pub properties: Vec<Ref>,
    pub collision: Ref,
}

impl AvObject {
    pub(crate) fn parse(r: &mut Reader, ctx: &Ctx) -> Result<AvObject> {
        let net = ObjectNet::parse(r, ctx)?;
        let flags = if ctx.bs_version > 26 {
            r.u32("flags")?
        } else {
            u32::from(r.u16("flags")?)
        };
        let translation = r.vec3("translation")?;
        let rotation = r.matrix33("rotation")?;
        let scale = r.f32("scale")?;
        let properties = if ctx.bs_version <= 34 {
            r.ref_list("properties")?
        } else {
            Vec::new()
        };
        let collision = r.block_ref("collision object")?;
        Ok(AvObject {
            net,
            flags,
            transform: Transform {
                translation,
                rotation,
                scale,
            },
            properties,
            collision,
        })
    }

    /// The object's name.
    pub fn name(&self) -> Option<&str> {
        self.net.name.as_deref()
    }
}
