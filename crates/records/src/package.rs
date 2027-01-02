//! `PACK`: AI packages.
//!
//! Layout from xEdit's TES5 definitions and UESP ("Skyrim Mod:Mod File
//! Format/PACK"), checked against every `PACK` of the five masters.
//!
//! A Skyrim package is an instance of a package template: `PKCU` names the
//! template (itself a `PACK`, of type [`PACKAGE_TYPE_TEMPLATE`]) and the
//! instance stores one value per template data input (`ANAM` type, then
//! the value: `PLDT` location, `PTDA` target, `CNAM` bool/int/float,
//! `PDTO` topic, ...). The template holds the procedure tree (branches
//! with `ANAM` branch type, `CITC`/`CTDA` conditions, `PRCB` root data,
//! `PNAM` procedure name, `FNAM` flags, `PKC2` data input indexes) and
//! the data input definitions (`UNAM` index, `BNAM` name, `PNAM` flags).
//!
//! Several signatures mean different things by position (`CNAM` is the
//! combat style before `PKCU` and a value after it; `ANAM` is a value type
//! before `XNAM` and a branch type after; `UNAM` is a value index before
//! `XNAM` and starts a data input definition after the tree; `PNAM` is a
//! procedure name in a branch and the flags of a data input), so the
//! decoder tracks the section it is in.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `PKDT` type of an ordinary package (an instance of a template).
pub const PACKAGE_TYPE_PACKAGE: u8 = 18;
/// `PKDT` type of a package template.
pub const PACKAGE_TYPE_TEMPLATE: u8 = 19;

/// `PKDT` interrupt flags: which behaviour of its own an actor may break
/// off its package for (xEdit's `wbPKDTInterruptFlags` names the bits; CK
/// wiki "Package Flags", <https://ck.uesp.net/wiki/Package_Flags>, says
/// what each allows).
pub mod interrupt {
    pub const HELLOS_TO_PLAYER: u16 = 1 << 0;
    pub const RANDOM_CONVERSATIONS: u16 = 1 << 1;
    pub const OBSERVE_COMBAT: u16 = 1 << 2;
    pub const GREET_CORPSE: u16 = 1 << 3;
    pub const REACT_TO_PLAYER: u16 = 1 << 4;
    pub const FRIENDLY_FIRE_COMMENTS: u16 = 1 << 5;
    pub const AGGRO_RADIUS: u16 = 1 << 6;
    pub const IDLE_CHATTER: u16 = 1 << 7;
    pub const WORLD_INTERACTIONS: u16 = 1 << 9;
}

/// The interrupt flags a procedure sets and clears over its package's
/// while it runs (`PFOR`, `PFO2`; CK wiki "Package Flags").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InterruptOverride {
    pub set: u16,
    pub clear: u16,
}

impl InterruptOverride {
    /// The package's `base` flags with this over them. TODO(unverified):
    /// a flag both set and cleared (no record of the masters) is cleared.
    pub fn apply(self, base: u16) -> u16 {
        (base | self.set) & !self.clear
    }
}

/// `PKDT`: general package data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackageData {
    pub flags: u32,
    /// [`PACKAGE_TYPE_PACKAGE`], [`PACKAGE_TYPE_TEMPLATE`], or one of the
    /// older hard-coded types.
    pub kind: u8,
    pub interrupt_override: u8,
    /// TODO(unverified): xEdit names 0 walk, 1 jog, 2 run, 3 fast walk.
    pub preferred_speed: u8,
    pub unknown1: u8,
    pub interrupt_flags: u16,
    pub unknown2: u16,
}

/// `PSDT`: when the package runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackageSchedule {
    /// 0..=11, -1 any.
    pub month: i8,
    /// 0 Sundas ..= 6 Loredas, 7 weekdays, 8 weekends, 9 Monday/Wednesday/
    /// Friday, 10 Tuesday/Thursday; -1 any.
    pub day_of_week: i8,
    /// Day of the month, 0 any.
    pub date: u8,
    /// Start hour, -1 any time.
    pub hour: i8,
    /// Start minute, -1 on the hour.
    pub minute: i8,
    /// Not used; kept for the round trip (vanilla has stray text here).
    pub unused: [u8; 3],
    /// Minutes the package lasts from its start.
    pub duration: i32,
}

