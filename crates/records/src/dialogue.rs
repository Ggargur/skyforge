//! Dialogue: topics (`DIAL`), responses (`INFO`), branches (`DLBR`) and
//! voice types (`VTYP`).
//!
//! Layouts from xEdit's TES5 definitions and UESP ("Skyrim Mod:Mod File
//! Format/DIAL", "/INFO", "/DLBR", "/VTYP"). `INFO` records live in the
//! topic-children group of their `DIAL`; the record itself does not name
//! its topic.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};
use crate::vmad::{FragmentKind, Vmad};

/// `DIAL` `DATA` category: player dialogue.
pub const CATEGORY_PLAYER: u8 = 0;
/// `DIAL` `DATA` category: favor (player commands to followers).
pub const CATEGORY_FAVOR: u8 = 1;
/// `DIAL` `DATA` category: scene.
pub const CATEGORY_SCENE: u8 = 2;
/// `DIAL` `DATA` category: combat.
pub const CATEGORY_COMBAT: u8 = 3;
/// `DIAL` `DATA` category: favors (the NPC's answers to favor commands).
pub const CATEGORY_FAVORS: u8 = 4;
/// `DIAL` `DATA` category: detection.
pub const CATEGORY_DETECTION: u8 = 5;
/// `DIAL` `DATA` category: service.
pub const CATEGORY_SERVICE: u8 = 6;
/// `DIAL` `DATA` category: miscellaneous (hello, goodbye, idle, ...).
pub const CATEGORY_MISC: u8 = 7;

/// `DIAL` `SNAM` subtype names the dialogue system looks for. The
/// `DATA` subtype number does not match xEdit's enumeration consistently
/// in vanilla (e.g. both 20 and 26 carry `ATCK`), so `SNAM` is the one
/// to trust.
pub const SUBTYPE_CUSTOM: [u8; 4] = *b"CUST";
pub const SUBTYPE_FORCE_GREET: [u8; 4] = *b"PFGT";
pub const SUBTYPE_RUMORS: [u8; 4] = *b"RUMO";
pub const SUBTYPE_SCENE: [u8; 4] = *b"SCEN";
pub const SUBTYPE_GOODBYE: [u8; 4] = *b"GBYE";
pub const SUBTYPE_HELLO: [u8; 4] = *b"HELO";
pub const SUBTYPE_IDLE: [u8; 4] = *b"IDLE";
/// Combat: the actor attacks (`ATCK`), taunts (`TAUT`), goes from normal
/// to combat (`NOTC`) and back (`COTN`).
pub const SUBTYPE_ATTACK: [u8; 4] = *b"ATCK";
pub const SUBTYPE_TAUNT: [u8; 4] = *b"TAUT";
pub const SUBTYPE_TO_COMBAT: [u8; 4] = *b"NOTC";
pub const SUBTYPE_BACK_TO_NORMAL: [u8; 4] = *b"COTN";
/// Combat barks of events (the names are the game settings'
/// `sTopicSubtypeTextCombat...`): the actor is hit (`HIT_`), blocks
/// (`BLOC`), power attacks (`POAT`), is put down bleeding out (`BLED`) or
/// dies (`DETH`).
pub const SUBTYPE_HIT: [u8; 4] = *b"HIT_";
pub const SUBTYPE_BLOCK: [u8; 4] = *b"BLOC";
pub const SUBTYPE_POWER_ATTACK: [u8; 4] = *b"POAT";
pub const SUBTYPE_BLEEDOUT: [u8; 4] = *b"BLED";
pub const SUBTYPE_DEATH: [u8; 4] = *b"DETH";
/// The actor bashes (`BASH`) or runs from the fight (`FLEE`).
pub const SUBTYPE_BASH: [u8; 4] = *b"BASH";
pub const SUBTYPE_FLEE: [u8; 4] = *b"FLEE";
/// Detection (category 5): what an actor says as it notices the player
/// or loses it. From normal to alert (`NOTA`), alert idle (`ALIL`), alert
/// to combat (`ALTC`), alert to normal (`ALTN`), combat to lost (`COLO`),
/// lost idle (`LOIL`), lost to combat (`LOTC`) and lost to normal
/// (`LOTN`).
pub const SUBTYPE_NORMAL_TO_ALERT: [u8; 4] = *b"NOTA";
pub const SUBTYPE_ALERT_IDLE: [u8; 4] = *b"ALIL";
pub const SUBTYPE_ALERT_TO_COMBAT: [u8; 4] = *b"ALTC";
pub const SUBTYPE_ALERT_TO_NORMAL: [u8; 4] = *b"ALTN";
pub const SUBTYPE_COMBAT_TO_LOST: [u8; 4] = *b"COLO";
pub const SUBTYPE_LOST_IDLE: [u8; 4] = *b"LOIL";
pub const SUBTYPE_LOST_TO_COMBAT: [u8; 4] = *b"LOTC";
pub const SUBTYPE_LOST_TO_NORMAL: [u8; 4] = *b"LOTN";
/// What a witness says of a crime of the player: it saw it steal
/// (`STEA`), assault (`ASSA`), murder (`MURD`), trespass (`TRES`) or be
/// caught pickpocketing (`PICC`).
pub const SUBTYPE_STEAL: [u8; 4] = *b"STEA";
pub const SUBTYPE_ASSAULT: [u8; 4] = *b"ASSA";
pub const SUBTYPE_MURDER: [u8; 4] = *b"MURD";
pub const SUBTYPE_TRESPASS: [u8; 4] = *b"TRES";
pub const SUBTYPE_PICKPOCKET: [u8; 4] = *b"PICC";
/// The "NC" variants of the crime lines, for what would be a crime and
/// costs the player no bounty: assault (`ASNC`), murder (`MUNC`), stealing
/// from (`STFN`), trespassing against (`TRAN`) and pickpocketing
/// (`PICN`). What "NC" stands for is not documented (`TODO(unverified)`
/// in `sky_runtime::barks`).
pub const SUBTYPE_ASSAULT_NC: [u8; 4] = *b"ASNC";
pub const SUBTYPE_MURDER_NC: [u8; 4] = *b"MUNC";
pub const SUBTYPE_STEAL_NC: [u8; 4] = *b"STFN";
pub const SUBTYPE_TRESPASS_NC: [u8; 4] = *b"TRAN";
pub const SUBTYPE_PICKPOCKET_NC: [u8; 4] = *b"PICN";
/// The words of a shout (CK wiki "Combat Tab").
pub const SUBTYPE_VOICE_START_SHORT: [u8; 4] = *b"VPSS";
pub const SUBTYPE_VOICE_START_LONG: [u8; 4] = *b"VPSL";
pub const SUBTYPE_VOICE_END_SHORT: [u8; 4] = *b"VPES";
pub const SUBTYPE_VOICE_END_LONG: [u8; 4] = *b"VPEL";
/// Remarks on what the player does (CK wiki "Misc Tab").
pub const SUBTYPE_PLAYER_SHOUT: [u8; 4] = *b"PCSH";
pub const SUBTYPE_BUMP: [u8; 4] = *b"ACAC";
pub const SUBTYPE_DRAWN_BOW: [u8; 4] = *b"PIRN";
pub const SUBTYPE_SWING: [u8; 4] = *b"SWMW";
pub const SUBTYPE_SHOOT_BOW: [u8; 4] = *b"FIWE";
/// About a corpse seen ([`SUBTYPE_PLAYER_SHOUT`]'s page).
pub const SUBTYPE_NOTICE_CORPSE: [u8; 4] = *b"NOTI";
/// Shared infos: responses other topics reuse through `INFO` `DNAM`.
pub const SUBTYPE_SHARED_INFO: [u8; 4] = *b"IDAT";

