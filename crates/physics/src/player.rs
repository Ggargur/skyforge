//! The player's character controller: a capsule moved kinematically
//! through the collision world (rapier's kinematic character controller:
//! slide along walls, climb steps, refuse steep slopes, snap to the
//! ground going down), with gravity and jumping.
//!
//! Positions are the player's feet in game units; speeds are game units
//! per second.

use std::f32::consts::FRAC_PI_2;

use glam::{Vec2, Vec3};
use rapier3d::control::{
    CharacterAutostep, CharacterLength, EffectiveCharacterMovement, KinematicCharacterController,
};
use rapier3d::math::{Pose, Vector};
use rapier3d::prelude::{ColliderHandle, SharedShape};

use crate::fall::{Fall, deep_water};
use crate::units::{game_point, havok_point, to_havok};
use crate::world::{CollisionWorld, GRAVITY, PLAYER};

/// Speeds in the four directions relative to where the player faces
/// (game units per second), one gait of a movement type: the `SPED` floats
/// of a `MOVT` record are left, right, forward and back walk and run
/// speeds in that order of pairs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speeds {
    pub forward: f32,
    pub back: f32,
    pub left: f32,
    pub right: f32,
}

impl Speeds {
    /// The same speed every way.
    pub const fn all(v: f32) -> Speeds {
        Speeds {
            forward: v,
            back: v,
            left: v,
            right: v,
        }
    }

    /// The speed along the facing direction for `along` (forward when
    /// positive) and across it for `across` (right when positive).
    fn along(&self, v: f32) -> f32 {
        if v >= 0.0 { self.forward } else { self.back }
    }

    fn across(&self, v: f32) -> f32 {
        if v >= 0.0 { self.right } else { self.left }
    }
}

/// How fast a movement type turns, radians a second (`MOVT` `SPED`, after
/// its speeds): on the spot walking, on the spot running, and while
/// running.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnRates {
    pub standing_walk: f32,
    pub standing_run: f32,
    pub moving_run: f32,
}

impl Default for TurnRates {
    /// `NPC_Default_MT`: 180 degrees a second each.
    fn default() -> Self {
        TurnRates {
            standing_walk: std::f32::consts::PI,
            standing_run: std::f32::consts::PI,
            moving_run: std::f32::consts::PI,
        }
    }
}

/// Movement speeds and jump height of the player.
///
/// The defaults are the vanilla values: speeds from the movement types
/// (`MOVT` `SPED`, `NPC_Default_MT` 0x0003580D for walking and running,
/// `NPC_Sprinting_MT` 0x00034D9C for sprinting; the sprint type has no
/// sideways speeds, so sprinting sideways uses the run's), the jump from
/// the `fJumpHeightMin` game setting. `sky-game` reads them from the load
/// order, so mods apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Movement {
    pub walk: Speeds,
    pub run: Speeds,
    pub sprint: Speeds,
    /// Units the feet rise at the top of a standing jump.
    pub jump_height: f32,
    /// The swimming movement type's walk and run.
    pub swim_walk: Speeds,
    pub swim_run: Speeds,
    /// How fast it turns (an actor's; the player's facing is its camera's).
    pub turn: TurnRates,
}

impl Default for Movement {
    fn default() -> Self {
        let run = Speeds {
            forward: 370.0,
            back: 205.25,
            left: 370.0,
            right: 370.0,
        };
        Movement {
            walk: Speeds {
                forward: 80.1,
                back: 71.93,
                left: 80.09,
                right: 79.75,
            },
            run,
            sprint: Speeds {
                forward: 500.0,
                back: 270.84,
                ..run
            },
            jump_height: 76.0,
            // `NPC_Swimming_MT` 0x00036D42.
            swim_walk: Speeds {
                forward: 80.1,
                back: 71.93,
                left: 80.09,
                right: 79.75,
            },
            swim_run: Speeds {
                forward: 370.0,
                back: 205.25,
                left: 370.0,
                right: 370.0,
            },
            turn: TurnRates::default(),
        }
    }
}

/// The player's capsule and its limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerConfig {
    /// Feet to top of the head. 128 units (6 ft, scale 1.0 of the
    /// playable races) per Bethesda's level design notes.
    pub height: f32,
    /// TODO(unverified): the original controller's radius is not
    /// documented publicly; 22 units (31 cm) fits the 128-unit doorways.
    pub radius: f32,
    /// TODO(unverified): highest ledge walked up without jumping. Vanilla
    /// stairs rise 16 units per step; 32 units clears them and kerbs.
    pub step_height: f32,
    /// TODO(unverified): steepest walkable slope (radians), 50 degrees.
    pub max_slope: f32,
    /// TODO(unverified): the controller's mass, in kilograms, for the
    /// pushes it gives dynamic bodies (see [`CollisionWorld::push`]).
    pub mass: f32,
    pub movement: Movement,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        PlayerConfig {
            height: 128.0,
            radius: 22.0,
            step_height: 32.0,
            max_slope: 50f32.to_radians(),
            mass: 90.0,
            movement: Movement::default(),
        }
    }
}

/// Which speed to move at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Gait {
    Walk,
    #[default]
    Run,
    Sprint,
}

/// What the player asks for during one step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveInput {
    /// Desired horizontal direction in world space; its length (clamped
    /// to 1) scales the speed.
    pub wish: Vec2,
    /// Horizontal direction the player faces; the directional speeds
    /// (forward, back, left, right) are relative to it. When zero, `wish`
    /// counts as forward.
    pub facing: Vec2,
    pub gait: Gait,
    /// Jump if standing on the ground.
    pub jump: bool,
    /// Where the view looks up (positive) or down, in radians: a swimmer
    /// moves that way under water.
    pub pitch: f32,
}

/// How deep the water must be over the feet, as a share of the height,
/// for a character to swim; it then floats with its feet that deep.
/// TODO(unverified): no public source gives the depth. Reasoned from the
/// swim clips of `defaultmale.hkx`: their head bone is 99 to 117 units
/// above the root, so 100 units of a 128 keep the head out of the water.
pub const SWIM_DEPTH: f32 = 100.0 / 128.0;
/// A swimmer touching ground stands again when the water over its feet
/// is this much less than [`SWIM_DEPTH`] (game units), so that a shore
/// does not flicker. TODO(unverified).
const STAND_SLACK: f32 = 6.0;
/// Looking down more than this (radians) at the surface dives.
/// TODO(unverified).
const DIVE_PITCH: f32 = 0.35;
/// How fast an idle swimmer comes up, and a floating one settles (game
/// units per second). TODO(unverified).
const RISE_SPEED: f32 = 60.0;
/// How fast the water takes the speed of a fall (per second): a fall at
/// 1000 units a second ends some 250 units down. TODO(unverified).
const WATER_DRAG: f32 = 4.0;
/// The highest ledge above the surface a swimmer pushing into it climbs
/// (game units). TODO(unverified).
const CLIMB_OUT: f32 = 24.0;

/// A move that got less than this share of its wish along the wish is
/// blocked.
const BLOCKED: f32 = 0.25;

/// A move that got less than this share of its wish may be wedged: a
/// wedge gives nothing at all, a slow slide along a wall gives more.
const STUCK: f32 = 0.02;

/// Steps a character counts as shaking after a blocked move that went back
/// on the one before.
const SHAKE_STEPS: u8 = 6;

/// How far the controller can take a shaking character from where its feet
/// stand before they are dragged along (game units).
const SHAKE_SLACK: f32 = 5.0;

/// The same up and down: more, and the feet would stand in the air (after a
/// jump against a wall) or in the ground (on a slope or a step).
const SHAKE_RISE: f32 = 1.0;

/// The controller slides along one face at a time, so between two faces it
/// can go from one into the other and back, step after step. A shake is
/// just that: blocked moves that turn back on themselves. While it lasts
/// the feet hang back: the controller goes on from `ghost`, against the
/// world as it is at each step, and drags the feet only when it is more
/// than [`SHAKE_SLACK`] from them ([`SHAKE_RISE`] up or down), so that a
/// shake is not seen. A blocked move that keeps its way (slowly along a
/// wall, up a slope) is no shake, and the feet are where the controller is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shake {
    /// Where the controller has the character.
    ghost: Vec3,
    /// The controller's last move across the ground (Havok units).
    across: Vec2,
    /// Steps the feet still hang back from `ghost`.
    left: u8,
    /// They do, and did not move in the last step.
    held: bool,
}

mod dash;
mod rest;
mod unwedge;

pub use dash::{MAX_DASH, MAX_DASH_TIME};

/// Steps a blocked move is left alone after `unwedge` could do nothing
/// for it: a character pushing into a wall pays for it four times a second,
/// not every step.
const GIVE_UP: u8 = 15;

