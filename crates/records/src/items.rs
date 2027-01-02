//! Typed views for simple and item-like records.
//!
//! Views borrow from a [`RecordBody`]. Besides the decoded fields every view
//! keeps `subrecords`: all subrecords in file order with their raw payloads,
//! so [`RecordView::subrecords_raw`] reproduces the record data byte for
//! byte. `unknown` is the subset this crate does not interpret.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{DecodeError, ErrorKind, Result};
use crate::field::*;
use crate::strings::{LString, StringTable};

/// Shared interface of all views.
pub trait RecordView<'a>: Sized {
    const SIGNATURE: [u8; 4];
    /// Decodes `body`. `localized` is the plugin's localized flag: it decides
    /// whether string fields hold ids or inline text.
    fn decode(body: &'a RecordBody<'_>, localized: bool) -> Result<Self>;
    /// Every subrecord in file order with its raw payload.
    fn subrecords(&self) -> &[Subrecord<'a>];
    /// Re-emits the subrecord list; equals the original record data.
    fn subrecords_raw(&self) -> Vec<u8> {
        emit_subrecords(self.subrecords())
    }
}

/// Decoding scaffold: creates the view, walks subrecords, stores raw lists.
macro_rules! decode_with {
    ($ty:ident, $sig:literal, $body:ident, $v:ident, |$s:ident, $d:ident| $blk:block) => {{
        let mut $v = $ty {
            form_id: $body.form_id,
            ..Default::default()
        };
        let (all, unknown) = walk($body, $sig, |$s, $d| $blk)?;
        $v.subrecords = all;
        $v.unknown = unknown;
        Ok($v)
    }};
}
pub(crate) use decode_with;

macro_rules! view_accessors {
    () => {
        fn subrecords(&self) -> &[Subrecord<'a>] {
            &self.subrecords
        }
    };
}
pub(crate) use view_accessors;

