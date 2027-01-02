//! Shouts in a fight: the player's shout key and the NPCs' (dragons')
//! shouts. Which words go and what the voice then needs is the runtime's
//! ([`sky_runtime::shouts`]); the spell of the last word goes from the
//! shouter's mouth along its aim like any other (the combat magic module), paid
//! by nothing.
//!
//! # Powers
//!
//! The voice slot also holds powers. The human graphs have no state, event
//! or clip of their own for one (`0_master.hkx` and what it refers to, third
//! and first person, searched by name): the voice slot's only animations are
//! the shout's inhale and exhales, and the exhale clips raise
//! `Voice_SpellFire_Event`. So the player's power is cast as a one-word
//! shout: `shoutStart`, the short exhale at once, and the power's effect,
//! sound and art on that mark; only then is a greater power used up. Broken
//! off before it (paralysis, death, ragdoll, a push, a killmove, a menu, a
//! door, a load) nothing happens. Without a graph, or with one that does not
//! take `shoutStart`, the effect goes at once; so it does when the graph
//! leaves the voice's states before the mark (a jump, the weapons drawn or
//! put away): it would give none any more. The voice is busy until the clip
//! raises `shoutStop` or is left. Nothing in the data tells a power on self
//! from an aimed one.
//!
//! TODO(unverified): that the game animates a power at all, and that it does
//! so with these events. A mod's description (an excerpt from a web search)
//! says vanilla powers have no animation.
//!
//! NPCs cast no power here: their spell book takes spells and shouts only.
//!
//! The player holds the shout key: the longer it holds, the more words
//! ([`ShoutSettings::words_held`]); the shout goes when the key is let go,
//! or at once when the hold reaches the last word it can use. While its
//! voice recovers the key does nothing. A power in the voice slot is cast
//! on the key, without words or recovery (see Powers).
//!
//! An NPC with a shout (one in its spell list) and its voice recovered
//! shouts all its words at its foe when it is within reach of the shout's
//! spell: it aims for `fAIShoutMinAimSeconds` (2 s), then the shout goes
//! ([`NPC_SHOUT_CHANCE`] of the times it could).
//!
//! Its graph is sent `shoutStart` when it begins and an exhale when the
//! shout goes. The dragon and draugr graphs exhale on `shoutRelease` and
//! end the shout themselves. The human graphs, the player's in both views
//! and an NPC's, leave the inhale by six events of their own
//! (`MT_BreathExhaleShort` and the like, read from the game's
//! `shout_behavior.hkx`), one for each length of clip, with the weapons
//! away (`MT_`) or out (`CombatReady_`); [`send_owed`] picks it. A shout
//! broken off, or a graph that takes none of them, gets `shoutStop`.
//! TODO(unverified): that the engine sends these events, that the short,
//! medium and long ones are for one, two and three words, and that
//! `CombatReady_` is for weapons out (their names and the clips they lead
//! to say so).
//!
//! TODO(unverified): how often an NPC shouts when it can, and that its
//! aim is `fAIShoutMinAimSeconds` long (the setting's name says it is the
//! least).

use std::sync::Arc;

use glam::Vec2;
use sky_hkx::graph::Project;
use sky_runtime::magic::MagicItem;
use sky_runtime::shouts::{NoShout, ShoutSettings, Shouted};

use super::*;

/// How often an NPC that can shout does, when it would cast.
pub const NPC_SHOUT_CHANCE: f32 = 0.5;
/// `fAIShoutMinAimSeconds`, vanilla.
pub const NPC_SHOUT_AIM: f32 = 2.0;

/// The mark the exhale clips raise: a power's effect goes on it.
const VOICE_MARK: &str = "Voice_SpellFire_Event";
/// Seconds a power's cast waits for its graph at most: past the clips, it
/// goes (or the voice is free again) without their events.
const POWER_CAST_LIMIT: f32 = 4.0;

/// The player's power being cast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PowerCast {
    power: GlobalFormId,
    /// The player, told when the cast is broken off.
    caster: GlobalFormId,
    age: f32,
    /// The graph updated with `shoutStart` sent.
    heard: bool,
    /// It did not take it.
    refused: bool,
    mark: bool,
    /// `shoutStop` was raised, or the graph left the voice's states: the
    /// clip is over.
    stopped: bool,
    /// The effect went; the clip still plays.
    gone: bool,
}

