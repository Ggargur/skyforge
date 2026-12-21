//! Flying actors: the dragon in the air.
//!
//! An actor whose race has a flying movement type
//! ([`sky_ai::AiActor::flight_speeds`]) can be told to fly
//! ([`Flights::fly`]). The game then owns its body: the AI stops ticking it
//! ([`sky_ai::Ai::set_flying`]) and a [`sky_ai::Flier`] steers it each
//! frame ([`Flights::step`]); the actor's behavior graph is told the events
//! of the flight ([`sky_ai::Cue`]) and how it flies
//! ([`crate::animation::FlightFeed`]), and its top state (`ST_TakeOff`,
//! `ST_Flight`, `ST_Land`...) tells the flier when its take-off and
//! landing clips are over.
//!
//! # Life of a flight
//!
//! A flight lasts from [`Flights::fly`] until the flier is back on the
//! ground with an order that does not fly (landing, or [`Order::Stay`]):
//! then the actor is handed back to the AI, which puts its capsule where
//! it stands. A flight ends early when its actor is gone from the AI (its
//! cell unloaded, a script deleted it), or no longer flies under the AI.
//! Flights are not saved: a save keeps the actor's position, and an actor
//! loaded in the air falls to the ground and walks (near the player: a far
//! kinematic actor stays where it was put). The AI driver clears
//! them when it drops its actors.

use std::collections::HashMap;

use glam::Vec3;
use sky_ai::flight::Order;
use sky_ai::{Ai, Flier, GraphPose, Phase};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;

use crate::animation::{Animator, FlightFeed};

/// How far down the ground is looked for under a flier.
const GROUND_REACH: f32 = 60_000.0;
/// How far above the flier the ray starts, so that a flier that has
/// sunk into the ground still finds it.
const PROBE_LIFT: f32 = 256.0;

#[derive(Debug, Clone)]
struct Flight {
    flier: Flier,
    order: Order,
}

/// The flights under way.
#[derive(Debug, Clone, Default)]
pub struct Flights {
    flights: HashMap<GlobalFormId, Flight>,
}

impl Flights {
    /// Orders `reference` to fly (or changes where): false when the AI
    /// does not have it, or its race does not fly.
    pub fn fly(&mut self, ai: &mut Ai, reference: GlobalFormId, order: Order) -> bool {
        if let Some(f) = self.flights.get_mut(&reference) {
            f.order = order;
            return true;
        }
        let Some(a) = ai.actor(reference) else {
            return false;
        };
        let Some(speeds) = a.flight_speeds() else {
            return false;
        };
        let flier = Flier::new(a.feet(), a.yaw(), speeds);
        ai.set_flying(reference, true);
        self.flights.insert(reference, Flight { flier, order });
        true
    }

    /// Whether `reference` is under a flight (on the ground waiting to
    /// take off, in the air, or landing).
    pub fn is_flying(&self, reference: GlobalFormId) -> bool {
        self.flights.contains_key(&reference)
    }

    /// The flier of `reference`.
    pub fn flier(&self, reference: GlobalFormId) -> Option<&Flier> {
        self.flights.get(&reference).map(|f| &f.flier)
    }

    /// The flights under way.
    pub fn len(&self) -> usize {
        self.flights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.flights.is_empty()
    }

    /// Drops the flight of an actor the AI no longer has.
    pub fn forget(&mut self, reference: GlobalFormId) {
        self.flights.remove(&reference);
    }

    /// Drops every flight, and hands the actors back to the AI (the AI
    /// drops its actors, or a save loads).
    pub fn clear(&mut self, ai: &mut Ai) {
        for r in self.flights.drain().map(|(r, _)| r) {
            ai.set_flying(r, false);
        }
    }

    /// Advances every flight `dt` seconds: the flier steers, the graph
    /// hears the flight's events and is told how it flies, the AI puts the
    /// actor where the flier is. A flight whose actor is gone, or that
    /// has landed under an order that does not fly, ends.
    pub fn step(
        &mut self,
        dt: f32,
        ai: &mut Ai,
        animators: &mut HashMap<GlobalFormId, Animator>,
        mut collision: Option<&mut CollisionWorld>,
    ) {
        self.flights.retain(|&r, flight| {
            if !ai.is_flying(r) {
                // Gone from the AI, or handed back by someone else.
                if let Some(a) = animators.get_mut(&r) {
                    a.set_flight(None);
                }
                return false;
            }
            let mut animator = animators.get_mut(&r);
            let pose: Option<GraphPose> = animator.as_deref().and_then(Animator::flight_pose);
            let probe = flight.flier.pos().z + PROBE_LIFT;
            let ground = |p: glam::Vec2| {
                collision
                    .as_deref()
                    .and_then(|w| w.ground_below(Vec3::new(p.x, p.y, probe), probe + GROUND_REACH))
            };
            let cues = flight.flier.step(dt, &flight.order, &ground, pose);
            if let Some(a) = &mut animator {
                for cue in cues {
                    a.send_event(cue.event());
                }
            }
            let f = &flight.flier;
            ai.fly(r, f.pos(), f.yaw());
            if let Some(w) = collision.as_deref_mut() {
                w.move_actor(r.0, f.pos());
            }
            let down = f.phase() == Phase::Grounded && !wants_air(&flight.order);
            if let Some(a) = &mut animator {
                // A grounded flier is on foot again, taking off or not.
                a.set_flight((f.phase() != Phase::Grounded).then_some(FlightFeed {
                    speed: f.speed(),
                    turn: f.turning(),
                    pitch: f.pitch(),
                    climb: f.climb(),
                }));
            }
            if down {
                ai.set_flying(r, false);
            }
            !down
        });
    }
}

