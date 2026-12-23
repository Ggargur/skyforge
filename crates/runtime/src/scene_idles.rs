//! Idles two or more actors play together on one piece of furniture: the
//! executioner's block, whose script (`HeadChopBlockHookupSCRIPT`) makes
//! the executioner and the guard dependents of the victim
//! (`AddDependentAnimatedObjectReference`) and then plays the idle on the
//! victim alone.
//!
//! * A `PlayIdle` on an actor with dependents is played to them too. The
//!   function has no description in the Creation Kit wiki that could be
//!   read (its page refused the request). TODO(unverified): inferred from
//!   the data, where the executioner's and the guard's graphs take
//!   `IdleExecutionerChop` and nothing but this script sends it to them.
//! * The graphs are not saved, so after a load they start over. The script
//!   takes no activation for the two seconds after it played the idle, then
//!   forgets the victim: an actor that sits down again within them would
//!   not count, and the chop never come again. Each actor's part is kept,
//!   and the host plays it once the actor is back on its marker. (Later the
//!   script starts the chop anew as well, which the clip under way ignores.)
//!   It is forgotten when the actor that leads it dies, when the actor is
//!   disabled, and when the host sees it leave its furniture.
//!
//! The dependents themselves are not saved: the script names them and
//! plays in one go, and drops them two seconds later.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{form_arg, lock, this_ref};
use crate::runtime::Runtime;
use crate::state::State;

/// Masters with dependents at once, and dependents of one.
const MAX_MASTERS: usize = 16;
const MAX_DEPENDENTS: usize = 8;
/// Parts kept at once.
pub const MAX_HELD_IDLES: usize = 64;
/// Longest event name kept.
pub const MAX_IDLE_EVENT: usize = 128;

/// One actor's part in an idle played together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldIdle {
    pub actor: GlobalFormId,
    /// The actor the idle was played on.
    pub leader: GlobalFormId,
    pub event: String,
}

#[derive(Debug, Default)]
pub(crate) struct SceneIdles {
    dependents: BTreeMap<GlobalFormId, Vec<GlobalFormId>>,
    /// Part and leader, by actor.
    held: BTreeMap<GlobalFormId, (GlobalFormId, String)>,
}

impl SceneIdles {
    pub(crate) fn snapshot(&self) -> Vec<HeldIdle> {
        self.held
            .iter()
            .map(|(&actor, (leader, event))| HeldIdle {
                actor,
                leader: *leader,
                event: event.clone(),
            })
            .collect()
    }

    pub(crate) fn restore(held: &[HeldIdle]) -> SceneIdles {
        SceneIdles {
            dependents: BTreeMap::new(),
            held: held
                .iter()
                .take(MAX_HELD_IDLES)
                .map(|h| (h.actor, (h.leader, h.event.clone())))
                .collect(),
        }
    }

    /// `actor` is dead or gone: its part, and those it leads, are over.
    pub(crate) fn forget(&mut self, actor: GlobalFormId) {
        self.held
            .retain(|a, (leader, _)| *a != actor && *leader != actor);
        self.dependents.remove(&actor);
    }

    /// `event` was played on `leader`: the dependents that play it too,
    /// each part kept.
    pub(crate) fn play(&mut self, leader: GlobalFormId, event: &str) -> Vec<GlobalFormId> {
        let Some(others) = self.dependents.get(&leader).cloned() else {
            return Vec::new();
        };
        if event.len() <= MAX_IDLE_EVENT {
            for &actor in std::iter::once(&leader).chain(&others) {
                if self.held.len() < MAX_HELD_IDLES || self.held.contains_key(&actor) {
                    self.held.insert(actor, (leader, event.to_owned()));
                }
            }
        }
        others
    }
}

fn add_dependent(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let me = this_ref(st, c)?;
    let Some(other) = form_arg(c, 0).filter(|&o| o != me && st.reference(o).is_some()) else {
        return Ok(Value::Bool(false));
    };
    let all = &mut st.scene_idles.dependents;
    if !all.contains_key(&me) && all.len() >= MAX_MASTERS {
        return Ok(Value::Bool(false));
    }
    let list = all.entry(me).or_default();
    if list.contains(&other) {
        return Ok(Value::Bool(true));
    }
    if list.len() >= MAX_DEPENDENTS {
        return Ok(Value::Bool(false));
    }
    list.push(other);
    Ok(Value::Bool(true))
}

fn remove_dependent(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let me = this_ref(st, c)?;
    let other = form_arg(c, 0);
    let all = &mut st.scene_idles.dependents;
    let Some(list) = all.get_mut(&me) else {
        return Ok(Value::Bool(false));
    };
    let before = list.len();
    list.retain(|&d| Some(d) != other);
    let removed = list.len() < before;
    if list.is_empty() {
        all.remove(&me);
    }
    Ok(Value::Bool(removed))
}

type Native = fn(&mut State, &NativeCall<'_>) -> Result<Value, String>;

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("ObjectReference", "AddDependentAnimatedObjectReference") => add_dependent,
        ("ObjectReference", "RemoveDependentAnimatedObjectReference") => remove_dependent,
        _ => return None,
    })
}

impl Runtime {
    /// The part `actor` has in an idle played together whose leader is
    /// still alive: what its graph should be playing.
    pub fn held_idle(&self, actor: GlobalFormId) -> Option<String> {
        let mut st = lock(&self.shared);
        let (leader, event) = st.scene_idles.held.get(&actor)?.clone();
        let over = [actor, leader]
            .iter()
            .any(|&a| st.is_dead(a) == Some(true) || st.reference(a).is_none_or(|r| r.disabled));
        if over {
            st.scene_idles.held.remove(&actor);
            return None;
        }
        Some(event)
    }

    /// The host saw `actor` leave its furniture: its part is over.
    pub fn drop_held_idle(&mut self, actor: GlobalFormId) {
        lock(&self.shared).scene_idles.held.remove(&actor);
    }

    /// Whether `actor` (or its base or race) has `keyword`, as the
    /// condition `HasKeyword` answers.
    pub fn actor_has_keyword(&self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        st.keywords(actor).contains(&keyword)
            || st
                .actor_race(actor)
                .is_some_and(|r| st.keywords(r).contains(&keyword))
    }
}
