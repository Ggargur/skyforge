//! The `NiExtraData` family.

use super::Ctx;
use crate::error::Result;
use crate::math::Vec3;
use crate::reader::Reader;

/// One furniture entry point (`FurniturePosition`, Skyrim layout).
#[derive(Debug, Clone, PartialEq)]
pub struct FurniturePosition {
    pub offset: Vec3,
    pub heading: f32,
    pub animation_type: u16,
    pub entry_properties: u16,
}

/// Payload of an extra-data block, by subclass.
#[derive(Debug, Clone, PartialEq)]
pub enum ExtraValue {
    /// `NiStringExtraData`.
    String(Option<String>),
    /// `NiStringsExtraData`.
    Strings(Vec<String>),
    /// `NiIntegerExtraData`.
    Integer(u32),
    /// `NiIntegersExtraData`.
    Integers(Vec<u32>),
    /// `BSXFlags` (an `NiIntegerExtraData` subclass).
    BSXFlags(u32),
    /// `NiBooleanExtraData`.
    Boolean(bool),
    /// `NiFloatExtraData`.
    Float(f32),
    /// `NiBinaryExtraData`.
    Binary(Vec<u8>),
    /// `BSBehaviorGraphExtraData`.
    BehaviorGraph {
        file: Option<String>,
        controls_base_skeleton: bool,
    },
    /// `BSBound`.
    Bound { center: Vec3, dimensions: Vec3 },
    /// `BSInvMarker`.
    InvMarker { rotation: [u16; 3], zoom: f32 },
    /// `BSFurnitureMarker` / `BSFurnitureMarkerNode`.
    Furniture(Vec<FurniturePosition>),
}

/// An extra-data block attached to an object by name.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraData {
    pub name: Option<String>,
    pub value: ExtraValue,
}

const TYPES: &[&str] = &[
    "NiStringExtraData",
    "NiStringsExtraData",
    "NiIntegerExtraData",
    "NiIntegersExtraData",
    "BSXFlags",
    "NiBooleanExtraData",
    "NiFloatExtraData",
    "NiBinaryExtraData",
    "BSBehaviorGraphExtraData",
    "BSBound",
    "BSInvMarker",
    "BSFurnitureMarker",
    "BSFurnitureMarkerNode",
];

pub(crate) fn is_extra(t: &str) -> bool {
    TYPES.contains(&t)
}

pub(crate) fn parse(t: &str, r: &mut Reader, ctx: &Ctx) -> Result<ExtraData> {
    let name = ctx.string(r, "extra data name")?;
    let value = match t {
        "NiStringExtraData" => ExtraValue::String(ctx.string(r, "string data")?),
        "NiStringsExtraData" => {
            let n = r.u32("num strings")?;
            let n = r.count(n, 4, "strings")?;
            ExtraValue::Strings(
                (0..n)
                    .map(|_| r.sized_string("string"))
                    .collect::<Result<_>>()?,
            )
        }
        "NiIntegerExtraData" => ExtraValue::Integer(r.u32("integer data")?),
        "NiIntegersExtraData" => {
            let n = r.u32("num integers")?;
            let n = r.count(n, 4, "integers")?;
            ExtraValue::Integers((0..n).map(|_| r.u32("integer")).collect::<Result<_>>()?)
        }
        "BSXFlags" => ExtraValue::BSXFlags(r.u32("bsx flags")?),
        "NiBooleanExtraData" => ExtraValue::Boolean(r.bool("boolean data")?),
        "NiFloatExtraData" => ExtraValue::Float(r.f32("float data")?),
        "NiBinaryExtraData" => {
            let n = r.u32("binary size")? as usize;
            ExtraValue::Binary(r.bytes(n, "binary data")?.to_vec())
        }
        "BSBehaviorGraphExtraData" => ExtraValue::BehaviorGraph {
            file: ctx.string(r, "behaviour graph file")?,
            controls_base_skeleton: r.bool("controls base skeleton")?,
        },
        "BSBound" => ExtraValue::Bound {
            center: r.vec3("bound center")?,
            dimensions: r.vec3("bound dimensions")?,
        },
        "BSInvMarker" => ExtraValue::InvMarker {
            rotation: [
                r.u16("rotation x")?,
                r.u16("rotation y")?,
                r.u16("rotation z")?,
            ],
            zoom: r.f32("zoom")?,
        },
        _ => {
            // BSFurnitureMarker / BSFurnitureMarkerNode
            let n = r.u32("num positions")?;
            let n = r.count(n, 20, "furniture positions")?;
            let positions = (0..n)
                .map(|_| {
                    Ok(FurniturePosition {
                        offset: r.vec3("offset")?,
                        heading: r.f32("heading")?,
                        animation_type: r.u16("animation type")?,
                        entry_properties: r.u16("entry properties")?,
                    })
                })
                .collect::<Result<_>>()?;
            ExtraValue::Furniture(positions)
        }
    };
    Ok(ExtraData { name, value })
}
