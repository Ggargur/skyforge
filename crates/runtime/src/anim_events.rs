//! Animation events between the actors' behavior graphs (the host's) and
//! the scripts: `RegisterForAnimationEvent` and `OnAnimationEvent`, and
//! the natives that send events to a graph (`Debug.SendAnimationEvent`,
//! `PlayAnimation`, `PlayAnimationAndWait`, `PlayIdle`).
//!
//! The host tells the runtime which references have a graph and the
//! events it knows ([`Runtime::set_animation_graph`]), hands it the
//! events each graph raised ([`Runtime::animation_events`]), and takes
//! the events scripts send ([`Runtime::take_animation_requests`]).
//!
//! Behaviour, after the Creation Kit wiki ("RegisterForAnimationEvent",
//! "OnAnimationEvent", "OnAnimationEventUnregistered",
//! "SendAnimationEvent", "PlayAnimationAndWait",
//! "WaitForAnimationEvent", "PlayIdle"):
//!
//! * A registration belongs to the script that made it (on a form, an
//!   alias or an active effect), like an update registration: only that
//!   script gets `OnAnimationEvent(akSource, asEventName)`.
//! * Registering fails (returns false) when the sender has no graph
//!   loaded or its graph does not know the event. Event names compare
//!   without case, as Papyrus strings do.
//! * When the sender's graph goes (its 3D unloads), its registrations
//!   are dropped and each owner gets `OnAnimationEventUnregistered`.
//! * The events of one update are delivered in the order the graph
//!   raised them; for each, the registrations in the order they were
//!   made.
//! * `PlayAnimationAndWait(asAnimation, asEventName)` sends the first
//!   event and returns true once the graph raises the second (false when
//!   the graph goes first).
//! * `WaitForAnimationEvent(asEventName)` sends nothing and returns as
//!   above; false at once for a graph that does not have the event. An
//!   event raised before the call is not waited for.
//! * `PlayIdle(akIdle)` sends the idle's event (`IDLE` `ENAM`).
//! * An active effect's registrations end with the effect (its script
//!   object goes with it).
//! * The player's graph updates after the frame's scripts ran (the game
//!   animates the player after the AI), so scripts get the player's
//!   events, and a `PlayAnimationAndWait` on the player returns, one frame
//!   after the graph raised them.
//! * The player has a second graph, the first person's. Its events end
//!   waits on the player too (`BoatRideFadeOut` of the first boat ride is
//!   raised by that graph alone), and `OnAnimationEvent` hears the third
//!   person's only, so that nothing arrives twice. Without that graph a
//!   `WaitForAnimationEvent` on the player returns false. TODO(unverified):
//!   which graph the original listens to.
//! * A load ends every wait of either with false, as an unload of
//!   the graph does: the graphs start over, so the awaited event may never
//!   come (the save lists the waiting stacks; one from a save made before
//!   they were listed stays suspended).
//! * A loaded `ACTI` or `MSTT` whose model names a behavior project has a graph too
//!   (levers, gates, pillars, falling rocks: the host's `objects` module). It starts in
//!   the project's start state, or in the state it was left in
//!   ([`crate::object_state`]). A `PlayAnimationAndWait` on one at rest
//!   whose state ignores the event returns false at once
//!   (TODO(unverified): what the original does).
//!
//! Registrations are kept in saves. TODO(unverified): that the game
//! keeps them; the opening's quest registers once, for the dragon's
//! landings, and nothing in its scripts registers again after a load.
//!
//! Unverified: `PlayIdle` does not check the idle's conditions;
//! `PlayAnimation` and `SendAnimationEvent` report success when the graph
//! knows the event, not when a state takes it; only actors, the player,
//! activators and movable statics get a graph, so `PlayAnimation` on a door
//! or a trap whose base is neither an `ACTI` nor an `MSTT` returns false at
//! once.
//!
//! [`Runtime::set_animation_graph`]: crate::Runtime::set_animation_graph
//! [`Runtime::animation_events`]: crate::Runtime::animation_events
//! [`Runtime::take_animation_requests`]: crate::Runtime::take_animation_requests

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, NativeCall, NativeResult, StackId, Value, Vm};
use sky_records::RecordView;

use crate::natives::{Native, Shared, form_arg, lock, string, this_form, this_script};
use crate::state::State;

