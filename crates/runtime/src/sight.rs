//! Line of sight for scripts: `HasLOS`, `RegisterForLOS`,
//! `RegisterForSingleLOSGain`, `RegisterForSingleLOSLost` and
//! `UnregisterForLOS`, with `OnGainLOS` and `OnLostLOS`.
//!
//! The runtime keeps what is asked; the host, which has the camera, the
//! actors and the collision, answers. It takes the pairs to look at with
//! [`Runtime::sight_asks`] and reports each with
//! [`Runtime::sight_result`]. The `HasLOS` calls go first; the
//! registrations take turns, so the rays of a frame do not grow with
//! their number.
//!
//! A registration is the object's, not one script's: every script of it
//! hears the event (`MQ106`'s stage fragment registers and `MQ106Script`
//! has the handler; a comment of `CWMission03`'s says the same).
//! From the scripts' comments (`Actor.psc`, `Form.psc`): only the player
//! can look for something that is not an actor; a registration answers at
//! once for how things stand, then `RegisterForLOS` on each change, and
//! the single forms fire once, at the first time their side holds.
//!
//! `HasLOS` suspends its stack until the host answers, a frame later.
//! TODO(unverified): the original answers within the call. Before a host
//! has ever asked for pairs (a runtime without a game around it) it
//! returns false at once.

use std::collections::VecDeque;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, NativeCall, NativeResult, StackId, Value, Vm};

use crate::handle::{Target, handle_target};
use crate::natives::{Shared, form_arg, lock, this_form, this_script};
use crate::runtime::Runtime;
use crate::state::State;

/// The most registrations kept: one more is refused.
pub const MAX_SIGHT_REGISTRATIONS: usize = 1024;

/// What a registration waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SightKind {
    /// `RegisterForLOS`: every change.
    Changes,
    /// `RegisterForSingleLOSGain`.
    Gain,
    /// `RegisterForSingleLOSLost`.
    Loss,
}

/// One registration.
#[derive(Debug, Clone, PartialEq)]
pub struct SightRegistration {
    /// The form, alias or effect that registered.
    pub owner: Handle,
    pub viewer: GlobalFormId,
    pub target: GlobalFormId,
    pub kind: SightKind,
    /// What the host last reported; None: not yet.
    pub seen: Option<bool>,
}

impl SightRegistration {
    fn same(&self, o: &SightRegistration) -> bool {
        self.owner == o.owner
            && self.viewer == o.viewer
            && self.target == o.target
            && self.kind == o.kind
    }
}

/// What a save keeps ([`crate::RuntimeSnapshot::sight`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SightSnapshot {
    /// In the order they take their turns.
    pub registrations: Vec<SightRegistration>,
    /// The `HasLOS` stacks: a load ends them with false.
    pub waiting: Vec<u64>,
}

impl SightSnapshot {
    /// Whether a save may hold this: no registration and no stack twice,
    /// and no more than [`MAX_SIGHT_REGISTRATIONS`] of either.
    pub fn check(&self) -> Result<(), String> {
        let list = &self.registrations;
        if list.len() > MAX_SIGHT_REGISTRATIONS {
            return Err(format!("{} line of sight registrations", list.len()));
        }
        let mut keys: Vec<_> = list
            .iter()
            .map(|r| (r.owner.0, r.viewer, r.target, r.kind as u8))
            .collect();
        keys.sort_unstable();
        if keys.windows(2).any(|w| w[0] == w[1]) {
            return Err("a line of sight registration twice".into());
        }
        let mut waiting = self.waiting.clone();
        waiting.sort_unstable();
        if waiting.len() > MAX_SIGHT_REGISTRATIONS || waiting.windows(2).any(|w| w[0] == w[1]) {
            return Err("a HasLOS stack twice or too many".into());
        }
        Ok(())
    }
}

/// The line of sight side of the shared state.
#[derive(Debug, Default)]
pub(crate) struct Sights {
    registrations: VecDeque<SightRegistration>,
    /// `HasLOS` stacks with their viewer and target.
    queries: Vec<(StackId, GlobalFormId, GlobalFormId)>,
    /// A host has asked for pairs.
    hosted: bool,
}

