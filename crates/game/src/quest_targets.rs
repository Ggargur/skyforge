//! The compass's quest markers: where the targets of the tracked quests
//! ([`sky_runtime::Runtime::quest_targets`]) are.
//!
//! A target in the player's space is pointed at where its reference is now.
//! One in another space: the door on the way there through the fewest load
//! doors ([`World::door_ways`]), the nearest when several do; none where no
//! doors lead. Unless the target ignores locks, a way round the locked
//! doors is taken when there is one, however long, and else the way through
//! them. The movie keeps a quest marker that is off the compass at its edge.
//! Ways are searched on a worker, once for each pair of spaces until the
//! player's changes: a lock picked meanwhile is seen after that.
//!
//! The floating marker over a near target (`FloatingQuestMarker_mc` of
//! `hudmenu.swf`) is not drawn: the movie only shows and hides it by mode,
//! and no public source says where the game puts it.
//!
//! TODO(unverified): quest markers show at any distance and at full
//! strength; a key in the player's pockets does not open the way.
//!
//! # Sources
//!
//! `interface/hudmenu.swf`, its compiled ActionScript (docs/clean-room.md,
//! "The interface movies"): the marker clip's frames for a quest target and
//! for the door to one, and that the movie holds these at the compass's
//! ends. xEdit's record definitions for `QSTA`. The Creation Kit wiki,
//! "Quest Objectives Tab" (read in a web search's extract): without
//! "Compass Markers Ignore Locks" the path avoids locked doors "if possible".

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_ui::{CompassMarker, QUEST_DOOR_FRAME, QUEST_FRAME};
use sky_world::{DoorWay, World};

#[derive(Default)]
struct Way {
    /// Locked doors the search goes round.
    barred: HashSet<GlobalFormId>,
    found: Vec<DoorWay>,
    /// The fewest doors, locks or not: taken when there is no way round.
    through_locks: Vec<DoorWay>,
    search: Option<Receiver<Vec<DoorWay>>>,
}

/// The ways found, kept while the player stays in one space.
#[derive(Default)]
pub struct QuestMarkers {
    from: Option<GlobalFormId>,
    /// By the target's space and whether locks are ignored.
    ways: HashMap<(GlobalFormId, bool), Way>,
}

impl Way {
    /// Takes what a search found. Whether to search again, round the
    /// locked doors that every way found goes through.
    fn take(&mut self, found: Vec<DoorWay>, locked: impl Fn(GlobalFormId) -> bool) -> bool {
        if self.barred.is_empty() {
            self.through_locks = found.clone();
        }
        let doors = found.iter().flat_map(|w| &w.through).copied();
        let locked: HashSet<_> = doors.filter(|&d| locked(d)).collect();
        self.found = found;
        self.found
            .retain(|w| !w.through.iter().any(|d| locked.contains(d)));
        if !self.found.is_empty() {
            return false;
        }
        if locked.is_empty() {
            self.found = std::mem::take(&mut self.through_locks);
            return false;
        }
        self.barred.extend(locked);
        true
    }
}

fn search(
    world: &Arc<World<'static>>,
    from: GlobalFormId,
    to: GlobalFormId,
    barred: HashSet<GlobalFormId>,
) -> Receiver<Vec<DoorWay>> {
    let (tx, rx) = channel();
    let world = Arc::clone(world);
    std::thread::spawn(move || {
        let _ = tx.send(world.door_ways(from, to, &barred));
    });
    rx
}

impl QuestMarkers {
    /// Whether a search is still out.
    pub fn searching(&self) -> bool {
        self.ways.values().any(|w| w.search.is_some())
    }

