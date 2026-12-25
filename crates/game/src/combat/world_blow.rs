//! The player's swings and everyone's arrows on the world: walls, rocks,
//! the ground, water, loose things. Nothing here plays or moves anything:
//! each is kept as a [`WorldBlow`] for the caller to show
//! ([`Combat::take_world_blows`]).
//!
//! A swing that no actor and no breakable thing takes is a ray from the
//! eye along the view, as long as the weapon reaches. An arrow meets the
//! world where it sticks, and the water where it crosses its surface.
//! TODO(unverified): the original meets the world with the weapon's and
//! the arrow's own collision, not with a ray from the eye.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_physics::Struck;
use sky_runtime::Runtime;

use super::{Combat, Swing};
use crate::adapt::EYE_HEIGHT;
use crate::audio::Ground;

/// A swing shoves a loose thing as a body of this mass would at this
/// speed (game units a second), an arrow as one of [`ARROW_MASS`] at its
/// own speed up to [`ARROW_SPEED`]. TODO(unverified): no public source
/// says how hard either pushes; these slide a bucket a little and hardly stir a barrel.
const SWING_MASS: f32 = 20.0;
const SWING_SPEED: f32 = 400.0;
const ARROW_MASS: f32 = 1.0;
const ARROW_SPEED: f32 = 600.0;
/// How far before and past where an arrow stuck it looks for what it met.
const AROUND: f32 = 8.0;
/// Kept for one turn at most.
const MAX_WORLD_BLOWS: usize = 64;

/// A blow or an arrow that met the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldBlow {
    pub attacker: GlobalFormId,
    /// The weapon or shield (the bow of an arrow); none bare-handed.
    pub weapon: Option<GlobalFormId>,
    pub bash: bool,
    /// An arrow or a bolt.
    pub shot: bool,
    /// Where, the surface's normal and the way of the blow.
    pub at: Vec3,
    pub normal: Vec3,
    pub dir: Vec3,
    /// What it is: a collision's Havok material, the land, or water.
    pub ground: Ground,
    /// What is met, to shove it; none for water.
    pub hit: Option<Struck>,
    /// The shove: speed (game units a second) and the mass behind it.
    pub speed: f32,
    pub mass: f32,
}

/// What the segment from `from` to `to` meets first: the water's surface
/// where it goes down through it, else the solid world.
fn meet(
    world: &CollisionWorld,
    from: Vec3,
    to: Vec3,
) -> Option<(Vec3, Vec3, Ground, Option<Struck>)> {
    let len = from.distance(to);
    let solid = world.strike_ray(from, to - from, len);
    let end = solid.map_or(to, |s| s.point);
    if let Some(water) = water_crossed(world, from, end) {
        return Some((water, Vec3::Z, Ground::Water, None));
    }
    solid.map(solid_met)
}

fn solid_met(s: Struck) -> (Vec3, Vec3, Ground, Option<Struck>) {
    let ground = match s.material {
        _ if s.terrain => Ground::Land,
        Some(m) => Ground::Havok(m),
        None => Ground::Unknown,
    };
    (s.point, s.normal, ground, Some(s))
}

/// Where the segment goes down through water's surface.
pub(super) fn water_crossed(world: &CollisionWorld, from: Vec3, to: Vec3) -> Option<Vec3> {
    let h = world.water_surface(to)?;
    (from.z >= h && to.z < h).then(|| from.lerp(to, (from.z - h) / (from.z - to.z)))
}

impl Combat {
    /// The blows and arrows that met the world since the last call.
    pub fn take_world_blows(&mut self) -> Vec<WorldBlow> {
        std::mem::take(&mut self.world_blows)
    }

    fn keep_world_blow(&mut self, blow: WorldBlow) {
        if self.world_blows.len() < MAX_WORLD_BLOWS {
            self.world_blows.push(blow);
        }
    }