/// Whether an order keeps the flier in the air or sends it up.
fn wants_air(order: &Order) -> bool {
    !matches!(order, Order::Stay | Order::Land { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::{ActorSpec, FlightSpeeds, MovementModes};
    use sky_physics::PlayerConfig;

    const DT: f32 = 1.0 / 30.0;

    fn id(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    /// An AI with a dragon (0x50) and a goat (0x51), both on the ground
    /// at the origin.
    fn world() -> Ai {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        for (n, flies) in [(0x50, true), (0x51, false)] {
            ai.add(ActorSpec {
                reference: id(n),
                packages: Vec::new(),
                feet: Vec3::ZERO,
                yaw: 0.0,
                editor_cell: None,
                cell: None,
                capsule: PlayerConfig::default(),
                modes: MovementModes {
                    flight: flies.then(FlightSpeeds::default),
                    ..MovementModes::default()
                },
            });
        }
        ai
    }

    fn circle() -> Order {
        Order::Circle {
            centre: Vec3::new(0.0, 4000.0, 1800.0),
            radius: 3000.0,
            clockwise: false,
        }
    }

    fn run(fl: &mut Flights, ai: &mut Ai, seconds: f32) {
        let mut animators = HashMap::new();
        for _ in 0..(seconds / DT) as usize {
            fl.step(DT, ai, &mut animators, None);
        }
    }

    #[test]
    fn only_a_flying_race_is_ordered_to_fly() {
        let mut ai = world();
        let mut fl = Flights::default();
        assert!(!fl.fly(&mut ai, id(0x51), circle()), "a goat does not fly");
        assert!(!fl.fly(&mut ai, id(0x99), circle()), "nor does a stranger");
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x51)));
        assert!(fl.fly(&mut ai, id(0x50), circle()));
        assert!(ai.is_flying(id(0x50)));
        assert_eq!(fl.len(), 1);
    }

    #[test]
    fn a_flight_puts_the_actor_in_the_air_and_back_down_on_landing() {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.fly(&mut ai, id(0x50), circle());
        run(&mut fl, &mut ai, 25.0);
        let up = ai.actor(id(0x50)).unwrap().feet();
        assert!(up.z > 1000.0, "{up:?}");
        assert_eq!(fl.flier(id(0x50)).map(Flier::phase), Some(Phase::Flying));
        // Landing: the flight ends on the ground, and the AI has the
        // actor again.
        let place = Vec3::new(500.0, 500.0, 0.0);
        fl.fly(
            &mut ai,
            id(0x50),
            Order::Land {
                at: place,
                heading: 0.0,
            },
        );
        run(&mut fl, &mut ai, 90.0);
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        assert!(!ai.is_flying(id(0x50)));
        let down = ai.actor(id(0x50)).unwrap().feet();
        assert!(down.z.abs() < 1.0, "{down:?}");
        assert!(
            down.truncate().distance(place.truncate()) < 400.0,
            "{down:?}"
        );
    }

    #[test]
    fn a_flight_ends_with_its_actor() {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.fly(&mut ai, id(0x50), circle());
        ai.remove(id(0x50));
        run(&mut fl, &mut ai, 1.0);
        assert!(fl.is_empty());
        // A new actor of the same reference does not inherit the flight.
        ai.add(ActorSpec {
            reference: id(0x50),
            packages: Vec::new(),
            feet: Vec3::ZERO,
            yaw: 0.0,
            editor_cell: None,
            cell: None,
            capsule: PlayerConfig::default(),
            modes: MovementModes::default(),
        });
        run(&mut fl, &mut ai, 1.0);
        assert!(!ai.is_flying(id(0x50)));
        assert_eq!(ai.actor(id(0x50)).unwrap().feet(), Vec3::ZERO);
    }

    #[test]
    fn an_actor_handed_back_by_someone_else_ends_its_flight() {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.fly(&mut ai, id(0x50), circle());
        ai.set_flying(id(0x50), false);
        run(&mut fl, &mut ai, 1.0);
        assert!(fl.is_empty());
    }

    #[test]
    fn clearing_hands_every_actor_back() {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.fly(&mut ai, id(0x50), circle());
        fl.clear(&mut ai);
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x50)));
        // Forgetting one that is not flying is harmless.
        fl.forget(id(0x50));
    }

    #[test]
    fn a_new_order_changes_the_flight_without_starting_another() {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.fly(&mut ai, id(0x50), circle());
        run(&mut fl, &mut ai, 5.0);
        let before = fl.flier(id(0x50)).unwrap().pos();
        assert!(fl.fly(&mut ai, id(0x50), Order::Hover { at: before }));
        assert_eq!(fl.len(), 1);
        // It keeps flying from where it was.
        assert_eq!(fl.flier(id(0x50)).unwrap().pos(), before);
    }
}
