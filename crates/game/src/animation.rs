//! The AI's actors played through their behavior graphs
//! ([`sky_hkx::graph`]): each actor runs an [`Animator`], which turns what
//! the AI does (where it moves, how it turns, the furniture it uses) into
//! the graph's variables and events, and hands the renderer the clips the
//! graph plays ([`ClipMix`]).
//!
//! # Driving the human graph
//!
//! The variables and events are the ones the vanilla human graphs read
//! (as the community's behavior editors list them):
//!
//! * `Speed` and `SpeedSampled`: horizontal speed in units per second.
//!   The movement blends place each clip at its root speed (the walk at
//!   about 82 units/s), so a clip plays where the actor's speed matches it
//!   and the feet do not slide.
//! * `Direction`: where the actor moves relative to where it faces, a
//!   fraction of a turn clockwise (0 forward, 0.25 right, 0.5 back).
//! * `TurnDelta`: the turn under way in degrees, negative to the right,
//!   with `turnLeft` / `turnRight` / `turnStop` while standing.
//! * `moveStart` / `moveStop` when the actor starts and stops moving.
//! * `i1stPerson` is 0: the root behavior starts in first person.
//! * Furniture: the enter event for the marker ([`furniture_events`]) when
//!   the actor takes its pose, the exit event when it leaves. The enter
//!   and exit clips then chain through their triggers (the project's
//!   animation data). Getting up, the actor is [`Animator::busy`] until
//!   the exit clip raises `IdleFurnitureExit`: the AI holds it there (it
//!   does not walk off in the exit clip).
//! * `moveStart` and `moveStop` are sent again each update until a state
//!   takes them: one that arrives while the graph is still fading back
//!   into its locomotion machine would otherwise be lost, and the actor
//!   would glide in its idle.
//!
//! Unverified choices: the start and stop speeds ([`START_SPEED`],
//! [`STOP_SPEED`]), the turn threshold ([`TURN_RATE`]), and sending the
//! turn rate as `TurnDelta`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::Vec3;
use sky_ai::furniture::{MarkerUse, Side};
use sky_hkx::graph::{ClipSample, Instance, Project};
use sky_render::ClipMix;
use sky_vfs::Vfs;

/// A behavior project by path (`meshes/...`, normalised); `None` when it
/// cannot be read.
pub type ProjectSource = Arc<dyn Fn(&str) -> Option<Arc<Project>> + Send + Sync>;

/// Projects read from `vfs`, kept once read (an actor project is a few
/// megabytes and the game has a few dozen), and shared with the renderer
/// ([`Project::load_shared`]).
pub fn vfs_projects(vfs: Arc<Vfs>) -> ProjectSource {
    let cache: Mutex<HashMap<String, Option<Arc<Project>>>> = Mutex::new(HashMap::new());
    Arc::new(move |path: &str| {
        let key = sky_vfs::normalize_path(path);
        if let Some(p) = cache.lock().ok()?.get(&key) {
            return p.clone();
        }
        let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
        let p = Project::load_shared(&key, &read).ok();
        if let Ok(mut c) = cache.lock() {
            c.insert(key, p.clone());
        }
        p
    })
}

/// Above this speed (units/s) a standing actor starts moving.
pub const START_SPEED: f32 = 10.0;
/// Below this speed a moving actor stops.
pub const STOP_SPEED: f32 = 4.0;
/// A standing actor turning faster than this (radians per second) plays
/// its turn.
pub const TURN_RATE: f32 = 0.6;
/// The event the human furniture exit clips raise at their end (an
/// annotation of every vanilla exit clip, chairs, beds, bedrolls, walls).
pub const EXIT_DONE: &str = "IdleFurnitureExit";
/// Longest wait for [`EXIT_DONE`] once the exit event is taken (the
/// longest vanilla exit, a bedroll's, raises it after about 8 s); twice
/// this from the exit asked for. Past it the graph starts over standing.
pub const EXIT_TIMEOUT: f32 = 12.0;
/// Longest wait, once up, for the graph to fade out of the furniture
/// states before a new pose is taken.
pub const SETTLE_TIMEOUT: f32 = 1.0;

