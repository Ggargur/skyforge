//! `QUST`: quest header, stages with log entries, objectives and aliases.
//!
//! Layout from UESP ("Skyrim Mod:Mod File Format/QUST") and xEdit's TES5
//! definitions. Subrecords are read in file order with a small state
//! machine, because `FNAM` and `NNAM` mean different things in the
//! objective, alias and trailing sections.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};
use crate::vmad::{FragmentKind, Vmad};

/// `DNAM` flags (xEdit): start game enabled.
pub const QUEST_START_GAME_ENABLED: u16 = 0x0001;
pub const QUEST_ALLOW_REPEATED_STAGES: u16 = 0x0008;
pub const QUEST_RUN_ONCE: u16 = 0x0100;

/// `INDX` stage flags (xEdit).
pub const STAGE_START_UP: u8 = 0x02;
pub const STAGE_SHUT_DOWN: u8 = 0x04;

/// `QSDT` log entry flags.
pub const LOG_COMPLETE_QUEST: u8 = 0x01;
pub const LOG_FAIL_QUEST: u8 = 0x02;

/// Reference alias `FNAM` flags (xEdit; location aliases share the low
/// ones).
pub const ALIAS_RESERVES: u32 = 0x0001;
pub const ALIAS_OPTIONAL: u32 = 0x0002;
pub const ALIAS_QUEST_OBJECT: u32 = 0x0004;
pub const ALIAS_ALLOW_REUSE_IN_QUEST: u32 = 0x0008;
pub const ALIAS_ALLOW_DEAD: u32 = 0x0010;
pub const ALIAS_MATCHING_IN_LOADED_AREA: u32 = 0x0020;
pub const ALIAS_ESSENTIAL: u32 = 0x0040;
pub const ALIAS_ALLOW_DISABLED: u32 = 0x0080;
pub const ALIAS_ALLOW_RESERVED: u32 = 0x0200;
pub const ALIAS_PROTECTED: u32 = 0x0400;
pub const ALIAS_FORCED_BY_ALIASES: u32 = 0x0800;
pub const ALIAS_ALLOW_DESTROYED: u32 = 0x1000;
pub const ALIAS_MATCHING_CLOSEST: u32 = 0x2000;
pub const ALIAS_INITIALLY_DISABLED: u32 = 0x8000;
/// Location aliases: allow a cleared location.
pub const ALIAS_ALLOW_CLEARED: u32 = 0x1_0000;

/// `DNAM` (12 bytes in SSE): flags, priority, an unknown byte, an unknown
/// `u32` and the quest type. Shorter variants keep what is present.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuestData {
    pub flags: u16,
    pub priority: u8,
    pub unknown: u8,
    pub unknown2: Option<u32>,
    pub quest_type: u32,
}

impl QuestData {
    pub fn start_game_enabled(&self) -> bool {
        self.flags & QUEST_START_GAME_ENABLED != 0
    }
    pub fn allow_repeated_stages(&self) -> bool {
        self.flags & QUEST_ALLOW_REPEATED_STAGES != 0
    }
    pub fn run_once(&self) -> bool {
        self.flags & QUEST_RUN_ONCE != 0
    }
}

/// One log entry of a stage (`QSDT` and what follows it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LogEntry<'a> {
    pub flags: u8,
    /// `CTDA` (with `CIS1`/`CIS2`) conditions, in file order.
    pub conditions: Vec<Condition<'a>>,
    /// `NAM0`: quest to start next.
    pub next_quest: Option<FormRef>,
    /// `CNAM`: the journal's text for the entry.
    pub text: Option<LString<'a>>,
}

impl LogEntry<'_> {
    pub fn completes_quest(&self) -> bool {
        self.flags & LOG_COMPLETE_QUEST != 0
    }
    pub fn fails_quest(&self) -> bool {
        self.flags & LOG_FAIL_QUEST != 0
    }
}

/// A stage (`INDX`: stage `u16`, flags `u8`, unknown `u8`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestStage<'a> {
    pub index: u16,
    pub flags: u8,
    pub unknown: u8,
    pub log_entries: Vec<LogEntry<'a>>,
}

impl QuestStage<'_> {
    pub fn is_start_up(&self) -> bool {
        self.flags & STAGE_START_UP != 0
    }
    pub fn is_shut_down(&self) -> bool {
        self.flags & STAGE_SHUT_DOWN != 0
    }
}

/// `QSTA` flag: the compass marker ignores locks (xEdit).
pub const TARGET_IGNORES_LOCKS: u8 = 0x01;

/// A target of an objective: `QSTA` (alias id `i32`, flags `u8`, 3 unused
/// bytes; xEdit) and the `CTDA`s after it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestTarget<'a> {
    pub alias: i32,
    pub flags: u8,
    pub conditions: Vec<Condition<'a>>,
}

