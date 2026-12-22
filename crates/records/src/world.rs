//! Typed views for cells and placed references.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// CELL `XCLL` (40, 64 or 92 bytes). Colours are RGBA bytes as
/// stored. Fields past the documented ones stay in `tail`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellLighting<'a> {
    pub ambient: u32,
    pub directional: u32,
    pub fog_near_color: u32,
    pub fog_near: f32,
    pub fog_far: f32,
    pub directional_rot_xy: i32,
    pub directional_rot_z: i32,
    pub directional_fade: f32,
    pub fog_clip_distance: f32,
    pub fog_power: f32,
    /// Directional ambient cube (+X, -X, +Y, -Y, +Z, -Z); SSE only.
    pub ambient_cube: Option<[u32; 6]>,
    /// Fields of the 92-byte variant past the ambient cube.
    pub extra: Option<CellLightingExtra>,
    /// Bytes after the ambient cube (specular, fresnel, far fog, fade, ...).
    pub tail: &'a [u8],
}

/// `XCLL` bytes 64..92 (UESP, Skyrim SE): specular colour, fresnel power,
/// far fog colour, fog max, light fade begin and end, inherit flags.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellLightingExtra {
    pub specular: u32,
    pub fresnel_power: f32,
    pub fog_far_color: u32,
    /// Maximum fog opacity (0..1).
    pub fog_max: f32,
    pub light_fade_begin: f32,
    pub light_fade_end: f32,
    pub inherits: u32,
}

/// CELL `XCLC` (12 bytes; 8 in old files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellGrid {
    pub x: i32,
    pub y: i32,
    /// Absent in 8-byte files. Only the low byte means anything: see
    /// [`CellGrid::hidden_quadrants`].
    pub flags: Option<u32>,
}

impl CellGrid {
    /// The `LAND` quadrants this cell hides (xEdit's `Force Hide Land`
    /// flags `Quad 1`..`Quad 4`: bit n hides quadrant n, in `LAND` order
    /// 0 south-west, 1 south-east, 2 north-west, 3 north-east). The flags
    /// are one byte followed by three unused ones, which vanilla files
    /// fill with garbage (`0x0024be0c` hides the two northern quadrants).
    pub fn hidden_quadrants(&self) -> [bool; 4] {
        let f = self.flags.unwrap_or(0) & 0xff;
        std::array::from_fn(|q| f & (1 << q) != 0)
    }
}

