//! An NPC's cast as its graph plays it.
//!
//! A human graph (`magicbehavior.hkx`) is driven by the same hands as the
//! player's ([`CastHands`]): the spell is readied in the right hand (both
//! for a dual cast), charged, and let go. A draugr's graph hears casts of
//! its left hand's machine only, so the hand is the one whose start it
//! would take. Creatures' graphs have events of their own, read from the
//! game's files with this port's reader: `Spell_FireForget_Start` or
//! `..._LH`, `Spell_Concentration_...` and the like, `Spell_Ready`,
//! `Spell_Release`, `InterruptCast`; the dragon priest's
//! `MLh_SpellFireForget{R,S}_Start` (TODO(unverified): that `S` is the
//! spell on itself, after its `mag_lh_con_self` clips). A creature's are
//! heard only after its `weapEquip`, which the fight sends it.
//!
//! The spell leaves when the graph raises `..._SpellFire_Event`; a graph
//! that never does is waited for [`FIRE_WAIT`] seconds.

use std::collections::HashMap;

use super::magic::{cast_start_event, dual_start_event};
use super::*;
use crate::animation::Animator;
use crate::player_graph::cast::CastHands;
use crate::player_graph::{CastPose, HAND_MAGIC, HAND_STAFF, Hands, drawn_state, equip};

/// Seconds past its charge that a cast waits for its graph to fire.
pub(super) const FIRE_WAIT: f32 = 1.5;
/// Seconds a change to magic hands is waited for at most.
const EQUIP_WAIT: f32 = 2.0;
/// Seconds an end of a cast is told again until a state takes it.
const STOP_OWED: f32 = 1.0;
const HUMAN_START: &str = "MRh_SpellAimedStart";
const LEFT_START: &str = "MLh_SpellAimedStart";
const CREATURE_READY: [&str; 3] = ["Spell_Ready", "spellReady", "MLh_SpellReady_Event"];
const CREATURE_RELEASE: [&str; 3] = ["Spell_Release", "spellRelease", "MLh_SpellRelease_Event"];

/// A creature's start events for a spell, the first its graph has.
fn creature_starts(stream: bool, me: bool) -> &'static [&'static str] {
    match (stream, me) {
        (true, true) => &[
            "Spell_SelfCon_Start",
            "Spell_Concentration_Self",
            "Spell_Concentration_Start",
            "Spell_Concentration_LH",
            "MLh_SpellConcentrationS_Start",
        ],
        (true, false) => &[
            "Spell_Concentration_Start",
            "Spell_Concentration_LH",
            "MLh_SpellConcentrationR_Start",
        ],
        (false, true) => &[
            "Spell_SelfFF_Start",
            "Spell_FireForget_Self",
            "Spell_FireForget_Start",
            "Spell_FireForget_LH",
            "MLh_SpellFireForgetS_Start",
        ],
        (false, false) => &[
            "Spell_FireForget_Start",
            "Spell_FireForget_LH",
            "MLh_SpellFireForgetR_Start",
        ],
    }
}

/// What a caster's graph is in the middle of.
#[derive(Debug)]
pub(super) enum Graphed {
    Human {
        hands: CastHands,
        /// Casts with the left hand's machine (a draugr).
        left: bool,
        /// Seconds `CastStop` is still told.
        stop: f32,
        /// Seconds the change to magic hands is still waited for: a
        /// cast told during it is lost.
        equip: f32,
    },
    Creature {
        start: &'static str,
        started: bool,
        released: bool,
    },
}

impl Graphed {
    fn new(a: &Animator, stream: bool, me: bool) -> Option<Graphed> {
        let has = |e: &str| a.project().event(e).is_some();
        if has(HUMAN_START) {
            return Some(Graphed::Human {
                hands: CastHands::default(),
                left: false,
                stop: 0.0,
                equip: 0.0,
            });
        }
        let start = creature_starts(stream, me).iter().find(|e| has(e))?;
        Some(Graphed::Creature {
            start,
            started: false,
            released: false,
        })
    }
}

impl Graphed {
    /// Its hands are still coming up: the cast has not begun.
    pub(super) fn equipping(&self) -> bool {
        matches!(self, Graphed::Human { equip, .. } if *equip > 0.0)
    }
}

/// Puts `hands` in `a`'s graph in place of `was`.
pub(super) fn ready_hands(a: &mut Animator, was: Hands, hands: Hands) {
    for c in equip(Some(was), hands)
        .into_iter()
        .chain(drawn_state(Some(hands)))
    {
        match c {
            crate::player_graph::Cmd::Event(e) => {
                a.send_event(e);
            }
            crate::player_graph::Cmd::Var(v, x) => a.set_variable(v, x),
        }
    }
}

