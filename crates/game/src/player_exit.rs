//! Where the player stands once off its furniture: the end of the exit
//! clip's root motion when there is room there, else beside the marker.
//!
//! The capsule sits inside the furniture's collision while the player is
//! on it, so it must be put somewhere free before the walk takes it again.
//! A spot is free when the capsule fits there, on the floor the furniture
//! stands on, with nothing (a wall) between it and the marker.
//!
//! Unverified choices: the engine's own rule for a blocked exit is not
//! known; `CLEARANCE`, `REACH_HEIGHT`, `FLOOR_UP`, `FLOOR_DOWN`
//! and the search rings are this engine's.

use glam::Vec3;
use sky_ai::furniture::{Marker, Side};
use sky_physics::{CollisionWorld, PlayerConfig};

/// How far above the floor the capsule is tried (rugs, uneven planks).
const CLEARANCE: f32 = 8.0;
/// The height over the floor of the look for a wall between the marker and
/// a spot: over chairs, benches and tables.
const REACH_HEIGHT: f32 = 90.0;
/// How far above and below the furniture's floor a spot's ground may be (a
/// bench's top, 34 up, is not the floor).
const FLOOR_UP: f32 = 20.0;
const FLOOR_DOWN: f32 = 64.0;
/// How far from the furniture's floor the ground under the marker may be
/// for the player to stay on it (a crafting station's user stands on the
/// floor; a chair's marker has the seat).
const MARKER_FLOOR: f32 = 8.0;
/// The search around the marker when neither the clip's end nor an entry
/// point is free: rings this far apart, this many of them, and this many
/// directions in each.
const RING_STEP: f32 = 24.0;
const RINGS: u8 = 8;
const DIRECTIONS: u8 = 16;

/// The feet of the player's capsule at `at` (x and y), on the floor of
/// `marker`, when it can stand there.
fn standing(
    world: &CollisionWorld,
    cfg: &PlayerConfig,
    me: u64,
    marker: &Marker,
    at: Vec3,
) -> Option<Vec3> {
    let floor = marker.entry.z;
    if !at.is_finite() || !floor.is_finite() {
        return None;
    }
    let ground = world.ground_below(at.with_z(floor + FLOOR_UP), FLOOR_UP + FLOOR_DOWN)?;
    let feet = at.with_z(ground);
    if world.capsule_blocked(feet + Vec3::Z * CLEARANCE, cfg.radius, cfg.height, Some(me)) {
        return None;
    }
    let from = marker.at.with_z(floor + REACH_HEIGHT);
    let way = feet.with_z(floor + REACH_HEIGHT) - from;
    if way.length() > 1.0 && world.world_ray(from, way, way.length()).is_some() {
        return None;
    }
    Some(feet)
}

