//! The player's blows and everyone's arrows on things that break
//! ([`sky_runtime::destruction`]). What they take off is the weapon's
//! damage, as the CK wiki's "Destructible Objects"
//! (<https://ck.uesp.net/wiki/Destructible_Objects>) says ("if your weapon
//! does 25 damage, that'll be 1/4 of an object with 100 health").
//!
//! A thing is met by its solid collision: one without any (a gas cloud,
//! an oil pool, a marker) is met by no weapon and no arrow, as UESP
//! "Skyrim:Traps" has the gas lit by flame. Its object bounds are not
//! asked: nearly half the placed ore veins have none, and a web sticks out
//! of its own. Only the loaded things that can still be damaged, and those
//! whose own or alias scripts handle `OnHit` or `OnMagicEffectApply`
//! (activators, statics, doors), are looked at, so clutter costs a swing
//! nothing. With an actor in reach, a swing
//! meets a thing only where its collision stands between the two.
//! An arrow that meets a thing whose next stage ignores outside damage
//! hits it (`OnHit`) and stops there.
//! A spell meets a thing where its missile or stream crosses its solid
//! collision, or its object bounds when it has none (an oil pool has only
//! a trigger volume); an explosion's reach is [`super::blast`]'s.
//! TODO(unverified): that the bounds stand for what a spell meets there.
//! Not done: blows of anyone else.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::field::Bounds;
use sky_runtime::Runtime;
use sky_runtime::destruction::{Breakable, ObjectHit};
use sky_runtime::magic::{HAND_LEFT, MagicItem};
use sky_world::Transform;

use super::{Combat, Swing, in_reach};
use crate::adapt::model_matrix;

/// Where a swing comes from over the feet.
const CHEST: f32 = 90.0;
/// How far under the feet a bashed torch still passes.
const UNDERFOOT: f32 = 32.0;
/// How far past the end of a spell's way a thing's collision is still
/// met: the way often ends on that very surface, give or take a rounding.
const SURFACE: f32 = 1.0;

#[derive(Clone, Copy)]
struct Thing {
    id: GlobalFormId,
    guarded: bool,
    /// Its object bounds where it stands, for what has no solid
    /// collision: from the world to the model.
    to_model: Mat4,
    bounds: Bounds,
}

impl Thing {
    /// The share of the way from `from` to `to` at which its collision is
    /// met.
    fn met(&self, world: &CollisionWorld, from: Vec3, to: Vec3) -> Option<f32> {
        let len = from.distance(to);
        let at = world.ray_hit(self.id.0, from, to - from, len)??;
        Some(at / len.max(1e-6))
    }

    /// Whether a spell going from `from` to `to` meets it: its solid
    /// collision, or for one without (an oil pool, a gas cloud) its
    /// object bounds.
    fn spelled(&self, world: &CollisionWorld, from: Vec3, to: Vec3) -> bool {
        let len = from.distance(to) + SURFACE;
        match world.ray_hit(self.id.0, from, to - from, len) {
            Some(hit) => hit.is_some(),
            None => crosses(self.to_model, self.bounds, from, to),
        }
    }

    /// The point of its collision nearest `to`, if within `reach`.
    fn nearest(&self, world: &CollisionWorld, to: Vec3, reach: f32) -> Option<Vec3> {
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
        let list = world.map_or_else(Vec::new, |_| rt.breakables());
        let thing = |b: Breakable| {
            let at = Transform {
                position: b.position,
                rotation: b.angle,
                scale: b.scale,
            };
            Thing {
                id: b.id,
                guarded: b.guarded,
                to_model: model_matrix(&at).inverse(),
                bounds: b.bounds,
            }
        };
        let list = list.into_iter().map(thing).collect();
        Things { list, world }
    }

    /// The things a spell going from `from` to `to` meets.
    pub(super) fn touched(&self, from: Vec3, to: Vec3) -> Vec<GlobalFormId> {
        let Some(world) = self.world else {
            return Vec::new();
        };
        (self.list.iter())
            .filter(|t| t.spelled(world, from, to))
            .map(|t| t.id)
            .collect()
    }