/// The player character. See the module docs.
pub struct Player {
    cfg: PlayerConfig,
    kcc: KinematicCharacterController,
    shape: SharedShape,
    feet: Vec3,
    prev_feet: Vec3,
    /// Vertical speed, Havok units per second (up is positive).
    vz: f32,
    grounded: bool,
    /// The key of its capsule in the collision world, if it has one.
    capsule_key: Option<u64>,
    /// Passes through other characters' capsules (see [`Player::set_squeeze`]).
    squeeze: bool,
    /// A push it slides with (game units per second, on the ground
    /// plane), see [`Player::knock`].
    knock: Vec2,
    /// Multiplies the movement speeds ([`Player::set_speed_scale`]).
    speed_scale: f32,
    /// [`Player::set_gait_speeds`].
    gait_speeds: Option<(Speeds, Speeds)>,
    /// Whether a shaking move is held ([`Player::set_shake_hold`]).
    hold_shakes: bool,
    /// Its walk as the controller has it, to hide a shake.
    shake: Option<Shake>,
    /// Whether deep water makes it swim ([`Player::set_can_swim`]).
    can_swim: bool,
    swimming: bool,
    fall: Fall,
    /// [`Player::dash`].
    dash: Option<dash::Dash>,
    /// The wish `unwedge` could do nothing for, and the steps it waits
    /// before it tries for it again.
    gave_up: (Vec2, u8),
    /// Whether it may rest ([`Player::set_rests`]), where it last got
    /// nowhere, and whether the last step rested.
    rests: bool,
    rest: Option<rest::Rest>,
    resting: bool,
}

/// How fast a pushed character's slide slows on the ground (game units
/// per second, each second). TODO(unverified): the original ragdolls a
/// character pushed hard; this slide stands in for it.
pub const KNOCK_FRICTION: f32 = 1200.0;

/// Largest speed of [`Player::set_gait_speeds`] (game units a second).
pub const MAX_GAIT_SPEED: f32 = 10_000.0;

/// Largest [`Player::set_speed_scale`].
pub const MAX_SPEED_SCALE: f32 = 32.0;

impl Player {
    /// A player standing (or falling) with its feet at `feet`.
    pub fn new(cfg: PlayerConfig, feet: Vec3) -> Player {
        let r = to_havok(cfg.radius);
        let half = (to_havok(cfg.height) * 0.5 - r).max(0.0);
        let kcc = KinematicCharacterController {
            up: Vector::Z,
            offset: CharacterLength::Absolute(0.01),
            slide: true,
            autostep: Some(CharacterAutostep {
                max_height: CharacterLength::Absolute(to_havok(cfg.step_height)),
                min_width: CharacterLength::Absolute(r * 0.5),
                include_dynamic_bodies: false,
            }),
            max_slope_climb_angle: cfg.max_slope,
            min_slope_slide_angle: cfg.max_slope,
            snap_to_ground: Some(CharacterLength::Absolute(to_havok(cfg.step_height))),
            normal_nudge_factor: 1.0e-4,
        };
        Player {
            cfg,
            kcc,
            shape: SharedShape::capsule_z(half, r),
            feet,
            prev_feet: feet,
            vz: 0.0,
            grounded: false,
            capsule_key: None,
            squeeze: false,
            knock: Vec2::ZERO,
            speed_scale: 1.0,
            gait_speeds: None,
            hold_shakes: true,
            shake: None,
            can_swim: false,
            swimming: false,
            fall: Fall::default(),
            dash: None,
            gave_up: (Vec2::ZERO, 0),
            rests: false,
            rest: None,
            resting: false,
        }
    }

    /// Lets deep water make it swim. Off (the default, and what the
    /// other characters still are), it walks on the bottom.
    pub fn set_can_swim(&mut self, on: bool) {
        self.can_swim = on;
        self.swimming &= on;
    }

    /// Whether the last step found it swimming.
    pub fn swimming(&self) -> bool {
        self.swimming
    }

    /// Scales every movement speed (1: the movement type's): an actor
    /// whose animation moves it at its own pace. Kept within 0 to
    /// [`MAX_SPEED_SCALE`]; not a number counts as 1.
    pub fn set_speed_scale(&mut self, scale: f32) {
        self.speed_scale = if scale.is_finite() {
            scale.clamp(0.0, MAX_SPEED_SCALE)
        } else {
            1.0
        };
    }

    /// The walk and run to move at on land instead of the movement's
    /// own, until set again (`None`: the movement's): what the player's
    /// body does asks for its own. Each speed is kept within 0 to
    /// [`MAX_GAIT_SPEED`]; not a number counts as 0.
    pub fn set_gait_speeds(&mut self, speeds: Option<(Speeds, Speeds)>) {
        let fit = |v: f32| {
            if v.is_nan() {
                0.0
            } else {
                v.clamp(0.0, MAX_GAIT_SPEED)
            }
        };
        let fit = |s: Speeds| Speeds {
            forward: fit(s.forward),
            back: fit(s.back),
            left: fit(s.left),
            right: fit(s.right),
        };
        self.gait_speeds = speeds.map(|(walk, run)| (fit(walk), fit(run)));
    }

    /// The same character owning the capsule `key` of the collision world
    /// ([`CollisionWorld::set_actor`]): its moves ignore that capsule and
    /// carry it along. Whoever adds the capsule decides whether there is
    /// one; a character whose capsule is missing moves without one.
    pub fn with_capsule(mut self, key: u64) -> Player {
        self.capsule_key = Some(key);
        self
    }

    /// The key of the capsule this character carries.
    pub fn capsule_key(&self) -> Option<u64> {
        self.capsule_key
    }

    /// While set, the character walks through other actors' capsules (it
    /// still collides with the world and the player, and others still meet
    /// its own capsule): how a stuck actor squeezes past another in a
    /// passage too narrow for both. TODO(unverified): the original pushes actors
    /// aside instead.
    pub fn set_squeeze(&mut self, squeeze: bool) {
        if self.squeeze != squeeze {
            self.drop_shake();
        }
        self.squeeze = squeeze;
    }

    /// Whether a blocked character that would only shake in place stands
    /// still instead (the default). Off, it moves as the controller says:
    /// what tests compare against.
    pub fn set_shake_hold(&mut self, on: bool) {
        self.hold_shakes = on;
        self.drop_shake();
    }

    fn held(&self) -> bool {
        self.shake.is_some_and(|s| s.held)
    }

    /// Puts the controller back at the feet; a held character is standing
    /// there.
    fn drop_shake(&mut self) {
        if self.held() {
            self.grounded = true;
            self.vz = 0.0;
        }
        self.shake = None;
    }

    pub fn config(&self) -> &PlayerConfig {
        &self.cfg
    }

    /// Feet position after the last step (game units).
    pub fn feet(&self) -> Vec3 {
        self.feet
    }

    /// Feet position to draw `alpha` of the way from the previous step to
    /// the last one.
    pub fn feet_at(&self, alpha: f32) -> Vec3 {
        self.prev_feet.lerp(self.feet, alpha.clamp(0.0, 1.0))
    }

    pub fn grounded(&self) -> bool {
        self.grounded || self.held()
    }

    /// Vertical speed in game units per second.
    pub fn vertical_speed(&self) -> f32 {
        if self.held() {
            return 0.0;
        }
        crate::units::to_game(self.vz)
    }

    /// Puts the feet at `feet` at rest (a load door, a script move).
    pub fn teleport(&mut self, feet: Vec3) {
        self.feet = feet;
        self.prev_feet = feet;
        self.vz = 0.0;
        self.grounded = false;
        self.knock = Vec2::ZERO;
        self.shake = None;
        self.swimming = false;
        self.fall = Fall::default();
        self.dash = None;
        self.gave_up = (Vec2::ZERO, 0);
    }

    /// Forgets the fall under way: it has fallen nothing before it next
    /// stands (a load).
    pub fn forget_fall(&mut self) {
        self.fall = Fall::default();
        self.dash = None;
    }

    /// The highest fall that ended since the last call (game units): see
    /// the `fall` module.
    pub fn take_fall(&mut self) -> Option<f32> {
        self.fall.take()
    }

    /// As [`Player::teleport`], for feet that are on the ground there (a
    /// walk run elsewhere): it is no fall.
    pub fn stand_at(&mut self, feet: Vec3) {
        self.teleport(feet);
        self.grounded = true;
        self.fall.stand(feet.z, false);
    }

    /// Pushes the character with `velocity` (game units per second): it
    /// is thrown up by the upward part and slides along the ground with
    /// the rest, slowing by [`KNOCK_FRICTION`] while it swims or touches the
    /// ground, on top of where it walks.
    pub fn knock(&mut self, velocity: Vec3) {
        if !velocity.is_finite() {
            return;
        }
        self.drop_shake();
        self.dash = None;
        self.knock += velocity.truncate();
        if velocity.z > 0.0 {
            self.vz = self.vz.max(to_havok(velocity.z));
            self.grounded = false;
        }
    }

    /// Whether a push still moves it.
    pub fn knocked(&self) -> bool {
        self.knock != Vec2::ZERO || (!self.grounded && self.vz > 0.0)
    }

    /// Holds the player where it is for a step (collision not resident):
    /// no gravity, no movement.
    pub fn hold(&mut self) {
        self.drop_shake();
        self.prev_feet = self.feet;
        self.vz = 0.0;
    }

    fn centre(&self) -> Pose {
        self.centre_at(self.feet)
    }

    fn centre_at(&self, feet: Vec3) -> Pose {
        let c = havok_point(feet) + Vector::new(0.0, 0.0, to_havok(self.cfg.height) * 0.5);
        Pose::from_translation(c)
    }

    /// The velocity (game units per second) that `input` asks for on the
    /// ground plane.
    fn wish_velocity(&self, input: &MoveInput) -> Vec2 {
        let m = &self.cfg.movement;
        let (walk, run) = self.gait_speeds.unwrap_or((m.walk, m.run));
        let speeds = match input.gait {
            Gait::Walk if self.swimming => &m.swim_walk,
            _ if self.swimming => &m.swim_run,
            Gait::Walk => &walk,
            Gait::Run => &run,
            Gait::Sprint => &m.sprint,
        };
        let wish = input.wish.clamp_length_max(1.0);
        let facing = input
            .facing
            .try_normalize()
            .unwrap_or_else(|| wish.try_normalize().unwrap_or(Vec2::X));
        let right = Vec2::new(facing.y, -facing.x);
        let (f, r) = (wish.dot(facing), wish.dot(right));
        (facing * f * speeds.along(f) + right * r * speeds.across(r)) * self.speed_scale
    }