/// GMST value, typed by the EDID prefix (`f`, `i`, `b`, `s`).
#[derive(Debug, Clone, PartialEq)]
pub enum GmstValue<'a> {
    Float(f32),
    Int(i32),
    Bool(bool),
    String(LString<'a>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gmst<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub value: Option<GmstValue<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Gmst<'a> {
    const SIGNATURE: [u8; 4] = *b"GMST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, localized: bool) -> Result<Self> {
        let mut data = None;
        let mut v: Gmst<'a> = decode_with!(Gmst, b"GMST", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                // Typing needs EDID, so DATA is decoded after the walk.
                b"DATA" => {
                    check_size(d, &[4])?;
                    data = Some(d);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        if let Some(d) = data {
            let err = |kind| DecodeError {
                record: body.signature,
                form_id: body.form_id,
                subrecord: Some(sky_esp::Signature(*b"DATA")),
                kind,
            };
            v.value = Some(match v.edid.as_bytes().first() {
                Some(b'f') => GmstValue::Float(parse(d, |c| c.f32()).map_err(err)?),
                Some(b'b') => GmstValue::Bool(parse(d, |c| c.u32()).map_err(err)? != 0),
                Some(b's') => GmstValue::String(
                    decode_lstring(d, localized, StringTable::Strings).map_err(err)?,
                ),
                _ => GmstValue::Int(parse(d, |c| c.i32()).map_err(err)?),
            });
        }
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Glob<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `s`, `l` or `f`.
    pub kind: Option<u8>,
    pub value: Option<f32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Glob<'a> {
    const SIGNATURE: [u8; 4] = *b"GLOB";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Glob, b"GLOB", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FNAM" => v.kind = Some(parse(d, |c| c.u8())?),
                b"FLTV" => v.value = Some(parse(d, |c| c.f32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Kywd<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// Debug colour as stored (RGBA bytes).
    pub color: Option<u32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Kywd<'a> {
    const SIGNATURE: [u8; 4] = *b"KYWD";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Kywd, b"KYWD", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"CNAM" => v.color = Some(parse(d, |c| c.u32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Txst<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    /// TX00..TX07 texture paths.
    pub textures: [Option<Cow<'a, str>>; 8],
    pub flags: Option<u16>,
    /// `DODT`: the decal's size and look, for a decal's texture set.
    pub decal: Option<crate::sound::DecalData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Txst<'a> {
    const SIGNATURE: [u8; 4] = *b"TXST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Txst, b"TXST", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"DNAM" => v.flags = Some(parse(d, |c| c.u16())?),
                b"DODT" => v.decal = Some(parse(d, crate::sound::DecalData::read)?),
                [b'T', b'X', b'0', n @ b'0'..=b'7'] => {
                    v.textures[usize::from(n - b'0')] = Some(text(d));
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponData {
    pub value: u32,
    pub weight: f32,
    pub damage: u16,
}

/// WEAP `DNAM` (100 bytes, SSE). Padding bytes are only in the raw payload.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponStats {
    pub animation_type: u8,
    pub speed: f32,
    pub reach: f32,
    pub flags: u16,
    pub sight_fov: f32,
    pub vats_chance: u8,
    pub attack_animation: u8,
    pub num_projectiles: u8,
    pub embedded_av: u8,
    pub range_min: f32,
    pub range_max: f32,
    pub on_hit: u32,
    pub flags2: u32,
    pub attack_mult: f32,
    pub rumble_left: f32,
    pub rumble_right: f32,
    pub rumble_duration: f32,
    pub skill: u32,
    pub resist: u32,
    pub stagger: f32,
}

/// WEAP `CRDT` (24 bytes in SSE, 16 in LE; the padding is kept in the raw
/// payload). Flag 1: the effect is only for a killed target ("On Death").
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponCrit {
    pub damage: u16,
    pub percent_mult: f32,
    pub flags: u8,
    pub effect: FormRef,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weap<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub keywords: Keywords,
    pub description: Option<LString<'a>>,
    pub data: Option<WeaponData>,
    pub stats: Option<WeaponStats>,
    pub crit: Option<WeaponCrit>,
    /// `EITM`: its enchantment (`ENCH`).
    pub enchantment: Option<FormRef>,
    /// `EAMT`: the charge it holds.
    pub enchantment_amount: Option<u16>,
    /// `CNAM`: the weapon it is made from (an enchanted variant's plain
    /// one), which smithing improves it as.
    pub template: Option<FormRef>,
    /// `INAM`: what its blows (a bow's: its arrows') do to each material
    /// (`IPDS`).
    pub impacts: Option<FormRef>,
    /// `BIDS`: what its bashes do to each material (`IPDS`).
    pub bash_impacts: Option<FormRef>,
    /// `BAMT`: the material a blow on it is, when it blocks (`MATT`).
    pub block_material: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Weap<'a> {
    const SIGNATURE: [u8; 4] = *b"WEAP";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Weap, b"WEAP", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"EITM" => v.enchantment = Some(parse(d, |c| c.form())?),
                b"EAMT" => v.enchantment_amount = Some(parse(d, |c| c.u16())?),
                b"CNAM" => v.template = Some(parse(d, |c| c.form())?),
                b"INAM" => v.impacts = Some(parse(d, |c| c.form())?),
                b"BIDS" => v.bash_impacts = Some(parse(d, |c| c.form())?),
                b"BAMT" => v.block_material = Some(parse(d, |c| c.form())?),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(WeaponData {
                            value: c.u32()?,
                            weight: c.f32()?,
                            damage: c.u16()?,
                        })
                    })?)
                }
                b"DNAM" => {
                    check_size(d, &[100])?;
                    let mut c = Cursor::new(d);
                    let animation_type = c.u8()?;
                    c.skip(3)?;
                    let (speed, reach, flags) = (c.f32()?, c.f32()?, c.u16()?);
                    c.skip(2)?;
                    let sight_fov = c.f32()?;
                    c.skip(4)?;
                    let (vats_chance, attack_animation, num_projectiles, embedded_av) =
                        (c.u8()?, c.u8()?, c.u8()?, c.u8()?);
                    let (range_min, range_max) = (c.f32()?, c.f32()?);
                    let (on_hit, flags2, attack_mult) = (c.u32()?, c.u32()?, c.f32()?);
                    c.skip(4)?;
                    let (rumble_left, rumble_right, rumble_duration) =
                        (c.f32()?, c.f32()?, c.f32()?);
                    c.skip(12)?;
                    let skill = c.u32()?;
                    c.skip(8)?;
                    let resist = c.u32()?;
                    c.skip(4)?;
                    let stagger = c.f32()?;
                    c.done()?;
                    v.stats = Some(WeaponStats {
                        animation_type,
                        speed,
                        reach,
                        flags,
                        sight_fov,
                        vats_chance,
                        attack_animation,
                        num_projectiles,
                        embedded_av,
                        range_min,
                        range_max,
                        on_hit,
                        flags2,
                        attack_mult,
                        rumble_left,
                        rumble_right,
                        rumble_duration,
                        skill,
                        resist,
                        stagger,
                    });
                }
                b"CRDT" => {
                    v.crit = Some(parse(d, |c| {
                        let damage = c.u16()?;
                        c.skip(2)?;
                        let percent_mult = c.f32()?;
                        let flags = c.u8()?;
                        // SSE's 24 bytes pad the form to offset 16, LE's
                        // 16 have it at 12 (xEdit, `CRDT`).
                        let sse = d.len() >= 24;
                        c.skip(if sse { 7 } else { 3 })?;
                        let effect = c.form()?;
                        if sse {
                            c.skip(4)?;
                        }
                        Ok(WeaponCrit {
                            damage,
                            percent_mult,
                            flags,
                            effect,
                        })
                    })?)
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmorBody {
    /// Biped slot mask.
    pub slots: u32,
    pub armor_type: u32,
}

impl ArmorBody {
    /// Decodes `BOD2` (slots, armor type) or the older `BODT` (slots,
    /// a flags byte and three unused bytes, then the armor type when the
    /// field is 12 bytes; 8-byte `BODT`s have none, read as 0). Vanilla
    /// still carries `BODT` on some addons: the decapitation caps
    /// (`DecapitatedNeckAA`, slot 51) have no `BOD2`.
    pub(crate) fn decode(sig: &[u8; 4], d: &[u8]) -> Result<ArmorBody, ErrorKind> {
        parse(d, |c| {
            let slots = c.u32()?;
            if sig == b"BODT" {
                c.skip(4)?;
                if c.remaining() == 0 {
                    return Ok(ArmorBody {
                        slots,
                        armor_type: 0,
                    });
                }
            }
            Ok(ArmorBody {
                slots,
                armor_type: c.u32()?,
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmorData {
    pub value: i32,
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Armo<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub description: Option<LString<'a>>,
    /// Armor race (RNAM).
    pub race: Option<FormRef>,
    pub body: Option<ArmorBody>,
    pub data: Option<ArmorData>,
    /// DNAM armor rating, stored x100.
    pub armor_rating: Option<i32>,
    /// `MODL`: armor addons (`ARMA`), in file order (each after its
    /// `INDX`).
    pub addons: Vec<FormRef>,
    /// `TNAM`: template armor.
    pub template: Option<FormRef>,
    /// `EITM`: its enchantment (`ENCH`).
    pub enchantment: Option<FormRef>,
    /// `EAMT`: enchantment amount (unused by apparel).
    pub enchantment_amount: Option<u16>,
    /// `BIDS`: what a bash with it (a shield) does to each material
    /// (`IPDS`).
    pub bash_impacts: Option<FormRef>,
    /// `BAMT`: the material a blow on it is, when it blocks (`MATT`).
    pub block_material: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Armo<'a> {
    const SIGNATURE: [u8; 4] = *b"ARMO";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Armo, b"ARMO", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"RNAM" => v.race = Some(parse(d, |c| c.form())?),
                b"BOD2" => v.body = Some(ArmorBody::decode(b"BOD2", d)?),
                // The older form; a `BOD2` wins.
                b"BODT" if v.body.is_none() => v.body = Some(ArmorBody::decode(b"BODT", d)?),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(ArmorData {
                            value: c.i32()?,
                            weight: c.f32()?,
                        })
                    })?)
                }
                b"DNAM" => v.armor_rating = Some(parse(d, |c| c.i32())?),
                b"MODL" => v.addons.push(parse(d, |c| c.form())?),
                b"TNAM" => v.template = Some(parse(d, |c| c.form())?),
                b"EITM" => v.enchantment = Some(parse(d, |c| c.form())?),
                b"EAMT" => v.enchantment_amount = Some(parse(d, |c| c.u16())?),
                b"BIDS" => v.bash_impacts = Some(parse(d, |c| c.form())?),
                b"BAMT" => v.block_material = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// ALCH `ENIT` (20 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PotionData {
    pub value: i32,
    pub flags: u32,
    pub addiction: FormRef,
    pub addiction_chance: u32,
    pub use_sound: FormRef,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Alch<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub description: Option<LString<'a>>,
    pub weight: Option<f32>,
    pub data: Option<PotionData>,
    pub effects: Vec<Effect>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Alch<'a> {
    const SIGNATURE: [u8; 4] = *b"ALCH";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Alch, b"ALCH", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? || decode_effect(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"DATA" => v.weight = Some(parse(d, |c| c.f32())?),
                b"ENIT" => {
                    v.data = Some(parse(d, |c| {
                        Ok(PotionData {
                            value: c.i32()?,
                            flags: c.u32()?,
                            addiction: c.form()?,
                            addiction_chance: c.u32()?,
                            use_sound: c.form()?,
                        })
                    })?)
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BookData {
    pub flags: u8,
    pub book_type: u8,
    /// Skill or spell FormID taught, raw.
    pub teaches: u32,
    pub value: u32,
    pub weight: f32,
}

/// What a book teaches the first time it is read ([`BookData::teaches`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookTeaches {
    /// Nothing (a plain book or a note).
    Nothing,
    /// One level in a skill: the actor value index (`OneHanded` is 6).
    Skill(u32),
    /// The spell (`SPEL`), as a FormID local to the record's plugin.
    Spell(FormRef),
}

impl BookData {
    /// `DATA` flag 0x01: reading it teaches a skill.
    pub const TEACHES_SKILL: u8 = 0x01;
    /// `DATA` flag 0x02: it cannot be taken (read where it lies).
    pub const CANT_BE_TAKEN: u8 = 0x02;
    /// `DATA` flag 0x04: reading it teaches a spell (a spell tome).
    pub const TEACHES_SPELL: u8 = 0x04;

    /// What the book teaches. A flag with no skill or spell (`-1`, 0)
    /// teaches nothing; with both flags set the spell wins.
    pub fn teaches(&self) -> BookTeaches {
        let none = self.teaches == u32::MAX;
        if self.flags & Self::TEACHES_SPELL != 0 && !none && self.teaches != 0 {
            BookTeaches::Spell(FormRef(self.teaches))
        } else if self.flags & Self::TEACHES_SKILL != 0 && !none {
            BookTeaches::Skill(self.teaches)
        } else {
            BookTeaches::Nothing
        }
    }

    /// The player cannot take it: it is read where it lies.
    pub fn cant_be_taken(&self) -> bool {
        self.flags & Self::CANT_BE_TAKEN != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Book<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    /// Book text (DESC, a .DLSTRINGS entry).
    pub text: Option<LString<'a>>,
    pub data: Option<BookData>,
    /// `INAM`: the static (`STAT`) drawn while it is read, its
    /// "inventory art" (a book that opens, or a note).
    pub inventory_art: Option<FormRef>,
    /// `CNAM`: the item card's description (a .DLSTRINGS entry).
    pub description: Option<LString<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Book<'a> {
    const SIGNATURE: [u8; 4] = *b"BOOK";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Book, b"BOOK", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.text = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"INAM" => v.inventory_art = Some(parse(d, |c| c.form())?),
                b"CNAM" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        let (flags, book_type) = (c.u8()?, c.u8()?);
                        c.skip(2)?;
                        Ok(BookData {
                            flags,
                            book_type,
                            teaches: c.u32()?,
                            value: c.u32()?,
                            weight: c.f32()?,
                        })
                    })?)
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueWeight {
    pub value: i32,
    pub weight: f32,
}

fn value_weight(d: &[u8]) -> Result<ValueWeight, ErrorKind> {
    parse(d, |c| {
        Ok(ValueWeight {
            value: c.i32()?,
            weight: c.f32()?,
        })
    })
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Misc<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub data: Option<ValueWeight>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Misc<'a> {
    const SIGNATURE: [u8; 4] = *b"MISC";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Misc, b"MISC", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DATA" => v.data = Some(value_weight(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `KEYM`: a key.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keym<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub keywords: Keywords,
    pub data: Option<ValueWeight>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Keym<'a> {
    const SIGNATURE: [u8; 4] = *b"KEYM";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Keym, b"KEYM", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => v.data = Some(value_weight(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `SLGM` record header flag: the gem holds the soul of a person (xEdit
/// "Can Hold NPC Soul", UESP "Mod File Format/SLGM").
pub const SLGM_HOLDS_NPC: u32 = 0x2_0000;

/// `SLGM`: a soul gem.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slgm<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub keywords: Keywords,
    pub data: Option<ValueWeight>,
    /// `SOUL`: the soul it holds (0 none .. 5 grand).
    pub soul: Option<u8>,
    /// `SLCP`: the largest soul it takes.
    pub capacity: Option<u8>,
    /// `NAM0`: the gem it becomes when filled (an empty gem names its
    /// filled form).
    pub linked: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Slgm<'a> {
    const SIGNATURE: [u8; 4] = *b"SLGM";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Slgm, b"SLGM", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => v.data = Some(value_weight(d)?),
                b"SOUL" => v.soul = Some(parse(d, |c| c.u8())?),
                b"SLCP" => v.capacity = Some(parse(d, |c| c.u8())?),
                b"NAM0" => v.linked = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `CONT` `DATA` flag: the container's contents come back when its cell
/// resets (UESP "Respawns").
pub const CONT_RESPAWNS: u8 = 0x02;

/// `CONT`: a container and what it starts with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cont<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    /// `CNTO`: item (or leveled item) and count, in file order.
    pub items: Vec<(FormRef, i32)>,
    /// `DATA` flags ([`CONT_RESPAWNS`]).
    pub flags: Option<u8>,
    /// `DATA` weight.
    pub weight: Option<f32>,
    /// `SNAM`, `QNAM`: open and close sounds.
    pub open_sound: Option<FormRef>,
    pub close_sound: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Cont<'a> {
    const SIGNATURE: [u8; 4] = *b"CONT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Cont, b"CONT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"CNTO" => {
                    check_size(d, &[8])?;
                    v.items.push(parse(d, |c| Ok((c.form()?, c.i32()?)))?);
                }
                b"DATA" => {
                    check_size(d, &[5])?;
                    let (flags, weight) = parse(d, |c| Ok((c.u8()?, c.f32()?)))?;
                    v.flags = Some(flags);
                    v.weight = Some(weight);
                }
                b"SNAM" => v.open_sound = Some(parse(d, |c| c.form())?),
                b"QNAM" => v.close_sound = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ingr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub data: Option<ValueWeight>,
    /// ENIT: (base cost, flags).
    pub base_cost: Option<i32>,
    pub flags: Option<u32>,
    pub effects: Vec<Effect>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ingr<'a> {
    const SIGNATURE: [u8; 4] = *b"INGR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Ingr, b"INGR", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? || decode_effect(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DATA" => v.data = Some(value_weight(d)?),
                b"ENIT" => {
                    let (cost, flags) = parse(d, |c| Ok((c.i32()?, c.u32()?)))?;
                    v.base_cost = Some(cost);
                    v.flags = Some(flags);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stat<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub model: Option<Cow<'a, str>>,
    /// DNAM: (max angle, material FormID).
    pub max_angle: Option<f32>,
    pub material: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Stat<'a> {
    const SIGNATURE: [u8; 4] = *b"STAT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Stat, b"STAT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(text(d)),
                b"DNAM" => {
                    let (angle, material) = parse(d, |c| {
                        let r = (c.f32()?, c.form()?);
                        if c.remaining() == 4 {
                            c.skip(4)?; // leaf amplitude (12-byte form)
                        }
                        Ok(r)
                    })?;
                    v.max_angle = Some(angle);
                    v.material = Some(material);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LightData {
    pub time: i32,
    pub radius: u32,
    /// RGBA bytes as stored.
    pub color: u32,
    pub flags: u32,
    pub falloff_exponent: f32,
    pub fov: f32,
    pub near_clip: f32,
    pub flicker_period: f32,
    pub flicker_intensity: f32,
    pub flicker_movement: f32,
    pub value: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ligh<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub model: Option<Cow<'a, str>>,
    pub full: Option<LString<'a>>,
    pub fade: Option<f32>,
    pub data: Option<LightData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ligh<'a> {
    const SIGNATURE: [u8; 4] = *b"LIGH";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Ligh, b"LIGH", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(text(d)),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"FNAM" => v.fade = Some(parse(d, |c| c.f32())?),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(LightData {
                            time: c.i32()?,
                            radius: c.u32()?,
                            color: c.u32()?,
                            flags: c.u32()?,
                            falloff_exponent: c.f32()?,
                            fov: c.f32()?,
                            near_clip: c.f32()?,
                            flicker_period: c.f32()?,
                            flicker_intensity: c.f32()?,
                            flicker_movement: c.f32()?,
                            value: c.u32()?,
                            weight: c.f32()?,
                        })
                    })?)
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