/// `INFO` `ENAM` response flags (xEdit).
pub const INFO_GOODBYE: u16 = 0x0001;
pub const INFO_RANDOM: u16 = 0x0002;
pub const INFO_SAY_ONCE: u16 = 0x0004;
pub const INFO_REQUIRES_PLAYER_ACTIVATION: u16 = 0x0008;
pub const INFO_REFUSAL: u16 = 0x0010;
pub const INFO_RANDOM_END: u16 = 0x0020;
pub const INFO_INVISIBLE_CONTINUE: u16 = 0x0040;
pub const INFO_WALK_AWAY: u16 = 0x0080;
pub const INFO_WALK_AWAY_INVISIBLE: u16 = 0x0100;
pub const INFO_FORCE_SUBTITLE: u16 = 0x0200;
pub const INFO_CAN_MOVE_WHILE_GREETING: u16 = 0x0400;
pub const INFO_NO_LIP_FILE: u16 = 0x0800;
pub const INFO_REQUIRES_POST_PROCESSING: u16 = 0x1000;
pub const INFO_AUDIO_OUTPUT_OVERRIDE: u16 = 0x2000;
pub const INFO_SPENDS_FAVOR_POINTS: u16 = 0x4000;

/// `DLBR` `DNAM` flags.
pub const BRANCH_TOP_LEVEL: u32 = 0x1;
pub const BRANCH_BLOCKING: u32 = 0x2;
pub const BRANCH_EXCLUSIVE: u32 = 0x4;

/// `VTYP` `DNAM` flags.
pub const VOICE_ALLOW_DEFAULT_DIALOG: u8 = 0x1;
pub const VOICE_FEMALE: u8 = 0x2;