/// `CELL` `DATA` flags (UESP).
pub const CELL_INTERIOR: u16 = 0x0001;
/// The cell has water (interiors: at `XCLW`; exteriors: the cell's `XCLW`
/// or else the worldspace default height).
pub const CELL_HAS_WATER: u16 = 0x0002;
pub const CELL_NO_LOD_WATER: u16 = 0x0008;
/// Anyone may be in the cell: being there is no trespass.
pub const CELL_PUBLIC_AREA: u16 = 0x0020;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// DATA flags; the field is 1 or 2 bytes on disk (see the raw subrecord).
    pub flags: Option<u16>,
    pub lighting: Option<CellLighting<'a>>,
    pub grid: Option<CellGrid>,
    /// `XCLW`: water height (a huge value such as `f32::MAX` means none).
    pub water_height: Option<f32>,
    /// `XCWT`: water type (`WATR`).
    pub water_type: Option<FormRef>,
    /// `XCLR`: the regions an exterior cell is in.
    pub regions: Vec<FormRef>,
    /// `XCAS`: acoustic space (`ASPC`).
    pub acoustic_space: Option<FormRef>,
    /// `XCMO`: music type (`MUSC`).
    pub music: Option<FormRef>,
    /// `XOWN`: who owns the cell (an `NPC_` or a `FACT`).
    pub owner: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Cell<'a> {
    const SIGNATURE: [u8; 4] = *b"CELL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Cell, b"CELL", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DATA" => {
                    check_size(d, &[1, 2])?;
                    v.flags = Some(parse(d, |c| {
                        Ok(if d.len() == 1 {
                            u16::from(c.u8()?)
                        } else {
                            c.u16()?
                        })
                    })?);
                }
                b"XCLC" => {
                    check_size(d, &[8, 12])?;
                    v.grid = Some(parse(d, |c| {
                        let (x, y) = (c.i32()?, c.i32()?);
                        let flags = if c.remaining() > 0 {
                            Some(c.u32()?)
                        } else {
                            None
                        };
                        Ok(CellGrid { x, y, flags })
                    })?);
                }
                b"XCLW" => v.water_height = Some(parse(d, |c| c.f32())?),
                b"XOWN" => v.owner = Some(parse(d, |c| c.form())?),
                b"XCWT" => v.water_type = Some(parse(d, |c| c.form())?),
                b"XCLR" => v.regions = decode_form_array(d)?,
                b"XCAS" => v.acoustic_space = Some(parse(d, |c| c.form())?),
                b"XCMO" => v.music = Some(parse(d, |c| c.form())?),
                b"XCLL" => {
                    check_size(d, &[40, 64, 92])?;
                    let mut c = Cursor::new(d);
                    let mut l = CellLighting {
                        ambient: c.u32()?,
                        directional: c.u32()?,
                        fog_near_color: c.u32()?,
                        fog_near: c.f32()?,
                        fog_far: c.f32()?,
                        directional_rot_xy: c.i32()?,
                        directional_rot_z: c.i32()?,
                        directional_fade: c.f32()?,
                        fog_clip_distance: c.f32()?,
                        fog_power: c.f32()?,
                        ..Default::default()
                    };
                    if c.remaining() > 0 {
                        let mut cube = [0u32; 6];
                        for x in &mut cube {
                            *x = c.u32()?;
                        }
                        l.ambient_cube = Some(cube);
                    }
                    if c.remaining() >= 28 {
                        let rest = c.bytes(28)?;
                        let mut e = Cursor::new(rest);
                        l.extra = Some(CellLightingExtra {
                            specular: e.u32()?,
                            fresnel_power: e.f32()?,
                            fog_far_color: e.u32()?,
                            fog_max: e.f32()?,
                            light_fade_begin: e.f32()?,
                            light_fade_end: e.f32()?,
                            inherits: e.u32()?,
                        });
                        l.tail = rest;
                    } else {
                        l.tail = c.bytes(c.remaining())?;
                    }
                    v.lighting = Some(l);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

impl Placement {
    /// Orientation matrix for a renderer; see [`rotation_matrix`].
    pub fn rotation_matrix(&self) -> [[f32; 3]; 3] {
        rotation_matrix(self.rotation)
    }
}

/// Row-major 3x3 matrix (apply as `R * p`, column vectors) for stored
/// Skyrim Euler angles, in a right-handed Z-up frame.
///
/// The stored angles are **clockwise-positive** when looking down the
/// rotation axis (a compass heading for Z: +Y is north, Z = pi/2 faces
/// +X). The matrix is `R = Rx(-x) * Ry(-y) * Rz(-z)` with the usual
/// counter-clockwise-positive elementary rotations: Z (the heading) is
/// applied first, then Y, then X, about the fixed world axes. It is the
/// transpose of the counter-clockwise `Rz(z) * Ry(y) * Rx(x)`.
///
/// Verified on vanilla data. Z: for 1196 door teleports the player's
/// spawn offset from the destination door lies along `(sin z, cos z)` in
/// 94% of cases, against 26% for the opposite sign. X and Y (issues #148,
/// #161): ground pieces (roads, tundra land, rocks) are authored to sit on
/// the landscape, and of the 488 around Whiterun tilted by more than 20
/// degrees about both X and Y, this order puts their vertices nearest the
/// land heights for 172, against 81 for the next best of the six orders
/// (`Ry * Rx * Rz`) and 56 for `Rz * Ry * Rx`, which lifted whole slabs of
/// tundra hundreds of units off the ground. The `placement_real` test of
/// `sky-game` keeps the check.
pub fn rotation_matrix(rot: [f32; 3]) -> [[f32; 3]; 3] {
    let (sa, ca) = (-rot[0]).sin_cos();
    let (sb, cb) = (-rot[1]).sin_cos();
    let (sc, cc) = (-rot[2]).sin_cos();
    [
        [cb * cc, -cb * sc, sb],
        [sa * sb * cc + ca * sc, ca * cc - sa * sb * sc, -sa * cb],
        [sa * sc - ca * sb * cc, sa * cc + ca * sb * sc, ca * cb],
    ]
}

/// XESP (8 bytes: parent, flags, 3 padding bytes kept in raw).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnableParent {
    pub parent: FormRef,
    pub flags: u8,
}

