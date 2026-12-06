//! Package procedures as state machines.
//!
//! Each tick a [`Procedure`] looks at where the actor is, the package's
//! location centre and target, and how the last move went, and gives an
//! [`Order`]: stand, or go somewhere at some gait. The actor's
//! [`crate::locomotion::Mover`] carries a move out.
//!
//! - Sandbox (and Eat, stubbed): go within the radius of the centre if
//!   outside it, then alternate idling ([`SANDBOX_IDLE`] seconds) and
//!   walking to a random navmesh point within the radius. Furniture,
//!   idle markers and eating are not used yet.
//! - Travel: go to the centre (within its radius, at least
//!   [`MIN_TOLERANCE`]), then stand.
//! - Sleep: walk to the centre (the bed), then sleep (stand: beds are not
//!   used yet).
//! - Sit, Wait and procedures not done yet: go to the centre when farther
//!   than its radius, then stand.
//! - Follow: go toward the target when farther than [`FOLLOW_FAR`],
//!   running beyond [`FOLLOW_RUN`], and stop within [`FOLLOW_NEAR`].
//!
//! Unverified (the CK wiki names the procedures and their inputs, not
//! their timings): the idle times, the minimum radius
//! ([`MIN_RADIUS`]), the follow distances and what a failed move does
//! (sandbox idles briefly and picks another point; the others stand).

use glam::Vec3;
use sky_physics::Gait;

use crate::navmesh::NavWorld;
use crate::package::ProcedureKind;
use crate::rng::Rng;

/// Seconds a sandboxing actor idles between walks.
pub const SANDBOX_IDLE: (f32, f32) = (4.0, 14.0);
/// Smallest sandbox/wait radius (game units).
pub const MIN_RADIUS: f32 = 128.0;
/// Smallest arrival tolerance (game units).
pub const MIN_TOLERANCE: f32 = 48.0;
/// Follow: start moving beyond this distance from the target.
pub const FOLLOW_FAR: f32 = 384.0;
/// Follow: run beyond this distance.
pub const FOLLOW_RUN: f32 = 768.0;
/// Follow: stop within this distance.
pub const FOLLOW_NEAR: f32 = 192.0;

/// How the last move went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoveStatus {
    /// No move under way.
    #[default]
    Idle,
    Moving,
    Arrived,
    Failed,
}

/// What a procedure wants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    Stand,
    Go {
        goal: Vec3,
        gait: Gait,
        tolerance: f32,
    },
}

/// What the actor is doing, for reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Starting,
    Going,
    Idling,
    Sleeping,
    Standing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Start,
    Going {
        goal: Vec3,
        gait: Gait,
        tolerance: f32,
        then: Then,
    },
    Idle {
        left: f32,
    },
    Sleeping,
    Standing,
}

/// What follows a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Idle,
    Sleep,
    Stand,
}

/// One tick's view of the world.
pub struct ProcInput<'a> {
    pub at: Vec3,
    pub centre: Option<Vec3>,
    pub radius: f32,
    pub target: Option<Vec3>,
    /// The package's travelling gait.
    pub gait: Gait,
    pub status: MoveStatus,
    pub nav: &'a NavWorld,
    pub rng: &'a mut Rng,
    pub dt: f32,
}

/// A running procedure. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct Procedure {
    pub kind: ProcedureKind,
    phase: Phase,
}

impl Procedure {
    pub fn new(kind: ProcedureKind) -> Procedure {
        Procedure {
            kind,
            phase: Phase::Start,
        }
    }

    pub fn activity(&self) -> Activity {
        match self.phase {
            Phase::Start => Activity::Starting,
            Phase::Going { .. } => Activity::Going,
            Phase::Idle { .. } => Activity::Idling,
            Phase::Sleeping => Activity::Sleeping,
            Phase::Standing => Activity::Standing,
        }
    }

    fn go(&mut self, goal: Vec3, gait: Gait, tolerance: f32, then: Then) -> Order {
        self.phase = Phase::Going {
            goal,
            gait,
            tolerance,
            then,
        };
        Order::Go {
            goal,
            gait,
            tolerance,
        }
    }

