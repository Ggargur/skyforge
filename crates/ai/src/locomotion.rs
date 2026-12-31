//! Moving an actor along a path, and the clip blend that animates it.
//!
//! [`Mover`] follows a [`crate::navmesh::Path`]: it heads for the next
//! corner, passes it when within [`CORNER_RADIUS`] in plan and
//! [`CORNER_HEIGHT`] in height, and reports arrival
//! within the goal tolerance; the facing turns toward the heading at
//! the turn rate of the actor's movement type. At the end of a path that
//! stops short of the goal it stands (a zero direction) until the stuck
//! rule gives up. An actor that makes less than [`STUCK_PROGRESS`] units of
//! progress over [`STUCK_TIME`] seconds is stuck: the mover asks for a new
//! path, and fails after [`MAX_REPATHS`] tries.
//!
//! [`GaitBlend`] turns the actor's horizontal speed into weights of the
//! idle, walk and run clips (`mt_idle`, `mt_walkforward`,
//! `mt_runforward`) and their clip times: below the walk speed the walk
//! fades in over the idle and plays at `speed / walk speed`; between
//! walk and run speeds walk and run cross-fade, each playing at
//! `speed / its own speed`. The speed is smoothed over [`BLEND_TIME`].
//!
//! Unverified (the original drives this from its behavior graphs, #69):
//! which of the type's turn rates applies when, the corner radius and height, stuck rule, the blend shape and time,
//! and taking the movement type's speeds as the speeds the clips were
//! authored for.

use glam::{Vec2, Vec3};
use sky_physics::{Gait, Movement};

use crate::navmesh::Path;

/// A path corner counts as reached within this distance (game units).
pub const CORNER_RADIUS: f32 = 24.0;
/// ... and within this height of the feet: a corner on the floor above
/// or below (a stair top over the actor's head) is not reached.
pub const CORNER_HEIGHT: f32 = 64.0;
/// Seconds over which progress is measured for the stuck rule.
pub const STUCK_TIME: f32 = 2.0;
/// Units of progress toward the next corner expected over [`STUCK_TIME`].
pub const STUCK_PROGRESS: f32 = 24.0;
/// New paths asked for before a move fails.
pub const MAX_REPATHS: u32 = 3;
/// Seconds a walker stalled twice steps back and aside before it goes on:
/// wedged on what the navmesh does not know of, every new path starts into
/// it again. TODO(unverified): no public source says how the original
/// frees one.
pub const SIDESTEP_TIME: f32 = 0.7;
/// Seconds the clip blend takes to follow a speed change.
pub const BLEND_TIME: f32 = 0.25;

/// Whether feet at `at` are within `tolerance` of `goal`: that far in
/// plan view, on its floor.
pub fn within(at: Vec3, goal: Vec3, tolerance: f32) -> bool {
    goal.truncate().distance(at.truncate()) <= tolerance && (goal.z - at.z).abs() < 128.0
}

/// What the mover wants this step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Steer {
    /// Head along `direction` (unit, plan view) at `gait`.
    Go { direction: Vec2, gait: Gait },
    /// Arrived (or nothing to do): stand.
    Stop,
    /// Needs a (new) path to its goal.
    Repath,
    /// Gave up.
    Failed,
}

/// Follows one path to a goal. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct Mover {
    pub goal: Vec3,
    pub gait: Gait,
    pub tolerance: f32,
    straight: bool,
    path: Option<Path>,
    next: usize,
    /// Distance to the next corner at the start of the stuck window.
    window_start: f32,
    window: f32,
    repaths: u32,
    /// The stuck rule fired in the last window and no window of progress
    /// has passed since.
    stuck: bool,
    /// Seconds left of a step back and aside.
    aside: f32,
    arrived: bool,
}

