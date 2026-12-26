//! `NAVM` navigation meshes and the `NAVI` navmesh info map.
//!
//! Layouts from xEdit's TES5 definitions (`wbNVNM`, `NAVI`/`NVMI`/`NVPP`)
//! and UESP ("Skyrim Mod:Mod File Format/NAVM", ".../NAVI"), checked
//! against every `NAVM` and `NAVI` of the five masters (the real-data test
//! decodes each one strictly and re-emits it byte for byte).
//!
//! The geometry (`NVNM`) is a zero-copy view: [`NavMeshGeometry`] keeps the
//! payload slices of its arrays and decodes an element when asked, so a
//! navmesh of thousands of triangles costs nothing until it is read.
//!
//! # `NVNM`
//!
//! ```text
//! u32 version (12)            u32 CRC (0xA5E9A03C)
//! FormID worldspace            worldspace 0: FormID cell, else i16 grid y, i16 grid x
//! u32 n, n × f32[3]            vertices
//! u32 n, n × 16 bytes          triangles: i16 vertex[3], i16 edge[3], u16 flags, u16 cover
//! u32 n, n × 10 bytes          edge links: u32 type, FormID navmesh, i16 triangle
//! u32 n, n × 10 bytes          door triangles: i16 triangle, u32 unknown, FormID door
//! u32 n, n × i16               cover triangles
//! u32 grid divisor, f32 max x distance, f32 max y distance, f32 min[3], f32 max[3]
//! divisor² × (u32 n, n × i16)  grid cells: the triangles over each cell
//! ```
//!
//! A triangle's edge `i` joins vertex `i` and vertex `(i + 1) % 3`. When
//! bit `i` of its flags ([`TRI_EDGE_LINK`]) is set, the edge value is an
//! index into the edge links (the neighbour is in another navmesh);
//! otherwise it is the neighbouring triangle of the same mesh, or -1 on a
//! boundary.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// Triangle flag: edge 0-1 is an index into the edge links.
pub const TRI_EDGE_LINK: u16 = 0x0001;
/// Triangle flag (xEdit "Preferred"): preferred pathing.
pub const TRI_PREFERRED: u16 = 0x0040;
/// Triangle flag (xEdit "Water").
pub const TRI_WATER: u16 = 0x0200;
/// Triangle flag (xEdit "Door"): the triangle is under a door.
pub const TRI_DOOR: u16 = 0x0400;

/// The cell a navmesh belongs to (`NVNM` "Pathing Cell").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PathingCell {
    pub crc: u32,
    /// Null for interiors.
    pub worldspace: FormRef,
    /// The interior cell (worldspace null).
    pub cell: Option<FormRef>,
    /// `(x, y)` of the exterior cell (worldspace set).
    pub grid: Option<(i16, i16)>,
}

impl PathingCell {
    fn read(c: &mut Cursor<'_>) -> Result<PathingCell, ErrorKind> {
        let crc = c.u32()?;
        let worldspace = c.form()?;
        Ok(if worldspace.is_null() {
            PathingCell {
                crc,
                worldspace,
                cell: Some(c.form()?),
                grid: None,
            }
        } else {
            let y = c.i16()?;
            let x = c.i16()?;
            PathingCell {
                crc,
                worldspace,
                cell: None,
                grid: Some((x, y)),
            }
        })
    }
}

/// One navmesh triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NavTriangle {
    pub vertices: [i16; 3],
    /// Neighbour across edge `i` (see the module docs).
    pub edges: [i16; 3],
    pub flags: u16,
    pub cover: u16,
}

impl NavTriangle {
    /// Whether edge `i` (0..3) leads into another navmesh through the
    /// edge link [`NavTriangle::edges`]`[i]`.
    pub fn edge_is_link(&self, i: usize) -> bool {
        i < 3 && self.flags & (TRI_EDGE_LINK << i) != 0
    }
}

/// A connection from a triangle edge into another navmesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EdgeLink {
    /// 0 a portal, 1 a ledge up, 2 a ledge down, 3 a portal that is
    /// enabled and disabled (xEdit's `wbNavmeshEdgeLinkEnum`).
    pub kind: u32,
    pub navmesh: FormRef,
    pub triangle: i16,
}

/// A triangle in front of a (load) door.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DoorTriangle {
    pub triangle: i16,
    pub unknown: u32,
    pub door: FormRef,
}

