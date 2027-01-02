//! Answers quests ask for, and calls beside them that change one.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{Native, boolean, this_form};
use crate::natives_world::{this_typed, typed_arg};
use crate::state::State;

type Res = Result<Value, String>;

/// `Location.GetRefTypeAliveCount(akRefType)`: the alive, enabled
/// references of the type whose editor location is the location, not those
/// that wandered into it (CK wiki "GetRefTypeAliveCount - Location",
/// <https://ck.uesp.net/wiki/GetRefTypeAliveCount_-_Location>).
/// A child location's references are not counted: the location's own
/// `LCSR` list does not name them either.
fn ref_type_alive_count(st: &mut State, c: &NativeCall<'_>) -> Res {
    let location = this_typed(st, c, "Location")?;
    let n = match typed_arg(st, c, 0, "LocationRefType") {
        Some(ref_type) => st.ref_type_alive(location, ref_type),
        None => 0,
    };
    Ok(Value::Int(i32::try_from(n).unwrap_or(i32::MAX)))
}

/// `Form.GetGoldValue()`: "the value of this form in gold", -1 for a form
/// without one; an enchanted item gives its base value (CK wiki
/// "GetGoldValue - Form", <https://ck.uesp.net/wiki/GetGoldValue_-_Form>),
/// one enchanted at play the value of what it was made from. A placed
/// reference, which scripts ask too, answers for its base.
fn gold_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_form(c)?;
    let value = gold_value_of(st, id);
    Ok(Value::Int(value))
}

fn gold_value_of(st: &mut State, id: GlobalFormId) -> i32 {
    let form = st.reference(id).and_then(|r| r.base).unwrap_or(id);
    let form = st.base_item(form);
    st.item_info(form).map_or(-1, |i| i.value.max(0))
}

/// `Cell.SetPublic(abPublic = True)`: "sets this cell as public or
/// private" (CK wiki "SetPublic - Cell",
/// <https://ck.uesp.net/wiki/SetPublic_-_Cell>). Read by
/// [`State::private_cell`] in place of the record's public area flag, and
/// saved.
fn set_public(st: &mut State, c: &NativeCall<'_>) -> Res {
    let cell = this_typed(st, c, "Cell")?;
    st.set_cell_public(cell, boolean(c, 0, true));
    Ok(Value::None)
}

/// `Actor.ResetHealthAndLimbs()`: "resets this actor's health and restores
/// all his limbs" (CK wiki "ResetHealthAndLimbs - Actor",
/// <https://ck.uesp.net/wiki/ResetHealthAndLimbs_-_Actor>). The health
/// damage goes; the runtime keeps no limb damage. A dead actor stays dead
/// (TODO(unverified)).
fn reset_health_and_limbs(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_form(c)?;
    if st.is_dead(id) == Some(false) {
        st.av_restore(id, "Health", f32::MAX);
    }
    Ok(Value::None)
}

/// `Actor.ClearExtraArrows()`: clears the arrows left stuck in an actor
/// (CK wiki "ClearExtraArrows - Actor",
/// <https://ck.uesp.net/wiki/ClearExtraArrows_-_Actor>). None stick here,
/// so there is nothing to clear; a dragon's death calls it.
fn clear_extra_arrows(_: &mut State, c: &NativeCall<'_>) -> Res {
    this_form(c)?;
    Ok(Value::None)
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Location", "GetRefTypeAliveCount") => ref_type_alive_count,
        ("Form", "GetGoldValue") => gold_value,
        ("Cell", "SetPublic") => set_public,
        ("Actor", "ResetHealthAndLimbs") => reset_health_and_limbs,
        ("Actor", "GetDialogueTarget") => crate::dialogue::get_dialogue_target,
        ("Actor", "ClearExtraArrows") => clear_extra_arrows,
        _ => return crate::sound::function(class, name),
    })
}