/// An objective (`QOBJ` index, `FNAM` flags, `NNAM` display text, the
/// targets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestObjective<'a> {
    pub index: u16,
    pub flags: u32,
    pub text: Option<LString<'a>>,
    pub targets: Vec<QuestTarget<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AliasKind {
    /// `ALST`.
    #[default]
    Reference,
    /// `ALLS`.
    Location,
}

/// A quest alias, from `ALST`/`ALLS` to `ALED`: its flags, the fields of
/// its fill type (see [`QuestAlias::fill`]) and its match conditions.
/// Keywords and the override package lists (`SPOR`, `OCOR`, `GWOR`, `ECOR`)
/// given to the filling reference stay in the raw subrecords.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestAlias<'a> {
    pub kind: AliasKind,
    pub id: u32,
    pub name: Cow<'a, str>,
    pub flags: Option<u32>,
    /// `ALFI`: force the filling reference into this alias too.
    pub force_into: Option<i32>,
    /// `ALFR`: forced reference.
    pub forced_ref: Option<FormRef>,
    /// `ALUA`: unique actor (an `NPC_`).
    pub unique_actor: Option<FormRef>,
    /// `ALFL`: forced location.
    pub forced_location: Option<FormRef>,
    /// `ALFA`: the location alias (reference aliases) or reference alias
    /// (location aliases) this one is filled from.
    pub from_alias: Option<i32>,
    /// `ALRT`: location ref type (location alias reference).
    pub ref_type: Option<FormRef>,
    /// `KNAM`: keyword (reference alias location).
    pub location_keyword: Option<FormRef>,
    /// `ALEQ`/`ALEA`: external alias.
    pub external_quest: Option<FormRef>,
    pub external_alias: Option<i32>,
    /// `ALCO`: object to create a reference of.
    pub create_object: Option<FormRef>,
    /// `ALCA`: alias to create at (`i16`) and `0x8000` for "in".
    pub create_at: Option<(i16, u16)>,
    /// `ALCL`: level of the created object (0 easy .. 3 very hard, 4 none).
    pub create_level: Option<u32>,
    /// `ALNA`/`ALNT`: find matching reference near an alias.
    pub near_alias: Option<i32>,
    pub near_type: Option<u32>,
    /// `ALFE`/`ALFD`: find matching from a story manager event.
    pub from_event: Option<u32>,
    pub event_data: Option<u32>,
    /// `ALFC`: factions a reference is in while the alias holds it.
    pub factions: Vec<FormRef>,
    /// `ALPC`: the AI packages of the actor the alias holds, in order.
    pub packages: Vec<FormRef>,
    /// `ALSP`: spells the actor the alias holds has while it holds it.
    pub spells: Vec<FormRef>,
    /// `CNTO`: items (or leveled lists) and their counts, added to the
    /// reference placed in the alias.
    pub items: Vec<(FormRef, i32)>,
    /// Match conditions.
    pub conditions: Vec<Condition<'a>>,
}

/// How an alias is filled, from the subrecords present (xEdit's fill type
/// union). An alias with none of them finds a matching reference or
/// location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasFillType {
    /// `ALFR`.
    Specific(FormRef),
    /// `ALUA`.
    UniqueActor(FormRef),
    /// `ALFL`.
    SpecificLocation(FormRef),
    /// `ALFA` + `ALRT` on a reference alias.
    LocationAliasRef {
        alias: i32,
        ref_type: Option<FormRef>,
    },
    /// `ALFA` + `KNAM` on a location alias.
    RefAliasLocation {
        alias: i32,
        keyword: Option<FormRef>,
    },
    /// `ALEQ` + `ALEA`.
    External { quest: FormRef, alias: i32 },
    /// `ALCO` + `ALCA` + `ALCL`.
    Create {
        object: FormRef,
        at_alias: i16,
        inside: bool,
        level: Option<u32>,
    },
    /// Find matching reference near an alias (`ALNA` + `ALNT`).
    NearAlias { alias: i32, near_type: Option<u32> },
    /// Find matching from a story manager event (`ALFE` + `ALFD`).
    FromEvent { event: u32, data: Option<u32> },
    /// Find matching reference (or location) by the match conditions.
    FindMatching,
}

