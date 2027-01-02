//! Tree LOD: the billboards drawn for trees beyond the loaded cells, as
//! documented by the community LOD tools (xLODGen, DynDOLOD) and checked
//! against the vanilla files.
//!
//! # Files
//!
//! * `meshes/terrain/<world>/trees/<world>.lst`: the tree types. An `i32`
//!   count, then 32 bytes per type: type index (`i32`), billboard width
//!   and height in game units at scale 1 (`f32` each), the type's
//!   rectangle in the atlas (`u` and `v` min, then `u` and `v` max, `f32`
//!   each, `v` down: the min is the tree top) and an unused `i32`.
//! * `meshes/terrain/<world>/trees/<world>.4.<x>.<y>.btt`: the trees of
//!   one level-4 block (vanilla writes no other level). An `i32` count of
//!   groups, then per group a type index and an instance count (`i32`
//!   each) and 32 bytes per instance: world position (3 `f32`), rotation
//!   about z in radians, scale (`f32` each), the reference's form ID
//!   (`u32`) and 8 unused bytes.
//! * `textures/terrain/<world>/trees/<world>treelod.dds`: the atlas.
//!
//! Each tree is a quad standing on its position, `width × scale` wide and
//! `height × scale` tall, turned about z to face the camera (the original
//! draws them so; the stored rotation is the reference's and does not
//! matter for a camera-facing quad).

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::lod::LodBlock;
use crate::mesh::Aabb;
use crate::{RenderError, Result};

/// One tree type of a `.lst` file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeLodType {
    pub index: i32,
    /// Billboard size at scale 1 (game units).
    pub width: f32,
    pub height: f32,
    /// Atlas rectangle, `v` down (`uv_min.y` is the top of the tree).
    pub uv_min: Vec2,
    pub uv_max: Vec2,
}

/// One tree of a `.btt` file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeLodRef {
    /// Index of its [`TreeLodType`].
    pub kind: i32,
    /// World position of the tree's base.
    pub position: Vec3,
    /// Rotation about z (radians).
    pub rotation: f32,
    pub scale: f32,
    /// The placed reference's form ID (load-order index in the top byte).
    pub form_id: u32,
}

/// One billboard on the GPU, mirrored by `TreeIn` in `lod.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TreeInstance {
    /// World position of the base.
    pub position: [f32; 3],
    /// Width and height in game units (scale applied).
    pub size: [f32; 2],
    /// Atlas rectangle: `u` min, `v` min (top), `u` max, `v` max (bottom),
    /// as 16-bit unorm.
    pub uv: [u16; 4],
}

impl TreeInstance {
    pub const STRIDE: u64 = size_of::<TreeInstance>() as u64;
}

/// VFS path of a worldspace's tree type list.
pub fn tree_list_path(world: &str) -> String {
    let w = world.to_lowercase();
    format!("meshes/terrain/{w}/trees/{w}.lst")
}

/// VFS path of a worldspace's tree LOD atlas.
pub fn tree_atlas_path(world: &str) -> String {
    let w = world.to_lowercase();
    format!("textures/terrain/{w}/trees/{w}treelod.dds")
}

impl LodBlock {
    /// `meshes/terrain/<world>/trees/<world>.<level>.<x>.<y>.btt`.
    pub fn trees_path(&self, world: &str) -> String {
        let w = world.to_lowercase();
        format!(
            "meshes/terrain/{w}/trees/{w}.{}.{}.{}.btt",
            self.level, self.x, self.y
        )
    }
}

fn bad(msg: impl Into<String>) -> RenderError {
    RenderError::TreeLod(msg.into())
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| bad(format!("truncated at byte {}", self.at)))?;
        self.at += n;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.bytes(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn left(&self) -> usize {
        self.b.len().saturating_sub(self.at)
    }
    /// A count of `size`-byte records that must fit in what is left.
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = self.i32()?;
        let n = usize::try_from(n).map_err(|_| bad(format!("negative count {n}")))?;
        if n.saturating_mul(size) > self.left() {
            return Err(bad(format!("count {n} past the end")));
        }
        Ok(n)
    }
}

