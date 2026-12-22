//! A cart the game drives: its rig read from the mesh, how it sits on the
//! ground, and its bodies moved as kinematic ones.
//!
//! The rig is the parts the CK wiki's `TetherToHorse` page requires of a
//! cart: a chassis, four wheels and the pole at the front, by the node
//! names of `meshes\furniture\prisonercarriage\prisonercarriage01.nif`
//! (`WheelFrontLeft`, `WheelFrontRight`, `WheelBackLeft`, `WheelBackRight`,
//! and `FrontBar`, which carries the front wheels and the pole). Wheel
//! centres are the nodes' own, radii come from the wheels' collision and
//! the pole ends at the furthest point of the shapes under `FrontBar`.

use glam::{Affine3A, Quat, Vec2, Vec3};
use rapier3d::parry::query::contact;
use rapier3d::prelude::{QueryFilter, QueryFilterFlags, Ray, RigidBodyType, SharedShape, Vector};
use sky_nif::Nif;

use super::{CollisionWorld, Promoted, draw_id, instance_of, is_solid_world};
use crate::collision::{Part, Piece, node_affine};
use crate::units::{HAVOK_SCALE, game_point, havok_point, to_game, to_havok};

/// Most a cart pitches or rolls, radians.
const MAX_TILT: f32 = 1.0;

/// A cart's wheel: its node's block, centre and radius (model space, game
/// units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CartWheel {
    pub node: u32,
    pub centre: Vec3,
    pub radius: f32,
}

/// Where the parts of a cart are in its model (game units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CartRig {
    /// The node of the front axle and its pivot.
    pub bar_node: u32,
    pub bar: Vec3,
    /// Left and right.
    pub front: [CartWheel; 2],
    pub back: [CartWheel; 2],
    /// The far end of the pole, along the model's +Y.
    pub hitch_y: f32,
}

impl CartRig {
    /// The rig of `nif`, whose bodies are `parts`; `None` for a model that
    /// is not a cart.
    pub(crate) fn read(nif: &Nif, parts: &[Part]) -> Option<CartRig> {
        let mut nodes = std::collections::HashMap::new();
        let mut pole = None;
        // The depth of `FrontBar` while the walk is under it.
        let mut under = None;
        for v in nif.walk_with_roots() {
            if under.is_some_and(|d| v.depth <= d) {
                under = None;
            }
            let Some(av) = v.block.av_object() else {
                continue;
            };
            let name = av.name().unwrap_or("");
            let xf = node_affine(&av_root(nif, v.index)?);
            if name == "FrontBar" {
                under = Some(v.depth);
            }
            if under.is_some()
                && let Ok(Some(mesh)) = nif.mesh(v.index)
            {
                let y = mesh.positions.iter().map(|p| {
                    xf.transform_point3(Vec3::from_array(*p) / HAVOK_SCALE).y * HAVOK_SCALE
                });
                pole = y.fold(pole, |m: Option<f32>, y| Some(m.map_or(y, |m| m.max(y))));
            }
            nodes.insert(
                name.to_owned(),
                (v.index, Vec3::from(xf.translation) * HAVOK_SCALE),
            );
        }
        let wheel = |name: &str| {
            let &(node, centre) = nodes.get(name)?;
            let low = parts
                .iter()
                .filter(|p| p.node == node)
                .flat_map(|p| &p.pieces)
                .filter_map(lowest)
                .reduce(f32::min)?;
            let radius = centre.z - low * HAVOK_SCALE;
            (radius > 1.0).then_some(CartWheel {
                node,
                centre,
                radius,
            })
        };
        let &(bar_node, bar) = nodes.get("FrontBar")?;
        let rig = CartRig {
            bar_node,
            bar,
            front: [wheel("WheelFrontLeft")?, wheel("WheelFrontRight")?],
            back: [wheel("WheelBackLeft")?, wheel("WheelBackRight")?],
            hitch_y: pole?,
        };
        let finite = rig.hitch_y.is_finite() && rig.bar.is_finite();
        (finite && rig.pole() > 1.0 && rig.wheelbase() > 1.0).then_some(rig)
    }

    /// The rig of a reference at `scale`.
    fn scaled(mut self, scale: f32) -> CartRig {
        self.bar *= scale;
        self.hitch_y *= scale;
        for w in self.front.iter_mut().chain(&mut self.back) {
            w.centre *= scale;
            w.radius *= scale;
        }
        self
    }

    /// Front axle to the end of the pole.
    pub fn pole(&self) -> f32 {
        self.hitch_y - self.bar.y
    }

    /// Back axle to front axle.
    pub fn wheelbase(&self) -> f32 {
        self.bar.y - (self.back[0].centre.y + self.back[1].centre.y) * 0.5
    }