/// Requests kept at most between `Runtime::take_animation_requests` calls; the
/// oldest go first.
pub const MAX_ANIMATION_REQUESTS: usize = 256;
/// Registrations kept at most (a script registering in a loop must not
/// grow the state without bound).
pub const MAX_ANIMATION_REGISTRATIONS: usize = 4096;

/// The events a reference's behavior graph knows, without case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnimationGraph {
    events: HashSet<String>,
}

impl AnimationGraph {
    pub fn new<'a>(events: impl IntoIterator<Item = &'a str>) -> AnimationGraph {
        AnimationGraph {
            events: events.into_iter().map(str::to_ascii_lowercase).collect(),
        }
    }

    pub fn knows(&self, event: &str) -> bool {
        self.events.contains(&event.to_ascii_lowercase())
    }
}

/// What a script asks of a graph (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum AnimationRequest {
    /// Send `event` to the graph of `reference`.
    Event {
        reference: GlobalFormId,
        event: String,
    },
}

/// One `RegisterForAnimationEvent`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationRegistration {
    /// The form, alias or effect whose script registered.
    pub owner: Handle,
    pub script: String,
    pub sender: GlobalFormId,
    /// As registered (compared without case).
    pub event: String,
}

use AnimationRegistration as Registration;

impl Registration {
    fn same(&self, o: &Registration) -> bool {
        self.owner == o.owner
            && self.script == o.script
            && self.sender == o.sender
            && self.event.eq_ignore_ascii_case(&o.event)
    }
}

/// A `PlayAnimationAndWait` or `WaitForAnimationEvent` stack.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Waiter {
    stack: StackId,
    sender: GlobalFormId,
    /// `WaitForAnimationEvent`, which sent nothing to the graph.
    listens: bool,
}

/// The animation side of the shared state.
#[derive(Debug, Default)]
pub(crate) struct AnimEvents {
    graphs: HashMap<GlobalFormId, Arc<AnimationGraph>>,
    registrations: Vec<Registration>,
    /// With the lowercase event each waits for.
    waiting: Vec<(Waiter, String)>,
    requests: VecDeque<AnimationRequest>,
    pub(crate) dropped: u64,
}

impl AnimEvents {
    fn push(&mut self, r: AnimationRequest) {
        if self.requests.len() >= MAX_ANIMATION_REQUESTS {
            self.requests.pop_front();
            self.dropped += 1;
        }
        self.requests.push_back(r);
    }

    /// Drops the registrations made by `owners`, without telling them
    /// (their scripts were reset).
    pub(crate) fn forget_owners(&mut self, owners: &std::collections::HashSet<Handle>) {
        self.registrations.retain(|r| !owners.contains(&r.owner));
    }

    pub(crate) fn take(&mut self) -> Vec<AnimationRequest> {
        self.requests.drain(..).collect()
    }

    pub(crate) fn take_where(
        &mut self,
        mine: impl Fn(GlobalFormId) -> bool,
    ) -> Vec<AnimationRequest> {
        let (out, rest): (VecDeque<_>, _) = self.requests.drain(..).partition(|r| {
            let AnimationRequest::Event { reference, .. } = r;
            mine(*reference)
        });
        self.requests = rest;
        out.into()
    }

    /// Whether `sender` has a graph that knows `event`.
    pub(crate) fn knows(&self, sender: GlobalFormId, event: &str) -> bool {
        self.graphs.get(&sender).is_some_and(|g| g.knows(event))
    }

    /// Sends `event` to the graph of `reference`; false (nothing sent)
    /// when it has no graph or its graph does not know the event.
    pub(crate) fn send(&mut self, reference: GlobalFormId, event: &str) -> bool {
        if !self.knows(reference, event) {
            return false;
        }
        self.push(AnimationRequest::Event {
            reference,
            event: event.to_owned(),
        });
        true
    }

    /// The registrations, in the order made (for a save).
    pub(crate) fn registrations(&self) -> Vec<AnimationRegistration> {
        self.registrations.clone()
    }

    /// Takes up a save's registrations (untrusted: repeats and what is
    /// past [`MAX_ANIMATION_REGISTRATIONS`] are left out). The senders'
    /// graphs are told again by the host; a graph that goes drops them as
    /// ever.
    pub(crate) fn restore_registrations(&mut self, saved: &[AnimationRegistration]) {
        self.registrations.clear();
        for r in saved.iter().take(MAX_ANIMATION_REGISTRATIONS) {
            if !self.registrations.iter().any(|x| x.same(r)) {
                self.registrations.push(r.clone());
            }
        }
    }

