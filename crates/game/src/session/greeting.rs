//! The actors that come up to the player and talk: those whose package is a
//! `ForceGreet` ([`crate::force_greet`]; CK wiki "ForceGreet (Procedure)",
//! "ForceGreet (Package Template)").
//!
//! One whose player is in its trigger location walks up
//! ([`sky_ai::Ai::detour`]), unless its package has it speak from where it
//! waits ([`GreetWay::distance`]), and opens the conversation the way an arrest
//! does, with the package's topic. Its package is done once that line was
//! said and the player has left the talk; a talk the player started
//! counts too, when the topic was in it. Only one actor comes at a time,
//! so no crowd stops the player, and it lets go when the player leaves the
//! trigger or cannot be spoken to, or when it has no way there.
//!
//! Nothing here is saved: who comes is asked again from what runs, and
//! what was greeted is the package's end, which the AI's memory keeps.
//!
//! TODO(unverified): that nobody comes while the player is in a fight, is
//! in the air, is moved by a script or a cart, or is under arrest, that a
//! sleeping actor or one a scene holds does not come, and which of several
//! comes first (here the nearest).

use glam::Vec3;
use sky_ai::{Ai, GreetTopic, GreetWay, Location};
use sky_loadorder::GlobalFormId;
use sky_runtime::{OpeningTopic, Runtime};

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::travel::SpaceKey;

/// Seconds between looks for who comes, and at the one coming.
const LOOK_EVERY: f32 = 0.25;
/// Seconds before an actor may greet again (`fAIForceGreetingTimer`, CK
/// wiki "Category:Settings").
const AGAIN_AFTER: f32 = 3.0;
/// How far above or below the player one still speaks to it.
/// TODO(unverified).
const SPEAK_HEIGHT: f32 = 128.0;
/// How far the player moves before the walk to it is asked anew.
const MOVED: f32 = 64.0;

/// The actor on its way to the player.
struct Approach {
    actor: GlobalFormId,
    way: GreetWay,
    topic: OpeningTopic,
    /// Where it stood when it set out: what "near self" is measured from.
    anchor: Vec3,
    goal: Option<Vec3>,
    /// The talk was asked for, with the player this far away.
    asked: Option<f32>,
}

/// The greetings of the game being played.
#[derive(Default)]
pub(super) struct Greeting {
    look_in: f32,
    coming: Option<Approach>,
    /// Who the player talks with that owes a greeting, and its topic.
    talking: Option<(GlobalFormId, OpeningTopic)>,
    /// Actors that may not greet yet, with the seconds left.
    again: Vec<(GlobalFormId, f32)>,
}

fn opening(topic: GreetTopic) -> OpeningTopic {
    match topic {
        GreetTopic::Topic(t) => OpeningTopic::Topic(t),
        GreetTopic::Subtype(s) => OpeningTopic::Subtype(s),
    }
}

impl Greeting {
    /// How far the player may be for the talk `actor` comes to open: a
    /// package may have it speak from farther than a talk is held at.
    pub(super) fn reach(&self, actor: GlobalFormId) -> Option<f32> {
        let coming = self.coming.as_ref().filter(|a| a.actor == actor)?;
        Some(coming.way.distance.or(coming.asked)? + SPEAK_HEIGHT)
    }

    /// Whether a look is due: once every [`LOOK_EVERY`], in whatever state
    /// the game is.
    fn look(&mut self, dt: f32) -> bool {
        self.look_in -= dt;
        let due = self.look_in <= 0.0;
        if due {
            self.look_in = LOOK_EVERY;
        }
        due
    }
}

/// What the one coming does next.
#[derive(Debug, PartialEq)]
enum Next {
    Speak,
    /// Walk to where the player is now.
    SetOut,
    WalkOn,
    /// Its walk is over and it is no nearer a player who stayed put: it
    /// has no way there.
    GiveUp,
}

fn next(near: bool, walking: bool, goal: Option<Vec3>, player: Vec3) -> Next {
    match goal {
        _ if near => Next::Speak,
        Some(goal) if goal.distance(player) <= MOVED => {
            if walking {
                Next::WalkOn
            } else {
                Next::GiveUp
            }
        }
        _ => Next::SetOut,
    }
}

/// Stops the walk and the runtime's waiting for it.
fn let_go(coming: &mut Option<Approach>, ai: &mut Ai, rt: &mut Runtime) {
    if let Some(a) = coming.take() {
        ai.walk_back(a.actor);
        rt.set_opening(None);
    }
}