    /// The height of the underside of a pair of wheels in the model.
    fn under(wheels: &[CartWheel; 2]) -> f32 {
        wheels.iter().map(|w| w.centre.z - w.radius).sum::<f32>() * 0.5
    }

    /// Where to look for the ground with the axles at `front` and `back`:
    /// front left and right, then back left and right.
    pub fn wheel_points(&self, front: Vec2, back: Vec2) -> [Vec2; 4] {
        let ahead = (front - back).normalize_or(Vec2::Y);
        let right = Vec2::new(ahead.y, -ahead.x);
        let at = |axle: Vec2, w: &CartWheel| axle + right * w.centre.x;
        [
            at(front, &self.front[0]),
            at(front, &self.front[1]),
            at(back, &self.back[0]),
            at(back, &self.back[1]),
        ]
    }

    /// The model's placement with its axles over `front` and `back` and its
    /// wheels on the ground, whose height at [`CartRig::wheel_points`] is
    /// `ground`.
    pub fn placement(&self, front: Vec2, back: Vec2, ground: [f32; 4]) -> (Vec3, Quat) {
        let d = front - back;
        let heading = d.x.atan2(d.y);
        let model_front = Vec3::new(0.0, self.bar.y, Self::under(&self.front));
        let model_back = Vec3::new(0.0, self.bar.y - self.wheelbase(), Self::under(&self.back));
        let rise = |a: f32, b: f32, along: f32| a.atan2(along) - b.atan2(along);
        let (zf, zb) = ((ground[0] + ground[1]) * 0.5, (ground[2] + ground[3]) * 0.5);
        let level = model_front.z - model_back.z;
        let pitch = rise(zf - zb, level, self.wheelbase()).clamp(-MAX_TILT, MAX_TILT);
        let track = (self.front[1].centre.x - self.front[0].centre.x).max(1.0);
        let lean = (ground[0] + ground[2] - ground[1] - ground[3]) * 0.5;
        let roll = lean.atan2(track).clamp(-MAX_TILT, MAX_TILT);
        let rotation = Quat::from_rotation_z(-heading)
            * Quat::from_rotation_x(pitch)
            * Quat::from_rotation_y(roll);
        (back.extend(zb) - rotation * model_back, rotation)
    }

    /// Where the node `node` moves to in the model with the front axle
    /// turned `steer` radians to the right and the front and back wheels
    /// rolled by `spin`.
    pub fn part(&self, node: u32, steer: f32, spin: [f32; 2]) -> Affine3A {
        let about = |p: Vec3, q: Quat| Affine3A::from_rotation_translation(q, p - q * p);
        let bar = about(self.bar, Quat::from_rotation_z(-steer));
        let wheel = |w: &CartWheel, a: f32| about(w.centre, Quat::from_rotation_x(-a));
        if let Some(w) = self.front.iter().find(|w| w.node == node) {
            bar * wheel(w, spin[0])
        } else if let Some(w) = self.back.iter().find(|w| w.node == node) {
            wheel(w, spin[1])
        } else if node == self.bar_node {
            bar
        } else {
            Affine3A::IDENTITY
        }
    }
}

/// The root-space transform of the node at block `i`.
fn av_root(nif: &Nif, i: u32) -> Option<sky_nif::Transform> {
    nif.walk()
        .into_iter()
        .find(|v| v.index == i)
        .map(|v| v.transform)
}

/// The lowest point of a piece (Havok units).
fn lowest(p: &Piece) -> Option<f32> {
    let low = |v: &[Vec3]| v.iter().map(|p| p.z).reduce(f32::min);
    match p {
        Piece::Ball { center, radius } => Some(center.z - radius),
        Piece::Capsule { a, b, radius } => Some(a.z.min(b.z) - radius),
        Piece::Cuboid {
            rotation,
            center,
            half_extents,
            ..
        } => {
            let m = glam::Mat3::from_quat(*rotation);
            let h = *half_extents;
            Some(
                center.z
                    - (m.x_axis.z.abs() * h.x + m.y_axis.z.abs() * h.y + m.z_axis.z.abs() * h.z),
            )
        }
        // Without Havok's convex radius: the wheel as it is drawn.
        Piece::Convex { points, .. } => low(points),
        Piece::Mesh { vertices, .. } => low(vertices),
    }
}

impl CollisionWorld {
    /// The rig of the reference `key`, once its collision is in the world
    /// and if it is a cart.
    pub fn cart_rig(&self, key: u64) -> Option<CartRig> {
        let e = self.entries.get(*self.by_key.get(&key)?)?;
        if e.bodies.is_empty() {
            return None;
        }
        match self.models.get(&e.mk)? {
            super::ModelState::Ready(s) => s.cart.map(|r| r.scaled(e.scale)),
            _ => None,
        }
    }