    /// A step through everything (the console's `tcl`): the movement's
    /// speeds, forward and back along the look, with no collision, gravity
    /// or fall.
    pub fn noclip_step(&mut self, input: &MoveInput, dt: f32) {
        let flat = self.wish_velocity(input);
        let ahead = input.facing.try_normalize().unwrap_or(Vec2::X);
        let forward = flat.dot(ahead);
        let along = ahead * forward * input.pitch.cos();
        let velocity = (flat - ahead * forward + along).extend(forward * input.pitch.sin());
        let from = self.feet;
        let to = from + velocity * dt;
        if to.is_finite() {
            self.stand_at(to);
            // Drawn between the steps.
            self.prev_feet = from;
        }
    }

    /// Where the player's capsule is, for trigger volumes (game units).
    pub fn sense(&self, world: &mut CollisionWorld) {
        let c = self.feet + Vec3::new(0.0, 0.0, self.cfg.height * 0.5);
        world.sense(PLAYER, &self.shape, c);
    }

    /// Moves the capsule by `delta` (game units, horizontal) through
    /// `world`, stopping at what it hits, without gravity or a jump: an
    /// animation's root motion (a lunge) on top of the walk.
    pub fn shove(&mut self, world: &mut CollisionWorld, delta: Vec3, dt: f32) {
        let desired = Vector::new(to_havok(delta.x), to_havok(delta.y), 0.0);
        if desired.length_squared() < 1e-12 {
            return;
        }
        self.drop_shake();
        let mv = {
            let queries = world.character_queries(self.capsule_key);
            let pos = self.centre();
            self.kcc
                .move_shape(dt.max(1e-4), &queries, &*self.shape, &pos, desired, |_| {})
        };
        let before = self.feet;
        self.feet = game_point(havok_point(self.feet) + mv.translation);
        // Drawn interpolated between steps: the shove is not smeared.
        self.prev_feet += self.feet - before;
        if let Some(key) = self.capsule_key {
            world.move_actor(key, self.feet);
        }
    }

    /// Whether the water at the feet is deep enough to swim in.
    fn deep(&self, world: &CollisionWorld) -> bool {
        let Some(surface) = world.water_surface(self.feet) else {
            return false;
        };
        let float = self.cfg.height * SWIM_DEPTH;
        let depth = surface - self.feet.z;
        if !self.swimming {
            deep_water(world, self.feet, self.cfg.height)
        } else {
            // In the air above its float line (pushed up a slope's edge)
            // it swims on while still well in the water.
            depth >= float - STAND_SLACK || (!self.grounded && depth > float * 0.5)
        }
    }

    /// The vertical part of a swimmer's step (game units) and the share
    /// of its speed left for the ground plane.
    fn swim_step(&mut self, world: &CollisionWorld, input: &MoveInput, dt: f32) -> (f32, f32) {
        let surface = world.water_surface(self.feet).unwrap_or(self.feet.z);
        let float = surface - self.cfg.height * SWIM_DEPTH;
        let pitch = if input.pitch.is_finite() {
            input.pitch.clamp(-FRAC_PI_2, FRAC_PI_2)
        } else {
            0.0
        };
        let wish = input.wish.clamp_length_max(1.0);
        let forward = input.facing.try_normalize().map_or(1.0, |f| wish.dot(f));
        let at_surface = self.feet.z >= float - STAND_SLACK;
        let mut level = 1.0;
        let up = if at_surface && pitch > -DIVE_PITCH {
            ((float - self.feet.z) / dt).clamp(-RISE_SPEED, RISE_SPEED)
        } else if wish == Vec2::ZERO {
            RISE_SPEED
        } else {
            level = 1.0 - forward.abs() * (1.0 - pitch.cos());
            forward * self.wish_velocity(input).length() * pitch.sin()
        };
        self.vz *= (-WATER_DRAG * dt).exp();
        if self.vz.abs() < to_havok(1.0) {
            self.vz = 0.0;
        }
        let mut dz = up * dt + crate::units::to_game(self.vz) * dt;
        if dz > 0.0 {
            dz = dz.min((float - self.feet.z).max(0.0));
        }
        (dz, level)
    }

