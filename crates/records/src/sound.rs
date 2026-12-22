//! Typed views for sound records: sound markers (`SOUN`), descriptors
//! (`SNDR`), categories (`SNCT`), output models (`SOPM`), music types and
//! tracks (`MUSC`, `MUST`), acoustic spaces (`ASPC`) and reverbs
//! (`REVB`), regions (`REGN`, the sound, music and weather entries) and
//! footsteps (`FSTS`, `FSTP`, `IPDS`, `IPCT`, and the `MATT` material
//! types they name).
//!
//! Layouts follow xEdit's TES5 definitions and the UESP "Mod File Format"
//! pages; the sizes handled are the ones the five vanilla masters contain
//! (`tests/it/sound_data.rs` decodes and round-trips every record). Names
//! marked "guess" are not verified against the original's behaviour.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};
use crate::weather::WeatherChance;

// ------------------------------------------------------------------ SOUN

/// `SOUN`: a sound marker, placed to play a descriptor (ambient loops).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Soun<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    /// `SDSC`: the `SNDR` it plays.
    pub descriptor: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Soun<'a> {
    const SIGNATURE: [u8; 4] = *b"SOUN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Soun, b"SOUN", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"SDSC" => v.descriptor = Some(parse(d, |c| c.form())?),
                // FNAM and SNDD are leftovers the game ignores (xEdit).
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ SNDR

/// `SNDR` `CNAM` for a standard descriptor (the only type in vanilla).
pub const SNDR_STANDARD: u32 = 0x1EEF_540A;

/// `SNDR` `LNAM` looping byte.
pub const LOOP_NONE: u8 = 0;
pub const LOOP: u8 = 0x08;
pub const LOOP_ENVELOPE_FAST: u8 = 0x10;
pub const LOOP_ENVELOPE_SLOW: u8 = 0x20;

/// `SNDR` `BNAM`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SoundValues {
    /// Percent.
    pub frequency_shift: i8,
    /// Percent, either way.
    pub frequency_variance: i8,
    pub priority: u8,
    /// Decibels, either way.
    pub db_variance: u8,
    /// Decibels (stored ×100).
    pub static_attenuation_db: f32,
}

/// `SNDR`: a sound descriptor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sndr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `CNAM`: descriptor type hash ([`SNDR_STANDARD`]).
    pub kind: Option<u32>,
    /// `GNAM`: `SNCT` category.
    pub category: Option<FormRef>,
    /// `SNAM`: the descriptor this one replaces.
    pub alternate_for: Option<FormRef>,
    /// `ANAM`: sound files, one picked at random each play; stored as
    /// written (`Data\Sound\FX\...wav`; the file may be an `.xwm`).
    pub files: Vec<Cow<'a, str>>,
    /// `ONAM`: `SOPM` output model.
    pub output_model: Option<FormRef>,
    pub conditions: Vec<Condition<'a>>,
    /// `LNAM` byte 1: [`LOOP`] and the envelope variants.
    pub looping: Option<u8>,
    /// `LNAM` byte 3: rumble send value.
    pub rumble: Option<u8>,
    pub values: Option<SoundValues>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Sndr<'_> {
    pub fn is_looping(&self) -> bool {
        self.looping.is_some_and(|l| l != LOOP_NONE)
    }
}

impl<'a> RecordView<'a> for Sndr<'a> {
    const SIGNATURE: [u8; 4] = *b"SNDR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Sndr, b"SNDR", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"CNAM" => v.kind = Some(parse(d, |c| c.u32())?),
                b"GNAM" => v.category = Some(parse(d, |c| c.form())?),
                b"SNAM" => v.alternate_for = Some(parse(d, |c| c.form())?),
                b"ANAM" => v.files.push(text(d)),
                b"ONAM" => v.output_model = Some(parse(d, |c| c.form())?),
                b"LNAM" => {
                    let (looping, rumble) = parse(d, |c| {
                        c.skip(1)?;
                        let l = c.u8()?;
                        c.skip(1)?;
                        Ok((l, c.u8()?))
                    })?;
                    v.looping = Some(looping);
                    v.rumble = Some(rumble);
                }
                b"BNAM" => {
                    v.values = Some(parse(d, |c| {
                        Ok(SoundValues {
                            frequency_shift: c.i8()?,
                            frequency_variance: c.i8()?,
                            priority: c.u8()?,
                            db_variance: c.u8()?,
                            static_attenuation_db: f32::from(c.u16()?) / 100.0,
                        })
                    })?)
                }
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ SNCT