impl Mover {
    pub fn new(goal: Vec3, gait: Gait, tolerance: f32) -> Mover {
        Mover {
            goal,
            gait,
            tolerance,
            straight: false,
            path: None,
            next: 0,
            window_start: f32::MAX,
            window: 0.0,
            repaths: 0,
            stuck: false,
            aside: 0.0,
            arrived: false,
        }
    }

    pub fn arrived(&self) -> bool {
        self.arrived
    }

    /// Whether the new path after a stall did not help either.
    pub fn stuck_twice(&self) -> bool {
        self.stuck && self.repaths >= 2
    }

    /// Whether the actor is stalled: the stuck rule fired and no
    /// [`STUCK_TIME`] window of progress has passed since (it may then
    /// squeeze past other actors).
    pub fn was_stuck(&self) -> bool {
        self.stuck
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_ref()
    }

    /// The corner of the path the actor heads for.
    pub fn next_corner(&self) -> Option<Vec3> {
        self.path.as_ref()?.points.get(self.next).copied()
    }

    /// Where the walker is to jump down to, when the corner it heads for is
    /// the foot of a ledge ([`Path::landings`]).
    pub fn landing(&self) -> Option<Vec3> {
        let path = self.path.as_ref()?;
        path.landings
            .contains(&self.next)
            .then(|| self.next_corner())?
    }

    /// Whether feet at `at` are within the tolerance of the goal.
    pub fn reached(&self, at: Vec3) -> bool {
        // A static path's marker may hang above the ground, with no
        // navmesh to say where the floor is: there the plan view alone
        // counts.
        if self.straight {
            return self.goal.truncate().distance(at.truncate()) <= self.tolerance;
        }
        within(at, self.goal, self.tolerance)
    }

    /// Whether the walker is stepping back and aside: it keeps its heading.
    pub(crate) fn stepping_aside(&self) -> bool {
        self.aside > 0.0
    }

    /// Hands the mover a path (from a search for [`Steer::Repath`]).
    pub fn set_path(&mut self, path: Path) {
        self.path = Some(path);
        self.next = 0;
        self.window = 0.0;
        self.window_start = f32::MAX;
    }

    /// Takes the line to the goal as its path (a static path). Blocked
    /// on it there is nothing else to try, so the walk never fails: it
    /// goes on when the way is free.
    /// TODO(unverified): what the original does with one that is blocked.
    pub fn go_straight(&mut self) {
        self.straight = true;
        self.repaths = 0;
        self.set_path(Path {
            points: vec![self.goal],
            triangles: 0,
            expanded: 0,
            landings: Vec::new(),
            short: false,
        });
    }

    /// How far off, in plan view, the corner [`Mover::steer`] heads for
    /// is from `at`.
    pub fn ahead(&self, at: Vec3) -> f32 {
        // Not slowed to stop over a ledge's foot.
        if self.landing().is_some() {
            return f32::INFINITY;
        }
        let corner = self.path.as_ref().and_then(|p| p.points.get(self.next));
        corner.map_or(f32::INFINITY, |c| c.truncate().distance(at.truncate()))
    }

    /// The way left from `at`, in plan view, over the corners of the path
    /// still ahead; None without a path.
    pub(crate) fn left(&self, at: Vec3) -> Option<f32> {
        let corners = self.path.as_ref()?.points.get(self.next..)?;
        let mut from = at.truncate();
        let legs = corners.iter().map(|c| {
            let leg = c.truncate().distance(from);
            from = c.truncate();
            leg
        });
        (!corners.is_empty()).then(|| legs.sum())
    }

    /// Goes on along the same path at `gait`, arriving within
    /// `tolerance`; false for one that cannot (a static path). Asked for
    /// the gait it has, nothing changes: a new `tolerance` is not taken.
    pub(crate) fn change(&mut self, gait: Gait, tolerance: f32) -> bool {
        if self.gait == gait {
            return true;
        }
        if self.straight {
            return false;
        }
        self.gait = gait;
        self.tolerance = tolerance;
        self.arrived = false;
        true
    }

