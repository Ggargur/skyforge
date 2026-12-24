//! The player's blows and everyone's arrows on things that break
//! ([`sky_runtime::destruction`]). What they take off is the weapon's
//! damage, as the CK wiki's "Destructible Objects"
//! (<https://ck.uesp.net/wiki/Destructible_Objects>) says ("if your weapon
//! does 25 damage, that'll be 1/4 of an object with 100 health").
//!
//! A thing is met by its object bounds. Only the loaded things that can
//! still be damaged are looked at, so clutter costs a swing nothing.
//! TODO(unverified): the original tests the collision. With an actor in
//! reach, a swing meets a thing only where it stands between the two. An
//! arrow that enters a thing whose next stage ignores outside damage hits
//! it (`OnHit`) and flies on.
//! Not done: spells and explosions on things, blows of anyone else.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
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

    fn nearest(&self, to: Vec3) -> Vec3 {
        let local = self.to_world.inverse().transform_point3(to);
        self.to_world
            .transform_point3(local.max(self.min).min(self.max))
    }
}

#[derive(Default)]
pub(super) struct Things(Vec<Thing>);

impl Things {
    pub(super) fn of(rt: &Runtime) -> Things {
        let things = rt.breakables().into_iter().filter_map(|b| {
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
        Things(things.collect())
    }

    /// The first thing on the way from `from` to `to`, how far along, and
    /// whether it is guarded. One that is guarded counts only as it is
    /// entered, so that what flies through meets it once.
    pub(super) fn crossed(&self, from: Vec3, to: Vec3) -> Option<(f32, GlobalFormId, bool)> {
        (self.0.iter())
            .filter_map(|t| {
                let at = t.crossed(from, to).filter(|&s| !t.guarded || s > 0.0)?;
                Some((at, t.id, t.guarded))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The thing between the chest of one at `feet` and that of another at
    /// `foe`.
    pub(super) fn between(&self, feet: Vec3, foe: Vec3) -> Option<GlobalFormId> {
        let up = Vec3::Z * CHEST;
        (self.0.iter())
            .filter_map(|t| Some((t.crossed(feet + up, foe + up)?, t.id)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|t| t.1)
    }

    /// The nearest thing a swing from `feet` facing `yaw` meets.
    pub(super) fn in_reach(&self, feet: Vec3, yaw: f32, reach: f32) -> Option<GlobalFormId> {
        let chest = feet + Vec3::Z * CHEST;
        let ahead = chest + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * reach;
        (self.0.iter())
            .filter_map(|t| {
                let near = t.nearest(chest);
                let faced = in_reach(feet, yaw, near.with_z(feet.z), reach);
                let met = near.distance(chest) <= reach && faced;
                let straight = t.crossed(chest, ahead).map(|s| s * reach);
                let dist = straight.or(met.then(|| near.distance(chest)))?;
                Some((t.id, dist))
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
    use super::*;

    fn thing(at: Vec3, min: [f32; 3], max: [f32; 3], guarded: bool) -> Things {
        Things(vec![Thing {
            id: GlobalFormId(1),
            guarded,
            to_world: Mat4::from_translation(at),
            min: min.into(),
            max: max.into(),
        }])
    }

    #[test]
    fn a_thing_takes_an_actors_swing_only_between_the_two() {
        // A puddle on the floor: in reach, but below both chests.
        let pool = thing(Vec3::ZERO, [-90.0, -90.0, 0.0], [90.0, 90.0, 14.0], true);
        let (me, foe) = (Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0));
        assert_eq!(pool.between(me, foe), None);
        assert!(pool.in_reach(me, 0.0, 140.0).is_some());
        // A web across the way, and behind one's back.
        let web = thing(
            Vec3::new(60.0, 0.0, 0.0),
            [-5.0, -150.0, 0.0],
            [5.0, 150.0, 300.0],
            false,
        );
        assert_eq!(web.between(me, foe), Some(GlobalFormId(1)));
        assert_eq!(web.in_reach(me, 0.0, 140.0), Some(GlobalFormId(1)));
        assert_eq!(web.in_reach(me, std::f32::consts::PI, 140.0), None);
        assert_eq!(web.in_reach(me, 0.0, 40.0), None);
    }

    #[test]
    fn what_is_guarded_is_met_once_by_what_flies_through() {
        let pool = thing(Vec3::ZERO, [-10.0; 3], [10.0; 3], true);
        let (out, inside, on) = (Vec3::X * -20.0, Vec3::ZERO, Vec3::X * 20.0);
        assert!(pool.crossed(out, inside).is_some());
        assert!(pool.crossed(inside, on).is_none());
        assert!(pool.crossed(out, Vec3::splat(f32::NAN)).is_none());
    }
}