/// `PKCU`: the template this package instantiates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TemplateRef {
    pub input_count: u32,
    pub template: FormRef,
    pub version: u32,
}

/// `PLDT`: a location data input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackageLocation {
    /// 0 near reference, 1 in cell, 2 near current location, 3 near editor
    /// location, 4 object ID, 5 object type, 6 near linked reference,
    /// 7 at package location, 8 alias (reference), 9 alias (location),
    /// 12 near self (UESP/xEdit; TODO(unverified) for 10, 11, 13).
    pub kind: i32,
    /// A FormID for the reference/cell/object kinds, else a value.
    pub target: u32,
    pub radius: i32,
}

/// `PTDA`: a target data input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackageTarget {
    /// 0 specific reference, 1 object ID, 2 object type, 3 linked
    /// reference, 4 reference alias, 5 interrupt data, 6 self, 7 keyword
    /// (UESP/xEdit).
    pub kind: i32,
    pub target: u32,
    /// Count, or distance for some kinds.
    pub count: i32,
}

/// The value of one data input of a package.
#[derive(Debug, Clone, PartialEq)]
pub enum InputValue<'a> {
    Location(PackageLocation),
    Target(PackageTarget),
    Bool(bool),
    Int(i32),
    Float(f32),
    /// Any other value subrecord (`PDTO` topic, `TPIC`, object lists...).
    Other(Subrecord<'a>),
    /// A type with no value subrecord after it.
    None,
}

/// One `ANAM` type and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageInput<'a> {
    /// `Location`, `TargetSelector`, `SingleRef`, `Bool`, `Int`, `Float`,
    /// `Topic`, `ObjectList`, ...
    pub kind: Cow<'a, str>,
    pub value: InputValue<'a>,
}

/// One branch of a template's procedure tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Branch<'a> {
    /// `ANAM`: `Procedure`, `Sequence`, `Simultaneous`, `Stack`, ...
    pub kind: Cow<'a, str>,
    /// `CITC`.
    pub condition_count: Option<u32>,
    pub conditions: Vec<Condition<'a>>,
    /// `PRCB`: child branch count and flags.
    pub root: Option<(u32, u32)>,
    /// `PNAM`: `Sandbox`, `Travel`, `Sleep`, `Eat`, `Follow`, `Wait`, ...
    pub procedure: Option<Cow<'a, str>>,
    /// `FNAM`.
    pub flags: Option<u32>,
    /// `PKC2`: the data inputs the procedure reads.
    pub inputs: Vec<u8>,
    /// `PFOR`/`PFO2`: the interrupt flags it overrides.
    pub interrupts: InterruptOverride,
}

/// One data input definition of a template.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InputDefinition<'a> {
    pub index: u8,
    pub name: Option<Cow<'a, str>>,
    pub flags: Option<u32>,
}

/// An `On Begin` / `On End` / `On Change` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackageEvent {
    /// `INAM`: idle to play.
    pub idle: Option<FormRef>,
    /// `TNAM`: topic.
    pub topic: Option<FormRef>,
}

