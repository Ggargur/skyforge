//! Flying actors: the dragon in the air.
//!
//! An actor whose race has a flying movement type
//! ([`sky_ai::AiActor::flight_speeds`]) flies when it is told to
//! ([`Flights::fly`]), when its package asks it to ([`Flights::drive`]:
//! `Orbit`, `Hover`, a perch) and when it fights ([`sky_ai::dragon`]: it
//! takes off, circles, hovers, dives, lands to fight on foot and takes
//! off again by its combat style's flight data). The game then owns its
//! body: the AI stops ticking it ([`sky_ai::Ai::set_flying`]; its package
//! is still chosen) and a [`sky_ai::Flier`] steers it each frame
//! ([`Flights::step`]); the actor's behavior graph is told the events of
//! the flight ([`sky_ai::Cue`]) and how it flies
//! ([`crate::animation::FlightFeed`]), and its top state (`ST_TakeOff`,
//! `ST_Flight`, `ST_Land`...) tells the flier when its take-off and
//! landing clips are over.
//!
//! # Who flies it
//!
//! A flight has a [`Source`]: `Manual` (the viewer's `--fly-actor`, a
//! caller of [`Flights::fly`]), `Package` or `Combat`. A manual flight is
//! the caller's: packages and fights leave it alone. Otherwise, each
//! frame ([`Flights::drive`]):
//!
//! - an actor with a foe flies by its brain: [`sky_ai::dragon::Brain`],
//!   one per fight, gives the order or lets it fight on foot; one whose
//!   package ignores combat flies the package instead;
//! - one without a foe whose package asks to orbit or hover flies that;
//! - one whose package is a `Patrol` flies the chain when its first marker
//!   is in the air ([`AIR_MARKER`]); where no ground is loaded to tell, one
//!   already in the air flies it. A chain that does not link back and ends
//!   on the ground ends with a landing there, and the flier stays down.
//!   After a fight a chain not yet ended starts again at its first marker;
//! - one without either, in the air, comes down: at the perch its package
//!   sits at, or where it is. A marker with "Is Perch" is come to from
//!   behind along its own heading, and the flier stays on it, also while
//!   a fight would have it on foot;
//! - one that may not fly (Dragonrend, `SetAllowFlying`) does so whatever
//!   else it has, and does not take off until it may.
//!
//! # Life of a flight
//!
//! A flight lasts from [`Flights::fly`] until the flier is back on the
//! ground with an order that does not fly (landing, or [`Order::Stay`]):
//! then the actor is handed back to the AI, which puts its capsule where
//! it stands. On a perch the flight goes on while its package sits there. A flight ends early when its actor is
//! gone from the AI (its cell unloaded, a script deleted it), or no longer
//! flies under the AI.
//! A flier that dies or is thrown down in the air leaves the flight
//! ([`Flights::forget`] gives the speed it flew at: the corpse falls
//! with it, so the dragon crashes). The AI driver clears the flights when
//! it drops its actors.
//!
//! # Saves
//!
//! A flight is saved ([`Flights::memories`], the `FLYR` section): how the
//! flier moves, its order and its source; the place is the actor's own.
//! The brain of a fight is not (it picks again, circling first). A flight
//! of an actor whose cell is not loaded when the save is made, or is
//! unloaded later, is kept to be taken up again when it is
//! ([`Flights::park`], [`Flights::added`]). A landing under way is flown
//! again from its approach; a flier restored in the air sends its graph
//! `TakeOff` (and `HoverStart`) as soon as the graph is on the ground
//! state, so the wings open again.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use sky_ai::dragon::{Brain, View};
use sky_ai::flight::{APPROACH_RADII, FlightMemory, MAX_FLIGHTS, Order, Source, Wish};
use sky_ai::{Ai, Flier, GraphPose, Phase};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::magic::CombatStyleFlight;

use crate::animation::{Animator, FlightFeed};

/// How far down the ground is looked for under a flier.
pub(crate) const GROUND_REACH: f32 = 60_000.0;
/// How far above the flier the ray starts, so that a flier that has
/// sunk into the ground still finds it.
const PROBE_LIFT: f32 = 256.0;
/// How high above its package's place an orbit flies. TODO(unverified).
pub const ORBIT_HEIGHT: f32 = 1800.0;
/// How high above its package's place a hover hangs when the package does
/// not say. TODO(unverified).
pub const HOVER_HEIGHT: f32 = 900.0;
/// The radius a package's orbit gets when it names none, units.
pub const ORBIT_RADIUS: f32 = 3000.0;
/// A patrol marker higher than this above the ground under it is in the
/// air: a flier flies there. TODO(unverified).
pub const AIR_MARKER: f32 = 500.0;
/// The most markers of a patrol chain that are followed.
pub const MAX_PATROL_LEGS: usize = 64;

/// A patrol's chain of markers, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Route {
    pub points: Vec<Vec3>,
    /// The last marker links back to the first.
    pub looped: bool,
}

/// What [`Flights::drive`] asks about patrols.
pub struct Patrols<'a> {
    /// The chain from a start marker.
    pub route: &'a dyn Fn(GlobalFormId) -> Route,
    /// Whether a point is in the air ([`AIR_MARKER`]); None where no
    /// ground is loaded, and so nothing is known.
    pub high: &'a dyn Fn(Vec3) -> Option<bool>,
    /// The terrain's height under a point of the chain from a start marker,
    /// from the records, loaded or not.
    pub terrain: &'a dyn Fn(GlobalFormId, Vec3) -> Option<f32>,
    /// Whether a `Sit` on this furniture holds the dragon at its height
    /// and opens it: a perch with a graph that knows `Open`.
    pub opens: &'a dyn Fn(GlobalFormId) -> bool,
    /// Where a script obliges a flier to land, and the heading there
    /// (`SetForcedLandingMarker`).
    pub landing: &'a dyn Fn(GlobalFormId) -> Option<(Vec3, f32)>,
}

/// Whether the flier has got to `goal`: within a turn radius, or past it
/// within two (it cannot turn tighter).
fn arrived(f: &Flier, goal: Vec3) -> bool {
    let to = (goal - f.pos()).truncate();
    let ahead = glam::Vec2::new(f.yaw().cos(), f.yaw().sin());
    let r = f.turn_radius();
    f.phase() == Phase::Flying
        && (to.length() < r || (to.length() < 2.0 * r && to.dot(ahead) < 0.0))
}

/// What the graph still has to be told of a flier restored from a save
/// (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
struct Owed {
    take_off: bool,
    hover: bool,
}

#[derive(Debug, Clone)]
struct Flight {
    flier: Flier,
    order: Order,
    source: Source,
    /// Land where it is, when the next step knows the ground.
    land_here: bool,
    /// It may not fly and has its order down: straight ahead, not round
    /// to where it is. Not saved: asked again after a load.
    grounding: bool,
    /// Its landing is the end of its patrol: the AI is told when it is
    /// down. Not saved: [`Flights::drive`] sets it each frame.
    ends_patrol: bool,
    /// The perch it lands on: it comes down at that height, not on the
    /// ground under it, and stays. Not saved: [`Flights::drive`] sets it
    /// each frame.
    perch: Option<GlobalFormId>,
    /// That perch opens ([`Patrols::opens`]). Not saved, as the perch.
    opens: bool,
    /// It sits on a perch with a fight that would have it on foot: it
    /// stays up there. Not saved: [`Flights::drive`] sets it each frame.
    held: bool,
    /// The perch was told to open. Each new order forgets it. Not saved:
    /// told again after a load, which an open one ignores.
    told: bool,
    /// The height it took off from: the ground, where none is known.
    floor: Option<f32>,
    owed: Owed,
}

/// The flights under way.
#[derive(Debug, Clone, Default)]
pub struct Flights {
    flights: HashMap<GlobalFormId, Flight>,
    /// The actors the AI runs whose race flies (what [`Flights::drive`]
    /// looks at).
    fliers: HashSet<GlobalFormId>,
    /// The fights of the fliers with a foe.
    brains: HashMap<GlobalFormId, Brain>,
    /// Flights of a save (or of actors whose cell unloaded) waiting for
    /// their actor to be run again ([`Flights::added`]).
    waiting: HashMap<GlobalFormId, FlightMemory>,
    /// The terrain under the end of each patrol chain that was looked up
    /// ([`Patrols::terrain`]): of the records, so no load changes it.
    terrain: HashMap<GlobalFormId, Option<f32>>,
}

impl Flights {
    /// Orders `reference` to fly (or changes where): false when the AI
    /// does not have it, or its race does not fly. A flight ordered here
    /// is [`Source::Manual`]: packages and fights leave it alone.
    pub fn fly(&mut self, ai: &mut Ai, reference: GlobalFormId, order: Order) -> bool {
        self.brains.remove(&reference);
        self.fly_as(ai, reference, order, Source::Manual)
    }

