//! Archery: the draw, the damage of a shot, and arrows in flight.
//!
//! From UESP (Skyrim:Archery, Skyrim:Bow) and the records:
//!
//! - A full draw takes `0.4 s + 1.66 s / bow speed` ([`full_draw_time`]):
//!   0.4 s to nock the arrow, the rest to pull.
//! - A shot does `(bow damage + arrow damage) × (1 + Archery / 200)` at
//!   full draw ([`shot_damage`]); armor, blocks and difficulty apply as to
//!   any hit.
//! - An arrow flies as its `PROJ` says: `speed` units a second at full
//!   draw, falling by `gravity` times the world's gravity, for at most
//!   `range` units ([`Arrow`]).
//! - Crossbows shoot bolts, always at full power.
//!
//! TODO(unverified): how a partial draw scales. Here the power grows
//! linearly from [`MIN_DRAW_POWER`] once the arrow is nocked to 1 at full
//! draw, and scales both the damage and the arrow's speed.
//! TODO(unverified): the world's gravity on projectiles is taken as
//! Havok's 9.8 m/s² in game units.

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_world::actors::ProjectileInfo;

/// Seconds to nock an arrow.
pub const NOCK_TIME: f32 = 0.4;
/// Seconds to pull a bow of speed 1 from nocked to full draw.
pub const PULL_TIME: f32 = 1.66;
/// Power of a shot loosed as soon as the arrow is nocked.
pub const MIN_DRAW_POWER: f32 = 0.35;
/// The world's gravity in units a second squared.
pub const WORLD_GRAVITY: f32 = sky_physics::world::GRAVITY * sky_physics::HAVOK_SCALE;
/// Speed of a projectile whose record gives none.
pub const DEFAULT_ARROW_SPEED: f32 = 3600.0;
/// Gravity share of a projectile whose record gives none.
pub const DEFAULT_ARROW_GRAVITY: f32 = 0.35;
/// Seconds an arrow flies at most, whatever its record says.
pub const MAX_FLIGHT: f32 = 10.0;
/// The model of an arrow whose records name none.
pub const DEFAULT_ARROW_MODEL: &str = "meshes/weapons/iron/ironarrowflight.nif";

/// Seconds from starting to draw a bow of `speed` to full draw.
pub fn full_draw_time(speed: f32) -> f32 {
    NOCK_TIME + PULL_TIME / speed.max(0.05)
}

/// Power (0..=1) of a shot loosed `held` seconds into the draw of a bow of
/// `speed`; None before the arrow is nocked.
pub fn draw_power(held: f32, speed: f32) -> Option<f32> {
    if held.is_nan() || held < NOCK_TIME {
        return None;
    }
    let pull = PULL_TIME / speed.max(0.05);
    let t = ((held - NOCK_TIME) / pull).clamp(0.0, 1.0);
    Some(MIN_DRAW_POWER + (1.0 - MIN_DRAW_POWER) * t)
}

/// Damage of a shot before armor: `(bow + arrow) ×`
/// [`crate::combat::skill_damage`] over the shooter's `range`, scaled by
/// the draw `power`.
pub fn shot_damage(bow: f32, arrow: f32, skill: f32, power: f32, range: (f32, f32)) -> f32 {
    (bow + arrow).max(0.0) * crate::combat::skill_damage(skill, range) * power.clamp(0.0, 1.0)
}

/// How a projectile flies, from its `PROJ` (defaults for what it lacks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    /// Units a second at full power.
    pub speed: f32,
    /// Units a second squared, downward.
    pub gravity: f32,
    /// Units it flies at most.
    pub range: f32,
    /// Seconds it flies at most.
    pub lifetime: f32,
    pub radius: f32,
}

impl Default for Flight {
    fn default() -> Self {
        Flight::of(None)
    }
}

