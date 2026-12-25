//! Actors open the inner doors in their way (issue #140).
//!
//! An inner door (a `DOOR` reference with no teleport: a room's door, the
//! Bannered Mare's upstairs doors) stands on the navmesh. Its navmesh is
//! not cut by it, so paths run through it, and it is not in the navmesh's
//! door list (that lists load doors). Its closed collision blocks the
//! way, so an actor whose path goes through a closed door opens it, as
//! the original's actors do. One whose race has "Can't Open Doors"
//! (skeevers, spiders, dogs; [`race_opens_doors`]) opens none.
//!
//! [`DoorUse::step`] picks, each tick, the closed, unlocked inner doors a
//! walking actor is about to go through: the door's middle within
//! [`REACH`] of the feet in plan and [`DOOR_HEIGHT`] above or
//! [`DOOR_BELOW`] below them, and the actor's way to its next corner
//! passing within [`PASS`] of it. A door an actor opened closes again
//! once nobody (actor or player) has been within [`REACH`] for
//! [`CLOSE_AFTER`] seconds.
//!
//! A door counts as opened by an actor only once the opening took
//! ([`DoorUse::opened_by`]). One that refused ([`DoorUse::refused`]:
//! `BlockActivation`, a lock the runtime knows of) or that was shut
//! again before it was ever seen open (its `OnActivate` script closing
//! or relocking it) is left alone for [`RETRY_AFTER`] seconds, so a
//! stuck actor does not activate it every tick. A door seen open and then
//! closed by someone else (the player shutting it behind an actor) is
//! opened again right away, as the original's actors do (#147).
//!
//! The driver opens a door through the runtime when it runs (an
//! activation by the actor: the default processing swings it, the
//! door's scripts get `OnActivate`, and the host follows the open state
//! with its collision); without one it switches the door's collision
//! off and on itself.
//!
//! Unverified: the reach, the pass distance, closing the doors behind
//! (and the delay), and locked doors staying shut (no key is looked
//! for).

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::actors::RACE_CANT_OPEN_DOORS;
use sky_records::{Race, RecordView, Refr, field::decode_bounds};
use sky_world::{CellScene, World};

use crate::adapt::{is_visible, model_matrix};

/// How near (in plan) an actor's feet come to a door's middle before it
/// opens it.
pub const REACH: f32 = 128.0;
/// How near an actor's way to its next corner passes a door's middle for
/// the door to be in its way.
pub const PASS: f32 = 64.0;
/// A door's middle is at most this far above the feet ...
pub const DOOR_HEIGHT: f32 = 160.0;
/// ... and this far below.
pub const DOOR_BELOW: f32 = 32.0;
/// Seconds with nobody near before a door an actor opened closes.
pub const CLOSE_AFTER: f32 = 3.0;
/// Seconds a door that refused to open, or was shut again by someone
/// else, is not asked to open.
pub const RETRY_AFTER: f32 = 5.0;

/// A door inside a cell. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct InnerDoor {
    pub reference: GlobalFormId,
    /// The middle of its bounds, in the world.
    pub middle: Vec3,
    /// Locked as placed (`XLOC`); the runtime's lock wins when it runs.
    pub locked: bool,
}

/// The inner doors of `scene`: its visible `DOOR` references with no
/// teleport.
pub fn inner_doors(world: &World<'_>, scene: &CellScene) -> Vec<InnerDoor> {
    scene
        .instances
        .iter()
        .filter(|i| &i.base_type.0 == b"DOOR" && i.teleport.is_none() && is_visible(&i.flags))
        .map(|i| {
            let local = world
                .with_record(i.base, |_, body| {
                    Subrecords::new(body.data())
                        .filter_map(Result::ok)
                        .find(|s| &s.signature.0 == b"OBND")
                        .and_then(|s| decode_bounds(s.data).ok())
                })
                .and_then(Result::ok)
                .flatten()
                .map_or(Vec3::ZERO, |b| {
                    (Vec3::from(b.min.map(f32::from)) + Vec3::from(b.max.map(f32::from))) * 0.5
                });
            let locked = world
                .with_record(i.reference, |_, body| {
                    Refr::decode(body, false).ok().map(|r| r.0.lock.is_some())
                })
                .and_then(Result::ok)
                .flatten()
                .unwrap_or(false);
            InnerDoor {
                reference: i.reference,
                middle: model_matrix(&i.transform).transform_point3(local),
                locked,
            }
        })
        .collect()
}

