//! Natives the opening calls that belong to no other module: save and help
//! message requests, a reference's way home, and a few queries.
//!
//! The requests are for the host: it saves ([`Runtime::save_request`]) and
//! shows help messages ([`Message::Help`]). Neither is saved.
//!
//! `ShowAsHelpMessage` and `ResetHelpMessage` are as the CK wiki's pages of
//! them describe (read as search excerpts). The others do what their names
//! and the game's scripts' use of them say.
//! TODO(unverified): their CK wiki pages were not read.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_world::CellSpace;

use crate::natives::{Native, float, form_arg, int, string, this_form, this_ref};
use crate::state::{Message, State};
use crate::{Runtime, natives::lock};

type Res = Result<Value, String>;

/// A save a script asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveRequest {
    /// `Game.RequestSave`: a new save.
    Save,
    /// `Game.RequestAutoSave`.
    Auto,
}

/// The requests not yet carried out: one of each kind at most.
#[derive(Debug, Default)]
pub(crate) struct SaveRequests {
    save: bool,
    auto: bool,
}

impl Runtime {
    /// The oldest save a script asked for and the host has not yet made
    /// ([`Runtime::save_made`]).
    pub fn save_request(&self) -> Option<SaveRequest> {
        let st = lock(&self.shared);
        let r = &st.save_requests;
        match (r.save, r.auto) {
            (true, _) => Some(SaveRequest::Save),
            (_, true) => Some(SaveRequest::Auto),
            _ => None,
        }
    }

    /// Asks for a save, as the scripts do.
    pub fn request_save(&mut self, request: SaveRequest) {
        let mut st = lock(&self.shared);
        match request {
            SaveRequest::Save => st.save_requests.save = true,
            SaveRequest::Auto => st.save_requests.auto = true,
        }
    }

    /// The host made (or gave up on) the save asked for.
    pub fn save_made(&mut self, request: SaveRequest) {
        let mut st = lock(&self.shared);
        match request {
            SaveRequest::Save => st.save_requests.save = false,
            SaveRequest::Auto => st.save_requests.auto = false,
        }
    }
}

fn request_save(st: &mut State, _: &NativeCall<'_>) -> Res {
    st.save_requests.save = true;
    Ok(Value::None)
}

fn request_auto_save(st: &mut State, _: &NativeCall<'_>) -> Res {
    st.save_requests.auto = true;
    Ok(Value::None)
}

/// No gamepad is read ([`crate::player_controls`]).
fn using_gamepad(_: &mut State, _: &NativeCall<'_>) -> Res {
    Ok(Value::Bool(false))
}

fn show_as_help_message(st: &mut State, c: &NativeCall<'_>) -> Res {
    let message = this_form(c)?;
    let (duration, interval) = (float(c, 1, 0.0), float(c, 2, 0.0));
    st.push_message(Message::Help {
        message,
        event: string(c, 0),
        duration,
        interval,
        times: int(c, 3, 0),
    });
    Ok(Value::None)
}

fn reset_help_message(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.push_message(Message::ResetHelp(string(c, 0)));
    Ok(Value::None)
}

/// Back to where the record places it. A reference made at run time has no
/// such place and stays.
/// TODO(unverified): one in an inventory leaves it, as with `MoveTo`.
fn move_to_my_editor_location(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let Some(home) = st.load_ref(id) else {
        return Ok(Value::None);
    };
    let cell = st.world.reference_cell(id);
    st.take_out(id, true);
    st.put(id, home.position, home.angle, cell, cell.unwrap_or(id));
    Ok(Value::None)
}

/// CK wiki "GetDistance - ObjectReference": "a very large number" for two
/// references that are not in one interior or one worldspace.
/// TODO(unverified): which number; the largest float is given.
fn get_distance(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let other = form_arg(c, 0).ok_or("GetDistance needs a reference")?;
    let at = st.reference(id).map(|r| r.position);
    let to = st.reference(other).map(|r| r.position);
    let (Some(a), Some(b)) = (at, to) else {
        return Err(format!("{other:?} is not a reference"));
    };
    // One with no cell known is measured by its coordinates alone.
    if let (Some(a), Some(b)) = (space_of(st, id), space_of(st, other))
        && a != b
    {
        return Ok(Value::Float(f32::MAX));
    }
    let square: f32 = (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum();
    Ok(Value::Float(square.sqrt()))
}

/// The interior cell a reference is in, or its worldspace.
fn space_of(st: &mut State, id: GlobalFormId) -> Option<GlobalFormId> {
    let cell = st.parent_cell(id)?;
    match st.world.cell_space(cell)? {
        CellSpace::Exterior { world, .. } => Some(world),
        CellSpace::Interior => Some(cell),
    }
}

fn get_world_space(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let space = st
        .parent_cell(id)
        .and_then(|cell| st.world.cell_space(cell));
    Ok(match space {
        Some(CellSpace::Exterior { world, .. }) => st.form_value(world),
        _ => Value::None,
    })
}

fn is_interior(st: &mut State, c: &NativeCall<'_>) -> Res {
    let cell = this_form(c)?;
    let space = st.world.cell_space(cell);
    Ok(Value::Bool(matches!(space, Some(CellSpace::Interior))))
}

/// `FormList.Find`: the form's place in the list, -1 when it is not in it.
fn form_list_find(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_form(c)?;
    let index = form_arg(c, 0)
        .and_then(|f| st.form_list(list)?.iter().position(|&e| e == f))
        .and_then(|i| i32::try_from(i).ok());
    Ok(Value::Int(index.unwrap_or(-1)))
}

pub(crate) const NATIVES: &[(&str, &str)] = &[
    ("Game", "RequestSave"),
    ("Game", "RequestAutoSave"),
    ("Game", "UsingGamepad"),
    ("Message", "ShowAsHelpMessage"),
    ("Message", "ResetHelpMessage"),
    ("ObjectReference", "MoveToMyEditorLocation"),
    ("ObjectReference", "GetDistance"),
    ("ObjectReference", "GetWorldSpace"),
    ("Cell", "IsInterior"),
    ("FormList", "Find"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Game", "RequestSave") => request_save,
        ("Game", "RequestAutoSave") => request_auto_save,
        ("Game", "UsingGamepad") => using_gamepad,
        ("Message", "ShowAsHelpMessage") => show_as_help_message,
        ("Message", "ResetHelpMessage") => reset_help_message,
        ("ObjectReference", "MoveToMyEditorLocation") => move_to_my_editor_location,
        ("ObjectReference", "GetDistance") => get_distance,
        ("ObjectReference", "GetWorldSpace") => get_world_space,
        ("Cell", "IsInterior") => is_interior,
        ("FormList", "Find") => form_list_find,
        _ => return None,
    })
}