/// `DIAL` `DATA` (4 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TopicData {
    /// "Do all before repeating".
    pub do_all_before_repeating: bool,
    pub category: u8,
    /// Kept as read; see [`SUBTYPE_HELLO`] for why `SNAM` is used instead.
    pub subtype: u16,
}

/// A dialogue topic.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dial<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// The player's line in the topic list (`.STRINGS`).
    pub full: Option<LString<'a>>,
    /// `PNAM` priority (50 by default).
    pub priority: Option<f32>,
    /// `BNAM`: the branch this topic belongs to.
    pub branch: Option<FormRef>,
    /// `QNAM`: the owning quest.
    pub quest: Option<FormRef>,
    pub data: Option<TopicData>,
    /// `SNAM`: the subtype as four characters (`HELO`, `CUST`, ...).
    pub subtype_name: Option<[u8; 4]>,
    /// `TIFC`: number of `INFO` records (as written by the CK).
    pub info_count: Option<u32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Dial<'_> {
    /// Priority, 50 when absent.
    pub fn priority(&self) -> f32 {
        self.priority.unwrap_or(50.0)
    }
    /// The `SNAM` subtype name, `CUST` when absent.
    pub fn subtype(&self) -> [u8; 4] {
        self.subtype_name.unwrap_or(SUBTYPE_CUSTOM)
    }
    pub fn category(&self) -> u8 {
        self.data.map_or(CATEGORY_PLAYER, |d| d.category)
    }
}

impl<'a> RecordView<'a> for Dial<'a> {
    const SIGNATURE: [u8; 4] = *b"DIAL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Dial, b"DIAL", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"PNAM" => v.priority = Some(parse(d, |c| c.f32())?),
                b"BNAM" => v.branch = Some(parse(d, |c| c.form())?),
                b"QNAM" => v.quest = Some(parse(d, |c| c.form())?),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(TopicData {
                            do_all_before_repeating: c.u8()? != 0,
                            category: c.u8()?,
                            subtype: c.u16()?,
                        })
                    })?)
                }
                b"SNAM" => v.subtype_name = Some(parse(d, |c| Ok(c.u32()?.to_le_bytes()))?),
                b"TIFC" => v.info_count = Some(parse(d, |c| c.u32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// One response line of an `INFO`: `TRDT` and what follows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Response<'a> {
    pub emotion_type: u32,
    pub emotion_value: u32,
    /// Response number (1-based); it names the voice file.
    pub number: u8,
    /// `TRDT` sound (`SNDR`), null for voiced lines.
    pub sound: FormRef,
    pub use_emotion_animation: bool,
    /// `NAM1`: the subtitle (`.ILSTRINGS`).
    pub text: Option<LString<'a>>,
    /// `NAM2`: script notes.
    pub notes: Cow<'a, str>,
    /// `SNAM`/`LNAM`: speaker and listener idles.
    pub speaker_idle: Option<FormRef>,
    pub listener_idle: Option<FormRef>,
}

/// A dialogue response.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// Begin/end fragments (`TIF__` scripts).
    pub vmad: Option<Vmad<'a>>,
    /// `ENAM` flags ([`INFO_GOODBYE`] and friends).
    pub flags: u16,
    /// `ENAM` reset hours, stored as `hours * 2730` (xEdit).
    pub reset_raw: u16,
    /// The reset time of the older layout (`DATA`), in days.
    pub old_reset_days: f32,
    /// `TPIC`: previous topic.
    pub previous_topic: Option<FormRef>,
    /// `PNAM`: the `INFO` above this one in its topic (null for the first).
    pub previous: Option<FormRef>,
    /// `CNAM`: favor level.
    pub favor_level: Option<u8>,
    /// `TCLT`: the topics the player may choose next.
    pub links: Vec<FormRef>,
    /// `DNAM`: the shared `INFO` whose responses (voice files) are used.
    pub shared: Option<FormRef>,
    pub responses: Vec<Response<'a>>,
    pub conditions: Vec<Condition<'a>>,
    /// `RNAM`: overrides the topic text in the player's list.
    pub prompt: Option<LString<'a>>,
    /// `ANAM`: speaker (an `NPC_`).
    pub speaker: Option<FormRef>,
    /// `TWAT`: walk-away topic.
    pub walk_away_topic: Option<FormRef>,
    /// `ONAM`: audio output override (`SOPM`).
    pub audio_output: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Info<'_> {
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
    pub fn is_goodbye(&self) -> bool {
        self.has(INFO_GOODBYE)
    }
    pub fn is_random(&self) -> bool {
        self.has(INFO_RANDOM)
    }
    pub fn is_random_end(&self) -> bool {
        self.has(INFO_RANDOM_END)
    }
    pub fn is_say_once(&self) -> bool {
        self.has(INFO_SAY_ONCE)
    }
    /// The reset time in game hours (0: none).
    pub fn reset_hours(&self) -> f32 {
        let old = self.old_reset_days * 24.0;
        if old.is_finite() && old > 0.0 {
            return old;
        }
        f32::from(self.reset_raw) / 2730.0
    }
}

