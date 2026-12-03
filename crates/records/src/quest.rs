//! `QUST`: quest header, stages with log entries, objectives and aliases.
//!
//! Layout from UESP ("Skyrim Mod:Mod File Format/QUST") and xEdit's TES5
//! definitions. Subrecords are read in file order with a small state
//! machine, because `FNAM` and `NNAM` mean different things in the
//! objective, alias and trailing sections.

use std::borrow::Cow;

use sky_esp::Subrecord;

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

/// Alias `FNAM` flags.
pub const ALIAS_OPTIONAL: u32 = 0x0002;
pub const ALIAS_INITIALLY_DISABLED: u32 = 0x8000;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LogEntry {
    pub flags: u8,
    /// Number of `CTDA` conditions.
    pub conditions: u32,
    /// `NAM0`: quest to start next.
    pub next_quest: Option<FormRef>,
}

impl LogEntry {
    pub fn completes_quest(&self) -> bool {
        self.flags & LOG_COMPLETE_QUEST != 0
    }
    pub fn fails_quest(&self) -> bool {
        self.flags & LOG_FAIL_QUEST != 0
    }
}

/// A stage (`INDX`: stage `u16`, flags `u8`, unknown `u8`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestStage {
    pub index: u16,
    pub flags: u8,
    pub unknown: u8,
    pub log_entries: Vec<LogEntry>,
}

impl QuestStage {
    pub fn is_start_up(&self) -> bool {
        self.flags & STAGE_START_UP != 0
    }
    pub fn is_shut_down(&self) -> bool {
        self.flags & STAGE_SHUT_DOWN != 0
    }
}

/// An objective (`QOBJ` index, `FNAM` flags, `NNAM` display text).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestObjective<'a> {
    pub index: u16,
    pub flags: u32,
    pub text: Option<LString<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AliasKind {
    /// `ALST`.
    #[default]
    Reference,
    /// `ALLS`.
    Location,
}

/// A quest alias, from `ALST`/`ALLS` to `ALED`. Fill types other than a
/// forced reference, a unique actor and a forced location stay in the raw
/// subrecords.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestAlias<'a> {
    pub kind: AliasKind,
    pub id: u32,
    pub name: Cow<'a, str>,
    pub flags: Option<u32>,
    /// `ALFR`: forced reference.
    pub forced_ref: Option<FormRef>,
    /// `ALUA`: unique actor (an `NPC_`).
    pub unique_actor: Option<FormRef>,
    /// `ALFL`: forced location.
    pub forced_location: Option<FormRef>,
}

impl QuestAlias<'_> {
    pub fn is_optional(&self) -> bool {
        self.flags.unwrap_or(0) & ALIAS_OPTIONAL != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Qust<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub vmad: Option<Vmad<'a>>,
    pub data: Option<QuestData>,
    pub stages: Vec<QuestStage>,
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
        _ => return Ok(false),
    }
    Ok(true)
}

impl<'a> RecordView<'a> for Qust<'a> {
    const SIGNATURE: [u8; 4] = *b"QUST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        let mut sec = Section::Header;
        decode_with!(Qust, b"QUST", body, v, |sig, d| {
            match (sig, sec) {
                (b"EDID", _) => v.edid = text(d),
                (b"VMAD", _) => v.vmad = Some(Vmad::decode(d, FragmentKind::Quest)?),
                (b"FULL", Section::Header) => {
                    v.full = Some(decode_lstring(d, loc, StringTable::Strings)?)
                }
                (b"DNAM", Section::Header) => v.data = Some(quest_data(d)?),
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
                (b"CTDA", Section::Stage) => {
                    if let Some(e) = v.stages.last_mut().and_then(|s| s.log_entries.last_mut()) {
                        e.conditions += 1;
                    }
                    return Ok(false);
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
