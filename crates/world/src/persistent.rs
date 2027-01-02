//! The persistent actors of the load order: the `ACHR`s whose winning
//! record stands in a persistent child group of a cell
//! ([`ChildKind::Persistent`]), and the temporary ones that persist with
//! a location: their reference names it (`XLCN`), and they stay
//! persistent while the player is in it (CK wiki "Reference", Persist
//! Location, <https://ck.uesp.net/wiki/Reference>).

use std::collections::HashSet;

use sky_loadorder::GlobalFormId;

use crate::index::{ChildKind, World};
use crate::scene::{FLAG_DELETED, FLAG_STARTS_DEAD, in_spans};

/// A persistent placed actor, from its record alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersistentActor {
    pub reference: GlobalFormId,
    pub base: GlobalFormId,
    pub position: [f32; 3],
    /// The heading (radians, clockwise from +y).
    pub heading: f32,
    /// Placed dead ("starts dead").
    pub starts_dead: bool,
}

impl World<'_> {
    /// Every persistent actor, in FormID order. Reads each persistent
    /// group of the load order: for a worker, once.
    pub fn persistent_actors(&self) -> Vec<PersistentActor> {
        self.placed_actors_in(ChildKind::Persistent)
            .map(|(a, _)| a)
            .collect()
    }

    /// Every temporary actor with a persist location, with that location,
    /// in FormID order. Reads each temporary group of the load order: for
    /// a worker, once.
    pub fn persist_location_actors(&self) -> Vec<(PersistentActor, GlobalFormId)> {
        self.placed_actors_in(ChildKind::Temporary)
            .filter_map(|(a, location)| Some((a, location?)))
            .collect()
    }

    /// The actors of the `kind` child groups, each with the location its
    /// reference persists with.
    fn placed_actors_in(
        &self,
        kind: ChildKind,
    ) -> impl Iterator<Item = (PersistentActor, Option<GlobalFormId>)> + '_ {
        let mut spans = Vec::new();
        let mut ids = HashSet::new();
        for groups in self.children.values() {
            for g in groups.iter().filter(|g| g.kind == kind) {
                let Ok(group) = self.group_at(g.loc) else {
                    continue;
                };
                let end = g.loc.offset + group.header.group_size;
                spans.push((g.loc.plugin, g.loc.offset, end));
                // The actors only: the groups hold far more objects.
                let actors = group.records().map_while(|r| r.ok());
                for r in actors.filter(|r| r.signature().0 == *b"ACHR") {
                    ids.extend(self.order.resolve(g.loc.plugin as usize, r.form_id()));
                }
            }
        }
        spans.sort_unstable();
        let mut ids: Vec<GlobalFormId> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.into_iter().filter_map(move |id| {
            // The winner: one a later plugin moved to the other kind
            // of group is of that kind.
            let loc = *self.records.get(&id)?;
            if !in_spans(&spans, loc) {
                return None;
            }
            let rec = self.record_at(loc).ok()?;
            if rec.signature().0 != *b"ACHR" || rec.flags() & FLAG_DELETED != 0 {
                return None;
            }
            let starts_dead = rec.flags() & FLAG_STARTS_DEAD != 0;
            let body = sky_records::RecordBody::new(&rec).ok()?;
            let placed = crate::scene::decode_placed(&body).ok()?;
            let base = placed.base.filter(|b| !b.is_null())?;
            let at = placed.placement?;
            let resolve = |f: u32| self.order.resolve(loc.plugin as usize, f).ok();
            let location = placed
                .persistent_location
                .filter(|l| !l.is_null())
                .and_then(|l| resolve(l.raw()));
            let actor = PersistentActor {
                reference: id,
                base: resolve(base.raw())?,
                position: at.position,
                heading: at.rotation[2],
                starts_dead,
            };
            Some((actor, location))
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::*;

    #[test]
    fn a_temporary_actor_with_a_location_is_told_apart() {
        let world = located_doors_world().expect("fixture");
        let found: Vec<_> = (world.persist_location_actors().into_iter())
            .map(|(a, l)| (a.reference, l))
            .collect();
        assert_eq!(found, [(gid(INN_PATRON), gid(TOWN_LOCATION))]);
        // Not one of the persistent ones, and the innkeeper is neither.
        assert!(world.persistent_actors().is_empty());
    }

    #[test]
    fn a_cell_is_in_its_location_and_those_that_one_is_part_of() {
        let world = located_doors_world().expect("fixture");
        assert_eq!(
            world.location_chain(gid(TOWN_CELL)),
            [gid(TOWN_LOCATION), gid(HOLD_LOCATION)]
        );
        assert!(world.location_chain(gid(INN)).is_empty());
    }
}