/// The `NVNM` bounds and grid header.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NavGridHeader {
    pub divisor: u32,
    pub max_x_distance: f32,
    pub max_y_distance: f32,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// `NVNM`: the navmesh geometry, borrowed (see the module docs).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavMeshGeometry<'a> {
    pub version: u32,
    pub cell: PathingCell,
    vertices: &'a [u8],
    triangles: &'a [u8],
    edge_links: &'a [u8],
    doors: &'a [u8],
    cover: &'a [u8],
    pub grid: NavGridHeader,
    /// `divisor²` cells, each `u32 n` then `n` triangle indices.
    grid_cells: &'a [u8],
}

fn le_f32(b: &[u8], at: usize) -> f32 {
    let mut a = [0u8; 4];
    if let Some(s) = b.get(at..at + 4) {
        a.copy_from_slice(s);
    }
    f32::from_le_bytes(a)
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    if let Some(s) = b.get(at..at + 4) {
        a.copy_from_slice(s);
    }
    u32::from_le_bytes(a)
}

fn le_i16(b: &[u8], at: usize) -> i16 {
    let mut a = [0u8; 2];
    if let Some(s) = b.get(at..at + 2) {
        a.copy_from_slice(s);
    }
    i16::from_le_bytes(a)
}

/// A counted array of `unit`-byte elements: the count, then the slice.
fn counted<'a>(c: &mut Cursor<'a>, unit: usize) -> Result<&'a [u8], ErrorKind> {
    let n = c.u32()? as usize;
    let len = n
        .checked_mul(unit)
        .ok_or(ErrorKind::Invalid("array length overflows"))?;
    c.bytes(len)
}

impl<'a> NavMeshGeometry<'a> {
    /// Decodes an `NVNM` payload; every byte must be accounted for.
    pub fn decode(d: &'a [u8]) -> Result<NavMeshGeometry<'a>, ErrorKind> {
        let mut c = Cursor::new(d);
        let version = c.u32()?;
        let cell = PathingCell::read(&mut c)?;
        let vertices = counted(&mut c, 12)?;
        let triangles = counted(&mut c, 16)?;
        let edge_links = counted(&mut c, 10)?;
        let doors = counted(&mut c, 10)?;
        let cover = counted(&mut c, 2)?;
        let grid = NavGridHeader {
            divisor: c.u32()?,
            max_x_distance: c.f32()?,
            max_y_distance: c.f32()?,
            min: c.f32x3()?,
            max: c.f32x3()?,
        };
        let cells = (grid.divisor as usize)
            .checked_mul(grid.divisor as usize)
            .ok_or(ErrorKind::Invalid("grid divisor overflows"))?;
        let start = d.len() - c.remaining();
        for _ in 0..cells {
            counted(&mut c, 2)?;
        }
        let grid_cells = &d[start..d.len() - c.remaining()];
        c.done()?;
        let g = NavMeshGeometry {
            version,
            cell,
            vertices,
            triangles,
            edge_links,
            doors,
            cover,
            grid,
            grid_cells,
        };
        g.validate()?;
        Ok(g)
    }

    /// Triangle vertex indices and same-mesh neighbours must be in range.
    fn validate(&self) -> Result<(), ErrorKind> {
        let (nv, nt, ne) = (
            self.vertex_count(),
            self.triangle_count(),
            self.edge_link_count(),
        );
        for t in self.triangles() {
            if t.vertices.iter().any(|&v| v < 0 || v as usize >= nv) {
                return Err(ErrorKind::Invalid("navmesh triangle vertex out of range"));
            }
            for (i, &e) in t.edges.iter().enumerate() {
                let limit = if t.edge_is_link(i) { ne } else { nt };
                if e >= 0 && e as usize >= limit {
                    return Err(ErrorKind::Invalid("navmesh triangle edge out of range"));
                }
            }
        }
        Ok(())
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len() / 12
    }

    pub fn vertex(&self, i: usize) -> Option<[f32; 3]> {
        let b = self.vertices.get(i * 12..i * 12 + 12)?;
        Some([le_f32(b, 0), le_f32(b, 4), le_f32(b, 8)])
    }

    pub fn vertices(&self) -> impl Iterator<Item = [f32; 3]> + '_ {
        (0..self.vertex_count()).filter_map(|i| self.vertex(i))
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len() / 16
    }

    pub fn triangle(&self, i: usize) -> Option<NavTriangle> {
        let b = self.triangles.get(i * 16..i * 16 + 16)?;
        Some(NavTriangle {
            vertices: [le_i16(b, 0), le_i16(b, 2), le_i16(b, 4)],
            edges: [le_i16(b, 6), le_i16(b, 8), le_i16(b, 10)],
            flags: le_i16(b, 12) as u16,
            cover: le_i16(b, 14) as u16,
        })
    }

