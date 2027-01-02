//! Scenes (`SCEN`): phases and the actions that run in them, started by
//! quests and scripts, with actors talking to each other.
//!
//! Sources: the CK wiki's "Scene" pages (phases, actions, the scene
//! flags), the `Scene` script of the Papyrus library, and what the 2141
//! scenes of the masters hold (`sky-records`' `scene_data` test). What the
//! pages leave open is marked TODO(unverified).
//!
//! # Model
//!
//! A scene belongs to a quest and has phases, run in order. A phase begins
//! when its start conditions pass (none: at once) and is skipped when they
//! fail (the CK wiki's "Scenes Tab"). The next one is not looked at until
//! the completion fragment of a phase has finished running, however long it
//! waits (the same page). It ends when every
//! action that has to end in it is complete, or, with completion
//! conditions, when those are true (CK wiki "Scenes Tab": "End on
//! conditions"), whatever its actions do; where one of them cannot be
//! answered, the actions are waited for too. A line being said when its
//! phase ends is still said. Actions
//! begin in their start phase and are done at the latest when their end
//! phase ends. Actions of one phase run side by side.
//!
//! - **Dialogue** (an actor says a topic): the response the actor would
//!   give is said through [`crate::Runtime::take_say_requests`] like a
//!   script's `Say`; the action is done when the host reports the line
//!   over. A speaker nothing fills (an alias that is empty), that is dead
//!   or has no response to give skips it. The speaker need not be an actor:
//!   objects speak too (a talking activator, or a marker whose lines name
//!   an `NPC_` in `ANAM`, CK wiki "Topic Info", "Speaker"); a disabled one
//!   says nothing. The request says who the
//!   speaker talks to (the action's target alias, `HTID`: the host turns
//!   its head to it), whether it turns its body too (the action flag
//!   "Face Target", 0x8000): see [`crate::SayStage`].
//!   A **looping** one (the action flag 0x10000) says it again, after a
//!   pause between the action's `DMIN` and `DMAX` seconds (CK wiki
//!   "Scenes Tab", "Looping"), until its phase ends; each time the
//!   response is chosen anew, and one that answers nothing waits and asks
//!   again. Once said, it holds its phase no more: the phases of the
//!   masters' 116 looping actions all end on their own, by completion
//!   conditions or by another action. TODO(unverified): that rule, that
//!   the pause counts from the line's end, [`MIN_LOOP_PAUSE`], and that
//!   one still being said when its phase ends is cut by its speaker's next
//!   line in the scene ([`crate::SayStage::cuts`]). "Do all before
//!   repeating" (same page) is not read.
//! - **Headtracking**: a dialogue action flagged "Headtrack Player"
//!   (0x20000), or with a target alias (`HTID`), with a topic or without,
//!   has its actor's head follow that one until another action says
//!   otherwise or the scene ends (CK wiki "Scenes Tab", "Headtracking";
//!   [`crate::Runtime::scene_looks`]). Not saved: after a load it is that
//!   of the last such action of the phases so far.
//! - **Package** (an actor runs packages): the first package becomes the
//!   actor's package until the end of the action's end phase
//!   ([`crate::Runtime::scene_packages`]; the host puts it first in the
//!   actor's list). Its conditions are asked once, as the action starts,
//!   and it stays when they stop holding (CK wiki "Scenes Tab";
//!   [`crate::Runtime::scene_package_holds`]); the answer is saved, and
//!   one not asked before the save is asked after the load.
//!   TODO(unverified): that the original keeps the answer the same after a
//!   load and for an actor offstage. Hadvar's package to pull a
//!   lever holds while the gate is shut, and he does not turn to his own
//!   patrol once it opens. Which of a stack of several is given is still
//!   the first. An actor has one scene package, the last given; when that
//!   one is let go, another scene's action still running for the actor
//!   gives its own again (Helgen's intro scene ends while the next one has
//!   the guide escort the player; TODO(unverified): the original's rule).
//!   It holds the end phase back until the actor has
//!   arrived ([`crate::Runtime::scene_package_arrived`]), at most
//!   [`PACKAGE_WAIT`] seconds, the time the actor fights not counted (a
//!   scene a fight neither pauses nor ends goes on, but Helgen's guide is
//!   to pull the bridge's lever after it, not to be given up on).
//!   TODO(unverified): the original's rule for a
//!   package being done. One whose actor dies or is disabled meanwhile
//!   counts as complete (CK wiki "Scenes Tab", "Edit Actor Flags"), and
//!   so does one its conditions refused, which is never run
//!   (TODO(unverified): the original's rule). An actor the AI has not
//!   taken up (never loaded) is given no package and is waited for.
//! - **Timer**: done after its seconds.
//! - Player dialogue and combat actions (types 3 and 4) are done at once:
//!   none of the 16276 actions of the masters has either type (only the
//!   dialogue, package and timer types occur), so there is nothing to
//!   play; a mod's are skipped.
//!
//! # Actors
//!
//! Each actor of a scene (an alias) says how the scene takes its states
//! (`DNAM`; CK wiki "Scenes Tab", "Edit Actor Behavior"): at its death the
//! scene ends (at its start too, for one dead already) or goes on; while
//! it is in combat, searching included, or in a conversation with the
//! player, the scene ends, waits, or goes on. A scene that waits keeps its
//! phase: no timer, line wait or package wait runs, no phase ends and no
//! action begins (its packages are given again after a load). A line
//! already begun is said to its end and packages already given stay the
//! actors', whom their fight or talk holds meanwhile. A scene ended by an
//! actor ends as `Scene.Stop` ends one, its end fragment and "Stop quest on
//! end" included, and a repeating one is not started again while that would
//! end it at once. TODO(unverified): all of this beyond the flags' own
//! words, and that a fight or talk already going when the scene starts
//! counts like one that begins then. The "Observe Combat" flags are not
//! read: nobody here observes a fight. A talk is the dialogue menu's
//! ([`crate::Runtime::dialogue_with`]); a greeting said with the player
//! left free is not one (TODO(unverified)).
//!
//! An actor flagged "Optional" who is in another playing scene when this
//! one starts is left out of it: his actions are done and his states are
//! not this scene's (CK wiki "Scenes Tab", "Edit Actor Flags").
//! `ForceStart` leaves nobody out, as the original stops the other scenes
//! (CK wiki "ForceStart - Scene"). TODO(#514): that stop, the wait of a
//! scene for an actor that is not "Optional", and the "Interruptible"
//! flag: here two scenes can have one actor. "No Player Activation": while
//! the scene that has it plays, the actor cannot be activated
//! ([`crate::Runtime::scene_bars_activation`]).
//!
//! The scene's script fragments run at its beginning and end and at the
//! start and completion of the phases that have one; `OnBegin` and
//! `OnEnd` go to the scene's scripts.
//!
//! # Starting
//!
//! `Scene.Start` (the scene's conditions must pass), `Scene.ForceStart`,
//! and a scene flagged "begin on quest start" when its quest starts (once:
//! TODO(unverified) whether the original starts it later when its
//! conditions become true). Nothing else starts a scene here: the CK
//! wiki's scene pages say a scene without the flag waits for a script,
//! and the scenes flagged `0x4` that were thought to wait for a fourth
//! starter are "Show All Text", not a start flag. Of the 45 Whiterun and
//! Riverwood scenes without the begin flag in the quests that start, a
//! script names 11 and no record names the other 34, most of them the
//! only scene of a quest under a story manager node with an event:
//! TODO(unverified) what starts those in the original (#240, #257).
//! A scene already playing is not started
//! again.
//! Conditions of a scene and its phases read the scripts' variables. A
//! script's `Start` of a scene whose own conditions read one is answered
//! after that call, when the VM is to hand.
//! A scene ends when its last phase does, on `Scene.Stop`, and when its
//! quest stops. "Stop quest on end" stops the quest then. One flagged
//! "Repeat Conditions While True" that ran to its end starts again if its
//! conditions hold.
//!
//! # Saves
//!
//! A playing scene is saved (section `SCNE`) with its phase, the actions
//! that are done, the seconds its timers have left and the completion
//! fragment it waits for, and so are the scenes still to be asked whether
//! they start; lines in flight and packages are not: after a load the
//! actions of the phase that are not done begin again.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sky_conditions::{Cond, Subjects};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value, Vm};
use sky_records::scene::{
    ACTION_DIALOGUE, ACTION_HEADTRACK_PLAYER, ACTION_LOOPING, ACTION_PACKAGE, ACTION_TIMER,
    ACTOR_NO_PLAYER_ACTIVATION, ACTOR_OPTIONAL, BEHAVIOUR_COMBAT_END, BEHAVIOUR_COMBAT_PAUSE,
    BEHAVIOUR_DEATH_END, BEHAVIOUR_DIALOGUE_END, BEHAVIOUR_DIALOGUE_PAUSE,
};
use sky_records::vmad::Fragments;
use sky_records::{Pack, RecordView, Scen};

use crate::dialogue::SayStage;
use crate::natives::this_form;
use crate::state::State;

/// Scenes playing at once, at most; another is not started.
pub const MAX_PLAYING: usize = 64;
/// Phases of a scene kept: more are cut off.
pub const MAX_PHASES: usize = 256;
/// Actions of a scene kept.
pub const MAX_ACTIONS: usize = 1024;
/// Actors of a scene kept.
pub const MAX_ACTORS: usize = 256;
/// The behaviour flags that end a scene, and those it waits for.
const ENDS: u32 = BEHAVIOUR_DEATH_END | BEHAVIOUR_COMBAT_END | BEHAVIOUR_DIALOGUE_END;
const PAUSES: u32 = BEHAVIOUR_COMBAT_PAUSE | BEHAVIOUR_DIALOGUE_PAUSE;
/// The longest a timer can last, seconds.
const MAX_TIMER: f32 = 3600.0;
/// Seconds a package action holds its end phase for an actor that has not
/// arrived, fights not counted.
pub const PACKAGE_WAIT: f32 = 60.0;
/// Seconds a dialogue action waits for its line before it gives up (the
/// host reports lines over; this is for one it lost).
pub const SAY_WAIT: f32 = 120.0;
/// The shortest pause between the lines of a looping action, seconds: one
/// that names none does not have its line said at every update.
/// TODO(unverified): what the original does with a pause of zero.
pub const MIN_LOOP_PAUSE: f32 = 0.5;
/// Completion fragments of one phase a scene waits for, at most.
pub const MAX_HELD: usize = 16;

// ----------------------------------------------------------- definitions

/// A scene's script fragment: script and function.
type Fragment = (String, String);

/// A scene phase, conditions resolved.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PhaseDef {
    pub start: Vec<Cond>,
    pub done: Vec<Cond>,
    /// Fragments run when the phase begins and when it ends.
    pub on_start: Vec<Fragment>,
    pub on_done: Vec<Fragment>,
}

/// What an action does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ActionKind {
    Say(GlobalFormId),
    Package(GlobalFormId),
    Timer(f32),
    /// Player dialogue and combat: not played (the masters have none).
    Skipped,
}

/// Whom a dialogue action has its actor's head follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LookAt {
    /// "Headtrack player".
    Player,
    /// `HTID`: what fills this alias.
    Alias(i32),
}

/// A scene action, with its phases inside the scene's.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActionDef {
    /// `INAM`: the number conditions and scripts name it by.
    pub id: u32,
    pub kind: ActionKind,
    /// The alias of the actor that acts.
    pub alias: i32,
    /// `HTID`: the alias the actor talks to (-1: none).
    pub target: i32,
    /// The actor turns to face its target.
    pub face: bool,
    /// A "Looping" line: the shortest and longest pause before it is said
    /// again, seconds.
    pub loops: Option<(f32, f32)>,
    pub look: Option<LookAt>,
    pub start: u32,
    pub end: u32,
}