impl Sights {
    pub(crate) fn snapshot(&self) -> SightSnapshot {
        let mut waiting: Vec<u64> = self.queries.iter().map(|q| q.0.0).collect();
        waiting.sort_unstable();
        SightSnapshot {
            registrations: self.registrations.iter().cloned().collect(),
            waiting,
        }
    }

    /// Who has a registration.
    pub(crate) fn owners(&self) -> impl Iterator<Item = sky_papyrus::Handle> + '_ {
        self.registrations.iter().map(|r| r.owner)
    }

    /// Drops the registrations made by `owners`.
    pub(crate) fn forget_owners(
        &mut self,
        owners: &std::collections::HashSet<sky_papyrus::Handle>,
    ) {
        self.registrations.retain(|r| !owners.contains(&r.owner));
    }

    /// Takes a save's registrations; the queries go with their stacks.
    pub(crate) fn restore(&mut self, s: &SightSnapshot) {
        self.queries.clear();
        self.registrations = s
            .registrations
            .iter()
            .take(MAX_SIGHT_REGISTRATIONS)
            .cloned()
            .collect();
    }

    /// Drops the registrations of `owner` (an active effect that ended).
    pub(crate) fn drop_owner(&mut self, owner: Handle) {
        self.registrations.retain(|r| r.owner != owner);
    }

    /// Drops what looks from or at `id`, or is its script's: the
    /// reference is gone.
    pub(crate) fn forget(&mut self, id: GlobalFormId) {
        let h = crate::handle::form_handle(id);
        self.registrations
            .retain(|r| r.viewer != id && r.target != id && r.owner != h);
    }
}

impl State {
    fn is_actor_ref(&mut self, id: GlobalFormId) -> bool {
        self.reference(id).is_some_and(|r| r.signature == *b"ACHR")
    }

    /// The viewer and target of a call, when the pair may be looked at.
    fn sight_pair(
        &mut self,
        viewer: Option<GlobalFormId>,
        target: Option<GlobalFormId>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        let (viewer, target) = (viewer?, target?);
        if !self.is_actor_ref(viewer) || self.reference(target).is_none() {
            return None;
        }
        (viewer == self.player || self.is_actor_ref(target)).then_some((viewer, target))
    }
}

fn register(st: &mut State, c: &NativeCall<'_>, kind: SightKind) -> Result<Value, String> {
    let (owner, _) = this_script(c)?;
    // An effect that ended registers nothing.
    if let Target::Effect(id) = handle_target(owner)
        && st.magic.objects.get(&id).is_none_or(|o| o.ended.is_some())
    {
        return Ok(Value::None);
    }
    let Some((viewer, target)) = st.sight_pair(form_arg(c, 0), form_arg(c, 1)) else {
        return Ok(Value::None);
    };
    let new = SightRegistration {
        owner,
        viewer,
        target,
        kind,
        seen: None,
    };
    // Again: it answers again.
    let list = &mut st.sight.registrations;
    if let Some(old) = list.iter_mut().find(|r| r.same(&new)) {
        old.seen = None;
    } else if list.len() < MAX_SIGHT_REGISTRATIONS {
        list.push_back(new);
    }
    Ok(Value::None)
}

fn register_changes(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    register(st, c, SightKind::Changes)
}

fn register_gain(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    register(st, c, SightKind::Gain)
}

fn register_loss(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    register(st, c, SightKind::Loss)
}

fn unregister(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (owner, _) = this_script(c)?;
    let (viewer, target) = (form_arg(c, 0), form_arg(c, 1));
    st.sight
        .registrations
        .retain(|r| !(r.owner == owner && Some(r.viewer) == viewer && Some(r.target) == target));
    Ok(Value::None)
}