/// `XTEL` flag: no alarm (UESP).
pub const XTEL_NO_ALARM: u32 = 0x0000_0001;

/// `XTEL` door teleport (UESP, xEdit): the linked door (`REFR`), the
/// position and rotation (radians) the activator arrives at, flags, and in
/// SSE's 36-byte form a trailing form id (its use is not documented
/// publicly; it is kept, not interpreted). 32 or 36 bytes; the raw
/// subrecord is kept, so it round-trips exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorTeleport {
    pub destination: FormRef,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub flags: u32,
    /// Trailing reference present in 36-byte SSE records.
    pub extra: Option<FormRef>,
}

/// `XLOC` flag: the lock's level rises with the player's ([`LockData`]).
pub const LOCK_LEVELED: u8 = 0x04;

/// `XLOC` lock data (20 bytes in SSE, 12 in older files): level, 3 unused
/// bytes, key (`KEYM`), flags (UESP, xEdit). Level 255 means "requires
/// key"; flag `0x04` is "leveled lock". The rest stays in the raw subrecord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockData {
    pub level: u8,
    pub key: FormRef,
    pub flags: u8,
}

/// The shape of a primitive reference (`XPRM` type, UESP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveKind {
    Box,
    Sphere,
    PortalBox,
    Other(u32),
}

/// `XPRM` (32 bytes, UESP): a volume the reference itself is, with no
/// model: half extents (game units; for a sphere, the radius is the
/// first), the editor colour, an unknown float and the type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primitive {
    pub half_extents: [f32; 3],
    pub color: [f32; 3],
    pub kind: PrimitiveKind,
}

/// `REFR` `FNAM` map marker flag: the marker is on the map (xEdit,
/// "Visible").
pub const MAP_MARKER_VISIBLE: u8 = 0x01;
/// `FNAM` map marker flag: the player may fast travel to it (xEdit,
/// "Can Travel To"): a discovered marker.
pub const MAP_MARKER_CAN_TRAVEL: u8 = 0x02;

/// The map marker of a `REFR` (`XMRK`, `FNAM`, `TNAM`, `XRDS`; xEdit's
/// definitions). Its name is the reference's `FULL`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapMarkerData {
    /// `FNAM` bits ([`MAP_MARKER_VISIBLE`], [`MAP_MARKER_CAN_TRAVEL`];
    /// 0x04 is "Show All" hidden).
    pub flags: u8,
    /// `TNAM` type (1 city, 2 town, ... 59; xEdit's list); 0 none.
    pub kind: u8,
    /// `XRDS`, game units, when finite and not negative.
    pub radius: Option<f32>,
}