    /// The stacks waiting for an event, sorted (for a save).
    pub(crate) fn waiting_stacks(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.waiting.iter().map(|(w, _)| w.stack.0).collect();
        v.sort_unstable();
        v
    }

    /// Ends the waits on `sender`, returning their stacks.
    pub(crate) fn take_waits(&mut self, sender: GlobalFormId) -> Vec<StackId> {
        self.take_waits_where(|w| w.sender == sender)
    }

    /// Ends the `WaitForAnimationEvent` calls on `sender` alone.
    pub(crate) fn take_event_waits(&mut self, sender: GlobalFormId) -> Vec<StackId> {
        self.take_waits_where(|w| w.sender == sender && w.listens)
    }

    fn take_waits_where(&mut self, gone: impl Fn(&Waiter) -> bool) -> Vec<StackId> {
        let mut stacks = Vec::new();
        self.waiting.retain(|(w, _)| {
            let keep = !gone(w);
            if !keep {
                stacks.push(w.stack);
            }
            keep
        });
        stacks
    }

    /// Drops the registrations of `owner` (an active effect that ended:
    /// its script object goes, so its registrations must not hold a slot
    /// under [`MAX_ANIMATION_REGISTRATIONS`]).
    pub(crate) fn drop_owner(&mut self, owner: Handle) {
        self.registrations.retain(|r| r.owner != owner);
    }

    /// Drops the registrations on `sender`, whose reference is gone.
    pub(crate) fn forget_sender(&mut self, sender: GlobalFormId) {
        self.registrations.retain(|r| r.sender != sender);
    }

    /// Of `gone`, those that registered for events or are watched for
    /// them. A registration on one of `gone` whose graph is gone too does
    /// not count: no event can come.
    pub(crate) fn held_of(&self, gone: &std::collections::HashSet<Handle>) -> Vec<Handle> {
        (self.registrations.iter())
            .map(|r| (r, crate::handle::form_handle(r.sender)))
            .filter(|(r, s)| self.graphs.contains_key(&r.sender) || !gone.contains(s))
            .flat_map(|(r, s)| [r.owner, s])
            .filter(|h| gone.contains(h))
            .collect()
    }

    /// Whether anything waits on the events of `sender`.
    pub(crate) fn wants(&self, sender: GlobalFormId) -> bool {
        self.registrations.iter().any(|r| r.sender == sender)
            || self.waiting.iter().any(|(w, _)| w.sender == sender)
    }

    /// Sets or drops the graph of `reference`. Dropped: the registrations
    /// on it (owner, script, event) and the stacks that waited on it.
    pub(crate) fn set_graph(
        &mut self,
        reference: GlobalFormId,
        graph: Option<Arc<AnimationGraph>>,
    ) -> (Vec<(Handle, String, String)>, Vec<StackId>) {
        match graph {
            Some(g) => {
                self.graphs.insert(reference, g);
                (Vec::new(), Vec::new())
            }
            None => {
                if self.graphs.remove(&reference).is_none() {
                    return (Vec::new(), Vec::new());
                }
                let mut gone = Vec::new();
                self.registrations.retain(|r| {
                    let keep = r.sender != reference;
                    if !keep {
                        gone.push((r.owner, r.script.clone(), r.event.clone()));
                    }
                    keep
                });
                let mut stacks = Vec::new();
                self.waiting.retain(|(w, _)| {
                    let keep = w.sender != reference;
                    if !keep {
                        stacks.push(w.stack);
                    }
                    keep
                });
                (gone, stacks)
            }
        }
    }

    /// For the events `sender` raised, in order: each registration's
    /// owner and script, and the stacks whose wait ends.
    pub(crate) fn raised<'a>(
        &mut self,
        sender: GlobalFormId,
        events: impl IntoIterator<Item = &'a str>,
    ) -> (Vec<(Handle, String, String)>, Vec<StackId>) {
        let mut out = Vec::new();
        let mut woken = Vec::new();
        for e in events {
            let lower = e.to_ascii_lowercase();
            for r in &self.registrations {
                if r.sender == sender && r.event.eq_ignore_ascii_case(e) {
                    out.push((r.owner, r.script.clone(), e.to_owned()));
                }
            }
            self.wake(sender, &lower, &mut woken);
        }
        (out, woken)
    }

    /// Ends the waits on `sender` for `event` (lowercase), into `woken`.
    pub(crate) fn wake(&mut self, sender: GlobalFormId, event: &str, woken: &mut Vec<StackId>) {
        self.waiting.retain(|(w, ev)| {
            let done = w.sender == sender && ev == event;
            if done {
                woken.push(w.stack);
            }
            !done
        });
    }
}

