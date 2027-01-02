//! The player's teammates come along. Following is their alias package
//! (`Follow`); what a package cannot do is done here:
//!
//! - A following teammate is one whose package chosen now runs `Follow`
//!   on the player. One that is not in the player's space (a load door,
//!   fast travel, a script's move of the player) is put next to the player
//!   once the ground there is known: on the navmesh, clear of the player
//!   and of the others, with nothing between them. One the AI knows nothing
//!   of has its packages read first.
//! - One left farther than [`CATCH_UP`] behind outdoors is put there too.
//! - Any teammate sneaks when the player does (CK wiki,
//!   "SetPlayerTeammate - Actor"). Quests also make teammates of actors
//!   that do not follow (`MQ201`'s stand-in, escorts): they stay.
//!
//! What the player or a teammate summoned or raised comes the same way:
//! a thrall is taken along by fast travel (UESP "Skyrim:Reanimate",
//! <https://en.uesp.net/wiki/Skyrim:Reanimate>), and a summon stays behind
//! only when left before it appeared (UESP "Skyrim:Conjure",
//! <https://en.uesp.net/wiki/Skyrim:Conjure>). Anyone else's summon torn
//! down with its cell is taken out of the game, so that it no longer
//! counts; a teammate told to wait, or that does not follow, is anyone
//! else. One thrown down that got up runs again where it lies.
//! TODO(unverified): load doors walked on foot, and what becomes of
//! another caster's.
//!
//! One told to wait (`WaitingForPlayer`), dead, disabled, down or in a
//! scene stays where it is. Without a teammate this does nothing.
//!
//! TODO(unverified): that teammates are brought (players report it, UESP
//! "Skyrim:Followers"), how far behind one must be, and where it is put.

use glam::Vec3;
use sky_ai::package::{Choice, Target};
use sky_ai::{GameTime, ProcedureKind};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_world::World;

use super::{LiveAi, Place, angle_of_yaw, cell_at, put, space_now, still, yaw_of};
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

/// Whether `choice`, of a package of `id`, follows the player.
fn follows_player(rt: &Runtime, id: GlobalFormId, choice: &Choice) -> bool {
    let target = match choice.target {
        Some(Target::Reference(r)) => Some(r),
        Some(Target::LinkedReference(kw)) => rt.linked_reference(id, kw),
        _ => None,
    };
    choice.procedure == ProcedureKind::Follow && target == Some(rt.player())
}

impl LiveAi {
    /// Whether the package of `id` follows the player: a running actor's
    /// current package and branch, else what it would choose now. None
    /// when nothing was read about it.
    fn following(&self, rt: &Runtime, id: GlobalFormId, time: &GameTime) -> Option<bool> {
        if let Some(a) = self.driver.ai.actor(id) {
            return Some(a.choice().is_some_and(|c| follows_player(rt, id, c)));
        }
        let known = self.known.get(&id)?;
        let chosen = Self::chosen_package(known, id, Some(rt), time);
        Some(chosen.is_some_and(|(package, _, quest)| {
            let mut pass = |c: &[_]| rt.package_conditions_pass(quest, id, c);
            follows_player(rt, id, &package.resolve(&mut pass, 0))
        }))
    }

    /// See the module docs. `player` is the player's feet.
    pub(super) fn bring_followers(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        collision: Option<&CollisionWorld>,
        player: Vec3,
        time: &GameTime,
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
            match self.following(rt, id, time) {
                Some(true) => {}
                Some(false) => continue,
                None => {
                    if !self.unreadable.contains(&id)
                        && let Some(base) = rt.base_of(id)
                    {
                        self.ask(id, base);
                    }
                    continue;
                }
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

    /// See the module docs: the summoned and the raised.
    pub(super) fn bring_summoned(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        collision: Option<&CollisionWorld>,
        player: Vec3,
        time: &GameTime,
        ground_ready: &dyn Fn(Vec3) -> bool,
    ) {
        let (Some(h), Some(here)) = (host, self.here) else {
            return;
        };
        if self.driver.combat.summons().is_empty() {
            return;
        }
        let mut taken = vec![player];
        for s in self.driver.combat.summons().to_vec() {
            let id = s.creature;
            let Some(rt) = h.runtime() else {
                return;
            };
            if still(rt, id) {
                continue;
            }
            let running = self.driver.ai.actor(id).map(|a| a.feet());
            // Thrown down and got up (`get_up` runs only those it has
            // read): its cell still shows it.
            if running.is_none()
                && !s.raised
                && space_now(world, rt, id) == Some(here)
                && let Some(cell) = h.cell_of(id)
                && let Some(&key) = self.active.get(&cell)
                && let Some(p) = rt.placement(id)
                && let Some(base) = rt.base_of(id)
            {
                let (at, yaw) = (Vec3::from(p.position), yaw_of(p.angle));
                h.leave(id);
                self.written.remove(&id);
                let shown = (cell, key);
                if !self.show_summon(world, h, id, (base, s.caster), shown, at, yaw, None) {
                    self.driver.combat.dismiss(id);
                }
                continue;
            }
            // A teammate's comes only if the teammate does.
            let theirs = s.caster == rt.player()
                || rt.player_teammates().contains(&s.caster)
                    && !rt.is_waiting_for_player(s.caster)
                    && self.following(rt, s.caster, time) != Some(false);
            if !theirs {
                if running.is_none() && !s.raised {
                    self.driver.combat.dismiss(id);
                }
                continue;
            }
            let at = running.or_else(|| rt.position(id).map(Vec3::from));
            let behind = matches!(here, SpaceKey::Exterior(_))
                && at.is_some_and(|p| p.truncate().distance(player.truncate()) > CATCH_UP);
            // A raised one not run may be about to start where it is.
            if space_now(world, rt, id) == Some(here) && !behind && (s.raised || running.is_some())
            {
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
            if s.raised || running.is_some() {
                if running.is_some() || self.known.contains_key(&id) {
                    self.bring(world, h, id, here, spot);
                }
                continue;
            }
            // A creature torn down with its cell: drawn again.
            let cell = cell_at(world, here, spot);
            let Some((cell, &key)) = cell.and_then(|c| Some((c, self.active.get(&c)?))) else {
                continue;
            };
            let yaw = self.view.y.atan2(self.view.x);
            h.leave(id);
            let Some(rt) = h.runtime_mut() else {
                return;
            };
            let Some(base) = rt.base_of(id) else {
                self.driver.combat.dismiss(id);
                continue;
            };
            rt.set_reference_location(id, spot.to_array(), angle_of_yaw(yaw), cell);
            self.written.remove(&id);
            let shown = (cell, key);
            if !self.show_summon(world, h, id, (base, s.caster), shown, spot, yaw, None) {
                self.driver.combat.dismiss(id);
            }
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
        } else {
            let place = Place {
                space: here,
                at: spot,
                cell,
                radius: 0.0,
            };
            self.move_hidden(world, host, id, place, None, yaw);
            // The spot itself, not spread around it.
            self.nudge(world, host, id, place, spot, yaw);
        }
        self.dirty = true;
    }
}