    /// Puts the cart `key` at `position` and `rotation` with its front axle
    /// turned and its wheels rolled ([`CartRig::part`]). Its bodies become
    /// kinematic: the joints go, nothing pushes them, and they are drawn
    /// and reported like simulated ones. False for anything but a cart.
    pub fn drive_cart(
        &mut self,
        key: u64,
        position: Vec3,
        rotation: Quat,
        steer: f32,
        spin: [f32; 2],
    ) -> bool {
        let Some(rig) = self.cart_rig(key) else {
            return false;
        };
        let finite = position.is_finite() && rotation.is_finite() && steer.is_finite();
        let Some(&i) = self.by_key.get(&key).filter(|_| finite) else {
            return false;
        };
        let Some(e) = self.entries.get_mut(i) else {
            return false;
        };
        let shapes = match self.models.get(&e.mk) {
            Some(super::ModelState::Ready(s)) => std::sync::Arc::clone(s),
            _ => return false,
        };
        for j in e.joints.drain(..) {
            self.physics.remove_impulse_joint(j);
            self.breakers.retain(|b| b.0 != j);
        }
        if let Some(h) = e.anchor.take() {
            self.physics.remove_body(h);
        }
        let (scale, rest, original) = (e.scale, e.rest.clone(), e.xf);
        let root = Affine3A::from_rotation_translation(rotation, position);
        let mut announce = None;
        for (part, (h, shape)) in e.bodies.clone().into_iter().zip(&shapes.bodies).enumerate() {
            let at = root * rig.part(shape.node, steer, spin);
            let (_, q, t) = at.to_scale_rotation_translation();
            let pose = rapier3d::math::Pose::from_parts(
                havok_point(t),
                rapier3d::math::Rotation::from_xyzw(q.x, q.y, q.z, q.w),
            );
            if let Some(b) = self.physics.bodies.get_mut(h) {
                if !b.is_kinematic() {
                    b.set_body_type(RigidBodyType::KinematicPositionBased, true);
                }
                b.set_position(pose, true);
            }
            let id = draw_id(key, part as u64);
            if let Some(d) = self.bodies.get_mut(&id) {
                (d.prev, d.curr, d.scale) = (pose, pose, scale);
                if !d.announced {
                    d.announced = true;
                    announce = Some(std::sync::Arc::clone(&d.model));
                }
                self.dirty.insert(id);
            }
        }
        if let Some(model) = announce {
            self.promoted.push(Promoted {
                key,
                model,
                original,
            });
            if let Some(rest) = rest {
                let (_, r, t) = original.to_scale_rotation_translation();
                self.rests.push(super::PoseUpdate {
                    key,
                    draw: draw_id(key, super::REST_PART),
                    model: rest,
                    transform: original,
                    position: t,
                    rotation: r,
                    asleep: true,
                });
            }
        }
        true
    }

    /// The ground under `from`, carts and whatever else moves left out.
    pub fn still_ground_below(&self, from: Vec3, max: f32) -> Option<f32> {
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let still = QueryFilterFlags::EXCLUDE_DYNAMIC | QueryFilterFlags::EXCLUDE_KINEMATIC;
        let filter = QueryFilter::from(still)
            .exclude_sensors()
            .predicate(&is_solid_world);
        let queries = self.physics.query_pipeline_with_filter(filter);
        let (_, toi) = queries.cast_ray(&ray, to_havok(max), true)?;
        Some(from.z - to_game(toi))
    }

    /// How far a character standing at `feet` has to move, on the level, to
    /// be out of the collision of the reference `key`; zero when it is.
    pub fn overlap(&self, key: u64, feet: Vec3, radius: f32, height: f32) -> Vec3 {
        let Some(e) = self
            .by_key
            .get(&instance_of(key))
            .and_then(|&i| self.entries.get(i))
        else {
            return Vec3::ZERO;
        };
        let at = |z: f32| Vector::new(0.0, 0.0, to_havok(z));
        let capsule = SharedShape::capsule(
            at(radius),
            at((height - radius).max(radius)),
            to_havok(radius),
        );
        let here =
            rapier3d::math::Pose::from_parts(havok_point(feet), rapier3d::math::Rotation::IDENTITY);
        let mut push = Vec3::ZERO;
        for &h in &e.bodies {
            let Some(body) = self.physics.bodies.get(h) else {
                continue;
            };
            for c in body.colliders() {
                let Some(c) = self.physics.colliders.get(*c) else {
                    continue;
                };
                if let Ok(Some(hit)) = contact(&here, &*capsule, c.position(), c.shape(), 0.0)
                    && hit.dist < 0.0
                {
                    let n = game_point(hit.normal1);
                    let away = Vec2::new(-n.x, -n.y).normalize_or_zero() * to_game(-hit.dist);
                    if away.length_squared() > push.length_squared() {
                        push = away.extend(0.0);
                    }
                }
            }
        }
        push
    }
}