/// Whether actors of `race` open doors: its `DATA` flags lack "Can't Open
/// Doors". One whose race cannot be read does.
pub fn race_opens_doors(world: &World<'_>, race: GlobalFormId) -> bool {
    let flags = world.with_record(race, |info, body| {
        (info.signature.0 == *b"RACE")
            .then(|| Race::decode(body, info.localized).ok())
            .flatten()
            .and_then(|r| r.data.map(|d| d.flags))
    });
    let flags = flags.and_then(Result::ok).flatten();
    flags.is_none_or(|f| f & RACE_CANT_OPEN_DOORS == 0)
}

/// Whether an actor with its feet at `feet`, heading for `next`, is about
/// to go through a door whose middle is at `door`.
pub fn in_the_way(door: Vec3, feet: Vec3, next: Vec3) -> bool {
    let up = door.z - feet.z;
    if !(-DOOR_BELOW..=DOOR_HEIGHT).contains(&up) {
        return false;
    }
    let (d, a, b) = (door.truncate(), feet.truncate(), next.truncate());
    if a.distance(d) > REACH {
        return false;
    }
    distance_to_segment(d, a, b) <= PASS
}

fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

/// What [`DoorUse::step`] asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DoorWork {
    /// Doors to open, each with the actor that opens it.
    pub open: Vec<(GlobalFormId, GlobalFormId)>,
    /// Doors an actor opened that nobody is near any more, each with the
    /// actor that opened it.
    pub close: Vec<(GlobalFormId, GlobalFormId)>,
}

/// The inner doors of the loaded cells and the ones actors opened. See
/// the module docs.
#[derive(Debug, Clone, Default)]
pub struct DoorUse {
    cells: HashMap<GlobalFormId, Vec<InnerDoor>>,
    /// Doors actors opened: who opened each, the seconds nobody has been
    /// near, and whether it was seen open since.
    opened: HashMap<GlobalFormId, (GlobalFormId, f32, bool)>,
    /// Doors not to ask to open: the seconds left.
    waiting: HashMap<GlobalFormId, f32>,
}

impl DoorUse {
    pub fn set_cell(&mut self, cell: GlobalFormId, doors: Vec<InnerDoor>) {
        self.cells.insert(cell, doors);
    }

    pub fn remove_cell(&mut self, cell: GlobalFormId) {
        if let Some(doors) = self.cells.remove(&cell) {
            for d in doors {
                self.opened.remove(&d.reference);
                self.waiting.remove(&d.reference);
            }
        }
    }

    /// Whether an actor opened `door` (and it has not closed since).
    pub fn opened(&self, door: GlobalFormId) -> bool {
        self.opened.contains_key(&door)
    }

    /// `who` opened `door`, as [`DoorUse::step`] asked: it closes once
    /// nobody is near.
    pub fn opened_by(&mut self, door: GlobalFormId, who: GlobalFormId) {
        self.waiting.remove(&door);
        self.opened.insert(door, (who, 0.0, false));
    }

    /// `door` did not open when asked: it is not asked again for
    /// [`RETRY_AFTER`] seconds.
    pub fn refused(&mut self, door: GlobalFormId) {
        self.opened.remove(&door);
        self.waiting.insert(door, RETRY_AFTER);
    }

