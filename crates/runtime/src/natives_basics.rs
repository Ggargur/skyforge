//! The natives the census of the masters' scripts put first
//! (`tests/it/natives_census.rs`): a script's sums and clocks, and the
//! queries and changes that hold quests up.
//!
//! What each does is the comment on it in its script's shipped source
//! (`Scripts.zip`). `Math`'s angles are degrees. Nothing here is saved by
//! itself: a placed actor is a created reference and a rank is the actor's.

use std::sync::OnceLock;
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{Native, float, form_arg, int, this_form, this_ref};
use crate::state::State;

type Res = Result<Value, String>;

/// `GameDaysPassed` of `Skyrim.esm`.
const GAME_DAYS_PASSED: u32 = 0x39;
/// The most links `GetNthLinkedRef` walks: chains may go round.
const MAX_LINKS: i32 = 4096;

/// When this process started counting: the first runtime made.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// TODO(unverified): what the game answers where there is no number (the
/// root of a negative one, an overflow); 0 is given.
fn finite(x: f32) -> Value {
    Value::Float(if x.is_finite() { x } else { 0.0 })
}

fn arg(c: &NativeCall<'_>) -> f32 {
    float(c, 0, 0.0)
}

fn abs(_: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(finite(arg(c).abs()))
}

fn floor(_: &mut State, c: &NativeCall<'_>) -> Res {
    // Saturates, and a NaN is 0.
    Ok(Value::Int(arg(c).floor() as i32))
}

fn sqrt(_: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(finite(arg(c).sqrt()))
}

fn cos(_: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(finite(arg(c).to_radians().cos()))
}

fn sin(_: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(finite(arg(c).to_radians().sin()))
}

fn pow(_: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(finite(arg(c).powf(float(c, 1, 0.0))))
}

/// "The current game time in terms of game days passed (same as the global
/// variable)"; without the global, the clock's own hours.
fn game_time(st: &mut State, _: &NativeCall<'_>) -> Res {
    let days = st.global(GlobalFormId::new(0, GAME_DAYS_PASSED));
    Ok(finite(days.unwrap_or((st.clock_game / 24.0) as f32)))
}

/// "Seconds since the application started": real time, menus included.
fn real_time(_: &mut State, _: &NativeCall<'_>) -> Res {
    let started = STARTED.get_or_init(Instant::now);
    Ok(finite(started.elapsed().as_secs_f32()))
}

/// `PlaceActorAtMe(akActorToPlace, aiLevelMod = 4, akZone = None)`.
/// TODO(unverified): the level modifier and the zone are not applied; the
/// actor's level is rolled as any placed actor's is.
fn place_actor_at_me(st: &mut State, c: &NativeCall<'_>) -> Res {
    let at = this_ref(st, c)?;
    let base = form_arg(c, 0).filter(|&b| st.form_type(b) == "ActorBase");
    let placed = base.and_then(|b| st.place_at(b, at, 1, false));
    st.made.extend(placed);
    Ok(placed.map_or(Value::None, |r| st.form_value(r)))
}

/// "0 = self, 1 = GetLinkedRef, 2 = GetLinkedRef.GetLinkedRef, etc".
fn nth_linked_ref(st: &mut State, c: &NativeCall<'_>) -> Res {
    let mut at = this_ref(st, c)?;
    let n = int(c, 0, 0);
    if !(0..=MAX_LINKS).contains(&n) {
        return Ok(Value::None);
    }
    for _ in 0..n {
        match st.linked_ref(at, None) {
            Some(next) => at = next,
            None => return Ok(Value::None),
        }
    }
    Ok(st.form_value(at))
}

/// TODO(unverified): one who is not in the faction stays out; the source
/// only says the rank is modified.
fn mod_faction_rank(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_ref(st, c)?;
    if let Some(faction) = form_arg(c, 0)
        && let Some(rank @ 0..) = st.faction_rank(actor, faction)
    {
        st.set_faction_rank(actor, faction, rank.saturating_add(int(c, 1, 0)));
    }
    Ok(Value::None)
}

/// "In the loaded area": the host shows the cell.
fn is_attached(st: &mut State, c: &NativeCall<'_>) -> Res {
    let cell = this_form(c)?;
    Ok(Value::Bool(st.shown_cells.contains(&cell)))
}

pub(crate) const NATIVES: [(&str, &str); 13] = [
    ("Math", "abs"),
    ("Math", "Floor"),
    ("Math", "sqrt"),
    ("Math", "cos"),
    ("Math", "sin"),
    ("Math", "pow"),
    ("Utility", "GetCurrentGameTime"),
    ("Utility", "GetCurrentRealTime"),
    ("ObjectReference", "PlaceActorAtMe"),
    ("ObjectReference", "GetNthLinkedRef"),
    ("ObjectReference", "IsInDialogueWithPlayer"),
    ("Actor", "ModFactionRank"),
    ("Cell", "IsAttached"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    STARTED.get_or_init(Instant::now);
    Some(match (class, name) {
        ("Math", "abs") => abs,
        ("Math", "Floor") => floor,
        ("Math", "sqrt") => sqrt,
        ("Math", "cos") => cos,
        ("Math", "sin") => sin,
        ("Math", "pow") => pow,
        ("Utility", "GetCurrentGameTime") => game_time,
        ("Utility", "GetCurrentRealTime") => real_time,
        ("ObjectReference", "PlaceActorAtMe") => place_actor_at_me,
        ("ObjectReference", "GetNthLinkedRef") => nth_linked_ref,
        ("ObjectReference", "IsInDialogueWithPlayer") => {
            crate::dialogue::is_in_dialogue_with_player
        }
        ("Actor", "ModFactionRank") => mod_faction_rank,
        ("Cell", "IsAttached") => is_attached,
        _ => return None,
    })
}
