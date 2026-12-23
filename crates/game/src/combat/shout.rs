//! Shouts in a fight: the player's shout key and the NPCs' (dragons')
//! shouts. Which words go and what the voice then needs is the runtime's
//! ([`sky_runtime::shouts`]); the spell of the last word goes from the
//! shouter's mouth along its aim like any other (the combat magic module), paid
//! by nothing.
//!
//! The player holds the shout key: the longer it holds, the more words
//! ([`ShoutSettings::words_held`]); the shout goes when the key is let go,
//! or at once when the hold reaches the last word it can use. While its
//! voice recovers the key does nothing. A power in the voice slot goes at
//! once on the key, without words or recovery (TODO: a greater power's
//! once a day).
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

use sky_runtime::magic::MagicItem;
use sky_runtime::shouts::{NoShout, ShoutSettings, Shouted};

use super::*;

/// How often an NPC that can shout does, when it would cast.
pub const NPC_SHOUT_CHANCE: f32 = 0.5;
/// `fAIShoutMinAimSeconds`, vanilla.
pub const NPC_SHOUT_AIM: f32 = 2.0;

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
/// ([`exhale_event`]), or `shoutStop`.
pub(crate) fn ends_shout(event: &str) -> bool {
    event == "shoutStop" || EXHALES.iter().any(|e| e[0] == event)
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

    /// The player presses the shout key: the shout in its voice slot
    /// starts, unless its voice recovers or it knows none of its words.
    pub fn player_shout(&mut self, rt: &Runtime) -> Result<GlobalFormId, NoShout> {
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            return Err(NoShout::NoShout);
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
            let power = Shouted {
                shout: s.shout,
                words: 0,
                spell: s.shout,
                recovery: 0.0,
            };
            rt.use_power(s.shout);
            if let Some(item) = rt.magic_item(s.shout) {
                magic::spell_sound(rt, &item, sky_records::magic::sound_type::RELEASE, player);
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
            return Ok(ShoutReport { shout: power });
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
        s.held += dt;
        let settings: ShoutSettings = rt.shout_settings();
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
        self.spells.owe(shouter, exhale_event(shouted.words));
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
            }),
        };
        let graph = BehaviorGraph {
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
        // Words out of range: the shortest and the longest.
        assert_eq!(exhale_event(0), EXHALES[0][0]);
        assert_eq!(exhale_event(usize::MAX), EXHALES[2][0]);
    }
}