impl Flight {
    pub fn of(p: Option<&ProjectileInfo>) -> Flight {
        let ok = |x: f32| x.is_finite() && x > 0.0;
        let speed = p
            .map(|p| p.speed)
            .filter(|s| ok(*s))
            .unwrap_or(DEFAULT_ARROW_SPEED);
        let share = p
            .map(|p| p.gravity)
            .filter(|g| g.is_finite() && *g >= 0.0)
            .unwrap_or(DEFAULT_ARROW_GRAVITY);
        Flight {
            speed,
            gravity: share * WORLD_GRAVITY,
            range: p.map(|p| p.range).filter(|r| ok(*r)).unwrap_or(f32::MAX),
            lifetime: p
                .map(|p| p.lifetime)
                .filter(|l| ok(*l))
                .unwrap_or(MAX_FLIGHT)
                .min(MAX_FLIGHT),
            radius: p
                .map(|p| p.collision_radius)
                .filter(|r| ok(*r))
                .unwrap_or(0.0)
                .min(32.0),
        }
    }
}

/// How far along the ray from `origin` (along the unit `dir`) it passes
/// within `near` of the segment from `a` to `b`; None when it does not.
pub fn ray_passes(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, near: f32) -> Option<f32> {
    // The segment is short: its points are tried every few units.
    const STEPS: u8 = 12;
    let along = (0..=STEPS).filter_map(|i| {
        let p = a.lerp(b, f32::from(i) / f32::from(STEPS));
        let t = (p - origin).dot(dir);
        (t >= 0.0 && (origin + dir * t).distance(p) <= near).then_some(t)
    });
    along.min_by(f32::total_cmp)
}

/// An arrow or bolt in flight, or stuck where it landed.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrow {
    /// Its key for the renderer.
    pub id: u64,
    pub shooter: GlobalFormId,
    /// The bow (`WEAP`).
    pub weapon: Option<GlobalFormId>,
    /// The `AMMO`.
    pub ammo: GlobalFormId,
    /// Normalised model in flight.
    pub model: String,
    pub position: Vec3,
    pub velocity: Vec3,
    pub flight: Flight,
    /// Damage before armor.
    pub raw: f32,
    /// Seconds and units flown.
    pub age: f32,
    pub flown: f32,
    /// Seconds it has been stuck in the world; None in flight.
    pub stuck: Option<f32>,
    /// The spell it carries: not an arrow but a spell's missile (`ammo`
    /// is then the spell).
    pub spell: Option<std::sync::Arc<sky_runtime::magic::MagicItem>>,
    /// Fired by an object (`shooter`), not by someone.
    pub trap: Option<TrapShot>,
    /// The `EXPL` it sets off where it lands (its `PROJ`'s).
    pub burst: Option<GlobalFormId>,
    /// Loosed because a package said so, not in a fight.
    pub order: Option<ByOrder>,
}

/// What a package's shot or blow is for (`UseWeapon`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ByOrder {
    pub target: Option<GlobalFormId>,
    /// Where the target was.
    pub at: Vec3,
    /// It hurts nobody.
    pub harmless: bool,
    /// The target is hit whatever it meets.
    pub sure: bool,
    /// Whoever it hits does not take it for a fight.
    pub quiet: bool,
}

impl ByOrder {
    /// Whether it goes by `actor` without a touch.
    pub fn passes(&self, actor: GlobalFormId) -> bool {
        (self.harmless || self.sure) && self.target != Some(actor)
    }
}

/// What an object's shot carries to whom it hits.
#[derive(Debug, Clone, PartialEq)]
pub struct TrapShot {
    pub enchantment: Option<std::sync::Arc<sky_runtime::magic::MagicItem>>,
}

impl Arrow {
    /// Unit direction it points along.
    pub fn direction(&self) -> Vec3 {
        self.velocity.normalize_or(Vec3::X)
    }

    /// Whether its flight is over (too far or too long).
    pub fn spent(&self) -> bool {
        self.age >= self.flight.lifetime || self.flown >= self.flight.range
    }

    /// Flies `dt` seconds; returns the segment it covered. Exact for
    /// constant gravity: the position uses the mean of the speeds at both
    /// ends.
    pub fn step(&mut self, dt: f32) -> (Vec3, Vec3) {
        let from = self.position;
        let before = self.velocity;
        self.velocity.z -= self.flight.gravity * dt;
        self.position += (before + self.velocity) * 0.5 * dt;
        self.age += dt;
        self.flown += from.distance(self.position);
        (from, self.position)
    }
}

