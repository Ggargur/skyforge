//! Which references name a reference as their activate parent (`XAPR`).

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::world::Placed;
use sky_records::{Achr, RecordBody, RecordView, Refr};

use crate::World;

/// The record header flag of a deleted record.
const DELETED: u32 = 0x20;

/// Each parent's children, with the delay in seconds.
pub(crate) type ActivateChildren = HashMap<GlobalFormId, Vec<(GlobalFormId, f32)>>;

/// The placed reference or actor (`REFR`, `ACHR`) in `body`.
fn placed_of<'a>(body: &'a RecordBody<'_>) -> Option<Placed<'a>> {
    if body.signature.0 == *b"ACHR" {
        Achr::decode(body, false).ok().map(|a| a.0)
    } else {
        Refr::decode(body, false).ok().map(|r| r.0)
    }
}

impl World<'_> {
    /// Whether only its activate parents (and scripts) activate `id`: it
    /// has "Parent Activate Only" and a parent.
    pub fn parent_activate_only(&self, id: GlobalFormId) -> bool {
        self.with_record(id, |_, body| {
            let r = placed_of(body)?;
            Some(r.parent_activate_only && !r.activate_parents.is_empty())
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or(false)
    }

    /// The references and actors (`REFR`, `ACHR`) that have `parent` as an activate parent,
    /// in whatever cell they are, with their delays in seconds (a negative
    /// one is none; one that is no finite number is left out).
    ///
    /// The first call reads every placed reference of the load order
    /// (about half a second for the game's masters): make it on a worker.
    pub fn activate_children(&self, parent: GlobalFormId) -> &[(GlobalFormId, f32)] {
        let all = self.activate_children.get_or_init(|| {
            let mut all = ActivateChildren::new();
            let order = self.load_order();
            let mut placed = self.ids_with_signature(*b"REFR");
            placed.extend(self.ids_with_signature(*b"ACHR"));
            for child in placed {
                let parents = self.with_record(child, |info, body| {
                    if info.flags & DELETED != 0 {
                        return Vec::new();
                    }
                    let Some(r) = placed_of(body) else {
                        return Vec::new();
                    };
                    (r.activate_parents.iter())
                        .filter(|p| p.1.is_finite())
                        .filter_map(|&(f, delay)| {
                            Some((f.resolve(order, info.plugin).ok()?, delay.max(0.0)))
                        })
                        .collect()
                });
                for (p, delay) in parents.and_then(Result::ok).unwrap_or_default() {
                    all.entry(p).or_default().push((child, delay));
                }
            }
            all
        });
        all.get(&parent).map_or(&[], Vec::as_slice)
    }
}