impl QuestAlias<'_> {
    pub fn flags(&self) -> u32 {
        self.flags.unwrap_or(0)
    }
    pub fn is_optional(&self) -> bool {
        self.flags() & ALIAS_OPTIONAL != 0
    }
    pub fn matching_in_loaded_area(&self) -> bool {
        self.flags() & ALIAS_MATCHING_IN_LOADED_AREA != 0
    }
    pub fn matching_closest(&self) -> bool {
        self.flags() & ALIAS_MATCHING_CLOSEST != 0
    }

    /// The fill type, by the first fill subrecord present in xEdit's order.
    pub fn fill(&self) -> AliasFillType {
        if let Some(r) = self.forced_ref {
            return AliasFillType::Specific(r);
        }
        if let Some(n) = self.unique_actor {
            return AliasFillType::UniqueActor(n);
        }
        if let Some(l) = self.forced_location {
            return AliasFillType::SpecificLocation(l);
        }
        if let Some(alias) = self.from_alias {
            return match self.kind {
                AliasKind::Reference => AliasFillType::LocationAliasRef {
                    alias,
                    ref_type: self.ref_type,
                },
                AliasKind::Location => AliasFillType::RefAliasLocation {
                    alias,
                    keyword: self.location_keyword,
                },
            };
        }
        if let Some(quest) = self.external_quest {
            return AliasFillType::External {
                quest,
                alias: self.external_alias.unwrap_or(-1),
            };
        }
        if let Some(object) = self.create_object {
            let (at_alias, how) = self.create_at.unwrap_or((-1, 0));
            return AliasFillType::Create {
                object,
                at_alias,
                inside: how & 0x8000 != 0,
                level: self.create_level,
            };
        }
        if let Some(alias) = self.near_alias {
            return AliasFillType::NearAlias {
                alias,
                near_type: self.near_type,
            };
        }
        if let Some(event) = self.from_event {
            return AliasFillType::FromEvent {
                event,
                data: self.event_data,
            };
        }
        AliasFillType::FindMatching
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Qust<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub vmad: Option<Vmad<'a>>,
    pub data: Option<QuestData>,
    /// The quest's dialogue conditions: the header `CTDA`s before `NEXT`
    /// (the ones after it are the story manager's event conditions).
    pub dialogue_conditions: Vec<Condition<'a>>,
    /// The `CTDA`s after `NEXT` ("Story Manager Conditions", xEdit).
    pub story_conditions: Vec<Condition<'a>>,
    pub stages: Vec<QuestStage<'a>>,
    pub objectives: Vec<QuestObjective<'a>>,
    pub aliases: Vec<QuestAlias<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Header,
    Stage,
    Objective,
    Alias,
    /// After an alias's `ALED`.
    Tail,
}

fn quest_data(d: &[u8]) -> Result<QuestData, ErrorKind> {
    let mut c = Cursor::new(d);
    let flags = c.u16()?;
    let priority = c.u8()?;
    let unknown = c.u8()?;
    let (unknown2, quest_type) = match c.remaining() {
        8 => (Some(c.u32()?), c.u32()?),
        4 => (None, c.u32()?),
        _ => (None, 0),
    };
    c.done()?;
    Ok(QuestData {
        flags,
        priority,
        unknown,
        unknown2,
        quest_type,
    })
}

fn alias_field<'a>(a: &mut QuestAlias<'a>, sig: &[u8; 4], d: &'a [u8]) -> Result<bool, ErrorKind> {
    match sig {
        b"ALID" => a.name = text(d),
        b"FNAM" => a.flags = Some(parse(d, |c| c.u32())?),
        b"ALFR" => a.forced_ref = Some(parse(d, |c| c.form())?),
        b"ALUA" => a.unique_actor = Some(parse(d, |c| c.form())?),
        b"ALFL" => a.forced_location = Some(parse(d, |c| c.form())?),
        b"ALFI" => a.force_into = Some(parse(d, |c| c.i32())?),
        b"ALFA" => a.from_alias = Some(parse(d, |c| c.i32())?),
        b"ALRT" => a.ref_type = Some(parse(d, |c| c.form())?),
        b"KNAM" => a.location_keyword = Some(parse(d, |c| c.form())?),
        b"ALEQ" => a.external_quest = Some(parse(d, |c| c.form())?),
        b"ALEA" => a.external_alias = Some(parse(d, |c| c.i32())?),
        b"ALCO" => a.create_object = Some(parse(d, |c| c.form())?),
        b"ALCA" => a.create_at = Some(parse(d, |c| Ok((c.i16()?, c.u16()?)))?),
        b"ALCL" => a.create_level = Some(parse(d, |c| c.u32())?),
        b"ALNA" => a.near_alias = Some(parse(d, |c| c.i32())?),
        b"ALNT" => a.near_type = Some(parse(d, |c| c.u32())?),
        b"ALFE" => a.from_event = Some(parse(d, |c| c.u32())?),
        b"ALFD" => a.event_data = Some(parse(d, |c| c.u32())?),
        b"ALFC" => a.factions.push(parse(d, |c| c.form())?),
        b"ALPC" => a.packages.push(parse(d, |c| c.form())?),
        b"ALSP" => a.spells.push(parse(d, |c| c.form())?),
        b"CNTO" => a.items.push(parse(d, |c| Ok((c.form()?, c.i32()?)))?),
        _ => return condition_field(&mut a.conditions, sig, d),
    }
    Ok(true)
}

