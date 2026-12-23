//! The persistent actors of the load order: the `ACHR`s whose winning
//! record stands in a persistent child group of a cell (UESP "Skyrim
//! Mod:Mod File Format", group types 8 "Cell Persistent Children").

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
        let mut spans = Vec::new();
        let mut ids = HashSet::new();
        for groups in self.children.values() {
            let persistent: Vec<_> = groups
                .iter()
                .filter(|g| g.kind == ChildKind::Persistent)
                .copied()
                .collect();
            if let Ok((refs, s)) = self.gather_refs(&persistent) {
                ids.extend(refs);
                spans.extend(s);
            }
        }
        spans.sort_unstable();
        let mut ids: Vec<GlobalFormId> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| {
                // The winner: one a later plugin made temporary is not
                // persistent any more.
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
                Some(PersistentActor {
                    reference: id,
                    base: self.order.resolve(loc.plugin as usize, base.raw()).ok()?,
                    position: at.position,
                    heading: at.rotation[2],
                    starts_dead,
                })
            })
            .collect()
    }
}