/// Where in the record the decoder is (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Header,
    Values,
    Tree,
    Inputs,
    OnBegin,
    OnEnd,
    OnChange,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pack<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub general: Option<PackageData>,
    pub schedule: Option<PackageSchedule>,
    /// Conditions on the package (before `PKCU`).
    pub conditions: Vec<Condition<'a>>,
    /// `QNAM`: owner quest.
    pub owner_quest: Option<FormRef>,
    /// `CNAM` before `PKCU`: combat style.
    pub combat_style: Option<FormRef>,
    pub template: Option<TemplateRef>,
    /// Data input values, in order.
    pub inputs: Vec<PackageInput<'a>>,
    /// `UNAM` before `XNAM`: the data input index of each value.
    pub input_indexes: Vec<u8>,
    /// `XNAM` marker.
    pub marker: Option<u8>,
    /// Procedure tree (templates).
    pub branches: Vec<Branch<'a>>,
    /// Data input definitions (templates).
    pub definitions: Vec<InputDefinition<'a>>,
    pub on_begin: Option<PackageEvent>,
    pub on_end: Option<PackageEvent>,
    pub on_change: Option<PackageEvent>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Pack<'_> {
    /// The `index`-th value of `kind` (e.g. the first `Location`).
    pub fn input_of_kind(&self, kind: &str, index: usize) -> Option<&InputValue<'_>> {
        self.inputs
            .iter()
            .filter(|i| i.kind.eq_ignore_ascii_case(kind))
            .nth(index)
            .map(|i| &i.value)
    }

    /// Whether this is a template (its procedures are in [`Pack::branches`]).
    pub fn is_template(&self) -> bool {
        self.general
            .is_some_and(|g| g.kind == PACKAGE_TYPE_TEMPLATE)
    }

    /// The procedures of the tree, in order.
    pub fn procedures(&self) -> impl Iterator<Item = &str> {
        self.branches.iter().filter_map(|b| b.procedure.as_deref())
    }
}

fn decode_general(d: &[u8]) -> Result<PackageData, ErrorKind> {
    parse(d, |c| {
        Ok(PackageData {
            flags: c.u32()?,
            kind: c.u8()?,
            interrupt_override: c.u8()?,
            preferred_speed: c.u8()?,
            unknown1: c.u8()?,
            interrupt_flags: c.u16()?,
            unknown2: c.u16()?,
        })
    })
}

/// `PFOR` (12 bytes) or `PFO2` (16): the general flags set and cleared,
/// then the interrupt flags, and in `PFO2` a speed and padding.
fn decode_override(d: &[u8], speed: bool) -> Result<InterruptOverride, ErrorKind> {
    parse(d, |c| {
        c.u32()?;
        c.u32()?;
        let o = InterruptOverride {
            set: c.u16()?,
            clear: c.u16()?,
        };
        if speed {
            c.bytes(4)?;
        }
        Ok(o)
    })
}

fn decode_schedule(d: &[u8]) -> Result<PackageSchedule, ErrorKind> {
    parse(d, |c| {
        let month = c.i8()?;
        let day_of_week = c.i8()?;
        let date = c.u8()?;
        let hour = c.i8()?;
        let minute = c.i8()?;
        let mut unused = [0; 3];
        unused.copy_from_slice(c.bytes(3)?);
        Ok(PackageSchedule {
            month,
            day_of_week,
            date,
            hour,
            minute,
            unused,
            duration: c.i32()?,
        })
    })
}

/// The value subrecord after an `ANAM` type, by the type's name.
fn decode_value<'a>(kind: &str, sig: &[u8; 4], d: &'a [u8]) -> Result<InputValue<'a>, ErrorKind> {
    Ok(match (sig, kind) {
        (b"PLDT", _) => InputValue::Location(parse(d, |c| {
            Ok(PackageLocation {
                kind: c.i32()?,
                target: c.u32()?,
                radius: c.i32()?,
            })
        })?),
        (b"PTDA", _) => InputValue::Target(parse(d, |c| {
            Ok(PackageTarget {
                kind: c.i32()?,
                target: c.u32()?,
                count: c.i32()?,
            })
        })?),
        (b"CNAM", "Bool") if d.len() == 1 => InputValue::Bool(d[0] != 0),
        (b"CNAM", "Int") => InputValue::Int(parse(d, |c| c.i32())?),
        (b"CNAM", "Float") => InputValue::Float(parse(d, |c| c.f32())?),
        _ => InputValue::Other(Subrecord {
            signature: sky_esp::Signature(*sig),
            data: d,
        }),
    })
}

fn event_field(e: &mut Option<PackageEvent>, sig: &[u8; 4], d: &[u8]) -> Result<bool, ErrorKind> {
    let ev = e.get_or_insert_with(PackageEvent::default);
    match sig {
        b"INAM" => ev.idle = Some(parse(d, |c| c.form())?),
        b"TNAM" => ev.topic = Some(parse(d, |c| c.form())?),
        _ => return Ok(false),
    }
    Ok(true)
}