    pub fn triangles(&self) -> impl Iterator<Item = NavTriangle> + '_ {
        (0..self.triangle_count()).filter_map(|i| self.triangle(i))
    }

    pub fn edge_link_count(&self) -> usize {
        self.edge_links.len() / 10
    }

    pub fn edge_link(&self, i: usize) -> Option<EdgeLink> {
        let b = self.edge_links.get(i * 10..i * 10 + 10)?;
        Some(EdgeLink {
            kind: le_u32(b, 0),
            navmesh: FormRef(le_u32(b, 4)),
            triangle: le_i16(b, 8),
        })
    }

    pub fn edge_links(&self) -> impl Iterator<Item = EdgeLink> + '_ {
        (0..self.edge_link_count()).filter_map(|i| self.edge_link(i))
    }

    pub fn door_triangles(&self) -> impl Iterator<Item = DoorTriangle> + '_ {
        self.doors.as_chunks::<10>().0.iter().map(|b| DoorTriangle {
            triangle: le_i16(b, 0),
            unknown: le_u32(b, 2),
            door: FormRef(le_u32(b, 6)),
        })
    }

    pub fn cover_triangles(&self) -> impl Iterator<Item = i16> + '_ {
        self.cover.as_chunks::<2>().0.iter().map(|b| le_i16(b, 0))
    }

    /// The triangle lists of the grid cells, row by row.
    pub fn grid_cells(&self) -> impl Iterator<Item = Vec<i16>> + '_ {
        let mut at = 0usize;
        let d = self.grid_cells;
        std::iter::from_fn(move || {
            if at + 4 > d.len() {
                return None;
            }
            let n = le_u32(d, at) as usize;
            let start = at + 4;
            at = start + n * 2;
            Some((0..n).map(|i| le_i16(d, start + i * 2)).collect())
        })
    }
}

/// `NAVM`: one navigation mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Navm<'a> {
    pub form_id: u32,
    pub geometry: Option<NavMeshGeometry<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    /// `ONAM`, `PNAM`, `NNAM` (left undecoded) and anything else.
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Navm<'a> {
    const SIGNATURE: [u8; 4] = *b"NAVM";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Navm, b"NAVM", body, v, |sig, d| {
            match sig {
                b"NVNM" => v.geometry = Some(NavMeshGeometry::decode(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// A door a navmesh links to (`NVMI` "Linked Doors").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinkedDoor {
    pub unknown: u32,
    pub door: FormRef,
}

/// The simplified geometry of an island navmesh (`NVMI` "Island Data").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Island {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub triangles: Vec<[i16; 3]>,
    pub vertices: Vec<[f32; 3]>,
}

/// One `NVMI`: what the info map knows of a navmesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavMeshInfo {
    pub navmesh: FormRef,
    pub flags: u32,
    /// Approximate location.
    pub position: [f32; 3],
    pub preferred_merges_flag: u32,
    pub merged_to: Vec<FormRef>,
    pub preferred_merges: Vec<FormRef>,
    pub linked_doors: Vec<LinkedDoor>,
    pub island: Option<Island>,
    pub cell: PathingCell,
}

fn forms(c: &mut Cursor<'_>) -> Result<Vec<FormRef>, ErrorKind> {
    let n = c.u32()? as usize;
    if n.saturating_mul(4) > c.remaining() {
        return Err(ErrorKind::Invalid("form array longer than the field"));
    }
    (0..n).map(|_| c.form()).collect()
}

impl NavMeshInfo {
    pub fn decode(d: &[u8]) -> Result<NavMeshInfo, ErrorKind> {
        parse(d, |c| {
            let navmesh = c.form()?;
            let flags = c.u32()?;
            let position = c.f32x3()?;
            let preferred_merges_flag = c.u32()?;
            let merged_to = forms(c)?;
            let preferred_merges = forms(c)?;
            let n = c.u32()? as usize;
            if n.saturating_mul(8) > c.remaining() {
                return Err(ErrorKind::Invalid("door array longer than the field"));
            }
            let linked_doors = (0..n)
                .map(|_| {
                    Ok(LinkedDoor {
                        unknown: c.u32()?,
                        door: c.form()?,
                    })
                })
                .collect::<Result<Vec<_>, ErrorKind>>()?;
            let island = if c.u8()? != 0 {
                let min = c.f32x3()?;
                let max = c.f32x3()?;
                let nt = c.u32()? as usize;
                if nt.saturating_mul(6) > c.remaining() {
                    return Err(ErrorKind::Invalid("island triangles overrun"));
                }
                let triangles = (0..nt)
                    .map(|_| Ok([c.i16()?, c.i16()?, c.i16()?]))
                    .collect::<Result<Vec<_>, ErrorKind>>()?;
                let nv = c.u32()? as usize;
                if nv.saturating_mul(12) > c.remaining() {
                    return Err(ErrorKind::Invalid("island vertices overrun"));
                }
                let vertices = (0..nv)
                    .map(|_| c.f32x3())
                    .collect::<Result<Vec<_>, ErrorKind>>()?;
                Some(Island {
                    min,
                    max,
                    triangles,
                    vertices,
                })
            } else {
                None
            };
            let cell = PathingCell::read(c)?;
            Ok(NavMeshInfo {
                navmesh,
                flags,
                position,
                preferred_merges_flag,
                merged_to,
                preferred_merges,
                linked_doors,
                island,
                cell,
            })
        })
    }
}

/// `NVPP` preferred pathing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreferredPathing {
    pub sets: Vec<Vec<FormRef>>,
    /// `(navmesh, node index)`.
    pub tree: Vec<(FormRef, u32)>,
}

