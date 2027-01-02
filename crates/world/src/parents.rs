//! Which references name a reference as their activate parent (`XAPR`).

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::FormRef;

use crate::World;
use crate::scene::decode_placed;

/// The record header flag of a deleted record.
const DELETED: u32 = 0x20;

/// Each parent's children, with the delay in seconds.
pub(crate) type ActivateChildren = HashMap<GlobalFormId, Vec<(GlobalFormId, f32)>>;

impl World<'_> {
    /// Whether only its activate parents (and scripts) activate `id`: it
    /// has "Parent Activate Only" and a parent.
    ///
    /// Not so an actor whose parent is a trigger volume, as the mannequins
    /// of the player's houses have around them. The volume has a name and
    /// they have none, so it seems to be what the player activates; but the
    /// crosshair here passes through trigger volumes, so the actor answers
    /// for it.
    pub fn parent_activate_only(&self, id: GlobalFormId) -> bool {
        // The parents to look at: an actor's only.
        let parents = self.with_record(id, |info, body| {
            let r = decode_placed(body).ok()?;
            let actor = body.signature.0 == *b"ACHR";
            let resolve = |f: FormRef| f.resolve(self.load_order(), info.plugin).ok();
            let look_at = r.activate_parents.iter().filter(|_| actor);
            (r.parent_activate_only && !r.activate_parents.is_empty())
                .then(|| look_at.filter_map(|p| resolve(p.0)).collect::<Vec<_>>())
        });
        (parents.and_then(Result::ok).flatten())
            .is_some_and(|all| !all.iter().any(|&p| self.primitive_of(p).is_some()))
    }

    /// The references and actors (`REFR`, `ACHR`) that have `parent` as an
    /// activate parent, in whatever cell they are, with their delays in
    /// seconds (a negative one is none; one that is no finite number is
    /// left out).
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
                    let Ok(r) = decode_placed(body) else {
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