/// An actor of a scene: its alias, `LNAM` and `DNAM`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct ActorDef {
    pub alias: i32,
    pub flags: u32,
    pub behaviour: u32,
}

/// A scene as the runtime plays it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SceneDef {
    pub quest: Option<GlobalFormId>,
    pub begins_on_quest_start: bool,
    pub stops_quest_on_end: bool,
    /// "Repeat Conditions While True".
    pub repeats: bool,
    pub actors: Vec<ActorDef>,
    pub conditions: Vec<Cond>,
    pub phases: Vec<PhaseDef>,
    pub actions: Vec<ActionDef>,
    pub begin: Option<Fragment>,
    pub end: Option<Fragment>,
}

impl SceneDef {
    /// Reads the scene `id`.
    fn load(st: &mut State, id: GlobalFormId) -> Option<SceneDef> {
        let world = st.world.clone();
        let order = world.load_order();
        let def = world.with_record(id, |info, body| {
            if info.signature.0 != *b"SCEN" {
                return Ok(None);
            }
            let s = Scen::decode(body, info.localized)?;
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let conds = |list: &[sky_records::Condition<'_>]| -> Vec<Cond> {
                list.iter().map(|c| Cond::resolve(c, res)).collect()
            };
            let mut phases: Vec<PhaseDef> = s
                .phases
                .iter()
                .take(MAX_PHASES)
                .map(|p| PhaseDef {
                    start: conds(&p.start_conditions),
                    done: conds(&p.completion_conditions),
                    ..Default::default()
                })
                .collect();
            // Scenes without phases still have actions in phase 0.
            let wanted = s
                .actions
                .iter()
                .map(|a| a.end_phase.max(a.start_phase) as usize + 1)
                .max()
                .unwrap_or(1)
                .clamp(1, MAX_PHASES);
            if phases.len() < wanted {
                phases.resize(wanted, PhaseDef::default());
            }
            let last = phases.len() as u32 - 1;
            let (mut begin, mut end) = (None, None);
            if let Some(Fragments::Scene(f)) = s.vmad.as_ref().and_then(|v| v.fragments.as_ref()) {
                let pair = |g: &sky_records::vmad::ScriptFragment<'_>| {
                    (
                        g.script.as_str().into_owned(),
                        g.fragment.as_str().into_owned(),
                    )
                };
                let mut list = f.fragments.iter().map(pair);
                if f.flags & 1 != 0 {
                    begin = list.next();
                }
                if f.flags & 2 != 0 {
                    end = list.next();
                }
                for pf in &f.phases {
                    let Some(p) = phases.get_mut(usize::from(pf.index)) else {
                        continue;
                    };
                    if pf.flags & 1 != 0 {
                        p.on_start.push(pair(&pf.fragment));
                    }
                    if pf.flags & 2 != 0 {
                        p.on_done.push(pair(&pf.fragment));
                    }
                }
            }
            let actions = s
                .actions
                .iter()
                .take(MAX_ACTIONS)
                .map(|a| {
                    let kind = match (a.kind, a.topic.and_then(res)) {
                        (ACTION_DIALOGUE, Some(t)) => ActionKind::Say(t),
                        (ACTION_PACKAGE, _) => match a.packages.iter().find_map(|p| res(*p)) {
                            Some(p) => ActionKind::Package(p),
                            None => ActionKind::Skipped,
                        },
                        (ACTION_TIMER, _) => {
                            let t = a.seconds.unwrap_or(0.0);
                            ActionKind::Timer(if t.is_finite() {
                                t.clamp(0.0, MAX_TIMER)
                            } else {
                                0.0
                            })
                        }
                        _ => ActionKind::Skipped,
                    };
                    let start = a.start_phase.min(last);
                    ActionDef {
                        id: a.index,
                        kind,
                        alias: a.alias,
                        target: a.target_alias,
                        face: a.faces_target(),
                        loops: (a.flags & ACTION_LOOPING != 0).then(|| {
                            let fit = |t: f32| if t.is_finite() { t } else { 0.0 };
                            let min = fit(a.loop_min).clamp(MIN_LOOP_PAUSE, MAX_TIMER);
                            (min, fit(a.loop_max).clamp(min, MAX_TIMER))
                        }),
                        look: match a.kind {
                            ACTION_DIALOGUE if a.flags & ACTION_HEADTRACK_PLAYER != 0 => {
                                Some(LookAt::Player)
                            }
                            ACTION_DIALOGUE if a.target_alias >= 0 => {
                                Some(LookAt::Alias(a.target_alias))
                            }
                            _ => None,
                        },
                        start,
                        end: a.end_phase.clamp(start, last),
                    }
                })
                .collect();
            Ok::<_, sky_records::DecodeError>(Some(SceneDef {
                quest: s.quest.and_then(res),
                begins_on_quest_start: s.begins_on_quest_start(),
                stops_quest_on_end: s.stops_quest_on_end(),
                repeats: s.repeats(),
                actors: s
                    .actors
                    .iter()
                    .take(MAX_ACTORS)
                    .filter_map(|a| {
                        Some(ActorDef {
                            alias: i32::try_from(a.alias).ok()?,
                            flags: a.flags,
                            behaviour: a.behaviour,
                        })
                    })
                    .collect(),
                conditions: conds(&s.conditions),
                phases,
                actions,
                begin,
                end,
            }))
        });
        match def {
            Some(Ok(Ok(d))) => d,
            Some(Ok(Err(e))) => {
                st.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            Some(Err(e)) => {
                st.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            None => None,
        }
    }
}

// ------------------------------------------------------------ the player

/// Where an action is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Act {
    /// Not begun.
    Idle,
    /// A line is being said; seconds waited, and whether it is a looping
    /// action's line said before.
    Say {
        held: f32,
        again: bool,
    },
    /// A looping action between two of its lines: seconds left.
    Loop(f32),
    /// A timer: seconds left.
    Timer(f32),
    /// A package is the actor's; seconds waited, and whether the actor
    /// arrived (or the wait ran out).
    Package {
        held: f32,
        ready: bool,
    },
    Done,
}

impl Act {
    /// Whether it lets its end phase end.
    fn lets_end(self) -> bool {
        matches!(
            self,
            Act::Done
                | Act::Package { ready: true, .. }
                | Act::Say { again: true, .. }
                | Act::Loop(_)
        )
    }
}

/// A scene that plays.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Playing {
    /// The scene started: its begin fragment ran.
    began: bool,
    /// The phase running, or waiting to begin when not `begun`.
    pub phase: u32,
    begun: bool,
    pub acts: Vec<Act>,
    /// The completion fragment of the phase before has not finished: its
    /// stacks, none until the VM was given it.
    after: Option<Vec<u64>>,
    /// Aliases of "Optional" actors another scene had when this one started:
    /// it plays without them. Ascending.
    pub without: Vec<i32>,
    /// Whether the conditions of each package action's package let it
    /// run, by the action's place in the scene; none where not asked yet
    /// ([`crate::Runtime::scene_package_holds`]).
    answers: BTreeMap<u32, bool>,
    /// Whom each actor's head follows until another action says, or the
    /// scene ends: actor alias to the action that said so last.
    pub looks: BTreeMap<i32, usize>,
}

impl Playing {
    pub fn new(def: &SceneDef) -> Playing {
        Playing {
            began: false,
            phase: 0,
            begun: false,
            acts: vec![Act::Idle; def.actions.len()],
            after: None,
            without: Vec::new(),
            answers: BTreeMap::new(),
            looks: BTreeMap::new(),
        }
    }

    /// Action `i` says whom its actor's head follows.
    fn look_of(&mut self, def: &SceneDef, i: usize) {
        if def.actions[i].look.is_some() {
            self.looks.insert(def.actions[i].alias, i);
        }
    }

    /// A scene saved at `phase` with `done` actions and `timers` left:
    /// its phase is not begun again, and what is not done goes on.
    pub fn restored(def: &SceneDef, phase: u32, done: &[u32], timers: &[(u32, f32)]) -> Playing {
        let mut p = Playing::new(def);
        p.began = true;
        p.phase = phase;
        p.begun = true;
        // Whom the heads follow is not saved: that of the last action of
        // the phases so far. A skipped phase's counts too.
        let mut past: Vec<usize> = (0..def.actions.len())
            .filter(|&i| def.actions[i].start <= phase)
            .collect();
        past.sort_by_key(|&i| def.actions[i].start);
        for i in past {
            p.look_of(def, i);
        }
        for &i in done {
            if let Some(a) = p.acts.get_mut(i as usize) {
                *a = Act::Done;
            }
        }
        for &(i, t) in timers {
            if let Some(a @ Act::Idle) = p.acts.get_mut(i as usize) {
                *a = Act::Timer(t);
            }
        }
        p
    }

    /// The completion fragment waited for runs as `stack`.
    pub fn held_by(&mut self, stack: u64) {
        if let Some(v) = &mut self.after
            && v.len() < MAX_HELD
        {
            v.push(stack);
        }
    }

    /// Lets go of the completion fragments that are no more `running`.
    pub fn release(&mut self, running: impl Fn(u64) -> bool) {
        if let Some(v) = &mut self.after {
            v.retain(|&s| running(s));
            if v.is_empty() {
                self.after = None;
            }
        }
    }

    /// The line of action `i` is over; a looping one says it again after
    /// `pause` seconds.
    pub fn said(&mut self, i: usize, pause: Option<f32>) {
        if let Some(a @ Act::Say { .. }) = self.acts.get_mut(i) {
            *a = pause.map_or(Act::Done, Act::Loop);
        }
    }

    /// The package of the actor of action `i` is reached.
    pub fn arrived(&mut self, i: usize) {
        if let Some(Act::Package { ready, .. }) = self.acts.get_mut(i) {
            *ready = true;
        }
    }
}

/// What the scene needs of the game to go on. `complete` numbers its
/// actions that are complete, for the conditions that ask.
pub(crate) trait Stage {
    /// Whether `conditions` pass, one that cannot be answered counting as
    /// passing.
    fn passes(&mut self, conditions: &[Cond], complete: &[u32]) -> bool;
    /// Whether a phase's completion `conditions` are known to pass, one
    /// that cannot be answered counting as not.
    fn met(&mut self, conditions: &[Cond], complete: &[u32]) -> bool;
    /// The actor that fills `alias` of the scene's quest, if it is there
    /// to act.
    fn actor(&mut self, alias: i32) -> Option<GlobalFormId>;
    /// Who says a dialogue action's line: the actor, or an object the
    /// alias holds that is there (a talking activator, a marker with the
    /// voice of the line's `ANAM`).
    fn speaker(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.actor(alias)
    }
    /// Whether the one in `alias` is dead or disabled.
    fn gone(&mut self, alias: i32) -> bool;
    /// The behaviour flags that apply to what fills `alias` now.
    fn doing(&mut self, alias: i32) -> u32;
    /// Who fills `alias` as the one a speaker talks to: any living thing
    /// the alias holds, the player included.
    fn target(&mut self, alias: i32) -> Option<GlobalFormId>;
}

/// What a step asks the game to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Effect {
    /// `actor` says `topic` for action `action`.
    Say {
        action: usize,
        actor: GlobalFormId,
        topic: GlobalFormId,
        stage: SayStage,
    },
    /// `actor` runs `package` for action `action`.
    Package {
        action: usize,
        actor: GlobalFormId,
        package: GlobalFormId,
    },
    /// The package of action `action` is no more the actor's.
    LetGo { action: usize },
    /// A fragment of the scene's scripts runs.
    Fragment(Fragment),
    /// A phase's completion fragment runs: [`Playing::held_by`] is told
    /// its stack.
    Completion(Fragment),
    /// An event goes to the scene's scripts.
    Event(&'static str),
    /// The scene is over.
    Ended,
}

