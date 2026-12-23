//! The quest markers of the compass and the world map: where the targets
//! of the tracked quests ([`sky_runtime::Runtime::quest_targets`]) are;
//! and the compass's way to the player's own marker
//! ([`sky_runtime::Runtime::player_marker`]).
//!
//! A target in the player's space is pointed at where its reference is now.
//! One in another space: the door on the way there through the fewest load
//! doors ([`World::door_ways`]), the nearest when several do; none where no
//! doors lead. Unless the target ignores locks, the way through the fewest
//! locked doors is taken first, however long. The movie keeps a quest
//! marker that is off the compass at its edge.
//! Ways are searched on a worker, once for each pair of spaces until the
//! player's changes: a lock picked meanwhile is seen after that.
//!
//! The floating marker over a near target (`FloatingQuestMarker_mc` of
//! `hudmenu.swf`) is not drawn: the movie only shows and hides it by mode,
//! and no public source says where the game puts it.
//!
//! The player's marker is pointed at where it is when the player is in its
//! worldspace, or within the bounds of one that shares its map (a walled
//! city); elsewhere it shows the door on the way, as a quest target does.
//!
//! TODO(unverified): that the game treats the player's marker so.
//!
//! TODO(unverified): quest markers show at any distance and at full
//! strength; which of the ways through locks is shown when every way has
//! one; a key in the player's pockets does not open the way.
//!
//! # Sources
//!
//! `interface/hudmenu.swf`, its compiled ActionScript (docs/clean-room.md,
//! "The interface movies"): the marker clip's frames for a quest target, for
//! the door to one and for the player's marker (`PlayerSet`), and that the movie holds these at the compass's
//! ends. xEdit's record definitions for `QSTA`. The Creation Kit wiki,
//! "Quest Objectives Tab" (read in a web search's extract): without
//! "Compass Markers Ignore Locks" the path avoids locked doors "if possible".

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::{PlayerMarker, QuestTarget, Runtime};
use sky_ui::{CompassMarker, PLAYER_SET_FRAME, QUEST_DOOR_FRAME, QUEST_FRAME};
use sky_world::{DoorWay, World};

#[derive(Default)]
struct Way {
    /// The locked doors known, which the search spares.
    locked: HashSet<GlobalFormId>,
    found: Vec<DoorWay>,
    search: Option<Receiver<Vec<DoorWay>>>,
}

/// The ways found, kept while the player stays in one space.
#[derive(Default)]
pub struct QuestMarkers {
    from: Option<GlobalFormId>,
    /// By the target's space and whether locks are ignored.
    ways: HashMap<(GlobalFormId, bool), Way>,
    /// The worldspace whose map shows `from`, and `from`'s bounds (none
    /// indoors).
    around: Option<(GlobalFormId, Bounds)>,
}

type Bounds = ([f32; 2], [f32; 2]);

/// A place to mark for the targets.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestPlace {
    pub at: Vec3,
    /// The door on the way, not the target itself.
    pub door: bool,
    /// The objectives marked here: each quest and objective index.
    pub of: Vec<(GlobalFormId, u16)>,
}

impl Way {
    /// Takes what a search found. Whether to search again: every way goes
    /// through a locked door not spared yet.
    fn take(&mut self, mut found: Vec<DoorWay>, locked: impl Fn(GlobalFormId) -> bool) -> bool {
        let new: HashSet<_> = found
            .iter()
            .flat_map(|w| &w.through)
            .copied()
            .filter(|&d| !self.locked.contains(&d) && locked(d))
            .collect();
        let again = !found.is_empty()
            && found
                .iter()
                .all(|w| w.through.iter().any(|d| new.contains(d)));
        found.retain(|w| !w.through.iter().any(|d| new.contains(d)));
        self.found = found;
        self.locked.extend(new);
        again
    }
}

fn search(
    world: &Arc<World<'static>>,
    from: GlobalFormId,
    to: GlobalFormId,
    locked: HashSet<GlobalFormId>,
) -> Receiver<Vec<DoorWay>> {
    let (tx, rx) = channel();
    let world = Arc::clone(world);
    std::thread::spawn(move || {
        let _ = tx.send(world.door_ways(from, to, &locked));
    });
    rx
}

impl QuestMarkers {
    /// The spaces whose ways are kept.
    pub fn known(&self) -> usize {
        self.ways.len()
    }

    /// Whether a search is still out.
    pub fn searching(&self) -> bool {
        self.ways.values().any(|w| w.search.is_some())
    }