/// The events that put an actor into the pose for a marker of `kind`
/// entered from `side` (`bedroll`: the furniture is a bedroll) and take
/// it out again; `None` for an idle marker (the actor stands).
pub fn furniture_events(
    kind: MarkerUse,
    side: Side,
    bedroll: bool,
) -> Option<(&'static str, &'static str)> {
    Some(match (kind, bedroll, side) {
        (MarkerUse::Stand, ..) => return None,
        (MarkerUse::Sit, _, Side::Left) => ("IdleChairLeftEnter", "idleChairLeftExit"),
        (MarkerUse::Sit, _, Side::Right) => ("IdleChairRightEnter", "idleChairRightExit"),
        (MarkerUse::Sit, ..) => ("IdleChairFrontEnter", "IdleChairFrontExit"),
        (MarkerUse::Lean, ..) => ("IdleWallLeanStart", "IdleChairExitStart"),
        (MarkerUse::Sleep, false, Side::Right) => ("IdleBedRightEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, false, _) => ("IdleBedLeftEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, Side::Right) => ("IdleBedRollRightEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, Side::Left) => ("IdleBedRollLeftEnterStart", "IdleBedExitStart"),
        (MarkerUse::Sleep, true, _) => ("IdleBedRollFrontEnterStart", "IdleBedExitStart"),
    })
}

/// The pose an actor holds on a marker ([`sky_ai::AiActor::pose`]).
pub type Pose = (MarkerUse, Side, bool);

/// Variable ids of a project, looked up once.
#[derive(Debug, Clone, Copy)]
struct Vars {
    speed: Option<u16>,
    speed_sampled: Option<u16>,
    direction: Option<u16>,
    turn_delta: Option<u16>,
    /// The event the furniture exit clips raise as they end.
    exit_done: Option<u16>,
    move_start: Option<u16>,
    move_stop: Option<u16>,
}

/// Getting up from furniture: seconds since the exit event, and whether
/// the graph has raised its exit-done event.
#[derive(Debug, Clone, Copy)]
struct Exit {
    /// The exit event, until a state takes it (sent again each update:
    /// one sent while the graph is still getting into the furniture finds
    /// no state that takes it yet).
    unsent: Option<u16>,
    /// Seconds since a state took the exit event.
    elapsed: f32,
    /// Seconds since the exit was asked for.
    asked: f32,
    done: bool,
}

/// One actor's graph (see the module docs).
#[derive(Debug, Clone)]
pub struct Animator {
    project: Arc<Project>,
    instance: Instance,
    vars: Vars,
    moving: bool,
    /// The turn being played: -1 right, 1 left, 0 none.
    turning: i8,
    pose: Option<Pose>,
    /// The enter and exit events of the pose held; None: the table's
    /// ([`furniture_events`]).
    pose_events: Option<(String, String)>,
    /// The events for the next pose taken ([`Animator::set_pose_events`]).
    next_events: Option<(String, String)>,
    /// Feet and yaw at the last update.
    last: Option<(Vec3, f32)>,
    /// Getting up from furniture (see [`Animator::busy`]).
    exit: Option<Exit>,
    /// Seconds since the exit ended while the graph still fades out of
    /// the furniture states (at most [`SETTLE_TIMEOUT`]): a new pose
    /// waits for it.
    settle: Option<f32>,
    /// A move start or stop no state took yet: sent again while it still
    /// holds.
    unsent: Option<u16>,
    /// Seconds not yet played ([`Animator::advance`]).
    owed: f32,
}

impl Animator {
    /// A standing actor; `phase` seconds into its idle so that actors side
    /// by side do not move in step.
    pub fn new(project: Arc<Project>, phase: f32) -> Animator {
        let p = &*project;
        let mut instance = Instance::new(p);
        instance.set_named(p, "i1stPerson", 0.0);
        let vars = Vars {
            speed: p.variable("Speed"),
            speed_sampled: p.variable("SpeedSampled"),
            direction: p.variable("Direction"),
            turn_delta: p.variable("TurnDelta"),
            exit_done: p.event(EXIT_DONE),
            move_start: p.event("moveStart"),
            move_stop: p.event("moveStop"),
        };
        instance.update(p, 0.0);
        if phase > 0.0 {
            instance.update(p, phase);
        }
        Animator {
            project,
            instance,
            vars,
            moving: false,
            turning: 0,
            pose: None,
            pose_events: None,
            next_events: None,
            last: None,
            exit: None,
            settle: None,
            unsent: None,
            owed: 0.0,
        }
    }

    /// The enter and exit events of the next furniture pose taken (the
    /// idles the idle tree picks, [`crate::idles`]), in place of the
    /// table's ([`furniture_events`]). Used once.
    pub fn set_pose_events(&mut self, events: Option<(String, String)>) {
        self.next_events = events;
    }

    /// The enter and exit events of the pose held.
    pub fn pose_events(&self) -> Option<(&str, &str)> {
        let p = self.pose?;
        match &self.pose_events {
            Some((enter, exit)) => Some((enter.as_str(), exit.as_str())),
            None => furniture_events(p.0, p.1, p.2),
        }
    }

    /// Whether the actor is getting up from furniture: its exit clip
    /// plays and it should not be moved until it ends (the graph raises
    /// [`EXIT_DONE`], or after [`EXIT_TIMEOUT`]).
    pub fn busy(&self) -> bool {
        self.exit.is_some()
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    /// [`Animator::update`] when `due`, with the seconds of the updates
    /// skipped since; else only counts `dt` (a far actor's graph runs
    /// every few frames).
    pub fn advance(
        &mut self,
        feet: Vec3,
        yaw: f32,
        speed: f32,
        pose: Option<Pose>,
        dt: f32,
        due: bool,
    ) {
        self.owed += dt;
        if due {
            let dt = std::mem::take(&mut self.owed);
            self.update(feet, yaw, speed, pose, dt);
        }
    }

    /// Names of the events the graph raised in its last update (clip
    /// triggers such as `FootLeft`).
    pub fn raised_events(&self) -> impl Iterator<Item = &str> + '_ {
        self.instance
            .raised()
            .iter()
            .filter_map(|&e| self.project.events.get(usize::from(e)).map(String::as_str))
    }

    /// Sends a graph event by name (combat: `WeapEquip`, `attackStart`,
    /// `blockStart`...), taken in the next update; false when the graph
    /// has no such event.
    pub fn send_event(&mut self, name: &str) -> bool {
        let p = &*self.project;
        if p.event(name).is_none() {
            return false;
        }
        self.instance.send_named(p, name);
        true
    }

    /// Sets a graph variable by name (`iRightHandType`, `bAttached`...).
    pub fn set_variable(&mut self, name: &str, value: f32) {
        let p = &*self.project;
        self.instance.set_named(p, name, value);
    }

    /// Whether the graph raised `name` in its last update.
    pub fn raised(&self, name: &str) -> bool {
        self.raised_events().any(|e| e.eq_ignore_ascii_case(name))
    }

    /// Whether the graph holds a furniture pose (as last updated).
    pub fn posed(&self) -> bool {
        self.pose.is_some()
    }

    /// The furniture pose the graph holds (as last updated).
    pub fn pose(&self) -> Option<Pose> {
        self.pose
    }

    /// Advances the graph `dt` seconds for an actor now at `feet` facing
    /// `yaw` (radians counter-clockwise from +x), moving at `speed`
    /// (units/s), holding `pose`.
    pub fn update(&mut self, feet: Vec3, yaw: f32, speed: f32, pose: Option<Pose>, dt: f32) {
        let p = &*self.project;
        let (moved, turned) = match self.last {
            Some((f, y)) => (feet - f, wrap_pi(yaw - y)),
            None => (Vec3::ZERO, 0.0),
        };
        self.last = Some((feet, yaw));

        // Furniture first: an actor taking a pose stops walking. One
        // getting up takes a new pose once the graph has faded out of the
        // old one: a state machine still fading out is not entered
        // afresh (the counter's would resume in its exit state).
        let leaving = self.pose.is_none() && (self.exit.is_some() || self.settle.is_some());
        if pose != self.pose && !(pose.is_some() && leaving) {
            if let Some((_, exit)) = self.pose_events()
                && let Some(e) = p.event(exit)
                && self.vars.exit_done.is_some()
            {
                self.exit = Some(Exit {
                    unsent: Some(e),
                    elapsed: 0.0,
                    asked: 0.0,
                    done: false,
                });
            }
            self.pose_events = match pose {
                Some(_) => self.next_events.take(),
                None => None,
            };
            self.pose = pose;
            if let Some((enter, _)) = self.pose_events() {
                let enter = enter.to_owned();
                self.instance.send_named(p, &enter);
                self.exit = None;
            }
        }
        // Seated, lying, or getting up: the graph is in its furniture
        // states, which take no locomotion events (a `moveStart` sent
        // then would be lost).
        let posed = self.pose.is_some_and(|(k, ..)| k != MarkerUse::Stand) || self.exit.is_some();
        if posed {
            self.moving = false;
            self.turning = 0;
            self.unsent = None;
        }

        let speed = if posed { 0.0 } else { speed };
        for v in [self.vars.speed, self.vars.speed_sampled]
            .into_iter()
            .flatten()
        {
            self.instance.set(v, speed);
        }
        if !posed {
            if !self.moving && speed > START_SPEED {
                self.moving = true;
                if self.turning != 0 {
                    self.instance.send_named(p, "turnStop");
                    self.turning = 0;
                }
                self.unsent = self.vars.move_start;
            } else if self.moving && speed < STOP_SPEED {
                self.moving = false;
                self.unsent = self.vars.move_stop;
            }
            // Until a state takes it: one sent while the graph fades from
            // other states (getting up, say) into its locomotion machine
            // finds no state that takes it yet.
            if let Some(e) = self.unsent {
                self.instance.send(e);
            }
        }
        if self.moving && moved.truncate().length_squared() > 1e-6 {
            let heading = moved.y.atan2(moved.x);
            // Clockwise from the facing, in turns.
            let direction = (wrap_pi(yaw - heading) / std::f32::consts::TAU).rem_euclid(1.0);
            if let Some(v) = self.vars.direction {
                self.instance.set(v, direction);
            }
        }

        // Turning in place.
        let rate = if dt > 0.0 { turned / dt } else { 0.0 };
        if !self.moving && !posed {
            let want = if rate > TURN_RATE {
                1
            } else if rate < -TURN_RATE {
                -1
            } else {
                0
            };
            if let Some(v) = self.vars.turn_delta {
                self.instance.set(v, rate.to_degrees().clamp(-180.0, 180.0));
            }
            if want != self.turning {
                let event = match want {
                    1 => "turnLeft",
                    -1 => "turnRight",
                    _ => "turnStop",
                };
                self.instance.send_named(p, event);
                self.turning = want;
            }
        }
        if let Some(e) = self.exit.and_then(|e| e.unsent) {
            self.instance.send(e);
        }
        self.instance.update(p, dt);
        if self
            .unsent
            .is_some_and(|e| self.instance.taken().contains(&e))
        {
            self.unsent = None;
        }
        if let Some(e) = &mut self.exit {
            if e.unsent.is_some_and(|x| self.instance.taken().contains(&x)) {
                e.unsent = None;
            }
            if e.done {
                // The exit-done event was delivered in this update: the
                // graph is back in its locomotion states.
                self.exit = None;
                self.settle = Some(0.0);
            } else if e.elapsed > EXIT_TIMEOUT || e.asked > EXIT_TIMEOUT * 2.0 {
                // The graph never got up: start it over, standing.
                self.restart();
            } else {
                e.asked += dt;
                if e.unsent.is_none() {
                    e.elapsed += dt;
                }
                e.done = self
                    .vars
                    .exit_done
                    .is_some_and(|d| self.instance.raised().contains(&d));
            }
        }
        if let Some(t) = &mut self.settle {
            *t += dt;
            if !self.instance.fading() || *t > SETTLE_TIMEOUT {
                self.settle = None;
            }
        }
    }

    /// The graph back in its start states (standing), keeping the
    /// variables the game sets.
    fn restart(&mut self) {
        let p = &*self.project;
        let mut fresh = Instance::new(p);
        fresh.set_named(p, "i1stPerson", 0.0);
        fresh.update(p, 0.0);
        self.instance = fresh;
        self.exit = None;
        self.settle = None;
        self.moving = false;
        self.turning = 0;
        self.unsent = None;
    }

    /// The clips the graph plays, heaviest first.
    pub fn clips(&self) -> &[ClipSample] {
        self.instance.clips()
    }

    /// The clips for the renderer.
    pub fn mix(&self) -> ClipMix {
        ClipMix::new(self.clips())
    }

    /// The graph's active states (for diagnostics).
    pub fn states(&self) -> Vec<String> {
        self.instance.active_states(&self.project)
    }
}

/// `a` wrapped into `-π..=π`.
fn wrap_pi(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = (a + PI).rem_euclid(TAU) - PI;
    if a < -PI { a + TAU } else { a }
}

#[cfg(test)]
#[path = "animation_tests.rs"]
mod tests;