impl<A: AudioOut> Session<A> {
    /// The actor coming to talk to the player, when one is.
    pub fn greeter(&self) -> Option<GlobalFormId> {
        self.play.greeting.coming.as_ref().map(|a| a.actor)
    }

    /// One frame of the greetings, after the talk and before the AI, which
    /// ends a greeted package at its tick.
    pub(super) fn update_greetings(&mut self, dt: f32) {
        let mut g = std::mem::take(&mut self.play.greeting);
        self.greetings_step(&mut g, dt);
        self.play.greeting = g;
    }

    /// Gives back what the greetings hold in the AI and the runtime.
    pub(super) fn drop_greeting(&mut self) {
        let mut coming = self.play.greeting.coming.take();
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            match self.ai.as_mut() {
                Some(ai) => let_go(&mut coming, &mut ai.driver.ai, rt),
                None => rt.set_opening(None),
            }
        }
        self.play.greeting = Greeting::default();
    }

    fn greetings_step(&mut self, g: &mut Greeting, dt: f32) {
        let space = self.travel.current();
        let player = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let with = self.talk.as_ref().map(|t| t.conversation.speaker());
        // Asked at a look only: it walks the actors.
        let dangers = (g.look(dt) && with.is_none()).then(|| self.dangers());
        let dead = self.turn.is_dead();
        let waiting = self.travel.is_waiting() || self.loading.up || self.play.teleport.is_some();
        let cell = match space {
            SpaceKey::Interior(c) => Some(c),
            SpaceKey::Exterior(ws) => {
                let grid = |v: f32| (v / crate::stream::CELL_SIZE).floor() as i32;
                self.world.exterior_id(ws, grid(player.x), grid(player.y))
            }
        };
        let world = self.world.clone();
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let ai = &mut ai.driver;
        let me = rt.player();
        g.again.retain_mut(|(_, left)| {
            *left -= dt;
            *left > 0.0
        });

        // The talk of one that owes a greeting is over.
        if let Some((who, topic)) = g.talking
            && with != Some(who)
        {
            g.talking = None;
            let said = match topic {
                OpeningTopic::Topic(t) => rt.conversation_said(t),
                OpeningTopic::Subtype(_) => true,
            };
            if said && !dead {
                eprintln!("greeting: {:08x} has had its say", who.0);
                ai.ai.greeted(who);
            }
            g.again.push((who, AGAIN_AFTER));
        }
        if let Some(who) = with {
            if g.talking.is_none()
                && let Some(greet) = ai.ai.greet_pending(who)
            {
                g.talking = Some((who, opening(greet.topic)));
            }
            let_go(&mut g.coming, &mut ai.ai, rt);
            return;
        }

        let cart = rt.vehicle_of(me).is_some() || rt.player_controls().ai_driven;
        if dead || waiting || cart {
            let_go(&mut g.coming, &mut ai.ai, rt);
            return;
        }
        let Some(dangers) = dangers else {
            return;
        };
        if dangers.in_air || dangers.alarm || dangers.enemies_near || rt.combat_target(me).is_some()
        {
            let_go(&mut g.coming, &mut ai.ai, rt);
            return;
        }

        // Where a way's trigger is, and whether the player is in it.
        let within = |rt: &Runtime, actor: GlobalFormId, way: &GreetWay, own: Vec3| {
            let at = |r: GlobalFormId| {
                (crate::ai::space_of_reference(&world, r) == Some(space))
                    .then(|| rt.position(r).map(Vec3::from))
                    .flatten()
            };
            let centre = match way.trigger.place {
                Location::NearSelf => Some(own),
                Location::NearReference(r) => at(r),
                Location::NearLinkedReference(kw) => rt.linked_reference(actor, kw).and_then(at),
                Location::NearEditorLocation => crate::ai::placed_at(&world, actor),
                Location::InCell(c) => return cell == Some(c),
                Location::Alias(_) | Location::Other(_) => None,
            };
            centre.is_some_and(|c| c.distance(player) <= way.trigger.radius)
        };
        let fit = |rt: &mut Runtime, ai: &Ai, actor: GlobalFormId| {
            let scene = ai.scene_package(actor);
            let runs = ai.actor(actor).and_then(|a| a.package()).map(|p| p.id);
            !rt.is_dead(actor)
                && !rt.is_disabled(actor)
                && !rt.is_bleeding_out(actor)
                && !rt.is_sleeping(actor)
                && rt.combat_target(actor).is_none()
                && ai.combat(actor).is_none()
                && !ai.is_talking(actor)
                && (scene.is_some() && scene == runs || !rt.scene_holds(actor))
        };

        if let Some(mut a) = g.coming.take() {
            let pending = ai.ai.greet_pending(a.actor).is_some();
            let feet = ai.ai.actor(a.actor).map(sky_ai::AiActor::feet);
            let own = match a.way.trigger.place {
                Location::NearSelf => Some(a.anchor),
                _ => feet,
            };
            let keeps = pending
                && fit(rt, &ai.ai, a.actor)
                && own.is_some_and(|own| within(rt, a.actor, &a.way, own));
            // Asked and no talk came of it: it tries again later.
            let (Some(feet), true, false) = (feet, keeps, a.asked.is_some()) else {
                if a.asked.is_some() {
                    g.again.push((a.actor, AGAIN_AFTER));
                }
                // One that asked and is talking stays where it is.
                ai.ai.walk_back(a.actor);
                rt.set_opening(None);
                return;
            };
            // One whose package has no walk speaks from where it is.
            let near = a.way.distance.is_none_or(|distance| {
                feet.truncate().distance(player.truncate()) <= distance
                    && (feet.z - player.z).abs() <= SPEAK_HEIGHT
            });
            // What it had to say is no longer valid: it gives up.
            if near && !rt.can_open_with(a.actor, a.topic) {
                g.again.push((a.actor, AGAIN_AFTER));
                ai.ai.walk_back(a.actor);
                return;
            }
            match next(near, ai.ai.on_detour(a.actor), a.goal, player) {
                Next::Speak => {
                    eprintln!("greeting: {:08x} speaks to the player", a.actor.0);
                    ai.ai.detour(a.actor, None);
                    rt.set_opening(Some((a.actor, a.topic)));
                    self.play.talk_request = Some(a.actor);
                    a.asked = Some(feet.distance(player));
                }
                Next::SetOut => {
                    a.goal = Some(player);
                    ai.ai.detour(a.actor, a.goal);
                }
                Next::WalkOn => {}
                Next::GiveUp => {
                    eprintln!("greeting: {:08x} has no way to the player", a.actor.0);
                    g.again.push((a.actor, AGAIN_AFTER));
                    ai.ai.walk_back(a.actor);
                    rt.set_opening(None);
                    return;
                }
            }
            g.coming = Some(a);
            return;
        }

        let owing: Vec<_> = ai
            .ai
            .actors()
            .iter()
            .filter(|a| !g.again.iter().any(|w| w.0 == a.reference))
            .filter_map(|a| {
                let greet = ai.ai.greet_pending(a.reference)?.clone();
                Some((a.reference, a.package()?.id, a.feet(), greet))
            })
            .collect();
        let mut best: Option<(f32, Approach)> = None;
        for (actor, package, feet, greet) in owing {
            let distance = feet.distance(player);
            if best.as_ref().is_some_and(|b| b.0 <= distance) {
                continue;
            }
            let quest = ai
                .package_quest(actor, package)
                .or_else(|| rt.scene_package_quest(actor, package));
            let way = greet.ways.iter().find(|way| {
                within(rt, actor, way, feet)
                    && (!way.detect || rt.detects(actor, me))
                    && (way.conditions.is_empty()
                        || rt.package_conditions_pass(quest, actor, &way.conditions))
            });
            let topic = opening(greet.topic);
            if let Some(way) = way
                && fit(rt, &ai.ai, actor)
                && rt.can_open_with(actor, topic)
            {
                let approach = Approach {
                    actor,
                    way: way.clone(),
                    topic,
                    anchor: feet,
                    goal: None,
                    asked: None,
                };
                best = Some((distance, approach));
            }
        }
        if let Some((_, a)) = best {
            eprintln!("greeting: {:08x} comes to the player", a.actor.0);
            g.coming = Some(a);
            // At once: the walk starts in this frame.
            g.look_in = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_due_once_in_a_while_however_often_it_is_asked() {
        let mut g = Greeting::default();
        let looks = (0..60).filter(|_| g.look(1.0 / 60.0)).count();
        assert!((4..=5).contains(&looks), "{looks}");
    }

    #[test]
    fn one_whose_walk_ended_short_of_a_player_who_stayed_gives_up() {
        let player = Vec3::new(1000.0, 0.0, 0.0);
        assert_eq!(next(false, false, None, player), Next::SetOut);
        assert_eq!(next(false, true, Some(player), player), Next::WalkOn);
        assert_eq!(next(false, false, Some(player), player), Next::GiveUp);
        // The player went on: it walks after it.
        assert_eq!(next(false, false, Some(Vec3::ZERO), player), Next::SetOut);
        assert_eq!(next(true, false, Some(player), player), Next::Speak);
    }
}