/// Lets the scene go on by `dt` seconds. At most one pass over every
/// phase: a scene whose phases all pass at once is over in one step.
pub(crate) fn step(def: &SceneDef, p: &mut Playing, dt: f32, stage: &mut dyn Stage) -> Vec<Effect> {
    let mut out = Vec::new();
    if !p.began {
        p.began = true;
        out.push(Effect::Event("OnBegin"));
        out.extend(def.begin.clone().map(Effect::Fragment));
    }
    let now = def
        .actors
        .iter()
        .filter(|a| a.behaviour & (ENDS | PAUSES) != 0 && !p.without.contains(&a.alias))
        .fold(0, |n, a| n | (stage.doing(a.alias) & a.behaviour));
    if now & ENDS != 0 {
        finish(def, p, &mut out);
        return out;
    }
    if now & PAUSES != 0 {
        // Nothing goes on. After a load the phase's packages are the
        // actors' again all the same.
        if p.begun {
            begin_actions(def, p, stage, &mut out, true);
        }
        return out;
    }
    if p.after.is_some() {
        // What runs on from earlier phases keeps its time.
        run_actions(def, p, stage, dt);
        return out;
    }
    let mut dt = dt;
    for _ in 0..=def.phases.len() {
        let phase = p.phase as usize;
        let Some(ph) = def.phases.get(phase) else {
            finish(def, p, &mut out);
            return out;
        };
        if !p.begun {
            // The CK wiki's "Scenes Tab": a phase whose start conditions
            // fail is skipped. TODO(unverified): that neither of its
            // fragments runs, and that an action reaching past it begins
            // in the next phase.
            if !stage.passes(&ph.start, &complete_actions(def, p)) {
                end_actions(def, p, &mut out);
                p.phase += 1;
                continue;
            }
            p.begun = true;
            out.extend(ph.on_start.iter().cloned().map(Effect::Fragment));
        }
        begin_actions(def, p, stage, &mut out, false);
        run_actions(def, p, stage, dt);
        complete_gone(def, p, stage);
        // The time passed once: a phase that begins in the same step
        // gets none of it.
        dt = 0.0;
        let ends_here = |i: usize| def.actions[i].end == p.phase;
        // CK wiki "Scenes Tab": a phase ends when all actions that end in
        // it are complete, or, with "End on conditions", when those are
        // true, whatever its actions do. Where a condition of ours cannot
        // be answered, the actions are waited for too.
        let held = (0..def.actions.len()).any(|i| ends_here(i) && !p.acts[i].lets_end());
        let complete = complete_actions(def, p);
        let met = !ph.done.is_empty() && stage.met(&ph.done, &complete);
        if !met && (held || !stage.passes(&ph.done, &complete)) {
            return out;
        }
        end_actions(def, p, &mut out);
        out.extend(ph.on_done.iter().cloned().map(Effect::Completion));
        p.phase += 1;
        p.begun = false;
        // The CK wiki's "Scenes Tab": the next phase does not begin until
        // this script has finished running, so what it asks for is read
        // only then.
        if !ph.on_done.is_empty() && (p.phase as usize) < def.phases.len() {
            p.after = Some(Vec::new());
            return out;
        }
    }
    out
}

/// The CK wiki's "Scenes Tab": the actions of a dead or disabled actor
/// count as completed. A package waits for no arrival then; it is still
/// the actor's until the action's end phase ends. Neither does one its
/// conditions refused as the action started: the actor never runs it.
/// TODO(unverified): the original's rule for an action none of whose
/// packages passes.
fn complete_gone(def: &SceneDef, p: &mut Playing, stage: &mut dyn Stage) {
    for (i, (a, act)) in def.actions.iter().zip(&mut p.acts).enumerate() {
        if let Act::Package { ready, .. } = act
            && !*ready
        {
            let refused = u32::try_from(i).is_ok_and(|i| p.answers.get(&i) == Some(&false));
            *ready = refused || stage.gone(a.alias);
        }
    }
}

/// The numbers of the actions that are complete: those a phase would not
/// wait for.
fn complete_actions(def: &SceneDef, p: &Playing) -> Vec<u32> {
    let done = def
        .actions
        .iter()
        .zip(&p.acts)
        .filter(|(_, a)| a.lets_end());
    done.map(|(d, _)| d.id).collect()
}

/// The actions that end in the current phase are over.
fn end_actions(def: &SceneDef, p: &mut Playing, out: &mut Vec<Effect>) {
    for (i, act) in p.acts.iter_mut().enumerate() {
        if def.actions.get(i).is_some_and(|a| a.end == p.phase) {
            if matches!(act, Act::Package { .. }) {
                out.push(Effect::LetGo { action: i });
            }
            *act = Act::Done;
        }
    }
}

fn finish(def: &SceneDef, p: &mut Playing, out: &mut Vec<Effect>) {
    stop(p, out);
    out.push(Effect::Event("OnEnd"));
    out.extend(def.end.clone().map(Effect::Fragment));
    out.push(Effect::Ended);
}

/// Lets go of what the scene holds: its packages.
pub(crate) fn stop(p: &mut Playing, out: &mut Vec<Effect>) {
    for (i, a) in p.acts.iter_mut().enumerate() {
        if matches!(a, Act::Package { .. }) {
            out.push(Effect::LetGo { action: i });
        }
        *a = Act::Done;
    }
}

/// The actions that begin in the running phase begin (those a save left
/// not done begin again). `packages`: only the package actions.
fn begin_actions(
    def: &SceneDef,
    p: &mut Playing,
    stage: &mut dyn Stage,
    out: &mut Vec<Effect>,
    packages: bool,
) {
    for (i, a) in def.actions.iter().enumerate() {
        // A looping line whose pause is over begins again.
        let again = matches!(p.acts[i], Act::Loop(left) if left <= 0.0);
        if (p.acts[i] != Act::Idle && !again) || a.start > p.phase || a.end < p.phase {
            continue;
        }
        if packages && !matches!(a.kind, ActionKind::Package(_)) {
            continue;
        }
        // An actor the scene began without (a timer has none).
        if !matches!(a.kind, ActionKind::Timer(_)) && p.without.contains(&a.alias) {
            p.acts[i] = Act::Done;
            continue;
        }
        let who = match a.kind {
            ActionKind::Say(_) => stage.speaker(a.alias),
            _ => stage.actor(a.alias),
        };
        p.look_of(def, i);
        p.acts[i] = match (&a.kind, who) {
            (ActionKind::Say(topic), Some(actor)) => {
                // Talking to oneself is not facing anyone.
                let target = stage.target(a.target).filter(|t| *t != actor);
                out.push(Effect::Say {
                    action: i,
                    actor,
                    topic: *topic,
                    stage: SayStage {
                        target,
                        face_target: a.face && target.is_some(),
                        in_head: false,
                        ..SayStage::default()
                    },
                });
                Act::Say { held: 0.0, again }
            }
            (ActionKind::Package(package), Some(actor)) => {
                out.push(Effect::Package {
                    action: i,
                    actor,
                    package: *package,
                });
                Act::Package {
                    held: 0.0,
                    ready: false,
                }
            }
            (ActionKind::Timer(t), _) => Act::Timer(*t),
            _ => Act::Done,
        };
    }
}

/// Time passes for the timers, and for the lines and packages waited for.
fn run_actions(def: &SceneDef, p: &mut Playing, stage: &mut dyn Stage, dt: f32) {
    for (a, d) in p.acts.iter_mut().zip(&def.actions) {
        match a {
            Act::Timer(left) => {
                *left -= dt;
                if *left <= 0.0 {
                    *a = Act::Done;
                }
            }
            Act::Say { held, .. } => {
                *held += dt;
                if *held >= SAY_WAIT {
                    *a = Act::Done;
                }
            }
            Act::Loop(left) => *left = (*left - dt).max(0.0),
            Act::Package { held, ready } if !*ready => {
                // One who fights cannot get there: the wait does not run.
                if stage.doing(d.alias) & BEHAVIOUR_COMBAT_END == 0 {
                    *held += dt;
                }
                // The host tells the arrival ([`Playing::arrived`]).
                *ready = *held >= PACKAGE_WAIT;
            }
            _ => {}
        }
    }
}

// ----------------------------------------------------------------- state

/// What the runtime keeps of scenes.
#[derive(Default)]
pub(crate) struct Scenes {
    defs: HashMap<GlobalFormId, Option<Arc<SceneDef>>>,
    /// The scenes of each quest (the scene records read once).
    by_quest: Option<HashMap<GlobalFormId, Vec<GlobalFormId>>>,
    pub playing: BTreeMap<GlobalFormId, Playing>,
    /// Lines being said for scenes: request number to scene and action.
    pub lines: BTreeMap<u32, (GlobalFormId, usize)>,
    /// The package each actor in a scene runs, and the scene and action
    /// that gave it.
    pub packages: BTreeMap<GlobalFormId, (GlobalFormId, usize, GlobalFormId)>,
    /// The packages' owner quests read so far.
    owners: HashMap<GlobalFormId, Option<GlobalFormId>>,
    /// Scenes to start if their conditions pass once the scripts have
    /// run: repeating ones that ended, and those whose conditions read
    /// script variables, asked where there was no VM. The next run of the
    /// scripts empties it; a save made before keeps it.
    starting: Vec<GlobalFormId>,
    /// While a scene is stepped: it and its complete actions.
    stepping: Option<(GlobalFormId, Vec<u32>)>,
    /// Fragments and events waiting for the VM.
    pub work: Vec<SceneWork>,
}

/// Scripts of a scene to run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SceneWork {
    /// The fragment, and the quest to stop when it ends.
    Fragment(GlobalFormId, Fragment, Option<GlobalFormId>),
    /// A phase's completion fragment, which its scene waits for.
    Completion(GlobalFormId, Fragment),
    Event(GlobalFormId, &'static str),
}

impl Scenes {
    /// What a load starts over from: nothing plays.
    pub fn clear(&mut self) {
        self.playing.clear();
        self.lines.clear();
        self.packages.clear();
        self.starting.clear();
        self.work.clear();
    }
}

struct Here<'a> {
    st: &'a mut State,
    quest: GlobalFormId,
    /// The scene stepped, which is out of the list while it is.
    scene: GlobalFormId,
    /// For conditions on script variables.
    vm: &'a Vm,
}

impl Here<'_> {
    /// What fills `alias` of the scene's quest.
    fn filled(&mut self, alias: i32) -> Option<GlobalFormId> {
        let alias = u32::try_from(alias).ok()?;
        let slot = self.st.alias_slot(self.quest, alias)?;
        self.st.aliases[slot].filled
    }

    /// `conditions`, with `complete` as the scene's complete actions.
    fn ask(&mut self, conditions: &[Cond], complete: &[u32], strict: bool) -> bool {
        self.st.scenes.stepping = Some((self.scene, complete.to_vec()));
        let (quest, who, vm) = (self.quest, Subjects::default(), Some(self.vm));
        let yes = if strict {
            self.st.evaluate_strict(quest, conditions, who, vm)
        } else {
            self.st.evaluate_for(quest, conditions, who, vm)
        };
        self.st.scenes.stepping = None;
        yes
    }
}