type Res = Result<Value, String>;

fn register(st: &mut State, c: &NativeCall<'_>) -> Res {
    let (owner, script) = this_script(c)?;
    let Some(sender) = form_arg(c, 0) else {
        return Ok(Value::Bool(false));
    };
    let event = string(c, 1);
    // An effect that ended registers nothing (its registrations went with
    // it, see `Runtime::sync_effects`).
    if let crate::handle::Target::Effect(id) = crate::handle::handle_target(owner)
        && st.magic.objects.get(&id).is_none_or(|o| o.ended.is_some())
    {
        return Ok(Value::Bool(false));
    }
    let a = &mut st.anim;
    if !a.knows(sender, &event) {
        return Ok(Value::Bool(false));
    }
    let r = Registration {
        owner,
        script,
        sender,
        event,
    };
    if !a.registrations.iter().any(|x| x.same(&r)) {
        if a.registrations.len() >= MAX_ANIMATION_REGISTRATIONS {
            return Ok(Value::Bool(false));
        }
        a.registrations.push(r);
    }
    Ok(Value::Bool(true))
}

fn unregister(st: &mut State, c: &NativeCall<'_>) -> Res {
    let (owner, script) = this_script(c)?;
    let Some(sender) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    let gone = Registration {
        owner,
        script,
        sender,
        event: string(c, 1),
    };
    st.anim.registrations.retain(|r| !r.same(&gone));
    Ok(Value::None)
}

fn send_animation_event(st: &mut State, c: &NativeCall<'_>) -> Res {
    if let Some(r) = form_arg(c, 0) {
        let event = string(c, 1);
        crate::vehicle::heard(st, r, &event);
        st.anim.send(r, &event);
    }
    Ok(Value::None)
}

fn play_animation(st: &mut State, c: &NativeCall<'_>) -> Res {
    let me = this_form(c)?;
    Ok(Value::Bool(st.anim.send(me, &string(c, 0))))
}

/// The event of an `IDLE` record.
fn idle_event(st: &State, idle: GlobalFormId) -> Option<String> {
    st.world
        .with_record(idle, |info, body| {
            if info.signature.0 != *b"IDLE" {
                return None;
            }
            let i = sky_records::Idle::decode(body, info.localized).ok()?;
            (!i.event.is_empty()).then(|| i.event.into_owned())
        })
        .and_then(|r| r.ok())
        .flatten()
}

fn play_idle(st: &mut State, c: &NativeCall<'_>) -> Res {
    let me = this_form(c)?;
    let Some(event) = form_arg(c, 0).and_then(|i| idle_event(st, i)) else {
        return Ok(Value::Bool(false));
    };
    for other in st.scene_idles.play(me, &event) {
        st.anim.send(other, &event);
    }
    crate::vehicle::heard(st, me, &event);
    Ok(Value::Bool(st.anim.send(me, &event)))
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForAnimationEvent") => register,
        ("Form" | "Alias" | "ActiveMagicEffect", "UnregisterForAnimationEvent") => unregister,
        ("Debug", "SendAnimationEvent") => send_animation_event,
        ("ObjectReference", "PlayAnimation") => play_animation,
        // TODO(unverified): the target of `PlayIdleWithTarget` is not
        // given to the graph.
        ("Actor", "PlayIdle" | "PlayIdleWithTarget") => play_idle,
        _ => return None,
    })
}

/// Holds the stack of `c` until `sender`'s graph raises `event`.
fn wait_for(
    st: &mut State,
    c: &NativeCall<'_>,
    sender: GlobalFormId,
    event: &str,
    listens: bool,
) -> NativeResult {
    st.anim.waiting.push((
        Waiter {
            stack: c.stack,
            sender,
            listens,
        },
        event.to_ascii_lowercase(),
    ));
    NativeResult::Suspend
}