/// Where the player `me` stands once off `marker`: at `clip_end` (where
/// the exit clip's root motion took it), else at the marker's entry point,
/// that of another side it allows, or the free spot nearest the first of
/// those. Without a clip end (a crafting station's exit has no root
/// motion) it stays on the marker when there is floor and room, else goes
/// to the free spot nearest it. The entry point when nothing is free.
pub fn exit_spot(
    world: &CollisionWorld,
    cfg: &PlayerConfig,
    me: u64,
    marker: &Marker,
    clip_end: Option<Vec3>,
) -> Vec3 {
    let sides = [Side::Front, Side::Left, Side::Right, Side::Behind];
    let entries = sides
        .into_iter()
        .filter(|s| marker.allows(*s))
        .map(|s| marker.entry_on(s));
    let found = match clip_end {
        Some(end) => [end, marker.entry]
            .into_iter()
            .chain(entries)
            .find_map(|at| standing(world, cfg, me, marker, at)),
        None => standing(world, cfg, me, marker, marker.at)
            .filter(|feet| (feet.z - marker.entry.z).abs() <= MARKER_FLOOR),
    };
    if let Some(feet) = found {
        return feet;
    }
    let want = clip_end.unwrap_or(marker.at);
    let mut around: Vec<Vec3> = (1..=RINGS)
        .flat_map(|r| {
            (0..DIRECTIONS).map(move |d| {
                let angle = std::f32::consts::TAU * f32::from(d) / f32::from(DIRECTIONS);
                let out = Vec3::new(angle.cos(), angle.sin(), 0.0) * RING_STEP * f32::from(r);
                marker.at + out
            })
        })
        .collect();
    // Of spots as near, the one nearer the entry point.
    let key = |p: &Vec3| {
        let d = p.truncate().distance(want.truncate());
        (d.round(), p.truncate().distance(marker.entry.truncate()))
    };
    around.sort_by(|a, b| {
        let (a, b) = (key(a), key(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    around
        .into_iter()
        .find_map(|at| standing(world, cfg, me, marker, at))
        .unwrap_or(marker.entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::furniture::MarkerUse;
    use sky_physics::LayerMask;
    use std::sync::Arc;

    const ME: u64 = 1;
    /// A bench: its marker at the origin, facing +x, entered from the
    /// front.
    fn marker() -> Marker {
        Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front)
    }

    fn insert(w: &mut CollisionWorld, centre: Vec3, half: Vec3) {
        w.insert_box(centre, half);
    }

    /// A floor at 0 and the bench itself (34 high) on the marker.
    fn room() -> CollisionWorld {
        let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
        let mut w = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        insert(
            &mut w,
            Vec3::new(0.0, 0.0, -50.0),
            Vec3::new(2000.0, 2000.0, 50.0),
        );
        insert(
            &mut w,
            Vec3::new(0.0, 0.0, 17.0),
            Vec3::new(20.0, 60.0, 17.0),
        );
        w
    }

    fn spot(mut w: CollisionWorld, clip_end: Option<Vec3>) -> (CollisionWorld, Vec3) {
        w.step();
        let cfg = PlayerConfig::default();
        let at = exit_spot(&w, &cfg, ME, &marker(), clip_end);
        assert!(
            !w.capsule_blocked(at + Vec3::Z * CLEARANCE, cfg.radius, cfg.height, Some(ME)),
            "blocked at {at}"
        );
        (w, at)
    }

    #[test]
    fn a_free_clip_end_is_where_the_player_stands() {
        let (_, at) = spot(room(), Some(Vec3::new(-55.0, 0.0, 3.0)));
        assert!(at.abs_diff_eq(Vec3::new(-55.0, 0.0, 0.0), 0.5), "{at}");
    }

    #[test]
    fn without_root_motion_a_free_marker_keeps_the_player() {
        // A crafting station: its user stands on the floor before it.
        let mut w = room();
        w.step();
        let cfg = PlayerConfig::default();
        let at_forge = Marker::new(Vec3::new(-60.0, 0.0, 0.0), 0.0, MarkerUse::Sit, Side::Front);
        let at = exit_spot(&w, &cfg, ME, &at_forge, None);
        assert!(at.abs_diff_eq(at_forge.at, 0.5), "{at}");
        // Blocked (the bench is on the marker): the nearest free spot.
        let (_, at) = spot(room(), None);
        let off = at.truncate().length();
        assert!((20.0..60.0).contains(&off), "{at}");
        assert!(at.z.abs() < 0.5, "{at}");
    }

    #[test]
    fn a_clip_end_in_a_table_or_behind_a_wall_goes_to_the_entry_point() {
        let end = Vec3::new(-80.0, 0.0, 0.0);
        let mut table = room();
        insert(
            &mut table,
            end + Vec3::Z * 25.0,
            Vec3::new(30.0, 30.0, 25.0),
        );
        let (_, at) = spot(table, Some(end));
        assert!(at.abs_diff_eq(marker().entry, 0.5), "{at}");
        let mut wall = room();
        insert(
            &mut wall,
            Vec3::new(-40.0, 0.0, 100.0),
            Vec3::new(2.0, 500.0, 100.0),
        );
        let (_, at) = spot(wall, Some(end));
        assert!(at.abs_diff_eq(marker().entry, 0.5), "{at}");
    }

    #[test]
    fn someone_on_the_entry_point_sends_it_to_the_nearest_free_spot() {
        let mut w = room();
        let cfg = PlayerConfig::default();
        w.set_actor(7, marker().entry, cfg.radius, cfg.height);
        let (_, at) = spot(w, Some(marker().entry));
        let off = at.truncate().distance(marker().entry.truncate());
        assert!((2.0 * cfg.radius - 1.0..60.0).contains(&off), "{at} {off}");
        // Beside the bench, on the floor, not on top of it.
        assert!(at.z.abs() < 0.5, "{at}");
    }
}