impl<'a> RecordView<'a> for Qust<'a> {
    const SIGNATURE: [u8; 4] = *b"QUST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        let mut sec = Section::Header;
        let mut after_next = false;
        decode_with!(Qust, b"QUST", body, v, |sig, d| {
            match (sig, sec) {
                (b"EDID", _) => v.edid = text(d),
                (b"VMAD", _) => v.vmad = Some(Vmad::decode(d, FragmentKind::Quest)?),
                (b"FULL", Section::Header) => {
                    v.full = Some(decode_lstring(d, loc, StringTable::Strings)?)
                }
                (b"DNAM", Section::Header) => v.data = Some(quest_data(d)?),
                (b"CTDA" | b"CIS1" | b"CIS2", Section::Header) if !after_next => {
                    return condition_field(&mut v.dialogue_conditions, sig, d);
                }
                (b"CTDA" | b"CIS1" | b"CIS2", Section::Header) => {
                    return condition_field(&mut v.story_conditions, sig, d);
                }
                (b"NEXT", Section::Header) => {
                    after_next = true;
                    return Ok(false);
                }
                (b"INDX", _) => {
                    sec = Section::Stage;
                    v.stages.push(parse(d, |c| {
                        Ok(QuestStage {
                            index: c.u16()?,
                            flags: c.u8()?,
                            unknown: c.u8()?,
                            log_entries: Vec::new(),
                        })
                    })?);
                }
                (b"QSDT", Section::Stage) => {
                    let flags = parse(d, |c| c.u8())?;
                    if let Some(s) = v.stages.last_mut() {
                        s.log_entries.push(LogEntry {
                            flags,
                            ..Default::default()
                        });
                    }
                }
                (b"CTDA" | b"CIS1" | b"CIS2", Section::Stage) => {
                    return match v.stages.last_mut().and_then(|s| s.log_entries.last_mut()) {
                        Some(e) => condition_field(&mut e.conditions, sig, d),
                        None => Ok(false),
                    };
                }
                (b"CNAM", Section::Stage) => {
                    let t = decode_lstring(d, loc, StringTable::DlStrings)?;
                    match v.stages.last_mut().and_then(|s| s.log_entries.last_mut()) {
                        Some(e) => e.text = Some(t),
                        None => return Ok(false),
                    }
                }
                (b"NAM0", Section::Stage) => {
                    let q = parse(d, |c| c.form())?;
                    if let Some(e) = v.stages.last_mut().and_then(|s| s.log_entries.last_mut()) {
                        e.next_quest = Some(q);
                    }
                }
                (b"QOBJ", _) => {
                    sec = Section::Objective;
                    v.objectives.push(QuestObjective {
                        index: parse(d, |c| c.u16())?,
                        ..Default::default()
                    });
                }
                (b"FNAM", Section::Objective) => {
                    let f = parse(d, |c| c.u32())?;
                    if let Some(o) = v.objectives.last_mut() {
                        o.flags = f;
                    }
                }
                (b"NNAM", Section::Objective) => {
                    let t = decode_lstring(d, loc, StringTable::Strings)?;
                    if let Some(o) = v.objectives.last_mut() {
                        o.text = Some(t);
                    }
                }
                (b"QSTA", Section::Objective) => {
                    let target = parse(d, |c| {
                        let (alias, flags) = (c.i32()?, c.u8()?);
                        c.bytes(3)?;
                        Ok(QuestTarget {
                            alias,
                            flags,
                            conditions: Vec::new(),
                        })
                    })?;
                    if let Some(o) = v.objectives.last_mut() {
                        o.targets.push(target);
                    }
                }
                (b"CTDA" | b"CIS1" | b"CIS2", Section::Objective) => {
                    let target = v.objectives.last_mut().and_then(|o| o.targets.last_mut());
                    return match target {
                        Some(t) => condition_field(&mut t.conditions, sig, d),
                        None => Ok(false),
                    };
                }
                (b"ALST" | b"ALLS", _) => {
                    sec = Section::Alias;
                    v.aliases.push(QuestAlias {
                        kind: if sig == b"ALST" {
                            AliasKind::Reference
                        } else {
                            AliasKind::Location
                        },
                        id: parse(d, |c| c.u32())?,
                        ..Default::default()
                    });
                }
                (b"ALED", Section::Alias) => {
                    sec = Section::Tail;
                    return Ok(false);
                }
                (_, Section::Alias) => {
                    return match v.aliases.last_mut() {
                        Some(a) => alias_field(a, sig, d),
                        None => Ok(false),
                    };
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
