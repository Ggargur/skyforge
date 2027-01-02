//! Scenes (`SCEN`): phases, the actors' aliases and the actions that run
//! in the phases.
//!
//! Layout from xEdit's TES5 definitions and read off the 2141 scenes of
//! the five masters (the CK wiki's "Scene" pages say what the parts mean,
//! not how they are stored): a header (`EDID`, `VMAD`, flags `FNAM`), the
//! phases, each between two empty `HNAM` markers (`NAM0` name, the
//! start conditions, an empty `NEXT`, the completion conditions, an empty
//! `NEXT`, `WNAM`), the actors (`ALID` alias, `LNAM`, `DNAM`), the actions
//! (each between an `ANAM` of two bytes, its type, and an empty `ANAM`),
//! then the scene's quest `PNAM`, `INAM` and `VNAM`, and the scene's own
//! conditions. The scripts the phases carry (`SCHR`, `QNAM`, ...) are the
//! leftovers of the CK's old script editor: the fragments live in the
//! `VMAD`.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::vmad::{FragmentKind, Vmad};

/// Scene flag: the scene starts when its quest does.
pub const SCENE_BEGIN_ON_QUEST_START: u32 = 0x1;
/// Scene flag: the quest stops when the scene ends.
pub const SCENE_STOP_QUEST_ON_END: u32 = 0x2;
/// Scene flag: "Show All Text". UESP (`SCEN` page) calls it whether "Show
/// All Text" is selected in the Creation Kit, and the CK wiki's dialogue
/// tutorial has a checkbox of that name under its view; no source says the
/// game reads it, so nothing here does. (It starts nothing: 670 of the
/// masters' scenes carry it and nothing else.)
pub const SCENE_SHOW_ALL_TEXT: u32 = 0x4;
/// Scene flag: "Repeat Conditions While True". CK wiki "Scenes Tab": when
/// the scene ends its conditions are asked, and if true it starts again.
pub const SCENE_REPEAT_CONDITIONS: u32 = 0x8;

/// Actor flag (`LNAM`; names from xEdit's TES5 definitions, meaning from
/// the CK wiki's "Scenes Tab", "Edit Actor Flags").
pub const ACTOR_NO_PLAYER_ACTIVATION: u32 = 0x1;
/// Actor flag "Optional": the scene starts without an actor who is in
/// another.
pub const ACTOR_OPTIONAL: u32 = 0x2;

/// Behaviour flags (`DNAM`; xEdit's TES5 definitions): the scene ends at
/// the actor's death. Bit 0, a death pause, is unused.
pub const BEHAVIOUR_DEATH_END: u32 = 0x2;
/// The scene waits while the actor is in combat.
pub const BEHAVIOUR_COMBAT_PAUSE: u32 = 0x4;
/// The scene ends when the actor is in combat.
pub const BEHAVIOUR_COMBAT_END: u32 = 0x8;
/// The scene waits while the player talks with the actor.
pub const BEHAVIOUR_DIALOGUE_PAUSE: u32 = 0x10;
/// The scene ends when the player talks with the actor.
pub const BEHAVIOUR_DIALOGUE_END: u32 = 0x20;

/// Action flag (`FNAM` of an action, xEdit's TES5 definitions): the
/// speaker turns to face its target.
pub const ACTION_FACE_TARGET: u32 = 0x8000;
/// Action flag: the action repeats until its phase ends.
pub const ACTION_LOOPING: u32 = 0x1_0000;
/// Action flag: the speaker's head follows the player.
pub const ACTION_HEADTRACK_PLAYER: u32 = 0x2_0000;

/// Action type: an actor says a topic.
pub const ACTION_DIALOGUE: u16 = 0;
/// Action type: an actor runs packages.
pub const ACTION_PACKAGE: u16 = 1;
/// Action type: the scene waits.
pub const ACTION_TIMER: u16 = 2;
/// Action type: the player says a topic.
pub const ACTION_PLAYER_DIALOGUE: u16 = 3;
/// Action type: combat.
pub const ACTION_COMBAT: u16 = 4;