pub(crate) fn function(class: &str, name: &str) -> Option<crate::natives::Native> {
    if !matches!(class, "Form" | "Alias" | "ActiveMagicEffect") {
        return None;
    }
    Some(match name {
        "RegisterForLOS" => register_changes,
        "RegisterForSingleLOSGain" => register_gain,
        "RegisterForSingleLOSLost" => register_loss,
        "UnregisterForLOS" => unregister,
        _ => return None,
    })
}

/// `HasLOS`: suspends until the host has looked.
pub(crate) fn register_latent(vm: &mut Vm, shared: &Shared) {
    let s = Shared::clone(shared);
    vm.register_native("Actor", "HasLOS", move |c| {
        let mut st = lock(&s);
        let viewer = match this_form(c) {
            Ok(v) => v,
            Err(e) => return NativeResult::Error(e),
        };
        let pair = st.sight_pair(Some(viewer), form_arg(c, 0));
        match pair {
            // Oneself is in one's sight.
            Some((v, t)) if v == t => NativeResult::Return(Value::Bool(true)),
            Some((v, t)) if st.sight.hosted && st.sight.queries.len() < MAX_SIGHT_REGISTRATIONS => {
                st.sight.queries.push((c.stack, v, t));
                NativeResult::Suspend
            }
            _ => NativeResult::Return(Value::Bool(false)),
        }
    });
}

impl Runtime {
    /// The base a reference was placed from.
    pub fn reference_base(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).reference(id)?.base
    }

    /// The pairs (viewer, target) for the host to look at now, at most
    /// `max`: those of the waiting `HasLOS` calls, then the registrations
    /// whose turn it is. Each is answered with
    /// [`Runtime::sight_result`].
    pub fn sight_asks(&mut self, max: usize) -> Vec<(GlobalFormId, GlobalFormId)> {
        let mut st = lock(&self.shared);
        let sight = &mut st.sight;
        sight.hosted = true;
        let mut out: Vec<(GlobalFormId, GlobalFormId)> = Vec::new();
        for &(_, v, t) in &sight.queries {
            if out.len() < max && !out.contains(&(v, t)) {
                out.push((v, t));
            }
        }
        for _ in 0..sight.registrations.len() {
            if out.len() >= max {
                break;
            }
            let Some(r) = sight.registrations.pop_front() else {
                break;
            };
            if !out.contains(&(r.viewer, r.target)) {
                out.push((r.viewer, r.target));
            }
            sight.registrations.push_back(r);
        }
        out
    }

    /// Whether `viewer` sees `target`, as the host found: the `HasLOS`
    /// calls on the pair return it, and its registrations hear of it.
    /// None: one of the two is not there to be looked at or from; the
    /// calls return false and the registrations wait. Returns the
    /// handlers queued.
    pub fn sight_result(
        &mut self,
        viewer: GlobalFormId,
        target: GlobalFormId,
        seen: Option<bool>,
    ) -> usize {
        let pair = (viewer, target);
        let mut stacks = Vec::new();
        let mut events = Vec::new();
        let args = {
            let mut st = lock(&self.shared);
            st.sight.queries.retain(|&(s, v, t)| {
                let done = (v, t) == pair;
                if done {
                    stacks.push(s);
                }
                !done
            });
            st.sight.registrations.retain_mut(|r| {
                let Some(seen) = seen else {
                    return true;
                };
                if (r.viewer, r.target) != pair {
                    return true;
                }
                let news = r.seen != Some(seen);
                r.seen = Some(seen);
                let fires = match r.kind {
                    SightKind::Changes => news,
                    SightKind::Gain => seen,
                    SightKind::Loss => !seen,
                };
                if fires {
                    events.push(r.owner);
                }
                !(fires && r.kind != SightKind::Changes)
            });
            if events.is_empty() {
                Vec::new()
            } else {
                vec![st.form_value(viewer), st.form_value(target)]
            }
        };
        for s in stacks {
            self.vm_mut().resume(s, Value::Bool(seen == Some(true)));
        }
        let event = if seen == Some(true) {
            "OnGainLOS"
        } else {
            "OnLostLOS"
        };
        events
            .into_iter()
            .map(|owner| self.vm_mut().send_event(owner, event, args.clone()))
            .sum()
    }
}