    /// Takes what the searches have found. Once a call, before any target
    /// is looked at: a search that ends between two would show one of them.
    fn collect(&mut self, world: &Arc<World<'static>>, rt: &Runtime) {
        let Some(from) = self.from else {
            return;
        };
        for (&(to, ignores_locks), way) in &mut self.ways {
            match way.search.as_ref().map(Receiver::try_recv) {
                Some(Ok(found)) => {
                    way.search = None;
                    if way.take(found, |d| !ignores_locks && rt.lock_level_of(d).is_some()) {
                        way.search = Some(search(world, from, to, way.locked.clone()));
                    }
                }
                // The worker died: there is no way to show.
                Some(Err(TryRecvError::Disconnected)) => way.search = None,
                Some(Err(TryRecvError::Empty)) | None => {}
            }
        }
    }

    /// Moves to the viewer's space, dropping the ways of the one left.
    fn stand_in(&mut self, world: &World<'_>, from: GlobalFormId) {
        if self.from == Some(from) {
            return;
        }
        self.from = Some(from);
        self.ways.clear();
        self.around = world.map_worldspace(from).ok().and_then(|map| {
            let bounds = world.worldspace(from).ok()?.bounds?;
            Some((map.id, bounds))
        });
    }

    /// The door to go through from `from` for `to`, the nearest to `at`;
    /// None while the way is searched, or where there is none.
    fn door(
        &mut self,
        world: &Arc<World<'static>>,
        (from, to): (GlobalFormId, GlobalFormId),
        ignores_locks: bool,
        at: Vec3,
    ) -> Option<Vec3> {
        let way = self.ways.entry((to, ignores_locks)).or_insert_with(|| Way {
            search: Some(search(world, from, to, HashSet::new())),
            ..Way::default()
        });
        way.found
            .iter()
            .map(|w| Vec3::from(w.position))
            .min_by(|a, b| a.distance_squared(at).total_cmp(&b.distance_squared(at)))
    }

    /// Whether a space's references are drawn where they are on the map
    /// or compass of `from`.
    fn in_view(world: &World<'_>, from: GlobalFormId, space: GlobalFormId, map: bool) -> bool {
        space == from || (map && world.map_worldspace(space).is_ok_and(|w| w.id == from))
    }

    /// Where `targets` are marked for a viewer at `at` in space `from`:
    /// its own place, or else the door on the way to it. With `map`,
    /// `from` is the worldspace of a map, which shows what is in the
    /// worldspaces that share it. Those at one place are one.
    pub fn places(
        &mut self,
        world: &Arc<World<'static>>,
        rt: &Runtime,
        targets: &[QuestTarget],
        (from, at): (GlobalFormId, Vec3),
        map: bool,
    ) -> Vec<QuestPlace> {
        self.stand_in(world, from);
        self.collect(world, rt);
        let mut shown: Vec<QuestPlace> = Vec::new();
        for target in targets {
            let id = target.reference;
            let space = rt.parent_cell(id).and_then(|c| world.space_of_cell_id(c));
            let Some(space) = space else {
                continue;
            };
            let (place, door) = if Self::in_view(world, from, space, map) {
                (rt.position(id).map(Vec3::from), false)
            } else {
                let door = self.door(world, (from, space), target.ignores_locks, at);
                (door, true)
            };
            let Some(place) = place.filter(|p| p.is_finite()) else {
                continue;
            };
            match shown.iter_mut().find(|p| p.at == place && p.door == door) {
                // An objective with several targets here is one still.
                Some(p) => {
                    for of in &target.of {
                        if !p.of.contains(of) {
                            p.of.push(*of);
                        }
                    }
                }
                None => shown.push(QuestPlace {
                    at: place,
                    door,
                    of: target.of.clone(),
                }),
            }
        }
        shown
    }

    /// Where the compass points for the player's marker.
    fn to_marker(
        &mut self,
        world: &Arc<World<'static>>,
        marker: PlayerMarker,
        (from, at): (GlobalFormId, Vec3),
    ) -> Option<Vec3> {
        let place = Vec3::from(marker.position);
        let inside = self.around.is_some_and(|(map, (lo, hi))| {
            map == marker.space
                && (lo[0]..=hi[0]).contains(&place.x)
                && (lo[1]..=hi[1]).contains(&place.y)
        });
        if from == marker.space || inside {
            return Some(place);
        }
        self.door(world, (from, marker.space), false, at)
    }