/// One phase of a scene.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScenePhase<'a> {
    pub name: Cow<'a, str>,
    /// What must pass for the phase to begin.
    pub start_conditions: Vec<Condition<'a>>,
    /// What lets the phase end.
    pub completion_conditions: Vec<Condition<'a>>,
}

/// An actor of a scene: the quest alias that fills the role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneActor {
    pub alias: u32,
    /// `LNAM`.
    pub flags: u32,
    /// `DNAM`.
    pub behaviour: u32,
}

/// One action of a scene.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneAction<'a> {
    /// [`ACTION_DIALOGUE`] and the others.
    pub kind: u16,
    pub name: Cow<'a, str>,
    /// The alias of the actor that acts (-1: none; a timer has 0).
    pub alias: i32,
    /// `INAM`: the action's number in the scene (1-based).
    pub index: u32,
    pub flags: u32,
    /// The phase the action begins in.
    pub start_phase: u32,
    /// The phase the action must be done by the end of.
    pub end_phase: u32,
    /// `DATA`: the topic a dialogue action says.
    pub topic: Option<FormRef>,
    /// `HTID`: the alias the speaker looks at (-1: none).
    pub target_alias: i32,
    /// `PNAM`: the packages a package action runs.
    pub packages: Vec<FormRef>,
    /// The second `SNAM` of a timer: how long it lasts, seconds.
    pub seconds: Option<f32>,
    /// `DMIN` and `DMAX` of a dialogue action: the seconds a looping one
    /// waits between its lines (CK wiki "Scenes Tab").
    pub loop_min: f32,
    pub loop_max: f32,
}

/// A scene.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scen<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub vmad: Option<Vmad<'a>>,
    /// `FNAM` ([`SCENE_BEGIN_ON_QUEST_START`] and friends).
    pub flags: u32,
    /// `PNAM`: the quest the scene belongs to.
    pub quest: Option<FormRef>,
    pub phases: Vec<ScenePhase<'a>>,
    pub actors: Vec<SceneActor>,
    pub actions: Vec<SceneAction<'a>>,
    /// The conditions the scene starts under.
    pub conditions: Vec<Condition<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Scen<'_> {
    pub fn begins_on_quest_start(&self) -> bool {
        self.flags & SCENE_BEGIN_ON_QUEST_START != 0
    }
    pub fn stops_quest_on_end(&self) -> bool {
        self.flags & SCENE_STOP_QUEST_ON_END != 0
    }
    pub fn repeats(&self) -> bool {
        self.flags & SCENE_REPEAT_CONDITIONS != 0
    }
    pub fn shows_all_text(&self) -> bool {
        self.flags & SCENE_SHOW_ALL_TEXT != 0
    }
}

impl SceneAction<'_> {
    /// The speaker turns to face its target alias.
    pub fn faces_target(&self) -> bool {
        self.flags & ACTION_FACE_TARGET != 0
    }
}

/// Subrecords read and left alone: the emotion of an action (`DEMO`,
/// `DEVA`), the editor's counts (`VNAM`)
/// and the old script parts a phase carries.
const IGNORED: [&[u8; 4]; 9] = [
    b"NEXT", b"SCHR", b"SCDA", b"SCTX", b"SCRO", b"QNAM", b"VNAM", b"DEMO", b"DEVA",
];

/// Where in the record the decoder is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum In {
    Header,
    /// In a phase, before its first `NEXT`: the start conditions.
    PhaseStart,
    /// After it: the completion conditions.
    PhaseEnd,
    Actors,
    Action,
    /// After the actions.
    Tail,
}

