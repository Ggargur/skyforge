//! Owners given to references by script (`SetActorOwner`,
//! `SetFactionOwner`), as a save keeps them.
//!
//! A reference's owner comes from its record (`XOWN`) or its cell. A
//! script can give a placed bed, chest or door to someone else (the
//! rent-a-room scripts do, to the player or to an innkeeper), and that
//! must outlast a load or the player would be trespassing in the bed
//! they paid for. Only references whose owner was set by a script are
//! saved; the rest come from the records again.

use sky_loadorder::GlobalFormId;

use crate::runtime::Runtime;
use crate::state::State;

/// Most owners a save may hold: a script gives a handful of beds, never
/// this many.
pub const MAX_OWNERS: usize = 65_536;

/// One reference's owner given by script: who (none: no one) and the
/// faction rank that may take it (none: any rank).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefOwner {
    pub id: GlobalFormId,
    pub owner: Option<GlobalFormId>,
    pub rank: Option<i32>,
}

/// Saved owners ([`crate::RuntimeSnapshot::owners`]), by reference.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnerSnapshot {
    pub refs: Vec<RefOwner>,
}

impl OwnerSnapshot {
    /// Whether a save may hold this: what a decoder refuses. A reference
    /// listed twice (the list is by reference, in order) and more
    /// entries than [`MAX_OWNERS`]. [`Runtime::restore`] drops what does
    /// not pass instead.
    pub fn check(&self) -> Result<(), String> {
        if self.refs.len() > MAX_OWNERS {
            return Err(format!("{} owners", self.refs.len()));
        }
        if self.refs.windows(2).any(|w| w[0].id >= w[1].id) {
            return Err("a reference with two owners".into());
        }
        Ok(())
    }
}

impl State {
    /// The owners scripts gave, by reference, for a save (one pass over
    /// the cached references, as `changed_refs` is).
    pub(crate) fn owners_snapshot(&self) -> OwnerSnapshot {
        let mut refs: Vec<RefOwner> = self
            .refs
            .iter()
            .filter_map(|(&id, r)| {
                let r = r.as_ref().filter(|r| r.owner_set)?;
                (!self.temporary.contains(&id)).then_some(RefOwner {
                    id,
                    owner: r.owner,
                    rank: r.owner_rank,
                })
            })
            .collect();
        refs.sort_unstable_by_key(|r| r.id);
        refs.truncate(MAX_OWNERS);
        OwnerSnapshot { refs }
    }

    /// Gives the references back what scripts gave them. Entries for
    /// references that are not any more, past the cap, or repeated, are
    /// dropped.
    pub(crate) fn restore_owners(&mut self, s: &OwnerSnapshot) {
        let mut seen = std::collections::HashSet::new();
        for o in s.refs.iter().take(MAX_OWNERS) {
            if !seen.insert(o.id) {
                continue;
            }
            let Some(r) = self.reference(o.id) else {
                continue;
            };
            r.owner = o.owner.filter(|x| *x != GlobalFormId::NULL);
            r.owner_rank = o.rank;
            r.owner_set = true;
        }
    }
}

impl Runtime {
    /// The owners scripts gave, as a save keeps them.
    pub fn owners(&self) -> OwnerSnapshot {
        crate::natives::lock(&self.shared).owners_snapshot()
    }
}
