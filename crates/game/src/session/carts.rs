//! The carts the scripts tied to horses (`sky_runtime::tether`), moved each
//! frame: the trail follows the horse, the wheels find the ground and the
//! collision goes along, pushing the player out of its way.
//!
//! A cart moves while its collision is loaded. A dead or disabled horse
//! leaves it standing; a disabled cart is left alone (the opening's carts
//! have their horses as enable parents, so they go with them); a cart whose cell
//! unloaded is where it was, and takes its horse again when it loads. A
//! save holds the tie and the trail, and the cart's placement; a loaded
//! cell that does not list a tied cart standing in it shows it all the same.
//!
//! TODO(unverified): how far above and below the ground is looked for and
//! how far a cart pushes the player in a frame are the port's own.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_runtime::CREATED_PLUGIN;
use sky_runtime::tether::{CartGeometry, Trail};

use super::Session;
use crate::audio::AudioOut;
use crate::travel::SpaceKey;

/// How far above the higher of horse and cart the ground is looked for.
const ABOVE: f32 = 150.0;
/// How far below that.
const REACH: f32 = 1024.0;
/// The most the player is moved out of a cart's way in a frame: pushed,
/// never thrown.
const MOST_PUSH: f32 = 12.0;

impl<A: AudioOut> Session<A> {
    /// Where the tied cart `cart` was put this frame (model to world).
    pub fn cart_pose(&self, cart: GlobalFormId) -> Option<Mat4> {
        self.carts.get(&cart).copied()
    }

    /// The ground a tied cart's wheel at `from` would rest on (carts and
    /// whatever else moves left out).
    pub fn cart_ground(&self, from: Vec3) -> Option<f32> {
        self.rig.world.still_ground_below(from, REACH)
    }

    /// Moves every tied cart after its horse.
    pub(super) fn update_carts(&mut self, dt: f32) {
        self.carts.clear();
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let tethers = rt.tethers();
        for (cart, tether) in tethers {
            self.bring_cart(cart);
            let Some(rig) = self.rig.world.cart_rig(cart.0) else {
                continue;
            };
            let Some(sc) = self.scripts.as_mut() else {
                return;
            };
            let Some(rt) = sc.host.runtime_mut() else {
                return;
            };
            let (Some(at), Some(horse)) = (rt.placement(cart), rt.placement(tether.horse)) else {
                continue;
            };
            if rt.is_disabled(cart) {
                continue;
            }
            let g = CartGeometry {
                pole: rig.pole(),
                wheelbase: rig.wheelbase(),
                front_radius: rig.front[0].radius,
                back_radius: rig.back[0].radius,
            };
            let pulls = !rt.is_disabled(tether.horse) && !rt.is_dead(tether.horse);
            let to = [horse.position[0], horse.position[1]];
            let yaw = Quat::from_rotation_z(-at.angle[2]);
            let axle = |y: f32| {
                let p = Vec3::from(at.position) + yaw * Vec3::new(0.0, y, 0.0);
                [p.x, p.y]
            };
            let front = axle(rig.bar.y);
            let trail = match tether.trail.filter(|t| !t.moved(front, &g)) {
                Some(mut t) => {
                    if pulls && !tether.held {
                        t.advance(to, horse.angle[2], &g);
                    }
                    t
                }
                // Just tied, or a script put the cart elsewhere: the horse
                // takes hold of it where it stands.
                None if pulls && !tether.held => {
                    let back = axle(rig.bar.y - rig.wheelbase());
                    Trail::take_hold(to, horse.angle[2], front, back, &g)
                }
                None => continue,
            };
            let drawn = trail.drawn(&g);
            let (front, back) = (Vec2::from(drawn.front), Vec2::from(drawn.back));
            let top = at.position[2].max(horse.position[2]) + ABOVE;
            let ground = rig
                .wheel_points(front, back)
                .map(|p| self.rig.world.still_ground_below(p.extend(top), REACH));
            // Without the ground under every wheel it stays where it is.
            let [Some(a), Some(b), Some(c), Some(d)] = ground else {
                continue;
            };
            let (position, rotation) = rig.placement(front, back, [a, b, c, d]);
            let pole = Vec2::from(drawn.hitch) - front;
            let body = front - back;
            let steer = body.perp_dot(pole).atan2(body.dot(pole));
            // `perp_dot` turns anticlockwise; a heading turns clockwise.
            if !self
                .rig
                .world
                .drive_cart(cart.0, position, rotation, -steer, drawn.spin)
            {
                continue;
            }
            // Only now is the cart where the trail says.
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                rt.set_trail(cart, trail);
            }
            let pose = Mat4::from_rotation_translation(rotation, position);
            self.carts.insert(cart, pose);
            self.keep_cart_with_its_cell(cart, position);
            let me = self.rig.player().config();
            let push =
                self.rig
                    .world
                    .overlap(cart.0, self.rig.player().feet(), me.radius, me.height);
            if push.length_squared() > 0.0 && dt > 0.0 {
                self.rig.shove(push.clamp_length_max(MOST_PUSH));
            }
        }
    }

    /// Shows a tied cart that stands in a loaded cell which does not list
    /// it: a load has it where it was saved, far from the cell its record
    /// places it in, and without its collision it would stay there.
    fn bring_cart(&mut self, cart: GlobalFormId) {
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        // One made at play is in its cell with what else was made there.
        if cart.plugin_index() == CREATED_PLUGIN || sc.host.is_listed(cart) {
            return;
        }
        let Some(rt) = sc.host.runtime() else {
            return;
        };
        let cell = crate::scripts::standing_cell(rt, cart);
        let Some(key) = cell.and_then(|c| sc.host.loaded_key(c)) else {
            return;
        };
        // Once per cart and cell: it is listed from here on.
        let scene = self.world.placed_object(cart);
        let mut refs = crate::adapt::cell_refs(&scene, &[cart]);
        crate::names::set_pick_roles(&self.world, &mut refs);
        crate::objects::mark_furniture(&self.world, &mut refs);
        if let Some(r) = refs.pop() {
            sc.host.visit(key, r);
        }
    }

    /// A cart that drove into another exterior cell goes with that cell.
    fn keep_cart_with_its_cell(&mut self, cart: GlobalFormId, at: Vec3) {
        let SpaceKey::Exterior(ws) = self.travel.current() else {
            return;
        };
        let grid = |v: f32| (v / crate::stream::CELL_SIZE).floor() as i32;
        let g = (grid(at.x), grid(at.y));
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        if sc.host.carry(cart, super::CellKey::Grid(g))
            && let Some(cell) = self.world.exterior_id(ws, g.0, g.1)
            && let Some(rt) = sc.host.runtime_mut()
            && let Some(p) = rt.placement(cart)
        {
            rt.set_reference_location(cart, p.position, p.angle, cell);
        }
    }
}

/// The poses of the carts moved this frame.
pub(super) type CartPoses = HashMap<GlobalFormId, Mat4>;