impl<'a> RecordView<'a> for Scen<'a> {
    const SIGNATURE: [u8; 4] = *b"SCEN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        let mut at = In::Header;
        // The second `SNAM` of an action is its timer.
        let mut snams = 0;
        decode_with!(Scen, b"SCEN", body, v, |sig, d| {
            match (sig, at) {
                (b"EDID", _) => v.edid = text(d),
                (b"VMAD", _) => v.vmad = Some(Vmad::decode(d, FragmentKind::Scene)?),
                (b"FNAM", In::Header) => v.flags = parse(d, |c| c.u32())?,
                // A phase begins and ends with an empty `HNAM`.
                (b"HNAM", In::Header) => {
                    v.phases.push(ScenePhase::default());
                    at = In::PhaseStart;
                }
                (b"HNAM", In::PhaseStart | In::PhaseEnd) => at = In::Header,
                (b"NAM0", In::PhaseStart) => {
                    if let Some(p) = v.phases.last_mut() {
                        p.name = text(d);
                    }
                }
                (b"NEXT", In::PhaseStart) => at = In::PhaseEnd,
                (b"CTDA" | b"CIS1" | b"CIS2", In::PhaseStart | In::PhaseEnd) => {
                    let Some(p) = v.phases.last_mut() else {
                        return Ok(false);
                    };
                    let list = if at == In::PhaseStart {
                        &mut p.start_conditions
                    } else {
                        &mut p.completion_conditions
                    };
                    return condition_field(list, sig, d);
                }
                (b"WNAM", In::PhaseStart | In::PhaseEnd | In::Header) => {}
                (b"ALID", In::Header | In::Actors) => {
                    at = In::Actors;
                    v.actors.push(SceneActor {
                        alias: parse(d, |c| c.u32())?,
                        ..Default::default()
                    });
                }
                (b"LNAM", In::Actors) => {
                    if let Some(a) = v.actors.last_mut() {
                        a.flags = parse(d, |c| c.u32())?;
                    }
                }
                (b"DNAM", In::Actors) => {
                    if let Some(a) = v.actors.last_mut() {
                        a.behaviour = parse(d, |c| c.u32())?;
                    }
                }
                (b"ANAM", In::Header | In::Actors | In::Action | In::Tail) => {
                    if d.is_empty() {
                        // The end of the action.
                        at = In::Tail;
                    } else {
                        at = In::Action;
                        snams = 0;
                        v.actions.push(SceneAction {
                            kind: parse(d, |c| c.u16())?,
                            alias: -1,
                            target_alias: -1,
                            ..Default::default()
                        });
                    }
                }
                (_, In::Action) => {
                    let Some(a) = v.actions.last_mut() else {
                        return Ok(false);
                    };
                    match sig {
                        b"NAM0" => a.name = text(d),
                        b"ALID" => a.alias = parse(d, |c| c.i32())?,
                        b"INAM" => a.index = parse(d, |c| c.u32())?,
                        b"FNAM" => a.flags = parse(d, |c| c.u32())?,
                        b"SNAM" => {
                            snams += 1;
                            if snams == 1 {
                                a.start_phase = parse(d, |c| c.u32())?;
                            } else {
                                a.seconds = Some(parse(d, |c| c.f32())?);
                            }
                        }
                        b"ENAM" => a.end_phase = parse(d, |c| c.u32())?,
                        b"DATA" => a.topic = Some(parse(d, |c| c.form())?),
                        b"HTID" => a.target_alias = parse(d, |c| c.i32())?,
                        b"DMIN" => a.loop_min = parse(d, |c| c.f32())?,
                        b"DMAX" => a.loop_max = parse(d, |c| c.f32())?,
                        b"PNAM" => a.packages.push(parse(d, |c| c.form())?),
                        _ if IGNORED.contains(&sig) => {}
                        _ => return Ok(false),
                    }
                }
                (b"PNAM", In::Tail | In::Header | In::Actors) => {
                    v.quest = Some(parse(d, |c| c.form())?);
                    at = In::Tail;
                }
                (b"CTDA" | b"CIS1" | b"CIS2", In::Tail) => {
                    return condition_field(&mut v.conditions, sig, d);
                }
                (b"INAM", _) => {}
                _ if IGNORED.contains(&sig) => {}
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}
