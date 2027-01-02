//! Typed views of the records archery needs: `AMMO` (arrows and bolts) and
//! `PROJ` (how a projectile flies).
//!
//! Layouts follow the xEdit definitions (`wbDefinitionsTES5`).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `AMMO` flag: the damage ignores normal weapon resistance.
pub const AMMO_IGNORES_RESISTANCE: u32 = 0x1;
/// `AMMO` flag: not playable.
pub const AMMO_NON_PLAYABLE: u32 = 0x2;
/// `AMMO` flag: not a bolt (an arrow, for bows; bolts are for crossbows).
pub const AMMO_NON_BOLT: u32 = 0x4;

/// AMMO `DATA`: 16 bytes, or 20 with the weight newer files add.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AmmoData {
    /// The `PROJ` it flies as.
    pub projectile: FormRef,
    pub flags: u32,
    pub damage: f32,
    pub value: u32,
    /// Only in the 20-byte form.
    pub weight: Option<f32>,
}

impl AmmoData {
    /// For crossbows (bows take the others).
    pub fn is_bolt(&self) -> bool {
        self.flags & AMMO_NON_BOLT == 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ammo<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub keywords: Keywords,
    pub description: Option<LString<'a>>,
    pub data: Option<AmmoData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ammo<'a> {
    const SIGNATURE: [u8; 4] = *b"AMMO";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Ammo, b"AMMO", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"DATA" => {
                    check_size(d, &[16, 20])?;
                    let mut c = Cursor::new(d);
                    let (projectile, flags, damage, value) =
                        (c.form()?, c.u32()?, c.f32()?, c.u32()?);
                    let weight = if c.remaining() >= 4 {
                        Some(c.f32()?)
                    } else {
                        None
                    };
                    v.data = Some(AmmoData {
                        projectile,
                        flags,
                        damage,
                        value,
                        weight,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `PROJ` flag: it sets off its explosion (xEdit, `PROJ` `DATA` "Flags").
/// One naming an `EXPL` without it does not.
pub const PROJ_EXPLOSION: u16 = 0x02;
/// `PROJ` type: a missile (spells).
pub const PROJ_MISSILE: u16 = 0x01;
/// `PROJ` type: an arrow or bolt.
pub const PROJ_ARROW: u16 = 0x40;
/// PROJ `DATA` flag: it explodes by its alternate trigger.
pub const PROJ_ALT_TRIGGER: u16 = 4;

/// The fields of PROJ `DATA` flight needs (the rest stays in the raw
/// payload). The data is 92 bytes in the vanilla files; a shorter form
/// ends early and reads 0 for what it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProjectileData {
    pub flags: u16,
    /// 1 missile, 2 lobber, 4 beam, 8 flame, 0x10 cone, 0x20 barrier,
    /// 0x40 arrow.
    pub kind: u16,
    /// Share of the world's gravity.
    pub gravity: f32,
    /// Units a second.
    pub speed: f32,
    /// Units.
    pub range: f32,
    /// Seconds.
    pub fade_duration: f32,
    pub impact_force: f32,
    pub collision_radius: f32,
    /// Seconds it lives (0: no limit of its own).
    pub lifetime: f32,
    /// The `LIGH` it carries in flight, and its muzzle flash's.
    pub light: FormRef,
    pub muzzle_light: FormRef,
    /// The `EXPL` it bursts into.
    pub explosion: FormRef,
    /// The `SNDR` it plays in flight.
    pub sound: FormRef,
    /// A cone's spread (offset 68).
    pub cone_spread: f32,
    /// With the alternate trigger: how near a target must be for the
    /// explosion (offset 28; CK wiki "Projectile"). 0 without it.
    pub proximity: f32,
    /// The `TXST` of the mark it lays under it (offset 84; a rune's
    /// circle).
    pub decal: FormRef,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Proj<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub data: Option<ProjectileData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Proj<'a> {
    const SIGNATURE: [u8; 4] = *b"PROJ";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        let mut seen_model = false;
        decode_with!(Proj, b"PROJ", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                // The first `MODL` is the projectile; a later one (after
                // `NAM1`) belongs to the muzzle flash.
                b"MODL" if !seen_model => {
                    seen_model = true;
                    v.model = Some(text(d));
                }
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    let (flags, kind) = (c.u16()?, c.u16()?);
                    let (gravity, speed, range) = (c.f32()?, c.f32()?, c.f32()?);
                    let form_at = |at: usize| {
                        d.get(at..at + 4)
                            .map(|b| FormRef(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
                            .unwrap_or_default()
                    };
                    let (light, muzzle_light) = (form_at(16), form_at(20));
                    let (explosion, sound) = (form_at(36), form_at(40));
                    let decal = form_at(84);
                    let cone_spread = d
                        .get(68..72)
                        .map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    let proximity = match d.get(28..32) {
                        Some(b) if flags & PROJ_ALT_TRIGGER != 0 => {
                            f32::from_le_bytes([b[0], b[1], b[2], b[3]])
                        }
                        _ => 0.0,
                    };
                    let mut after = |skip: usize| -> f32 {
                        if c.skip(skip).is_err() {
                            return 0.0;
                        }
                        c.f32().unwrap_or(0.0)
                    };
                    // Past the lights, tracer chance, explosion trigger,
                    // explosion, sound and muzzle flash duration.
                    let fade_duration = after(32);
                    let impact_force = after(0);
                    // Past the countdown and disable sounds, the default
                    // weapon source and the cone spread.
                    let collision_radius = after(16);
                    let lifetime = after(0);
                    v.data = Some(ProjectileData {
                        flags,
                        kind,
                        gravity,
                        speed,
                        range,
                        fade_duration,
                        impact_force,
                        collision_radius,
                        lifetime,
                        light,
                        muzzle_light,
                        explosion,
                        sound,
                        cone_spread,
                        proximity,
                        decal,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
