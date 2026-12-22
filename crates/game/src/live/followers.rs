//! The player's teammates come along. Following is their alias package
//! (`Follow`); what a package cannot do is done here:
//!
//! - A following teammate that is not in the player's space (a load door,
//!   fast travel, a script's move of the player) is put next to the player
//!   once the ground there is known: on the navmesh, clear of the player
//!   and of the others, with nothing between them.
//! - One left farther than [`CATCH_UP`] behind outdoors is put there too.
//! - It sneaks when the player does (CK wiki, "SetPlayerTeammate - Actor").
//!
//! One told to wait (`WaitingForPlayer`), dead, disabled, down or in a
//! scene stays where it is. Without a teammate this does nothing.
//!
//! TODO(unverified): that teammates are brought (players report it, UESP
//! "Skyrim:Followers"), how far behind one must be, and where it is put.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_world::World;

use super::{LiveAi, Place, cell_at, put, space_now, still};
use crate::scripts::ScriptHost;
use crate::travel::SpaceKey;

/// How far behind outdoors a follower is before it catches up: a cell's
/// width. TODO(unverified).
pub const CATCH_UP: f32 = 4096.0;
/// How far from the player one is put.
const SPOTS: [f32; 3] = [128.0, 192.0, 96.0];
/// The turns from straight behind tried, in half turns: a shoulder first,
/// so that it does not stand between the camera and the player.
const TURNS: [f32; 8] = [0.25, -0.25, 0.5, -0.5, 0.0, 0.75, -0.75, 1.0];
/// Height above the feet the way to a spot is checked at.
const CHEST: f32 = 80.0;

impl LiveAi {
    /// See the module docs. `player` is the player's feet.
    pub(super) fn bring_followers(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        collision: Option<&CollisionWorld>,
        player: Vec3,
        ground_ready: &dyn Fn(Vec3) -> bool,
    ) {
        let (Some(h), Some(here)) = (host, self.here) else {
            return;
        };
        let Some(rt) = h.runtime_mut() else {
            return;
        };
        let team = rt.player_teammates();
        if team.is_empty() {
            return;
        }
        let sneaking = rt.is_sneaking(rt.player());
        let mut taken = vec![player];
        for id in team {
            let Some(rt) = h.runtime_mut() else {
                return;
            };
            let waits = rt.is_waiting_for_player(id);
            rt.set_sneaking(id, sneaking && !waits);
            if still(rt, id)
                || waits
                || rt.is_bleeding_out(id)
                || self.driver.ai.scene_package(id).is_some()
            {
                continue;
            }
            let running = self.driver.ai.actor(id).map(|a| a.feet());
            let there = space_now(world, rt, id) == Some(here);
            let at = running.or_else(|| rt.position(id).map(Vec3::from));
            let behind = matches!(here, SpaceKey::Exterior(_))
                && at.is_some_and(|p| p.truncate().distance(player.truncate()) > CATCH_UP);
            if there && !behind {
                taken.extend(at);
                continue;
            }
            if !ground_ready(player) {
                return;
            }
            let Some(spot) = self.spot_by(player, &taken, collision) else {
                continue;
            };
            taken.push(spot);
            self.bring(world, h, id, here, spot);
        }
    }

    /// A place to stand near `player`: behind a shoulder first, on the navmesh of
    /// its floor, clear of `taken`, with nothing between them.
    fn spot_by(
        &self,
        player: Vec3,
        taken: &[Vec3],
        collision: Option<&CollisionWorld>,
    ) -> Option<Vec3> {
        let back = -self
            .view
            .truncate()
            .try_normalize()
            .unwrap_or(glam::Vec2::X);
        SPOTS
            .iter()
            .flat_map(|&d| TURNS.map(|t| (d, t * std::f32::consts::PI)))
            .find_map(|(d, turn)| {
                let want = player + (glam::Vec2::from_angle(turn).rotate(back) * d).extend(0.0);
                let (_, q) = self.driver.nav.locate(want + Vec3::Z * 64.0)?;
                let fits = q.truncate().distance(want.truncate()) < 16.0
                    && (q.z - player.z).abs() < 96.0
                    && taken
                        .iter()
                        .all(|t| t.truncate().distance(q.truncate()) >= super::CLEARANCE);
                let from = player + Vec3::Z * CHEST;
                let way = q + Vec3::Z * CHEST - from;
                let open = collision.is_none_or(|c| {
                    c.camera_ray(from, way.normalize_or_zero(), way.length())
                        .is_none()
                });
                (fits && open).then_some(q)
            })
    }

    /// Puts `id` at `spot` in the player's space.
    fn bring(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        id: GlobalFormId,
        here: SpaceKey,
        spot: Vec3,
    ) {
        let view = self.view;
        let yaw = view.y.atan2(view.x);
        let cell = cell_at(world, here, spot);
        // Its foe stayed where it was.
        if let Some(rt) = host.runtime_mut() {
            rt.set_combat_target(id, None);
        }
        self.written.remove(&id);
        if self.driver.ai.actor(id).is_some() {
            if let Some(rt) = host.runtime_mut() {
                put(world, rt, id, here, spot, yaw, cell);
            }
            self.driver.ai.teleport(id, spot);
            self.away.remove(&id);
        } else if self.known.contains_key(&id) {
            let place = Place {
                space: here,
                at: spot,
                cell,
                radius: 0.0,
            };
            self.move_hidden(world, host, id, place, None, yaw);
            // The spot itself, not spread around it.
            self.nudge(world, host, id, place, spot, yaw);
        } else if let Some(rt) = host.runtime_mut() {
            put(world, rt, id, here, spot, yaw, cell);
            if let Some(base) = rt.moved_actor(id) {
                self.ask_for(world, rt, id, base);
            }
        }
        self.dirty = true;
    }
}