/// `SNCT` `FNAM` flags.
pub const SNCT_MUTE_WHEN_SUBMERGED: u32 = 0x1;
pub const SNCT_ON_MENU: u32 = 0x2;

/// `SNCT`: a sound category (a volume bus with a parent).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snct<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub flags: Option<u32>,
    /// `PNAM`: parent category.
    pub parent: Option<FormRef>,
    /// `VNAM`: static volume multiplier (0..=1, stored ×65535).
    pub volume: Option<f32>,
    /// `UNAM`: default menu slider value (0..=1).
    pub menu_default: Option<f32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Snct<'a> {
    const SIGNATURE: [u8; 4] = *b"SNCT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Snct, b"SNCT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"FNAM" => v.flags = Some(parse(d, |c| c.u32())?),
                b"PNAM" => v.parent = Some(parse(d, |c| c.form())?),
                b"VNAM" => v.volume = Some(f32::from(parse(d, |c| c.u16())?) / 65535.0),
                b"UNAM" => v.menu_default = Some(f32::from(parse(d, |c| c.u16())?) / 65535.0),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ SOPM

/// `SOPM` `NAM1` flags.
pub const SOPM_ATTENUATES: u8 = 0x1;
pub const SOPM_ALLOWS_RUMBLE: u8 = 0x2;

/// `SOPM` `MNAM`.
pub const SOPM_USES_HRTF: u32 = 0;
pub const SOPM_SPEAKER_OUTPUT: u32 = 1;

/// `SOPM` `ANAM`: distance attenuation.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SoundAttenuation {
    pub min_distance: f32,
    pub max_distance: f32,
    /// Five curve points, percent (vanilla: 100 falling to 0); guess: at
    /// evenly spaced distances from min to max.
    pub curve: [u8; 5],
}

/// `SOPM`: a sound output model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sopm<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `NAM1` byte 0 ([`SOPM_ATTENUATES`], [`SOPM_ALLOWS_RUMBLE`]).
    pub flags: Option<u8>,
    /// `NAM1` byte 3: reverb send, percent.
    pub reverb_send: Option<u8>,
    /// `MNAM` ([`SOPM_USES_HRTF`], [`SOPM_SPEAKER_OUTPUT`]).
    pub kind: Option<u32>,
    /// `ONAM`: speaker levels (L, R, C, LFE, RL, RR, BL, BR; percent) for
    /// a mono source, then a stereo source's left and right channels.
    pub speakers: Option<[[u8; 8]; 3]>,
    pub attenuation: Option<SoundAttenuation>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Sopm<'_> {
    /// Whether sounds of this model fade with distance.
    pub fn attenuates(&self) -> bool {
        self.flags.is_some_and(|f| f & SOPM_ATTENUATES != 0)
    }
}