    /// The player's swing or bash of `reach` met nobody: what of the
    /// world it meets, if anything.
    pub(super) fn swing_at_world(
        &mut self,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        (feet, yaw): (Vec3, f32),
        (swing, bash): (Swing, bool),
        reach: f32,
    ) -> bool {
        let Some(world) = collision else {
            return false;
        };
        let eye = self.player.eye.unwrap_or(feet + Vec3::Z * EYE_HEIGHT);
        let ahead = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
        let dir = self
            .player
            .aim
            .and_then(Vec3::try_normalize)
            .unwrap_or(ahead);
        let Some((at, normal, ground, hit)) = meet(world, eye, eye + dir * reach) else {
            return false;
        };
        let player = rt.player();
        let weapon = if bash {
            self.bash_raw(rt, player).1
        } else {
            let gear = self.gear.get(&player);
            let hand = gear.and_then(|g| g.hand(swing.hands()[0]));
            hand.map(|w| w.form)
        };
        self.keep_world_blow(WorldBlow {
            attacker: player,
            weapon,
            bash,
            shot: false,
            at,
            normal,
            dir,
            ground,
            hit,
            speed: SWING_SPEED,
            mass: SWING_MASS,
        });
        true
    }

    /// An arrow of `bow`, flying at `velocity`, met the world going from
    /// `from` to `to`: water it went through, or (`stuck`) what it sticks
    /// in at `to`.
    pub(super) fn arrow_meets_world(
        &mut self,
        world: &CollisionWorld,
        (shooter, bow): (GlobalFormId, Option<GlobalFormId>),
        (from, to): (Vec3, Vec3),
        velocity: Vec3,
        stuck: bool,
    ) {
        let Some(dir) = velocity.try_normalize() else {
            return;
        };
        let met = match water_crossed(world, from, to) {
            Some(water) => Some((water, Vec3::Z, Ground::Water, None)),
            // The water over a shallow bed was met on the way: not again.
            None if stuck => world
                .strike_ray(to - dir * AROUND, dir, 2.0 * AROUND)
                .map(solid_met),
            None => None,
        };
        let Some((at, normal, ground, hit)) = met else {
            return;
        };
        self.keep_world_blow(WorldBlow {
            attacker: shooter,
            weapon: bow,
            bash: false,
            shot: true,
            at,
            normal,
            dir,
            ground,
            hit,
            speed: velocity.length().min(ARROW_SPEED),
            mass: ARROW_MASS,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Vec2;
    use sky_physics::{LayerMask, ModelSource};

    use super::*;

    #[test]
    fn water_is_met_on_the_way_down_into_it() {
        let source: ModelSource = Arc::new(|_: &str| Err("none".into()));
        let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        world.set_water(1, Vec2::splat(-100.0), Vec2::splat(100.0), 0.0);
        let (above, under) = (Vec3::new(10.0, 0.0, 30.0), Vec3::new(30.0, 0.0, -10.0));
        let (at, _, ground, hit) = meet(&world, above, under).expect("water");
        assert!(at.distance(Vec3::new(25.0, 0.0, 0.0)) < 0.01, "{at}");
        assert_eq!((ground, hit), (Ground::Water, None));
        // Not from under it, not short of it, not beside it.
        assert_eq!(water_crossed(&world, under, above), None);
        assert_eq!(water_crossed(&world, above, above - Vec3::Z), None);
        let aside = Vec3::X * 500.0;
        assert_eq!(water_crossed(&world, above + aside, under + aside), None);
    }

    #[test]
    fn an_arrow_in_a_shallow_bed_splashes_once_and_meets_the_bed() {
        let source: ModelSource = Arc::new(|_: &str| Err("none".into()));
        let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        world.set_water(1, Vec2::splat(-100.0), Vec2::splat(100.0), 0.0);
        let bed = world.insert_box(Vec3::Z * -14.0, Vec3::new(100.0, 100.0, 10.0));
        world.step();
        let mut combat = Combat::default();
        let who = (GlobalFormId(1), None);
        let v = Vec3::NEG_Z * 3000.0;
        // One step ends just under the surface, the next in the bed.
        let (above, under, end) = (Vec3::Z * 40.0, Vec3::Z * -1.0, Vec3::Z * -4.0);
        combat.arrow_meets_world(&world, who, (above, under), v, false);
        combat.arrow_meets_world(&world, who, (under, end), v, true);
        let blows = combat.take_world_blows();
        assert_eq!(blows.len(), 2);
        assert_eq!((blows[0].ground, blows[0].hit), (Ground::Water, None));
        assert_eq!(blows[1].ground, Ground::Unknown);
        assert_eq!(blows[1].hit.map(|h| h.collider), Some(bed));
        assert!(combat.take_world_blows().is_empty());
    }
}
