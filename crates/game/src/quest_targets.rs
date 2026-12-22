//! The compass's quest markers: where the targets of the tracked quests
//! ([`sky_runtime::Runtime::quest_targets`]) are.
//!
//! A target in the player's space is pointed at where its reference is now.
//! One in another space: the door on the way there through the fewest load
//! doors ([`World::door_ways`]), the nearest when several do; none where no
//! doors lead. Unless the target ignores locks, no way goes through a
//! locked door. The movie keeps a quest marker that is off the compass at
//! its edge. Ways are searched on a worker, once for each pair of spaces
//! until the player's changes: a lock picked meanwhile is seen after that.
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
//! ends. xEdit's record definitions for `QSTA`.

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
    search: Option<Receiver<Vec<DoorWay>>>,
}

/// The ways found, kept while the player stays in one space.
#[derive(Default)]
pub struct QuestMarkers {
    from: Option<GlobalFormId>,
    /// By the target's space and whether locks are ignored.
    ways: HashMap<(GlobalFormId, bool), Way>,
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
        let way = self
            .ways
            .entry((to, ignores_locks))
            .or_insert_with(|| Way {
                search: Some(search(world, from, to, HashSet::new())),
                ..Way::default()
            });
        if let Some(found) = way.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
            way.search = None;
            let locked: Vec<_> = found
                .iter()
                .flat_map(|w| &w.through)
                .copied()
                .filter(|&d| !ignores_locks && rt.lock_level_of(d).is_some())
                .collect();
            way.found = found;
            way.found
                .retain(|w| !w.through.iter().any(|d| locked.contains(d)));
            // Every way has a lock: look for one round them.
            if way.found.is_empty() && !locked.is_empty() {
                way.barred.extend(locked);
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
            let space = rt
                .parent_cell(id)
                .and_then(|c| world.space_of_cell_id(c));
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
    fn a_way_through_a_locked_door_is_only_for_targets_that_ignore_locks() {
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
        // The cellar's door in the inn is locked.
        assert_eq!(settled(false), None);
        let inn_door = world.door_ways(id(TOWN), id(CELLAR), &HashSet::new());
        assert_eq!(inn_door[0].door, id(TOWN_INN_DOOR));
        assert_eq!(settled(true), Some(inn_door[0].position.into()));
    }
}