impl<'a> RecordView<'a> for Info<'a> {
    const SIGNATURE: [u8; 4] = *b"INFO";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Info, b"INFO", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"VMAD" => v.vmad = Some(Vmad::decode(d, FragmentKind::Info)?),
                b"ENAM" => {
                    let (flags, reset) = parse(d, |c| Ok((c.u16()?, c.u16()?)))?;
                    v.flags = flags;
                    v.reset_raw = reset;
                }
                b"TPIC" => v.previous_topic = Some(parse(d, |c| c.form())?),
                b"PNAM" => v.previous = Some(parse(d, |c| c.form())?),
                b"CNAM" => v.favor_level = Some(parse(d, |c| c.u8())?),
                b"TCLT" => v.links.push(parse(d, |c| c.form())?),
                b"DNAM" => v.shared = Some(parse(d, |c| c.form())?),
                b"TRDT" => {
                    check_size(d, &[24])?;
                    v.responses.push(parse(d, |c| {
                        let emotion_type = c.u32()?;
                        let emotion_value = c.u32()?;
                        c.skip(4)?;
                        let number = c.u8()?;
                        c.skip(3)?;
                        let sound = c.form()?;
                        let use_emotion_animation = c.u8()? != 0;
                        c.skip(3)?;
                        Ok(Response {
                            emotion_type,
                            emotion_value,
                            number,
                            sound,
                            use_emotion_animation,
                            ..Default::default()
                        })
                    })?);
                }
                b"NAM1" | b"NAM2" | b"NAM3" | b"SNAM" | b"LNAM" => {
                    let Some(r) = v.responses.last_mut() else {
                        return Ok(false);
                    };
                    match sig {
                        b"NAM1" => r.text = Some(decode_lstring(d, loc, StringTable::IlStrings)?),
                        b"NAM2" => r.notes = text(d),
                        b"SNAM" => r.speaker_idle = Some(parse(d, |c| c.form())?),
                        b"LNAM" => r.listener_idle = Some(parse(d, |c| c.form())?),
                        _ => {}
                    }
                }
                b"RNAM" => v.prompt = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"ANAM" => v.speaker = Some(parse(d, |c| c.form())?),
                b"TWAT" => v.walk_away_topic = Some(parse(d, |c| c.form())?),
                b"ONAM" => v.audio_output = Some(parse(d, |c| c.form())?),
                // Record versions up to 31 keep the flags and the reset
                // time here, not in `ENAM` (UESP "Skyrim Mod:Mod File
                // Format/INFO", which gives the two as exclusive).
                b"DATA" if d.len() == 8 => {
                    let (flags, days) = parse(d, |c| {
                        c.skip(2)?;
                        Ok((c.u16()?, c.f32()?))
                    })?;
                    v.flags = flags;
                    v.old_reset_days = days;
                }
                // Leftovers of earlier CK versions (xEdit): kept raw only.
                b"DATA" | b"SCHR" | b"QNAM" | b"NEXT" => {}
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

/// A dialogue branch: a starting topic shown in the player's list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dlbr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub quest: Option<FormRef>,
    /// `TNAM`: 0 player, 1 favor.
    pub category: Option<u32>,
    /// `DNAM` ([`BRANCH_TOP_LEVEL`] and friends).
    pub flags: u32,
    /// `SNAM`: the starting topic.
    pub start: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Dlbr<'_> {
    pub fn is_top_level(&self) -> bool {
        self.flags & BRANCH_TOP_LEVEL != 0
    }
    pub fn is_blocking(&self) -> bool {
        self.flags & BRANCH_BLOCKING != 0
    }
    pub fn is_exclusive(&self) -> bool {
        self.flags & BRANCH_EXCLUSIVE != 0
    }
}

impl<'a> RecordView<'a> for Dlbr<'a> {
    const SIGNATURE: [u8; 4] = *b"DLBR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Dlbr, b"DLBR", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"QNAM" => v.quest = Some(parse(d, |c| c.form())?),
                b"TNAM" => v.category = Some(parse(d, |c| c.u32())?),
                b"DNAM" => v.flags = parse(d, |c| c.u32())?,
                b"SNAM" => v.start = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// A voice type: its EditorID names the voice folder.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Vtyp<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub flags: u8,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Vtyp<'_> {
    pub fn is_female(&self) -> bool {
        self.flags & VOICE_FEMALE != 0
    }
}

impl<'a> RecordView<'a> for Vtyp<'a> {
    const SIGNATURE: [u8; 4] = *b"VTYP";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Vtyp, b"VTYP", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DNAM" => v.flags = parse(d, |c| c.u8())?,
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