impl Stage for Here<'_> {
    fn passes(&mut self, conditions: &[Cond], complete: &[u32]) -> bool {
        self.ask(conditions, complete, false)
    }

    fn met(&mut self, conditions: &[Cond], complete: &[u32]) -> bool {
        self.ask(conditions, complete, true)
    }

    fn actor(&mut self, alias: i32) -> Option<GlobalFormId> {
        let actor = self.filled(alias)?;
        // Something to act: a placed actor that is not dead.
        (self.st.npc_base(actor).is_some() && self.st.is_dead(actor) != Some(true)).then_some(actor)
    }

    fn speaker(&mut self, alias: i32) -> Option<GlobalFormId> {
        let who = self.filled(alias)?;
        if self.st.npc_base(who).is_some() {
            return self.actor(alias);
        }
        // An object, placed and not disabled or deleted.
        // TODO(unverified): that the original has a disabled one say
        // nothing.
        (self.st.reference(who).is_some() && !self.st.is_disabled(who)).then_some(who)
    }

    fn gone(&mut self, alias: i32) -> bool {
        self.filled(alias)
            .is_some_and(|actor| self.st.is_dead(actor) == Some(true) || self.st.is_disabled(actor))
    }

    fn doing(&mut self, alias: i32) -> u32 {
        self.filled(alias)
            .map_or(0, |actor| self.st.scene_doing(actor))
    }

    fn target(&mut self, alias: i32) -> Option<GlobalFormId> {
        let t = self.filled(alias)?;
        // The player is a target too; a dead one is not looked at.
        (t == self.st.player || self.st.npc_base(t).is_some())
            .then_some(t)
            .filter(|t| self.st.is_dead(*t) != Some(true))
    }
}

impl State {
    /// The scene `id`, read once.
    pub(crate) fn scene_def(&mut self, id: GlobalFormId) -> Option<Arc<SceneDef>> {
        if let Some(d) = self.scenes.defs.get(&id) {
            return d.clone();
        }
        let d = SceneDef::load(self, id).map(Arc::new);
        // Past the limit the definition is read again next time.
        if self.scenes.defs.len() < 8192 {
            self.scenes.defs.insert(id, d.clone());
        }
        d
    }

    /// Who the playing scenes have look at whom.
    fn scene_looks(&mut self) -> Vec<(GlobalFormId, GlobalFormId)> {
        let playing: Vec<GlobalFormId> = self.scenes.playing.keys().copied().collect();
        let mut out = Vec::new();
        for id in playing {
            let Some(def) = self.scene_def(id) else {
                continue;
            };
            let (Some(quest), Some(p)) = (def.quest, self.scenes.playing.get(&id)) else {
                continue;
            };
            let looks: Vec<(i32, usize)> = (p.looks.iter())
                .filter(|(a, _)| !p.without.contains(a))
                .map(|(&a, &i)| (a, i))
                .collect();
            for (alias, i) in looks {
                let mut filled = |alias: i32| {
                    let slot = self.alias_slot(quest, u32::try_from(alias).ok()?)?;
                    self.aliases[slot].filled
                };
                let Some(actor) = filled(alias) else {
                    continue;
                };
                let target = match def.actions.get(i).and_then(|a| a.look) {
                    Some(LookAt::Alias(t)) => filled(t),
                    Some(LookAt::Player) => Some(self.player),
                    None => None,
                };
                if let Some(t) = target.filter(|&t| t != actor) {
                    out.push((actor, t));
                }
            }
        }
        out
    }

    /// The behaviour flags that apply to `actor` now: a dead one is only
    /// dead, whatever its combat was left at.
    fn scene_doing(&mut self, actor: GlobalFormId) -> u32 {
        if self.is_dead(actor) == Some(true) {
            return BEHAVIOUR_DEATH_END;
        }
        let mut now = 0;
        if self.combat_target(actor).is_some() {
            now |= BEHAVIOUR_COMBAT_PAUSE | BEHAVIOUR_COMBAT_END;
        }
        if self.dialogue.with == Some(actor) {
            now |= BEHAVIOUR_DIALOGUE_PAUSE | BEHAVIOUR_DIALOGUE_END;
        }
        now
    }

    /// Who fills the roles of `def`, with each role.
    fn scene_cast(&mut self, def: &SceneDef) -> Vec<(ActorDef, GlobalFormId)> {
        let Some(quest) = def.quest else {
            return Vec::new();
        };
        def.actors
            .iter()
            .filter_map(|a| {
                let slot = self.alias_slot(quest, u32::try_from(a.alias).ok()?)?;
                Some((*a, self.aliases[slot].filled?))
            })
            .collect()
    }

    /// Who the playing scenes have: each role and the actor in it.
    fn scene_roles(&mut self) -> Vec<(ActorDef, GlobalFormId)> {
        let playing: Vec<_> = (self.scenes.playing.iter())
            .map(|(&s, p)| (s, p.without.clone()))
            .collect();
        let mut out = Vec::new();
        for (scene, without) in playing {
            if let Some(def) = self.scene_def(scene) {
                let cast = self.scene_cast(&def).into_iter();
                out.extend(cast.filter(|(a, _)| !without.contains(&a.alias)));
            }
        }
        out
    }

    /// The scenes playing that `actor` has a part in, each with the phase it
    /// is at, in FormID order.
    pub(crate) fn parts_of(&mut self, actor: GlobalFormId) -> Vec<(GlobalFormId, u32)> {
        let playing: Vec<_> = (self.scenes.playing.iter())
            .map(|(&s, p)| (s, p.phase, p.without.clone()))
            .collect();
        let mut out = Vec::new();
        for (scene, phase, without) in playing {
            let cast = self.scene_def(scene).map(|d| self.scene_cast(&d));
            let mut cast = cast.into_iter().flatten();
            if cast.any(|(a, who)| who == actor && !without.contains(&a.alias)) {
                out.push((scene, phase));
            }
        }
        out.sort_unstable();
        out
    }

    /// Whether the living `actor` may not be activated: a scene it plays in
    /// says so.
    pub(crate) fn scene_bars_activation(&mut self, actor: GlobalFormId) -> bool {
        self.is_dead(actor) != Some(true)
            && (self.scene_roles().iter())
                .any(|(a, who)| *who == actor && a.flags & ACTOR_NO_PLAYER_ACTIVATION != 0)
    }

    /// The aliases scene `def`, about to start, does without: the
    /// "Optional" actors another scene has.
    fn scene_leaves_out(&mut self, def: &SceneDef) -> Vec<i32> {
        let cast = self.scene_cast(def);
        if cast.iter().all(|(a, _)| a.flags & ACTOR_OPTIONAL == 0) {
            return Vec::new();
        }
        let taken = self.scene_roles();
        let player = self.player;
        let mut out: Vec<i32> = cast
            .into_iter()
            .filter(|(a, who)| {
                a.flags & ACTOR_OPTIONAL != 0
                    && *who != player
                    && taken.iter().any(|(_, t)| t == who)
            })
            .map(|(a, _)| a.alias)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The quest a package belongs to (`QNAM`), read once.
    fn package_owner(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(q) = self.scenes.owners.get(&id) {
            return *q;
        }
        let world = self.world.clone();
        let quest = world
            .with_record(id, |info, body| {
                let quest = Pack::decode(body, false).ok()?.owner_quest?;
                quest.resolve(world.load_order(), info.plugin).ok()
            })
            .and_then(Result::ok)
            .flatten();
        // At most one entry a `PACK` record.
        self.scenes.owners.insert(id, quest);
        quest
    }

    /// Reads which scenes belong to which quest (about 2000 records in the
    /// masters), so a quest starting does not.
    pub(crate) fn warm_scenes(&mut self) {
        self.scenes_of(GlobalFormId::NULL);
    }

    fn scenes_of(&mut self, quest: GlobalFormId) -> Vec<GlobalFormId> {
        if self.scenes.by_quest.is_none() {
            let world = self.world.clone();
            let order = world.load_order();
            let mut map: HashMap<GlobalFormId, Vec<GlobalFormId>> = HashMap::new();
            for id in world.ids_with_signature(*b"SCEN") {
                let q = world.with_record(id, |info, body| {
                    Scen::decode(body, info.localized)
                        .ok()
                        .and_then(|s| s.quest)
                        .and_then(|q| q.resolve(order, info.plugin).ok())
                });
                if let Some(Ok(Some(q))) = q {
                    map.entry(q).or_default().push(id);
                }
            }
            self.scenes.by_quest = Some(map);
        }
        self.scenes
            .by_quest
            .as_ref()
            .and_then(|m| m.get(&quest))
            .cloned()
            .unwrap_or_default()
    }

    /// A quest started: its scenes flagged to begin with it do.
    pub(crate) fn quest_scenes_start(&mut self, quest: GlobalFormId) {
        for id in self.scenes_of(quest) {
            if self.scene_def(id).is_some_and(|d| d.begins_on_quest_start) {
                self.start_scene(id, false);
            }
        }
    }

    /// A quest stopped: its scenes end.
    pub(crate) fn quest_scenes_stop(&mut self, quest: GlobalFormId) {
        let ids: Vec<_> = self
            .scenes
            .playing
            .keys()
            .copied()
            .filter(|s| {
                self.scenes
                    .defs
                    .get(s)
                    .and_then(|d| d.as_ref())
                    .is_some_and(|d| d.quest == Some(quest))
            })
            .collect();
        // TODO(unverified): whether a scene stopped with its quest gets
        // its end fragment and `OnEnd`; here it gets neither (quiet).
        for id in ids {
            self.stop_scene(id, true);
        }
    }

    /// `Scene.Start` (`force`: `ForceStart`, which does not look at the
    /// scene's conditions) where there is no VM to hand: from a native, or
    /// as a quest starts. A scene whose conditions read script variables
    /// (5 of the masters') is noted and answered by
    /// [`State::start_waiting_scenes`].
    pub fn start_scene(&mut self, id: GlobalFormId, force: bool) -> bool {
        let reads = |c: &Cond| matches!(c.function, 629 | 630);
        if !force
            && self
                .scene_def(id)
                .is_some_and(|d| d.conditions.iter().any(reads))
        {
            self.start_again(id);
            return false;
        }
        self.play_scene(id, force, None)
    }

    /// Notes `id` for [`State::start_waiting_scenes`].
    fn start_again(&mut self, id: GlobalFormId) {
        if self.scenes.starting.len() < MAX_PLAYING && !self.scenes.starting.contains(&id) {
            self.scenes.starting.push(id);
        }
    }

    /// Starts those noted by [`State::start_scene`] whose conditions pass.
    pub(crate) fn start_waiting_scenes(&mut self, vm: &Vm) {
        for id in std::mem::take(&mut self.scenes.starting) {
            self.play_scene(id, false, Some(vm));
        }
    }

    /// Plays scene `id`. False when it does not play: it is not a scene,
    /// its quest is not running, it plays already, too many play, or
    /// (not `force`d) its conditions fail.
    pub(crate) fn play_scene(&mut self, id: GlobalFormId, force: bool, vm: Option<&Vm>) -> bool {
        let Some(def) = self.scene_def(id) else {
            return false;
        };
        let Some(quest) = def.quest else {
            return false;
        };
        if !self.quests.get(&quest).is_some_and(|q| q.running)
            || self.scenes.playing.contains_key(&id)
            || self.scenes.playing.len() >= MAX_PLAYING
        {
            return false;
        }
        if !force && !self.evaluate(quest, &def.conditions, None, vm) {
            return false;
        }
        if !force && def.repeats {
            // One its actors would end at once waits to repeat, rather
            // than starting and ending at every update; with one of them
            // dead it does not repeat.
            let cast = self.scene_cast(&def);
            let ends = cast.into_iter().fold(0, |n, (role, a)| {
                n | (self.scene_doing(a) & role.behaviour & ENDS)
            });
            if ends != 0 {
                if ends & BEHAVIOUR_DEATH_END == 0 {
                    self.start_again(id);
                }
                return false;
            }
        }
        let mut p = Playing::new(&def);
        if !force {
            p.without = self.scene_leaves_out(&def);
        }
        self.scenes.playing.insert(id, p);
        true
    }

    /// `Scene.Stop`: the scene ends. False when it was not playing.
    pub fn stop_scene(&mut self, id: GlobalFormId, quiet: bool) -> bool {
        // Nor does one waiting to start: an end fragment that stops its
        // own scene ends the repeating.
        self.scenes.starting.retain(|s| *s != id);
        let Some(mut p) = self.scenes.playing.remove(&id) else {
            return false;
        };
        let Some(def) = self.scene_def(id) else {
            return true;
        };
        let mut out = Vec::new();
        stop(&mut p, &mut out);
        if !quiet {
            out.push(Effect::Event("OnEnd"));
            out.extend(def.end.clone().map(Effect::Fragment));
        }
        self.apply_scene_effects(id, &def, out);
        self.drop_scene_lines(id);
        true
    }

    /// The lines said for scene `id` are no more waited for.
    fn drop_scene_lines(&mut self, id: GlobalFormId) {
        let dialogue = &mut self.dialogue;
        self.scenes.lines.retain(|&request, (s, _)| {
            let keep = *s != id;
            if !keep {
                dialogue.drop_say_target(request);
            }
            keep
        });
    }

    /// Lets every playing scene go on by `dt` seconds.
    pub(crate) fn update_scenes(&mut self, dt: f32, vm: &Vm) {
        if self.scenes.playing.is_empty() {
            return;
        }
        let ids: Vec<_> = self.scenes.playing.keys().copied().collect();
        for id in ids {
            let Some(def) = self.scene_def(id) else {
                self.scenes.playing.remove(&id);
                continue;
            };
            let quest = def.quest.unwrap_or(GlobalFormId::NULL);
            // A scene whose quest stopped is over.
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                self.stop_scene(id, true);
                continue;
            }
            let Some(mut p) = self.scenes.playing.remove(&id) else {
                continue;
            };
            let out = step(
                &def,
                &mut p,
                dt,
                &mut Here {
                    st: self,
                    quest,
                    scene: id,
                    vm,
                },
            );
            self.scenes.playing.insert(id, p);
            self.apply_scene_effects(id, &def, out);
        }
    }

