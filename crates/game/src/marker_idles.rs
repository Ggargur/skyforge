//! What an actor on an idle marker plays.
//!
//! The marker (`IDLM`) lists idles (`IDLE`): one is picked at random, or
//! with "Run In Sequence" each in turn, and its idle time passes before
//! the next one (before the next round, in sequence); "Do Once" plays
//! each one once (CK wiki "Idle Markers"). An idle is the graph event its
//! `IDLE` names, for actors of the graph it names and when its conditions
//! pass ("Actors will ignore any animations they can't use"). What it
//! holds (a broom, a lute) comes from the graph ([`crate::anim_objects`]).
//! Leaving the marker plays what the idle tree gives `ActionIdleStop`.
//!
//! An idle is over when the graph is back in the states it left: a looping
//! one (sweeping, the lute) never is and goes on until the actor leaves.
//!
//! Only actors animated every frame play (those near the player), and
//! none starts an idle while in a scene, whose idles are its own. Nothing is saved: an
//! actor found on its marker after a load starts its list again.
//!
//! TODO(unverified): the second before the first idle, the two seconds
//! before another pick when the conditions of the one picked fail, that
//! the idle time counts from the end of an idle, that "Do Once" lasts one
//! visit, and that no new idle starts in a scene.

use sky_ai::Rng;
use sky_ai::furniture::MarkerIdles;
use sky_conditions::{Evaluator, Subjects};
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use crate::animation::Animator;
use crate::idles::{IdleTree, project_behavior};

/// Seconds on a marker before the first idle (the walk there settles).
const SETTLE: f32 = 1.0;
/// Seconds to another pick after one whose conditions failed.
const RETRY: f32 = 2.0;
/// Seconds between looks at whether the idle is over.
const LOOK: f32 = 0.5;

/// One visit to an idle marker, kept by the actor's [`Animator`].
#[derive(Debug, Clone)]
pub(crate) struct MarkerPlay {
    marker: GlobalFormId,
    wait: f32,
    /// The graph states before the idle under way, until it is over.
    from: Option<Vec<String>>,
    /// The next of the list, in sequence.
    next: usize,
    /// Those played, for "Do Once" (a bit each of the first 64).
    played: u64,
    rng: Rng,
}

impl MarkerPlay {
    fn new(marker: GlobalFormId, actor: GlobalFormId) -> MarkerPlay {
        MarkerPlay {
            marker,
            wait: SETTLE,
            from: None,
            next: 0,
            played: 0,
            rng: Rng::new(actor.0 ^ marker.0.rotate_left(32)),
        }
    }

    /// The entry of `list` to try now; `None` when none is left.
    fn pick(&mut self, list: &MarkerIdles) -> Option<usize> {
        let n = list.idles.len().min(64);
        let left = |i: &usize| !list.once || self.played & (1 << i) == 0;
        if list.sequence {
            let i = (self.next..n).chain(0..self.next.min(n)).find(left)?;
            self.next = i + 1;
            Some(i)
        } else {
            let open: Vec<usize> = (0..n).filter(left).collect();
            open.get(self.rng.below(open.len() as u32) as usize)
                .copied()
        }
    }

    /// The time to wait after an idle: in sequence, only after the last.
    fn pause(&self, list: &MarkerIdles, wait: f32) -> f32 {
        if list.sequence && self.next < list.idles.len() {
            0.0
        } else {
            wait
        }
    }
}

/// Steps `actor`'s idles `dt` seconds: `at` is the marker it stands on,
/// with its list and idle time, `None` when on none.
pub(crate) fn step(
    anim: &mut Animator,
    rt: &Runtime,
    tree: &IdleTree,
    actor: GlobalFormId,
    at: Option<(GlobalFormId, &MarkerIdles, f32)>,
    dt: f32,
) {
    let Some(mut play) = anim.marker.take() else {
        anim.marker = at.map(|a| MarkerPlay::new(a.0, actor));
        return;
    };
    if at.is_none_or(|a| a.0 != play.marker) {
        if play.from.is_some() {
            stop(anim, rt, tree, actor);
        }
        anim.marker = at.map(|a| MarkerPlay::new(a.0, actor));
        return;
    }
    let Some((_, list, idle_time)) = at else {
        return;
    };
    play.wait -= dt;
    if play.wait <= 0.0 {
        if let Some(from) = &play.from {
            if anim.states() == *from {
                play.from = None;
                play.wait = play.pause(list, idle_time);
            } else {
                play.wait = LOOK;
            }
        } else if rt.scene_parts(actor).is_empty()
            && let Some(i) = play.pick(list)
        {
            let behavior = project_behavior(anim.project());
            let mut eval = Evaluator::new();
            eval.set_unknown_value(Some(0.0));
            let event = tree.node(list.idles[i]).filter(|n| {
                (n.behavior.is_empty() || n.behavior == behavior)
                    && anim.project().event(&n.event).is_some()
                    && rt.with_queries(|q| {
                        eval.evaluate(&n.conditions, Subjects::subject(Some(actor)), q)
                    })
            });
            play.wait = RETRY;
            if let Some(n) = event {
                let before = anim.states();
                if anim.would_take(&n.event) && anim.send_event(&n.event) {
                    play.from = Some(before);
                    play.wait = LOOK;
                    play.played |= 1 << i;
                }
            }
        }
    }
    anim.marker = Some(play);
}

/// Takes the graph out of its idle.
fn stop(anim: &mut Animator, rt: &Runtime, tree: &IdleTree, actor: GlobalFormId) {
    if rt.is_dead(actor) {
        return;
    }
    let behavior = project_behavior(anim.project());
    let event = tree.action("ActionIdleStop").and_then(|root| {
        let who = Subjects::subject(Some(actor));
        rt.with_queries(|q| tree.pick(root, &behavior, who, q))
            .map(|n| n.event.clone())
    });
    if let Some(event) = event {
        anim.play(&event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(sequence: bool, once: bool) -> MarkerIdles {
        MarkerIdles {
            idles: (1..=3).map(GlobalFormId).collect(),
            sequence,
            once,
            ignored_by_sandbox: false,
        }
    }

    #[test]
    fn a_list_is_taken_in_turn_or_at_random_and_once_when_told() {
        let new = || MarkerPlay::new(GlobalFormId(9), GlobalFormId(7));
        let mut play = new();
        let turns: Vec<_> = (0..4)
            .filter_map(|_| play.pick(&list(true, false)))
            .collect();
        assert_eq!(turns, [0, 1, 2, 0]);
        for sequence in [false, true] {
            let mut play = new();
            let mut got = Vec::new();
            while let Some(i) = play.pick(&list(sequence, true)) {
                play.played |= 1 << i;
                got.push(i);
            }
            got.sort();
            assert_eq!(got, [0, 1, 2]);
        }
        let none = MarkerIdles::default();
        assert_eq!(new().pick(&none), None);
    }
}