    /// One tick of `dt` seconds: `walkers` are the moving actors (feet,
    /// next corner), `near` everyone who keeps a door open (actors and
    /// the player), `state(door)` the door's (open, locked) now; None
    /// when nobody else moves doors (no runtime): open when an actor
    /// opened it, locked as placed. The caller opens each door asked for
    /// and reports it with [`DoorUse::opened_by`] or [`DoorUse::refused`].
    pub fn step(
        &mut self,
        walkers: &[(GlobalFormId, Vec3, Vec3)],
        near: &[Vec3],
        state: &mut dyn FnMut(&InnerDoor) -> Option<(bool, bool)>,
        dt: f32,
    ) -> DoorWork {
        let mut work = DoorWork::default();
        self.waiting.retain(|_, left| {
            *left -= dt;
            *left > 0.0
        });
        for d in self.cells.values().flatten() {
            let (open, locked) =
                state(d).unwrap_or((self.opened.contains_key(&d.reference), d.locked));
            if let Some((who, idle, seen)) = self.opened.get_mut(&d.reference) {
                if !open {
                    // Shut again before it was ever seen open: its own
                    // script, which would shut it each time; not asked
                    // again for a while. Shut later by someone else
                    // (the player): opened again when in the way.
                    if !*seen {
                        self.waiting.insert(d.reference, RETRY_AFTER);
                    }
                    self.opened.remove(&d.reference);
                } else {
                    *seen = true;
                    let anyone = near
                        .iter()
                        .any(|p| p.truncate().distance(d.middle.truncate()) <= REACH);
                    *idle = if anyone { 0.0 } else { *idle + dt };
                    if *idle > CLOSE_AFTER {
                        work.close.push((d.reference, *who));
                        self.opened.remove(&d.reference);
                    }
                    continue;
                }
            }
            if open || locked || self.waiting.contains_key(&d.reference) {
                continue;
            }
            if let Some(&(who, ..)) = walkers
                .iter()
                .find(|(_, feet, next)| in_the_way(d.middle, *feet, *next))
            {
                work.open.push((d.reference, who));
            }
        }
        work
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(id: u32) -> GlobalFormId {
        GlobalFormId::new(0, id)
    }

    fn door() -> InnerDoor {
        InnerDoor {
            reference: g(0xD),
            middle: Vec3::new(0.0, 0.0, 60.0),
            locked: false,
        }
    }

    #[test]
    fn a_door_is_in_the_way_of_a_walk_through_it() {
        let d = Vec3::new(0.0, 0.0, 60.0);
        // Walking toward it along +x, on its floor.
        assert!(in_the_way(
            d,
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0)
        ));
        // Walking past it, a wall's length away.
        assert!(!in_the_way(
            d,
            Vec3::new(-100.0, 150.0, 0.0),
            Vec3::new(200.0, 150.0, 0.0)
        ));
        // Heading away from it.
        assert!(!in_the_way(
            d,
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(-300.0, 0.0, 0.0)
        ));
        // Too far yet.
        assert!(!in_the_way(
            d,
            Vec3::new(-400.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0)
        ));
        // On the floor below.
        assert!(!in_the_way(
            d,
            Vec3::new(-100.0, 0.0, -290.0),
            Vec3::new(200.0, 0.0, -290.0)
        ));
    }