    /// The body spent `dt` seconds turning on the spot, or lost them to
    /// what slows it: not time it could have made way in, so the stuck
    /// rule does not count it (a mammoth takes four seconds to turn about).
    pub fn turning(&mut self, dt: f32) {
        self.window = (self.window - dt).max(0.0);
    }

    /// No path could be found: counts as a failed try.
    pub fn path_failed(&mut self) {
        self.repaths += 1;
    }

    /// No path can be found (asking again would give the same answer):
    /// the walk fails.
    pub fn give_up(&mut self) {
        self.path = None;
        self.repaths = MAX_REPATHS + 1;
    }

    /// The next step for an actor with its feet at `at`, `dt` seconds on.
    pub fn steer(&mut self, at: Vec3, dt: f32) -> Steer {
        let flat = |v: Vec3| v.truncate();
        if self.reached(at) {
            self.arrived = true;
            return Steer::Stop;
        }
        if self.repaths > MAX_REPATHS {
            return Steer::Failed;
        }
        let Some(path) = &self.path else {
            return Steer::Repath;
        };
        // Back and to one side of the way on, the other side the next time.
        if self.aside > 0.0 {
            self.aside -= dt;
            self.window_start = f32::MAX;
            // Not from the end of its path, where it only stands.
            let on = self.next_corner().map(|c| flat(c - at));
            let on = on.filter(|on| on.length() > CORNER_RADIUS);
            if let Some(on) = on.and_then(Vec2::try_normalize) {
                let side = if self.repaths.is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                return Steer::Go {
                    direction: (on.perp() * side - on).normalize(),
                    gait: self.gait,
                };
            }
        }
        // Pass the corners already reached.
        while let Some(c) = path.points.get(self.next) {
            let last = self.next + 1 == path.points.len();
            if !last
                && flat(*c - at).length() <= CORNER_RADIUS
                && (c.z - at.z).abs() < CORNER_HEIGHT
            {
                self.next += 1;
                self.window_start = f32::MAX;
            } else {
                break;
            }
        }
        let Some(&corner) = path.points.get(self.next) else {
            // Path used up without arriving: ask again. One that was short
            // of the goal did all it could.
            if !path.short {
                self.repaths += 1;
            }
            self.path = None;
            return Steer::Repath;
        };
        let to = flat(corner - at);
        let d = to.length();
        // At the end of a path that stops short of the goal (one off the
        // navmesh) there is nowhere to head: heading for the point under
        // its feet, the actor would step over it and back. An end within
        // the tolerance of the goal is walked to: there it arrives.
        let ended = self.next + 1 == path.points.len()
            && d <= CORNER_RADIUS.min(self.tolerance)
            && (corner.z - at.z).abs() < CORNER_HEIGHT
            && !self.reached(flat(corner).extend(at.z));
        if ended && path.short {
            self.path = None;
            self.window_start = f32::MAX;
            return Steer::Repath;
        }
        // Stuck rule.
        self.window += dt;
        if self.window_start == f32::MAX {
            self.window_start = d;
            self.window = 0.0;
        } else if self.window >= STUCK_TIME {
            let progress = self.window_start - d;
            self.window = 0.0;
            self.window_start = d;
            // A window of progress ends a stall.
            self.stuck = progress < STUCK_PROGRESS;
            if progress < STUCK_PROGRESS {
                self.path = None;
                self.repaths += 1;
                if self.repaths >= 2 {
                    self.aside = SIDESTEP_TIME;
                }
                return if self.repaths > MAX_REPATHS {
                    Steer::Failed
                } else {
                    Steer::Repath
                };
            }
        }
        // Over the foot of a ledge and not down there yet, it has not
        // arrived: it goes on over the edge, and then falls. A foot right
        // under the top is jumped to the way the path goes on.
        let over = self.landing().filter(|_| d <= CORNER_RADIUS);
        let direction = if let Some(foot) = over {
            let top = path.points.get(self.next.wrapping_sub(1)).unwrap_or(&foot);
            let on = path.points.get(self.next + 1).unwrap_or(&foot);
            let way = flat(foot - *top).try_normalize();
            let way = way.or_else(|| flat(*on - *top).try_normalize());
            let up = at.z > top.z - CORNER_RADIUS;
            Some(way.filter(|_| up).unwrap_or(Vec2::ZERO))
        } else if ended {
            Some(Vec2::ZERO)
        } else {
            to.try_normalize()
        };
        match direction {
            Some(direction) => Steer::Go {
                direction,
                gait: self.gait,
            },
            None => Steer::Stop,
        }
    }
}