    fn fly_as(
        &mut self,
        ai: &mut Ai,
        reference: GlobalFormId,
        order: Order,
        source: Source,
    ) -> bool {
        if let Some(f) = self.flights.get_mut(&reference) {
            // A manual flight is not taken over.
            if f.source != Source::Manual || source == Source::Manual {
                f.order = order;
                f.source = source;
                f.land_here = false;
                f.grounding = false;
                f.perch = None;
                f.held = false;
                f.told = false;
            }
            return true;
        }
        let Some(a) = ai.actor(reference) else {
            return false;
        };
        let Some(speeds) = a.flight_speeds() else {
            return false;
        };
        let floor = Some(a.feet().z);
        let flier = Flier::new(a.feet(), a.yaw(), speeds);
        ai.set_flying(reference, true);
        self.flights.insert(
            reference,
            Flight {
                flier,
                order,
                source,
                land_here: false,
                grounding: false,
                ends_patrol: false,
                perch: None,
                opens: false,
                held: false,
                told: false,
                floor,
                owed: Owed::default(),
            },
        );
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

    /// Who ordered the flight of `reference`.
    pub fn source(&self, reference: GlobalFormId) -> Option<Source> {
        self.flights.get(&reference).map(|f| f.source)
    }

    /// The fight of `reference`, when it has a foe and flies.
    pub fn brain(&self, reference: GlobalFormId) -> Option<&Brain> {
        self.brains.get(&reference)
    }

    /// The flights under way.
    pub fn len(&self) -> usize {
        self.flights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.flights.is_empty()
    }

    /// The actors that can fly, for the driver to give foes
    /// ([`Flights::drive`]).
    pub fn fliers(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.fliers.iter().copied()
    }

    /// The flights under way, by actor.
    pub fn flying(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.flights.keys().copied()
    }

    /// A flier (an actor whose race flies) is run by the AI from now: it
    /// is looked at for foes and packages, and takes up the flight a save
    /// kept for it, when there is one.
    pub fn added(&mut self, ai: &mut Ai, reference: GlobalFormId) {
        self.fliers.insert(reference);
        if let Some(m) = self.waiting.remove(&reference) {
            self.take_up(ai, m);
        }
    }

    /// Drops the flight, brain and kept flight of an actor the AI no
    /// longer has (it died, or was thrown down: nothing of it is kept).
    /// Returns the velocity it flew at when it was in the air, for its
    /// corpse.
    pub fn forget(&mut self, reference: GlobalFormId) -> Option<Vec3> {
        self.fliers.remove(&reference);
        self.brains.remove(&reference);
        self.waiting.remove(&reference);
        self.flights
            .remove(&reference)
            .map(|f| f.flier.velocity())
            .filter(|v| *v != Vec3::ZERO)
    }

    /// Takes the actor's flight out of the AI's hands, keeping it for
    /// when the actor is run again: its cell unloaded.
    pub fn park(&mut self, reference: GlobalFormId) {
        let kept = self
            .flights
            .remove(&reference)
            .map(|f| memory(reference, &f));
        self.fliers.remove(&reference);
        self.brains.remove(&reference);
        if let Some(m) = kept
            && (self.waiting.len() < MAX_FLIGHTS || self.waiting.contains_key(&reference))
        {
            self.waiting.insert(reference, m);
        }
    }

    /// Drops the flights kept for actors not run (a save's, or of cells
    /// unloaded) whose actor `gone` says is dead or deleted: nothing of
    /// them outlives the actor.
    pub fn prune(&mut self, gone: impl Fn(GlobalFormId) -> bool) {
        self.waiting.retain(|&r, _| !gone(r));
    }

    /// How many flights wait for their actor ([`Flights::prune`]).
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Drops every flight, and hands the actors back to the AI (the AI
    /// drops its actors, or a save loads). The flights kept for actors
    /// not run yet go too.
    pub fn clear(&mut self, ai: &mut Ai) {
        for r in self.flights.drain().map(|(r, _)| r) {
            ai.set_flying(r, false);
        }
        self.fliers.clear();
        self.brains.clear();
        self.waiting.clear();
    }

    /// What a save keeps of the flights: those under way and those kept
    /// for actors not run, at most [`MAX_FLIGHTS`], by actor.
    pub fn memories(&self) -> Vec<FlightMemory> {
        let mut out: Vec<FlightMemory> = self
            .flights
            .iter()
            .map(|(&r, f)| memory(r, f))
            .chain(
                self.waiting
                    .values()
                    .filter(|m| !self.flights.contains_key(&m.reference))
                    .copied(),
            )
            .collect();
        out.sort_by_key(|m| m.reference);
        out.truncate(MAX_FLIGHTS);
        out
    }

    /// Gives a loaded save's flights: each is taken up when its actor is
    /// run ([`Flights::added`]) and is flying by then. Replaces the ones
    /// kept before (the AI has dropped its actors: [`Flights::clear`]).
    pub fn restore(&mut self, memories: Vec<FlightMemory>) {
        self.waiting.clear();
        for m in memories.into_iter().take(MAX_FLIGHTS) {
            self.waiting.insert(m.reference, m);
        }
    }

    /// The flight of a save, for the actor `m.reference` the AI runs: it
    /// flies from where the actor is.
    fn take_up(&mut self, ai: &mut Ai, m: FlightMemory) {
        let Some(a) = ai.actor(m.reference) else {
            return;
        };
        let Some(speeds) = a.flight_speeds() else {
            return;
        };
        let flier = Flier::resume(a.feet(), speeds, m.state);
        // One that stood on the ground with nothing to fly to has no
        // flight to take up.
        // (One perched has a `Land` order of its package's: kept until
        // the drive says whether it still perches.)
        let perched = m.source == Source::Package && matches!(m.order, Order::Land { .. });
        if flier.phase() == Phase::Grounded && !wants_air(&m.order) && !perched {
            return;
        }
        let airborne = flier.airborne();
        ai.set_flying(m.reference, true);
        self.flights.insert(
            m.reference,
            Flight {
                owed: Owed {
                    take_off: airborne,
                    hover: flier.phase() == Phase::Hovering,
                },
                flier,
                order: m.order,
                source: m.source,
                land_here: false,
                grounding: false,
                ends_patrol: false,
                perch: None,
                opens: false,
                held: false,
                told: false,
                floor: None,
            },
        );
    }

    /// What the fliers do on their own, for the actors the AI runs: each
    /// one with a foe (`foes`: the foe's feet) flies its fight, `style`
    /// giving its combat style's flight data; one without flies what its
    /// package asks, and one that has neither comes down. Actors that
    /// are flying under a manual order are left alone. One `allowed` says
    /// no of (Dragonrend, `SetAllowFlying`) comes down where it is and
    /// takes off for neither.
    pub fn drive(
        &mut self,
        dt: f32,
        ai: &mut Ai,
        foes: &HashMap<GlobalFormId, Vec3>,
        style: &dyn Fn(GlobalFormId) -> CombatStyleFlight,
        patrols: &Patrols<'_>,
        allowed: &dyn Fn(GlobalFormId) -> bool,
    ) {
        let ids: Vec<GlobalFormId> = self.fliers.iter().copied().collect();
        for r in ids {
            if self.source(r) == Some(Source::Manual) {
                continue;
            }
            if let Some(f) = self.flights.get_mut(&r) {
                f.ends_patrol = false;
                f.perch = None;
                f.held = false;
            }
            let Some(a) = ai.actor(r) else {
                continue;
            };
            // A package that ignores combat flies it instead of the fight,
            // as it walks an actor on foot.
            let ignores = a.package().is_some_and(|p| p.ignore_combat);
            let foe = foes.get(&r).filter(|_| !ignores);
            // Obliged to a marker (CK wiki "SetForcedLandingMarker -
            // Actor"): whatever had it land, the landing is there, and
            // nothing sends it elsewhere on the way. Not one whose package
            // names its perch: in "Alduin's Bane" (`MQ206BattleScene`) he
            // goes to the word wall with his marker set.
            // TODO(unverified): that, and that the marker does not call it
            // down by itself.
            let perches = foe.is_none() && matches!(a.flight_wish(), Some(Wish::Perch { .. }));
            if !perches
                && let Some(f) = self.flights.get_mut(&r)
                && f.flier.airborne()
                && (f.land_here || matches!(f.order, Order::Land { .. }))
                && allowed(r)
                && let Some((at, heading)) = (patrols.landing)(r)
            {
                f.order = Order::Land { at, heading };
                f.land_here = false;
                // A patrol's last landing moved there ends it all the same.
                f.ends_patrol = f.source == Source::Package
                    && matches!(a.flight_wish(), Some(Wish::Patrol { .. }));
                continue;
            }
            let wish = a.flight_wish();
            let flier = self.flights.get(&r).map(|f| &f.flier);
            let feet = flier.map_or_else(|| a.feet(), Flier::pos);
            let airborne = flier.is_some_and(Flier::airborne);
            if !allowed(r) {
                // A fight's brain picks anew once it may.
                self.brains.remove(&r);
                self.force_down(ai, r, airborne);
                continue;
            }
            if let Some(&foe) = foe {
                let view = View {
                    me: feet,
                    airborne,
                    hovering: flier.is_some_and(|f| f.phase() == Phase::Hovering),
                    foe,
                };
                // One made for another style (another package's) starts
                // over.
                let style = style(r);
                if self.brains.get(&r).is_some_and(|b| !b.fights_by(&style)) {
                    self.brains.remove(&r);
                }
                let brain = self
                    .brains
                    .entry(r)
                    .or_insert_with(|| Brain::new(style, r.0, airborne));
                match brain.think(dt, &view) {
                    Some(order) => {
                        self.fly_as(ai, r, order, Source::Combat);
                    }
                    // On foot: the combat has it; a flight still waiting
                    // on the ground is not one. One sitting on a perch
                    // does not climb down to fight.
                    None => match self.flights.get_mut(&r) {
                        Some(f) if sits(f) => f.held = true,
                        _ => self.release(ai, r),
                    },
                }
                continue;
            }
            self.brains.remove(&r);
            match wish {
                Some(Wish::Orbit { centre, radius }) => {
                    let order = Order::Circle {
                        centre: centre + Vec3::Z * ORBIT_HEIGHT,
                        radius: if radius > 0.0 { radius } else { ORBIT_RADIUS },
                        clockwise: false,
                    };
                    self.fly_as(ai, r, order, Source::Package);
                }
                Some(Wish::Hover { at, height }) => {
                    let height = height.map_or(HOVER_HEIGHT, f32::from);
                    let order = Order::Hover {
                        at: at + Vec3::Z * height,
                    };
                    self.fly_as(ai, r, order, Source::Package);
                }
                Some(Wish::Perch { at, on }) if airborne || self.perched(r, at) => {
                    // To a perch that opens it comes straight from where
                    // it is: a line laid any other way it can circle
                    // beside for ever. Laid anew only from far off. To
                    // any other perch it comes by the perch's own
                    // heading, and the flier sees that it gets onto it.
                    // Anywhere else it keeps the heading it came in with.
                    let opens = on.is_some_and(|o| (patrols.opens)(o));
                    let facing = on.filter(|_| !opens).and_then(|o| perch_facing(ai, o));
                    let there = |o: &Order| {
                        matches!(o, Order::Land { at: a, heading }
                            if *a == at && facing.is_none_or(|y| y == *heading))
                    };
                    let straight = self.flights.get(&r).and_then(|f| {
                        let to = (at - f.flier.pos()).truncate();
                        let far = to.length() > f.flier.turn_radius();
                        let coming = f.flier.phase() == Phase::Flying;
                        (opens && coming && far).then(|| to.y.atan2(to.x))
                    });
                    if straight.is_some() || !self.flights.get(&r).is_some_and(|f| there(&f.order))
                    {
                        let yaw = ai.actor(r).map_or(0.0, |a| a.yaw());
                        let heading = straight.or(facing).unwrap_or(yaw);
                        let order = Order::Land { at, heading };
                        self.fly_as(ai, r, order, Source::Package);
                    }
                    if let Some(f) = self.flights.get_mut(&r) {
                        f.perch = on.filter(|_| opens || facing.is_some());
                        f.opens = opens;
                    }
                }
                Some(Wish::Patrol { start, over }) => {
                    if !self.patrol(ai, r, airborne, (start, over), patrols) {
                        self.come_down(ai, r, airborne);
                    }
                }
                // On foot, or at a perch it is not in the air for.
                Some(Wish::Perch { .. }) | None => self.come_down(ai, r, airborne),
            }
        }
    }

    /// Whether `reference` stands where its package's perch order put it.
    fn perched(&self, reference: GlobalFormId, at: Vec3) -> bool {
        self.flights.get(&reference).is_some_and(|f| {
            f.flier.phase() == Phase::Grounded
                && matches!(f.order, Order::Land { at: a, .. } if a == at)
        })
    }

    /// Whether `reference` sits on a perch it flew to: there a scene's
    /// package has arrived, though the AI does not walk it.
    pub fn on_perch(&self, reference: GlobalFormId) -> bool {
        self.flights
            .get(&reference)
            .is_some_and(|f| f.perch.is_some() && f.flier.phase() == Phase::Grounded)
    }

    /// Flies the chain from `start`, marker by marker: false when the
    /// actor is on foot (the chain starts on the ground). The marker flown
    /// to is read back from the order, so a save keeps the place in the
    /// chain.
    ///
    /// A chain that does not link back and ends on the ground ends with a
    /// landing there. Once it is down the AI is told the patrol is over
    /// ([`Ai::end_patrol`]): its procedure, which saves keep, stands
    /// where it landed and asks for no flight again. One that ends in the
    /// air is over when the flier gets to its last marker, which it then
    /// circles (`over`).
    fn patrol(
        &mut self,
        ai: &mut Ai,
        r: GlobalFormId,
        airborne: bool,
        (start, over): (GlobalFormId, bool),
        patrols: &Patrols<'_>,
    ) -> bool {
        let route = (patrols.route)(start);
        // Flown to its end: it circles the last marker, after a fight too.
        if over {
            let Some(&goal) = route.points.last() else {
                return false;
            };
            if !(patrols.high)(goal).unwrap_or(airborne) {
                return false;
            }
            self.fly_as(ai, r, Order::FlyTo { goal }, Source::Package);
            return true;
        }
        // On its last landing already (a save's too): it goes on.
        if !route.looped
            && let Some(f) = self.flights.get_mut(&r)
            && f.source == Source::Package
            && matches!(f.order, Order::Land { at, .. } if route.points.last() == Some(&at))
        {
            f.ends_patrol = true;
            return true;
        }
        let flight = self.flights.get(&r).cloned();
        let flight = flight.as_ref();
        let leg = flight.and_then(|f| match f.order {
            Order::FlyTo { goal } if f.source == Source::Package => {
                route.points.iter().position(|&p| p == goal)
            }
            _ => None,
        });
        let next = match (leg, flight) {
            (Some(k), Some(f)) => {
                let last = k + 1 == route.points.len();
                let there = arrived(&f.flier, route.points[k]);
                // At the end of its chain in the air: the patrol is over.
                let end = route.points[k];
                if there
                    && last
                    && !route.looped
                    && (patrols.high)(end).or_else(|| self.over_terrain(start, end, patrols))
                        == Some(true)
                {
                    ai.end_patrol(r);
                }
                if !there || (last && !route.looped) {
                    k
                } else if last {
                    0
                } else {
                    k + 1
                }
            }
            _ => {
                let Some(&first) = route.points.first() else {
                    return false;
                };
                // Where nothing is known, a flier in the air flies on.
                if !(patrols.high)(first).unwrap_or(airborne) {
                    return false;
                }
                0
            }
        };
        let goal = route.points[next];
        let lands =
            !route.looped && next + 1 == route.points.len() && (patrols.high)(goal) == Some(false);
        let order = if lands {
            let from = flight.map(|f| (f.flier.pos(), f.flier.yaw()));
            let (from, yaw) = from.unwrap_or((goal, 0.0));
            let to = (goal - from).truncate();
            let heading = if to.length_squared() > 1.0 {
                to.y.atan2(to.x)
            } else {
                yaw
            };
            Order::Land { at: goal, heading }
        } else {
            Order::FlyTo { goal }
        };
        self.fly_as(ai, r, order, Source::Package);
        if let Some(f) = self.flights.get_mut(&r) {
            f.ends_patrol = lands;
        }
        true
    }

    /// Whether the end of the chain from `start` is in the air by the
    /// terrain's record, read once for each chain: the player may be far
    /// from where it ends.
    fn over_terrain(
        &mut self,
        start: GlobalFormId,
        end: Vec3,
        patrols: &Patrols<'_>,
    ) -> Option<bool> {
        let ground = *(self.terrain.entry(start)).or_insert_with(|| (patrols.terrain)(start, end));
        Some(end.z - ground? > AIR_MARKER)
    }

    /// Lands a flight in the air where it is (one already landing goes
    /// on), and ends one still on the ground.
    fn come_down(&mut self, ai: &mut Ai, reference: GlobalFormId, airborne: bool) {
        if !airborne {
            self.release(ai, reference);
        } else if let Some(f) = self.flights.get_mut(&reference)
            && !matches!(f.order, Order::Land { .. })
        {
            f.land_here = true;
        }
    }

    /// [`come_down`](Self::come_down) for one that may not fly: whatever
    /// it was told, a perch or a foe far off, it lands ahead of where it
    /// is, as soon as its take-off is over.
    fn force_down(&mut self, ai: &mut Ai, reference: GlobalFormId, airborne: bool) {
        if !airborne {
            self.release(ai, reference);
        } else if let Some(f) = self.flights.get_mut(&reference)
            && !f.grounding
            && f.flier.phase() != Phase::TakingOff
        {
            f.grounding = true;
            f.land_here = true;
        }
    }

    /// Ends a flight that has not left the ground (nothing to fly to).
    fn release(&mut self, ai: &mut Ai, reference: GlobalFormId) {
        if self
            .flights
            .get(&reference)
            .is_some_and(|f| f.source != Source::Manual && !f.flier.airborne())
        {
            self.flights.remove(&reference);
            ai.set_flying(reference, false);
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
    ) -> Vec<GlobalFormId> {
        let mut opened = Vec::new();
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
            // A perch is its own ground: a wall's is over the ground. Far
            // out on the way to it, ground higher than it is flown over.
            let perch = flight.perch.and(match flight.order {
                Order::Land { at, .. } => Some(at),
                _ => None,
            });
            flight.flier.set_perch(perch.is_some() && !flight.opens);
            let far = APPROACH_RADII * flight.flier.turn_radius();
            let ground = |p: glam::Vec2| {
                let under = || {
                    let w = collision.as_deref()?;
                    w.ground_below(Vec3::new(p.x, p.y, probe), probe + GROUND_REACH)
                };
                match perch {
                    Some(at) if p.distance(at.truncate()) > far => {
                        Some(under().map_or(at.z, |z| z.max(at.z)))
                    }
                    Some(at) => Some(at.z),
                    None => under(),
                }
            };
            if std::mem::take(&mut flight.land_here) {
                let mut p = flight.flier.pos();
                if flight.grounding {
                    // On the line it flies, as far as an approach may
                    // start from: room to level off and glide down with
                    // no turn to come round. TODO(unverified): how the
                    // game brings a dragon down.
                    let ahead = flight.flier.turn_radius() * (APPROACH_RADII - 0.5);
                    let (sin, cos) = flight.flier.yaw().sin_cos();
                    p += Vec3::new(cos, sin, 0.0) * ahead;
                }
                let z = ground(p.truncate()).or(flight.floor).unwrap_or(p.z);
                flight.order = Order::Land {
                    at: p.truncate().extend(z),
                    heading: flight.flier.yaw(),
                };
            }
            flight
                .flier
                .look_at(ai.actor(r).and_then(sky_ai::AiActor::act_at));
            let cues = flight.flier.step(dt, &flight.order, &ground, pose);
            if let Some(a) = &mut animator {
                for cue in cues {
                    a.send_event(cue.event());
                }
                // A flier taken up from a save: its graph is on the
                // ground, and has to take off to fly.
                match pose {
                    Some(GraphPose::Ground) if flight.owed.take_off => {
                        flight.owed.take_off = false;
                        a.send_event(sky_ai::Cue::TakeOff.event());
                    }
                    Some(GraphPose::Flight) if flight.owed.hover => {
                        flight.owed = Owed::default();
                        a.send_event(sky_ai::Cue::HoverStart.event());
                    }
                    Some(_) => flight.owed.take_off = false,
                    None => flight.owed = Owed::default(),
                }
            }
            let f = &flight.flier;
            ai.fly(r, f.pos(), f.yaw());
            let there = matches!(flight.order, Order::Hover { at } if f.hangs_over(at));
            ai.set_hovering(r, there && flight.source == Source::Package);
            if let Some(w) = collision.as_deref_mut() {
                w.move_actor(r.0, f.pos());
            }
            if let Some(on) = flight.perch
                && flight.opens
                && f.phase() == Phase::Grounded
                && !std::mem::replace(&mut flight.told, true)
            {
                opened.push(on);
            }
            let down = f.phase() == Phase::Grounded
                && !wants_air(&flight.order)
                && flight.perch.is_none()
                && !flight.held;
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
                if flight.ends_patrol {
                    ai.end_patrol(r);
                }
            }
            !down
        });
        opened
    }
}