/// Parses a `.lst` file.
pub fn parse_tree_list(b: &[u8]) -> Result<Vec<TreeLodType>> {
    let mut r = Reader { b, at: 0 };
    let n = r.count(32)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let index = r.i32()?;
        let width = r.f32()?;
        let height = r.f32()?;
        let uv_min = Vec2::new(r.f32()?, r.f32()?);
        let uv_max = Vec2::new(r.f32()?, r.f32()?);
        r.u32()?;
        out.push(TreeLodType {
            index,
            width,
            height,
            uv_min,
            uv_max,
        });
    }
    Ok(out)
}

/// Parses a `.btt` file.
pub fn parse_tree_block(b: &[u8]) -> Result<Vec<TreeLodRef>> {
    let mut r = Reader { b, at: 0 };
    let groups = r.count(8)?;
    let mut out = Vec::new();
    for _ in 0..groups {
        let kind = r.i32()?;
        let n = r.count(32)?;
        out.reserve(n);
        for _ in 0..n {
            let position = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
            let rotation = r.f32()?;
            let scale = r.f32()?;
            let form_id = r.u32()?;
            r.bytes(8)?;
            out.push(TreeLodRef {
                kind,
                position,
                rotation,
                scale,
                form_id,
            });
        }
    }
    Ok(out)
}

/// The tree types of a worldspace, by index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeTypes {
    types: Vec<Option<TreeLodType>>,
}

/// Largest type index kept (vanilla Tamriel has 34 types; generated LOD
/// has a few hundred at most).
const MAX_TYPES: usize = 1 << 16;

impl TreeTypes {
    pub fn new(list: &[TreeLodType]) -> TreeTypes {
        let mut types: Vec<Option<TreeLodType>> = Vec::new();
        for t in list {
            let Ok(i) = usize::try_from(t.index) else {
                continue;
            };
            if i >= MAX_TYPES {
                continue;
            }
            if types.len() <= i {
                types.resize(i + 1, None);
            }
            types[i] = Some(*t);
        }
        TreeTypes { types }
    }

    pub fn get(&self, index: i32) -> Option<&TreeLodType> {
        self.types.get(usize::try_from(index).ok()?)?.as_ref()
    }

    pub fn len(&self) -> usize {
        self.types.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The billboards of one block.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeBillboards {
    /// The atlas texture.
    pub atlas: String,
    pub instances: Vec<TreeInstance>,
    /// Box around every billboard.
    pub bounds: Aabb,
}

impl TreeBillboards {
    /// Billboards of `refs` with the types they name; trees of an unknown
    /// type or with a size or scale that is not positive and finite are
    /// left out. `None` when none is left.
    pub fn build(refs: &[TreeLodRef], types: &TreeTypes, atlas: &str) -> Option<TreeBillboards> {
        let unorm = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
        let mut instances = Vec::with_capacity(refs.len());
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for r in refs {
            let Some(t) = types.get(r.kind) else { continue };
            let size = Vec2::new(t.width, t.height) * r.scale;
            if !(size.min_element() > 0.0 && size.is_finite() && r.position.is_finite()) {
                continue;
            }
            let half = size.x * 0.5;
            min = min.min(r.position - Vec3::new(half, half, 0.0));
            max = max.max(r.position + Vec3::new(half, half, size.y));
            instances.push(TreeInstance {
                position: r.position.into(),
                size: size.into(),
                uv: [
                    unorm(t.uv_min.x),
                    unorm(t.uv_min.y),
                    unorm(t.uv_max.x),
                    unorm(t.uv_max.y),
                ],
            });
        }
        if instances.is_empty() {
            return None;
        }
        Some(TreeBillboards {
            atlas: atlas.to_owned(),
            instances,
            bounds: Aabb { min, max },
        })
    }

    /// Instance bytes on the GPU.
    pub fn gpu_bytes(&self) -> u64 {
        self.instances.len() as u64 * TreeInstance::STRIDE
    }
}

#[cfg(test)]
#[path = "lod_trees_tests.rs"]
mod tests;