    fn idle(&mut self, rng: &mut Rng, range: (f32, f32)) -> Order {
        self.phase = Phase::Idle {
            left: rng.range(range.0, range.1),
        };
        Order::Stand
    }

    /// The order for this tick.
    pub fn update(&mut self, i: &mut ProcInput<'_>) -> Order {
        match self.kind {
            ProcedureKind::Sandbox | ProcedureKind::Eat => self.sandbox(i),
            ProcedureKind::Follow => self.follow(i),
            ProcedureKind::Travel => self.reach(i, Then::Stand, true),
            ProcedureKind::Sleep => self.reach(i, Then::Sleep, true),
            _ => self.reach(i, Then::Stand, false),
        }
    }

    /// Going on: the order to keep moving, or what comes after the move.
    fn going(&mut self, i: &mut ProcInput<'_>) -> Option<Order> {
        let Phase::Going {
            goal,
            gait,
            tolerance,
            then,
        } = self.phase
        else {
            return None;
        };
        match i.status {
            MoveStatus::Arrived | MoveStatus::Failed => {
                let failed = i.status == MoveStatus::Failed;
                Some(match then {
                    Then::Idle if failed => self.idle(i.rng, (1.0, 3.0)),
                    Then::Idle => self.idle(i.rng, SANDBOX_IDLE),
                    Then::Sleep if !failed => {
                        self.phase = Phase::Sleeping;
                        Order::Stand
                    }
                    _ => {
                        self.phase = Phase::Standing;
                        Order::Stand
                    }
                })
            }
            _ => Some(Order::Go {
                goal,
                gait,
                tolerance,
            }),
        }
    }

    fn sandbox(&mut self, i: &mut ProcInput<'_>) -> Order {
        if let Some(o) = self.going(i) {
            return o;
        }
        let centre = i.centre.unwrap_or(i.at);
        let radius = i.radius.max(MIN_RADIUS);
        match self.phase {
            Phase::Start => {
                if i.at.truncate().distance(centre.truncate()) > radius {
                    let goal = i
                        .nav
                        .random_point(centre, radius * 0.5, i.rng)
                        .unwrap_or(centre);
                    self.go(goal, Gait::Walk, MIN_TOLERANCE, Then::Idle)
                } else {
                    self.idle(i.rng, SANDBOX_IDLE)
                }
            }
            Phase::Idle { left } if left > i.dt => {
                self.phase = Phase::Idle { left: left - i.dt };
                Order::Stand
            }
            _ => match i.nav.random_point(centre, radius, i.rng) {
                Some(goal) => self.go(goal, Gait::Walk, 16.0, Then::Idle),
                None => self.idle(i.rng, SANDBOX_IDLE),
            },
        }
    }

    /// Go to the centre (when `always`, or when outside the radius), then
    /// `then`.
    fn reach(&mut self, i: &mut ProcInput<'_>, then: Then, always: bool) -> Order {
        if let Some(o) = self.going(i) {
            return o;
        }
        match self.phase {
            Phase::Start => {
                let Some(centre) = i.centre else {
                    self.phase = Phase::Standing;
                    return Order::Stand;
                };
                let tolerance = i.radius.clamp(MIN_TOLERANCE, 256.0);
                let far = i.at.truncate().distance(centre.truncate()) > tolerance;
                if always || far {
                    let gait = if then == Then::Sleep {
                        Gait::Walk
                    } else {
                        i.gait
                    };
                    self.go(centre, gait, tolerance, then)
                } else {
                    self.phase = if then == Then::Sleep {
                        Phase::Sleeping
                    } else {
                        Phase::Standing
                    };
                    Order::Stand
                }
            }
            _ => Order::Stand,
        }
    }