impl<'a> RecordView<'a> for Sopm<'a> {
    const SIGNATURE: [u8; 4] = *b"SOPM";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Sopm, b"SOPM", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"NAM1" => {
                    let (f, r) = parse(d, |c| {
                        let f = c.u8()?;
                        c.skip(2)?;
                        Ok((f, c.u8()?))
                    })?;
                    v.flags = Some(f);
                    v.reverb_send = Some(r);
                }
                b"MNAM" => v.kind = Some(parse(d, |c| c.u32())?),
                b"ONAM" => {
                    check_size(d, &[24])?;
                    let mut s = [[0u8; 8]; 3];
                    for (i, b) in d.iter().enumerate() {
                        s[i / 8][i % 8] = *b;
                    }
                    v.speakers = Some(s);
                }
                b"ANAM" => {
                    v.attenuation = Some(parse(d, |c| {
                        c.skip(4)?;
                        let min_distance = c.f32()?;
                        let max_distance = c.f32()?;
                        let mut curve = [0u8; 5];
                        for x in &mut curve {
                            *x = c.u8()?;
                        }
                        c.skip(3)?;
                        Ok(SoundAttenuation {
                            min_distance,
                            max_distance,
                            curve,
                        })
                    })?)
                }
                // FNAM, CNAM and SNAM are leftovers (xEdit).
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ MUSC

/// `MUSC` `FNAM` flags.
pub const MUSC_PLAYS_ONE_SELECTION: u32 = 0x01;
pub const MUSC_ABRUPT_TRANSITION: u32 = 0x02;
pub const MUSC_CYCLE_TRACKS: u32 = 0x04;
pub const MUSC_MAINTAIN_TRACK_ORDER: u32 = 0x08;
pub const MUSC_DUCKS_CURRENT_TRACK: u32 = 0x20;
pub const MUSC_DOES_NOT_QUEUE: u32 = 0x40;

/// `MUSC`: a music type (a playlist of tracks with a priority).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Musc<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub flags: Option<u32>,
    /// `PNAM`: priority (lower wins; guess) and ducking in dB (×100).
    pub priority: Option<u16>,
    pub ducking_db: Option<f32>,
    /// `WNAM`: fade duration, seconds.
    pub fade: Option<f32>,
    /// `TNAM`: `MUST` tracks.
    pub tracks: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Musc<'a> {
    const SIGNATURE: [u8; 4] = *b"MUSC";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Musc, b"MUSC", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FNAM" => v.flags = Some(parse(d, |c| c.u32())?),
                b"PNAM" => {
                    let (p, duck) = parse(d, |c| Ok((c.u16()?, c.u16()?)))?;
                    v.priority = Some(p);
                    v.ducking_db = Some(f32::from(duck) / 100.0);
                }
                b"WNAM" => v.fade = Some(parse(d, |c| c.f32())?),
                b"TNAM" => v.tracks = decode_form_array(d)?,
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ MUST

/// `MUST` `CNAM` track types.
pub const MUST_PALETTE: u32 = 0x23F6_78C3;
pub const MUST_SINGLE: u32 = 0x6ED7_E048;
pub const MUST_SILENT: u32 = 0xA1A9_C4D5;

/// `MUST` `LNAM`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MusicLoop {
    pub begins: f32,
    pub ends: f32,
    pub count: u32,
}

/// `MUST`: a music track: one file, a silence, or a palette of tracks.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Must<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `CNAM` ([`MUST_PALETTE`], [`MUST_SINGLE`], [`MUST_SILENT`]).
    pub kind: Option<u32>,
    /// `FLTV`: duration, seconds (silent tracks).
    pub duration: Option<f32>,
    /// `DNAM`: fade-out, seconds.
    pub fade_out: Option<f32>,
    /// `ANAM`: the track file, as stored (`Data\Music\...wav`; the file
    /// is an `.xwm`).
    pub file: Option<Cow<'a, str>>,
    /// `BNAM`: the finale file.
    pub finale: Option<Cow<'a, str>>,
    pub loop_data: Option<MusicLoop>,
    /// `FNAM`: cue points, seconds.
    pub cue_points: Vec<f32>,
    pub conditions: Vec<Condition<'a>>,
    /// `SNAM`: a palette's tracks.
    pub tracks: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Must<'a> {
    const SIGNATURE: [u8; 4] = *b"MUST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Must, b"MUST", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"CNAM" => v.kind = Some(parse(d, |c| c.u32())?),
                b"FLTV" => v.duration = Some(parse(d, |c| c.f32())?),
                b"DNAM" => v.fade_out = Some(parse(d, |c| c.f32())?),
                b"ANAM" => v.file = Some(text(d)),
                b"BNAM" => v.finale = Some(text(d)),
                b"LNAM" => {
                    v.loop_data = Some(parse(d, |c| {
                        Ok(MusicLoop {
                            begins: c.f32()?,
                            ends: c.f32()?,
                            count: c.u32()?,
                        })
                    })?)
                }
                b"FNAM" => {
                    if d.len() % 4 != 0 {
                        return Err(ErrorKind::Invalid("MUST FNAM is not whole floats"));
                    }
                    v.cue_points = d
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                }
                // The count of the conditions that follow (redundant).
                b"CITC" => {
                    parse(d, |c| c.u32())?;
                }
                b"SNAM" => v.tracks = decode_form_array(d)?,
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ ASPC