/// The map marker `subrecords` of a `REFR` make, if it has `XMRK`. A
/// short `FNAM` or `TNAM` reads as 0.
pub fn map_marker(subrecords: &[Subrecord<'_>]) -> Option<MapMarkerData> {
    let mut marker = false;
    let mut m = MapMarkerData {
        flags: 0,
        kind: 0,
        radius: None,
    };
    for s in subrecords {
        match &s.signature.0 {
            b"XMRK" => marker = true,
            b"FNAM" => m.flags = s.data.first().copied().unwrap_or(0),
            b"TNAM" => m.kind = s.data.first().copied().unwrap_or(0),
            b"XRDS" => {
                m.radius = s
                    .data
                    .get(..4)
                    .and_then(|b| <[u8; 4]>::try_from(b).ok())
                    .map(f32::from_le_bytes)
                    .filter(|r| r.is_finite() && *r >= 0.0);
            }
            _ => {}
        }
    }
    marker.then_some(m)
}

/// A placed reference (REFR or ACHR). The two share this layout; ACHR-only
/// subrecords simply land in `unknown`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Placed<'a> {
    pub form_id: u32,
    pub edid: Option<Cow<'a, str>>,
    /// Base object (NAME).
    pub base: Option<FormRef>,
    pub placement: Option<Placement>,
    pub scale: Option<f32>,
    pub enable_parent: Option<EnableParent>,
    pub teleport: Option<DoorTeleport>,
    /// `XLOC`.
    pub lock: Option<LockData>,
    /// `XLCN`: the persistent location (`LCTN`).
    pub persistent_location: Option<FormRef>,
    /// `XLRL`: location reference (4 bytes; absent from vanilla data).
    pub location_reference: Option<FormRef>,
    /// `XLKR`: linked references as (keyword, reference); the keyword is
    /// absent in the 4-byte form.
    pub linked_refs: Vec<(Option<FormRef>, FormRef)>,
    /// `XLRT`: location ref types.
    pub location_ref_types: Vec<FormRef>,
    /// `XPRM`: the reference is a primitive volume (trigger boxes).
    pub primitive: Option<Primitive>,
    /// `XTRI`: the primitive's collision layer (as `COLL` `BNAM`).
    pub collision_layer: Option<u32>,
    /// `XOWN`: who owns the reference (an `NPC_` or a `FACT`).
    pub owner: Option<FormRef>,
    /// `XRNK`: the faction rank that may take it, with a faction owner.
    pub owner_rank: Option<i32>,
    /// `XCNT`: how many items the reference stands for (a pile of
    /// arrows).
    pub item_count: Option<i32>,
    /// `XEMI`: where the reference's external emittance comes from, a
    /// `LIGH` (its colour) or a `REGN` (its weather's Effect Lighting
    /// colour by time of day). CK wiki "Reference", Emittance.
    pub emittance: Option<FormRef>,
    /// `XRGD`: the pose a corpse placed dead lies in, one entry per
    /// ragdoll body (empty without one).
    pub ragdoll: Vec<RagdollBone>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

/// One body of a placed corpse's ragdoll pose (`XRGD`, 28 bytes).
///
/// The entries come in the order of the skeleton's ragdoll bodies (its
/// `bhkRigidBody` blocks), and [`RagdollBone::part`] is that body's
/// collision filter part (the low five bits of its filter's flags byte):
/// the human `skeleton.nif`'s bodies run 2, 8, 9, 10, 14, 15, 16, 2, 3,
/// 4, 0, 1, 11, 12, 13, 5, 6, 7, as do the 434 vanilla human corpses'
/// entries. The first entry is the root body: at the reference's
/// position, turned by `rotation` from the reference's frame. Each other
/// one is relative to its parent body (the body its constraint hangs
/// it from): `position` in the parent's frame, then turned by
/// `rotation` from it. The rotations are Euler angles in radians, as a
/// reference's (see `sky_world`'s rotation convention).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RagdollBone {
    pub part: u8,
    /// Three bytes the vanilla data leaves 0 or random.
    pub unknown: [u8; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

/// Size of one `XRGD` entry.
pub const RAGDOLL_BONE_SIZE: usize = 28;

/// Decodes an `XRGD`: whole entries only.
pub fn decode_ragdoll(d: &[u8]) -> std::result::Result<Vec<RagdollBone>, ErrorKind> {
    if !d.len().is_multiple_of(RAGDOLL_BONE_SIZE) {
        return Err(ErrorKind::BadSize {
            allowed: &[RAGDOLL_BONE_SIZE],
            actual: d.len(),
        });
    }
    parse(d, |c| {
        let mut out = Vec::with_capacity(d.len() / RAGDOLL_BONE_SIZE);
        while c.remaining() > 0 {
            out.push(RagdollBone {
                part: c.u8()?,
                unknown: [c.u8()?, c.u8()?, c.u8()?],
                position: c.f32x3()?,
                rotation: c.f32x3()?,
            });
        }
        Ok(out)
    })
}

fn decode_placed<'a>(body: &'a RecordBody<'_>, sig4: &[u8; 4]) -> Result<Placed<'a>> {
    let mut v = Placed {
        form_id: body.form_id,
        ..Default::default()
    };
    let (all, unknown) = walk(body, sig4, |sig, d| {
        match sig {
            b"EDID" => v.edid = Some(text(d)),
            b"NAME" => v.base = Some(parse(d, |c| c.form())?),
            b"XSCL" => v.scale = Some(parse(d, |c| c.f32())?),
            b"DATA" => {
                v.placement = Some(parse(d, |c| {
                    Ok(Placement {
                        position: c.f32x3()?,
                        rotation: c.f32x3()?,
                    })
                })?)
            }
            b"XESP" => {
                v.enable_parent = Some(parse(d, |c| {
                    let e = EnableParent {
                        parent: c.form()?,
                        flags: c.u8()?,
                    };
                    c.skip(3)?;
                    Ok(e)
                })?)
            }
            b"XLOC" => {
                check_size(d, &[12, 20])?;
                v.lock = Some(parse(d, |c| {
                    let level = c.u8()?;
                    c.skip(3)?;
                    let key = c.form()?;
                    let flags = c.u8()?;
                    c.skip(c.remaining())?;
                    Ok(LockData { level, key, flags })
                })?);
            }
            b"XLCN" => v.persistent_location = Some(parse(d, |c| c.form())?),
            b"XOWN" => {
                check_size(d, &[4, 12])?;
                v.owner = Some(parse(d, |c| {
                    let f = c.form()?;
                    c.skip(c.remaining())?;
                    Ok(f)
                })?);
            }
            b"XRNK" => v.owner_rank = Some(parse(d, |c| c.i32())?),
            b"XCNT" => v.item_count = Some(parse(d, |c| c.i32())?),
            b"XEMI" => v.emittance = Some(parse(d, |c| c.form())?),
            // A broken pose is dropped; the reference still places.
            b"XRGD" => v.ragdoll = decode_ragdoll(d).unwrap_or_default(),
            b"XLRL" => v.location_reference = Some(parse(d, |c| c.form())?),
            b"XLKR" => {
                check_size(d, &[4, 8])?;
                v.linked_refs.push(parse(d, |c| {
                    let first = c.form()?;
                    Ok(if c.remaining() == 4 {
                        (Some(first), c.form()?)
                    } else {
                        (None, first)
                    })
                })?);
            }
            b"XLRT" => v.location_ref_types = decode_form_array(d)?,
            b"XPRM" => {
                check_size(d, &[32])?;
                v.primitive = Some(parse(d, |c| {
                    let half_extents = c.f32x3()?;
                    let color = c.f32x3()?;
                    c.f32()?;
                    let kind = match c.u32()? {
                        1 => PrimitiveKind::Box,
                        2 => PrimitiveKind::Sphere,
                        3 => PrimitiveKind::PortalBox,
                        n => PrimitiveKind::Other(n),
                    };
                    Ok(Primitive {
                        half_extents,
                        color,
                        kind,
                    })
                })?)
            }
            b"XTRI" => v.collision_layer = Some(parse(d, |c| c.u32())?),
            b"XTEL" => {
                check_size(d, &[32, 36])?;
                v.teleport = Some(parse(d, |c| {
                    let t = DoorTeleport {
                        destination: c.form()?,
                        position: c.f32x3()?,
                        rotation: c.f32x3()?,
                        flags: c.u32()?,
                        extra: None,
                    };
                    Ok(if c.remaining() > 0 {
                        DoorTeleport {
                            extra: Some(c.form()?),
                            ..t
                        }
                    } else {
                        t
                    })
                })?)
            }
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    v.subrecords = all;
    v.unknown = unknown;
    Ok(v)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Refr<'a>(pub Placed<'a>);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Achr<'a>(pub Placed<'a>);

impl<'a> RecordView<'a> for Refr<'a> {
    const SIGNATURE: [u8; 4] = *b"REFR";
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_placed(body, b"REFR").map(Refr)
    }
    fn subrecords(&self) -> &[Subrecord<'a>] {
        &self.0.subrecords
    }
}

impl<'a> RecordView<'a> for Achr<'a> {
    const SIGNATURE: [u8; 4] = *b"ACHR";
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_placed(body, b"ACHR").map(Achr)
    }
    fn subrecords(&self) -> &[Subrecord<'a>] {
        &self.0.subrecords
    }
}
