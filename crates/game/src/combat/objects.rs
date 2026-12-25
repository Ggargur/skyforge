//! The player's blows and everyone's arrows on things that break
//! ([`sky_runtime::destruction`]). What they take off is the weapon's
//! damage, as the CK wiki's "Destructible Objects"
//! (<https://ck.uesp.net/wiki/Destructible_Objects>) says ("if your weapon
//! does 25 damage, that'll be 1/4 of an object with 100 health").
//!
//! A thing is met by its solid collision: one without any (a gas cloud,
//! an oil pool, a marker) is met by no weapon and no arrow, as UESP
//! "Skyrim:Traps" has the gas lit by flame. Its object bounds are the
//! first test, and only the loaded things that can still be damaged are
//! looked at, so clutter costs a swing nothing. With an actor in reach, a
//! swing meets a thing only where its collision stands between the two.
//! An arrow that meets a thing whose next stage ignores outside damage
//! hits it (`OnHit`) and stops there.
//! Not done: spells and explosions on things, blows of anyone else.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_runtime::destruction::ObjectHit;
use sky_world::Transform;

use super::{Combat, Swing, in_reach};
use crate::adapt::model_matrix;

/// Where a swing comes from over the feet.
const CHEST: f32 = 90.0;

struct Thing {
    id: GlobalFormId,
    guarded: bool,
    to_world: Mat4,
    min: Vec3,
    max: Vec3,
}

impl Thing {
    /// The share of the way from `from` to `to` at which the box is
    /// entered.
    fn crossed(&self, from: Vec3, to: Vec3) -> Option<f32> {
        let to_local = self.to_world.inverse();
        let (a, b) = (
            to_local.transform_point3(from),
            to_local.transform_point3(to),
        );
        let (mut enter, mut leave) = (0.0f32, 1.0f32);
        for i in 0..3 {
            let d = b[i] - a[i];
            if d.abs() < 1e-6 {
                if a[i] < self.min[i] || a[i] > self.max[i] {
                    return None;
                }
                continue;
            }
            let (t0, t1) = ((self.min[i] - a[i]) / d, (self.max[i] - a[i]) / d);
            enter = enter.max(t0.min(t1));
            leave = leave.min(t0.max(t1));
        }
        // A NaN anywhere crosses nothing.
        (enter <= leave && a.is_finite() && b.is_finite()).then_some(enter)
    }

    fn nearest_in_box(&self, to: Vec3) -> Vec3 {
        let local = self.to_world.inverse().transform_point3(to);
        self.to_world
            .transform_point3(local.max(self.min).min(self.max))
    }

    /// The share of the way from `from` to `to` at which its collision is
    /// met.
    fn met(&self, world: &CollisionWorld, from: Vec3, to: Vec3) -> Option<f32> {
        self.crossed(from, to)?;
        let len = from.distance(to);
        let at = world.ray_hit(self.id.0, from, to - from, len)??;
        Some(at / len.max(1e-6))
    }

    /// The point of its collision nearest `to`, if within `reach`.
    fn nearest(&self, world: &CollisionWorld, to: Vec3, reach: f32) -> Option<Vec3> {
        (self.nearest_in_box(to).distance(to) <= reach).then_some(())?;
        let near = world.nearest_point(self.id.0, to)?;
        (near.distance(to) <= reach).then_some(near)
    }
}

/// The things a weapon or an arrow can meet. Without the collision world,
/// none.
#[derive(Default)]
pub(super) struct Things<'a> {
    list: Vec<Thing>,
    world: Option<&'a CollisionWorld>,
}