/// `ASPC`: an acoustic space (ambient loop and reverb), placed as a box
/// or set on a whole interior cell (`XCAS`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Aspc<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    /// `SNAM`: ambient loop (`SNDR`).
    pub ambient: Option<FormRef>,
    /// `RDAT`: use the sounds of this region (interiors).
    pub region: Option<FormRef>,
    /// `BNAM`: reverb (`REVB`).
    pub reverb: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Aspc<'a> {
    const SIGNATURE: [u8; 4] = *b"ASPC";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Aspc, b"ASPC", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"SNAM" => v.ambient = Some(parse(d, |c| c.form())?),
                b"RDAT" => v.region = Some(parse(d, |c| c.form())?),
                b"BNAM" => v.reverb = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ------------------------------------------------------------------ REGN

/// `REGN` `RDAT` entry types.
pub const REGION_OBJECTS: u32 = 2;
pub const REGION_WEATHER: u32 = 3;
pub const REGION_MAP: u32 = 4;
pub const REGION_LAND: u32 = 5;
pub const REGION_GRASS: u32 = 6;
pub const REGION_SOUND: u32 = 7;

/// `RDSA` sound flags: the weathers a sound plays in.
pub const REGION_SOUND_PLEASANT: u32 = 0x1;
pub const REGION_SOUND_CLOUDY: u32 = 0x2;
pub const REGION_SOUND_RAINY: u32 = 0x4;
pub const REGION_SOUND_SNOWY: u32 = 0x8;

/// One `RDSA` entry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RegionSound {
    /// `SNDR`.
    pub sound: FormRef,
    pub flags: u32,
    /// Chance (0..=1 in vanilla; guess: per check).
    pub chance: f32,
}

/// One region data entry (an `RDAT` and the fields after it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RegionData {
    /// [`REGION_SOUND`], [`REGION_WEATHER`], ...
    pub kind: u32,
    pub overrides: bool,
    pub priority: u8,
    /// `RDMO`: music type.
    pub music: Option<FormRef>,
    /// `RDSA`.
    pub sounds: Vec<RegionSound>,
    /// `RDWT`.
    pub weathers: Vec<WeatherChance>,
}

/// `REGN`: a region. Only the data entries are decoded (objects, grass,
/// map names and the area polygons stay raw).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Regn<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `WNAM`: worldspace.
    pub worldspace: Option<FormRef>,
    pub entries: Vec<RegionData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Regn<'_> {
    /// The sound entry, if any.
    pub fn sound(&self) -> Option<&RegionData> {
        self.entries.iter().find(|e| e.kind == REGION_SOUND)
    }
}