/// Turns `yaw` (radians, counter-clockwise from +x) toward `want` by at
/// most `rate` (radians a second) × `dt`.
pub fn turn_toward(yaw: f32, want: f32, rate: f32, dt: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let diff = (want - yaw + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    let step = rate.max(0.0) * dt.max(0.0);
    (yaw + diff.clamp(-step, step)).rem_euclid(tau)
}

/// The clips to blend for one actor this frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClipBlend {
    /// Idle clip time (seconds, unwrapped: the renderer wraps it by the
    /// clip's length).
    pub idle_time: f64,
    /// Walk clip time (seconds, unwrapped).
    pub walk_time: f64,
    /// Run clip time (seconds, unwrapped).
    pub run_time: f64,
    /// Weights of idle, walk and run; they sum to 1.
    pub weights: [f32; 3],
}

/// Speed-driven clip blend of one actor. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct GaitBlend {
    walk_speed: f32,
    run_speed: f32,
    speed: f32,
    /// The speed the actor is asked to move at, smoothed like `speed`
    /// ([`GaitBlend::command`]).
    command: f32,
    blend: ClipBlend,
}

impl GaitBlend {
    /// A blend for an actor of `movement`, starting its idle at
    /// `idle_offset` seconds.
    pub fn new(movement: &Movement, idle_offset: f64) -> GaitBlend {
        GaitBlend {
            walk_speed: movement.walk.forward.max(1.0),
            run_speed: movement.run.forward.max(movement.walk.forward + 1.0),
            speed: 0.0,
            command: 0.0,
            blend: ClipBlend {
                idle_time: idle_offset,
                weights: [1.0, 0.0, 0.0],
                ..ClipBlend::default()
            },
        }
    }

    /// The smoothed speed.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// The smoothed speed the actor is asked to move at: what its
    /// gait calls for, less what the world stops. Unlike
    /// [`GaitBlend::speed`] it does not follow the animation's own pace,
    /// so the behavior graph's speed variables (which pick the clips)
    /// cannot feed back on themselves.
    pub fn command(&self) -> f32 {
        self.command
    }

    pub fn blend(&self) -> ClipBlend {
        self.blend
    }

    /// Advances `dt` seconds at horizontal speed `speed` (units/s).
    pub fn update(&mut self, speed: f32, dt: f32) -> ClipBlend {
        self.update_driven(speed, speed, dt)
    }