    /// The door to go through from `from` for `to`, the nearest to `at`;
    /// None while the way is searched, or where there is none.
    fn door(
        &mut self,
        world: &Arc<World<'static>>,
        rt: &Runtime,
        (from, to): (GlobalFormId, GlobalFormId),
        ignores_locks: bool,
        at: Vec3,
    ) -> Option<Vec3> {
        let way = self.ways.entry((to, ignores_locks)).or_insert_with(|| Way {
            search: Some(search(world, from, to, HashSet::new())),
            ..Way::default()
        });
        if let Some(found) = way.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
            way.search = None;
            if way.take(found, |d| !ignores_locks && rt.lock_level_of(d).is_some()) {
                way.search = Some(search(world, from, to, way.barred.clone()));
            }
        }
        way.found
            .iter()
            .map(|w| Vec3::from(w.position))
            .min_by(|a, b| a.distance_squared(at).total_cmp(&b.distance_squared(at)))
    }

    /// The quest markers for a player at `at` (feet) in space `from`.
    pub fn compass(
        &mut self,
        world: &Arc<World<'static>>,
        rt: &mut Runtime,
        from: GlobalFormId,
        at: Vec3,
    ) -> Vec<CompassMarker> {
        if self.from != Some(from) {
            self.from = Some(from);
            self.ways.clear();
        }
        let marker = |to: Vec3, frame: u16| {
            let d = to - at;
            d.is_finite().then(|| CompassMarker {
                bearing: d.x.atan2(d.y).to_degrees().rem_euclid(360.0),
                alpha: 1.0,
                frame,
            })
        };
        let mut shown: Vec<CompassMarker> = Vec::new();
        for target in rt.quest_targets() {
            let id = target.reference;
            let space = rt.parent_cell(id).and_then(|c| world.space_of_cell_id(c));
            let Some(space) = space else {
                continue;
            };
            if space == from {
                let place = rt.position(id);
                shown.extend(place.and_then(|p| marker(p.into(), QUEST_FRAME)));
                continue;
            }
            let door = self.door(world, rt, (from, space), target.ignores_locks, at);
            shown.extend(door.and_then(|p| marker(p, QUEST_DOOR_FRAME)));
        }
        // Targets behind one door are one marker.
        let mut seen = HashSet::new();
        shown.retain(|m| seen.insert((m.bearing.to_bits(), m.frame)));
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_world::testutil::{CELLAR, TOWN, TOWN_INN_DOOR, doors_world};

    #[test]
    fn a_longer_way_round_a_locked_door_comes_before_the_way_through_it() {
        let way = |doors: &[u32]| DoorWay {
            door: GlobalFormId(doors[0].into()),
            position: [0.0; 3],
            through: doors.iter().map(|&d| GlobalFormId(d.into())).collect(),
        };
        let (short, long) = (way(&[1]), way(&[2, 3]));
        let mut w = Way::default();
        assert!(w.take(vec![short.clone()], |d| d == short.door));
        assert!(w.found.is_empty() && w.barred.contains(&short.door));
        assert!(!w.take(vec![long.clone()], |d| d == short.door));
        assert_eq!(w.found, [long]);
    }

    #[test]
    fn a_locked_door_is_on_the_way_when_there_is_no_way_round() {
        let world = doors_world().unwrap();
        let source = sky_papyrus::MemorySource::default();
        let log = sky_papyrus::MemoryLog::default();
        let rt = Runtime::new(Arc::clone(&world), source, log);
        let id = |local| GlobalFormId::new(0, local);
        let spaces = (id(TOWN), id(CELLAR));
        let mut markers = QuestMarkers::default();
        let mut settled = |ignores| loop {
            let door = markers.door(&world, &rt, spaces, ignores, Vec3::ZERO);
            if !markers.searching() {
                return door;
            }
            std::thread::yield_now();
        };
        // The cellar's door in the inn is locked, and the only one.
        let inn_door = world.door_ways(id(TOWN), id(CELLAR), &HashSet::new());
        assert_eq!(inn_door[0].door, id(TOWN_INN_DOOR));
        assert!(rt.lock_level_of(inn_door[0].through[1]).is_some());
        for ignores_locks in [false, true] {
            assert_eq!(settled(ignores_locks), Some(inn_door[0].position.into()));
        }
    }
}