impl<'a> RecordView<'a> for Regn<'a> {
    const SIGNATURE: [u8; 4] = *b"REGN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Regn, b"REGN", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"WNAM" => v.worldspace = Some(parse(d, |c| c.form())?),
                b"RDAT" => {
                    v.entries.push(parse(d, |c| {
                        let kind = c.u32()?;
                        let overrides = c.u8()? != 0;
                        let priority = c.u8()?;
                        c.skip(2)?;
                        Ok(RegionData {
                            kind,
                            overrides,
                            priority,
                            ..Default::default()
                        })
                    })?);
                }
                b"RDMO" | b"RDSA" | b"RDWT" => {
                    let e = v
                        .entries
                        .last_mut()
                        .ok_or(ErrorKind::Invalid("region data before an RDAT"))?;
                    match sig {
                        b"RDMO" => e.music = Some(parse(d, |c| c.form())?),
                        b"RDSA" => {
                            e.sounds = parse(d, |c| {
                                let mut out = Vec::with_capacity(c.remaining() / 12);
                                while c.remaining() > 0 {
                                    out.push(RegionSound {
                                        sound: c.form()?,
                                        flags: c.u32()?,
                                        chance: c.f32()?,
                                    });
                                }
                                Ok(out)
                            })?
                        }
                        _ => {
                            e.weathers = parse(d, |c| {
                                let mut out = Vec::with_capacity(c.remaining() / 12);
                                while c.remaining() > 0 {
                                    out.push(WeatherChance {
                                        weather: c.form()?,
                                        chance: c.i32()?,
                                        global: c.form()?,
                                    });
                                }
                                Ok(out)
                            })?
                        }
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

// ----------------------------------------------------- footstep records

/// `FSTS`: a footstep set (the `FSTP`s of each gait).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fsts<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `XCNT` (walking, running, sprinting, sneaking, swimming) and `DATA`
    /// read with them; xEdit stores the lists in the reverse order
    /// (swimming first). Every `FSTP` of the set, in `DATA` order.
    pub counts: Option<[u32; 5]>,
    pub footsteps: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Fsts<'a> {
    const SIGNATURE: [u8; 4] = *b"FSTS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Fsts, b"FSTS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"XCNT" => {
                    v.counts = Some(parse(d, |c| {
                        Ok([c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?])
                    })?)
                }
                b"DATA" => v.footsteps = decode_form_array(d)?,
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `FSTP`: a footstep: the animation event tag it answers and the impact
/// data set it plays.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fstp<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `DATA`: `IPDS`.
    pub impacts: Option<FormRef>,
    /// `ANAM`: the animation event (`FootLeft`, ...).
    pub tag: Option<Cow<'a, str>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Fstp<'a> {
    const SIGNATURE: [u8; 4] = *b"FSTP";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Fstp, b"FSTP", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DATA" => v.impacts = Some(parse(d, |c| c.form())?),
                b"ANAM" => v.tag = Some(text(d)),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `IPDS`: impact data set: an impact per material.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ipds<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `PNAM`: (`MATT` material, `IPCT` impact).
    pub impacts: Vec<(FormRef, FormRef)>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ipds<'a> {
    const SIGNATURE: [u8; 4] = *b"IPDS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Ipds, b"IPDS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"PNAM" => v.impacts.push(parse(d, |c| Ok((c.form()?, c.form()?)))?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `IPCT` `DATA` `Effect - Orientation`: how the impact's effect and
/// decal face (xEdit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImpactOrientation {
    /// Along the hit surface's normal.
    #[default]
    SurfaceNormal,
    /// Along the projectile's (or blow's) direction.
    ProjectileVector,
    /// Along the direction reflected off the surface.
    ProjectileReflection,
    Other(u32),
}

impl ImpactOrientation {
    pub fn from_raw(v: u32) -> ImpactOrientation {
        match v {
            0 => ImpactOrientation::SurfaceNormal,
            1 => ImpactOrientation::ProjectileVector,
            2 => ImpactOrientation::ProjectileReflection,
            n => ImpactOrientation::Other(n),
        }
    }
}

/// `IPCT` `DATA` flag: the impact leaves no decal.
pub const IPCT_NO_DECAL_DATA: u8 = 0x01;

/// `IPCT` `DATA` (24 bytes; xEdit TES5).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImpactData {
    /// Seconds the effect model plays.
    pub duration: f32,
    pub orientation: ImpactOrientation,
    /// Degrees: hits more glancing than this leave no decal (guess).
    pub angle_threshold: f32,
    /// Game units: how far from the hit the decal may land.
    pub placement_radius: f32,
    /// 0 loud, 1 normal, 2 silent, 3 very loud.
    pub sound_level: u32,
    /// [`IPCT_NO_DECAL_DATA`].
    pub flags: u8,
    /// 0 default, 1 destroy, 2 bounce, 3 impale, 4 stick.
    pub result: u8,
}

/// `DODT` decal data flags (xEdit).
pub const DECAL_PARALLAX: u8 = 0x01;
pub const DECAL_ALPHA_BLENDING: u8 = 0x02;
pub const DECAL_ALPHA_TESTING: u8 = 0x04;
pub const DECAL_NO_SUBTEXTURES: u8 = 0x08;

/// `DODT`: decal data, on an impact (`IPCT`) or a texture set (`TXST`).
/// Sizes are game units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DecalData {
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub max_height: f32,
    pub depth: f32,
    pub shininess: f32,
    pub parallax_scale: f32,
    pub parallax_passes: u8,
    /// [`DECAL_PARALLAX`], ... The other bits are set at random in the
    /// vanilla data (left as read).
    pub flags: u8,
    /// RGBA.
    pub color: [u8; 4],
}

impl DecalData {
    /// Reads the 36-byte `DODT`.
    pub fn read(c: &mut Cursor<'_>) -> std::result::Result<DecalData, ErrorKind> {
        let min_width = c.f32()?;
        let max_width = c.f32()?;
        let min_height = c.f32()?;
        let max_height = c.f32()?;
        let depth = c.f32()?;
        let shininess = c.f32()?;
        let parallax_scale = c.f32()?;
        let parallax_passes = c.u8()?;
        let flags = c.u8()?;
        c.skip(2)?;
        let color = [c.u8()?, c.u8()?, c.u8()?, c.u8()?];
        Ok(DecalData {
            min_width,
            max_width,
            min_height,
            max_height,
            depth,
            shininess,
            parallax_scale,
            parallax_passes,
            flags,
            color,
        })
    }
}

/// `IPCT`: an impact: what a hit on one material shows and plays (xEdit
/// TES5, UESP "IPCT").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ipct<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `MODL`: the effect model (a spray of blood, sparks, dust).
    pub model: Option<Cow<'a, str>>,
    pub data: Option<ImpactData>,
    /// `DODT`: the decal's size and look.
    pub decal: Option<DecalData>,
    /// `DNAM`: the decal's texture set (`TXST`).
    pub texture_set: Option<FormRef>,
    /// `ENAM`: a second texture set (`TXST`).
    pub secondary_texture_set: Option<FormRef>,
    /// `SNAM`, `NAM1`: `SNDR`s.
    pub sound: Option<FormRef>,
    pub sound2: Option<FormRef>,
    /// `NAM2`: a hazard (`HAZD`) the impact leaves.
    pub hazard: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ipct<'a> {
    const SIGNATURE: [u8; 4] = *b"IPCT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Ipct, b"IPCT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        let duration = c.f32()?;
                        let orientation = ImpactOrientation::from_raw(c.u32()?);
                        let angle_threshold = c.f32()?;
                        let placement_radius = c.f32()?;
                        let sound_level = c.u32()?;
                        let flags = c.u8()?;
                        let result = c.u8()?;
                        c.skip(2)?;
                        Ok(ImpactData {
                            duration,
                            orientation,
                            angle_threshold,
                            placement_radius,
                            sound_level,
                            flags,
                            result,
                        })
                    })?)
                }
                b"DODT" => v.decal = Some(parse(d, DecalData::read)?),
                b"DNAM" => v.texture_set = Some(parse(d, |c| c.form())?),
                b"ENAM" => v.secondary_texture_set = Some(parse(d, |c| c.form())?),
                b"SNAM" => v.sound = Some(parse(d, |c| c.form())?),
                b"NAM1" => v.sound2 = Some(parse(d, |c| c.form())?),
                b"NAM2" => v.hazard = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