    fn apply_scene_effects(&mut self, id: GlobalFormId, def: &SceneDef, out: Vec<Effect>) {
        let mut let_go = Vec::new();
        for e in out {
            match e {
                Effect::Say {
                    action,
                    actor,
                    topic,
                    mut stage,
                } => {
                    let looped = |i: usize| {
                        let a = def.actions.get(i);
                        a.is_some_and(|a| a.loops.is_some() && a.alias == def.actions[action].alias)
                    };
                    stage.cuts = (self.scenes.lines.iter())
                        .find(|(_, (s, i))| *s == id && looped(*i))
                        .map(|(&request, _)| request);
                    let request =
                        self.queue_say_staged(actor, topic, crate::dialogue::SayFor::Scene, stage);
                    match request {
                        Some(r) => {
                            self.scenes.lines.insert(r, (id, action));
                        }
                        // The queue is full: the action is skipped.
                        None => self.scene_said(id, action),
                    }
                }
                Effect::Package {
                    action,
                    actor,
                    package,
                } => {
                    if self.scenes.packages.len() < MAX_PLAYING * 8 {
                        self.scenes.packages.insert(actor, (id, action, package));
                    }
                }
                Effect::LetGo { action } => {
                    self.scenes.packages.retain(|&actor, (s, a, _)| {
                        let gone = *s == id && *a == action;
                        if gone {
                            let_go.push(actor);
                        }
                        !gone
                    });
                }
                Effect::Fragment(f) => self.scenes.work.push(SceneWork::Fragment(id, f, None)),
                Effect::Completion(f) => self.scenes.work.push(SceneWork::Completion(id, f)),
                Effect::Event(name) => self.scenes.work.push(SceneWork::Event(id, name)),
                Effect::Ended => {
                    self.scenes.playing.remove(&id);
                    self.drop_scene_lines(id);
                    // It starts over if its conditions hold, after the
                    // scripts have run: not within this step, so a scene
                    // that ends at once takes a turn an update.
                    if def.repeats {
                        self.start_again(id);
                    }
                    if def.stops_quest_on_end
                        && let Some(q) = def.quest
                    {
                        self.stop_quest_after_end(id, def, q);
                    }
                }
            }
        }
        self.give_back(let_go);
    }

    /// Stops scene `id`'s quest `q` once the end fragment just queued has
    /// run (at once without one), as a shut-down stage does: stopped
    /// before, the fragment would find no aliases, and a `SetStage` in it
    /// would start the quest again.
    fn stop_quest_after_end(&mut self, id: GlobalFormId, def: &SceneDef, q: GlobalFormId) {
        let end = self.scenes.work.iter_mut().rev().find_map(|w| match w {
            SceneWork::Fragment(s, f, stop) if *s == id && Some(&*f) == def.end.as_ref() => {
                Some(stop)
            }
            _ => None,
        });
        match end {
            Some(stop) => *stop = Some(q),
            None => self.stop_quest(q),
        }
    }

    /// The line of request `request` is over: the scene action it was for
    /// is done.
    pub(crate) fn scene_line_over(&mut self, request: u32) {
        if let Some((scene, action)) = self.scenes.lines.remove(&request) {
            self.scene_said(scene, action);
        }
    }

    /// The line of action `action` of scene `id` is over.
    fn scene_said(&mut self, id: GlobalFormId, action: usize) {
        let loops = self
            .scene_def(id)
            .and_then(|d| d.actions.get(action).and_then(|a| a.loops));
        let pause = loops.map(|(min, max)| min + self.random_fraction() * (max - min));
        if let Some(p) = self.scenes.playing.get_mut(&id) {
            p.said(action, pause);
        }
    }

    /// The completion fragment scene `id` waits for runs as `stack`.
    pub(crate) fn scene_held_by(&mut self, id: GlobalFormId, stack: u64) {
        if let Some(p) = self.scenes.playing.get_mut(&id) {
            p.held_by(stack);
        }
    }

    /// The scenes waiting for fragments that are no more `running` go on.
    pub(crate) fn release_scenes(&mut self, running: impl Fn(u64) -> bool) {
        for p in self.scenes.playing.values_mut() {
            p.release(&running);
        }
    }

    /// The actors that were asked to run a scene package, and which.
    pub(crate) fn scene_package_list(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        self.scenes
            .packages
            .iter()
            .map(|(a, (_, _, p))| (*a, *p))
            .collect()
    }

    /// Whether the action numbered `action` of scene `id` is complete:
    /// it is done, or its actor reached what its package sends it to.
    /// False for a scene that does not play (TODO(unverified)). None for a
    /// number none of its actions has: three of the masters' phases ask
    /// only for one (`000D0594` in the opening's tower, `000D45ED`,
    /// `00080B7C`), and with "no" would never end. TODO(unverified): what
    /// the original answers.
    pub(crate) fn scene_action_complete(&mut self, id: GlobalFormId, action: u32) -> Option<bool> {
        let def = self.scene_def(id)?;
        if !def.actions.iter().any(|a| a.id == action) {
            return None;
        }
        if let Some((scene, complete)) = &self.scenes.stepping
            && *scene == id
        {
            return Some(complete.contains(&action));
        }
        let p = self.scenes.playing.get(&id);
        Some(p.is_some_and(|p| complete_actions(&def, p).contains(&action)))
    }

    /// An actor has one scene package: the last given. When that one is
    /// let go, a scene still running a package action for it gives its
    /// own again, with the answer its conditions had. Of several such
    /// actions the last by scene form id, then by place in the scene, is
    /// given, whichever was given last (TODO(unverified): what the
    /// original does with an actor two scenes have).
    fn give_back(&mut self, mut actors: Vec<GlobalFormId>) {
        actors.retain(|a| !self.scenes.packages.contains_key(a));
        if actors.is_empty() {
            return;
        }
        let ids: Vec<_> = self.scenes.playing.keys().copied().collect();
        for id in ids {
            let (Some(def), Some(p)) = (self.scene_def(id), self.scenes.playing.get(&id)) else {
                continue;
            };
            let running: Vec<_> = (def.actions.iter().zip(&p.acts).enumerate())
                .filter_map(|(i, (a, act))| match (&a.kind, act) {
                    (ActionKind::Package(package), Act::Package { .. }) => {
                        Some((i, a.alias, *package))
                    }
                    _ => None,
                })
                .collect();
            let quest = def.quest.unwrap_or(GlobalFormId::NULL);
            for (action, alias, package) in running {
                let alias = u32::try_from(alias).ok();
                let actor = alias
                    .and_then(|a| self.alias_slot(quest, a))
                    .and_then(|slot| self.aliases[slot].filled);
                if let Some(actor) = actor.filter(|a| actors.contains(a)) {
                    self.scenes.packages.insert(actor, (id, action, package));
                }
            }
        }
    }

    /// The host says `actor` reached its scene package.
    pub(crate) fn scene_arrived(&mut self, actor: GlobalFormId) {
        let Some(&(scene, action, _)) = self.scenes.packages.get(&actor) else {
            return;
        };
        if let Some(p) = self.scenes.playing.get_mut(&scene) {
            p.arrived(action);
        }
    }
}

// ----------------------------------------------------------------- saves

/// What a save keeps of a playing scene.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayingSnapshot {
    pub scene: GlobalFormId,
    /// Its begin fragment ran.
    pub began: bool,
    /// The phase it is at.
    pub phase: u32,
    /// The phase began.
    pub begun: bool,
    /// The actions that are done, by their place in the scene, ascending.
    pub done: Vec<u32>,
    /// The timers running: action and seconds left, ascending by action.
    pub timers: Vec<(u32, f32)>,
    /// The stacks of the completion fragment the phase waits for.
    pub after: Vec<u64>,
    /// The aliases it began without ("Optional"), ascending.
    pub without: Vec<u32>,
    /// The answers of the package actions asked their conditions and not
    /// done: action and whether it runs, ascending by action.
    pub asked: Vec<(u32, bool)>,
}

/// What a save keeps of scenes ([`crate::RuntimeSnapshot::scenes`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneSnapshot {
    /// The scenes playing, ascending by scene.
    pub playing: Vec<PlayingSnapshot>,
    /// The scenes still to be asked whether they start, in the order
    /// noted: a quest the host started since the scripts last ran.
    pub starting: Vec<GlobalFormId>,
}

/// Whether `v` is strictly ascending and below [`MAX_ACTIONS`].
fn ascending(v: impl Iterator<Item = u32>) -> bool {
    let mut last = None;
    for i in v {
        if i as usize >= MAX_ACTIONS || last.is_some_and(|l| l >= i) {
            return false;
        }
        last = Some(i);
    }
    true
}

impl SceneSnapshot {
    /// Whether a save may hold this: what a decoder refuses. A scene
    /// listed twice or out of order, more scenes than [`MAX_PLAYING`], a
    /// phase or an action past the limits, an action both done and on a
    /// timer, a timer that is not a finite number of seconds in range.
    /// [`crate::Runtime::restore`] drops what does not fit its scenes
    /// instead.
    pub fn check(&self) -> Result<(), String> {
        if self.playing.len() > MAX_PLAYING {
            return Err(format!("{} scenes playing", self.playing.len()));
        }
        if self.playing.windows(2).any(|w| w[0].scene >= w[1].scene) {
            return Err("a scene twice or out of order".into());
        }
        let mut waiting = std::collections::BTreeSet::new();
        if self.starting.len() > MAX_PLAYING || !self.starting.iter().all(|s| waiting.insert(s)) {
            return Err("too many scenes waiting to start, or one twice".into());
        }
        for p in &self.playing {
            if p.after.len() > MAX_HELD {
                return Err(format!("{} fragments waited for", p.after.len()));
            }
            if p.without.len() > MAX_ACTORS || p.without.windows(2).any(|w| w[0] >= w[1]) {
                return Err("actors left out: too many or out of order".into());
            }
            if p.without.iter().any(|&a| i32::try_from(a).is_err()) {
                return Err("an actor left out out of range".into());
            }
            if !ascending(p.asked.iter().map(|a| a.0)) {
                return Err("answers out of order or out of range".into());
            }
            if p.asked.iter().any(|a| p.done.binary_search(&a.0).is_ok()) {
                return Err("an action done and asked".into());
            }
            if p.phase as usize >= MAX_PHASES {
                return Err(format!("phase {}", p.phase));
            }
            if !ascending(p.done.iter().copied()) {
                return Err("done actions out of order or out of range".into());
            }
            if !ascending(p.timers.iter().map(|t| t.0)) {
                return Err("timers out of order or out of range".into());
            }
            if p.timers.iter().any(|t| !(0.0..=MAX_TIMER).contains(&t.1)) {
                return Err("a timer out of range".into());
            }
            if p.timers.iter().any(|t| p.done.binary_search(&t.0).is_ok()) {
                return Err("an action done and on a timer".into());
            }
        }
        Ok(())
    }
}