    /// Issue #140: a closed, unlocked door in a walker's way opens; once
    /// nobody is near it closes again. A locked one stays shut.
    #[test]
    fn walkers_open_doors_and_they_close_behind() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        let mut open = false;
        let w = u.step(&[walker], &[walker.1], &mut |_| Some((open, false)), 0.1);
        assert_eq!(w.open, [(g(0xD), g(0xA))]);
        assert!(!u.opened(g(0xD)), "not until it took");
        u.opened_by(g(0xD), g(0xA));
        assert!(u.opened(g(0xD)));
        open = true;
        // Passing through: kept open.
        for _ in 0..50 {
            let w = u.step(
                &[],
                &[Vec3::new(50.0, 0.0, 0.0)],
                &mut |_| Some((open, false)),
                0.1,
            );
            assert_eq!(w, DoorWork::default());
        }
        // Gone: it closes after the delay.
        let mut closed_after = None;
        for k in 0..100 {
            let w = u.step(
                &[],
                &[Vec3::new(900.0, 0.0, 0.0)],
                &mut |_| Some((open, false)),
                0.1,
            );
            if w.close == [(g(0xD), g(0xA))] {
                closed_after = Some(k as f32 * 0.1);
                break;
            }
        }
        let t = closed_after.expect("closed");
        assert!((CLOSE_AFTER - 0.2..=CLOSE_AFTER + 0.2).contains(&t), "{t}");
        assert!(!u.opened(g(0xD)));
        // Locked: nothing.
        let w = u.step(&[walker], &[], &mut |_| Some((false, true)), 0.1);
        assert!(w.open.is_empty());
    }

    /// With nobody else moving doors, the actors' own opening is the
    /// door's state.
    #[test]
    fn without_a_runtime_the_doors_state_is_the_actors() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        let w = u.step(&[walker], &[walker.1], &mut |_| None, 0.1);
        assert_eq!(w.open.len(), 1);
        u.opened_by(g(0xD), g(0xA));
        let w = u.step(&[walker], &[walker.1], &mut |_| None, 0.1);
        assert_eq!(w, DoorWork::default());
        let mut locked = door();
        locked.locked = true;
        u.set_cell(g(1), vec![locked]);
        u.opened.clear();
        assert_eq!(
            u.step(&[walker], &[], &mut |_| None, 0.1),
            DoorWork::default()
        );
    }

    /// A door already open (by the player, a script) is left alone.
    #[test]
    fn open_doors_are_not_touched() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        for _ in 0..100 {
            assert_eq!(
                u.step(&[walker], &[], &mut |_| Some((true, false)), 0.1),
                DoorWork::default()
            );
        }
        u.remove_cell(g(1));
        assert_eq!(
            u.step(&[walker], &[], &mut |_| Some((false, false)), 0.1),
            DoorWork::default()
        );
    }

    /// PR #149 review: a door that refuses (`BlockActivation`) is not
    /// asked again every tick while the actor stands stuck at it.
    #[test]
    fn a_refused_door_waits_before_it_is_asked_again() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        let mut asked = 0;
        // One second at 60 frames a second, the door refusing each time.
        for _ in 0..60 {
            let w = u.step(
                &[walker],
                &[walker.1],
                &mut |_| Some((false, false)),
                1.0 / 60.0,
            );
            for (d, _) in w.open {
                asked += 1;
                u.refused(d);
            }
        }
        assert_eq!(asked, 1);
        assert!(!u.opened(g(0xD)));
        // After the wait it is tried again.
        let mut again = false;
        for _ in 0..(RETRY_AFTER * 60.0) as usize + 2 {
            let w = u.step(
                &[walker],
                &[walker.1],
                &mut |_| Some((false, false)),
                1.0 / 60.0,
            );
            again |= !w.open.is_empty();
        }
        assert!(again);
    }

    /// #147: a door the player shuts behind an actor that opened it is
    /// opened again at once, not after the script case's wait.
    #[test]
    fn a_door_the_player_shuts_is_reopened_at_once() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        let w = u.step(&[walker], &[walker.1], &mut |_| Some((false, false)), 0.1);
        assert_eq!(w.open, [(g(0xD), g(0xA))]);
        u.opened_by(g(0xD), g(0xA));
        // Seen open for a while.
        for _ in 0..5 {
            let w = u.step(&[], &[walker.1], &mut |_| Some((true, false)), 0.1);
            assert_eq!(w, DoorWork::default());
        }
        // The player shuts it: the actor still in its way opens it again.
        let w = u.step(&[walker], &[walker.1], &mut |_| Some((false, false)), 0.1);
        assert_eq!(w.open, [(g(0xD), g(0xA))]);
    }

    /// PR #149 review: a door whose own script shuts it again as it opens
    /// is not reopened every tick either.
    #[test]
    fn a_door_shut_again_by_its_script_waits_too() {
        let mut u = DoorUse::default();
        u.set_cell(g(1), vec![door()]);
        let walker = (
            g(0xA),
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
        );
        let mut asked = 0;
        for _ in 0..60 {
            // The opening takes, then the script closes it before the
            // next tick reads it.
            let w = u.step(
                &[walker],
                &[walker.1],
                &mut |_| Some((false, false)),
                1.0 / 60.0,
            );
            for (d, who) in w.open {
                asked += 1;
                u.opened_by(d, who);
            }
        }
        assert_eq!(asked, 1);
        assert!(!u.opened(g(0xD)));
    }
}