/// The way a dragon on the perch `on` faces: its marker's heading; none
/// when `on` is not a perch the AI knows.
fn perch_facing(ai: &Ai, on: GlobalFormId) -> Option<f32> {
    let f = ai.furniture.get(on).filter(|f| f.perch)?;
    let yaw = f.markers.first()?.yaw;
    yaw.is_finite().then_some(yaw)
}

/// Whether a flight is one sitting on a perch: a package's landing that
/// is over and was not ended ([`Flights::step`] ends every other).
fn sits(f: &Flight) -> bool {
    f.source == Source::Package
        && f.flier.phase() == Phase::Grounded
        && matches!(f.order, Order::Land { .. })
}

fn memory(reference: GlobalFormId, f: &Flight) -> FlightMemory {
    FlightMemory {
        reference,
        state: f.flier.state(),
        order: f.order,
        source: f.source,
    }
}

/// Whether an order keeps the flier in the air or sends it up.
fn wants_air(order: &Order) -> bool {
    !matches!(order, Order::Stay | Order::Land { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::flight::HOVER_REACH;
    use sky_ai::flight::Source;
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
            ai.add(spec(n, Vec3::ZERO, Vec::new(), flies));
        }
        ai
    }

    fn spec(n: u32, feet: Vec3, packages: Vec<sky_ai::Package>, flies: bool) -> ActorSpec {
        ActorSpec {
            reference: id(n),
            packages,
            feet,
            yaw: 0.0,
            editor_cell: None,
            cell: None,
            capsule: PlayerConfig::default(),
            modes: MovementModes {
                flight: flies.then(FlightSpeeds::default),
                ..MovementModes::default()
            },
        }
    }

    /// The world's dragon registered as a flier, as the driver does.
    fn driven() -> (Ai, Flights) {
        let mut ai = world();
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        (ai, fl)
    }

    fn style(hover: f32, dive: f32, ground: f32) -> CombatStyleFlight {
        CombatStyleFlight {
            hover_chance: hover,
            dive_bomb_chance: dive,
            ground_attack_chance: ground,
            hover_time: 0.0,
            ground_attack_time: 0.0,
            ..CombatStyleFlight::default()
        }
    }

    /// Runs `seconds`, the dragon fighting a foe at `foe` (none: it has
    /// none) with `style`.
    fn fight(
        fl: &mut Flights,
        ai: &mut Ai,
        seconds: f32,
        foe: Option<Vec3>,
        style: CombatStyleFlight,
    ) {
        let mut animators = HashMap::new();
        let foes: HashMap<GlobalFormId, Vec3> = foe.map(|f| (id(0x50), f)).into_iter().collect();
        for _ in 0..(seconds / DT) as usize {
            fl.drive(DT, ai, &foes, &|_| style, &no_patrols(), &|_| true);
            fl.step(DT, ai, &mut animators, None);
        }
    }

    /// Runs until `done` holds (at most `limit` seconds); the seconds.
    fn until(
        fl: &mut Flights,
        ai: &mut Ai,
        foe: Option<Vec3>,
        style: CombatStyleFlight,
        limit: f32,
        done: &dyn Fn(&Flights, &Ai) -> bool,
    ) -> Option<f32> {
        let mut t = 0.0;
        while t < limit {
            if done(fl, ai) {
                return Some(t);
            }
            fight(fl, ai, DT, foe, style);
            t += DT;
        }
        done(fl, ai).then_some(t)
    }

    fn no_patrols() -> Patrols<'static> {
        Patrols {
            landing: &|_| None,
            route: &|_| Route::default(),
            high: &|_| Some(false),
            opens: &|_| false,
            terrain: &|_, _| None,
        }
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

    // ---- fights ----

    fn foe() -> Vec3 {
        Vec3::new(0.0, 6000.0, 0.0)
    }

    #[test]
    fn a_dragon_with_a_foe_takes_off_and_circles_it() {
        let (mut ai, mut fl) = driven();
        // A dragon on the ground by a style that never lands.
        let s = style(0.0, 0.0, 0.0);
        fight(&mut fl, &mut ai, 25.0, Some(foe()), s);
        assert_eq!(fl.source(id(0x50)), Some(Source::Combat));
        let f = fl.flier(id(0x50)).unwrap();
        assert!(f.pos().z > 800.0, "{:?}", f.pos());
        assert!(fl.brain(id(0x50)).is_some());
        // It stays within the circle's reach of the foe.
        let near = f.pos().truncate().distance(foe().truncate());
        assert!(near < 6000.0, "{near}");
    }

    #[test]
    fn a_ground_attack_lands_the_dragon_to_fight_on_foot_and_it_takes_off_again() {
        let (mut ai, mut fl) = driven();
        // Up, in a fight (a dragon that met its foe in the air).
        let s = style(0.0, 0.0, 1.0);
        fl.fly_as(&mut ai, id(0x50), circle(), Source::Combat);
        fl.step(DT, &mut ai, &mut HashMap::new(), None);
        let up = until(&mut fl, &mut ai, Some(foe()), s, 30.0, &|fl, _| {
            fl.flier(id(0x50))
                .is_some_and(|f| f.phase() == Phase::Flying)
        });
        assert!(up.is_some());
        // It picks the ground attack, comes down by its foe and the AI has
        // it again.
        let down = until(&mut fl, &mut ai, Some(foe()), s, 120.0, &|fl, ai| {
            fl.flier(id(0x50)).is_none() && !ai.is_flying(id(0x50))
        });
        assert!(down.is_some(), "{:?}", fl.brain(id(0x50)));
        assert!(fl.brain(id(0x50)).unwrap().grounded());
        let at = ai.actor(id(0x50)).unwrap().feet();
        assert!(at.z.abs() < 5.0, "{at:?}");
        assert!(
            (at.truncate().distance(foe().truncate()) - sky_ai::dragon::GROUND_STANDOFF).abs()
                < 300.0,
            "{at:?}"
        );
        // After the ground time it takes off again.
        let again = until(&mut fl, &mut ai, Some(foe()), s, 120.0, &|fl, _| {
            fl.flier(id(0x50)).is_some_and(|f| f.airborne())
        });
        let again = again.expect("it took off again");
        assert!(
            (sky_ai::dragon::GROUND_TIME.0 - 1.0..sky_ai::dragon::GROUND_TIME.0 + 2.0)
                .contains(&again),
            "{again}"
        );
    }

    /// `seconds` of a fight by a dragon that may not fly; `packages` asks
    /// the same of a package's flight.
    fn grounded_for(fl: &mut Flights, ai: &mut Ai, seconds: f32, foe: Option<Vec3>) {
        let mut animators = HashMap::new();
        let foes: HashMap<GlobalFormId, Vec3> = foe.map(|f| (id(0x50), f)).into_iter().collect();
        let s = style(0.0, 0.0, 0.0);
        for _ in 0..(seconds / DT) as usize {
            fl.drive(DT, ai, &foes, &|_| s, &no_patrols(), &|_| false);
            fl.step(DT, ai, &mut animators, None);
        }
    }

    #[test]
    fn a_dragon_that_may_not_fly_lands_stays_down_and_flies_again() {
        let (mut ai, mut fl) = driven();
        let s = style(0.0, 0.0, 0.0);
        fight(&mut fl, &mut ai, 25.0, Some(foe()), s);
        assert!(fl.flier(id(0x50)).unwrap().pos().z > 800.0);
        grounded_for(&mut fl, &mut ai, 120.0, Some(foe()));
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        assert!(!ai.is_flying(id(0x50)), "the combat has it on foot");
        assert!(fl.brain(id(0x50)).is_none());
        let at = ai.actor(id(0x50)).unwrap().feet();
        assert!(at.z.abs() < 5.0, "{at:?}");
        fight(&mut fl, &mut ai, 25.0, Some(foe()), s);
        assert!(fl.flier(id(0x50)).unwrap().pos().z > 800.0, "up again");
    }

    #[test]
    fn a_dragon_on_the_ground_that_may_not_fly_does_not_take_off() {
        let (mut ai, mut fl) = driven();
        grounded_for(&mut fl, &mut ai, 10.0, Some(foe()));
        assert!(fl.is_empty() && !ai.is_flying(id(0x50)));
        // Nor for its package.
        let (mut ai, mut fl) = orbiting_dragon();
        at_hour_as(&mut fl, &mut ai, 8.0, 20.0, false);
        assert!(fl.is_empty() && !ai.is_flying(id(0x50)));
        at_hour(&mut fl, &mut ai, 8.0, 20.0);
        assert_eq!(fl.source(id(0x50)), Some(Source::Package));
        // In the air on its package, it comes down.
        at_hour_as(&mut fl, &mut ai, 8.0, 90.0, false);
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
    }

    #[test]
    fn a_forced_landing_marker_takes_the_next_landing() {
        let marker = Vec3::new(2500.0, -2500.0, 0.0);
        let patrols = Patrols {
            landing: &|_| Some((marker, 0.0)),
            ..no_patrols()
        };
        // A fight's ground attack, and one that only lost its foe.
        for (ground, foe) in [(1.0, Some(foe())), (0.0, None)] {
            let (mut ai, mut fl) = driven();
            let air = style(0.0, 0.0, 0.0);
            fight(&mut fl, &mut ai, 25.0, Some(self::foe()), air);
            assert!(fl.flier(id(0x50)).unwrap().pos().z > 800.0);
            let s = style(0.0, 0.0, ground);
            let foes: HashMap<_, _> = foe.map(|f| (id(0x50), f)).into_iter().collect();
            let mut t = 0.0;
            while fl.flier(id(0x50)).is_some_and(|f| f.airborne()) {
                fl.drive(DT, &mut ai, &foes, &|_| s, &patrols, &|_| true);
                fl.step(DT, &mut ai, &mut HashMap::new(), None);
                t += DT;
                assert!(t < 120.0, "never down: {:?}", fl.flier(id(0x50)));
            }
            let at = fl
                .flier(id(0x50))
                .map_or_else(|| ai.actor(id(0x50)).unwrap().feet(), Flier::pos);
            assert!(at.distance(marker) < 200.0, "ground {ground}: {at:?}");
        }
    }

    #[test]
    fn a_dragon_that_loses_its_foe_comes_down_where_it_is() {
        let (mut ai, mut fl) = driven();
        let s = style(0.0, 0.0, 0.0);
        fight(&mut fl, &mut ai, 25.0, Some(foe()), s);
        assert!(fl.flier(id(0x50)).unwrap().airborne());
        let above = fl.flier(id(0x50)).unwrap().pos();
        fight(&mut fl, &mut ai, 120.0, None, s);
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        assert!(!ai.is_flying(id(0x50)));
        assert!(fl.brain(id(0x50)).is_none(), "the fight is over");
        let down = ai.actor(id(0x50)).unwrap().feet();
        assert!(down.z.abs() < 5.0, "{down:?}");
        // Near where it was over, not back where it started.
        assert!(
            down.truncate().distance(above.truncate()) < 9000.0,
            "{down:?} {above:?}"
        );
    }

    #[test]
    fn a_manual_flight_is_left_alone_by_fights_and_packages() {
        let (mut ai, mut fl) = driven();
        let hold = Order::Hover {
            at: Vec3::new(0.0, 0.0, 1500.0),
        };
        fl.fly(&mut ai, id(0x50), hold);
        fight(&mut fl, &mut ai, 30.0, Some(foe()), style(1.0, 1.0, 1.0));
        assert_eq!(fl.source(id(0x50)), Some(Source::Manual));
        assert!(fl.brain(id(0x50)).is_none(), "no fight was started");
        let at = fl.flier(id(0x50)).unwrap().pos();
        assert!(at.truncate().length() < 200.0, "{at:?}");
        // Without a foe it does not come down either.
        fight(&mut fl, &mut ai, 20.0, None, style(1.0, 1.0, 1.0));
        assert!(fl.flier(id(0x50)).unwrap().airborne());
    }

    #[test]
    fn a_goat_with_a_foe_does_not_fly() {
        let mut ai = world();
        let mut fl = Flights::default();
        // (A goat is never registered as a flier.)
        let foes = HashMap::from([(id(0x51), foe())]);
        let style = |_| CombatStyleFlight::default();
        fl.drive(DT, &mut ai, &foes, &style, &no_patrols(), &|_| true);
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x51)));
    }

    // ---- packages ----

    struct Host;

    impl sky_ai::AiHost for Host {
        fn conditions_pass(&mut self, _: GlobalFormId, _: &sky_ai::Package) -> bool {
            true
        }
        fn position_of(&mut self, _: GlobalFormId) -> Option<Vec3> {
            Some(Vec3::new(3000.0, 0.0, 0.0))
        }
        fn linked_reference(
            &mut self,
            _: GlobalFormId,
            _: Option<GlobalFormId>,
        ) -> Option<GlobalFormId> {
            None
        }
    }

    fn package(
        id_: u32,
        procedure: sky_ai::ProcedureKind,
        hour: i8,
        hours: i32,
    ) -> sky_ai::Package {
        use sky_records::package::PackageSchedule;
        sky_ai::Package {
            id: id(id_),
            edid: format!("P{id_:x}"),
            procedure,
            schedule: PackageSchedule {
                month: -1,
                day_of_week: -1,
                date: 0,
                hour,
                minute: -1,
                unused: [0; 3],
                duration: hours * 60,
            },
            conditions: Vec::new(),
            location: Some(sky_ai::PackageLocation {
                place: sky_ai::Location::NearReference(id(0x900)),
                radius: 2500.0,
            }),
            target: None,
            gait: sky_physics::Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        }
    }

    /// Ticks the AI at `hour` for `seconds`, driving the flights.
    fn at_hour(fl: &mut Flights, ai: &mut Ai, hour: f64, seconds: f32) {
        at_hour_as(fl, ai, hour, seconds, true);
    }

    fn at_hour_as(fl: &mut Flights, ai: &mut Ai, hour: f64, seconds: f32, may: bool) {
        let nav = sky_ai::NavWorld::new();
        let ready = |_: Vec3| true;
        let mut animators = HashMap::new();
        let time = sky_ai::GameTime::from_days_since_start(hour / 24.0);
        let foes = HashMap::new();
        for _ in 0..(seconds / DT) as usize {
            ai.tick(
                sky_ai::Frame {
                    dt: DT,
                    time,
                    nav: &nav,
                    collision: None,
                    player: Vec3::new(0.0, 0.0, 0.0),
                    ground_ready: &ready,
                },
                &mut Host,
            );
            fl.drive(
                DT,
                ai,
                &foes,
                &|_| CombatStyleFlight::default(),
                &no_patrols(),
                &|_| may,
            );
            fl.step(DT, ai, &mut animators, None);
        }
    }

    /// The whole way of a hover's shout: flown there, it hangs, and its
    /// act is ready.
    #[test]
    fn a_dragon_that_hangs_over_its_place_is_ready_to_shout() {
        let (mut ai, mut fl) = orbiting_dragon();
        let mut hover = package(0x304, sky_ai::ProcedureKind::Other("Hover".into()), -1, 0);
        hover.allow.hover_height = Some(1200);
        hover.act = Some(sky_ai::Act {
            deed: sky_ai::Deed::Shout(id(0x700)),
            target: sky_ai::Target::Reference(id(0x900)),
            hold_when_blocked: false,
        });
        assert!(ai.set_scene_package(id(0x50), Some(hover)));
        at_hour(&mut fl, &mut ai, 20.0, 1.0);
        assert_eq!(ai.ready_acts().count(), 0, "on its way");
        at_hour(&mut fl, &mut ai, 20.0, 40.0);
        assert_eq!(ai.ready_acts().count(), 1);
        let up = fl.flier(id(0x50)).unwrap().pos().z;
        assert!((up - 1200.0).abs() <= HOVER_REACH, "{up}");
        // One that may not fly is not there, and shouts from nowhere.
        at_hour_as(&mut fl, &mut ai, 20.0, 10.0, false);
        assert_eq!(ai.ready_acts().count(), 0);
    }

    fn orbiting_dragon() -> (Ai, Flights) {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let packages = vec![
            package(0x300, sky_ai::ProcedureKind::Other("Orbit".into()), 6, 6),
            package(0x301, sky_ai::ProcedureKind::Other("Hover".into()), 12, 1),
            package(0x302, sky_ai::ProcedureKind::Sit, 13, 3),
            package(0x303, sky_ai::ProcedureKind::Travel, -1, 0),
        ];
        ai.add(spec(0x50, Vec3::ZERO, packages, true));
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        (ai, fl)
    }

    #[test]
    fn a_dragon_with_an_orbit_package_takes_off_and_circles_its_place() {
        let (mut ai, mut fl) = orbiting_dragon();
        at_hour(&mut fl, &mut ai, 8.0, 40.0);
        assert_eq!(fl.source(id(0x50)), Some(Source::Package));
        let f = fl.flier(id(0x50)).unwrap();
        assert_eq!(f.phase(), Phase::Flying);
        assert!(f.pos().z > ORBIT_HEIGHT * 0.5, "{:?}", f.pos());
        // Around the package's place (3000, 0), within its radius and the
        // turn radius.
        let d = f.pos().truncate().distance(glam::Vec2::new(3000.0, 0.0));
        assert!(d < 4500.0, "{d}");
    }

    #[test]
    fn a_hover_package_hangs_over_its_place_and_a_walking_one_brings_the_dragon_down() {
        let (mut ai, mut fl) = orbiting_dragon();
        at_hour(&mut fl, &mut ai, 8.0, 30.0);
        at_hour(&mut fl, &mut ai, 12.2, 40.0);
        let f = fl.flier(id(0x50)).unwrap();
        assert_eq!(f.phase(), Phase::Hovering, "{:?}", f.pos());
        let over = f.pos().truncate().distance(glam::Vec2::new(3000.0, 0.0));
        assert!(over < 300.0, "{over}");
        // Evening: a package on foot. It lands and walks again.
        at_hour(&mut fl, &mut ai, 20.0, 90.0);
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x50)));
        assert!(ai.actor(id(0x50)).unwrap().feet().z.abs() < 5.0);
    }

    /// A package's style stands in for the dragon's: the fight under the
    /// old one is not carried on.
    #[test]
    fn a_dragon_on_foot_takes_off_when_its_style_stops_fighting_on_foot() {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        ai.add(spec(0x50, Vec3::ZERO, Vec::new(), true));
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        let foes: HashMap<GlobalFormId, Vec3> = [(id(0x50), Vec3::new(500.0, 0.0, 0.0))]
            .into_iter()
            .collect();
        let lands = style(0.0, 0.0, 1.0);
        fl.drive(DT, &mut ai, &foes, &|_| lands, &no_patrols(), &|_| true);
        assert!(!fl.is_flying(id(0x50)), "on foot");
        let never = style(1.0, 0.0, 0.0);
        fl.drive(DT, &mut ai, &foes, &|_| never, &no_patrols(), &|_| true);
        assert_eq!(fl.source(id(0x50)), Some(Source::Combat));
    }

    /// Alduin's perch on Helgen's tower ignores combat: the archers he
    /// fights do not take him off it.
    #[test]
    fn a_package_that_ignores_combat_flies_the_dragon_instead_of_its_fight() {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut orbit = package(0x300, sky_ai::ProcedureKind::Other("Orbit".into()), -1, 0);
        orbit.ignore_combat = true;
        ai.add(spec(0x50, Vec3::ZERO, vec![orbit], true));
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        at_hour(&mut fl, &mut ai, 8.0, 5.0);
        let foes = [(id(0x50), Vec3::new(500.0, 0.0, 0.0))]
            .into_iter()
            .collect();
        let style = style(1.0, 0.0, 0.0);
        fl.drive(DT, &mut ai, &foes, &|_| style, &no_patrols(), &|_| true);
        assert_eq!(fl.source(id(0x50)), Some(Source::Package));
    }

    #[test]
    fn a_perch_package_lands_a_dragon_in_the_air_at_the_perch() {
        let (mut ai, mut fl) = orbiting_dragon();
        at_hour(&mut fl, &mut ai, 8.0, 30.0);
        // The afternoon: it sits at the place the package names.
        // It comes down in a spiral over the place, which takes a while.
        at_hour(&mut fl, &mut ai, 14.0, 150.0);
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        let down = ai.actor(id(0x50)).unwrap().feet();
        assert!(down.z.abs() < 5.0, "{down:?}");
        assert!(
            down.truncate().distance(glam::Vec2::new(3000.0, 0.0)) < 600.0,
            "{down:?}"
        );
    }

    struct WallHost;

    impl sky_ai::AiHost for WallHost {
        fn conditions_pass(&mut self, _: GlobalFormId, _: &sky_ai::Package) -> bool {
            true
        }
        fn position_of(&mut self, _: GlobalFormId) -> Option<Vec3> {
            Some(Vec3::new(3000.0, 0.0, 800.0))
        }
        fn linked_reference(
            &mut self,
            _: GlobalFormId,
            _: Option<GlobalFormId>,
        ) -> Option<GlobalFormId> {
            None
        }
    }

    /// Ticks a `Sit` on the wall at (3000, 0, 800), over ground at 0,
    /// which `opens` says whether it opens; the walls told to open.
    fn perch_on_a_wall(
        fl: &mut Flights,
        ai: &mut Ai,
        seconds: f32,
        opens: bool,
    ) -> Vec<GlobalFormId> {
        perch_forced(fl, ai, seconds, opens, None)
    }

    /// [`perch_on_a_wall`], obliged to land at `marker` if there is one.
    fn perch_forced(
        fl: &mut Flights,
        ai: &mut Ai,
        seconds: f32,
        opens: bool,
        marker: Option<Vec3>,
    ) -> Vec<GlobalFormId> {
        let nav = sky_ai::NavWorld::new();
        let ready = |_: Vec3| true;
        let mut animators = HashMap::new();
        let time = sky_ai::GameTime::from_days_since_start(0.0);
        let patrols = Patrols {
            landing: &|_| marker.map(|at| (at, 0.0)),
            route: &|_| Route::default(),
            high: &|_| Some(false),
            opens: &|_| opens,
            terrain: &|_, _| None,
        };
        let mut told = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            ai.tick(
                sky_ai::Frame {
                    dt: DT,
                    time,
                    nav: &nav,
                    collision: None,
                    player: Vec3::ZERO,
                    ground_ready: &ready,
                },
                &mut WallHost,
            );
            fl.drive(
                DT,
                ai,
                &HashMap::new(),
                &|_| CombatStyleFlight::default(),
                &patrols,
                &|_| true,
            );
            told.extend(fl.step(DT, ai, &mut animators, None));
        }
        told
    }

    /// A dragon in the air whose package sits on the wall.
    fn wall_dragon() -> (Ai, Flights) {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let sit = package(0x302, sky_ai::ProcedureKind::Sit, -1, 0);
        ai.add(spec(0x50, Vec3::ZERO, vec![sit], true));
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        assert!(fl.fly(&mut ai, id(0x50), circle()));
        for _ in 0..200 {
            fl.step(DT, &mut ai, &mut HashMap::new(), None);
        }
        // Its packages take it over again.
        fl.flights.get_mut(&id(0x50)).unwrap().source = Source::Package;
        (ai, fl)
    }

    #[test]
    fn a_dragon_perches_on_a_wall_that_opens_and_stays_there() {
        let (mut ai, mut fl) = wall_dragon();
        let told = perch_on_a_wall(&mut fl, &mut ai, 150.0, true);
        assert_eq!(told, vec![id(0x900)], "told once");
        assert!(ai.is_flying(id(0x50)), "held on the perch");
        assert!(fl.on_perch(id(0x50)));
        let at = ai.actor(id(0x50)).unwrap().feet();
        assert!((at.z - 800.0).abs() < 10.0, "{at:?}");

        // Saved there and loaded: still on the perch, and told again.
        let kept = fl.memories();
        let mut fl = Flights::default();
        fl.restore(kept);
        ai.set_flying(id(0x50), false);
        fl.added(&mut ai, id(0x50));
        let told = perch_on_a_wall(&mut fl, &mut ai, 2.0, true);
        assert_eq!(told, vec![id(0x900)]);
        assert!((ai.actor(id(0x50)).unwrap().feet().z - 800.0).abs() < 10.0);

        // One that may not fly any more lets go of the perch.
        let style = |_| CombatStyleFlight::default();
        fl.drive(DT, &mut ai, &HashMap::new(), &style, &no_patrols(), &|_| {
            false
        });
        assert!(!fl.on_perch(id(0x50)));
        assert!(fl.step(DT, &mut ai, &mut HashMap::new(), None).is_empty());
    }

    /// "Alduin's Bane": the scene sends him to the word wall after the quest
    /// has set his landing marker, which it never clears.
    #[test]
    fn a_forced_landing_marker_does_not_take_a_dragon_off_its_perch() {
        let marker = Some(Vec3::new(-3000.0, 0.0, 0.0));
        for opens in [false, true] {
            let (mut ai, mut fl) = wall_dragon();
            wall_is_a_perch(&mut ai);
            perch_forced(&mut fl, &mut ai, 150.0, opens, marker);
            assert!(fl.on_perch(id(0x50)), "opens {opens}");
        }
    }

    /// Sent up by its package and down again in one flight, it tells the
    /// perch at each landing.
    #[test]
    fn a_dragon_back_on_a_perch_tells_it_again() {
        let (mut ai, mut fl) = wall_dragon();
        let told = perch_on_a_wall(&mut fl, &mut ai, 150.0, true);
        assert_eq!(told, vec![id(0x900)]);
        fl.fly_as(&mut ai, id(0x50), circle(), Source::Package);
        for _ in 0..600 {
            assert!(fl.step(DT, &mut ai, &mut HashMap::new(), None).is_empty());
        }
        assert!(fl.flier(id(0x50)).unwrap().airborne());
        let told = perch_on_a_wall(&mut fl, &mut ai, 150.0, true);
        assert!(fl.on_perch(id(0x50)));
        assert_eq!(told, vec![id(0x900)], "at its second landing");
    }

    /// Sitting on a marker that is no perch: it lands on the ground
    /// under the place, and is on foot again.
    #[test]
    fn a_dragon_sitting_on_what_is_no_perch_comes_down_to_the_ground() {
        let (mut ai, mut fl) = wall_dragon();
        assert!(perch_on_a_wall(&mut fl, &mut ai, 150.0, false).is_empty());
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x50)));
    }

    /// The perch `0x900` at (3000, 0, 800) as the AI knows it, facing
    /// north (stored rotation 0).
    fn wall_is_a_perch(ai: &mut Ai) {
        let marker = sky_ai::furniture::ModelMarker {
            offset: Vec3::ZERO,
            heading: 0.0,
            animation_type: 1,
            entry_bits: 1,
        };
        let at = Vec3::new(3000.0, 0.0, 800.0);
        let mut f = sky_ai::furniture::Furniture::place(id(0x900), at, [0.0; 3], 1.0, &[marker]);
        f.perch = true;
        ai.furniture.set_cell(id(0x800), vec![f]);
    }

    /// Alduin's perch on the wall past Helgen's ruined house does not
    /// open: from wherever he comes, he gets onto it, facing its way, and
    /// stays.
    #[test]
    fn a_dragon_gets_onto_a_perch_that_does_not_open_from_anywhere() {
        let perch = Vec3::new(3000.0, 0.0, 800.0);
        let north = std::f32::consts::FRAC_PI_2;
        let mut off = Vec::new();
        for k in 0..64 {
            let (mut ai, mut fl) = wall_dragon();
            wall_is_a_perch(&mut ai);
            let f = fl.flights.get_mut(&id(0x50)).unwrap();
            let bearing = (k / 8) as f32 * std::f32::consts::FRAC_PI_4;
            let from = perch.truncate() + glam::Vec2::new(bearing.cos(), bearing.sin()) * 2000.0;
            let mut state = f.flier.state();
            state.yaw = (k % 8) as f32 * std::f32::consts::FRAC_PI_4;
            state.phase = Phase::Flying;
            state.time = 0.0;
            f.flier = Flier::resume(from.extend(2000.0), FlightSpeeds::default(), state);
            perch_on_a_wall(&mut fl, &mut ai, 60.0, false);
            let flier = fl.flier(id(0x50));
            let on_it = flier.is_some_and(|f| {
                f.phase() == Phase::Grounded && f.pos() == perch && (f.yaw() - north).abs() < 0.01
            });
            if !(on_it && fl.on_perch(id(0x50))) {
                off.push((k, flier.map(|f| (f.phase(), f.pos()))));
            }
        }
        assert!(off.is_empty(), "{} off the perch: {off:?}", off.len());
    }

    /// Its foe under the wall, by a style that would have it on foot: it
    /// stays on the perch, a load included.
    #[test]
    fn a_fight_does_not_take_a_dragon_down_from_its_perch() {
        let (mut ai, mut fl) = wall_dragon();
        wall_is_a_perch(&mut ai);
        perch_on_a_wall(&mut fl, &mut ai, 60.0, false);
        assert!(fl.on_perch(id(0x50)));
        let foe = Some(Vec3::new(3000.0, 400.0, 0.0));
        let on_foot = style(0.0, 0.0, 1.0);
        fight(&mut fl, &mut ai, 1.0, foe, on_foot);
        assert!(ai.is_flying(id(0x50)), "still up");
        let kept = fl.memories();
        let mut fl = Flights::default();
        fl.restore(kept);
        ai.set_flying(id(0x50), false);
        fl.added(&mut ai, id(0x50));
        fight(&mut fl, &mut ai, 1.0, foe, on_foot);
        assert!(ai.is_flying(id(0x50)), "still up after a load");
        assert_eq!(fl.flier(id(0x50)).unwrap().pos().z, 800.0);
        // Taken over and landed by hand, the flight ends as any other.
        let at = Vec3::new(2000.0, 0.0, 0.0);
        assert!(fl.fly(&mut ai, id(0x50), Order::Land { at, heading: 0.0 }));
        run(&mut fl, &mut ai, 60.0);
        assert!(fl.is_empty());
    }

    /// A load on the way down to it: he goes on to the perch.
    #[test]
    fn a_saved_landing_on_a_perch_goes_on_to_it() {
        let perch = Vec3::new(3000.0, 0.0, 800.0);
        for seconds in [1.0, 4.0, 8.0, 12.0] {
            let (mut ai, mut fl) = wall_dragon();
            wall_is_a_perch(&mut ai);
            perch_on_a_wall(&mut fl, &mut ai, seconds, false);
            let kept = fl.memories();
            let mut fl = Flights::default();
            fl.restore(kept);
            ai.set_flying(id(0x50), false);
            fl.added(&mut ai, id(0x50));
            perch_on_a_wall(&mut fl, &mut ai, 60.0, false);
            assert!(fl.on_perch(id(0x50)), "saved after {seconds} s");
            assert_eq!(fl.flier(id(0x50)).unwrap().pos(), perch);
        }
    }

    /// A dragon with a patrol package over `route`, run for `seconds`.
    fn patrol(fl: &mut Flights, ai: &mut Ai, route: &Route, high: bool, seconds: f32) -> Vec<Vec3> {
        let nav = sky_ai::NavWorld::new();
        let ready = |_: Vec3| true;
        let mut animators = HashMap::new();
        let time = sky_ai::GameTime::from_days_since_start(0.0);
        let foes = HashMap::new();
        let patrols = Patrols {
            landing: &|_| None,
            route: &|_| route.clone(),
            high: &|_| Some(high),
            opens: &|_| false,
            terrain: &|_, _| None,
        };
        let mut path = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            ai.tick(
                sky_ai::Frame {
                    dt: DT,
                    time,
                    nav: &nav,
                    collision: None,
                    player: Vec3::ZERO,
                    ground_ready: &ready,
                },
                &mut Host,
            );
            fl.drive(
                DT,
                ai,
                &foes,
                &|_| CombatStyleFlight::default(),
                &patrols,
                &|_| true,
            );
            fl.step(DT, ai, &mut animators, None);
            path.extend(fl.flier(id(0x50)).map(Flier::pos));
        }
        path
    }

    fn patrolling_dragon() -> (Ai, Flights) {
        patrolling_dragon_at(Vec3::ZERO)
    }

    fn patrolling_dragon_at(feet: Vec3) -> (Ai, Flights) {
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut p = package(0x300, sky_ai::ProcedureKind::Patrol, -1, 0);
        p.allow.repeat = false;
        ai.add(spec(0x50, feet, vec![p], true));
        let mut fl = Flights::default();
        fl.added(&mut ai, id(0x50));
        (ai, fl)
    }

    const LEGS: [Vec3; 3] = [
        Vec3::new(3000.0, 0.0, 3000.0),
        Vec3::new(3000.0, 9000.0, 2500.0),
        Vec3::new(-6000.0, 9000.0, 2000.0),
    ];

    #[test]
    fn a_patrol_of_markers_in_the_air_is_flown_marker_by_marker() {
        let (mut ai, mut fl) = patrolling_dragon();
        let route = Route {
            points: LEGS.to_vec(),
            looped: false,
        };
        let path = patrol(&mut fl, &mut ai, &route, true, 60.0);
        for leg in LEGS {
            let near = path
                .iter()
                .map(|p| p.distance(leg))
                .fold(f32::MAX, f32::min);
            assert!(near < 3000.0, "{leg}: {near}");
        }
        // At the chain's end it stays with the last marker.
        let f = fl.flier(id(0x50)).unwrap();
        assert!(f.pos().distance(LEGS[2]) < 4000.0, "{}", f.pos());
    }

    #[test]
    fn a_looped_patrol_goes_round_and_a_ground_one_is_walked() {
        let (mut ai, mut fl) = patrolling_dragon();
        let route = Route {
            points: LEGS.to_vec(),
            looped: true,
        };
        let path = patrol(&mut fl, &mut ai, &route, true, 90.0);
        let near = |k: usize| {
            let from = path.iter().position(|p| p.distance(LEGS[2]) < 3000.0);
            let after = &path[from.expect("the last leg")..];
            after
                .iter()
                .map(|p| p.distance(LEGS[k]))
                .fold(f32::MAX, f32::min)
        };
        assert!(near(0) < 3000.0, "{}", near(0));

        let (mut ai, mut fl) = patrolling_dragon();
        patrol(&mut fl, &mut ai, &route, false, 10.0);
        assert!(fl.is_empty());
        assert!(!ai.is_flying(id(0x50)));
        // An empty chain is no flight either.
        patrol(&mut fl, &mut ai, &Route::default(), true, 2.0);
        assert!(fl.is_empty());
    }

    const AIR: Vec3 = Vec3::new(3000.0, 0.0, 3000.0);
    const GROUND: Vec3 = Vec3::new(3000.0, 12000.0, 0.0);

    /// A patrol package over `points`, with the ground at z = 0, run for
    /// `seconds` with a foe or none; how often the package's end was told.
    fn patrol_over(
        fl: &mut Flights,
        ai: &mut Ai,
        points: &[Vec3],
        foe: Option<Vec3>,
        seconds: f32,
    ) -> usize {
        patrol_forced(fl, ai, points, None, foe, seconds)
    }

    /// [`patrol_over`], obliged to land at `marker` if there is one.
    fn patrol_forced(
        fl: &mut Flights,
        ai: &mut Ai,
        points: &[Vec3],
        marker: Option<Vec3>,
        foe: Option<Vec3>,
        seconds: f32,
    ) -> usize {
        let mut ends = 0;
        let nav = sky_ai::NavWorld::new();
        let ready = |_: Vec3| true;
        let mut animators = HashMap::new();
        let time = sky_ai::GameTime::from_days_since_start(0.0);
        let foes: HashMap<GlobalFormId, Vec3> = foe.map(|f| (id(0x50), f)).into_iter().collect();
        let route = Route {
            points: points.to_vec(),
            looped: false,
        };
        let patrols = Patrols {
            landing: &|_| marker.map(|at| (at, 0.0)),
            route: &|_| route.clone(),
            high: &|p| Some(p.z > AIR_MARKER),
            opens: &|_| false,
            terrain: &|_, _| None,
        };
        for _ in 0..(seconds / DT) as usize {
            let (events, _) = ai.tick(
                sky_ai::Frame {
                    dt: DT,
                    time,
                    nav: &nav,
                    collision: None,
                    player: Vec3::ZERO,
                    ground_ready: &ready,
                },
                &mut Host,
            );
            ends += events
                .iter()
                .filter(|e| matches!(e, sky_ai::AiEvent::End { .. }))
                .count();
            let s = style(0.0, 0.0, 0.0);
            fl.drive(DT, ai, &foes, &|_| s, &patrols, &|_| true);
            fl.step(DT, ai, &mut animators, None);
        }
        ends
    }

    fn assert_down_at(fl: &Flights, ai: &Ai, at: Vec3) {
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        assert!(!ai.is_flying(id(0x50)));
        let feet = ai.actor(id(0x50)).unwrap().feet();
        assert!(feet.z.abs() < 5.0, "{feet:?}");
        assert!(feet.truncate().distance(at.truncate()) < 600.0, "{feet:?}");
    }

    #[test]
    fn a_dragon_whose_patrol_is_on_the_ground_comes_down_after_a_fight() {
        let (mut ai, mut fl) = patrolling_dragon();
        let foe = Some(foe());
        patrol_over(&mut fl, &mut ai, &[GROUND], foe, 30.0);
        assert!(fl.flier(id(0x50)).unwrap().airborne());
        patrol_over(&mut fl, &mut ai, &[GROUND], None, 120.0);
        assert!(fl.is_empty(), "{:?}", fl.flier(id(0x50)));
        assert!(!ai.is_flying(id(0x50)));
        assert!(ai.actor(id(0x50)).unwrap().feet().z.abs() < 5.0);
    }

    #[test]
    fn a_patrol_that_ends_on_the_ground_lands_there_and_stays() {
        let (mut ai, mut fl) = patrolling_dragon();
        let points = [AIR, GROUND];
        patrol_over(&mut fl, &mut ai, &points, None, 200.0);
        assert_down_at(&fl, &ai, GROUND);
        patrol_over(&mut fl, &mut ai, &points, None, 60.0);
        assert_down_at(&fl, &ai, GROUND);
        // Saved and loaded: the chain does not start again.
        let (actors, flights) = (ai.memories(), fl.memories());
        let feet = ai.actor(id(0x50)).unwrap().feet();
        let (mut ai, mut fl) = patrolling_dragon_at(feet);
        ai.restore(actors);
        fl.restore(flights);
        fl.added(&mut ai, id(0x50));
        patrol_over(&mut fl, &mut ai, &points, None, 60.0);
        assert_down_at(&fl, &ai, GROUND);
    }

    /// The patrol's last landing is at the forced marker: the chain is over
    /// all the same, and is not flown again.
    #[test]
    fn a_patrol_landed_at_a_forced_marker_stays_down() {
        let (mut ai, mut fl) = patrolling_dragon();
        let points = [AIR, GROUND];
        let marker = GROUND + Vec3::new(2000.0, 2000.0, 0.0);
        patrol_forced(&mut fl, &mut ai, &points, Some(marker), None, 200.0);
        assert_down_at(&fl, &ai, marker);
        patrol_forced(&mut fl, &mut ai, &points, Some(marker), None, 60.0);
        assert_down_at(&fl, &ai, marker);
    }

    /// A dragon flying [`AIR`], [`GROUND`], taken to its last landing.
    fn landing_dragon() -> (Ai, Flights) {
        let (mut ai, mut fl) = patrolling_dragon();
        let mut t = 0.0;
        while !fl
            .flier(id(0x50))
            .is_some_and(|f| f.phase() == Phase::Landing)
        {
            assert_eq!(patrol_over(&mut fl, &mut ai, &[AIR, GROUND], None, 0.5), 0);
            // A scene that waits for it is not told it stands there.
            let doing = ai.actor(id(0x50)).unwrap().activity();
            assert_ne!(doing, Some(sky_ai::Activity::Standing), "after {t} s");
            t += 0.5;
            assert!(t < 200.0, "no landing");
        }
        (ai, fl)
    }

    #[test]
    fn a_patrol_that_ends_in_the_air_is_told_and_circles_there() {
        let (mut ai, mut fl) = patrolling_dragon();
        let points = [LEGS[0], LEGS[1]];
        let circles = |fl: &Flights| {
            let f = fl.flier(id(0x50)).expect("in the air");
            let off = f.pos().truncate().distance(points[1].truncate());
            f.airborne() && off < 3.0 * f.turn_radius()
        };
        assert_eq!(patrol_over(&mut fl, &mut ai, &points, None, 150.0), 1);
        assert!(circles(&fl));
        // A save keeps that it is over: told once, and it circles on.
        let (actors, flights) = (ai.memories(), fl.memories());
        let feet = ai.actor(id(0x50)).unwrap().feet();
        let (mut ai, mut fl) = patrolling_dragon_at(feet);
        ai.restore(actors);
        fl.restore(flights);
        fl.added(&mut ai, id(0x50));
        assert_eq!(patrol_over(&mut fl, &mut ai, &points, None, 60.0), 0);
        assert!(circles(&fl));
        // Nor does a fight have it fly the chain again.
        patrol_over(&mut fl, &mut ai, &points, Some(foe()), 30.0);
        assert_eq!(patrol_over(&mut fl, &mut ai, &points, None, 200.0), 0);
        assert!(circles(&fl));
    }

    /// The player is far from where the chain ends: the terrain's record
    /// says whether that is in the air.
    #[test]
    fn an_end_over_ground_not_loaded_is_told_by_the_terrain() {
        let points = [LEGS[0], LEGS[1]];
        let route = Route {
            points: points.to_vec(),
            looped: false,
        };
        let cases = [(Some(0.0), true), (Some(LEGS[1].z), false), (None, false)];
        for (terrain, over) in cases {
            let (mut ai, mut fl) = patrolling_dragon();
            let patrols = Patrols {
                landing: &|_| None,
                route: &|_| route.clone(),
                high: &|p| (p == points[0]).then_some(true),
                opens: &|_| false,
                terrain: &|_, _| terrain,
            };
            let mut ends = 0;
            let mut animators = HashMap::new();
            for _ in 0..(150.0 / DT) as usize {
                let frame = sky_ai::Frame {
                    dt: DT,
                    time: sky_ai::GameTime::from_days_since_start(0.0),
                    nav: &sky_ai::NavWorld::new(),
                    collision: None,
                    player: Vec3::ZERO,
                    ground_ready: &|_| true,
                };
                let events = ai.tick(frame, &mut Host).0;
                let told = |e: &&sky_ai::AiEvent| matches!(e, sky_ai::AiEvent::End { .. });
                ends += events.iter().filter(told).count();
                let style = |_| CombatStyleFlight::default();
                fl.drive(DT, &mut ai, &HashMap::new(), &style, &patrols, &|_| true);
                fl.step(DT, &mut ai, &mut animators, None);
            }
            assert_eq!(ends, usize::from(over), "{terrain:?}");
        }
    }

    #[test]
    fn a_load_in_the_patrols_last_landing_lands_and_stays() {
        let (ai, fl) = landing_dragon();
        let (actors, flights) = (ai.memories(), fl.memories());
        let feet = ai.actor(id(0x50)).unwrap().feet();
        let (mut ai, mut fl) = patrolling_dragon_at(feet);
        ai.restore(actors);
        fl.restore(flights);
        fl.added(&mut ai, id(0x50));
        let ends = patrol_over(&mut fl, &mut ai, &[AIR, GROUND], None, 150.0);
        assert_down_at(&fl, &ai, GROUND);
        assert_eq!(ends, 1, "the end is told once down");
    }

    #[test]
    fn a_fight_in_the_patrols_last_landing_does_not_end_it() {
        let (mut ai, mut fl) = landing_dragon();
        let points = [AIR, GROUND];
        patrol_over(&mut fl, &mut ai, &points, Some(foe()), 30.0);
        assert_eq!(patrol_over(&mut fl, &mut ai, &points, None, 200.0), 1);
        assert_down_at(&fl, &ai, GROUND);
    }

    // ---- crashes and saves ----

    #[test]
    fn a_flier_that_leaves_in_the_air_gives_the_speed_it_flew_at() {
        let (mut ai, mut fl) = driven();
        assert_eq!(fl.forget(id(0x50)), None, "not flying");
        fl.fly(&mut ai, id(0x50), circle());
        assert_eq!(fl.forget(id(0x50)), None, "still on the ground");
        let (mut ai, mut fl) = driven();
        fl.fly(&mut ai, id(0x50), circle());
        run(&mut fl, &mut ai, 20.0);
        let f = fl.flier(id(0x50)).unwrap();
        let (speed, pos) = (f.speed(), f.pos());
        let v = fl.forget(id(0x50)).expect("it was flying");
        assert!((v.length() - speed).abs() < 1.0, "{v:?} {speed}");
        assert!(pos.z > 500.0);
        assert!(fl.is_empty());
        assert_eq!(fl.fliers().count(), 0);
    }

    fn flying_memories() -> (Vec<sky_ai::FlightMemory>, Vec3) {
        let (mut ai, mut fl) = driven();
        fl.fly(&mut ai, id(0x50), circle());
        run(&mut fl, &mut ai, 20.0);
        let at = ai.actor(id(0x50)).unwrap().feet();
        (fl.memories(), at)
    }

    #[test]
    fn a_saved_flight_goes_on_where_the_actor_is() {
        let (m, at) = flying_memories();
        assert_eq!(m.len(), 1);
        // A new game: the actor is run at the placement the save kept.
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut fl = Flights::default();
        fl.restore(m.clone());
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        assert!(ai.is_flying(id(0x50)));
        let f = fl.flier(id(0x50)).unwrap();
        assert_eq!(f.pos(), at);
        assert_eq!(f.phase(), Phase::Flying);
        assert!((f.speed() - m[0].state.speed).abs() < 1e-3);
        assert_eq!(fl.source(id(0x50)), Some(Source::Manual));
        // It flies on: still up a while later.
        run(&mut fl, &mut ai, 10.0);
        assert!(fl.flier(id(0x50)).unwrap().pos().z > 500.0);
        // And saves the same flight again.
        assert_eq!(fl.memories()[0].order, m[0].order);
    }

    #[test]
    fn a_flight_waits_for_its_actor_and_is_kept_in_the_meantime() {
        let (m, at) = flying_memories();
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut fl = Flights::default();
        fl.restore(m.clone());
        // Not run yet: a save right now keeps it.
        assert_eq!(fl.memories(), m);
        assert!(fl.is_empty());
        // A different actor does not take it.
        ai.add(spec(0x51, at, Vec::new(), true));
        fl.added(&mut ai, id(0x51));
        assert!(fl.is_empty());
        assert_eq!(fl.memories(), m);
        // Its own cell unloads and loads again: still kept.
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        assert!(fl.is_flying(id(0x50)));
        fl.park(id(0x50));
        ai.remove(id(0x50));
        assert!(fl.is_empty());
        assert_eq!(fl.memories(), m);
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        assert!(fl.is_flying(id(0x50)));
        // One that died while waiting takes none up.
        fl.forget(id(0x50));
        assert!(fl.memories().is_empty());
        // Nor does one pruned as dead while it waits.
        fl.restore(m.clone());
        assert_eq!(fl.waiting(), 1);
        fl.prune(|r| r == id(0x51));
        assert_eq!(fl.waiting(), 1);
        fl.prune(|r| r == id(0x50));
        assert_eq!(fl.waiting(), 0);
        assert!(fl.memories().is_empty());
    }

    #[test]
    fn a_saved_flight_of_an_actor_that_cannot_fly_or_stands_is_not_taken_up() {
        let (mut m, at) = flying_memories();
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut fl = Flights::default();
        // The goat has no wings.
        m[0].reference = id(0x51);
        fl.restore(m.clone());
        ai.add(spec(0x51, at, Vec::new(), false));
        fl.added(&mut ai, id(0x51));
        assert!(fl.is_empty() && !ai.is_flying(id(0x51)));
        // One saved standing with nothing to fly to has no flight.
        m[0].reference = id(0x50);
        m[0].state.phase = Phase::Grounded;
        m[0].order = Order::Stay;
        let mut fl = Flights::default();
        fl.restore(m);
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        assert!(fl.is_empty() && !ai.is_flying(id(0x50)));
    }

    #[test]
    fn a_restored_landing_is_flown_again_and_a_load_drops_what_was_kept() {
        let (mut m, at) = flying_memories();
        m[0].state.phase = Phase::Landing;
        m[0].order = Order::Land {
            at: Vec3::new(at.x, at.y + 3000.0, 0.0),
            heading: 1.0,
        };
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut fl = Flights::default();
        fl.restore(m);
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        assert_eq!(fl.flier(id(0x50)).unwrap().phase(), Phase::Flying);
        run(&mut fl, &mut ai, 120.0);
        assert!(fl.is_empty(), "it came down");
        // Loading another save drops what was kept for actors not run.
        let (m, _) = flying_memories();
        fl.restore(m);
        fl.clear(&mut ai);
        assert!(fl.memories().is_empty());
    }

    #[test]
    fn hostile_saved_numbers_do_not_break_a_flier() {
        let (mut m, at) = flying_memories();
        m[0].state.speed = f32::NAN;
        m[0].state.pitch = 99.0;
        m[0].state.yaw = f32::INFINITY;
        m[0].state.time = -5.0;
        let mut ai = Ai::new(sky_ai::AiConfig::default());
        let mut fl = Flights::default();
        fl.restore(m);
        ai.add(spec(0x50, at, Vec::new(), true));
        fl.added(&mut ai, id(0x50));
        run(&mut fl, &mut ai, 5.0);
        let f = fl.flier(id(0x50)).unwrap();
        assert!(f.pos().is_finite() && f.yaw().is_finite(), "{f:?}");
    }
}