impl Ipct<'_> {
    /// Whether the impact leaves a decal: it has a texture set and its
    /// `DATA` does not say "no decal data".
    pub fn has_decal(&self) -> bool {
        self.texture_set.is_some_and(|t| t.0 != 0)
            && self.data.is_none_or(|d| d.flags & IPCT_NO_DECAL_DATA == 0)
    }
}

// ------------------------------------------------------------------ MATT

/// `MATT` `FNAM` flags.
pub const MATT_STAIR_MATERIAL: u32 = 0x1;
pub const MATT_ARROWS_STICK: u32 = 0x2;

/// `MATT`: a material type. Havok shapes name theirs by a CRC of the
/// lowercase `MNAM` ([`havok_material_id`]); impact data sets (`IPDS`)
/// pair materials with impacts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Matt<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `PNAM`: the parent material.
    pub parent: Option<FormRef>,
    /// `MNAM`: the material's name.
    pub name: Option<Cow<'a, str>>,
    /// `CNAM`: the Havok display colour.
    pub color: Option<[f32; 3]>,
    /// `BNAM`: buoyancy.
    pub buoyancy: Option<f32>,
    pub flags: Option<u32>,
    /// `HNAM`: the Havok impact data set (`IPDS`).
    pub impacts: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Matt<'a> {
    const SIGNATURE: [u8; 4] = *b"MATT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Matt, b"MATT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"PNAM" => v.parent = Some(parse(d, |c| c.form())?),
                b"MNAM" => v.name = Some(text(d)),
                b"CNAM" => v.color = Some(parse(d, |c| c.f32x3())?),
                b"BNAM" => v.buoyancy = Some(parse(d, |c| c.f32())?),
                b"FNAM" => v.flags = Some(parse(d, |c| c.u32())?),
                b"HNAM" => v.impacts = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// The id a Havok shape gives material `name` (a `MATT` `MNAM`): the