    fn follow(&mut self, i: &mut ProcInput<'_>) -> Order {
        let Some(target) = i.target else {
            self.phase = Phase::Standing;
            return Order::Stand;
        };
        let d = i.at.truncate().distance(target.truncate());
        let moving = matches!(self.phase, Phase::Going { .. });
        if (moving && d > FOLLOW_NEAR) || d > FOLLOW_FAR {
            if i.status == MoveStatus::Failed {
                self.phase = Phase::Standing;
                return Order::Stand;
            }
            let gait = if d > FOLLOW_RUN {
                Gait::Run
            } else {
                Gait::Walk
            };
            self.go(target, gait, FOLLOW_NEAR, Then::Stand)
        } else {
            self.phase = Phase::Standing;
            Order::Stand
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmesh::{Edge, NavMeshData, NavTri};
    use sky_loadorder::GlobalFormId;
    use std::sync::Arc;

    /// A 2000 × 2000 floor of two triangles around the origin.
    fn floor() -> NavWorld {
        let mut w = NavWorld::new();
        w.add(Arc::new(NavMeshData {
            id: GlobalFormId::new(0, 1),
            vertices: vec![
                Vec3::new(-1000.0, -1000.0, 0.0),
                Vec3::new(1000.0, -1000.0, 0.0),
                Vec3::new(1000.0, 1000.0, 0.0),
                Vec3::new(-1000.0, 1000.0, 0.0),
            ],
            triangles: vec![
                NavTri {
                    vertices: [0, 1, 2],
                    edges: [Edge::None, Edge::None, Edge::Local(1)],
                    flags: 0,
                },
                NavTri {
                    vertices: [0, 2, 3],
                    edges: [Edge::Local(0), Edge::None, Edge::None],
                    flags: 0,
                },
            ],
        }));
        w
    }

    struct Sim {
        nav: NavWorld,
        rng: Rng,
        at: Vec3,
        status: MoveStatus,
        goal: Option<(Vec3, f32)>,
    }

    impl Sim {
        fn new(at: Vec3) -> Sim {
            Sim {
                nav: floor(),
                rng: Rng::new(3),
                at,
                status: MoveStatus::Idle,
                goal: None,
            }
        }

        /// One tick: the procedure's order is carried out by teleporting
        /// 10 units toward the goal (a stand-in mover).
        fn tick(
            &mut self,
            p: &mut Procedure,
            centre: Option<Vec3>,
            radius: f32,
            target: Option<Vec3>,
        ) -> Order {
            let mut i = ProcInput {
                at: self.at,
                centre,
                radius,
                target,
                gait: Gait::Run,
                status: self.status,
                nav: &self.nav,
                rng: &mut self.rng,
                dt: 0.1,
            };
            let o = p.update(&mut i);
            match o {
                Order::Stand => {
                    self.status = MoveStatus::Idle;
                    self.goal = None;
                }
                Order::Go {
                    goal, tolerance, ..
                } => {
                    self.goal = Some((goal, tolerance));
                    let to = goal - self.at;
                    if to.truncate().length() <= tolerance {
                        self.status = MoveStatus::Arrived;
                    } else {
                        self.at += to.normalize_or_zero() * to.length().min(10.0);
                        self.status = MoveStatus::Moving;
                    }
                }
            }
            o
        }
    }

    #[test]
    fn sandbox_goes_into_its_area_then_wanders_and_idles_inside_it() {
        let centre = Vec3::new(500.0, 500.0, 0.0);
        let mut sim = Sim::new(Vec3::new(-800.0, -800.0, 0.0));
        let mut p = Procedure::new(ProcedureKind::Sandbox);
        let mut walks = 0;
        let mut idle_ticks = 0;
        let mut entered = None;
        for t in 0..20_000 {
            let o = sim.tick(&mut p, Some(centre), 300.0, None);
            if sim.at.distance(centre) <= 300.0 + 1.0 && entered.is_none() {
                entered = Some(t);
            }
            if entered.is_some() {
                assert!(
                    sim.at.distance(centre) <= 300.0 + 10.0,
                    "left the area at tick {t}"
                );
            }
            match o {
                Order::Stand => idle_ticks += 1,
                Order::Go { gait, .. } => {
                    assert_eq!(gait, Gait::Walk, "sandboxing walks");
                    if p.activity() == Activity::Going && sim.status == MoveStatus::Moving {
                        walks += 1;
                    }
                }
            }
        }
        assert!(entered.is_some(), "reached the area");
        assert!(
            walks > 100 && idle_ticks > 1000,
            "walks {walks} idles {idle_ticks}"
        );
    }

    #[test]
    fn travel_goes_then_stands_and_sleep_sleeps() {
        let bed = Vec3::new(600.0, 0.0, 0.0);
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Travel);
        let o = sim.tick(&mut p, Some(bed), 64.0, None);
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Run,
                    ..
                }
            ),
            "travel uses the package gait"
        );
        for _ in 0..200 {
            sim.tick(&mut p, Some(bed), 64.0, None);
        }
        assert_eq!(p.activity(), Activity::Standing);
        assert!(sim.at.distance(bed) <= 64.0);

        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Sleep);
        let o = sim.tick(&mut p, Some(bed), 0.0, None);
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Walk,
                    ..
                }
            ),
            "to bed at a walk"
        );
        for _ in 0..200 {
            sim.tick(&mut p, Some(bed), 0.0, None);
        }
        assert_eq!(p.activity(), Activity::Sleeping);
    }

    #[test]
    fn wait_stands_where_it_is_inside_its_radius() {
        let mut sim = Sim::new(Vec3::new(10.0, 0.0, 0.0));
        let mut p = Procedure::new(ProcedureKind::Wait);
        assert_eq!(
            sim.tick(&mut p, Some(Vec3::ZERO), 100.0, None),
            Order::Stand
        );
        assert_eq!(p.activity(), Activity::Standing);
        let mut p = Procedure::new(ProcedureKind::Other("Flee".into()));
        assert_eq!(sim.tick(&mut p, None, 0.0, None), Order::Stand);
    }

    #[test]
    fn a_failed_move_makes_travel_stand_and_sandbox_retry() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Travel);
        sim.tick(&mut p, Some(Vec3::new(900.0, 0.0, 0.0)), 0.0, None);
        sim.status = MoveStatus::Failed;
        assert_eq!(
            sim.tick(&mut p, Some(Vec3::new(900.0, 0.0, 0.0)), 0.0, None),
            Order::Stand
        );
        assert_eq!(p.activity(), Activity::Standing);

        let mut p = Procedure::new(ProcedureKind::Sandbox);
        // Outside the area: goes.
        sim.tick(&mut p, Some(Vec3::new(900.0, 900.0, 0.0)), 50.0, None);
        sim.status = MoveStatus::Failed;
        sim.tick(&mut p, Some(Vec3::new(900.0, 900.0, 0.0)), 50.0, None);
        assert_eq!(p.activity(), Activity::Idling);
    }

    #[test]
    fn follow_keeps_near_the_target() {
        let mut sim = Sim::new(Vec3::ZERO);
        let mut p = Procedure::new(ProcedureKind::Follow);
        let mut target = Vec3::new(900.0, 0.0, 0.0);
        let o = sim.tick(&mut p, None, 0.0, Some(target));
        assert!(
            matches!(
                o,
                Order::Go {
                    gait: Gait::Run,
                    ..
                }
            ),
            "runs when far"
        );
        for _ in 0..300 {
            sim.tick(&mut p, None, 0.0, Some(target));
        }
        assert!(sim.at.distance(target) <= FOLLOW_NEAR + 1.0);
        assert_eq!(p.activity(), Activity::Standing);
        // The target steps a little: no move. Then far: follows at a walk.
        target.x += 100.0;
        assert_eq!(sim.tick(&mut p, None, 0.0, Some(target)), Order::Stand);
        target.x += 400.0;
        assert!(matches!(
            sim.tick(&mut p, None, 0.0, Some(target)),
            Order::Go {
                gait: Gait::Walk,
                ..
            }
        ));
    }
}