/// The events that take the human graphs' inhale to an exhale, for one,
/// two and three words: the weapons away, then out (see the module docs).
const EXHALES: [[&str; 2]; 3] = [
    ["MT_BreathExhaleShort", "CombatReady_BreathExhaleShort"],
    ["MT_BreathExhaleMedium", "CombatReady_ShoutExhaleMedium"],
    ["MT_BreathExhaleLong", "CombatReady_BreathExhaleLong"],
];

/// What a shout of `words` that goes owes its shouter's graph
/// ([`send_owed`] says it in that graph's terms).
pub fn exhale_event(words: usize) -> &'static str {
    EXHALES[words.clamp(1, EXHALES.len()) - 1][0]
}

/// Whether `event` is one that ends a shout: its exhale
/// ([`exhale_event`], [`SPRINTS`]), or `shoutStop`.
pub(crate) fn ends_shout(event: &str) -> bool {
    event == "shoutStop" || SPRINTS.contains(&event) || EXHALES.iter().any(|e| e[0] == event)
}

/// The events Whirlwind Sprint's idles send, for one, two and three words
/// (`IDLE` `VoiceWhirlwindSprintShort`, `Medium`, `Long`).
const SPRINTS: [&str; 3] = [
    "ShoutSprintMediumStart",
    "ShoutSprintLongStart",
    "ShoutSprintLongestStart",
];

/// Whether `event` is a Whirlwind Sprint's ([`SPRINTS`]).
pub(super) fn is_sprint(event: &str) -> bool {
    SPRINTS.contains(&event)
}

/// The clips those events play, whose root motion is the way gone.
const SPRINT_CLIPS: [&str; 3] = ["medium", "long", "longest"];

/// `VoiceWhirlwindSprint1` to `3` (`Skyrim.esm`): the spells of the
/// Whirlwind Sprint shouts. Their effects are of the script archetype and
/// have no script: the movement is the engine's.
const SPRINT_SPELLS: std::ops::RangeInclusive<u32> = 0x0002_F7BE..=0x0002_F7C0;

fn sprints(spell: GlobalFormId) -> bool {
    spell.plugin_index() == 0 && SPRINT_SPELLS.contains(&spell.local_id())
}

/// A Whirlwind Sprint to move its shouter by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dash {
    /// The way it faces, on the ground plane.
    pub dir: Vec2,
    pub words: usize,
}

/// The root motion of the sprint clip for `words` in `project` (a human
/// graph): the distance covered at each time, for
/// [`sky_physics::Player::dash`]. Empty when the data has none.
pub fn sprint_curve(project: &Project, words: usize) -> Vec<(f32, f32)> {
    let clip = SPRINT_CLIPS[words.clamp(1, SPRINT_CLIPS.len()) - 1];
    let motion = project
        .animation(&format!("Animations\\WhirlwindSprint_{clip}.hkx"))
        .and_then(|i| project.motion(i));
    motion.map_or_else(Vec::new, |m| {
        m.translations.iter().map(|(t, at)| (*t, at[1])).collect()
    })
}

/// A graph told `shoutStart` and not updated since, and what ends that
/// shout, waiting for the update (with whether the weapons were out).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Inhale {
    started: bool,
    end: Option<(&'static str, bool)>,
}

/// Sends a graph the `event` its cast owes, `drawn` when its weapons are
/// out. What ends a shout (its exhale, `shoutStop`), told with its
/// `shoutStart` before an update, waits for it (`after_update`): no
/// state takes it yet, and the graph would inhale for good.
pub fn send_owed(a: &mut Animator, event: &'static str, drawn: bool) {
    if event == "shoutStart" {
        a.inhale = Inhale {
            started: true,
            end: None,
        };
    } else if a.inhale.started && ends_shout(event) {
        a.inhale.end = Some((event, drawn));
        return;
    }
    say(a, event, drawn);
}

/// The graph updated: what waited for it goes.
pub(crate) fn after_update(a: &mut Animator) {
    if let Some((event, drawn)) = std::mem::take(&mut a.inhale).end {
        say(a, event, drawn);
    }
}

/// `event` in the graph's terms. An exhale ([`exhale_event`]) goes as `shoutRelease` where the
/// graph takes that, else as the human graphs' own; one that takes
/// neither would inhale for good, and take no attack: its shout is
/// stopped.
fn say(a: &mut Animator, event: &str, drawn: bool) {
    // A graph without the sprint's state (a creature's) exhales instead.
    let event = match SPRINTS.iter().position(|&s| s == event) {
        Some(i) if !a.would_take(event) => EXHALES[i][0],
        _ => event,
    };
    let event = match EXHALES.iter().find(|e| e[0] == event) {
        None => event,
        Some(_) if a.would_take("shoutRelease") => "shoutRelease",
        Some(e) if a.would_take(e[usize::from(drawn)]) => e[usize::from(drawn)],
        Some(_) => "shoutStop",
    };
    a.send_event(event);
}

