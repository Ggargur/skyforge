//! Who may not say which response again: a response with "Hours Until
//! Reset" for that speaker for that time, a Say Once one without them for
//! good (CK wiki "Topic Info", <https://ck.uesp.net/wiki/Topic_Info>: "can
//! only be said once by any given Actor").
//!
//! An entry is dropped once its hours are over. A save from before the
//! speaker was kept names only the responses: to the Say Once ones it
//! still means everybody, until that response is said again.

use std::collections::{BTreeMap, BTreeSet};

use sky_loadorder::GlobalFormId;

/// The most entries kept and saved. The masters have about 1400 Say Once
/// responses, and the entries with reset hours are gone within a day.
pub const MAX_SAID_BY: usize = 1 << 16;

/// Entries below which none are looked over.
const PRUNE_FROM: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct SaidBy {
    /// (response, speaker): the game hour from which it may say it again.
    until: BTreeMap<(GlobalFormId, GlobalFormId), f64>,
    /// The responses an older save had said.
    by_all: BTreeSet<GlobalFormId>,
    /// The number of entries at which those over are dropped next.
    prune_at: usize,
}

impl SaidBy {
    pub(crate) fn blocks(&self, info: GlobalFormId, speaker: GlobalFormId, now: f64) -> bool {
        self.until.get(&(info, speaker)).is_some_and(|&u| now < u)
    }

    /// Whether an older save had `info` said, by whom it did not say.
    pub(crate) fn by_all(&self, info: GlobalFormId) -> bool {
        self.by_all.contains(&info)
    }

    /// `speaker` says `info` at game hour `now`.
    pub(crate) fn record(
        &mut self,
        info: GlobalFormId,
        speaker: GlobalFormId,
        say_once: bool,
        reset_hours: f32,
        now: f64,
    ) {
        self.by_all.remove(&info);
        let until = if reset_hours > 0.0 {
            now + f64::from(reset_hours)
        } else if say_once {
            f64::MAX
        } else {
            return;
        };
        if self.until.len() >= self.prune_at.max(PRUNE_FROM) {
            self.until.retain(|_, u| now < *u);
            self.prune_at = (self.until.len() * 2).min(MAX_SAID_BY);
        }
        let key = (info, speaker);
        if self.until.len() < MAX_SAID_BY || self.until.contains_key(&key) {
            self.until.insert(key, until);
        }
    }

    /// The entries not over at `now` and the older save's, both sorted.
    pub(crate) fn snapshot(
        &self,
        now: f64,
    ) -> (Vec<(GlobalFormId, GlobalFormId, f64)>, Vec<GlobalFormId>) {
        let live = self.until.iter().filter(|(_, u)| now < **u);
        (
            live.map(|(&(i, s), &u)| (i, s, u)).collect(),
            self.by_all.iter().copied().collect(),
        )
    }

    pub(crate) fn restore(
        &mut self,
        until: &[(GlobalFormId, GlobalFormId, f64)],
        by_all: &[GlobalFormId],
    ) {
        self.until = until.iter().map(|&(i, s, u)| ((i, s), u)).collect();
        self.by_all = by_all.iter().copied().collect();
        self.prune_at = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    #[test]
    fn what_is_over_is_dropped_and_no_more_than_the_cap_is_kept() {
        let mut s = SaidBy::default();
        for n in 0..10_000 {
            s.record(id(n), id(1), false, 1.0, f64::from(n));
        }
        assert!(s.until.len() <= PRUNE_FROM, "{}", s.until.len());
        assert_eq!(s.snapshot(10_000.0).0.len(), 0);
        let mut s = SaidBy::default();
        for n in 0..=MAX_SAID_BY as u32 {
            s.record(id(n), id(1), true, 0.0, 0.0);
        }
        assert_eq!(s.until.len(), MAX_SAID_BY);
    }
}
