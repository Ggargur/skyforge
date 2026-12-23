//! The way from one space to another through load doors, by the doors'
//! records (`XTEL`), for the quest targets of the compass and the world map
//! and the player's marker on the compass.
//!
//! A space is an interior cell or a worldspace. A worldspace's load doors
//! are those of its persistent cells (the game's doors with `XTEL` are
//! persistent). The search goes from the target's space back to the
//! player's, so a way out of or into a house reads a few cells only. A
//! door's partner is the way back through it where its own `XTEL` leads
//! back. Each space's doors are read once; still, not for the frame thread.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;

use crate::scene::{FLAG_DELETED, decode_placed};
use crate::{CellSpace, World};

/// Spaces searched at most (vanilla has under a thousand).
const MAX_SPACES: usize = 4096;

/// A way to the target's space.
#[derive(Debug, Clone, PartialEq)]
pub struct DoorWay {
    /// The door to go through, in the space the search started from, and
    /// where its record puts it.
    pub door: GlobalFormId,
    pub position: [f32; 3],
    /// The doors gone through, this one first.
    pub through: Vec<GlobalFormId>,
}

impl World<'_> {
    /// The space `id` (a cell, or a reference in one) is in: the interior
    /// cell's id or the worldspace's.
    pub fn space_of_cell_id(&self, cell: GlobalFormId) -> Option<GlobalFormId> {
        Some(match self.cell_space(cell)? {
            CellSpace::Interior => cell,
            CellSpace::Exterior { world, .. } => world,
        })
    }

    /// Where the record of reference `id` puts it and where its `XTEL`
    /// leads; None for a deleted or unplaced one.
    fn placed_door(&self, id: GlobalFormId) -> Option<([f32; 3], Option<GlobalFormId>)> {
        let loc = *self.records.get(&id)?;
        let rec = self.record(id)?.ok()?;
        if rec.flags() & FLAG_DELETED != 0 {
            return None;
        }
        let body = sky_records::RecordBody::new(&rec).ok()?;
        let placed = decode_placed(&body).ok()?;
        let partner = placed.teleport.and_then(|t| {
            let d = self.order.resolve(loc.plugin as usize, t.destination.raw());
            d.ok().filter(|d| *d != GlobalFormId::NULL)
        });
        Some((placed.placement?.position, partner))
    }

    /// The load doors of `space` that have a way back: each with the door
    /// it leads to, one whose own `XTEL` leads into `space`.
    fn load_doors_of(&self, space: GlobalFormId) -> Arc<Vec<(GlobalFormId, GlobalFormId)>> {
        let cache = &self.lookups.doors;
        if let Some(found) = cache.lock().ok().and_then(|c| c.get(&space).cloned()) {
            return found;
        }
        let mut cells = self.persistent_cells(space);
        if cells.is_empty() {
            cells.push(space);
        }
        let doors: Vec<_> = cells
            .into_iter()
            .flat_map(|c| self.cell_refs(c).unwrap_or_default())
            .filter_map(|id| Some((id, self.placed_door(id)?.1?)))
            .filter(|&(_, back)| {
                let lead = self.placed_door(back).and_then(|d| d.1);
                let lead = lead.and_then(|d| self.reference_cell(d));
                lead.and_then(|c| self.space_of_cell_id(c)) == Some(space)
            })
            .collect();
        let doors = Arc::new(doors);
        if let Ok(mut c) = cache.lock() {
            c.insert(space, Arc::clone(&doors));
        }
        doors
    }

    /// The ways from space `from` into space `to` through the fewest of
    /// the `locked` doors, then the fewest load doors; empty when there is
    /// none, or the two are one space.
    pub fn door_ways(
        &self,
        from: GlobalFormId,
        to: GlobalFormId,
        locked: &HashSet<GlobalFormId>,
    ) -> Vec<DoorWay> {
        // Space -> (locks, doors) and the doors from it on to the target.
        let mut onward = HashMap::from([(to, ((0, 0), Vec::new()))]);
        let mut queue = BinaryHeap::from([Reverse(((0usize, 0usize), to))]);
        let mut found: Vec<DoorWay> = Vec::new();
        let mut best = (usize::MAX, usize::MAX);
        while let Some(Reverse((cost, space))) = queue.pop() {
            // What goes on from here costs more than `cost`.
            if from == to || cost >= best || onward.len() > MAX_SPACES {
                break;
            }
            let (known, rest): &((usize, usize), Vec<GlobalFormId>) = &onward[&space];
            if *known < cost {
                continue;
            }
            let rest = rest.clone();
            for &(_, back) in self.load_doors_of(space).iter() {
                let Some(beyond) = self
                    .reference_cell(back)
                    .and_then(|c| self.space_of_cell_id(c))
                else {
                    continue;
                };
                let next = (cost.0 + usize::from(locked.contains(&back)), cost.1 + 1);
                let through: Vec<_> = [back].into_iter().chain(rest.iter().copied()).collect();
                if beyond != from {
                    if onward.get(&beyond).is_none_or(|o| next < o.0) {
                        onward.insert(beyond, (next, through));
                        queue.push(Reverse((next, beyond)));
                    }
                } else if next <= best
                    && let Some((position, _)) = self.placed_door(back)
                {
                    if next < best {
                        best = next;
                        found.clear();
                    }
                    if found.iter().all(|w| w.door != back) {
                        found.push(DoorWay {
                            door: back,
                            position,
                            through,
                        });
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn id(local: u32) -> GlobalFormId {
        GlobalFormId::new(0, local)
    }

    fn doors(ways: &[DoorWay]) -> Vec<GlobalFormId> {
        ways.iter().map(|w| w.door).collect()
    }

    #[test]
    fn the_way_goes_door_by_door_into_a_house_and_out() {
        let world = doors_world().unwrap();
        let none = HashSet::new();
        let (town, cellar, inn) = (id(TOWN), id(CELLAR), id(INN));
        // Out of the cellar to the town: the cellar's door, then the inn's.
        let out = world.door_ways(cellar, town, &none);
        assert_eq!(doors(&out), [id(CELLAR_DOOR)]);
        assert_eq!(out[0].through.len(), 2);
        // From the town into the cellar: the inn's door in the town.
        let into = world.door_ways(town, cellar, &none);
        assert_eq!(doors(&into), [id(TOWN_INN_DOOR)]);
        assert_eq!(into[0].through, [id(TOWN_INN_DOOR), id(INN_CELLAR_DOOR)]);
        assert!(world.door_ways(inn, inn, &none).is_empty());
        // A locked door is still the way when it is the only one.
        let locked = HashSet::from([id(INN_CELLAR_DOOR)]);
        assert_eq!(world.door_ways(town, cellar, &locked), into);
    }

    #[test]
    fn the_fewest_locks_come_before_the_fewest_doors() {
        let world = ways_world().unwrap();
        let (from, to) = (id(1), id(3));
        // The third cell's door 0x32 leads to a door that does not lead
        // back: not a way in.
        let open = world.door_ways(from, to, &HashSet::new());
        assert_eq!(doors(&open), [id(0x11)]);
        assert_eq!(open[0].through, [id(0x11), id(0x22)]);
        // Both ways meet a lock at 0x22; only the short one has another.
        let locked = HashSet::from([id(0x11), id(0x22)]);
        let round = world.door_ways(from, to, &locked);
        assert_eq!(doors(&round), [id(0x12)]);
        assert_eq!(round[0].through, [id(0x12), id(0x42), id(0x22)]);
    }
}