/// The player's shout key, held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlayerShout {
    pub(super) shout: GlobalFormId,
    /// Seconds held.
    pub(super) held: f32,
    /// Words it can use.
    pub(super) words: usize,
}

/// A shout an NPC knows: the shout, its words, and the spell of its last.
#[derive(Debug, Clone)]
pub(super) struct KnownShout {
    pub(super) shout: GlobalFormId,
    pub(super) words: usize,
    pub(super) item: Arc<MagicItem>,
}

/// The shouts `actor` has whose last word casts a hostile spell aimed at
/// another, with all their words (an NPC's are whole).
pub(super) fn known_shouts(rt: &Runtime, actor: GlobalFormId) -> Vec<KnownShout> {
    rt.actor_shouts(actor)
        .into_iter()
        .filter_map(|shout| {
            let words = rt.shout_words(actor, shout);
            let def = rt.shout_def(shout)?;
            let spell = def.words.get(words.checked_sub(1)?)?.spell?;
            let item = rt.magic_item(spell)?;
            item.hostile().then_some(KnownShout { shout, words, item })
        })
        .collect()
}

/// A shout that went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShoutReport {
    pub shout: Shouted,
}

impl Combat {
    /// The shout the player holds its key for, if any.
    pub fn player_shouting(&self) -> Option<GlobalFormId> {
        self.spells.player_shout.map(|s| s.shout)
    }

    /// The player's Whirlwind Sprint since the last take.
    pub fn take_player_dash(&mut self) -> Option<Dash> {
        self.spells.player_dash.take()
    }

    /// The player presses the shout key: the shout in its voice slot
    /// starts, unless its voice recovers or it knows none of its words.
    pub fn player_shout(&mut self, rt: &Runtime) -> Result<GlobalFormId, NoShout> {
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed || self.in_killmove(player) {
            return Err(NoShout::NoShout);
        }
        if self.spells.power.is_some() {
            return Err(NoShout::Recovering);
        }
        let shout = rt.equipped_shout(player).ok_or(NoShout::NoShout)?;
        if rt.voice_power(player) == Some(shout) {
            if !rt.power_ready(shout) {
                return Err(NoShout::PowerUsed);
            }
            // It goes at the next tick ([`Combat::player_shout_tick`]).
            self.spells.player_shout = Some(PlayerShout {
                shout,
                held: 0.0,
                words: 0,
            });
            return Ok(shout);
        }
        if rt.voice_recovery(player) > 0.0 {
            return Err(NoShout::Recovering);
        }
        let words = rt.shout_words(player, shout);
        if words == 0 {
            return Err(NoShout::NoWords);
        }
        self.spells.player_shout = Some(PlayerShout {
            shout,
            held: 0.0,
            words,
        });
        self.spells.owe(player, "shoutStart");
        Ok(shout)
    }

    /// The player lets go of the shout key: the words its hold reached
    /// go, from `from` along `dir`.
    #[allow(clippy::too_many_arguments)]
    pub fn player_shout_release(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        feet: Vec3,
        from: Vec3,
        dir: Vec3,
    ) -> Result<ShoutReport, NoShout> {
        let s = self.spells.player_shout.take().ok_or(NoShout::NoShout)?;
        let settings = rt.shout_settings();
        let player = rt.player();
        if s.words == 0 {
            self.spells.power = Some(PowerCast {
                power: s.shout,
                caster: player,
                age: 0.0,
                heard: false,
                refused: false,
                mark: false,
                stopped: false,
                gone: false,
            });
            self.spells.owe(player, "shoutStart");
            self.spells.owe(player, exhale_event(1));
            return Ok(ShoutReport {
                shout: Shouted {
                    shout: s.shout,
                    words: 0,
                    spell: s.shout,
                    recovery: 0.0,
                },
            });
        }
        let words = settings.words_held(s.held, s.words);
        let shouted = rt
            .shout(player, s.shout, words)
            .inspect_err(|_| self.spells.owe(player, "shoutStop"))?;
        self.shout_goes(
            ai,
            scales,
            rt,
            (player, feet),
            collision,
            player,
            shouted,
            from,
            dir,
            None,
        );
        Ok(ShoutReport { shout: shouted })
    }