    /// What a torch bashed `reach` ahead of one at `feet` facing `yaw`
    /// passes through, from its chest ahead and down to the ground
    /// there: oil pools and gas have no solid collision, so it is met as
    /// a spell would meet it.
    pub(super) fn swept(&self, feet: Vec3, yaw: f32, reach: f32) -> Vec<GlobalFormId> {
        let chest = feet + Vec3::Z * CHEST;
        let ahead = Vec3::new(yaw.cos(), yaw.sin(), 0.0) * reach;
        let mut met = self.touched(chest, chest + ahead);
        // A puddle lies a little under the feet's own height.
        met.extend(self.touched(chest, feet + ahead - Vec3::Z * UNDERFOOT));
        met.sort_unstable();
        met.dedup();
        met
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

/// Whether the segment from `from` to `to` crosses the box `b` of a
/// model that `to_model` takes the world to. A box with no size is met by
/// nothing.
fn crosses(to_model: Mat4, b: Bounds, from: Vec3, to: Vec3) -> bool {
    let low = Vec3::from(b.min.map(f32::from));
    let high = Vec3::from(b.max.map(f32::from));
    let a = to_model.transform_point3(from);
    let d = to_model.transform_point3(to) - a;
    if !a.is_finite() || !d.is_finite() || low == high {
        return false;
    }
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for i in 0..3 {
        if d[i].abs() < 1e-6 {
            if a[i] < low[i] || a[i] > high[i] {
                return false;
            }
            continue;
        }
        let (s, t) = ((low[i] - a[i]) / d[i], (high[i] - a[i]) / d[i]);
        enter = enter.max(s.min(t));
        leave = leave.min(s.max(t));
    }
    enter <= leave
}

/// Seconds a spell must be off a thing to be applied to it anew: a
/// stream's effects are told once, not every frame.
const APPLIED_ANEW: f32 = 0.5;
/// Things and spells on them remembered at once.
const MAX_APPLIED: usize = 64;

/// The spells on things now: the thing, the spell's first effect, and the
/// seconds left.
#[derive(Debug, Default)]
pub(super) struct OnThings(Vec<(GlobalFormId, GlobalFormId, f32)>);

impl OnThings {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn pass(&mut self, dt: f32) {
        self.0.retain_mut(|s| {
            s.2 -= dt.max(0.0);
            s.2 > 0.0
        });
    }

    /// Notes `effect` on `thing`; whether it was not on it.
    fn put(&mut self, thing: GlobalFormId, effect: GlobalFormId) -> bool {
        let known = (self.0.iter_mut()).find(|s| s.0 == thing && s.1 == effect);
        if let Some(s) = known {
            s.2 = APPLIED_ANEW;
            return false;
        }
        if self.0.len() >= MAX_APPLIED {
            self.0.remove(0);
        }
        self.0.push((thing, effect, APPLIED_ANEW));
        true
    }
}

/// The torch in `actor`'s left hand.
pub(super) fn torch_held(rt: &Runtime, actor: GlobalFormId) -> Option<GlobalFormId> {
    let held = rt.equipped_item_type(actor, HAND_LEFT) == 11;
    held.then(|| rt.hands_of(actor)[HAND_LEFT]).flatten()
}

impl Combat {
    /// The spell `item` of `caster` met the thing `id`.
    pub(super) fn spell_on_thing(
        &mut self,
        rt: &mut Runtime,
        id: GlobalFormId,
        caster: GlobalFormId,
        item: &MagicItem,
    ) {
        let effects: Vec<_> = item.effects.iter().map(|e| e.def.id).collect();
        if let Some(&first) = effects.first()
            && self.on_things.put(id, first)
        {
            rt.magic_on_object(id, caster, item.id, &effects);
        }
    }

    /// The player's swing or bash lands on the thing `id`: the weapon in
    /// each of `hands` takes its damage off (a bash: its own).
    pub(super) fn strike_thing(
        &mut self,
        rt: &mut Runtime,
        id: GlobalFormId,
        (swing, power, bash): (Swing, bool, bool),
        hands: &[usize],
    ) {
        let player = rt.player();
        let blows = if bash {
            // The torch is what hits with it: the oil's and the gas's
            // scripts look for it (`TrapGasOnHit` lists `Torch01`).
            let (damage, source) = self.bash_raw(rt, player);
            vec![(damage, torch_held(rt, player).or(source))]
        } else {
            let mult = self.attack_info(rt, player, swing, power).damage_mult;
            hands
                .iter()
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

    use glam::Mat4;
    use sky_physics::testutil::{Body, NifWriter};
    use sky_physics::{LayerMask, ModelSource};

    use super::*;

    /// A thing whose collision is a box of half sides `half` at `solid`;
    /// none without.
    fn thing(solid: Option<(Vec3, [f32; 3])>, guarded: bool) -> (CollisionWorld, Thing) {
        let half = solid.map(|s| s.1);
        let source: ModelSource = Arc::new(move |_: &str| {
            let half = half.ok_or("no model")?;
            let mut w = NifWriter::new();
            w.node(&[], 1, [0.0; 3], 1.0);
            w.collision_object(0, 2);
            w.block("bhkRigidBody", Body::new(3, 1, 0.0, 7).bytes());
            let havok = half.map(sky_physics::units::to_havok);
            w.box_shape(havok, 0.0);
            Ok(w.bytes())
        });
        let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        let at = solid.map_or(Vec3::ZERO, |s| s.0);
        world.add_reference(1, "meshes/thing.nif", Mat4::from_translation(at));
        assert!(world.settle(Duration::from_secs(5)));
        world.step();
        let id = GlobalFormId(1);
        let bounds = Bounds::default();
        let to_model = Mat4::IDENTITY;
        (
            world,
            Thing {
                id,
                guarded,
                to_model,
                bounds,
            },
        )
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
        let solid = (Vec3::new(60.0, 0.0, 150.0), [5.0, 150.0, 150.0]);
        let web = thing(Some(solid), false);
        let web = only(&web);
        assert_eq!(web.between(ME, FOE), ID);
        assert_eq!(web.in_reach(ME, 0.0, 140.0), ID);
        assert_eq!(web.in_reach(ME, PI, 140.0), None);
        assert_eq!(web.in_reach(ME, 0.0, 40.0), None);
    }

    #[test]
    fn a_thing_beside_the_two_takes_nothing() {
        let solid = (Vec3::new(0.0, 400.0, 100.0), [50.0, 50.0, 100.0]);
        let mill = thing(Some(solid), false);
        let mill = only(&mill);
        assert_eq!(mill.between(ME, FOE), None);
        assert_eq!(mill.in_reach(ME, -PI / 2.0, 400.0), None);
        assert_eq!(mill.in_reach(ME, PI / 2.0, 400.0), ID);
    }

    #[test]
    fn what_has_no_solid_collision_is_met_by_nothing() {
        let gas = thing(None, false);
        let gas = only(&gas);
        assert_eq!(gas.in_reach(ME, 0.0, 140.0), None);
        assert_eq!(gas.between(ME, FOE), None);
        assert!(gas.crossed(Vec3::new(-200.0, 0.0, 50.0), FOE).is_none());
    }

    #[test]
    fn a_spell_that_ends_on_a_thing_meets_it() {
        let lamp = thing(
            Some((Vec3::new(7289.4, -8192.3, -2383.8), [20.0; 3])),
            false,
        );
        let (world, t) = &lamp;
        for i in 0..200 {
            let a = i as f32 * 2.4;
            let off = Vec3::new(a.cos(), a.sin(), i as f32 / 100.0 - 1.0) * 200.0;
            let from = Vec3::new(7289.4, -8192.3, -2383.8) + off;
            let wall = world.world_ray(from, -off, 400.0).expect("the lamp");
            let on = from - off.normalize() * wall;
            assert_eq!(only(&lamp).touched(from, on), [t.id], "{i}");
            // Not one it stops short of.
            let short = from - off.normalize() * (wall - 5.0);
            assert!(only(&lamp).touched(from, short).is_empty(), "{i}");
        }
    }

    #[test]
    fn a_flat_things_bounds_are_crossed_only_through_them() {
        // An oil pool turned a quarter turn: long along X, then along Y.
        let b = Bounds {
            min: [-90, -10, 0],
            max: [90, 10, 14],
        };
        let at = Transform {
            position: [0.0; 3],
            rotation: [0.0, 0.0, PI / 2.0],
            scale: 1.0,
        };
        let pool = model_matrix(&at).inverse();
        let down = |x, y| {
            let from = Vec3::new(x, y, 100.0);
            crosses(pool, b, from, from.with_z(-10.0))
        };
        assert!(down(0.0, 80.0));
        assert!(!down(80.0, 0.0));
        // Short of it, and nothing for numbers that are none.
        assert!(!crosses(pool, b, Vec3::Z * 100.0, Vec3::Z * 20.0));
        assert!(!crosses(pool, b, Vec3::splat(f32::NAN), Vec3::ZERO));
        assert!(!crosses(pool, Bounds::default(), Vec3::Z, -Vec3::Z));
    }

    #[test]
    fn a_stream_is_applied_to_a_thing_once_until_it_leaves() {
        let (thing, fire) = (GlobalFormId(1), GlobalFormId(2));
        let mut on = OnThings::default();
        assert!(on.put(thing, fire));
        for _ in 0..600 {
            on.pass(1.0 / 60.0);
            assert!(!on.put(thing, fire));
        }
        on.pass(1.0);
        assert!(on.put(thing, fire));
        for n in 0..1000 {
            on.put(GlobalFormId(n), fire);
        }
        assert_eq!(on.0.len(), MAX_APPLIED);
    }

    #[test]
    fn what_is_guarded_is_not_met_from_inside() {
        let solid = Some((Vec3::ZERO, [10.0; 3]));
        let ore = thing(solid, true);
        let ore = only(&ore);
        let (out, inside, on) = (Vec3::X * -20.0, Vec3::ZERO, Vec3::X * 20.0);
        let at = ore.crossed(out, inside).expect("met").0;
        assert!((at - 0.5).abs() < 0.01, "{at}");
        assert!(ore.crossed(inside, on).is_none());
        assert!(ore.crossed(out, Vec3::splat(f32::NAN)).is_none());
    }
}