impl<'a> Things<'a> {
    pub(super) fn of(rt: &Runtime, world: Option<&'a CollisionWorld>) -> Things<'a> {
        if world.is_none() {
            return Things::default();
        }
        let list = rt.breakables().into_iter().filter_map(|b| {
            let corner = |c: [i16; 3]| Vec3::from(c.map(f32::from));
            let to_world = model_matrix(&Transform {
                position: b.position,
                rotation: b.angle,
                scale: b.scale,
            });
            let (x, y) = (corner(b.bounds.min), corner(b.bounds.max));
            to_world.is_finite().then_some(Thing {
                id: b.id,
                guarded: b.guarded,
                to_world,
                min: x.min(y),
                max: x.max(y),
            })
        });
        Things {
            list: list.collect(),
            world,
        }
    }

    /// The first thing on the way from `from` to `to`, how far along, and
    /// whether it is guarded. One that is guarded is not met from inside,
    /// so that what starts there does not meet it again.
    pub(super) fn crossed(&self, from: Vec3, to: Vec3) -> Option<(f32, GlobalFormId, bool)> {
        let world = self.world?;
        (self.list.iter())
            .filter_map(|t| {
                let at = t.met(world, from, to).filter(|&s| !t.guarded || s > 0.0)?;
                Some((at, t.id, t.guarded))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The thing between the chest of one at `feet` and that of another at
    /// `foe`.
    pub(super) fn between(&self, feet: Vec3, foe: Vec3) -> Option<GlobalFormId> {
        let world = self.world?;
        let up = Vec3::Z * CHEST;
        (self.list.iter())
            .filter_map(|t| Some((t.met(world, feet + up, foe + up)?, t.id)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|t| t.1)
    }

    /// The nearest thing a swing from `feet` facing `yaw` meets.
    pub(super) fn in_reach(&self, feet: Vec3, yaw: f32, reach: f32) -> Option<GlobalFormId> {
        let world = self.world?;
        let chest = feet + Vec3::Z * CHEST;
        let ahead = chest + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * reach;
        (self.list.iter())
            .filter_map(|t| {
                let straight = t.met(world, chest, ahead).map(|s| s * reach);
                let beside = || {
                    let near = t.nearest(world, chest, reach)?;
                    in_reach(feet, yaw, near.with_z(feet.z), reach).then(|| near.distance(chest))
                };
                Some((t.id, straight.or_else(beside)?))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|t| t.0)
    }
}

impl Combat {
    /// The player's swing or bash lands on the thing `id`: each weapon of
    /// it takes its damage off.
    pub(super) fn strike_thing(
        &mut self,
        rt: &mut Runtime,
        id: GlobalFormId,
        (swing, power, bash): (Swing, bool, bool),
    ) {
        let player = rt.player();
        let blows = if bash {
            vec![self.bash_raw(rt, player)]
        } else {
            let mult = self.attack_info(rt, player, swing, power).damage_mult;
            let hands = swing.hands().iter();
            hands
                .map(|&hand| self.swing(rt, player, hand, mult))
                .collect()
        };
        for (damage, source) in blows {
            let hit = ObjectHit {
                attacker: Some(player),
                source,
                power,
                bash,
                damage,
            };
            rt.hit_object(id, hit);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;
    use std::sync::Arc;
    use std::time::Duration;

    use sky_physics::testutil::{Body, NifWriter};
    use sky_physics::{LayerMask, ModelSource};

    use super::*;

    /// A thing with the object bounds `min`..`max` at the origin, whose
    /// collision is a box of half sides `half` at `solid`; none without.
    fn thing(
        (min, max): ([f32; 3], [f32; 3]),
        solid: Option<(Vec3, [f32; 3])>,
        guarded: bool,
    ) -> (CollisionWorld, Thing) {
        let half = solid.map(|s| s.1);
        let source: ModelSource = Arc::new(move |_: &str| {
            let half = half.ok_or("no model")?;
            let mut w = NifWriter::new();
            w.node(&[], 1, [0.0; 3], 1.0);
            w.collision_object(0, 2);
            w.block("bhkRigidBody", Body::new(3, 1, 0.0, 7).bytes());
            let havok = half.map(|h| sky_physics::units::to_havok(h));
            w.box_shape(havok, 0.0);
            Ok(w.bytes())
        });
        let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        let at = solid.map_or(Vec3::ZERO, |s| s.0);
        world.add_reference(1, "meshes/thing.nif", Mat4::from_translation(at));
        assert!(world.settle(Duration::from_secs(5)));
        world.step();
        let thing = Thing {
            id: GlobalFormId(1),
            guarded,
            to_world: Mat4::IDENTITY,
            min: min.into(),
            max: max.into(),
        };
        (world, thing)
    }

    fn only((world, thing): &(CollisionWorld, Thing)) -> Things<'_> {
        Things {
            list: vec![Thing { ..*thing }],
            world: Some(world),
        }
    }

    const ME: Vec3 = Vec3::ZERO;
    const FOE: Vec3 = Vec3::new(100.0, 0.0, 0.0);
    const ID: Option<GlobalFormId> = Some(GlobalFormId(1));

    #[test]
    fn a_thing_takes_an_actors_swing_only_between_the_two() {
        // A web across the way, and behind one's back.
        let bounds = ([55.0, -150.0, 0.0], [65.0, 150.0, 300.0]);
        let web = thing(
            bounds,
            Some((Vec3::new(60.0, 0.0, 150.0), [5.0, 150.0, 150.0])),
            false,
        );
        let web = only(&web);
        assert_eq!(web.between(ME, FOE), ID);
        assert_eq!(web.in_reach(ME, 0.0, 140.0), ID);
        assert_eq!(web.in_reach(ME, PI, 140.0), None);
        assert_eq!(web.in_reach(ME, 0.0, 40.0), None);
    }

    #[test]
    fn a_box_around_both_takes_nothing_where_its_collision_is_elsewhere() {
        // A sawmill: its bounds hold both, its collision stands far off
        // to the side of them.
        let bounds = ([-600.0, -600.0, 0.0], [600.0, 600.0, 500.0]);
        let mill = thing(
            bounds,
            Some((Vec3::new(0.0, 400.0, 100.0), [50.0, 50.0, 100.0])),
            false,
        );
        let mill = only(&mill);
        assert_eq!(mill.between(ME, FOE), None);
        // Inside the box, no hit with one's back to the collision.
        assert_eq!(mill.in_reach(ME, -PI / 2.0, 400.0), None);
        assert_eq!(mill.in_reach(ME, PI / 2.0, 400.0), ID);
    }

    #[test]
    fn what_has_no_solid_collision_is_met_by_nothing() {
        let gas = thing(([-90.0; 3], [90.0, 90.0, 200.0]), None, false);
        let gas = only(&gas);
        assert_eq!(gas.in_reach(ME, 0.0, 140.0), None);
        assert_eq!(gas.between(ME, FOE), None);
        assert!(gas.crossed(Vec3::new(-200.0, 0.0, 50.0), FOE).is_none());
    }

    #[test]
    fn what_is_guarded_is_not_met_from_inside() {
        let solid = Some((Vec3::ZERO, [10.0; 3]));
        let ore = thing(([-10.0; 3], [10.0; 3]), solid, true);
        let ore = only(&ore);
        let (out, inside, on) = (Vec3::X * -20.0, Vec3::ZERO, Vec3::X * 20.0);
        let at = ore.crossed(out, inside).expect("met").0;
        assert!((at - 0.5).abs() < 0.01, "{at}");
        assert!(ore.crossed(inside, on).is_none());
        assert!(ore.crossed(out, Vec3::splat(f32::NAN)).is_none());
    }
}
