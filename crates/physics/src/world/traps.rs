//! Who the striking parts of traps touch: the colliders on the trap layer
//! that a graph moves, against the characters' capsules. Only the traps
//! asked about are looked at.

use glam::Vec3;
use rapier3d::parry::bounding_volume::BoundingVolume;
use rapier3d::parry::query;

use super::CollisionWorld;
use crate::units::{game_point, to_havok};

/// How far (game units) a part still touches: the character controller
/// keeps the player a skin's width off what it walks into.
const REACH: f32 = 4.0;

/// A trap's part against a character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrapContact {
    /// The instance of the trap.
    pub trap: u64,
    /// The character ([`CollisionWorld::set_actor`]).
    pub actor: u64,
    /// The part's point nearest or deepest in the capsule (game units).
    pub point: Vec3,
    /// How far that point of the part moved when it was last placed.
    pub motion: Vec3,
}

impl CollisionWorld {
    /// The characters the trap-layer parts of the instances `traps` touch,
    /// one contact for each pair, in a fixed order.
    pub fn trap_contacts(&self, traps: &[u64]) -> Vec<TrapContact> {
        let mut out = Vec::new();
        let reach = to_havok(REACH);
        for &trap in traps {
            let Some(e) = self.by_key.get(&trap).and_then(|&i| self.entries.get(i)) else {
                continue;
            };
            let parts: Vec<_> = e
                .traps
                .iter()
                .filter_map(|&(h, before)| {
                    let c = self.physics.colliders.get(h)?;
                    c.is_enabled()
                        .then(|| (c, before, c.compute_aabb().loosened(reach)))
                })
                .collect();
            if parts.is_empty() {
                continue;
            }
            let mut found: Vec<(u64, f32, TrapContact)> = Vec::new();
            for (&actor, a) in &self.actors {
                let Some(body) = self.physics.colliders.get(a.handle) else {
                    continue;
                };
                let bounds = body.compute_aabb();
                for &(part, before, ref near) in &parts {
                    if !near.intersects(&bounds) {
                        continue;
                    }
                    let Ok(Some(c)) = query::contact(
                        part.position(),
                        part.shape(),
                        body.position(),
                        body.shape(),
                        reach,
                    ) else {
                        continue;
                    };
                    if found.iter().any(|f| f.0 == actor && f.1 <= c.dist) {
                        continue;
                    }
                    found.retain(|f| f.0 != actor);
                    let was = before * part.position().inverse() * c.point1;
                    found.push((
                        actor,
                        c.dist,
                        TrapContact {
                            trap,
                            actor,
                            point: game_point(c.point1),
                            motion: game_point(c.point1) - game_point(was),
                        },
                    ));
                }
            }
            found.sort_unstable_by_key(|f| f.0);
            out.extend(found.into_iter().map(|f| f.2));
        }
        out
    }
}