/// Where along the segment `a..b` (0..=1) it first enters the upright
/// cylinder of `radius` standing on `feet` up to `height`.
pub fn segment_hits_cylinder(
    a: Vec3,
    b: Vec3,
    feet: Vec3,
    radius: f32,
    height: f32,
) -> Option<f32> {
    let inside = |p: Vec3| {
        p.z >= feet.z && p.z <= feet.z + height && p.truncate().distance(feet.truncate()) <= radius
    };
    if inside(a) {
        return Some(0.0);
    }
    let d = b - a;
    let o = (a - feet).truncate();
    let dir = d.truncate();
    let mut hits = [None, None];
    // The side: a circle in the plane.
    let qa = dir.length_squared();
    if qa > 1e-9 {
        let qb = 2.0 * o.dot(dir);
        let qc = o.length_squared() - radius * radius;
        let disc = qb * qb - 4.0 * qa * qc;
        if disc >= 0.0 {
            let t = (-qb - disc.sqrt()) / (2.0 * qa);
            let z = a.z + d.z * t;
            if (0.0..=1.0).contains(&t) && z >= feet.z && z <= feet.z + height {
                hits[0] = Some(t);
            }
        }
    }
    // The top and bottom discs.
    if d.z.abs() > 1e-9 {
        let cap = if d.z < 0.0 { feet.z + height } else { feet.z };
        let t = (cap - a.z) / d.z;
        let at: Vec2 = o + dir * t;
        if (0.0..=1.0).contains(&t) && at.length() <= radius {
            hits[1] = Some(t);
        }
    }
    hits.into_iter().flatten().min_by(f32::total_cmp)
}

/// The direction to loose a projectile of `speed` under `gravity` from
/// `from` so that it lands at `to` (the flatter of the two arcs); the
/// highest reach (45°) toward it when it is out of range.
pub fn aim(from: Vec3, to: Vec3, speed: f32, gravity: f32) -> Vec3 {
    let d = to - from;
    let flat = d.truncate();
    let x = flat.length();
    if x < 1e-3 || speed <= 0.0 {
        return d.normalize_or(Vec3::X);
    }
    let along = flat / x;
    if gravity <= 1e-6 {
        return d.normalize_or(Vec3::X);
    }
    let v2 = speed * speed;
    let disc = v2 * v2 - gravity * (gravity * x * x + 2.0 * d.z * v2);
    let tan = if disc >= 0.0 {
        (v2 - disc.sqrt()) / (gravity * x)
    } else {
        1.0
    };
    let pitch = tan.atan();
    (along * pitch.cos()).extend(pitch.sin())
}