    /// Whether a power of the player's is being cast and has not gone.
    pub(crate) fn player_casting_power(&self) -> bool {
        self.spells.power.is_some_and(|p| !p.gone)
    }

    /// The player's graph updated: what its power's cast waits for.
    pub(crate) fn player_power_heard(&mut self, graph: &PlayerGraph) {
        let Some(p) = &mut self.spells.power else {
            return;
        };
        if !std::mem::replace(&mut p.heard, true) {
            p.refused = !graph.took("shoutStart");
            return;
        }
        let raised = |name: &str| graph.raised_events().any(|e| e.eq_ignore_ascii_case(name));
        p.mark |= raised(VOICE_MARK);
        // The voice's states take `shoutStop`; a graph where nothing does
        // has left them (a jump, the weapons drawn or put away).
        p.stopped |= raised("shoutStop")
            || graph.took("shoutStop")
            || !graph.animator().would_take("shoutStop");
    }

    /// What broke the player's power off: it does nothing, and is not
    /// used up unless it went already.
    pub fn break_player_power(&mut self) {
        if let Some(p) = self.spells.power.take()
            && !p.gone
        {
            self.spells.owe(p.caster, "shoutStop");
        }
    }

    /// The player's power this frame: it goes on its clip's mark, or at
    /// once without a graph (`graphed`) to wait for.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn player_power_step(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        collision: Option<&CollisionWorld>,
        graphed: bool,
        dt: f32,
    ) {
        let player = rt.player();
        let Some(p) = &mut self.spells.power else {
            return;
        };
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed || rt.is_ragdolled(player) {
            self.break_player_power();
            return;
        }
        p.age += dt.max(0.0);
        let late = !graphed || p.age >= POWER_CAST_LIMIT;
        if p.gone {
            if p.stopped || late {
                self.spells.power = None;
            }
            return;
        }
        if !(late || p.mark || p.refused || p.stopped) {
            return;
        }
        p.gone = true;
        let power = p.power;
        // No clip left to wait for.
        if !graphed || p.refused || p.stopped {
            self.spells.power = None;
        }
        rt.use_power(power);
        rt.spell_was_cast(player, power);
        let Some(item) = rt.magic_item(power) else {
            return;
        };
        magic::spell_sound(rt, &item, sky_records::magic::sound_type::RELEASE, player);
        let from = self.player_eye(feet);
        let dir = self.player_aim();
        self.deliver(
            ai,
            scales,
            rt,
            (player, feet),
            collision,
            magic::Delivery {
                caster: player,
                item: &item,
                from,
                dir,
                aim: None,
                seconds: None,
            },
        );
    }

    /// The player's shout key this frame: held long enough for the last
    /// word it can use, the shout goes.
    pub(super) fn player_shout_tick(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let Some(s) = &mut self.spells.player_shout else {
            return;
        };
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            self.spells.player_shout = None;
            self.spells.owe(player, "shoutStop");
            return;
        }
        let before = s.held;
        s.held += dt;
        let settings: ShoutSettings = rt.shout_settings();
        // Held for a second word: the first is said with the inhale.
        if before < settings.second_word && s.held >= settings.second_word {
            rt.say_shout(player, s.shout, s.words, true);
        }
        if s.held < settings.hold_for(s.words) {
            return;
        }
        let from = self.player_eye(feet);
        let dir = self.player_aim();
        // A shout that cannot go now ends all the same.
        let _ = self.player_shout_release(ai, scales, rt, collision, feet, from, dir);
    }

    /// `shouter`'s `shouted` goes: its spell along `dir` from `from`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shout_goes(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        shouter: GlobalFormId,
        shouted: Shouted,
        from: Vec3,
        dir: Vec3,
        aim: Option<GlobalFormId>,
    ) {
        if sprints(shouted.spell) {
            let words = shouted.words.clamp(1, SPRINTS.len());
            self.spells.owe(shouter, SPRINTS[words - 1]);
            // An NPC is moved by the clip its event starts
            // ([`Combat::send_pending`]).
            if shouter == rt.player() {
                let (sin, cos) = self.player.yaw.sin_cos();
                self.spells.player_dash = Some(Dash {
                    dir: Vec2::new(cos, sin),
                    words,
                });
            }
        } else {
            self.spells.owe(shouter, exhale_event(shouted.words));
        }
        rt.say_shout(shouter, shouted.shout, shouted.words, false);
        // The word's spell is what the game's scripts compare with
        // ([`Runtime::spell_was_cast`]).
        rt.spell_was_cast(shouter, shouted.spell);
        let Some(item) = rt.magic_item(shouted.spell) else {
            return;
        };
        magic::spell_sound(rt, &item, sky_records::magic::sound_type::RELEASE, shouter);
        self.deliver(
            ai,
            scales,
            rt,
            player,
            collision,
            magic::Delivery {
                caster: shouter,
                item: &item,
                from,
                dir,
                aim,
                seconds: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_hkx::behavior::{
        BehaviorGraph, CharacterData, Node, NodeKind, State, StateMachine, Transition,
        transition_flags,
    };
    use sky_hkx::graph::Project;

    /// Idle, an inhale, and a state for each exhale event in `events`,
    /// which `shoutStop` leaves.
    fn graph(events: &[&str]) -> Animator {
        let names: Vec<String> = ["shoutStart", "shoutStop"]
            .iter()
            .chain(events)
            .map(|e| (*e).to_owned())
            .collect();
        let on = |event: i32, to_state: i32| Transition {
            event,
            to_state,
            to_nested_state: 0,
            priority: 0,
            flags: transition_flags::DISABLE_CONDITION,
            condition: None,
            blend: None,
            self_transition: 0,
        };
        let state = |id: i32, name: &str, transitions| State {
            id,
            name: name.into(),
            generator: None,
            transitions,
            enter_events: Vec::new(),
            exit_events: Vec::new(),
            enter_payloads: Vec::new(),
            exit_payloads: Vec::new(),
            probability: 1.0,
            enable: true,
        };
        let exhales = 2..names.len() as i32;
        let mut states = vec![
            state(0, "Idle", vec![on(0, 1)]),
            state(
                1,
                "Inhale",
                exhales
                    .clone()
                    .map(|e| on(e, e))
                    .chain([on(1, 0)])
                    .collect(),
            ),
        ];
        states.extend(exhales.map(|e| state(e, &names[e as usize], vec![on(1, 0)])));
        let root = Node {
            class: "hkbStateMachine".into(),
            name: "Root".into(),
            bindings: Vec::new(),
            kind: NodeKind::StateMachine(StateMachine {
                start_state: 0,
                states,
                wildcard: Vec::new(),
                self_transition: 0,
                sync_variable: None,
            }),
        };
        let graph = BehaviorGraph {
            character_properties: Vec::new(),
            name: "Root".into(),
            root: Some(0),
            variables: Vec::new(),
            events: names,
            nodes: vec![root],
        };
        let p = Project::new(CharacterData::default(), vec![("Root.hkx".into(), graph)]);
        Animator::new(Arc::new(p), 0.0)
    }

    /// The state `a` is in after an inhale and the exhale of `words`.
    fn exhaled(a: &mut Animator, words: usize, drawn: bool) -> String {
        a.send_event("shoutStart");
        a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
        send_owed(a, exhale_event(words), drawn);
        a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
        a.states().join(" ")
    }

    #[test]
    fn a_graph_exhales_by_the_events_it_takes() {
        let human: Vec<&str> = EXHALES.iter().flatten().copied().collect();
        for (words, pair) in (1..).zip(EXHALES) {
            for drawn in [false, true] {
                let state = exhaled(&mut graph(&human), words, drawn);
                let want = pair[usize::from(drawn)];
                assert!(state.contains(want), "{words} {drawn}: {state}");
            }
        }
        // A creature's graph, whatever the words.
        let state = exhaled(&mut graph(&["shoutRelease"]), 2, false);
        assert!(state.contains("shoutRelease"), "{state}");
        // One with neither is stopped, not left inhaling.
        let state = exhaled(&mut graph(&[]), 3, true);
        assert!(state.contains("Idle"), "{state}");
        // Whirlwind Sprint's own event, where the graph has its state;
        // else the exhale.
        for (words, event) in (1..).zip(SPRINTS) {
            let mut a = graph(&[event, "shoutRelease"]);
            a.send_event("shoutStart");
            a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
            send_owed(&mut a, event, false);
            a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
            assert!(a.states().iter().any(|s| s == event), "{words}");
            let mut a = graph(&["shoutRelease"]);
            a.send_event("shoutStart");
            a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
            send_owed(&mut a, event, false);
            a.update(Vec3::ZERO, 0.0, 0.0, None, 0.1);
            assert!(a.states().iter().any(|s| s == "shoutRelease"), "{words}");
        }
        // Words out of range: the shortest and the longest.
        assert_eq!(exhale_event(0), EXHALES[0][0]);
        assert_eq!(exhale_event(usize::MAX), EXHALES[2][0]);
    }
}