    /// [`GaitBlend::update`] for an actor moved at `speed` that was asked
    /// to move at `command`.
    pub fn update_driven(&mut self, speed: f32, command: f32, dt: f32) -> ClipBlend {
        let dt = dt.max(0.0);
        let k = if BLEND_TIME > 0.0 {
            (dt / BLEND_TIME).min(1.0)
        } else {
            1.0
        };
        self.speed += (speed.max(0.0) - self.speed) * k;
        self.command += (command.max(0.0) - self.command) * k;
        let s = self.speed;
        let (w, r) = (self.walk_speed, self.run_speed);
        let weights = if s <= w {
            let a = s / w;
            [1.0 - a, a, 0.0]
        } else {
            let t = ((s - w) / (r - w)).min(1.0);
            [0.0, 1.0 - t, t]
        };
        let b = &mut self.blend;
        b.idle_time += f64::from(dt);
        // Below walking speed the walk slows down with the speed.
        b.walk_time += f64::from(dt * s / w);
        b.run_time += f64::from(dt * s / r);
        b.weights = weights;
        *b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A search that cannot succeed (no navmesh under the start or the
    /// goal, nothing reaches it) is not run again: the walk fails.
    #[test]
    fn a_hopeless_search_fails_the_walk_at_once() {
        let mut m = Mover::new(Vec3::new(900.0, 0.0, 0.0), Gait::Walk, 24.0);
        assert_eq!(m.steer(Vec3::ZERO, 0.1), Steer::Repath);
        m.give_up();
        assert_eq!(m.steer(Vec3::ZERO, 0.1), Steer::Failed);
    }

    fn path(points: &[[f32; 3]]) -> Path {
        Path {
            landings: Vec::new(),
            points: points.iter().map(|&p| Vec3::from(p)).collect(),
            triangles: 1,
            expanded: 1,
            short: false,
        }
    }

    /// Ways that stop short of a far goal, one after another, are one walk:
    /// their ends are no failures, however many there are.
    #[test]
    fn the_end_of_a_way_short_of_the_goal_asks_for_the_next_one() {
        let mut m = Mover::new(Vec3::new(5000.0, 0.0, 0.0), Gait::Walk, 10.0);
        let mut at = Vec3::ZERO;
        for leg in 1..=2 * MAX_REPATHS {
            let end = leg as f32 * 100.0;
            m.set_path(Path {
                short: true,
                ..path(&[[end, 0.0, 0.0]])
            });
            let (to, steer) = walk(&mut m, at, 100.0, 120);
            assert_eq!(steer, Steer::Repath, "leg {leg}: {to}");
            assert!((to.x - end).abs() < 30.0, "leg {leg}: {to}");
            at = to;
        }
    }

    /// Walks a point actor through the mover at `speed`.
    fn walk(m: &mut Mover, mut at: Vec3, speed: f32, steps: usize) -> (Vec3, Steer) {
        let dt = 1.0 / 60.0;
        let mut last = Steer::Stop;
        for _ in 0..steps {
            last = m.steer(at, dt);
            match last {
                Steer::Go { direction, .. } => at += direction.extend(0.0) * speed * dt,
                _ => break,
            }
        }
        (at, last)
    }

    /// Time spent turning on the spot is no time the actor failed to
    /// make way in: a slow turner's walk goes on.
    #[test]
    fn turning_on_the_spot_is_not_being_stuck() {
        let mut m = Mover::new(Vec3::new(900.0, 0.0, 0.0), Gait::Walk, 24.0);
        m.set_path(path(&[[900.0, 0.0, 0.0]]));
        for _ in 0..600 {
            assert!(matches!(m.steer(Vec3::ZERO, 0.1), Steer::Go { .. }));
            m.turning(0.1);
        }
        assert!(!m.was_stuck());
    }

    /// A walker that makes no way: after its second new path it steps back
    /// and aside, after the third to the other side.
    #[test]
    fn a_walker_stalled_twice_steps_back_and_to_each_side() {
        let goal = Vec3::new(900.0, 0.0, 0.0);
        let mut m = Mover::new(goal, Gait::Walk, 24.0);
        let line = || path(&[[900.0, 0.0, 0.0]]);
        m.set_path(line());
        let (mut ways, mut steps) = (Vec::new(), 0);
        for _ in 0..200 {
            match m.steer(Vec3::ZERO, 0.1) {
                Steer::Repath => m.set_path(line()),
                Steer::Go { direction, .. } if m.stepping_aside() => {
                    assert!(direction.x < -0.5, "back: {direction}");
                    steps += 1;
                    ways.push(direction.y > 0.0);
                }
                Steer::Failed => break,
                _ => {}
            }
        }
        ways.dedup();
        assert_eq!(ways, [true, false]);
        assert!((12..=16).contains(&steps), "{steps}");
    }

    #[test]
    fn follows_corners_and_arrives() {
        let goal = Vec3::new(200.0, 200.0, 0.0);
        let mut m = Mover::new(goal, Gait::Walk, 16.0);
        assert_eq!(m.steer(Vec3::ZERO, 0.016), Steer::Repath);
        m.set_path(path(&[[200.0, 0.0, 0.0], [200.0, 200.0, 0.0]]));
        // First heads along +x.
        match m.steer(Vec3::ZERO, 0.016) {
            Steer::Go { direction, .. } => assert!(direction.x > 0.99),
            s => panic!("{s:?}"),
        }
        let (at, last) = walk(&mut m, Vec3::ZERO, 100.0, 1000);
        assert_eq!(last, Steer::Stop);
        assert!(m.arrived());
        assert!(at.distance(goal) <= 16.0 + 2.0);
    }

    /// Issue #140: a corner on the floor above (the stair top) is not
    /// passed by walking under it; the actor keeps heading for it.
    #[test]
    fn a_corner_above_is_not_passed_from_below() {
        let mut m = Mover::new(Vec3::new(-300.0, 0.0, 300.0), Gait::Walk, 16.0);
        m.set_path(path(&[[10.0, 0.0, 300.0], [-300.0, 0.0, 300.0]]));
        // Right under the first corner, on the floor below.
        m.steer(Vec3::new(12.0, 0.0, 34.0), 1.0 / 60.0);
        assert_eq!(m.next_corner(), Some(Vec3::new(10.0, 0.0, 300.0)));
        // On the floor above it passes as before.
        m.steer(Vec3::new(12.0, 0.0, 300.0), 1.0 / 60.0);
        assert_eq!(m.next_corner(), Some(Vec3::new(-300.0, 0.0, 300.0)));
    }

    /// A stall marks the mover stuck until a window of progress passes.
    #[test]
    fn a_stall_ends_with_progress() {
        let mut m = Mover::new(Vec3::new(2000.0, 0.0, 0.0), Gait::Walk, 16.0);
        let p = path(&[[2000.0, 0.0, 0.0]]);
        let dt = 1.0 / 60.0;
        let mut at = Vec3::ZERO;
        // Blocked until the stuck rule fires.
        for _ in 0..(3.0 * STUCK_TIME / dt) as usize {
            if m.steer(at, dt) == Steer::Repath {
                m.set_path(p.clone());
            }
            if m.was_stuck() {
                break;
            }
        }
        assert!(m.was_stuck());
        // Free again: walking on clears it within a window or two.
        for _ in 0..(2.5 * STUCK_TIME / dt) as usize {
            match m.steer(at, dt) {
                Steer::Repath => m.set_path(p.clone()),
                Steer::Go { direction, .. } => at += direction.extend(0.0) * 100.0 * dt,
                s => panic!("{s:?}"),
            }
        }
        assert!(!m.was_stuck(), "progress ends the stall");
    }

    #[test]
    fn a_blocked_actor_repaths_then_fails() {
        let mut m = Mover::new(Vec3::new(500.0, 0.0, 0.0), Gait::Run, 16.0);
        let p = path(&[[500.0, 0.0, 0.0]]);
        let mut repaths = 0;
        let mut failed = false;
        for _ in 0..(60 * 20) {
            // The actor never moves (a wall).
            match m.steer(Vec3::ZERO, 1.0 / 60.0) {
                Steer::Repath => {
                    repaths += 1;
                    m.set_path(p.clone());
                }
                Steer::Failed => {
                    failed = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(failed, "gives up");
        assert_eq!(
            repaths,
            1 + MAX_REPATHS as usize,
            "first path plus the retries"
        );
    }

    #[test]
    fn turning_is_rate_limited_and_takes_the_short_way() {
        let y = turn_toward(0.0, std::f32::consts::PI * 0.5, 4.0, 0.1);
        assert!((y - 0.4).abs() < 1e-5);
        // From 350° to 10°: through 0, not back round.
        let a = 350f32.to_radians();
        let y = turn_toward(a, 10f32.to_radians(), 4.0, 1.0);
        assert!((y - 10f32.to_radians()).abs() < 1e-4, "{y}");
        let y = turn_toward(a, 20f32.to_radians(), 4.0, 0.01);
        assert!(y > a, "turns up through 360");
    }

    /// Issue #346: a path that ends short of its goal (a goal off the
    /// navmesh). At its end there is nowhere to head: the actor stands
    /// until the stuck rule gives up, and does not step back and forth.
    #[test]
    fn the_end_of_a_path_short_of_the_goal_is_stood_on() {
        let mut m = Mover::new(Vec3::new(400.0, 0.0, 0.0), Gait::Walk, 48.0);
        m.set_path(path(&[[200.0, 0.0, 0.0]]));
        let at = Vec3::new(197.0, 0.0, 0.0);
        let stand = Steer::Go {
            direction: Vec2::ZERO,
            gait: Gait::Walk,
        };
        assert_eq!(m.steer(at, 0.1), stand);
        for _ in 0..19 {
            assert_eq!(m.steer(at, 0.1), stand);
        }
        assert_eq!(m.steer(at, 0.2), Steer::Repath);
    }

    /// A goal a little off the navmesh: the path ends short of it but
    /// within the tolerance. The actor walks on to the end and arrives; it
    /// does not stand a corner's radius before it.
    #[test]
    fn a_path_ending_within_the_tolerance_of_the_goal_arrives() {
        for (tolerance, end) in [(48.0, 160.0), (48.0, 170.0), (16.0, 188.0)] {
            let goal = Vec3::new(200.0, 0.0, 0.0);
            let mut m = Mover::new(goal, Gait::Walk, tolerance);
            m.set_path(path(&[[end, 0.0, 0.0]]));
            let (at, last) = walk(&mut m, Vec3::ZERO, 80.0, 1000);
            assert_eq!(last, Steer::Stop, "stood at {at}, path to {end}");
            assert!(m.arrived());
        }
    }

    #[test]
    fn blend_weights_follow_speed() {
        let m = Movement::default();
        let mut g = GaitBlend::new(&m, 0.0);
        let b = g.update(0.0, 1.0);
        assert_eq!(b.weights, [1.0, 0.0, 0.0]);
        // Settle at walking speed.
        for _ in 0..100 {
            g.update(m.walk.forward, 0.05);
        }
        let b = g.blend();
        assert!(b.weights[1] > 0.99, "{:?}", b.weights);
        // The walk clip runs at real time at walking speed.
        let before = b.walk_time;
        let b = g.update(m.walk.forward, 0.5);
        assert!((b.walk_time - before - 0.5).abs() < 1e-3);
        // Halfway to running speed: half walk, half run.
        let mid = (m.walk.forward + m.run.forward) * 0.5;
        for _ in 0..200 {
            g.update(mid, 0.05);
        }
        let b = g.blend();
        assert!((b.weights[1] - 0.5).abs() < 0.01 && (b.weights[2] - 0.5).abs() < 0.01);
        for _ in 0..200 {
            g.update(m.run.forward * 2.0, 0.05);
        }
        assert_eq!(g.blend().weights, [0.0, 0.0, 1.0]);
        let s: f32 = g.blend().weights.iter().sum();
        assert!((s - 1.0).abs() < 1e-6);
    }

    #[test]
    fn blend_is_smoothed() {
        let m = Movement::default();
        let mut g = GaitBlend::new(&m, 0.0);
        let b = g.update(m.run.forward, 1.0 / 60.0);
        assert!(
            b.weights[0] > 0.5,
            "a step does not jump to running: {:?}",
            b.weights
        );
    }
}