/// `PlayAnimationAndWait` and `WaitForAnimationEvent`: both suspend until
/// the graph raises the event.
pub(crate) fn register_latent(vm: &mut Vm, shared: &Shared) {
    let s = Arc::clone(shared);
    vm.register_native("ObjectReference", "PlayAnimationAndWait", move |c| {
        let mut st = lock(&s);
        let me = match this_form(c) {
            Ok(me) => me,
            Err(e) => return NativeResult::Error(e),
        };
        let wait = string(c, 1);
        if !st.anim.knows(me, &wait) || !st.anim.send(me, &string(c, 0)) {
            return NativeResult::Return(Value::Bool(false));
        }
        wait_for(&mut st, c, me, &wait, false)
    });
    let s = Arc::clone(shared);
    vm.register_native("ObjectReference", "WaitForAnimationEvent", move |c| {
        let mut st = lock(&s);
        let me = match this_form(c) {
            Ok(me) => me,
            Err(e) => return NativeResult::Error(e),
        };
        let wait = string(c, 0);
        // An event its graph does not have would never come.
        if !st.anim.knows(me, &wait) {
            return NativeResult::Return(Value::Bool(false));
        }
        wait_for(&mut st, c, me, &wait, true)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gid(l: u32) -> GlobalFormId {
        GlobalFormId::new(0, l)
    }

    fn reg(owner: u64, script: &str, sender: u32, event: &str) -> Registration {
        Registration {
            owner: Handle(owner),
            script: script.into(),
            sender: gid(sender),
            event: event.into(),
        }
    }

    #[test]
    fn graphs_know_events_without_case() {
        let g = AnimationGraph::new(["FootLeft", "weaponSwing"]);
        assert!(g.knows("footleft") && g.knows("WEAPONSWING"));
        assert!(!g.knows("FootRight"));
    }

    #[test]
    fn raised_events_go_in_order_to_each_registration_in_order() {
        let mut a = AnimEvents::default();
        a.set_graph(gid(1), Some(Arc::new(AnimationGraph::new(["A", "B"]))));
        a.registrations.push(reg(10, "First", 1, "b"));
        a.registrations.push(reg(11, "Second", 1, "A"));
        a.registrations.push(reg(10, "First", 1, "a"));
        a.registrations.push(reg(12, "Other", 2, "a"));
        let (out, _) = a.raised(gid(1), ["A", "B"]);
        let got: Vec<(u64, &str, &str)> = out
            .iter()
            .map(|(h, s, e)| (h.0, s.as_str(), e.as_str()))
            .collect();
        assert_eq!(
            got,
            [(11, "Second", "A"), (10, "First", "A"), (10, "First", "B")]
        );
    }

    #[test]
    fn dropping_a_graph_drops_its_registrations_and_waits() {
        let mut a = AnimEvents::default();
        a.set_graph(gid(1), Some(Arc::new(AnimationGraph::new(["A"]))));
        a.set_graph(gid(2), Some(Arc::new(AnimationGraph::new(["A"]))));
        a.registrations.push(reg(10, "S", 1, "a"));
        a.registrations.push(reg(10, "S", 2, "a"));
        a.waiting.push((
            Waiter {
                stack: StackId(7),
                sender: gid(1),
                listens: true,
            },
            "a".into(),
        ));
        assert!(a.wants(gid(1)));
        let (gone, stacks) = a.set_graph(gid(1), None);
        assert_eq!(gone, [(Handle(10), "S".to_owned(), "a".to_owned())]);
        assert_eq!(stacks, [StackId(7)]);
        assert!(!a.wants(gid(1)) && a.wants(gid(2)));
        assert!(!a.send(gid(1), "A"), "no graph: nothing sent");
        assert!(a.send(gid(2), "a"));
        assert_eq!(
            a.take(),
            [AnimationRequest::Event {
                reference: gid(2),
                event: "a".into()
            }]
        );
    }

    #[test]
    fn requests_are_capped_oldest_first() {
        let mut a = AnimEvents::default();
        a.set_graph(gid(1), Some(Arc::new(AnimationGraph::new(["A"]))));
        for _ in 0..MAX_ANIMATION_REQUESTS + 3 {
            a.send(gid(1), "A");
        }
        assert_eq!(a.take().len(), MAX_ANIMATION_REQUESTS);
        assert_eq!(a.dropped, 3);
    }
}
