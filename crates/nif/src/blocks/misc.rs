//! Multi-bound volumes and cameras.

use super::Ctx;
use super::object::AvObject;
use crate::error::Result;
use crate::math::{Matrix33, Vec3};
use crate::reader::{Reader, Ref};

/// `BSMultiBound`: points at the bounding volume of a `BSMultiBoundNode`.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiBound {
    pub data: Ref,
}

/// `BSMultiBoundAABB` / `BSMultiBoundOBB`.
#[derive(Debug, Clone, PartialEq)]
pub enum MultiBoundData {
    Aabb {
        position: Vec3,
        extent: Vec3,
    },
    Obb {
        center: Vec3,
        size: Vec3,
        rotation: Matrix33,
    },
}

/// `NiCamera`.
#[derive(Debug, Clone, PartialEq)]
pub struct NiCamera {
    pub av: AvObject,
    pub camera_flags: u16,
    pub frustum_left: f32,
    pub frustum_right: f32,
    pub frustum_top: f32,
    pub frustum_bottom: f32,
    pub frustum_near: f32,
    pub frustum_far: f32,
    pub orthographic: bool,
    pub viewport_left: f32,
    pub viewport_right: f32,
    pub viewport_top: f32,
    pub viewport_bottom: f32,
    pub lod_adjust: f32,
    pub scene: Ref,
    pub num_screen_polygons: u32,
    pub num_screen_textures: u32,
}

pub(crate) fn parse_multi_bound(r: &mut Reader) -> Result<MultiBound> {
    Ok(MultiBound {
        data: r.block_ref("multi bound data")?,
    })
}

pub(crate) fn parse_multi_bound_data(t: &str, r: &mut Reader) -> Result<MultiBoundData> {
    Ok(if t == "BSMultiBoundAABB" {
        MultiBoundData::Aabb {
            position: r.vec3("position")?,
            extent: r.vec3("extent")?,
        }
    } else {
        MultiBoundData::Obb {
            center: r.vec3("center")?,
            size: r.vec3("size")?,
            rotation: r.matrix33("rotation")?,
        }
    })
}

pub(crate) fn parse_camera(r: &mut Reader, ctx: &Ctx) -> Result<NiCamera> {
    Ok(NiCamera {
        av: AvObject::parse(r, ctx)?,
        camera_flags: r.u16("camera flags")?,
        frustum_left: r.f32("frustum left")?,
        frustum_right: r.f32("frustum right")?,
        frustum_top: r.f32("frustum top")?,
        frustum_bottom: r.f32("frustum bottom")?,
        frustum_near: r.f32("frustum near")?,
        frustum_far: r.f32("frustum far")?,
        orthographic: r.bool("orthographic")?,
        viewport_left: r.f32("viewport left")?,
        viewport_right: r.f32("viewport right")?,
        viewport_top: r.f32("viewport top")?,
        viewport_bottom: r.f32("viewport bottom")?,
        lod_adjust: r.f32("lod adjust")?,
        scene: r.block_ref("scene")?,
        num_screen_polygons: r.u32("num screen polygons")?,
        num_screen_textures: r.u32("num screen textures")?,
    })
}
