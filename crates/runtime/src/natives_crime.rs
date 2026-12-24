//! Natives of perks, sneaking and crime (`perks.rs`, `crime.rs`).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::crime::CrimeKind;
use crate::natives::{Native, boolean, form_arg, int, this_form};
use crate::state::State;

type Res = Result<Value, String>;

fn this_actor(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.is_actor(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

fn this_faction(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.form_type(id) == "Faction" {
        Ok(id)
    } else {
        Err(format!("{id:?} is not a faction"))
    }
}

// ---------------------------------------------------------------- perks

fn has_perk(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(
        form_arg(c, 0).is_some_and(|p| st.has_perk(id, p)),
    ))
}

fn remove_perk(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if let Some(p) = form_arg(c, 0) {
        st.remove_perk(id, p);
    }
    Ok(Value::None)
}

// ------------------------------------------------------------- sneaking

fn is_sneaking(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_sneaking(id)))
}

/// `IsDetectedBy(akOther)`: whether the other actor has detected this one.
fn is_detected_by(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(
        form_arg(c, 0).is_some_and(|o| st.detects(o, id)),
    ))
}

// ---------------------------------------------------------------- actors

fn is_guard(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_guard(id)))
}

fn get_crime_faction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(match st.actor_crime_faction(id) {
        Some(f) => st.form_value(f),
        None => Value::None,
    })
}

fn is_trespassing(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_trespassing(id)))
}

/// `Actor.SendAssaultAlarm`: as if the player had attacked this actor.
fn actor_assault_alarm(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    st.crime_alarm(CrimeKind::Assault, id);
    Ok(Value::None)
}

/// `Actor.SendTrespassAlarm(akCriminal)`: this actor saw a trespass.
fn actor_trespass_alarm(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if form_arg(c, 0) == Some(st.player) {
        st.crime_alarm(CrimeKind::Trespass, id);
    }
    Ok(Value::None)
}

fn set_player_resisting_arrest(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    st.resist_arrest(id);
    Ok(Value::None)
}

/// `IsArrested`, `IsArrestingTarget`, `IsPlayersLastRiddenHorse`...:
/// nobody is held under arrest (jail puts the player at the marker at
/// once).
fn never(st: &mut State, c: &NativeCall<'_>) -> Res {
    this_actor(st, c)?;
    Ok(Value::Bool(false))
}

// -------------------------------------------------------------- factions

fn get_crime_gold(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.crime_gold(f).total() as i32))
}

fn get_crime_gold_violent(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.crime_gold(f).violent as i32))
}

fn get_crime_gold_non_violent(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.crime_gold(f).nonviolent as i32))
}

/// `ModCrimeGold(aiAmount, abViolent = false)`.
fn mod_crime_gold(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    st.mod_crime_gold(f, int(c, 0, 0), boolean(c, 1, false));
    Ok(Value::None)
}

/// `SetCrimeGold(aiGold)`: the non-violent part.
fn set_crime_gold(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    st.set_crime_gold(f, int(c, 0, 0), false);
    Ok(Value::None)
}

fn set_crime_gold_violent(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    st.set_crime_gold(f, int(c, 0, 0), true);
    Ok(Value::None)
}

fn can_pay_crime_gold(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Bool(st.can_pay_crime_gold(f)))
}

/// `PlayerPayCrimeGold(abRemoveStolenItems = true, abGoToJail = true)`.
/// The player is not moved to the jail's marker.
// Not done: `abGoToJail` moves a player who pays to where one released
// from the jail stands (CK wiki "PlayerPayCrimeGold - Faction").
fn player_pay_crime_gold(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    st.pay_crime_gold(f);
    if boolean(c, 0, true) {
        st.take_stolen_goods(f);
    }
    Ok(Value::None)
}

/// `SendPlayerToJail(abRemoveInventory = true, abRealJail = true)`.
fn send_player_to_jail(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    st.send_player_to_jail(f, boolean(c, 0, true), boolean(c, 1, true));
    Ok(Value::None)
}

/// `Faction.SendAssaultAlarm`: as if the player had attacked a member.
fn faction_assault_alarm(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    if let Some(def) = st.crime_faction_def(f) {
        let gold = def.gold.unwrap_or(st.crime.settings).of(CrimeKind::Assault);
        st.mod_crime_gold(f, gold as i32, true);
    }
    Ok(Value::None)
}

fn get_infamy(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.infamy(f).total() as i32))
}

fn get_infamy_violent(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.infamy(f).violent as i32))
}

fn get_infamy_non_violent(st: &mut State, c: &NativeCall<'_>) -> Res {
    let f = this_faction(st, c)?;
    Ok(Value::Int(st.infamy(f).nonviolent as i32))
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Actor", "HasPerk") => has_perk,
        ("Actor", "RemovePerk") => remove_perk,
        ("Actor", "IsSneaking") => is_sneaking,
        ("Actor", "IsDetectedBy") => is_detected_by,
        ("Actor", "IsGuard") => is_guard,
        ("Actor", "GetCrimeFaction") => get_crime_faction,
        ("Actor", "IsTrespassing") => is_trespassing,
        ("Actor", "SendAssaultAlarm") => actor_assault_alarm,
        ("Actor", "SendTrespassAlarm") => actor_trespass_alarm,
        ("Actor", "SetPlayerResistingArrest") => set_player_resisting_arrest,
        ("Actor", "IsArrested" | "IsArrestingTarget") => never,
        ("Faction", "GetCrimeGold") => get_crime_gold,
        ("Faction", "GetCrimeGoldViolent") => get_crime_gold_violent,
        ("Faction", "GetCrimeGoldNonViolent") => get_crime_gold_non_violent,
        ("Faction", "ModCrimeGold") => mod_crime_gold,
        ("Faction", "SetCrimeGold") => set_crime_gold,
        ("Faction", "SetCrimeGoldViolent") => set_crime_gold_violent,
        ("Faction", "CanPayCrimeGold") => can_pay_crime_gold,
        ("Faction", "PlayerPayCrimeGold") => player_pay_crime_gold,
        ("Faction", "SendPlayerToJail") => send_player_to_jail,
        ("Faction", "SendAssaultAlarm") => faction_assault_alarm,
        ("Faction", "GetInfamy") => get_infamy,
        ("Faction", "GetInfamyViolent") => get_infamy_violent,
        ("Faction", "GetInfamyNonViolent") => get_infamy_non_violent,
        _ => return crate::natives_items::function(class, name),
    })
}