impl<'a> RecordView<'a> for Pack<'a> {
    const SIGNATURE: [u8; 4] = *b"PACK";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        let mut sec = Section::Header;
        decode_with!(Pack, b"PACK", body, v, |sig, d| {
            match (sig, sec) {
                (b"POBA", _) => {
                    sec = Section::OnBegin;
                    v.on_begin = Some(PackageEvent::default());
                }
                (b"POEA", _) => {
                    sec = Section::OnEnd;
                    v.on_end = Some(PackageEvent::default());
                }
                (b"POCA", _) => {
                    sec = Section::OnChange;
                    v.on_change = Some(PackageEvent::default());
                }
                // The owner quest follows the events in the masters.
                (b"QNAM", _) => v.owner_quest = Some(parse(d, |c| c.form())?),
                (_, Section::OnBegin) => return event_field(&mut v.on_begin, sig, d),
                (_, Section::OnEnd) => return event_field(&mut v.on_end, sig, d),
                (_, Section::OnChange) => return event_field(&mut v.on_change, sig, d),
                (b"EDID", _) => v.edid = text(d),
                (b"PKDT", _) => v.general = Some(decode_general(d)?),
                (b"PSDT", _) => v.schedule = Some(decode_schedule(d)?),
                (b"CTDA" | b"CIS1" | b"CIS2", Section::Header) => {
                    return condition_field(&mut v.conditions, sig, d);
                }
                (b"CNAM", Section::Header) => v.combat_style = Some(parse(d, |c| c.form())?),
                (b"PKCU", _) => {
                    sec = Section::Values;
                    v.template = Some(parse(d, |c| {
                        Ok(TemplateRef {
                            input_count: c.u32()?,
                            template: c.form()?,
                            version: c.u32()?,
                        })
                    })?);
                }
                (b"ANAM", Section::Values) => v.inputs.push(PackageInput {
                    kind: text(d),
                    value: InputValue::None,
                }),
                (b"UNAM", Section::Values) => v.input_indexes.push(parse(d, |c| c.u8())?),
                (b"XNAM", _) => {
                    sec = Section::Tree;
                    v.marker = Some(parse(d, |c| c.u8())?);
                }
                (_, Section::Values) => {
                    let Some(last) = v.inputs.last_mut() else {
                        return Ok(false);
                    };
                    if last.value != InputValue::None {
                        return Ok(false);
                    }
                    last.value = decode_value(&last.kind, sig, d)?;
                }
                (b"ANAM", Section::Tree) => v.branches.push(Branch {
                    kind: text(d),
                    ..Branch::default()
                }),
                (b"UNAM", Section::Tree | Section::Inputs) => {
                    sec = Section::Inputs;
                    v.definitions.push(InputDefinition {
                        index: parse(d, |c| c.u8())?,
                        ..InputDefinition::default()
                    });
                }
                (_, Section::Tree) => {
                    let Some(b) = v.branches.last_mut() else {
                        return Ok(false);
                    };
                    match sig {
                        b"CITC" => b.condition_count = Some(parse(d, |c| c.u32())?),
                        b"CTDA" | b"CIS1" | b"CIS2" => {
                            return condition_field(&mut b.conditions, sig, d);
                        }
                        b"PRCB" => b.root = Some(parse(d, |c| Ok((c.u32()?, c.u32()?)))?),
                        b"PNAM" => b.procedure = Some(text(d)),
                        b"FNAM" => b.flags = Some(parse(d, |c| c.u32())?),
                        b"PKC2" => b.inputs.push(parse(d, |c| c.u8())?),
                        b"PFOR" => b.interrupts = decode_override(d, false)?,
                        b"PFO2" => b.interrupts = decode_override(d, true)?,
                        _ => return Ok(false),
                    }
                }
                (_, Section::Inputs) => {
                    let Some(def) = v.definitions.last_mut() else {
                        return Ok(false);
                    };
                    match sig {
                        b"BNAM" => def.name = Some(text(d)),
                        b"PNAM" => def.flags = Some(parse(d, |c| c.u32())?),
                        _ => return Ok(false),
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