    /// One fixed step of `dt` seconds through `world`: the player pushes
    /// the dynamic bodies it walks into.
    pub fn step(&mut self, world: &mut CollisionWorld, input: &MoveInput, dt: f32) {
        if self.dash_step(world, input.facing, dt) {
            return;
        }
        self.prev_feet = self.feet;
        let was = self.swimming;
        self.swimming = self.can_swim && self.deep(world);
        if was != self.swimming {
            self.drop_shake();
        }
        let swim = self.swimming.then(|| self.swim_step(world, input, dt));
        let w = self.wish_velocity(input) * swim.map_or(1.0, |s| s.1) + self.knock;
        let pushed = self.knock != Vec2::ZERO;
        if (self.grounded || self.swimming) && self.knock != Vec2::ZERO {
            let speed = self.knock.length();
            let slower = (speed - KNOCK_FRICTION * dt).max(0.0);
            self.knock = if slower > 0.0 {
                self.knock * (slower / speed)
            } else {
                Vec2::ZERO
            };
        }
        let wish = Vec2::new(to_havok(w.x), to_havok(w.y));
        // Only a character walking on the ground can be held in a shake:
        // falls, jumps and pushes change from step to step.
        let walking =
            self.hold_shakes && !input.jump && !pushed && w != Vec2::ZERO && !self.swimming;
        if !walking {
            self.drop_shake();
        }
        let (rests, around) = self.rest_check(world, w, input.jump || self.swimming);
        if rests {
            return;
        }
        if self.grounded && input.jump && !self.swimming {
            self.vz = (2.0 * GRAVITY * to_havok(self.cfg.movement.jump_height)).sqrt();
            self.grounded = false;
        }
        // Where the controller has the character: its feet, unless held.
        let from = self.shake.map_or(self.feet, |s| s.ghost);
        let before = self.feet;
        let vz0 = self.vz;
        let dz = match swim {
            Some((dz, _)) => to_havok(dz),
            None => {
                self.vz -= GRAVITY * dt;
                // Average of the speeds at both ends: exact for constant
                // gravity.
                0.5 * (vz0 + self.vz) * dt
            }
        };
        // A swimmer is not pulled down to the bottom, and at the surface
        // climbs onto what it pushes into.
        let mut kcc = self.kcc;
        if self.swimming {
            kcc.snap_to_ground = None;
            let surface = world.water_surface(from).unwrap_or(from.z);
            if from.z >= surface - self.cfg.height * SWIM_DEPTH - STAND_SLACK
                && let Some(step) = kcc.autostep.as_mut()
            {
                let high = self.cfg.height * SWIM_DEPTH + CLIMB_OUT;
                step.max_height = CharacterLength::Absolute(to_havok(high));
            }
        }
        let desired = Vector::new(wish.x * dt, wish.y * dt, dz);
        let mut touched: Vec<(ColliderHandle, Vector, Vector)> = Vec::new();
        let waits = self.gave_up.0 == wish && self.gave_up.1 > 0;
        self.gave_up.1 = self.gave_up.1.saturating_sub(1);
        let mut gives_up = false;
        let mv = {
            let queries = if self.squeeze {
                world.squeeze_queries()
            } else {
                world.character_queries(self.capsule_key)
            };
            let go = |from: Vec3, touched: &mut Vec<_>| {
                let pos = self.centre_at(from);
                kcc.move_shape(dt, &queries, &*self.shape, &pos, desired, |c| {
                    // Pointing from the obstacle toward the character.
                    touched.push((c.handle, c.hit.normal1, c.hit.witness1));
                })
            };
            let mut mv = go(from, &mut touched);
            // A move that got nowhere, walking or falling: see `unwedge`.
            let walks = wish != Vec2::ZERO;
            let falls = !mv.grounded && desired.z < 0.0;
            // Gained, of the step: along the wish, or down in a fall.
            let got = |by: Vector, share: f32| {
                let along = Vec2::new(by.x, by.y).dot(wish.normalize_or_zero());
                (walks && along > share * wish.length() * dt) || (falls && by.z < share * desired.z)
            };
            if (walks || falls)
                && !waits
                && !got(mv.translation, STUCK)
                && let Some(out) = self.unwedge(&queries, from)
            {
                let mut again = Vec::new();
                let tried = go(out.feet, &mut again);
                let by = out.by + tried.translation;
                gives_up = !got(by, BLOCKED);
                if !gives_up {
                    touched = again;
                    mv = EffectiveCharacterMovement {
                        translation: by,
                        ..tried
                    };
                }
            }
            mv
        };
        if gives_up {
            self.gave_up = (wish, GIVE_UP);
        }
        let to = game_point(havok_point(from) + mv.translation);
        if walking {
            let across = Vec2::new(mv.translation.x, mv.translation.y);
            let blocked = across.dot(wish.normalize()) < BLOCKED * wish.length() * dt;
            let (last, left) = self.shake.map_or((Vec2::ZERO, 0), |s| (s.across, s.left));
            let left = if blocked && mv.grounded && across.dot(last) < 0.0 {
                SHAKE_STEPS
            } else {
                left.saturating_sub(1)
            };
            let was = self.feet;
            if left > 0 {
                let ahead = to - was;
                let drag = (1.0 - SHAKE_SLACK / ahead.length())
                    .max(1.0 - SHAKE_RISE / ahead.z.abs())
                    .max(0.0);
                self.feet += ahead * drag;
            } else {
                self.feet = to;
            }
            self.shake = Some(Shake {
                ghost: to,
                across,
                left,
                held: left > 0 && self.feet == was,
            });
        } else {
            self.feet = to;
        }
        if let Some(key) = self.capsule_key {
            world.move_actor(key, self.feet);
        }
        self.grounded = mv.grounded;
        if self.grounded || self.swimming {
            let broken = self.swimming || deep_water(world, self.feet, self.cfg.height);
            self.fall.stand(self.feet.z, broken);
        } else {
            let asked = -crate::units::to_game(dz);
            self.fall.air(from.z, to.z, asked);
        }
        if self.grounded && self.vz < 0.0 {
            self.vz = 0.0;
        }
        // Hit a ceiling on the way up.
        if dz > 0.0 && mv.translation.z < dz * 0.5 {
            self.vz = self.vz.min(0.0);
        }
        let pushes = touched.iter().any(|t| world.is_pushable(t.0));
        self.rest_after(before, w, around, !waits && !pushes);
        // Walking into a dynamic body pushes it, along the horizontal
        // part of the contact normal at the speed the player closes in.
        for (handle, normal, at) in touched {
            let dir = -Vector::new(normal.x, normal.y, 0.0);
            let Some(dir) = dir.try_normalize() else {
                continue;
            };
            let into = wish.dot(Vec2::new(dir.x, dir.y));
            if into > 0.0 {
                world.push(handle, dir, into, self.cfg.mass, Some(at));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::STEP;
    use rapier3d::math::Vector;
    use rapier3d::prelude::SharedShape;
    use std::time::Duration;

    fn empty_world() -> CollisionWorld {
        let source: crate::loader::ModelSource =
            std::sync::Arc::new(|p: &str| Err(format!("{p}: no files")));
        CollisionWorld::new(source, 1, crate::LayerMask::CHARACTER_DEFAULT)
    }

    /// A flat floor: a 100 m slab whose top is at z = `top` (game units).
    fn floor(w: &mut CollisionWorld, top: f32) {
        w.insert_shape(
            SharedShape::cuboid(50.0, 50.0, 0.5),
            Vec3::new(0.0, 0.0, top - crate::units::to_game(0.5)),
        );
    }

    fn run(p: &mut Player, w: &mut CollisionWorld, input: MoveInput, seconds: f32) {
        for _ in 0..(seconds / STEP).round() as usize {
            p.step(w, &input, STEP);
        }
    }

    fn settled(mut w: CollisionWorld) -> CollisionWorld {
        assert!(w.settle(Duration::from_secs(5)));
        w
    }

    /// A floor at `bottom`, water over it up to `surface`, and a swimmer
    /// standing at `feet`.
    fn pool(bottom: f32, surface: f32, feet: Vec3) -> (CollisionWorld, Player) {
        let mut w = empty_world();
        floor(&mut w, bottom);
        w.set_water(1, Vec2::splat(-4000.0), Vec2::splat(4000.0), surface);
        let mut p = Player::new(PlayerConfig::default(), feet);
        p.set_can_swim(true);
        (settled(w), p)
    }

    fn swim(facing: Vec2, pitch: f32) -> MoveInput {
        MoveInput {
            wish: facing,
            facing,
            pitch,
            ..Default::default()
        }
    }

    #[test]
    fn in_deep_water_the_player_floats_and_swims_at_the_surface() {
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -600.0));
        run(&mut p, &mut w, MoveInput::default(), 10.0);
        assert!(p.swimming());
        assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
        // The swimming type's run, level, whether it looks a little down
        // or up.
        for pitch in [0.0, -0.2, 0.5] {
            let at = p.feet();
            run(&mut p, &mut w, swim(Vec2::X, pitch), 1.0);
            assert!((p.feet().x - at.x - 370.0).abs() < 10.0, "{}", p.feet());
            assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
        }
        // No jump.
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        run(&mut p, &mut w, jump, 0.2);
        assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
    }

    #[test]
    fn looking_down_dives_to_the_bottom_and_looking_up_comes_back() {
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -100.0));
        run(&mut p, &mut w, swim(Vec2::X, -1.2), 3.0);
        assert!(p.swimming());
        assert!(p.feet().z < -590.0 && p.feet().z > -602.0, "{}", p.feet());
        run(&mut p, &mut w, swim(Vec2::X, 1.2), 3.0);
        assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
        // Left alone under water, it comes up.
        run(&mut p, &mut w, swim(Vec2::X, -1.2), 1.0);
        run(&mut p, &mut w, MoveInput::default(), 10.0);
        assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
    }

    #[test]
    fn a_fall_into_deep_water_ends_in_it_and_shallow_water_is_walked() {
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, 800.0));
        let mut lowest = 0.0f32;
        for _ in 0..600 {
            p.step(&mut w, &MoveInput::default(), STEP);
            lowest = lowest.min(p.feet().z);
        }
        assert!(p.swimming());
        assert!(lowest > -500.0, "plunged to {lowest}");
        assert!((p.feet().z + 100.0).abs() < 1.0, "{}", p.feet());
        let (mut w, mut p) = pool(-60.0, 0.0, Vec3::new(0.0, 0.0, -59.0));
        run(&mut p, &mut w, swim(Vec2::X, 0.0), 1.0);
        assert!(!p.swimming() && p.grounded(), "{}", p.feet());
        assert!(p.feet().z < -58.0);
    }

    /// A character standing `from` over a floor at 0, let go for 5 s in
    /// steps of `dt`: the fall it tells.
    fn drop(w: &mut CollisionWorld, from: f32, dt: f32) -> Option<f32> {
        let mut p = Player::new(PlayerConfig::default(), Vec3::ZERO);
        p.stand_at(Vec3::Z * from);
        for _ in 0..(5.0 / dt) as usize {
            p.step(w, &MoveInput::default(), dt);
        }
        assert!(p.grounded() || p.swimming(), "{}", p.feet());
        let fell = p.take_fall();
        assert_eq!(p.take_fall(), None, "told once");
        fell
    }

    #[test]
    fn a_fall_is_as_high_as_it_was_whatever_the_step() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        // Wherever in its last step the ground comes.
        for i in 0..80 {
            let from = 700.0 + 3.3 * i as f32;
            for hz in [4.0, 30.0, 144.0] {
                let fell = drop(&mut w, from, 1.0 / hz).expect("a fall");
                assert!((fell - from).abs() < 6.0, "{fell} of {from} at {hz}");
            }
        }
        for hz in [30.0, 60.0, 144.0] {
            let fell = drop(&mut w, 1000.0, 1.0 / hz).expect("a fall");
            assert!((fell - 1000.0).abs() < 2.0, "{fell} at {hz}");
            assert_eq!(drop(&mut w, 40.0, 1.0 / hz), None);
        }
    }

    #[test]
    fn deep_water_breaks_a_fall_and_shallow_does_not() {
        for (surface, hurts) in [(40.0, true), (150.0, false), (600.0, false)] {
            let mut w = empty_world();
            floor(&mut w, 0.0);
            w.set_water(1, Vec2::splat(-4000.0), Vec2::splat(4000.0), surface);
            let mut w = settled(w);
            // Walking on the bottom, as the other actors do, and swimming,
            // as the player does.
            assert_eq!(drop(&mut w, 1000.0, STEP).is_some(), hurts, "{surface}");
            let mut p = Player::new(PlayerConfig::default(), Vec3::ZERO);
            p.set_can_swim(true);
            p.stand_at(Vec3::Z * 1000.0);
            run(&mut p, &mut w, MoveInput::default(), 10.0);
            assert_eq!(p.take_fall().is_some(), hurts, "swimmer, {surface}");
        }
    }

    #[test]
    fn a_jump_counts_from_its_top_and_one_put_in_the_air_counts_nothing() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::ZERO);
        // New, or teleported: in mid air (a load, a door, a script).
        for _ in 0..2 {
            p.teleport(Vec3::Z * 2000.0);
            run(&mut p, &mut w, MoveInput::default(), 5.0);
            assert_eq!(p.take_fall(), None);
        }
        // Stood once, a jump is a fall from its top.
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        p.step(&mut w, &jump, STEP);
        run(&mut p, &mut w, MoveInput::default(), 2.0);
        let fell = p.take_fall().expect("a jump's way down");
        assert!((fell - 76.0).abs() < 4.0, "{fell}");
        // A teleport drops the fall under way.
        p.stand_at(Vec3::Z * 2000.0);
        run(&mut p, &mut w, MoveInput::default(), 1.0);
        p.teleport(Vec3::Z * 10.0);
        run(&mut p, &mut w, MoveInput::default(), 1.0);
        assert_eq!(p.take_fall(), None);
    }

    /// Stairs of 20 up in 22 along, run down at a sprint.
    #[test]
    fn running_down_steep_stairs_is_no_fall() {
        for dt in [1.0 / 30.0, STEP, 1.0 / 144.0] {
            let mut w = empty_world();
            for i in 0..120 {
                let top = -20.0 * i as f32;
                let half = to_havok(11.0);
                w.insert_shape(
                    SharedShape::cuboid(half, to_havok(500.0), 0.5),
                    Vec3::new(22.0 * i as f32, 0.0, top - crate::units::to_game(0.5)),
                );
            }
            let mut w = settled(w);
            let top = Vec3::new(0.0, 0.0, 10.0);
            let mut p = Player::new(PlayerConfig::default(), top);
            run(&mut p, &mut w, MoveInput::default(), 1.0);
            p.take_fall();
            let run_down = MoveInput {
                wish: Vec2::X,
                facing: Vec2::X,
                gait: Gait::Sprint,
                ..Default::default()
            };
            for _ in 0..(4.0 / dt) as usize {
                p.step(&mut w, &run_down, dt);
            }
            assert!(p.feet().z < top.z - 1000.0, "{}", p.feet());
            assert_eq!(p.take_fall(), None, "{dt}");
        }
    }

    /// Walks in off a slope and out again, and climbs a ledge a little
    /// above the water; a high wall keeps it in.
    #[test]
    fn a_shore_and_a_low_ledge_are_climbed_out_on() {
        for (ledge, out) in [(20.0, true), (200.0, false)] {
            let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -100.0));
            let half = to_havok(1000.0);
            w.insert_shape(
                SharedShape::cuboid(half, half, to_havok(400.0)),
                Vec3::new(1300.0, 0.0, ledge - 400.0),
            );
            let mut w = settled(w);
            run(&mut p, &mut w, swim(Vec2::X, 0.0), 3.0);
            assert_eq!(!p.swimming(), out, "{ledge}: {}", p.feet());
            if out {
                assert!((p.feet().z - ledge).abs() < 2.0, "{}", p.feet());
            }
        }
        // A slope from the bottom up to the air, 20 degrees.
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(-300.0, 0.0, -100.0));
        let a = 20f32.to_radians();
        let half = Vector::new(to_havok(1500.0), to_havok(500.0), to_havok(10.0));
        let slope = SharedShape::convex_hull(
            &[-1.0f32, 1.0]
                .iter()
                .flat_map(|&x| {
                    [-1.0f32, 1.0].iter().flat_map(move |&y| {
                        [-1.0f32, 1.0].iter().map(move |&z| {
                            let (lx, lz) = (x * half.x, z * half.z);
                            Vector::new(
                                lx * a.cos() - lz * a.sin(),
                                y * half.y,
                                lx * a.sin() + lz * a.cos(),
                            )
                        })
                    })
                })
                .collect::<Vec<_>>(),
        )
        .expect("slope");
        w.insert_shape(slope, Vec3::new(800.0, 0.0, -100.0));
        let mut w = settled(w);
        run(&mut p, &mut w, swim(Vec2::X, 0.0), 6.0);
        assert!(!p.swimming() && p.grounded(), "{}", p.feet());
        assert!(p.feet().z > 0.0, "{}", p.feet());
        // And back down into the water.
        run(&mut p, &mut w, swim(-Vec2::X, 0.0), 8.0);
        assert!(p.swimming(), "{}", p.feet());
        assert!((p.feet().z + 100.0).abs() < 2.0, "{}", p.feet());
    }

    #[test]
    fn without_water_or_leave_to_swim_nobody_swims() {
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -599.0));
        p.set_can_swim(false);
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        assert!(!p.swimming() && p.grounded());
        p.set_can_swim(true);
        w.remove_water(1);
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        assert!(!p.swimming());
        // A plane that is no number is none, and a view that is none looks
        // level.
        w.set_water(1, Vec2::ZERO, Vec2::splat(100.0), f32::NAN);
        assert_eq!(w.water_surface(Vec3::ZERO), None);
        w.set_water(1, Vec2::splat(-9000.0), Vec2::splat(9000.0), 1.0e30);
        run(&mut p, &mut w, swim(Vec2::X, f32::NAN), 1.0);
        assert!(p.feet().is_finite(), "{}", p.feet());
    }

    #[test]
    fn a_push_dies_out_in_the_water_too() {
        let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -100.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        p.knock(Vec3::new(600.0, 0.0, 200.0));
        run(&mut p, &mut w, MoveInput::default(), 3.0);
        assert!(!p.knocked(), "{}", p.feet());
        assert!(p.feet().x < 600.0 && (p.feet().z + 100.0).abs() < 1.0);
    }

    /// Walls a swimmer cannot get up: a little too high, and a steep face.
    #[test]
    fn a_swimmer_does_not_creep_up_what_is_too_high_or_too_steep() {
        for tilt in [90.0f32, 70.0] {
            let (mut w, mut p) = pool(-600.0, 0.0, Vec3::new(0.0, 0.0, -100.0));
            let (s, c) = tilt.to_radians().sin_cos();
            // A slab whose face crosses the surface at x = 100.
            let points: Vec<Vector> = [-800.0f32, 800.0]
                .iter()
                .flat_map(|&up| {
                    [0.0f32, 100.0].iter().flat_map(move |&deep| {
                        [-500.0f32, 500.0].iter().map(move |&y| {
                            let at = Vec3::new(100.0 + up * c + deep * s, y, up * s - deep * c);
                            havok_point(at)
                        })
                    })
                })
                .collect();
            let slab = SharedShape::convex_hull(&points).expect("slab");
            w.insert_shape(slab, Vec3::ZERO);
            let mut w = settled(w);
            run(&mut p, &mut w, swim(Vec2::X, 0.0), 5.0);
            assert!(p.swimming() && p.feet().z < -90.0, "{tilt}: {}", p.feet());
        }
    }

    #[test]
    fn falls_and_lands_on_the_floor_without_sinking() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 300.0));
        let mut lowest = f32::MAX;
        for _ in 0..240 {
            p.step(&mut w, &MoveInput::default(), STEP);
            lowest = lowest.min(p.feet().z);
        }
        assert!(p.grounded());
        assert!(lowest > -1.0, "sank to {lowest}");
        assert!(p.feet().z < 2.0, "rests on the floor: {}", p.feet().z);
    }

    #[test]
    fn a_knock_slides_the_character_then_it_stops() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        assert!(p.grounded());
        p.knock(Vec3::new(600.0, 0.0, 200.0));
        assert!(p.knocked());
        run(&mut p, &mut w, MoveInput::default(), 2.0);
        assert!(!p.knocked(), "the slide ends");
        let x = p.feet().x;
        // Up for a moment, then 600 u/s slowing by 1200 a second: well
        // over the 150 of the slide alone, under what it flew unslowed.
        assert!(x > 150.0 && x < 600.0, "slid {x}");
        assert!(p.grounded());
        assert!(p.feet().z < 2.0);
    }

    #[test]
    fn free_fall_follows_gravity() {
        let mut w = settled(empty_world());
        let mut p = Player::new(PlayerConfig::default(), Vec3::ZERO);
        run(&mut p, &mut w, MoveInput::default(), 1.0);
        // ½ g t² after 1 s: 4.9 m.
        let fallen = -p.feet().z / crate::HAVOK_SCALE;
        assert!((fallen - 4.9).abs() < 0.05, "{fallen}");
    }

    #[test]
    fn the_default_speeds_are_the_default_movement_type_in_sped_order() {
        // `NPC_Default_MT`: the SPED floats are left, right, forward, back.
        let w = Movement::default().walk;
        assert_eq!((w.left, w.right), (80.09, 79.75));
        assert_eq!((w.forward, w.back), (80.1, 71.93));
    }

    #[test]
    fn runs_at_the_movement_speed() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        let start = p.feet();
        let input = MoveInput {
            wish: Vec2::X,
            gait: Gait::Run,
            jump: false,
            ..Default::default()
        };
        run(&mut p, &mut w, input, 1.0);
        let d = p.feet().x - start.x;
        assert!((d - 370.0).abs() < 10.0, "ran {d}");
        assert!(p.feet().z.abs() < 2.0);
    }

    #[test]
    fn gait_speeds_replace_the_walk_and_run_until_taken_back() {
        let mut p = Player::new(PlayerConfig::default(), Vec3::ZERO);
        let ahead = |p: &Player, gait| {
            p.wish_velocity(&MoveInput {
                wish: Vec2::X,
                gait,
                ..Default::default()
            })
            .x
        };
        p.set_gait_speeds(Some((Speeds::all(120.0), Speeds::all(135.0))));
        assert_eq!(ahead(&p, Gait::Walk), 120.0);
        assert_eq!(ahead(&p, Gait::Run), 135.0);
        // The sprint keeps its own.
        assert_eq!(ahead(&p, Gait::Sprint), 500.0);
        for (bad, kept) in [
            (f32::NAN, 0.0),
            (-5.0, 0.0),
            (f32::INFINITY, MAX_GAIT_SPEED),
            (1.0e30, MAX_GAIT_SPEED),
        ] {
            p.set_gait_speeds(Some((Speeds::all(bad), Speeds::all(bad))));
            assert_eq!(ahead(&p, Gait::Run), kept, "{bad}");
        }
        p.set_gait_speeds(None);
        assert_eq!(ahead(&p, Gait::Run), 370.0);
    }

    #[test]
    fn a_speed_scale_scales_the_run() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        let input = MoveInput {
            wish: Vec2::X,
            gait: Gait::Run,
            jump: false,
            ..Default::default()
        };
        for (scale, want) in [(0.5, 185.0), (0.0, 0.0), (f32::NAN, 370.0)] {
            p.set_speed_scale(scale);
            let start = p.feet();
            run(&mut p, &mut w, input, 1.0);
            let d = p.feet().x - start.x;
            assert!((d - want).abs() < want * 0.1 + 5.0, "scale {scale}: {d}");
            p.teleport(Vec3::new(0.0, 0.0, 1.0));
        }
        // Never beyond the limit, and never negative.
        p.set_speed_scale(1.0e9);
        assert_eq!(p.speed_scale, MAX_SPEED_SCALE);
        p.set_speed_scale(-3.0);
        assert_eq!(p.speed_scale, 0.0);
    }

    #[test]
    fn jumps_to_the_jump_height() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        let base = p.feet().z;
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        p.step(&mut w, &jump, STEP);
        let mut top = base;
        for _ in 0..120 {
            p.step(&mut w, &MoveInput::default(), STEP);
            top = top.max(p.feet().z);
        }
        let h = top - base;
        assert!((h - 76.0).abs() < 4.0, "jumped {h}");
        assert!(p.grounded());
    }

    /// A ramp rising along +x at `deg` degrees, starting at x = 0.
    fn ramp(w: &mut CollisionWorld, deg: f32) {
        let a = deg.to_radians();
        let len = 20.0f32; // metres along the slope
        let shape = SharedShape::cuboid(len * 0.5, 5.0, 0.25);
        let centre_along = Vector::new(a.cos(), 0.0, a.sin()) * len * 0.5;
        let down = Vector::new(-a.sin(), 0.0, a.cos()) * -0.25;
        let c = centre_along + down;
        let pose = Pose::from_parts(c, rapier3d::math::Rotation::from_rotation_y(-a));
        let col = rapier3d::prelude::ColliderBuilder::new(shape)
            .position(pose)
            .build();
        w.insert_collider_for_tests(col);
    }

    fn climb(deg: f32) -> f32 {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        ramp(&mut w, deg);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(-200.0, 0.0, 1.0));
        let input = MoveInput {
            wish: Vec2::X,
            gait: Gait::Walk,
            jump: false,
            ..Default::default()
        };
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        run(&mut p, &mut w, input, 8.0);
        p.feet().z
    }

    #[test]
    fn walks_up_gentle_slopes_but_not_steep_ones() {
        let gentle = climb(30.0);
        assert!(gentle > 150.0, "30 degrees: reached z = {gentle}");
        let steep = climb(70.0);
        assert!(steep < 40.0, "70 degrees: reached z = {steep}");
    }

    fn step_up(rise: f32) -> f32 {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        // A 2 m deep block of height `rise` starting at x = 100.
        let h = to_havok(rise) * 0.5;
        w.insert_shape(
            SharedShape::cuboid(1.0, 5.0, h),
            Vec3::new(100.0 + crate::units::to_game(1.0), 0.0, rise * 0.5),
        );
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        let input = MoveInput {
            wish: Vec2::X,
            gait: Gait::Walk,
            jump: false,
            ..Default::default()
        };
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        run(&mut p, &mut w, input, 2.5);
        p.feet().z
    }

    #[test]
    fn climbs_steps_up_to_the_step_height() {
        let z = step_up(16.0);
        assert!((z - 16.0).abs() < 3.0, "16-unit stair: z = {z}");
        let z = step_up(60.0);
        assert!(z < 5.0, "60-unit ledge blocks: z = {z}");
    }

    /// A face through `at` looking along `normal`, `slope` degrees from
    /// the ground (90: a wall).
    fn face(w: &mut CollisionWorld, at: Vec2, normal: Vec2, slope: f32) {
        use rapier3d::math::Rotation;
        let yaw = Rotation::from_rotation_z(normal.y.atan2(normal.x));
        let tilt = Rotation::from_rotation_y((slope - 90.0).to_radians());
        let half = Vector::new(1.0, 6.0, 4.0);
        let rotation = yaw * tilt;
        let centre = havok_point(at.extend(0.0)) - rotation * Vector::new(half.x, 0.0, 0.0);
        let col = rapier3d::prelude::ColliderBuilder::cuboid(half.x, half.y, half.z)
            .position(Pose::from_parts(centre, rotation))
            .build();
        w.insert_collider_for_tests(col);
    }

    /// Runs into the corner of two faces and returns, after two seconds,
    /// the length of the path walked in one more and the fastest step.
    fn corner(left: (Vec2, f32), right: (Vec2, f32), wish: Vec2) -> (f32, f32) {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        for (normal, slope) in [left, right] {
            face(&mut w, Vec2::new(0.0, 100.0), normal.normalize(), slope);
        }
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        let input = MoveInput {
            wish,
            gait: Gait::Run,
            ..Default::default()
        };
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        run(&mut p, &mut w, input, 2.0);
        let (mut path, mut fastest) = (0.0, 0.0f32);
        for _ in 0..60 {
            let from = p.feet();
            p.step(&mut w, &input, STEP);
            w.step();
            let d = (p.feet() - from).truncate().length();
            path += d;
            fastest = fastest.max(d / STEP);
        }
        (path, fastest)
    }

    #[test]
    fn a_corner_holds_the_player_still() {
        for (left, right) in [(90.0, 90.0), (84.0, 90.0), (57.0, 54.0)] {
            for wish in [Vec2::Y, Vec2::new(0.2, 1.0).normalize()] {
                let (path, fastest) = corner(
                    (Vec2::new(0.48, -0.88), left),
                    (Vec2::new(-0.75, -0.65), right),
                    wish,
                );
                assert!(
                    path < 2.0 && fastest < 5.0,
                    "{left}/{right} {wish:?}: {path} units, {fastest} units/s"
                );
            }
        }
    }

    #[test]
    fn a_jump_against_a_wall_lands_on_the_floor_with_the_key_held() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        face(&mut w, Vec2::new(0.0, 60.0), Vec2::new(0.0, -1.0), 90.0);
        let mut w = settled(w);
        for gait in [Gait::Walk, Gait::Run] {
            for fps in [30.0, 60.0, 144.0] {
                for wish in [Vec2::Y, Vec2::new(0.1, 1.0), Vec2::new(-0.2, 1.0)] {
                    let dt = 1.0 / fps;
                    let steps = |seconds: f32| (seconds * fps) as usize;
                    let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
                    let input = MoveInput {
                        wish: wish.normalize(),
                        gait,
                        ..Default::default()
                    };
                    for _ in 0..steps(2.0) {
                        p.step(&mut w, &input, dt);
                    }
                    p.step(
                        &mut w,
                        &MoveInput {
                            jump: true,
                            ..input
                        },
                        dt,
                    );
                    for _ in 0..steps(2.0) {
                        p.step(&mut w, &input, dt);
                    }
                    let held = p.feet().z;
                    assert!(p.grounded(), "{gait:?} {fps} {wish:?}");
                    for _ in 0..steps(0.5) {
                        p.step(&mut w, &MoveInput::default(), dt);
                    }
                    let rest = p.feet().z;
                    assert!(
                        (held - rest).abs() <= SHAKE_RISE && held < 2.0,
                        "{gait:?} {fps} {wish:?}: stood at {held}, rests at {rest}"
                    );
                }
            }
        }
    }

    /// How often a character that runs (or walks) at `angle` degrees from
    /// square into a wall, on ground rising along the wall by `slope`
    /// degrees, goes from standing to moving or back in three seconds, as
    /// its animations have it (from 10 units/s, until under 4).
    fn stops_and_goes(slope: f32, angle: f32, gait: Gait, hold: bool) -> usize {
        let mut w = empty_world();
        let tilt = rapier3d::math::Rotation::from_rotation_y(-slope.to_radians());
        let ground = rapier3d::prelude::ColliderBuilder::cuboid(100.0, 50.0, 0.5)
            .position(Pose::from_parts(tilt * Vector::new(0.0, 0.0, -0.5), tilt))
            .build();
        w.insert_collider_for_tests(ground);
        face(&mut w, Vec2::new(0.0, 60.0), Vec2::new(0.0, -1.0), 90.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 10.0));
        p.set_shake_hold(hold);
        run(&mut p, &mut w, MoveInput::default(), 1.0);
        let input = MoveInput {
            wish: Vec2::from_angle((90.0 - angle).to_radians()),
            gait,
            ..Default::default()
        };
        run(&mut p, &mut w, input, 2.0);
        let (mut moving, mut changes) = (true, 0);
        for _ in 0..180 {
            let from = p.feet();
            p.step(&mut w, &input, STEP);
            let speed = p.feet().distance(from) / STEP;
            if speed > 10.0 && !moving || speed < 4.0 && moving {
                moving = !moving;
                changes += 1;
            }
        }
        changes
    }

    #[test]
    fn a_slow_way_along_a_wall_on_a_slope_does_not_stutter() {
        let mut wrong = Vec::new();
        for gait in [Gait::Walk, Gait::Run] {
            for slope in [-30.0, -20.0, 0.0, 10.0, 20.0, 30.0, 40.0] {
                for angle in [10.0, 20.0, 28.0] {
                    let on = stops_and_goes(slope, angle, gait, true);
                    let off = stops_and_goes(slope, angle, gait, false);
                    if on > off + 1 {
                        wrong.push(format!(
                            "{gait:?} slope {slope} angle {angle}: {on}, {off} without"
                        ));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_slow_slide_along_a_wall_is_not_a_shake() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        face(&mut w, Vec2::new(0.0, 100.0), Vec2::new(0.0, -1.0), 90.0);
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        // Almost square on: a tenth of the speed is left along the wall.
        let input = MoveInput {
            wish: Vec2::new(0.1, 1.0).normalize(),
            gait: Gait::Run,
            ..Default::default()
        };
        run(&mut p, &mut w, input, 1.0);
        let x = p.feet().x;
        run(&mut p, &mut w, input, 1.0);
        assert!(p.feet().x - x > 25.0, "slid {}", p.feet().x - x);
    }

    /// Runs into the wedge between a wall turned 25 degrees and an actor's
    /// capsule, and returns once held there.
    fn wedged() -> (CollisionWorld, Player, MoveInput) {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let normal = Vec2::new(25f32.to_radians().sin(), -25f32.to_radians().cos());
        face(&mut w, Vec2::new(0.0, 100.0), normal, 90.0);
        let mut w = settled(w);
        // In the way of the slide along the wall.
        let along = Vec2::new(-normal.y, normal.x);
        let at = Vec2::new(0.0, 100.0) + normal * 22.0 + along * 40.0;
        w.set_actor(7, at.extend(0.0), 22.0, 128.0);
        w.step();
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        let input = MoveInput {
            wish: Vec2::Y,
            gait: Gait::Run,
            ..Default::default()
        };
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        run(&mut p, &mut w, input, 2.0);
        let feet = p.feet();
        run(&mut p, &mut w, input, 1.0);
        assert!(p.held() && p.feet() == feet, "{feet} {}", p.feet());
        assert!(p.grounded() && p.vertical_speed() == 0.0);
        (w, p, input)
    }

    #[test]
    fn a_held_player_walks_on_when_the_obstacle_leaves() {
        let (mut w, mut p, input) = wedged();
        w.remove_actor(7);
        w.step();
        let from = p.feet();
        run(&mut p, &mut w, input, 1.0);
        let d = p.feet().distance(from);
        assert!(d > 100.0, "walked {d}");
    }

    #[test]
    fn squeezing_releases_a_held_player() {
        let (mut w, mut p, input) = wedged();
        let from = p.feet();
        // Told every step, as the AI does.
        for _ in 0..60 {
            p.set_squeeze(true);
            p.step(&mut w, &input, STEP);
        }
        let d = p.feet().distance(from);
        assert!(d > 100.0, "walked {d}");
    }

    #[test]
    fn a_teleport_forgets_the_shake_and_a_held_player_can_jump() {
        let (mut w, mut p, input) = wedged();
        let base = p.feet().z;
        let jump = MoveInput {
            jump: true,
            ..input
        };
        p.step(&mut w, &jump, STEP);
        assert!(!p.grounded() && p.feet().z > base, "{}", p.feet());
        let (_, mut p, _) = wedged();
        p.teleport(Vec3::new(500.0, -500.0, 1.0));
        assert!(!p.held() && !p.grounded());
    }

    #[test]
    fn a_slow_walk_is_never_held_and_a_wall_holds_at_any_frame_rate() {
        for dt in [1.0 / 30.0, 1.0 / 144.0] {
            let mut w = empty_world();
            floor(&mut w, 0.0);
            let mut w = settled(w);
            let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
            run(&mut p, &mut w, MoveInput::default(), 0.3);
            p.set_speed_scale(0.02);
            let slow = east(Gait::Walk);
            let from = p.feet().x;
            for _ in 0..(20.0 / dt) as usize {
                p.step(&mut w, &slow, dt);
                assert!(!p.held());
            }
            assert!(p.feet().x - from > 25.0, "walked {}", p.feet().x - from);
        }
        for dt in [1.0 / 30.0, 1.0 / 144.0] {
            let mut w = empty_world();
            floor(&mut w, 0.0);
            face(&mut w, Vec2::new(0.0, 100.0), Vec2::new(0.0, -1.0), 90.0);
            let mut w = settled(w);
            let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
            run(&mut p, &mut w, MoveInput::default(), 0.3);
            let into = MoveInput {
                wish: Vec2::Y,
                ..Default::default()
            };
            let mut t = 0.0;
            while !p.held() {
                p.step(&mut w, &into, dt);
                t += dt;
                assert!(t < 2.0, "never held at {dt}");
            }
            // The way to the wall, no shaking first.
            assert!(t < 0.35, "held after {t} s at {dt}");
        }
    }

    #[test]
    fn walls_stop_and_slide() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        // Wall across x = 100.
        w.insert_shape(
            SharedShape::cuboid(0.5, 50.0, 5.0),
            Vec3::new(100.0 + crate::units::to_game(0.5), 0.0, 300.0),
        );
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        let input = MoveInput {
            wish: Vec2::new(1.0, 1.0).normalize(),
            gait: Gait::Run,
            jump: false,
            ..Default::default()
        };
        run(&mut p, &mut w, input, 1.0);
        assert!(p.feet().x < 100.0 - 20.0, "{}", p.feet());
        assert!(p.feet().y > 100.0, "slides along: {}", p.feet());
    }

    #[test]
    fn hold_keeps_the_player_still() {
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 50.0));
        for _ in 0..30 {
            p.hold();
        }
        assert_eq!(p.feet(), Vec3::new(0.0, 0.0, 50.0));
        assert_eq!(p.feet_at(0.5), p.feet());
    }

    #[test]
    fn a_shove_moves_the_capsule_until_it_hits_a_wall() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        // A wall 100 units ahead along +x.
        w.insert_shape(
            SharedShape::cuboid(0.5, 50.0, 50.0),
            Vec3::new(100.0 + crate::units::to_game(0.5), 0.0, 0.0),
        );
        let mut w = settled(w);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        let start = p.feet();
        let drawn = p.feet_at(0.0);
        p.shove(&mut w, Vec3::new(40.0, 0.0, 0.0), STEP);
        assert!(
            ((p.feet() - start).truncate() - Vec2::new(40.0, 0.0)).length() < 1.0,
            "{:?}",
            p.feet() - start
        );
        assert!(
            ((p.feet_at(0.0) - drawn) - (p.feet() - start)).length() < 1e-3,
            "not smeared between steps"
        );
        for _ in 0..10 {
            p.shove(&mut w, Vec3::new(40.0, 0.0, 0.0), STEP);
        }
        assert!(p.feet().x < 100.0, "through the wall: {:?}", p.feet());
        assert!(p.feet().x > 60.0, "{:?}", p.feet());
    }

    /// Runs on a floor facing `facing`, wishing `wish`, for a second and
    /// returns how far the feet went (game units, x then y).
    fn run_a_second(movement: Movement, gait: Gait, facing: Vec2, wish: Vec2) -> Vec2 {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let cfg = PlayerConfig {
            movement,
            ..PlayerConfig::default()
        };
        let mut p = Player::new(cfg, Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.5);
        let start = p.feet();
        let input = MoveInput {
            wish,
            facing,
            gait,
            ..Default::default()
        };
        run(&mut p, &mut w, input, 1.0);
        (p.feet() - start).truncate()
    }

    #[test]
    fn backing_up_and_strafing_use_their_own_speeds() {
        let m = Movement {
            run: Speeds {
                forward: 370.0,
                back: 205.0,
                left: 150.0,
                right: 100.0,
            },
            ..Movement::default()
        };
        let go = |facing, wish| run_a_second(m, Gait::Run, facing, wish);
        let near = |v: Vec2, want: Vec2| (v - want).length() < 8.0;
        // Facing +x: back is -x, right is -y, left is +y.
        assert!(near(go(Vec2::X, Vec2::X), Vec2::new(370.0, 0.0)));
        assert!(near(go(Vec2::X, -Vec2::X), Vec2::new(-205.0, 0.0)));
        assert!(near(go(Vec2::X, -Vec2::Y), Vec2::new(0.0, -100.0)));
        assert!(near(go(Vec2::X, Vec2::Y), Vec2::new(0.0, 150.0)));
        // Facing +y: forward is +y, right is +x.
        assert!(near(go(Vec2::Y, Vec2::X), Vec2::new(100.0, 0.0)));
        assert!(near(go(Vec2::Y, -Vec2::Y), Vec2::new(0.0, -205.0)));
        // A diagonal moves along each axis at that axis' speed.
        let d = go(Vec2::X, Vec2::new(-1.0, 1.0).normalize());
        assert!(d.x < 0.0 && d.y > 0.0, "{d}");
        assert!(d.x.abs() < 205.0 && d.y < 150.0, "{d}");
    }

    #[test]
    fn without_a_facing_the_wish_is_forward() {
        let d = run_a_second(Movement::default(), Gait::Run, Vec2::ZERO, -Vec2::X);
        assert!((d.x + 370.0).abs() < 8.0, "{d}");
    }

    #[test]
    fn sprinting_backwards_uses_the_sprint_speed() {
        let d = run_a_second(Movement::default(), Gait::Sprint, Vec2::X, -Vec2::X);
        assert!((d.x + 270.84).abs() < 12.0, "{d}");
        let d = run_a_second(Movement::default(), Gait::Walk, Vec2::X, -Vec2::X);
        assert!((d.x + 71.93).abs() < 3.0, "{d}");
    }

    /// A 0.5 m cube of 5 kg on the clutter layer.
    fn clutter_source() -> crate::loader::ModelSource {
        use crate::testutil::{Body, NifWriter};
        std::sync::Arc::new(|p: &str| {
            if p != "meshes/clutter.nif" {
                return Err(format!("{p}: not found"));
            }
            let mut w = NifWriter::new();
            w.node(&[], 1, [0.0; 3], 1.0);
            w.collision_object(0, 2);
            w.block("bhkRigidBody", Body::new(3, 4, 5.0, 1).bytes());
            w.box_shape([0.25, 0.25, 0.25], 0.0);
            Ok(w.bytes())
        })
    }

    #[test]
    fn walking_into_clutter_pushes_it() {
        let mut w = CollisionWorld::new(clutter_source(), 1, crate::LayerMask::CHARACTER_DEFAULT);
        floor(&mut w, 0.0);
        w.add_reference(
            4,
            "meshes/clutter.nif",
            glam::Mat4::from_translation(Vec3::new(100.0, 0.0, 20.0)),
        );
        let mut w = settled(w);
        // A world with bodies shows its new colliders to queries after
        // its next step.
        w.step();
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 1.0);
        let input = MoveInput {
            wish: Vec2::X,
            gait: Gait::Run,
            ..Default::default()
        };
        for _ in 0..90 {
            p.step(&mut w, &input, STEP);
            w.step();
        }
        let moved = w
            .take_pose_updates(1.0)
            .into_iter()
            .find(|u| u.key == 4)
            .unwrap();
        assert!(
            moved.position.x > 100.0 + 60.0,
            "pushed to {}",
            moved.position
        );
        assert!(moved.position.y.abs() < 30.0, "{}", moved.position);
        // The player is behind it, not through it.
        assert!(
            p.feet().x < moved.position.x,
            "{} {}",
            p.feet(),
            moved.position
        );
    }

    fn east(gait: Gait) -> MoveInput {
        MoveInput {
            wish: Vec2::X,
            gait,
            ..Default::default()
        }
    }

    /// A floor and an actor's capsule standing at x = 200.
    fn world_with_actor() -> CollisionWorld {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        w.set_actor(7, Vec3::new(200.0, 0.0, 0.0), 22.0, 128.0);
        w
    }

    /// Steps `p` for `seconds` and returns how close (horizontally) its
    /// feet came to `other`.
    fn closest(
        p: &mut Player,
        w: &mut CollisionWorld,
        input: MoveInput,
        seconds: f32,
        other: Vec3,
    ) -> f32 {
        let mut near = f32::MAX;
        for _ in 0..(seconds / STEP).round() as usize {
            p.step(w, &input, STEP);
            near = near.min((p.feet() - other).truncate().length());
        }
        near
    }

    #[test]
    fn the_player_does_not_walk_through_an_actor() {
        let mut w = world_with_actor();
        let actor = Vec3::new(200.0, 0.0, 0.0);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        let near = closest(&mut p, &mut w, east(Gait::Run), 2.0, actor);
        // Two radii apart at least: it goes round, never through.
        assert!(near > 2.0 * 22.0 - 2.0, "came within {near}");
        assert!(p.feet().z.abs() < 2.0, "not on top of it: {}", p.feet());
        // Once it goes, the way is free.
        w.remove_actor(7);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        let near = closest(&mut p, &mut w, east(Gait::Run), 2.0, actor);
        assert!(near < 5.0, "walks through where it stood: {near}");
    }

    /// A cow (half extents 26 x 90 x 50) at x = 300 facing `yaw`, with
    /// its hull.
    fn world_with_cow(yaw: f32) -> CollisionWorld {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let (center, half) = (Vec3::new(0.0, 0.0, 50.0), Vec3::new(26.0, 90.0, 50.0));
        w.set_actor(7, Vec3::new(300.0, 0.0, 0.0), 26.0, 100.0);
        let hull = crate::Hull::lying(center, half).map(std::sync::Arc::new);
        w.set_actor_hull(7, hull, yaw);
        w
    }

    /// How close the player, running east, comes to the cow's middle.
    fn walks_at_cow(w: &mut CollisionWorld, y: f32) -> (f32, Vec3) {
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, y, 1.0));
        run(&mut p, w, MoveInput::default(), 0.3);
        let near = closest(&mut p, w, east(Gait::Walk), 6.0, Vec3::new(300.0, 0.0, 0.0));
        (near, p.feet())
    }

    #[test]
    fn the_player_stops_at_a_creatures_flank_head_and_rump() {
        // Facing east: the rump is met first, 90 from its middle.
        for (yaw, side) in [(0.0, "rump"), (std::f32::consts::PI, "head")] {
            let mut w = world_with_cow(yaw);
            let (near, _) = walks_at_cow(&mut w, 0.0);
            assert!((near - (90.0 + 22.0)).abs() < 6.0, "{side}: {near}");
        }
        // Across the way: at its flank, 26.
        let mut w = world_with_cow(std::f32::consts::FRAC_PI_2);
        let (near, _) = walks_at_cow(&mut w, 0.0);
        assert!((near - (26.0 + 22.0)).abs() < 6.0, "flank: {near}");
        // Its hind end, well past the capsule, is in the way too: the
        // player goes round it (90 from the middle, and its own 22).
        let (_, at) = walks_at_cow(&mut w, -70.0);
        assert!(at.y < -100.0, "walked through the rump: {at}");
        // Turned along the way, that line is free.
        w.turn_actor(7, 0.0);
        let (_, at) = walks_at_cow(&mut w, -70.0);
        assert!(at.x > 400.0 && (at.y + 70.0).abs() < 2.0, "{at}");
        // Moved, the hull goes along; taken out, it is gone.
        w.move_actor(7, Vec3::new(300.0, 500.0, 0.0));
        assert!(walks_at_cow(&mut w, 0.0).1.x > 400.0);
        w.remove_actor(7);
        assert!(w.actor_hull(7).is_none());
    }

    /// A creature that turns its rump into the player pushes it through
    /// no wall, and the player can still walk off.
    #[test]
    fn a_creature_turning_on_the_spot_pushes_nobody_through_a_wall() {
        let mut w = world_with_cow(std::f32::consts::FRAC_PI_2);
        // A wall whose face is at x = 225, the player between it and the
        // cow, whose length reaches 15 past that face.
        w.insert_shape(
            SharedShape::cuboid(0.5, 50.0, 5.0),
            Vec3::new(225.0 - crate::units::to_game(0.5), 0.0, 300.0),
        );
        let mut w = settled(w);
        let start = Vec3::new(225.0 + 25.0, -60.0, 1.0);
        let mut p = Player::new(PlayerConfig::default(), start);
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        for k in 0..=360 {
            w.turn_actor(7, std::f32::consts::FRAC_PI_2 - k as f32 * 0.0175);
            p.step(&mut w, &MoveInput::default(), STEP);
            assert!(p.feet().x > 225.0, "through the wall at {k}: {}", p.feet());
        }
        let south = MoveInput {
            wish: -Vec2::Y,
            ..east(Gait::Run)
        };
        run(&mut p, &mut w, south, 1.0);
        assert!(p.feet().y < -150.0 && p.feet().x > 225.0, "{}", p.feet());
    }

    #[test]
    fn a_character_is_not_blocked_by_its_own_capsule_and_carries_it() {
        let mut w = world_with_actor();
        let mut p =
            Player::new(PlayerConfig::default(), Vec3::new(200.0, 0.0, 1.0)).with_capsule(7);
        run(&mut p, &mut w, MoveInput::default(), 0.3);
        run(&mut p, &mut w, east(Gait::Run), 1.0);
        assert!(p.feet().x > 500.0, "{}", p.feet());
        // Its capsule followed: another character keeps out of it.
        let at = w.actor_feet(7).expect("capsule");
        assert!((at - p.feet()).length() < 1.0, "{at} {}", p.feet());
        let mut q = Player::new(PlayerConfig::default(), Vec3::new(300.0, 0.0, 1.0));
        run(&mut q, &mut w, MoveInput::default(), 0.3);
        let near = closest(&mut q, &mut w, east(Gait::Run), 1.5, at);
        assert!(near > 2.0 * 22.0 - 2.0, "came within {near}");
    }

    #[test]
    fn two_characters_walking_into_each_other_stop_and_slide() {
        let mut w = empty_world();
        floor(&mut w, 0.0);
        let mut w = settled(w);
        let cfg = PlayerConfig::default();
        let mut a = Player::new(cfg, Vec3::new(0.0, 0.0, 1.0)).with_capsule(1);
        let mut b = Player::new(cfg, Vec3::new(400.0, 10.0, 1.0)).with_capsule(2);
        w.set_actor(1, a.feet(), cfg.radius, cfg.height);
        w.set_actor(2, b.feet(), cfg.radius, cfg.height);
        let west = MoveInput {
            wish: -Vec2::X,
            gait: Gait::Walk,
            ..Default::default()
        };
        for _ in 0..(6.0 / STEP) as usize {
            a.step(&mut w, &east(Gait::Walk), STEP);
            b.step(&mut w, &west, STEP);
        }
        let gap = (a.feet() - b.feet()).truncate().length();
        assert!(gap > 2.0 * cfg.radius - 2.0, "never overlap: {gap}");
        // Off-centre, they slide past one another instead of sticking.
        assert!(a.feet().x > b.feet().x, "{} {}", a.feet(), b.feet());
    }

    #[test]
    fn ground_queries_and_triggers_ignore_actor_capsules() {
        let mut w = world_with_actor();
        let g = w.ground_below(Vec3::new(200.0, 0.0, 300.0), 600.0);
        assert!(g.is_some_and(|z| z.abs() < 1.0), "{g:?}");
        assert_eq!(w.stats().actors, 1);
        w.set_actor(7, Vec3::new(500.0, 0.0, 0.0), 30.0, 100.0);
        assert_eq!(w.stats().actors, 1, "moved, not added");
        assert_eq!(w.actor_feet(7), Some(Vec3::new(500.0, 0.0, 0.0)));
        assert!(!w.move_actor(8, Vec3::ZERO), "no capsule to move");
    }
}