/// `dir` turned by up to `spread` radians, by two numbers in 0..1.
pub fn spread(dir: Vec3, spread: f32, r1: f32, r2: f32) -> Vec3 {
    let dir = dir.normalize_or(Vec3::X);
    if spread <= 0.0 {
        return dir;
    }
    let side = dir.cross(Vec3::Z).normalize_or(Vec3::Y);
    let up = side.cross(dir);
    let angle = spread * r1.clamp(0.0, 1.0).sqrt();
    let around = std::f32::consts::TAU * r2;
    (dir * angle.cos() + (side * around.cos() + up * around.sin()) * angle.sin()).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_draw_takes_longer_with_a_slower_bow() {
        // UESP: 0.4 s + 1.66 s / speed. Long bow (1.0), Daedric (0.5).
        assert!((full_draw_time(1.0) - 2.06).abs() < 1e-5);
        assert!((full_draw_time(0.5) - 3.72).abs() < 1e-5);
        // A broken record does not hang the draw.
        assert!(full_draw_time(0.0).is_finite());
    }

    #[test]
    fn power_grows_from_the_nock_to_the_full_draw() {
        assert_eq!(draw_power(0.0, 1.0), None);
        assert_eq!(draw_power(0.39, 1.0), None);
        assert_eq!(draw_power(f32::NAN, 1.0), None);
        assert_eq!(draw_power(NOCK_TIME, 1.0), Some(MIN_DRAW_POWER));
        let half = draw_power(NOCK_TIME + PULL_TIME / 2.0, 1.0).unwrap();
        assert!((half - (MIN_DRAW_POWER + 1.0) / 2.0).abs() < 1e-5);
        assert_eq!(draw_power(2.06, 1.0), Some(1.0));
        assert_eq!(draw_power(60.0, 1.0), Some(1.0));
        // A slower bow is not yet full at the same time.
        assert!(draw_power(2.06, 0.5).unwrap() < 1.0);
        assert_eq!(draw_power(full_draw_time(0.5), 0.5), Some(1.0));
    }

    #[test]
    fn a_shot_adds_bow_and_arrow_and_scales_with_skill_and_draw() {
        // Hunting bow (7) and iron arrows (8) at Archery 20: 15 × 1.1.
        let pc = crate::combat::PLAYER_DAMAGE_SKILL;
        assert!((shot_damage(7.0, 8.0, 20.0, 1.0, pc) - 16.5).abs() < 1e-5);
        assert!((shot_damage(7.0, 8.0, 20.0, 0.5, pc) - 8.25).abs() < 1e-5);
        assert_eq!(shot_damage(7.0, 8.0, 0.0, 7.0, pc), 15.0, "power caps at 1");
        let npc = crate::combat::DAMAGE_SKILL;
        assert!((shot_damage(7.0, 8.0, 50.0, 1.0, npc) - 30.0).abs() < 1e-5);
    }

    fn arrow(velocity: Vec3, flight: Flight) -> Arrow {
        Arrow {
            id: 1,
            shooter: GlobalFormId(1),
            weapon: None,
            ammo: GlobalFormId(2),
            model: String::new(),
            position: Vec3::ZERO,
            velocity,
            flight,
            raw: 10.0,
            age: 0.0,
            flown: 0.0,
            stuck: None,
            burst: None,
            order: None,
            spell: None,
            trap: None,
        }
    }

    #[test]
    fn the_record_sets_speed_gravity_and_range() {
        let p = ProjectileInfo {
            speed: 3600.0,
            gravity: 0.35,
            range: 120_000.0,
            lifetime: 0.0,
            ..ProjectileInfo::default()
        };
        let f = Flight::of(Some(&p));
        assert_eq!(f.speed, 3600.0);
        assert!((f.gravity - 0.35 * 9.8 * 69.99125).abs() < 1e-2);
        assert_eq!((f.range, f.lifetime), (120_000.0, MAX_FLIGHT));
        // Nonsense in a record falls back.
        let bad = ProjectileInfo {
            speed: f32::NAN,
            gravity: -1.0,
            range: 0.0,
            lifetime: 1e9,
            collision_radius: 1e9,
            ..ProjectileInfo::default()
        };
        let f = Flight::of(Some(&bad));
        assert_eq!(f.speed, DEFAULT_ARROW_SPEED);
        assert_eq!(f.gravity, DEFAULT_ARROW_GRAVITY * WORLD_GRAVITY);
        assert_eq!(
            (f.range, f.lifetime, f.radius),
            (f32::MAX, MAX_FLIGHT, 32.0)
        );
        assert_eq!(Flight::of(None), Flight::default());
    }

    #[test]
    fn an_arrow_flies_a_parabola_whatever_the_frame_rate() {
        let flight = Flight {
            speed: 3600.0,
            gravity: 240.0,
            range: 5000.0,
            lifetime: 8.0,
            radius: 0.0,
        };
        // One second, level: 3600 units out, 120 units down.
        for steps in [1usize, 60, 600] {
            let mut a = arrow(Vec3::X * 3600.0, flight);
            for _ in 0..steps {
                a.step(1.0 / steps as f32);
            }
            assert!((a.position.x - 3600.0).abs() < 0.5, "{steps}");
            assert!(
                (a.position.z + 120.0).abs() < 0.5,
                "{steps}: {}",
                a.position.z
            );
            assert!((a.velocity.z + 240.0).abs() < 0.1);
            assert!(!a.spent());
        }
        // Past its range it is spent.
        let mut a = arrow(Vec3::X * 3600.0, flight);
        a.step(1.5);
        assert!(a.spent());
        // And past its lifetime.
        let mut a = arrow(Vec3::X, flight);
        a.step(8.5);
        assert!(a.spent());
    }

    #[test]
    fn segments_hit_a_standing_cylinder_from_the_side_and_from_above() {
        let feet = Vec3::new(100.0, 0.0, 0.0);
        let hit = |a, b| segment_hits_cylinder(a, b, feet, 20.0, 120.0);
        // Chest height, straight on: enters at x = 80.
        let t = hit(Vec3::new(0.0, 0.0, 60.0), Vec3::new(200.0, 0.0, 60.0)).unwrap();
        assert!((t - 0.4).abs() < 1e-5);
        // Over the head, under the feet, past the side, short of it.
        assert!(hit(Vec3::new(0.0, 0.0, 130.0), Vec3::new(200.0, 0.0, 130.0)).is_none());
        assert!(hit(Vec3::new(0.0, 0.0, -5.0), Vec3::new(200.0, 0.0, -5.0)).is_none());
        assert!(hit(Vec3::new(0.0, 25.0, 60.0), Vec3::new(200.0, 25.0, 60.0)).is_none());
        assert!(hit(Vec3::new(0.0, 0.0, 60.0), Vec3::new(70.0, 0.0, 60.0)).is_none());
        // Dropping onto the head.
        let t = hit(Vec3::new(100.0, 5.0, 220.0), Vec3::new(100.0, 5.0, 20.0)).unwrap();
        assert!((t - 0.5).abs() < 1e-5);
        // Starting inside.
        assert_eq!(
            hit(Vec3::new(100.0, 0.0, 60.0), Vec3::new(500.0, 0.0, 60.0)),
            Some(0.0)
        );
    }

    #[test]
    fn aiming_allows_for_the_drop() {
        let (speed, g) = (3600.0, 240.0);
        let from = Vec3::new(0.0, 0.0, 100.0);
        for to in [
            Vec3::new(2000.0, 0.0, 100.0),
            Vec3::new(1500.0, 800.0, 400.0),
            Vec3::new(300.0, -200.0, -50.0),
        ] {
            let dir = aim(from, to, speed, g);
            assert!((dir.length() - 1.0).abs() < 1e-4);
            let flight = Flight {
                speed,
                gravity: g,
                range: f32::MAX,
                lifetime: 10.0,
                radius: 0.0,
            };
            let mut a = arrow(dir * speed, flight);
            a.position = from;
            let mut nearest = f32::MAX;
            for _ in 0..2000 {
                a.step(0.001);
                nearest = nearest.min(a.position.distance(to));
            }
            assert!(nearest < 4.0, "{to}: missed by {nearest}");
        }
        // Without gravity: straight at it. Out of range: up at 45°.
        let d = aim(Vec3::ZERO, Vec3::new(3.0, 4.0, 0.0), 100.0, 0.0);
        assert!((d - Vec3::new(0.6, 0.8, 0.0)).length() < 1e-5);
        let far = aim(Vec3::ZERO, Vec3::X * 1e7, 100.0, 240.0);
        assert!((far.z - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
    }

    #[test]
    fn spread_stays_within_its_angle() {
        let dir = Vec3::new(1.0, 2.0, 0.5).normalize();
        let max = 4f32.to_radians();
        for i in 0..50 {
            let (r1, r2) = (i as f32 / 49.0, (i * 7 % 50) as f32 / 50.0);
            let s = spread(dir, max, r1, r2);
            assert!((s.length() - 1.0).abs() < 1e-4);
            assert!(s.angle_between(dir) <= max + 1e-4);
        }
        assert!(spread(dir, 0.0, 0.5, 0.5).distance(dir) < 1e-5);
        // Straight up still works.
        let up = spread(Vec3::Z, max, 1.0, 0.25);
        assert!((up.angle_between(Vec3::Z) - max).abs() < 1e-3);
    }
}
