//! Which references name a reference as their activate parent (`XAPR`).

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::{RecordView, Refr};

use crate::World;

/// The record header flag of a deleted record.
const DELETED: u32 = 0x20;

/// Each parent's children, with the delay in seconds.
pub(crate) type ActivateChildren = HashMap<GlobalFormId, Vec<(GlobalFormId, f32)>>;

impl World<'_> {
    /// The references (`REFR`) that have `parent` as an activate parent,
    /// in whatever cell they are, with their delays in seconds (a negative
    /// one is none; one that is no finite number is left out).
    ///
    /// The first call reads every placed reference of the load order
    /// (about half a second for the game's masters): make it on a worker.
    pub fn activate_children(&self, parent: GlobalFormId) -> &[(GlobalFormId, f32)] {
        let all = self.activate_children.get_or_init(|| {
            let mut all = ActivateChildren::new();
            let order = self.load_order();
            for child in self.ids_with_signature(*b"REFR") {
                let parents = self.with_record(child, |info, body| {
                    if info.flags & DELETED != 0 {
                        return Vec::new();
                    }
                    let Ok(Refr(r, ..)) = Refr::decode(body, false) else {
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