/// CRC-32 (reflected, polynomial `0xEDB88320`) of the lowercase name,
/// started at 0 and not inverted at the end. nif.xml's
/// `SkyrimHavokMaterial` values are these (`SKY_HAV_MAT_STONE` is
/// "stone").
pub fn havok_material_id(name: &str) -> u32 {
    let mut c: u32 = 0;
    for b in name.bytes() {
        c ^= u32::from(b.to_ascii_lowercase());
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    c
}

// ------------------------------------------------------------------ REVB

/// `REVB` `DATA`: reverb parameters in the I3DL2 style (xEdit, UESP).
/// Levels are in dB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReverbData {
    /// Milliseconds.
    pub decay_time: u16,
    /// Hz.
    pub hf_reference: u16,
    pub room_filter: i8,
    pub room_hf_filter: i8,
    pub reflections: i8,
    pub reverb_amp: i8,
    /// Percent.
    pub decay_hf_ratio: u8,
    /// Milliseconds (xEdit calls it "scaled"; read as is, a guess).
    pub reflect_delay: u8,
    /// Milliseconds.
    pub reverb_delay: u8,
    /// Percent.
    pub diffusion: u8,
    /// Percent.
    pub density: u8,
    pub unknown: u8,
}

/// `REVB`: reverb parameters, named by acoustic spaces (`ASPC` `BNAM`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Revb<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub data: Option<ReverbData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Revb<'a> {
    const SIGNATURE: [u8; 4] = *b"REVB";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Revb, b"REVB", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(ReverbData {
                            decay_time: c.u16()?,
                            hf_reference: c.u16()?,
                            room_filter: c.i8()?,
                            room_hf_filter: c.i8()?,
                            reflections: c.i8()?,
                            reverb_amp: c.i8()?,
                            decay_hf_ratio: c.u8()?,
                            reflect_delay: c.u8()?,
                            reverb_delay: c.u8()?,
                            diffusion: c.u8()?,
                            density: c.u8()?,
                            unknown: c.u8()?,
                        })
                    })?)
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
