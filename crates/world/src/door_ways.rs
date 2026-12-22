//! The way from one space to another through load doors, by the doors'
//! records (`XTEL`), for the compass's quest targets.
//!
//! A space is an interior cell or a worldspace. A worldspace's load doors
//! are those of its persistent cells (the game's doors with `XTEL` are
//! persistent). The search goes from the target's space back to the
//! player's, so a way out of or into a house reads a few cells only, and
//! takes a door's partner as the way back through it. Each space's doors
//! are read once; still, not for the frame thread.

use std::collections::{HashMap, HashSet, VecDeque};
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

    /// The load doors of `space`: each with the door it leads to.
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
            .collect();
        let doors = Arc::new(doors);
        if let Ok(mut c) = cache.lock() {
            c.insert(space, Arc::clone(&doors));
        }
        doors
    }

    /// The ways from space `from` into space `to` through the fewest load
    /// doors, none of them one of `barred`; empty when there is none, or
    /// the two are one space.
    pub fn door_ways(
        &self,
        from: GlobalFormId,
        to: GlobalFormId,
        barred: &HashSet<GlobalFormId>,
    ) -> Vec<DoorWay> {
        // Space -> the doors from it on to the target.
        let mut onward: HashMap<GlobalFormId, Vec<GlobalFormId>> = HashMap::new();
        onward.insert(to, Vec::new());
        let mut queue = VecDeque::from([to]);
        let mut found: Vec<DoorWay> = Vec::new();
        while let Some(space) = queue.pop_front() {
            if from == to || onward.len() > MAX_SPACES {
                break;
            }
            let rest = onward[&space].clone();
            if found.first().is_some_and(|w| w.through.len() <= rest.len()) {
                break;
            }
            for &(_, back) in self.load_doors_of(space).iter() {
                let Some(beyond) = self
                    .reference_cell(back)
                    .and_then(|c| self.space_of_cell_id(c))
                else {
                    continue;
                };
                if barred.contains(&back) || (beyond != from && onward.contains_key(&beyond)) {
                    continue;
                }
                let through: Vec<_> = [back].into_iter().chain(rest.iter().copied()).collect();
                if beyond != from {
                    onward.insert(beyond, through);
                    queue.push_back(beyond);
                } else if found.iter().all(|w| w.door != back)
                    && let Some((position, _)) = self.placed_door(back)
                {
                    found.push(DoorWay {
                        door: back,
                        position,
                        through,
                    });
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
            // No way past a barred door.
            let barred = HashSet::from([id(INN_CELLAR_DOOR)]);
            assert!(world.door_ways(town, cellar, &barred).is_empty());
    }
}