    /// The quest markers and the player's own for a player at `at` (feet)
    /// in space `from`.
    pub fn compass(
        &mut self,
        world: &Arc<World<'static>>,
        rt: &mut Runtime,
        from: GlobalFormId,
        at: Vec3,
    ) -> Vec<CompassMarker> {
        let targets = rt.quest_targets();
        let places = self.places(world, rt, &targets, (from, at), false);
        let pointing = |to: Vec3, frame: u16| {
            let d = to - at;
            CompassMarker {
                bearing: d.x.atan2(d.y).to_degrees().rem_euclid(360.0),
                alpha: 1.0,
                frame,
            }
        };
        let mut shown: Vec<CompassMarker> = places
            .iter()
            .map(|p| {
                let frame = if p.door {
                    QUEST_DOOR_FRAME
                } else {
                    QUEST_FRAME
                };
                pointing(p.at, frame)
            })
            .collect();
        let marker = rt.player_marker();
        if let Some(to) = marker.and_then(|m| self.to_marker(world, m, (from, at))) {
            shown.push(pointing(to, PLAYER_SET_FRAME));
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_world::testutil::{
        CELLAR, INN_FRONT_DOOR, INN_SWING_DOOR, TOWN, TOWN_INN_DOOR, doors_world,
    };

    #[test]
    fn a_way_through_a_lock_is_searched_again_to_spare_it() {
        let way = |doors: &[u32]| DoorWay {
            door: GlobalFormId(doors[0].into()),
            position: [0.0; 3],
            through: doors.iter().map(|&d| GlobalFormId(d.into())).collect(),
        };
        let (short, long) = (way(&[1]), way(&[2, 3]));
        let mut w = Way::default();
        assert!(w.take(vec![short.clone()], |d| d == short.door));
        assert!(w.found.is_empty() && w.locked.contains(&short.door));
        assert!(!w.take(vec![long.clone()], |d| d == short.door));
        assert_eq!(w.found, [long]);
        // Nothing but the lock: the way through it stands.
        assert!(!w.take(vec![short.clone()], |d| d == short.door));
        assert_eq!(w.found, [short]);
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
            markers.stand_in(&world, spaces.0);
            markers.collect(&world, &rt);
            let door = markers.door(&world, spaces, ignores, Vec3::ZERO);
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

    /// One objective with two targets behind one door is marked there once.
    #[test]
    fn two_targets_of_one_objective_behind_a_door_are_one_objective() {
        let world = doors_world().unwrap();
        let source = sky_papyrus::MemorySource::default();
        let log = sky_papyrus::MemoryLog::default();
        let rt = Runtime::new(Arc::clone(&world), source, log);
        let id = |local| GlobalFormId::new(0, local);
        let (quest, other) = (id(0x900), id(0x901));
        let target = |local, of: &[(GlobalFormId, u16)]| QuestTarget {
            reference: id(local),
            ignores_locks: false,
            of: of.to_vec(),
        };
        let mut targets = vec![
            target(INN_FRONT_DOOR, &[(quest, 10)]),
            target(INN_SWING_DOOR, &[(quest, 10)]),
        ];
        let mut markers = QuestMarkers::default();
        let from = (id(TOWN), Vec3::ZERO);
        let mut settled = |targets: &[QuestTarget]| loop {
            let places = markers.places(&world, &rt, targets, from, true);
            if !markers.searching() {
                return places;
            }
            std::thread::yield_now();
        };
        let places = settled(&targets);
        assert_eq!(places.len(), 1);
        assert!(places[0].door);
        assert_eq!(places[0].of, [(quest, 10)]);
        // Another quest's objective there is one more.
        targets[1].of.push((other, 10));
        assert_eq!(settled(&targets)[0].of, [(quest, 10), (other, 10)]);
    }

    /// A search that ends while the targets are gone over shows them all
    /// or none, so a list that is no longer searching is whole.
    #[test]
    fn a_search_that_ends_between_two_targets_leaves_neither_out() {
        let world = doors_world().unwrap();
        let source = sky_papyrus::MemorySource::default();
        let log = sky_papyrus::MemoryLog::default();
        let rt = Runtime::new(Arc::clone(&world), source, log);
        let id = |local| GlobalFormId::new(0, local);
        let target = |local, quest| QuestTarget {
            reference: id(local),
            ignores_locks: false,
            of: vec![(id(quest), 10)],
        };
        let targets = [target(INN_FRONT_DOOR, 0x900), target(INN_SWING_DOOR, 0x901)];
        for round in 0..1000 {
            let mut markers = QuestMarkers::default();
            let from = (id(TOWN), Vec3::ZERO);
            let places = loop {
                let places = markers.places(&world, &rt, &targets, from, true);
                if !markers.searching() {
                    break places;
                }
                std::thread::yield_now();
            };
            let of: Vec<_> = places.iter().flat_map(|p| &p.of).collect();
            assert_eq!(of.len(), 2, "round {round}");
        }
    }
}