impl Scenes {
    pub(crate) fn snapshot(&self) -> SceneSnapshot {
        SceneSnapshot {
            starting: self.starting.clone(),
            playing: self
                .playing
                .iter()
                .map(|(&scene, p)| PlayingSnapshot {
                    scene,
                    began: p.began,
                    phase: p.phase,
                    begun: p.begun,
                    done: (0..p.acts.len() as u32)
                        .filter(|&i| p.acts[i as usize] == Act::Done)
                        .collect(),
                    timers: p
                        .acts
                        .iter()
                        .enumerate()
                        .filter_map(|(i, a)| match a {
                            Act::Timer(t) => Some((i as u32, t.max(0.0))),
                            _ => None,
                        })
                        .collect(),
                    after: p.after.clone().unwrap_or_default(),
                    without: p
                        .without
                        .iter()
                        .filter_map(|&a| u32::try_from(a).ok())
                        .collect(),
                    asked: p
                        .answers
                        .iter()
                        .filter(|&(&i, _)| p.acts.get(i as usize).is_some_and(|a| *a != Act::Done))
                        .map(|(&i, &held)| (i, held))
                        .collect(),
                })
                .collect(),
        }
    }
}

impl State {
    /// Puts back the scenes of a save: those the load order still has, at
    /// a phase it still has, of a quest that runs.
    pub(crate) fn restore_scenes(&mut self, snap: &SceneSnapshot) {
        self.scenes.clear();
        for &id in &snap.starting {
            if self.scene_def(id).is_some() {
                self.start_again(id);
            }
        }
        for s in snap.playing.iter().take(MAX_PLAYING) {
            let Some(def) = self.scene_def(s.scene) else {
                continue;
            };
            let running = def
                .quest
                .is_some_and(|q| self.quests.get(&q).is_some_and(|q| q.running));
            if !running || s.phase as usize >= def.phases.len() {
                continue;
            }
            let mut p = Playing::restored(&def, s.phase, &s.done, &s.timers);
            p.began = s.began;
            p.begun = s.begun;
            p.answers = (s.asked.iter().copied())
                .filter(|&(i, _)| (i as usize) < p.acts.len())
                .collect();
            p.without = (s.without.iter())
                .filter_map(|&a| i32::try_from(a).ok())
                .collect();
            // A fragment the VM does not have any more lets go of the
            // scene at the next update.
            p.after = (!s.after.is_empty()).then(|| s.after.clone());
            self.scenes.playing.insert(s.scene, p);
        }
    }
}

// --------------------------------------------------------------- natives

/// `Scene.Start()`.
pub(crate) fn scene_start(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    st.start_scene(id, false);
    Ok(Value::None)
}

/// `Scene.ForceStart()`.
pub(crate) fn scene_force_start(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    st.start_scene(id, true);
    Ok(Value::None)
}

/// `Scene.Stop()`.
pub(crate) fn scene_stop(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    st.stop_scene(id, false);
    Ok(Value::None)
}

/// `Scene.IsPlaying()`.
pub(crate) fn scene_is_playing(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    Ok(Value::Bool(st.scenes.playing.contains_key(&id)))
}

/// `Scene.GetOwningQuest()`.
pub(crate) fn scene_owning_quest(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    Ok(match st.scene_def(id).and_then(|d| d.quest) {
        Some(q) => st.form_value(q),
        None => Value::None,
    })
}

/// `Scene.IsActionComplete(int)`: whether the action of that number is
/// complete; false for one the scene does not have.
pub(crate) fn scene_is_action_complete(
    st: &mut State,
    c: &NativeCall<'_>,
) -> Result<Value, String> {
    let id = this_form(c)?;
    let n = match c.args.first() {
        Some(Value::Int(n)) => *n,
        _ => return Ok(Value::Bool(false)),
    };
    let done = u32::try_from(n).is_ok_and(|n| st.scene_action_complete(id, n) == Some(true));
    Ok(Value::Bool(done))
}

// --------------------------------------------------------------- runtime

impl crate::Runtime {
    /// Whose head a playing scene has follow whom, as `(actor, target)`
    /// (CK wiki "Scenes Tab", "Headtracking": until another target, or the
    /// scene's end).
    pub fn scene_looks(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        crate::natives::lock(&self.shared).scene_looks()
    }

    /// The scenes playing that `actor` has a part in, each with the phase it
    /// is at.
    pub fn scene_parts(&self, actor: GlobalFormId) -> Vec<(GlobalFormId, u32)> {
        crate::natives::lock(&self.shared).parts_of(actor)
    }

    /// Whether activating the living `actor` is barred by a scene it plays
    /// in ("No Player Activation").
    pub fn scene_bars_activation(&self, actor: GlobalFormId) -> bool {
        crate::natives::lock(&self.shared).scene_bars_activation(actor)
    }

    /// Starts scene `scene` (`force`: without looking at its conditions).
    /// False when it does not play (see `State::play_scene`).
    pub fn start_scene(&mut self, scene: GlobalFormId, force: bool) -> bool {
        crate::natives::lock(&self.shared).play_scene(scene, force, Some(&self.vm))
    }

    /// Stops scene `scene`; false when it was not playing.
    pub fn stop_scene(&mut self, scene: GlobalFormId) -> bool {
        crate::natives::lock(&self.shared).stop_scene(scene, false)
    }

    /// Whether scene `scene` is playing.
    pub fn scene_playing(&self, scene: GlobalFormId) -> bool {
        crate::natives::lock(&self.shared)
            .scenes
            .playing
            .contains_key(&scene)
    }

    /// The phase scene `scene` is at, when it plays.
    pub fn scene_phase(&self, scene: GlobalFormId) -> Option<u32> {
        crate::natives::lock(&self.shared)
            .scenes
            .playing
            .get(&scene)
            .map(|p| p.phase)
    }

    /// The actors that run a package a scene gave them, and which: the
    /// host puts it first in the actor's packages while it is listed
    /// and takes it away when it is not.
    pub fn scene_packages(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        crate::natives::lock(&self.shared).scene_package_list()
    }

    /// The quest whose aliases `package` names, when a scene gave it to
    /// `actor`: the package's owner quest (CK wiki "Package (Form)",
    /// "Owner Quest"), else the scene's (TODO(unverified); the masters have
    /// no package without an owner that names an alias).
    pub fn scene_package_quest(
        &self,
        actor: GlobalFormId,
        package: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let mut st = crate::natives::lock(&self.shared);
        let &(scene, _, given) = st.scenes.packages.get(&actor)?;
        if given != package {
            return None;
        }
        match st.package_owner(package) {
            Some(q) => Some(q),
            None => st.scene_def(scene)?.quest,
        }
    }

    /// Whether the `conditions` of the scene package `actor` was given let
    /// it run: asked the first time, and kept with the action (CK wiki
    /// "Scenes Tab": "the conditions on the packages in this stack are only
    /// checked when the package action starts"), in a save too. None when
    /// no scene gave `actor` this package.
    pub fn scene_package_holds(
        &self,
        quest: Option<GlobalFormId>,
        actor: GlobalFormId,
        package: GlobalFormId,
        conditions: &[Cond],
    ) -> Option<bool> {
        let mut st = crate::natives::lock(&self.shared);
        let &(scene, action, given) = st.scenes.packages.get(&actor)?;
        if given != package {
            return None;
        }
        let action = u32::try_from(action).ok()?;
        if let Some(&held) = st.scenes.playing.get(&scene)?.answers.get(&action) {
            return Some(held);
        }
        let quest = quest.unwrap_or(GlobalFormId::NULL);
        let held = st.evaluate(quest, conditions, Some(actor), Some(&self.vm));
        if let Some(p) = st.scenes.playing.get_mut(&scene) {
            p.answers.insert(action, held);
        }
        Some(held)
    }

    /// Whether the scene package `actor` would run passes: the answer its
    /// action keeps ([`crate::Runtime::scene_package_holds`]), or the
    /// `conditions` asked now for one no scene has given.
    pub fn scene_package_passes(
        &self,
        quest: Option<GlobalFormId>,
        actor: GlobalFormId,
        package: GlobalFormId,
        conditions: &[Cond],
    ) -> bool {
        self.scene_package_holds(quest, actor, package, conditions)
            .unwrap_or_else(|| self.package_conditions_pass(quest, actor, conditions))
    }

    /// The host says `actor` reached its scene package (it is where the
    /// package sends it).
    pub fn scene_package_arrived(&mut self, actor: GlobalFormId) {
        crate::natives::lock(&self.shared).scene_arrived(actor);
    }

    /// Lets `dt` seconds pass for the actors around the player and asks
    /// for the lines whose timers ran out ([`crate::ambient`]).
    pub fn ambient_update(&mut self, dt: f32, nearby: &[crate::ambient::Nearby]) {
        crate::natives::lock(&self.shared).ambient_update(dt, nearby);
    }

    /// The combat AI starts a bash: `actor` says its `BASH` line, if it
    /// may (see [`crate::barks`]). True when it does.
    pub fn bash_bark(&mut self, actor: GlobalFormId) -> bool {
        crate::natives::lock(&self.shared).bark(actor, sky_records::dialogue::SUBTYPE_BASH, false)
    }

    /// The combat AI turns `actor` to run: it says its `FLEE` line.
    pub fn flee_bark(&mut self, actor: GlobalFormId) -> bool {
        crate::natives::lock(&self.shared).flee_bark(actor)
    }

    /// The ambient-line timers the masters set (`GMST`).
    pub fn ambient_timers(&self) -> crate::ambient::Timers {
        crate::natives::lock(&self.shared).ambient_timers()
    }

    /// How many actors have ambient timers (at most
    /// [`crate::ambient::MAX_ACTORS`]).
    pub fn ambient_tracked(&self) -> usize {
        crate::natives::lock(&self.shared).ambient.tracked()
    }

    /// The package `actor` runs, as `GetCurrentPackage` has it.
    pub fn current_package(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        let st = crate::natives::lock(&self.shared);
        st.actors.packages.get(&actor).copied()
    }

