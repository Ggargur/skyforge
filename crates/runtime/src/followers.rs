//! What the player changes about followers and others that a save keeps:
//! relationship ranks, whom a trade dressed, and the trades asked for.
//!
//! - `Actor.SetRelationshipRank(akOther, aiRank)` sets the rank between
//!   two actors' bases, as `RELA` relates them, in either direction;
//!   `GetRelationshipRank` (native and condition) reads it before the
//!   record. Ranks are -4 to 4 (CK wiki "SetRelationshipRank - Actor",
//!   read as a search excerpt); others are clamped. TODO(unverified):
//!   what the original does outside that range.
//! - `Actor.OpenInventory(abForceOpen = false)` asks the host for the
//!   inventory of a teammate, or of anyone when forced (CK wiki
//!   "OpenInventory - Actor", read as a search excerpt).
//! - A traded teammate is "dressed": from then on the host has it wear
//!   the best of what it carries. The inventory itself is the
//!   [`crate::inventory`]'s.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::natives::{boolean, form_arg, int, lock, this_ref};
use crate::state::State;

/// Ranks set by scripts kept at most.
pub const MAX_RANKS: usize = 1024;
/// Actors dressed by a trade kept at most.
pub const MAX_DRESSED: usize = 64;
/// Trades waiting for the host at most.
const MAX_REQUESTS: usize = 4;

/// Ranks by pair of bases, the lower id first.
pub type Ranks = BTreeMap<(GlobalFormId, GlobalFormId), i8>;

/// What a save keeps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FollowersSnapshot {
    /// Sorted by pair.
    pub ranks: Vec<(GlobalFormId, GlobalFormId, i8)>,
    /// Sorted.
    pub dressed: Vec<GlobalFormId>,
    /// Teammates that take no orders, sorted.
    pub no_favor: Vec<GlobalFormId>,
    /// The outfits scripts set ([`crate::outfits`]), by actor.
    pub outfits: Vec<crate::outfits::OutfitSnapshot>,
}

