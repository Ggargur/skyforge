//! `LCTN`: locations with their persistent, unique and special references.
//!
//! Layout from xEdit's TES5 definitions and UESP ("Skyrim Mod:Mod File
//! Format/LCTN"). The reference lists come in three flavours: `LC..`
//! ("master", as the Creation Kit computed them for the plugin that
//! defines the location), `AC..` (added by a later plugin) and `RC..`
//! (removed by a later plugin). [`Lctn::special_refs`] and friends merge
//! them within one record only. An overriding record carries just its
//! own `AC..`/`RC..` lists (vanilla `Update.esm` and DLC overrides have no
//! `LC..` lists), so the full lists need every version of the record in
//! load order: the `LC..` lists of the defining plugin plus each version's
//! `AC..`, minus its `RC..`.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// A persistent reference of a location (`ACPR`/`LCPR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocationRef {
    pub reference: FormRef,
    /// The worldspace or cell it is in.
    pub cell: FormRef,
    pub grid_y: i16,
    pub grid_x: i16,
}

/// A unique actor of a location (`ACUN`/`LCUN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocationUnique {
    pub npc: FormRef,
    pub actor: FormRef,
    pub location: FormRef,
}

/// A special reference: one with a location ref type (`ACSR`/`LCSR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpecialRef {
    pub ref_type: FormRef,
    pub reference: FormRef,
    pub cell: FormRef,
    pub grid_y: i16,
    pub grid_x: i16,
}

/// An enable point (`ACEP`/`LCEP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnablePoint {
    pub reference: FormRef,
    pub parent: FormRef,
    pub flags: u8,
    pub unused: [u8; 3],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lctn<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    /// `PNAM`.
    pub parent: Option<FormRef>,
    pub added_persistent: Vec<LocationRef>,
    pub master_persistent: Vec<LocationRef>,
    pub removed_persistent: Vec<FormRef>,
    pub added_unique: Vec<LocationUnique>,
    pub master_unique: Vec<LocationUnique>,
    pub removed_unique: Vec<FormRef>,
    pub added_special: Vec<SpecialRef>,
    pub master_special: Vec<SpecialRef>,
    pub removed_special: Vec<FormRef>,
    pub added_enable_points: Vec<EnablePoint>,
    pub master_enable_points: Vec<EnablePoint>,
    /// `MNAM`: world location marker.
    pub marker: Option<FormRef>,
    /// `RNAM`: world location radius.
    pub radius: Option<f32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Lctn<'_> {
    /// Persistent references: master then added, without the removed ones.
    pub fn persistent_refs(&self) -> Vec<LocationRef> {
        merged(
            &self.master_persistent,
            &self.added_persistent,
            &self.removed_persistent,
            |r| r.reference,
        )
    }

    /// Special references: master then added, without the removed ones.
    pub fn special_refs(&self) -> Vec<SpecialRef> {
        merged(
            &self.master_special,
            &self.added_special,
            &self.removed_special,
            |r| r.reference,
        )
    }

    /// Unique actors: master then added, without the removed NPCs.
    pub fn unique_actors(&self) -> Vec<LocationUnique> {
        merged(
            &self.master_unique,
            &self.added_unique,
            &self.removed_unique,
            |r| r.npc,
        )
    }
}

fn merged<T: Copy>(
    master: &[T],
    added: &[T],
    removed: &[FormRef],
    key: fn(&T) -> FormRef,
) -> Vec<T> {
    master
        .iter()
        .chain(added)
        .filter(|r| !removed.contains(&key(r)))
        .copied()
        .collect()
}

fn array<T>(
    d: &[u8],
    unit: usize,
    mut f: impl FnMut(&mut Cursor<'_>) -> Result<T, ErrorKind>,
) -> Result<Vec<T>, ErrorKind> {
    if !d.len().is_multiple_of(unit) {
        return Err(ErrorKind::NotMultiple {
            unit,
            actual: d.len(),
        });
    }
    let mut c = Cursor::new(d);
    let mut out = Vec::with_capacity(d.len() / unit);
    while c.remaining() > 0 {
        out.push(f(&mut c)?);
    }
    Ok(out)
}

fn location_refs(d: &[u8]) -> Result<Vec<LocationRef>, ErrorKind> {
    array(d, 12, |c| {
        Ok(LocationRef {
            reference: c.form()?,
            cell: c.form()?,
            grid_y: c.i16()?,
            grid_x: c.i16()?,
        })
    })
}

fn uniques(d: &[u8]) -> Result<Vec<LocationUnique>, ErrorKind> {
    array(d, 12, |c| {
        Ok(LocationUnique {
            npc: c.form()?,
            actor: c.form()?,
            location: c.form()?,
        })
    })
}

fn specials(d: &[u8]) -> Result<Vec<SpecialRef>, ErrorKind> {
    array(d, 16, |c| {
        Ok(SpecialRef {
            ref_type: c.form()?,
            reference: c.form()?,
            cell: c.form()?,
            grid_y: c.i16()?,
            grid_x: c.i16()?,
        })
    })
}

fn enable_points(d: &[u8]) -> Result<Vec<EnablePoint>, ErrorKind> {
    array(d, 12, |c| {
        let reference = c.form()?;
        let parent = c.form()?;
        let flags = c.u8()?;
        let mut unused = [0; 3];
        unused.copy_from_slice(c.bytes(3)?);
        Ok(EnablePoint {
            reference,
            parent,
            flags,
            unused,
        })
    })
}

impl<'a> RecordView<'a> for Lctn<'a> {
    const SIGNATURE: [u8; 4] = *b"LCTN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Lctn, b"LCTN", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"PNAM" => v.parent = Some(parse(d, |c| c.form())?),
                b"ACPR" => v.added_persistent = location_refs(d)?,
                b"LCPR" => v.master_persistent = location_refs(d)?,
                b"RCPR" => v.removed_persistent = decode_form_array(d)?,
                b"ACUN" => v.added_unique = uniques(d)?,
                b"LCUN" => v.master_unique = uniques(d)?,
                b"RCUN" => v.removed_unique = decode_form_array(d)?,
                b"ACSR" => v.added_special = specials(d)?,
                b"LCSR" => v.master_special = specials(d)?,
                b"RCSR" => v.removed_special = decode_form_array(d)?,
                b"ACEP" => v.added_enable_points = enable_points(d)?,
                b"LCEP" => v.master_enable_points = enable_points(d)?,
                b"MNAM" => v.marker = Some(parse(d, |c| c.form())?),
                b"RNAM" => v.radius = Some(parse(d, |c| c.f32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