impl PreferredPathing {
    pub fn decode(d: &[u8]) -> Result<PreferredPathing, ErrorKind> {
        parse(d, |c| {
            let n = c.u32()? as usize;
            if n.saturating_mul(4) > c.remaining() {
                return Err(ErrorKind::Invalid("pathing sets overrun"));
            }
            let sets = (0..n)
                .map(|_| forms(c))
                .collect::<Result<Vec<_>, ErrorKind>>()?;
            let n = c.u32()? as usize;
            if n.saturating_mul(8) > c.remaining() {
                return Err(ErrorKind::Invalid("pathing tree overrun"));
            }
            let tree = (0..n)
                .map(|_| Ok((c.form()?, c.u32()?)))
                .collect::<Result<Vec<_>, ErrorKind>>()?;
            Ok(PreferredPathing { sets, tree })
        })
    }
}

/// `NAVI`: the navmesh info map (one per plugin that changes navmeshes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Navi<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `NVER`.
    pub version: Option<u32>,
    pub infos: Vec<NavMeshInfo>,
    pub preferred: Option<PreferredPathing>,
    /// `NVSI`: navmeshes (TODO(unverified): xEdit leaves the list unnamed).
    pub nvsi: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Navi<'a> {
    const SIGNATURE: [u8; 4] = *b"NAVI";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Navi, b"NAVI", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"NVER" => v.version = Some(parse(d, |c| c.u32())?),
                b"NVMI" => v.infos.push(NavMeshInfo::decode(d)?),
                b"NVPP" => v.preferred = Some(PreferredPathing::decode(d)?),
                b"NVSI" => v.nvsi = decode_form_array(d)?,
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// Builds `NVNM` payloads for tests and tools: a navmesh of `vertices` and
/// `triangles` in an interior `cell`, with no links, doors, cover or grid.
pub fn encode_nvnm(
    cell: u32,
    vertices: &[[f32; 3]],
    triangles: &[NavTriangle],
    edge_links: &[EdgeLink],
) -> Vec<u8> {
    let mut out = Vec::new();
    let u32_ = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    u32_(&mut out, 12);
    u32_(&mut out, 0xA5E9_A03C);
    u32_(&mut out, 0);
    u32_(&mut out, cell);
    u32_(&mut out, vertices.len() as u32);
    for v in vertices {
        for f in v {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    u32_(&mut out, triangles.len() as u32);
    for t in triangles {
        for v in t.vertices.iter().chain(&t.edges) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&t.flags.to_le_bytes());
        out.extend_from_slice(&t.cover.to_le_bytes());
    }
    u32_(&mut out, edge_links.len() as u32);
    for e in edge_links {
        u32_(&mut out, e.kind);
        u32_(&mut out, e.navmesh.0);
        out.extend_from_slice(&e.triangle.to_le_bytes());
    }
    u32_(&mut out, 0); // doors
    u32_(&mut out, 0); // cover
    u32_(&mut out, 0); // grid divisor
    for _ in 0..8 {
        out.extend_from_slice(&0f32.to_le_bytes());
    }
    out
}
