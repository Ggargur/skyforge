//! `NiNode` and its subclasses.

use super::Ctx;
use super::object::AvObject;
use crate::error::Result;
use crate::reader::{Reader, Ref};

/// Which `NiNode` subclass a node is, with its subclass-specific fields.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    NiNode,
    BSFadeNode,
    BSLeafAnimNode,
    RootCollisionNode,
    BSMultiBoundNode {
        multi_bound: Ref,
        culling_mode: u32,
    },
    BSOrderedNode {
        alpha_sort_bound: [f32; 4],
        is_static_bound: bool,
    },
    NiBillboardNode {
        mode: u16,
    },
    NiSwitchNode {
        flags: u16,
        index: u32,
    },
    NiLODNode {
        flags: u16,
        index: u32,
        lod_level_data: Ref,
    },
    BSTreeNode {
        bones1: Vec<Ref>,
        bones2: Vec<Ref>,
    },
    BSValueNode {
        value: i32,
        flags: u8,
    },
    /// `BSRangeNode` and its subclasses `BSDamageStage`, `BSBlastNode`, `BSDebrisNode`.
    BSRangeNode {
        subclass: &'static str,
        min: u8,
        max: u8,
        current: u8,
    },
}

/// A scene-graph node.
#[derive(Debug, Clone, PartialEq)]
pub struct NiNode {
    pub kind: NodeKind,
    pub av: AvObject,
    pub children: Vec<Ref>,
    pub effects: Vec<Ref>,
}

impl NiNode {
    /// The node's name.
    pub fn name(&self) -> Option<&str> {
        self.av.name()
    }
}

/// Recognised node type names; `None` if `t` is not a node type.
pub(crate) fn kind_for(t: &str) -> Option<&'static str> {
    const NAMES: &[&str] = &[
        "NiNode",
        "BSFadeNode",
        "BSLeafAnimNode",
        "RootCollisionNode",
        "BSMultiBoundNode",
        "BSOrderedNode",
        "NiBillboardNode",
        "NiSwitchNode",
        "NiLODNode",
        "BSTreeNode",
        "BSValueNode",
        "BSRangeNode",
        "BSDamageStage",
        "BSBlastNode",
        "BSDebrisNode",
    ];
    NAMES.iter().copied().find(|n| *n == t)
}

pub(crate) fn parse(kind: &'static str, r: &mut Reader, ctx: &Ctx) -> Result<NiNode> {
    let av = AvObject::parse(r, ctx)?;
    let children = r.ref_list("children")?;
    let effects = if ctx.bs_version < 130 {
        r.ref_list("effects")?
    } else {
        Vec::new()
    };
    let kind = match kind {
        "BSFadeNode" => NodeKind::BSFadeNode,
        "BSLeafAnimNode" => NodeKind::BSLeafAnimNode,
        "RootCollisionNode" => NodeKind::RootCollisionNode,
        "BSMultiBoundNode" => NodeKind::BSMultiBoundNode {
            multi_bound: r.block_ref("multi bound")?,
            culling_mode: if ctx.bs_version >= 83 {
                r.u32("culling mode")?
            } else {
                0
            },
        },
        "BSOrderedNode" => NodeKind::BSOrderedNode {
            alpha_sort_bound: r.vec4("alpha sort bound")?,
            is_static_bound: r.bool("static bound")?,
        },
        "NiBillboardNode" => NodeKind::NiBillboardNode {
            mode: r.u16("billboard mode")?,
        },
        "NiSwitchNode" => NodeKind::NiSwitchNode {
            flags: r.u16("switch flags")?,
            index: r.u32("switch index")?,
        },
        "NiLODNode" => NodeKind::NiLODNode {
            flags: r.u16("switch flags")?,
            index: r.u32("switch index")?,
            lod_level_data: r.block_ref("lod level data")?,
        },
        "BSTreeNode" => NodeKind::BSTreeNode {
            bones1: r.ref_list("bones 1")?,
            bones2: r.ref_list("bones 2")?,
        },
        "BSValueNode" => NodeKind::BSValueNode {
            value: r.i32("value")?,
            flags: r.u8("value flags")?,
        },
        "BSRangeNode" | "BSDamageStage" | "BSBlastNode" | "BSDebrisNode" => NodeKind::BSRangeNode {
            subclass: kind,
            min: r.u8("range min")?,
            max: r.u8("range max")?,
            current: r.u8("range current")?,
        },
        _ => NodeKind::NiNode,
    };
    Ok(NiNode {
        kind,
        av,
        children,
        effects,
    })
}
