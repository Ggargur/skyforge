//! Who is at which bench: a bench's graph is sent what its user's graph
//! raises, and is told when the user is gone ([`crate::objects`]).
//!
//! An actor uses a piece of furniture from when it is on its marker until
//! its graph is off it: getting up still counts, for the grindstone turns
//! on while its user rises.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;

/// Something to tell a bench. Furniture without a graph gets them too, and
/// they are dropped there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BenchCall {
    /// Its user's graph raised this event.
    Event(GlobalFormId, String),
    /// Its user is gone.
    Left(GlobalFormId),
}

/// The users of the furniture.
#[derive(Debug, Default)]
pub struct BenchUse {
    /// Actor to the furniture it uses.
    using: HashMap<GlobalFormId, GlobalFormId>,
    calls: Vec<BenchCall>,
}

/// An actor at this update: the furniture whose marker it is on, and
/// whether its graph still holds it (getting up).
pub type AtBench = (GlobalFormId, Option<GlobalFormId>, bool);

impl BenchUse {
    /// Takes who is where now: an actor not named, or neither on a marker
    /// nor getting off the last one, uses nothing.
    pub fn update(&mut self, actors: impl Iterator<Item = AtBench>) {
        let now: HashMap<GlobalFormId, GlobalFormId> = actors
            .filter_map(|(actor, on, held)| {
                let was = || self.using.get(&actor).copied().filter(|_| held);
                Some((actor, on.or_else(was)?))
            })
            .collect();
        for (actor, bench) in &self.using {
            // Not left while someone else is at it.
            if now.get(actor) != Some(bench) && !now.values().any(|b| b == bench) {
                self.calls.push(BenchCall::Left(*bench));
            }
        }
        self.using = now;
    }

    /// Whether `actor` uses furniture, as of the last update.
    pub fn at(&self, actor: GlobalFormId) -> bool {
        self.using.contains_key(&actor)
    }

    /// `actor`'s graph raised `event`.
    pub fn hear(&mut self, actor: GlobalFormId, event: &str) {
        if let Some(&bench) = self.using.get(&actor) {
            self.calls.push(BenchCall::Event(bench, event.to_owned()));
        }
    }

    /// What the benches are to be told, in order.
    pub fn take(&mut self) -> Vec<BenchCall> {
        std::mem::take(&mut self.calls)
    }

    /// A load: nobody uses anything, and there is nobody to tell.
    pub fn clear(&mut self) {
        self.using.clear();
        self.calls.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMITH: GlobalFormId = GlobalFormId(1);
    const OTHER: GlobalFormId = GlobalFormId(2);
    const WHEEL: GlobalFormId = GlobalFormId(9);

    fn event(name: &str) -> BenchCall {
        BenchCall::Event(WHEEL, name.to_owned())
    }

    #[test]
    fn a_bench_hears_its_user_until_it_is_up_and_then_is_left() {
        let mut b = BenchUse::default();
        b.hear(SMITH, "too early");
        b.update([(SMITH, Some(WHEEL), false)].into_iter());
        b.hear(SMITH, "Spin");
        b.hear(OTHER, "not its user");
        // Off the marker, its graph still getting up.
        b.update([(SMITH, None, true)].into_iter());
        b.hear(SMITH, "Idle");
        assert_eq!(b.take(), [event("Spin"), event("Idle")]);
        b.update([(SMITH, None, false)].into_iter());
        assert_eq!(b.take(), [BenchCall::Left(WHEEL)]);
        b.update([(SMITH, None, true)].into_iter());
        b.hear(SMITH, "held by something else");
        assert_eq!(b.take(), []);
    }

    #[test]
    fn one_that_is_gone_leaves_its_bench_and_a_load_tells_nobody() {
        let mut b = BenchUse::default();
        b.update([(SMITH, Some(WHEEL), false)].into_iter());
        b.update(std::iter::empty());
        assert_eq!(b.take(), [BenchCall::Left(WHEEL)]);
        // Passed on to another: not left.
        b.update([(SMITH, Some(WHEEL), false)].into_iter());
        b.update([(OTHER, Some(WHEEL), false)].into_iter());
        assert_eq!(b.take(), []);
        b.clear();
        b.update(std::iter::empty());
        assert_eq!(b.take(), []);
    }
}
