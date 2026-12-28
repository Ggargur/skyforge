//! The riders of `Actor.SetVehicle` ([`sky_runtime::vehicle`]), put on
//! their vehicles each frame after the carts have moved.
//!
//! A rider's root is the vehicle's origin, tilted as it is: the cart idles
//! (`meshes/actors/character/animations/cart*.hkx`, behavior
//! `0_master.hkx`) hold the body at its seat from there. An exit clip walks
//! the root out; once it is over the ride ends on the ground, the graph is
//! sent `CartExit` and the scripts hear `ExitCartEnd`.
//!
//! TODO(unverified): that the original ends the ride there, and raises
//! `ExitCartEnd` then for the passengers, whose exit states nothing in the
//! graph leaves; and that the view from the seat is at the head bone.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::ai::Ride;
use crate::audio::AudioOut;
use crate::root_motion;

/// The state of the vanilla human graph that holds the cart idles.
const CART_STATE: &str = "Cart_State";
const EXIT_EVENT: &str = "CartExit";
const EXITED: &str = "ExitCartEnd";
const HEAD: &str = "NPC Head [Head]";
const BODY: &str = "NPC COM [COM ]";

impl<A: AudioOut> Session<A> {
    /// Where the rider `actor` was put this frame (model to world).
    pub fn ride_pose(&self, actor: GlobalFormId) -> Option<Mat4> {
        self.ai.as_ref().and_then(|a| a.driver.ride_pose(actor))
    }

    /// The furniture the player is on (tests and diagnostics).
    pub fn player_on_furniture(&self) -> Option<GlobalFormId> {
        Some(self.furniture.seated?.seat.furniture)
    }

    /// The animation files the graph of `actor` plays (tests and
    /// diagnostics).
    pub fn playing(&self, actor: GlobalFormId) -> Vec<String> {
        let Some(ai) = self.ai.as_ref() else {
            return Vec::new();
        };
        let me = self.runtime().is_some_and(|rt| rt.player() == actor);
        let graph = if me {
            ai.driver.player_graph().map(|g| g.animator())
        } else {
            ai.driver.animator(actor)
        };
        graph.map_or_else(Vec::new, |g| {
            let clips = g.clips().iter();
            clips
                .filter_map(|c| g.project().animation_path(c.animation))
                .collect()
        })
    }

    pub(super) fn update_rides(&mut self) {
        let turned_to = self.ride_heading.take();
        self.ride_eye = None;
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let me = rt.player();
        let mut riding = Vec::new();
        for (rider, vehicle) in rt.riders() {
            if rt.is_dead(rider) || rt.is_disabled(rider) {
                rt.leave_vehicle(rider);
                continue;
            }
            // A vehicle that is gone carries no one until it is back.
            if rt.is_disabled(vehicle) {
                continue;
            }
            let Some(cart) = self.carts.get(&vehicle).copied().or_else(|| {
                let p = rt.placement(vehicle)?;
                Some(Mat4::from_rotation_translation(
                    glam::Quat::from_rotation_z(-p.angle[2]),
                    Vec3::from(p.position),
                ))
            }) else {
                continue;
            };
            // A graph made since a load has no cart idle of its own.
            rt.replay_cart_idle(rider);
            let graph = if rider == me {
                ai.driver.player_graph().map(|g| g.animator())
            } else {
                ai.driver.animator(rider)
            };
            // The clip playing, and the exit clip that moves the root.
            let mut offset = Mat4::IDENTITY;
            let mut done = false;
            let mut playing = None;
            if let Some(g) = graph
                && g.states().iter().any(|s| s == CART_STATE)
            {
                let project = g.project();
                let clips = g.clips();
                let exit = clips.iter().find_map(|c| {
                    let m = project.motion(c.animation)?;
                    root_motion::moves(m).then_some((c, m))
                });
                let heaviest = clips.iter().max_by(|a, b| a.weight.total_cmp(&b.weight));
                playing = exit
                    .map(|(c, _)| c)
                    .or(heaviest)
                    .map(|c| (std::sync::Arc::clone(project), c.animation, c.time));
                if let Some((c, m)) = exit {
                    done = g.raised(EXIT_EVENT) || c.time >= m.duration - 0.05;
                    let o = if done {
                        root_motion::total(m)
                    } else {
                        root_motion::sample(m, c.time)
                    };
                    offset = Mat4::from_translation(o.at) * Mat4::from_rotation_z(o.turn);
                }
            }
            let mut pose = cart * offset;
            let mut feet = pose.w_axis.truncate();
            if done {
                let above = feet + Vec3::Z * 100.0;
                if let Some(z) = self.rig.world.still_ground_below(above, 512.0) {
                    feet.z = z;
                }
                pose.w_axis = feet.extend(1.0);
            }
            let ahead = pose.transform_vector3(Vec3::Y);
            let yaw = ahead.y.atan2(ahead.x);
            if rider == me {
                let bone = |name| {
                    let (project, animation, time) = playing.as_ref()?;
                    ai.driver.bone(project, *animation, *time, name)
                };
                let eye = bone(HEAD).map(|head| pose.transform_point3(head.w_axis.truncate()));
                let face = bone(BODY).map(|body| {
                    let way = pose.transform_vector3(body.transform_vector3(Vec3::Y));
                    way.y.atan2(way.x)
                });
                // The player stands (for the scripts, the streaming and
                // the saves) at the root; only the view is from the seat.
                if self.rig.mode() == crate::physics::Mode::Walk {
                    self.rig.hold_at(feet);
                    self.camera.position = feet + Vec3::Z * EYE_HEIGHT;
                    self.ride_eye = eye;
                }
                // With no cart idle to say it (before it plays, or after
                // a load), the rider faces the way it did against the
                // vehicle, the saved seat's first of all.
                let off = face.map(|f| f - yaw);
                let off = off.or_else(|| turned_to.map(|t| t.1));
                let off = off.or_else(|| rt.seat_heading().map(|s| s - yaw));
                let now = yaw + off.unwrap_or(0.0);
                self.ride_heading = Some((now, now - yaw));
                // The view turns with the seat. On a ride that begins, or
                // is taken up by a load, it keeps its turn against the
                // seat where there was one.
                match turned_to.map(|t| t.0).or_else(|| rt.seat_heading()) {
                    Some(last) => self.camera.yaw += now - last,
                    None => self.camera.yaw = now,
                }
            }
            riding.push(Ride {
                actor: rider,
                feet,
                yaw,
                pose,
            });
            // For those not run: they are where their vehicle is.
            if rider != me && ai.driver.ai.actor(rider).is_none() {
                let angle = rt.placement(vehicle).map_or([0.0; 3], |p| p.angle);
                rt.set_reference_placement(rider, feet.to_array(), angle);
            }
            if done {
                rt.leave_vehicle(rider);
                rt.animation_events(rider, [EXITED]);
                ai.driver.send_to_graph(rider, me, EXIT_EVENT);
            }
        }
        for rider in ai.driver.set_rides(riding) {
            // A tie that is gone (a load, `SetVehicle(None)`) leaves no
            // graph sitting: the player's outlive a load. A cart disabled
            // for a while keeps its riders' idles.
            if rt.vehicle_of(rider).is_none() {
                ai.driver.send_to_graph(rider, me, EXIT_EVENT);
            }
        }
    }
}