    /// The actors saying a line of their own (ambient or a bark) now.
    pub fn ambient_speaking(&self) -> Vec<GlobalFormId> {
        let st = crate::natives::lock(&self.shared);
        st.ambient.speaking.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use sky_conditions::{Against, Param};
    use sky_records::condition::{Operator, RunOn};

    use super::*;

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    /// A condition the fake stage lets pass or not.
    fn gate() -> Vec<Cond> {
        vec![Cond {
            function: 1,
            operator: Some(Operator::Equal),
            or: false,
            swap_subject_target: false,
            against: Against::Float(1.0),
            params: [Param::None, Param::None],
            run_on: RunOn::Subject,
            reference: None,
            param3: 0,
            link_keyword: None,
        }]
    }

    #[derive(Default)]
    struct Fake {
        gates_open: bool,
        /// Actors by alias.
        actors: Vec<(i32, GlobalFormId)>,
        /// What each alias is doing, as behaviour flags.
        doing: Vec<(i32, u32)>,
        /// Aliases whose actor is dead or disabled.
        gone: Vec<i32>,
    }

    impl Stage for Fake {
        fn passes(&mut self, c: &[Cond], _: &[u32]) -> bool {
            c.is_empty() || self.gates_open
        }
        fn met(&mut self, _: &[Cond], _: &[u32]) -> bool {
            self.gates_open
        }
        fn actor(&mut self, alias: i32) -> Option<GlobalFormId> {
            self.actors.iter().find(|a| a.0 == alias).map(|a| a.1)
        }
        fn gone(&mut self, alias: i32) -> bool {
            self.gone.contains(&alias)
        }
        fn doing(&mut self, alias: i32) -> u32 {
            self.doing.iter().find(|a| a.0 == alias).map_or(0, |a| a.1)
        }
        fn target(&mut self, alias: i32) -> Option<GlobalFormId> {
            self.actor(alias)
        }
    }

    fn action(kind: ActionKind, alias: i32, start: u32, end: u32) -> ActionDef {
        ActionDef {
            id: 0,
            kind,
            alias,
            target: -1,
            face: false,
            loops: None,
            look: None,
            start,
            end,
        }
    }

    fn scene(phases: usize, actions: Vec<ActionDef>) -> SceneDef {
        SceneDef {
            phases: vec![PhaseDef::default(); phases],
            actions,
            ..Default::default()
        }
    }

    fn run(def: &SceneDef, p: &mut Playing, dt: f32, f: &mut Fake) -> Vec<Effect> {
        step(def, p, dt, f)
    }

    #[test]
    fn timers_carry_the_scene_through_its_phases_in_order_and_it_ends() {
        let def = scene(
            2,
            vec![
                action(ActionKind::Timer(2.0), 0, 0, 0),
                action(ActionKind::Timer(1.0), 0, 1, 1),
            ],
        );
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        let first = run(&def, &mut p, 0.0, &mut f);
        assert_eq!(first, [Effect::Event("OnBegin")]);
        assert_eq!(p.phase, 0);
        assert!(run(&def, &mut p, 1.9, &mut f).is_empty());
        assert_eq!(p.phase, 0);
        // The timer runs out: phase 1 begins in the same step, with none
        // of the time left over counted twice.
        assert!(run(&def, &mut p, 0.2, &mut f).is_empty());
        assert_eq!(p.phase, 1);
        assert_eq!(p.acts[1], Act::Timer(1.0));
        assert!(run(&def, &mut p, 0.9, &mut f).is_empty());
        let end = run(&def, &mut p, 0.2, &mut f);
        assert_eq!(end, [Effect::Event("OnEnd"), Effect::Ended]);
    }

    #[test]
    fn a_line_is_staged_by_its_target_flag_and_scene() {
        let topic = gid(0x77);
        let mut to_b = action(ActionKind::Say(topic), 6, 0, 0);
        to_b.target = 9;
        to_b.face = true;
        // Talking to itself (the same alias) is facing no one; a target
        // nothing fills is none either.
        let mut to_self = action(ActionKind::Say(topic), 6, 0, 0);
        to_self.target = 6;
        to_self.face = true;
        let mut to_nobody = action(ActionKind::Say(topic), 6, 0, 0);
        to_nobody.target = 3;
        to_nobody.face = true;
        let def = scene(1, vec![to_b, to_self, to_nobody]);
        let mut f = Fake {
            actors: vec![(6, gid(1)), (9, gid(2))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        let out = run(&def, &mut p, 0.0, &mut f);
        let stages: Vec<SayStage> = out
            .iter()
            .filter_map(|e| match e {
                Effect::Say { stage, .. } => Some(*stage),
                _ => None,
            })
            .collect();
        let all = |target, face| SayStage {
            target,
            face_target: face,
            in_head: false,
            shout: false,
            dying: false,
            cuts: None,
        };
        assert_eq!(
            stages,
            [all(Some(gid(2)), true), all(None, false), all(None, false)]
        );
    }

    #[test]
    fn a_looping_line_is_said_again_after_its_pause_until_its_phase_ends() {
        let mut line = action(ActionKind::Say(gid(0x77)), 6, 0, 0);
        line.loops = Some((2.0, 4.0));
        let timer = action(ActionKind::Timer(100.0), 0, 1, 1);
        let mut def = scene(2, vec![line, timer]);
        def.phases[0].done = gate();
        let mut f = Fake {
            actors: vec![(6, gid(1))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        let lines =
            |out: &[Effect]| (out.iter().filter(|e| matches!(e, Effect::Say { .. }))).count();
        assert_eq!(lines(&run(&def, &mut p, 0.0, &mut f)), 1);
        p.said(0, Some(3.0));
        // The pause holds, then the same line again.
        assert_eq!(lines(&run(&def, &mut p, 2.9, &mut f)), 0);
        assert_eq!(lines(&run(&def, &mut p, 0.2, &mut f)), 0);
        assert_eq!(lines(&run(&def, &mut p, 0.1, &mut f)), 1);
        assert_eq!(lines(&run(&def, &mut p, 10.0, &mut f)), 0, "in flight");
        // Said once, it holds no phase: the conditions end it.
        assert_eq!(complete_actions(&def, &p), [0]);
        f.gates_open = true;
        assert_eq!(lines(&run(&def, &mut p, 0.1, &mut f)), 0);
        assert_eq!((p.phase, p.acts[0]), (1, Act::Done));
        p.said(0, Some(1.0));
        assert_eq!(p.acts[0], Act::Done, "a late report starts nothing");
        // Saved while it loops, it is not done: the line is said again.
        let mut loaded = Playing::restored(&def, 0, &[], &[]);
        f.gates_open = false;
        assert_eq!(lines(&run(&def, &mut loaded, 0.0, &mut f)), 1);
    }

    #[test]
    fn a_head_follows_its_target_until_another_and_comes_back_after_a_load() {
        let look = |at, phase| {
            let mut a = action(ActionKind::Skipped, 6, phase, phase);
            a.look = Some(at);
            a
        };
        let timer = |phase| action(ActionKind::Timer(1.0), 0, phase, phase);
        let def = scene(
            3,
            vec![
                look(LookAt::Player, 0),
                timer(0),
                timer(1),
                look(LookAt::Alias(9), 2),
                timer(2),
            ],
        );
        let mut f = Fake {
            actors: vec![(6, gid(1))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        run(&def, &mut p, 0.0, &mut f);
        assert_eq!(p.looks.get(&6), Some(&0));
        run(&def, &mut p, 1.5, &mut f);
        assert_eq!((p.phase, p.looks.get(&6)), (1, Some(&0)), "kept");
        assert_eq!(Playing::restored(&def, 1, &[], &[]).looks, p.looks);
        run(&def, &mut p, 1.5, &mut f);
        assert_eq!(p.looks.get(&6), Some(&3));
        assert_eq!(Playing::restored(&def, 2, &[], &[]).looks, p.looks);
    }

    #[test]
    fn a_dialogue_holds_its_phase_until_the_line_is_over() {
        let topic = gid(0x77);
        let def = scene(
            2,
            vec![
                action(ActionKind::Say(topic), 6, 0, 0),
                action(ActionKind::Say(topic), 9, 1, 1),
            ],
        );
        let mut f = Fake {
            actors: vec![(6, gid(1)), (9, gid(2))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(out.contains(&Effect::Say {
            action: 0,
            actor: gid(1),
            topic,
            stage: SayStage::default(),
        }));
        assert!(
            !out.iter()
                .any(|e| matches!(e, Effect::Say { action: 1, .. }))
        );
        // Time passing does not end it.
        assert!(run(&def, &mut p, 30.0, &mut f).is_empty());
        assert_eq!(p.phase, 0);
        p.said(0, None);
        let out = run(&def, &mut p, 0.0, &mut f);
        assert_eq!(p.phase, 1);
        assert!(out.contains(&Effect::Say {
            action: 1,
            actor: gid(2),
            topic,
            stage: SayStage::default(),
        }));
        p.said(1, None);
        assert_eq!(
            run(&def, &mut p, 0.0, &mut f),
            [Effect::Event("OnEnd"), Effect::Ended]
        );
    }

    #[test]
    fn a_speaker_nothing_fills_is_skipped_and_the_scene_goes_on() {
        let def = scene(1, vec![action(ActionKind::Say(gid(5)), 6, 0, 0)]);
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        let out = run(&def, &mut p, 0.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
        assert!(!out.iter().any(|e| matches!(e, Effect::Say { .. })));
    }

    #[test]
    fn completion_conditions_hold_a_phase() {
        let mut def = scene(2, vec![action(ActionKind::Timer(0.0), 0, 0, 0)]);
        def.phases[0].done = gate();
        def.phases[1].start = gate();
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        // The timer is done, but the completion conditions fail.
        run(&def, &mut p, 1.0, &mut f);
        assert_eq!(p.phase, 0);
        f.gates_open = true;
        // Phase 0 ends, phase 1's start passes, and it has nothing to wait
        // for: the scene is over.
        let out = run(&def, &mut p, 0.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn completion_conditions_end_a_phase_whatever_its_actions_do() {
        let pack = gid(0x99);
        let mut def = scene(
            1,
            vec![
                action(ActionKind::Timer(300.0), 0, 0, 0),
                action(ActionKind::Package(pack), 0, 0, 0),
            ],
        );
        def.phases[0].done = gate();
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        f.actors = vec![(0, gid(0x10))];
        run(&def, &mut p, 1.0, &mut f);
        assert_eq!(p.phase, 0);
        f.gates_open = true;
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(out.contains(&Effect::LetGo { action: 1 }));
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn a_phase_whose_start_conditions_fail_is_skipped() {
        let pack = gid(0x99);
        // A package over phases 0 and 1, a line in the skipped phase 1
        // only, and a package that starts in it and goes on into phase 2.
        let mut def = scene(
            3,
            vec![
                action(ActionKind::Package(pack), 3, 0, 1),
                action(ActionKind::Say(gid(5)), 3, 1, 1),
                action(ActionKind::Package(pack), 3, 1, 2),
                action(ActionKind::Timer(0.0), 0, 0, 0),
            ],
        );
        def.phases[1].start = gate();
        def.phases[1].on_start = vec![("S".to_owned(), "F".to_owned())];
        def.phases[1].on_done = def.phases[1].on_start.clone();
        let mut f = Fake {
            actors: vec![(3, gid(4))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        let out = run(&def, &mut p, 0.0, &mut f);
        // Phase 0 is over, phase 1 passed by, phase 2 waits for its
        // package: the one spanning into phase 1 is let go, the line is
        // never said, no fragment of phase 1 runs.
        assert_eq!(p.phase, 2);
        assert!(out.contains(&Effect::LetGo { action: 0 }), "{out:?}");
        let said = |e: &Effect| matches!(e, Effect::Say { .. } | Effect::Fragment(_));
        assert!(!out.iter().any(said), "{out:?}");
        assert!(out.contains(&Effect::Package {
            action: 2,
            actor: gid(4),
            package: pack
        }));
        assert_eq!(p.acts[0], Act::Done);
        assert_eq!(p.acts[1], Act::Done);
        // Every phase passed by: the scene is over in the step that began it.
        for ph in &mut def.phases {
            ph.start = gate();
        }
        let out = run(&def, &mut Playing::new(&def), 0.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn a_package_spans_phases_and_holds_its_end_phase_until_the_actor_arrives() {
        let pack = gid(0x99);
        let def = scene(
            2,
            vec![
                action(ActionKind::Package(pack), 3, 0, 1),
                action(ActionKind::Timer(1.0), 0, 0, 0),
            ],
        );
        let mut f = Fake {
            actors: vec![(3, gid(4))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(out.contains(&Effect::Package {
            action: 0,
            actor: gid(4),
            package: pack
        }));
        // It does not hold phase 0: the timer alone ends it.
        run(&def, &mut p, 1.5, &mut f);
        assert_eq!(p.phase, 1);
        // Phase 1 waits for the actor.
        run(&def, &mut p, 5.0, &mut f);
        assert_eq!(p.phase, 1);
        p.arrived(0);
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(out.contains(&Effect::LetGo { action: 0 }));
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn a_package_that_is_never_reached_gives_up_after_the_wait() {
        let def = scene(1, vec![action(ActionKind::Package(gid(9)), 3, 0, 0)]);
        let mut f = Fake {
            actors: vec![(3, gid(4))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        run(&def, &mut p, 0.0, &mut f);
        run(&def, &mut p, PACKAGE_WAIT - 1.0, &mut f);
        assert_eq!(p.phase, 0);
        let out = run(&def, &mut p, 2.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn a_fight_does_not_use_up_the_wait_for_a_package() {
        let def = scene(1, vec![action(ActionKind::Package(gid(9)), 3, 0, 0)]);
        let mut f = Fake {
            actors: vec![(3, gid(4))],
            doing: vec![(3, BEHAVIOUR_COMBAT_PAUSE | BEHAVIOUR_COMBAT_END)],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        run(&def, &mut p, 0.0, &mut f);
        // The scene itself goes on: the actor lets a fight neither pause
        // nor end it.
        run(&def, &mut p, PACKAGE_WAIT + 1.0, &mut f);
        assert_eq!(p.phase, 0);
        f.doing.clear();
        run(&def, &mut p, PACKAGE_WAIT - 1.0, &mut f);
        assert_eq!(p.phase, 0);
        let out = run(&def, &mut p, 2.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn a_line_nobody_reports_over_gives_up_after_the_wait() {
        let def = scene(1, vec![action(ActionKind::Say(gid(5)), 6, 0, 0)]);
        let mut f = Fake {
            actors: vec![(6, gid(1))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        run(&def, &mut p, 0.0, &mut f);
        let out = run(&def, &mut p, SAY_WAIT + 1.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    #[test]
    fn stopping_lets_go_of_the_packages_and_ends_every_action() {
        let def = scene(1, vec![action(ActionKind::Package(gid(9)), 3, 0, 0)]);
        let mut f = Fake {
            actors: vec![(3, gid(4))],
            ..Default::default()
        };
        let mut p = Playing::new(&def);
        run(&def, &mut p, 0.0, &mut f);
        let mut out = Vec::new();
        stop(&mut p, &mut out);
        assert_eq!(out, [Effect::LetGo { action: 0 }]);
        assert!(p.acts.iter().all(|a| *a == Act::Done));
    }

    #[test]
    fn fragments_run_at_the_begin_the_phase_edges_and_the_end() {
        let frag = |n: &str| (n.to_owned(), format!("Fragment_{n}"));
        let mut def = scene(1, vec![action(ActionKind::Timer(0.0), 0, 0, 0)]);
        def.begin = Some(frag("b"));
        def.end = Some(frag("e"));
        def.phases[0].on_start = vec![frag("s")];
        def.phases[0].on_done = vec![frag("d")];
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        let out = run(&def, &mut p, 0.0, &mut f);
        let frags: Vec<_> = out
            .iter()
            .filter_map(|e| match e {
                Effect::Fragment(f) | Effect::Completion(f) => Some(f.0.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(frags, ["b", "s", "d", "e"]);
    }

    #[test]
    fn a_restored_scene_goes_on_from_its_phase_with_what_was_done() {
        let topic = gid(7);
        let def = scene(
            2,
            vec![
                action(ActionKind::Say(topic), 6, 0, 0),
                action(ActionKind::Timer(10.0), 0, 1, 1),
                action(ActionKind::Say(topic), 6, 1, 1),
            ],
        );
        let mut f = Fake {
            actors: vec![(6, gid(1))],
            ..Default::default()
        };
        // In phase 1 with its first line done and its timer at 3 s: the
        // timer goes on, and the line that was not done is said again.
        let mut p = Playing::restored(&def, 1, &[0], &[(1, 3.0)]);
        let out = run(&def, &mut p, 1.0, &mut f);
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0], Effect::Say { action: 2, .. }));
        assert_eq!(p.acts[1], Act::Timer(2.0));
        // No second begin.
        assert!(!out.contains(&Effect::Event("OnBegin")));
    }

    #[test]
    fn a_scene_with_actions_past_its_phases_is_clamped_by_the_loader() {
        // The decoder's phases can be fewer than the actions need.
        let def = scene(3, vec![action(ActionKind::Timer(0.0), 0, 2, 2)]);
        let (mut p, mut f) = (Playing::new(&def), Fake::default());
        let out = run(&def, &mut p, 0.0, &mut f);
        assert_eq!(out.last(), Some(&Effect::Ended));
    }

    /// A scene of a line (alias 6), a package (alias 9) and a timer, whose
    /// actor 6 has `behaviour`.
    fn flagged(behaviour: u32) -> (SceneDef, Playing, Fake) {
        let mut def = scene(
            2,
            vec![
                action(ActionKind::Say(gid(5)), 6, 0, 0),
                action(ActionKind::Package(gid(9)), 9, 0, 1),
                action(ActionKind::Timer(2.0), 0, 1, 1),
            ],
        );
        def.actors = vec![ActorDef {
            alias: 6,
            flags: 0,
            behaviour,
        }];
        def.end = Some(("S".to_owned(), "End".to_owned()));
        let f = Fake {
            actors: vec![(6, gid(1)), (9, gid(2))],
            ..Default::default()
        };
        let p = Playing::new(&def);
        (def, p, f)
    }

    #[test]
    fn an_actor_ends_the_scene_only_by_the_flags_it_has() {
        for (flag, doing) in [
            (BEHAVIOUR_DEATH_END, BEHAVIOUR_DEATH_END),
            (BEHAVIOUR_COMBAT_END, BEHAVIOUR_COMBAT_END),
            (BEHAVIOUR_DIALOGUE_END, BEHAVIOUR_DIALOGUE_END),
        ] {
            let (def, mut p, mut f) = flagged(flag);
            run(&def, &mut p, 0.0, &mut f);
            f.doing = vec![(6, doing)];
            let out = run(&def, &mut p, 0.0, &mut f);
            assert!(out.contains(&Effect::LetGo { action: 1 }), "{out:?}");
            assert!(out.contains(&Effect::Fragment(def.end.clone().unwrap())));
            assert_eq!(out.last(), Some(&Effect::Ended));
            // Without the flag it goes on; a dead one at the start of a
            // scene with it ends it there.
            let (def, mut p, mut f) = flagged(0);
            f.doing = vec![(6, doing)];
            let out = run(&def, &mut p, 0.0, &mut f);
            assert!(!out.contains(&Effect::Ended), "{out:?}");
            let (def, mut p, mut f) = flagged(flag);
            f.doing = vec![(6, doing)];
            let out = run(&def, &mut p, 0.0, &mut f);
            assert!(!out.iter().any(|e| matches!(e, Effect::Say { .. })));
            assert_eq!(out.last(), Some(&Effect::Ended));
        }
    }

    #[test]
    fn a_fight_or_a_talk_holds_the_scene_until_it_is_over() {
        for flag in [BEHAVIOUR_COMBAT_PAUSE, BEHAVIOUR_DIALOGUE_PAUSE] {
            let (def, mut p, mut f) = flagged(flag);
            run(&def, &mut p, 0.0, &mut f);
            p.said(0, None);
            p.arrived(1);
            f.doing = vec![(6, flag)];
            // Nothing goes on, however long.
            assert!(run(&def, &mut p, 500.0, &mut f).is_empty());
            assert_eq!(p.phase, 0);
            f.doing.clear();
            run(&def, &mut p, 0.0, &mut f);
            assert_eq!((p.phase, p.acts[2]), (1, Act::Timer(2.0)));
            // A timer keeps its time.
            f.doing = vec![(6, flag)];
            run(&def, &mut p, 500.0, &mut f);
            assert_eq!(p.acts[2], Act::Timer(2.0));
        }
    }

    #[test]
    fn a_scene_loaded_while_it_waits_gives_its_packages_and_no_lines() {
        let (def, _, mut f) = flagged(BEHAVIOUR_COMBAT_PAUSE);
        f.doing = vec![(6, BEHAVIOUR_COMBAT_PAUSE)];
        let mut p = Playing::restored(&def, 0, &[], &[]);
        let out = run(&def, &mut p, 1.0, &mut f);
        assert!(matches!(out[..], [Effect::Package { action: 1, .. }]));
        assert!(run(&def, &mut p, 1.0, &mut f).is_empty());
        f.doing.clear();
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(matches!(out[..], [Effect::Say { action: 0, .. }]));
    }

    #[test]
    fn an_actor_left_out_has_its_actions_done() {
        let (def, mut p, mut f) = flagged(BEHAVIOUR_COMBAT_END);
        p.without = vec![6];
        // Its state is not this scene's either.
        f.doing = vec![(6, BEHAVIOUR_COMBAT_END)];
        let out = run(&def, &mut p, 0.0, &mut f);
        assert!(!out.iter().any(|e| matches!(e, Effect::Say { .. })));
        assert_eq!((p.phase, p.acts[0]), (1, Act::Done));
    }

    #[test]
    fn the_snapshot_check_refuses_hostile_values() {
        let ok = PlayingSnapshot {
            scene: gid(1),
            began: true,
            phase: 2,
            begun: true,
            done: vec![0, 2],
            timers: vec![(1, 4.0)],
            after: Vec::new(),
            without: vec![3],
            asked: vec![(3, false), (4, true)],
        };
        let snap = |p: PlayingSnapshot| SceneSnapshot {
            playing: vec![p],
            ..Default::default()
        };
        assert!(snap(ok.clone()).check().is_ok());
        let bad = [
            PlayingSnapshot {
                phase: MAX_PHASES as u32,
                ..ok.clone()
            },
            PlayingSnapshot {
                done: vec![2, 0],
                ..ok.clone()
            },
            PlayingSnapshot {
                done: vec![1, 1],
                ..ok.clone()
            },
            PlayingSnapshot {
                done: vec![MAX_ACTIONS as u32],
                ..ok.clone()
            },
            PlayingSnapshot {
                timers: vec![(1, f32::NAN)],
                ..ok.clone()
            },
            PlayingSnapshot {
                timers: vec![(1, -1.0)],
                ..ok.clone()
            },
            PlayingSnapshot {
                timers: vec![(1, 1e9)],
                ..ok.clone()
            },
            PlayingSnapshot {
                timers: vec![(2, 1.0)],
                ..ok.clone()
            },
            PlayingSnapshot {
                without: vec![3, 3],
                ..ok.clone()
            },
            PlayingSnapshot {
                without: vec![u32::MAX],
                ..ok.clone()
            },
            PlayingSnapshot {
                asked: vec![(4, true), (3, true)],
                ..ok.clone()
            },
            PlayingSnapshot {
                asked: vec![(3, true), (3, false)],
                ..ok.clone()
            },
            PlayingSnapshot {
                asked: vec![(MAX_ACTIONS as u32, true)],
                ..ok.clone()
            },
            PlayingSnapshot {
                asked: vec![(2, true)],
                ..ok.clone()
            },
        ];
        for b in bad {
            assert!(snap(b.clone()).check().is_err(), "{b:?}");
        }
        let twice = SceneSnapshot {
            starting: Vec::new(),
            playing: vec![ok.clone(), ok.clone()],
        };
        assert!(twice.check().is_err());
        let many = SceneSnapshot {
            starting: Vec::new(),
            playing: (0..=MAX_PLAYING as u32)
                .map(|i| PlayingSnapshot {
                    scene: gid(i + 1),
                    ..ok.clone()
                })
                .collect(),
        };
        assert!(many.check().is_err());
    }
}