impl FollowersSnapshot {
    /// Whether a save may hold it: what a decoder refuses.
    pub fn check(&self) -> Result<(), String> {
        if self.ranks.len() > MAX_RANKS || self.dressed.len() > MAX_DRESSED {
            return Err("too many ranks or dressed actors".into());
        }
        if self
            .ranks
            .iter()
            .any(|r| r.0 > r.1 || !(-4..=4).contains(&r.2))
        {
            return Err("a rank out of range".into());
        }
        if self
            .ranks
            .windows(2)
            .any(|w| (w[0].0, w[0].1) >= (w[1].0, w[1].1))
        {
            return Err("a pair ranked twice".into());
        }
        if self.dressed.windows(2).any(|w| w[0] >= w[1]) {
            return Err("an actor dressed twice".into());
        }
        if self.no_favor.len() > crate::teammates::MAX_TEAMMATES
            || self.no_favor.windows(2).any(|w| w[0] >= w[1])
        {
            return Err("too many or twice without favours".into());
        }
        crate::outfits::check(&self.outfits)?;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct FollowersData {
    ranks: Ranks,
    pub(crate) dressed: BTreeSet<GlobalFormId>,
    /// Teammates that take no orders (`abCanDoFavor` false).
    pub(crate) no_favor: BTreeSet<GlobalFormId>,
    /// The outfits scripts set ([`crate::outfits`]).
    pub(crate) outfits: BTreeMap<GlobalFormId, crate::outfits::Outfitted>,
    /// Not saved ([`crate::favor`]).
    pub(crate) favor: Option<crate::favor::Favor>,
    /// Not saved.
    requests: VecDeque<GlobalFormId>,
}

impl FollowersData {
    pub(crate) fn rank(&self, a: GlobalFormId, b: GlobalFormId) -> Option<i32> {
        self.ranks.get(&(a.min(b), a.max(b))).map(|&r| i32::from(r))
    }

    /// The pairs of bases a script has ranked.
    pub(crate) fn ranked(&self) -> impl Iterator<Item = (GlobalFormId, GlobalFormId)> {
        self.ranks.keys().copied()
    }

    pub(crate) fn snapshot(&self) -> FollowersSnapshot {
        FollowersSnapshot {
            ranks: self.ranks.iter().map(|(&(a, b), &r)| (a, b, r)).collect(),
            dressed: self.dressed.iter().copied().collect(),
            no_favor: self.no_favor.iter().copied().collect(),
            outfits: crate::outfits::snapshot(&self.outfits),
        }
    }

    pub(crate) fn restore(&mut self, s: &FollowersSnapshot) {
        self.ranks = s
            .ranks
            .iter()
            .take(MAX_RANKS)
            .map(|&(a, b, r)| ((a.min(b), a.max(b)), r.clamp(-4, 4)))
            .collect();
        self.dressed = s.dressed.iter().copied().take(MAX_DRESSED).collect();
        let max = crate::teammates::MAX_TEAMMATES;
        self.no_favor = s.no_favor.iter().copied().take(max).collect();
        self.outfits = crate::outfits::restore(&s.outfits);
        self.favor = None;
        self.requests.clear();
    }
}

impl State {
    fn set_relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId, rank: i32) {
        let old = self.relationship_rank(a, b).unwrap_or(0);
        self.put_relationship_rank(a, b, rank);
        let new = self.relationship_rank(a, b).unwrap_or(0);
        self.story_relationship([a, b], old, new);
    }

    fn put_relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId, rank: i32) {
        let (Some(a), Some(b)) = (self.npc_base(a), self.npc_base(b)) else {
            return;
        };
        let pair = (a.min(b), a.max(b));
        let ranks = &mut self.followers.ranks;
        if ranks.len() < MAX_RANKS || ranks.contains_key(&pair) {
            ranks.insert(pair, rank.clamp(-4, 4) as i8);
        }
    }

    fn request_trade(&mut self, actor: GlobalFormId, force: bool) {
        if actor == self.player || !(force || self.is_teammate(actor)) {
            return;
        }
        let q = &mut self.followers.requests;
        if q.len() < MAX_REQUESTS && !q.contains(&actor) {
            q.push_back(actor);
        }
    }
}

impl Runtime {
    /// The actors whose inventory scripts asked to open since the last
    /// take, oldest first.
    pub fn take_inventory_requests(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).followers.requests.drain(..).collect()
    }

    /// `GetRelationshipRank` of `a` with `b`.
    pub fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> i32 {
        lock(&self.shared).relationship_rank(a, b).unwrap_or(0)
    }

    /// `SetRelationshipRank` of `a` with `b`, 4 lover to -4 archnemesis.
    pub fn set_relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId, rank: i32) {
        lock(&self.shared).set_relationship_rank(a, b, rank);
    }

    /// Has `actor` wear the best of what it carries from now on.
    pub fn set_dressed(&mut self, actor: GlobalFormId) {
        let mut st = lock(&self.shared);
        if st.followers.dressed.len() < MAX_DRESSED {
            st.followers.dressed.insert(actor);
            // What it carries says what it wears from now on.
            st.inventories.taken.remove(&actor);
        }
    }

    /// The actors a trade dressed, sorted; empty nearly always.
    pub fn dressed_actors(&self) -> Vec<GlobalFormId> {
        lock(&self.shared)
            .followers
            .dressed
            .iter()
            .copied()
            .collect()
    }
}

/// `Actor.SetRelationshipRank`.
pub(crate) fn set_relationship_rank(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    if let Some(other) = form_arg(c, 0) {
        st.set_relationship_rank(actor, other, int(c, 1, 0));
    }
    Ok(Value::None)
}

/// `Actor.OpenInventory`.
pub(crate) fn open_inventory(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    st.request_trade(actor, boolean(c, 0, false));
    Ok(Value::None)
}