impl Combat {
    /// Tells the casters' graphs what they cast, before the graphs move.
    /// Nothing is done for those that do not cast.
    pub fn tell_casts(&mut self, animators: &mut HashMap<GlobalFormId, Animator>, dt: f32) {
        for (&id, c) in &self.spells.npc {
            if c.shout.is_none()
                && !self.spells.graphs.contains_key(&id)
                && let Some(a) = animators.get(&id)
                && let Some(g) = Graphed::new(
                    a,
                    c.item.concentration(),
                    c.item.delivery == sky_records::magic::delivery::SELF,
                )
            {
                self.spells.graphs.insert(id, g);
            }
        }
        let (npc, fighters, gear) = (&self.spells.npc, &mut self.fighters, &self.gear);
        let changes = &mut self.weapon_changes;
        self.spells.graphs.retain(|&id, g| {
            let Some(a) = animators.get_mut(&id) else {
                return false;
            };
            let cast = npc.get(&id).filter(|c| c.shout.is_none());
            match g {
                Graphed::Human {
                    hands,
                    left,
                    stop,
                    equip,
                } => {
                    let mut casting = [None, None];
                    if let (Some(c), Some(f)) = (cast, fighters.get_mut(&id)) {
                        let gear = gear.get(&id);
                        let weapon = gear.map(|g| g.graph_hands(f.ranged)).unwrap_or_default();
                        // As the graph holds them, which a load may
                        // have built anew.
                        let told = |v: &str, h: u8| a.variable(v).map_or(h, |x| x as u8);
                        let up = Hands {
                            right: told("iRightHandType", weapon.right),
                            left: told("iLeftHandType", weapon.left),
                        };
                        let both = crate::player_body::takes_both_hands(weapon.right);
                        // A staff stays in the hand and casts from it, or
                        // lets the left one cast. The graph's casting
                        // states pick the staff's clips by its hand type
                        // (`magicbehavior.hkx`, `iRightHandType` 8).
                        let staff = weapon.right == HAND_STAFF;
                        let want = Hands {
                            right: if staff { HAND_STAFF } else { HAND_MAGIC },
                            left: if c.dual || c.left {
                                HAND_MAGIC
                            } else if both {
                                0
                            } else {
                                weapon.left
                            },
                        };
                        // A staff drawn by `WeapEquip` still waits for the
                        // magic states.
                        if f.drawn && (up != want || staff && f.spell_hands != Some(want)) {
                            ready_hands(a, up, want);
                            f.spell_hands = Some(want);
                            *equip = EQUIP_WAIT;
                            changes.push((id, None));
                        }
                        // The release: told to the hands once, as the
                        // time runs out.
                        let letting = !c.item.concentration() && c.time <= 0.0;
                        *left = !c.dual
                            && (c.left
                                || *left
                                || (hands.idle()
                                    && a.would_take(LEFT_START)
                                    && !a.would_take(HUMAN_START)));
                        let sides: &[usize] = match (c.dual, *left) {
                            (true, _) => &[0, 1],
                            (false, true) => &[0],
                            (false, false) => &[1],
                        };
                        *equip = (*equip - dt).max(0.0);
                        for &side in sides.iter().filter(|_| *equip <= 0.0) {
                            if letting {
                                hands.fire(side);
                                continue;
                            }
                            casting[side] = Some(CastPose {
                                start: if c.dual {
                                    dual_start_event(&c.item)
                                } else {
                                    cast_start_event(&c.item, side == 0)
                                },
                                dual: c.dual,
                                stream: c.item.concentration() || c.item.ward(),
                                charged: c.age >= c.item.charge_time,
                            });
                        }
                    }
                    if hands.tell(casting, a, dt) {
                        *stop = STOP_OWED;
                    }
                    if casting != [None, None] {
                        *stop = 0.0;
                    } else if *stop > 0.0 {
                        *stop -= dt;
                        a.send_event("CastStop");
                    }
                    cast.is_some() || !hands.idle() || *stop > 0.0
                }
                Graphed::Creature {
                    start,
                    started,
                    released,
                } => {
                    let Some(c) = cast else {
                        // Broken off: a release already told plays out.
                        if !*released {
                            a.send_event("InterruptCast");
                        }
                        return false;
                    };
                    if !*started {
                        // The dragon priest's casts are under its magic
                        // equip.
                        if !a.would_take(start) && a.would_take("Magic_Equip") {
                            a.send_event("Magic_Equip");
                        }
                        a.send_event(start);
                    } else if !*released
                        && c.age >= c.item.charge_time
                        && (c.item.concentration() || c.time <= 0.0)
                    {
                        for e in CREATURE_READY.into_iter().chain(CREATURE_RELEASE) {
                            a.send_event(e);
                        }
                    }
                    true
                }
            }
        });
    }

    /// Hears what the casters' graphs took and raised in their update.
    pub fn hear_casts(&mut self, animators: &mut HashMap<GlobalFormId, Animator>) {
        let npc = &mut self.spells.npc;
        for (id, g) in &mut self.spells.graphs {
            let Some(a) = animators.get_mut(id) else {
                continue;
            };
            match g {
                Graphed::Human {
                    hands, stop, equip, ..
                } => {
                    if a.raised("Magic_Equip_Out") {
                        *equip = 0.0;
                    }
                    if let Some(ended) = hands.heard(a)
                        && hands.end(ended, a)
                    {
                        *stop = STOP_OWED;
                    }
                    if a.took("CastStop") {
                        *stop = 0.0;
                    }
                }
                Graphed::Creature {
                    start,
                    started,
                    released,
                } => {
                    *started |= a.took(start);
                    *released |= CREATURE_RELEASE.iter().any(|e| a.took(e));
                }
            }
            if let Some(c) = npc.get_mut(id)
                && (c.item.concentration() || c.time <= 0.0)
                && a.raised_events().any(|e| e.ends_with("SpellFire_Event"))
            {
                c.gone = true;
            }
        }
    }
}
