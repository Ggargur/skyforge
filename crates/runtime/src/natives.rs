//! The core natives, bound over the shared [`State`].

use std::sync::{Arc, Mutex, MutexGuard};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, NativeResult, Value, Vm};

use crate::activation::Teleport;
use crate::handle::{Target, handle_target};
use crate::state::{Command, Message, State};

pub(crate) type Shared = Arc<Mutex<State>>;

pub(crate) fn lock(s: &Shared) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) type Native = fn(&mut State, &NativeCall<'_>) -> Result<Value, String>;

fn bind(vm: &mut Vm, shared: &Shared, class: &str, name: &str, f: Native) {
    let s = shared.clone();
    vm.register_native(class, name, move |c| {
        let mut st = lock(&s);
        match f(&mut st, c) {
            // A reference it made has its scripts before the script goes on.
            Ok(v) if !st.made.is_empty() => NativeResult::ReturnToHost(v),
            Ok(v) => NativeResult::Return(v),
            Err(e) => NativeResult::Error(e),
        }
    });
}

// ------------------------------------------------------------ arguments

pub(crate) fn int(c: &NativeCall<'_>, i: usize, default: i32) -> i32 {
    c.args.get(i).map_or(default, Value::to_int)
}

pub(crate) fn float(c: &NativeCall<'_>, i: usize, default: f32) -> f32 {
    c.args.get(i).map_or(default, Value::to_float)
}

pub(crate) fn boolean(c: &NativeCall<'_>, i: usize, default: bool) -> bool {
    c.args.get(i).map_or(default, Value::truthy)
}

pub(crate) fn string(c: &NativeCall<'_>, i: usize) -> String {
    c.args.get(i).map(Value::to_pstring).unwrap_or_default()
}

pub(crate) fn form_arg(c: &NativeCall<'_>, i: usize) -> Option<GlobalFormId> {
    match c.args.get(i) {
        Some(Value::Object(o)) => match handle_target(o.handle) {
            Target::Form(id) => Some(id),
            Target::Alias(_) | Target::Effect(_) => None,
        },
        _ => None,
    }
}

pub(crate) fn this_form(c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    match c.this.as_ref().map(|o| handle_target(o.handle)) {
        Some(Target::Form(id)) => Ok(id),
        _ => Err(format!("{}.{} needs a form", c.class, c.name)),
    }
}

pub(crate) fn this_ref(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    match st.reference(id) {
        Some(_) => Ok(id),
        None => Err(format!("{id:?} is not a reference")),
    }
}

pub(crate) fn this_quest(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    match st.quest_def(id) {
        Some(_) => Ok(id),
        None => Err(format!("{id:?} is not a quest")),
    }
}

fn this_alias(st: &State, c: &NativeCall<'_>) -> Result<usize, String> {
    match c.this.as_ref().map(|o| handle_target(o.handle)) {
        Some(Target::Alias(i)) if i < st.aliases.len() => Ok(i),
        _ => Err(format!("{}.{} needs a quest alias", c.class, c.name)),
    }
}

// ----------------------------------------------------------------- Game

/// `Game.IncrementSkill(skill)`: the player's skill one level up, as a
/// skill book raises it ([`crate::progression`]).
fn increment_skill(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    raise_by(st, &string(c, 0), 1)
}

/// `Game.IncrementSkillBy(skill, count)`.
fn increment_skill_by(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    raise_by(st, &string(c, 0), int(c, 1, 1))
}

fn raise_by(st: &mut State, skill: &str, by: i32) -> Result<Value, String> {
    let player = st.player;
    if by > 0
        && let Some(now) = st.av_base(player, skill)
    {
        st.raise_skill_to(player, skill, now.floor() + by as f32);
    }
    Ok(Value::None)
}

/// `Game.AdvanceSkill(skill, xp)`: skill experience for the player, as
/// if from use (the CK wiki: "the amount of skill usage"), learned by
/// the skill's use mult.
fn advance_skill(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let player = st.player;
    st.advance_skill(player, &string(c, 0), float(c, 1, 0.0));
    Ok(Value::None)
}

/// `Game.ShowTrainingMenu(akTrainer)`: the game opens the training menu
/// on the actor ([`crate::training`]); scripts go on at once. An
/// argument that is not an actor reference opens nothing.
fn show_training_menu(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    if let Some(actor) = form_arg(c, 0).filter(|a| st.is_actor(*a)) {
        st.request_training(actor);
    }
    Ok(Value::None)
}

/// `Game.ShowRaceMenu`: the host opens character creation
/// ([`crate::character`]).
fn show_race_menu(st: &mut State, _: &NativeCall<'_>) -> Result<Value, String> {
    st.race_menu = true;
    Ok(Value::None)
}

/// `Actor.GetRace`.
fn get_race(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    Ok(st.actor_race(id).map_or(Value::None, |r| st.form_value(r)))
}

/// `Actor.GetActorBase`.
fn get_actor_base(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let base = if id == st.player {
        Some(st.player_base)
    } else {
        st.actor_base(id)
    };
    Ok(base.map_or(Value::None, |b| st.form_value(b)))
}

// ----------------------------------------------------------------- Form

fn get_form_id(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    Ok(Value::Int(st.legacy_id(id)))
}

// ------------------------------------------------------ ObjectReference

fn set_enabled(st: &mut State, c: &NativeCall<'_>, enable: bool) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let flipped = match st.reference(id) {
        Some(r) if r.enable_parent.is_none() => {
            let flipped = r.disabled == enable;
            r.disabled = !enable;
            flipped
        }
        _ => false,
    };
    if flipped {
        st.note_enable_flip(id);
        if !enable {
            st.scene_idles.forget(id);
        }
    }
    Ok(Value::None)
}

/// How far above his feet the player's eye is. His position, as the host
/// gives it ([`crate::Runtime::set_player_placement`]), is his feet.
pub const PLAYER_EYE_HEIGHT: f32 = 120.0;

fn enable(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    set_enabled(st, c, true)
}

/// Disabling what is in an inventory does not work (CK wiki "Using the
/// Vanilla Courier").
fn disable(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    if st.is_held(id) {
        return Ok(Value::None);
    }
    set_enabled(st, c, false)
}

/// `Delete` disables; a body deleted takes its ash pile with it, and a
/// reference in an inventory leaves it.
/// TODO(unverified): the CK wiki "Delete - ObjectReference" only has it
/// wait while an alias holds the reference, and says nothing of one in an
/// inventory.
fn delete(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    st.forget_body(id);
    if st.take_out(id, false).is_none() {
        set_enabled(st, c, false)?;
    }
    st.want_deleted(id);
    Ok(Value::None)
}

fn is_disabled(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    Ok(Value::Bool(st.is_disabled(id)))
}

/// The CK wiki: whether the object has its 3D loaded.
fn is_3d_loaded(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    Ok(Value::Bool(st.has_3d(id)))
}

fn coord(st: &mut State, c: &NativeCall<'_>, angle: bool, axis: usize) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let r = st.reference(id).ok_or("not a reference")?;
    Ok(Value::Float(if angle {
        r.angle[axis].to_degrees()
    } else {
        r.position[axis]
    }))
}

macro_rules! coord_fns {
    ($($name:ident = $angle:literal, $axis:literal;)*) => {
        $(fn $name(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
            coord(st, c, $angle, $axis)
        })*
    };
}

coord_fns! {
    get_position_x = false, 0;
    get_position_y = false, 1;
    get_position_z = false, 2;
    get_angle_x = true, 0;
    get_angle_y = true, 1;
    get_angle_z = true, 2;
}

fn set_position(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    st.end_translation(id);
    let p = [float(c, 0, 0.0), float(c, 1, 0.0), float(c, 2, 0.0)];
    let before = st.location_before(id);
    let attached = st.attached_before(id);
    let changed = st.reference(id).is_some_and(|r| {
        let changed = r.position != p;
        r.position = p;
        changed
    });
    if changed {
        st.note_changed(id);
    }
    st.location_after(id, before);
    st.attached_after(id, attached);
    Ok(Value::None)
}

fn set_angle(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    st.end_translation(id);
    let a = [0, 1, 2].map(|i| float(c, i, 0.0).to_radians());
    let changed = st.reference(id).is_some_and(|r| {
        let changed = r.angle != a;
        r.angle = a;
        changed
    });
    if changed {
        st.note_changed(id);
    }
    Ok(Value::None)
}

fn move_to(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    st.end_translation(id);
    let t = form_arg(c, 0).ok_or("MoveTo needs a target reference")?;
    let ta = match st.reference(t) {
        Some(r) => r.angle,
        None => return Err(format!("{t:?} is not a reference")),
    };
    let tp = st.reference(t).map(|r| r.position).unwrap_or_default();
    // Into the target's cell (another interior or worldspace too).
    let cell = st.parent_cell(t);
    let off = [float(c, 1, 0.0), float(c, 2, 0.0), float(c, 3, 0.0)];
    let match_rotation = boolean(c, 4, true);
    // The cell, not the target: its record may place it elsewhere, or it
    // was made at run time.
    let position = [tp[0] + off[0], tp[1] + off[1], tp[2] + off[2]];
    // One in an inventory leaves it first.
    st.take_out(id, true);
    let angle = if match_rotation {
        ta
    } else {
        st.reference(id).map_or(ta, |r| r.angle)
    };
    st.put(id, position, angle, cell, cell.unwrap_or(t));
    Ok(Value::None)
}

impl State {
    /// Puts reference `id` at a place (`cell` None keeps its cell). The
    /// player's move is the host's to carry out: it loads `destination`.
    pub(crate) fn put(
        &mut self,
        id: GlobalFormId,
        position: [f32; 3],
        angle: [f32; 3],
        cell: Option<GlobalFormId>,
        destination: GlobalFormId,
    ) {
        let player = id == self.player;
        let before = self.location_before(id);
        let attached = self.attached_before(id);
        let mut trip = None;
        let changed = self.reference(id).is_some_and(|r| {
            let old = (r.position, r.angle, r.cell);
            r.position = position;
            r.angle = angle;
            if cell.is_some() {
                r.cell = cell;
            }
            trip = player.then_some(Teleport {
                door: GlobalFormId::NULL,
                destination,
                position,
                rotation: angle,
            });
            old != (r.position, r.angle, r.cell)
        });
        if let Some(trip) = trip {
            self.commands.push_back(Command::PlayerMoved(trip));
        }
        if changed {
            self.note_changed(id);
        }
        self.location_after(id, before);
        self.attached_after(id, attached);
    }
}

fn block_activation(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    if let Some(r) = st.reference(id) {
        r.activation_blocked = on;
    }
    Ok(Value::None)
}

fn is_activation_blocked(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    Ok(Value::Bool(
        st.reference(id).is_some_and(|r| r.activation_blocked),
    ))
}

fn get_base_object(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let base = st.reference(id).and_then(|r| r.base);
    Ok(base.map_or(Value::None, |b| st.form_value(b)))
}

// ---------------------------------------------------------------- Quest

fn get_stage(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Int(st.quest_state(id).stage))
}

fn set_stage(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.set_stage(id, int(c, 0, 0))))
}

fn is_stage_done(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    let stage = int(c, 0, 0);
    let done = u16::try_from(stage).is_ok_and(|s| st.quest_state(id).stages_done.contains(&s));
    Ok(Value::Bool(done))
}

fn objective(
    st: &mut State,
    c: &NativeCall<'_>,
    force: bool,
    f: impl FnOnce(&mut crate::quest::ObjectiveState, bool),
) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    let index = u16::try_from(int(c, 0, 0)).map_err(|_| "objective index out of range")?;
    let on = boolean(c, 1, true);
    st.change_objective(id, index, force && on, |o| f(o, on));
    Ok(Value::None)
}

fn set_objective_displayed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    // `abForce`: announced again though it was displayed before (CK wiki
    // "SetObjectiveDisplayed - Quest").
    let force = boolean(c, 2, false);
    objective(st, c, force, |o, on| o.displayed = on)
}

fn set_objective_completed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    objective(st, c, false, |o, on| o.completed = on)
}

fn set_objective_failed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    objective(st, c, false, |o, on| o.failed = on)
}

fn objective_flag(
    st: &mut State,
    c: &NativeCall<'_>,
    f: fn(&crate::quest::ObjectiveState) -> bool,
) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    let index = u16::try_from(int(c, 0, 0)).ok();
    let o = index.and_then(|i| st.quest_state(id).objectives.get(&i).copied());
    Ok(Value::Bool(o.is_some_and(|o| f(&o))))
}

fn is_objective_displayed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    objective_flag(st, c, |o| o.displayed)
}

fn is_objective_completed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    objective_flag(st, c, |o| o.completed)
}

fn is_objective_failed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    objective_flag(st, c, |o| o.failed)
}

fn is_running(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(
        st.quest_state(id).running && !st.stopping.contains(&id),
    ))
}

fn is_stopping(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.stopping.contains(&id)))
}

fn is_completed(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.quest_state(id).completed))
}

fn complete_quest(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    st.complete_quest(id);
    Ok(Value::None)
}

fn start(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.start_quest(id, true)))
}

fn stop(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    st.stop_quest(id);
    Ok(Value::None)
}

fn not_in_transition(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    this_quest(st, c)?;
    Ok(Value::Bool(false))
}

fn get_alias(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_quest(st, c)?;
    let alias = u32::try_from(int(c, 0, 0)).ok();
    Ok(match alias.and_then(|a| st.alias_slot(id, a)) {
        Some(i) => st.alias_value(i),
        None => Value::None,
    })
}

// ---------------------------------------------------------------- Alias

fn get_owning_quest(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    let q = st.aliases[i].quest;
    Ok(st.form_value(q))
}

fn alias_name(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    Ok(Value::from(st.aliases[i].name.as_str()))
}

fn alias_id(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    Ok(Value::Int(st.aliases[i].id as i32))
}

fn alias_get(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    Ok(match st.aliases[i].filled {
        Some(r) => st.form_value(r),
        None => Value::None,
    })
}

fn alias_force(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    let r = form_arg(c, 0).filter(|&r| st.exists(r));
    st.fill_slot(i, r);
    st.give_alias_items(i);
    Ok(Value::None)
}

fn alias_clear(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let i = this_alias(st, c)?;
    st.fill_slot(i, None);
    Ok(Value::None)
}

// ------------------------------------------------------- GlobalVariable

fn global_get(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    st.global(id)
        .map(Value::Float)
        .ok_or_else(|| format!("{id:?} is not a global variable"))
}

fn global_set(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let value = float(c, 0, 0.0);
    if st.set_global(id, value) {
        // The host's clock writes `GameHour` each frame: a script's hour
        // has to reach the clock.
        if id == GlobalFormId::new(st.player.plugin_index(), crate::conditions::GAME_HOUR)
            && value.is_finite()
        {
            st.hour_set = Some(sky_world::sky::wrap_hour(value));
        }
        Ok(Value::None)
    } else {
        Err(format!("{id:?} is not a global variable"))
    }
}

// ------------------------------------------------------------- stats

/// `Game.QueryStat`: a misc stat (see [`crate::stats`]).
fn query_stat(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    Ok(Value::Int(st.query_stat(&string(c, 0))))
}

/// `Game.IncrementStat` (`aiModAmount` defaults to 1).
fn increment_stat(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.increment_stat(&string(c, 0), int(c, 1, 1));
    Ok(Value::None)
}

// ------------------------------------------------- Form: keywords, updates

fn has_keyword(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let Some(k) = form_arg(c, 0) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(st.has_keyword(id, k)))
}

/// The calling object and script: update registrations belong to the
/// script that made them.
pub(crate) fn this_script(c: &NativeCall<'_>) -> Result<(sky_papyrus::Handle, String), String> {
    c.this
        .as_ref()
        .map(|o| (o.handle, o.class.to_string()))
        .ok_or_else(|| format!("{}.{} needs an object", c.class, c.name))
}

fn update_every(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, script) = this_script(c)?;
    st.register_update(h, &script, false, f64::from(float(c, 0, 0.0)), true);
    Ok(Value::None)
}

fn update_once(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, script) = this_script(c)?;
    st.register_update(h, &script, false, f64::from(float(c, 0, 0.0)), false);
    Ok(Value::None)
}

fn update_stop(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, _) = this_script(c)?;
    st.unregister_update(h, false);
    Ok(Value::None)
}

fn game_update_every(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, script) = this_script(c)?;
    st.register_update(h, &script, true, f64::from(float(c, 0, 0.0)), true);
    Ok(Value::None)
}

fn game_update_once(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, script) = this_script(c)?;
    st.register_update(h, &script, true, f64::from(float(c, 0, 0.0)), false);
    Ok(Value::None)
}

fn game_update_stop(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (h, _) = this_script(c)?;
    st.unregister_update(h, true);
    Ok(Value::None)
}

// ----------------------------------------------------- Game, Debug, Utility

fn get_form(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let raw = int(c, 0, 0) as u32;
    Ok(match st.form_by_legacy_id(raw) {
        Some(id) => st.form_value(id),
        None => Value::None,
    })
}

fn get_player(st: &mut State, _: &NativeCall<'_>) -> Result<Value, String> {
    let player = st.player;
    Ok(st.form_value(player))
}

fn get_form_from_file(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let local = int(c, 0, 0) as u32;
    let file = string(c, 1);
    let order = st.world.load_order();
    let Some(idx) = order.index_of(&file) else {
        return Ok(Value::None);
    };
    let mask = if order.get(idx).is_some_and(|p| p.is_light) {
        0xFFF
    } else {
        0xFF_FFFF
    };
    let id = GlobalFormId::new(idx as u32, local & mask);
    Ok(if st.exists(id) {
        st.form_value(id)
    } else {
        Value::None
    })
}

fn trace(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.push_message(Message::Trace {
        text: string(c, 0),
        severity: int(c, 1, 0),
    });
    Ok(Value::None)
}

fn notification(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.push_message(Message::Notification(string(c, 0)));
    Ok(Value::None)
}

fn message_box(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.push_message(Message::MessageBox(string(c, 0)));
    Ok(Value::None)
}

fn open_user_log(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    Ok(Value::Bool(st.open_user_log(&string(c, 0))))
}

fn close_user_log(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.user_logs.remove(&string(c, 0).to_ascii_lowercase());
    Ok(Value::None)
}

fn trace_user(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let log = string(c, 0);
    if !st.user_logs.contains(&log.to_ascii_lowercase()) {
        return Ok(Value::Bool(false));
    }
    st.push_message(Message::UserTrace {
        log,
        text: string(c, 1),
        severity: int(c, 2, 0),
    });
    Ok(Value::Bool(true))
}

fn random_int(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (a, b) = (int(c, 0, 0), int(c, 1, 100));
    let (lo, hi) = (i64::from(a.min(b)), i64::from(a.max(b)));
    let span = (hi - lo + 1) as u64;
    Ok(Value::Int((lo + (st.next_random() % span) as i64) as i32))
}

fn random_float(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let (a, b) = (float(c, 0, 0.0), float(c, 1, 1.0));
    let unit = (st.next_random() >> 40) as f32 / (1u64 << 24) as f32;
    Ok(Value::Float(a + (b - a) * unit))
}

/// Every native this crate implements, as `(class, function)`.
pub const IMPLEMENTED: &[(&str, &str)] = &[
    ("ObjectReference", "GetCurrentLocation"),
    ("ObjectReference", "GetLinkedRef"),
    ("ObjectReference", "GetParentCell"),
    ("Topic", "Add"),
    ("Scene", "Start"),
    ("ObjectReference", "AddDependentAnimatedObjectReference"),
    ("ObjectReference", "RemoveDependentAnimatedObjectReference"),
    ("Scene", "ForceStart"),
    ("Scene", "Stop"),
    ("Scene", "IsPlaying"),
    ("Scene", "GetOwningQuest"),
    ("Package", "GetOwningQuest"),
    ("Scene", "IsActionComplete"),
    ("TopicInfo", "GetOwningQuest"),
    ("ObjectReference", "Say"),
    ("Actor", "IsInDialogueWithPlayer"),
    ("Actor", "GetCurrentPackage"),
    ("Actor", "EvaluatePackage"),
    ("Location", "IsChild"),
    ("Form", "GetFormID"),
    ("Form", "HasKeyword"),
    ("Form", "RegisterForUpdate"),
    ("Form", "RegisterForSingleUpdate"),
    ("Form", "UnregisterForUpdate"),
    ("Form", "RegisterForUpdateGameTime"),
    ("Form", "RegisterForSingleUpdateGameTime"),
    ("Form", "UnregisterForUpdateGameTime"),
    ("Alias", "RegisterForUpdate"),
    ("Alias", "RegisterForSingleUpdate"),
    ("Alias", "UnregisterForUpdate"),
    ("Alias", "RegisterForUpdateGameTime"),
    ("Alias", "RegisterForSingleUpdateGameTime"),
    ("Alias", "UnregisterForUpdateGameTime"),
    ("ActiveMagicEffect", "RegisterForUpdate"),
    ("ActiveMagicEffect", "RegisterForSingleUpdate"),
    ("ActiveMagicEffect", "UnregisterForUpdate"),
    ("ActiveMagicEffect", "RegisterForUpdateGameTime"),
    ("ActiveMagicEffect", "RegisterForSingleUpdateGameTime"),
    ("ActiveMagicEffect", "UnregisterForUpdateGameTime"),
    ("ActiveMagicEffect", "Dispel"),
    ("ActiveMagicEffect", "GetBaseObject"),
    ("ActiveMagicEffect", "GetTargetActor"),
    ("ActiveMagicEffect", "GetCasterActor"),
    ("Spell", "Cast"),
    ("Spell", "RemoteCast"),
    ("Spell", "IsHostile"),
    ("Scroll", "Cast"),
    ("Actor", "RemoveSpell"),
    ("Actor", "DispelSpell"),
    ("Actor", "DispelAllSpells"),
    ("Actor", "HasMagicEffect"),
    ("Actor", "HasMagicEffectWithKeyword"),
    ("Actor", "DoCombatSpellApply"),
    ("Actor", "EquipSpell"),
    ("Actor", "UnequipSpell"),
    ("Actor", "GetEquippedSpell"),
    ("Game", "TeachWord"),
    ("Game", "UnlockWord"),
    ("Game", "IsWordUnlocked"),
    ("Actor", "AddShout"),
    ("Actor", "RemoveShout"),
    ("Actor", "EquipShout"),
    ("Actor", "UnequipShout"),
    ("Actor", "GetEquippedShout"),
    ("Actor", "GetVoiceRecoveryTime"),
    ("Actor", "SetVoiceRecoveryTime"),
    ("ObjectReference", "PushActorAway"),
    ("ObjectReference", "KnockAreaEffect"),
    ("Actor", "SetForcedLandingMarker"),
    ("Actor", "GetForcedLandingMarker"),
    ("ObjectReference", "TetherToHorse"),
    ("Actor", "SetVehicle"),
    ("ObjectReference", "SetMotionType"),
    ("ObjectReference", "TranslateTo"),
    ("ObjectReference", "SplineTranslateTo"),
    ("ObjectReference", "SplineTranslateToRefNode"),
    ("ObjectReference", "StopTranslation"),
    ("ObjectReference", "HasNode"),
    ("ObjectReference", "MoveToNode"),
    ("Game", "FindClosestActor"),
    ("ObjectReference", "SetScale"),
    ("Game", "FindRandomReferenceOfAnyTypeInList"),
    ("ObjectReference", "Enable"),
    ("ObjectReference", "EnableNoWait"),
    ("ObjectReference", "Disable"),
    ("ObjectReference", "DisableNoWait"),
    ("ObjectReference", "Delete"),
    ("ObjectReference", "IsDisabled"),
    ("ObjectReference", "Is3DLoaded"),
    ("ObjectReference", "AddToMap"),
    ("ObjectReference", "EnableFastTravel"),
    ("ObjectReference", "IsMapMarkerVisible"),
    ("ObjectReference", "CanFastTravelToMarker"),
    ("ObjectReference", "GetPositionX"),
    ("ObjectReference", "GetPositionY"),
    ("ObjectReference", "GetPositionZ"),
    ("ObjectReference", "GetAngleX"),
    ("ObjectReference", "GetAngleY"),
    ("ObjectReference", "GetAngleZ"),
    ("ObjectReference", "SetPosition"),
    ("ObjectReference", "SetAngle"),
    ("ObjectReference", "MoveTo"),
    ("ObjectReference", "GetBaseObject"),
    ("ObjectReference", "BlockActivation"),
    ("ObjectReference", "IsActivationBlocked"),
    ("ObjectReference", "GetTriggerObjectCount"),
    ("Quest", "GetCurrentStageID"),
    ("Quest", "SetCurrentStageID"),
    ("Quest", "IsStageDone"),
    ("Quest", "SetObjectiveDisplayed"),
    ("Quest", "SetObjectiveCompleted"),
    ("Quest", "SetObjectiveFailed"),
    ("Quest", "IsObjectiveDisplayed"),
    ("Quest", "IsObjectiveCompleted"),
    ("Quest", "IsObjectiveFailed"),
    ("Quest", "IsRunning"),
    ("Quest", "IsCompleted"),
    ("Quest", "CompleteQuest"),
    ("Quest", "Start"),
    ("Quest", "Stop"),
    ("Quest", "IsStarting"),
    ("Quest", "IsStopping"),
    ("Quest", "GetAlias"),
    ("Alias", "GetOwningQuest"),
    ("Alias", "GetName"),
    ("Alias", "GetID"),
    ("ReferenceAlias", "GetReference"),
    ("ReferenceAlias", "ForceRefTo"),
    ("ReferenceAlias", "Clear"),
    ("LocationAlias", "GetLocation"),
    ("LocationAlias", "ForceLocationTo"),
    ("LocationAlias", "Clear"),
    ("GlobalVariable", "GetValue"),
    ("GlobalVariable", "SetValue"),
    ("Game", "GetPlayer"),
    ("Game", "FastTravel"),
    ("Game", "EnableFastTravel"),
    ("Game", "IsFastTravelEnabled"),
    ("Game", "IsFastTravelControlsEnabled"),
    ("Game", "GetFormFromFile"),
    ("Game", "GetForm"),
    ("Game", "IncrementSkill"),
    ("Game", "IncrementSkillBy"),
    ("Game", "AdvanceSkill"),
    ("Game", "ShowTrainingMenu"),
    ("Game", "ShowRaceMenu"),
    ("Actor", "GetRace"),
    ("Actor", "GetActorBase"),
    ("ActorBase", "GetRace"),
    ("ActorBase", "GetSex"),
    ("Game", "QueryStat"),
    ("Game", "IncrementStat"),
    ("Debug", "Trace"),
    ("Debug", "TraceStack"),
    ("Debug", "Notification"),
    ("Debug", "MessageBox"),
    ("Debug", "OpenUserLog"),
    ("Debug", "CloseUserLog"),
    ("Debug", "TraceUser"),
    ("Utility", "RandomInt"),
    ("Utility", "RandomFloat"),
    ("Quest", "Reset"),
    ("Quest", "IsActive"),
    ("Quest", "SetActive"),
    ("Quest", "IsStopped"),
    ("Quest", "CompleteAllObjectives"),
    ("Quest", "FailAllObjectives"),
    ("Quest", "UpdateCurrentInstanceGlobal"),
    ("Keyword", "SendStoryEvent"),
    ("Keyword", "SendStoryEventAndWait"),
    ("Form", "RegisterForSleep"),
    ("Form", "UnregisterForSleep"),
    ("ActiveMagicEffect", "RegisterForSleep"),
    ("ActiveMagicEffect", "UnregisterForSleep"),
    ("Form", "RegisterForTrackedStatsEvent"),
    ("Alias", "RegisterForSleep"),
    ("Alias", "UnregisterForSleep"),
    ("Alias", "RegisterForTrackedStatsEvent"),
    ("ObjectReference", "AddInventoryEventFilter"),
    ("ObjectReference", "AddItem"),
    ("ObjectReference", "RemoveItem"),
    ("ObjectReference", "GetItemCount"),
    ("ObjectReference", "RemoveAllItems"),
    ("ObjectReference", "DropObject"),
    ("ObjectReference", "PlaceAtMe"),
    ("Actor", "GetGoldAmount"),
    ("Actor", "EquipItem"),
    ("Actor", "UnequipItem"),
    ("Actor", "IsEquipped"),
    ("Actor", "GetEquippedWeapon"),
    ("Actor", "GetEquippedItemType"),
    ("Actor", "GetEquippedArmorInSlot"),
    ("Actor", "GetEquippedShield"),
    ("Actor", "GetWarmthRating"),
    ("Actor", "IsOverEncumbered"),
    ("Actor", "ShowBarterMenu"),
    ("Actor", "GetBribeAmount"),
    ("Actor", "WillIntimidateSucceed"),
    ("Actor", "SetBribed"),
    ("Actor", "SetIntimidated"),
    ("Actor", "IsBribed"),
    ("Actor", "IsIntimidated"),
    ("ReferenceAlias", "AddInventoryEventFilter"),
    ("ObjectReference", "SetNoFavorAllowed"),
    ("ObjectReference", "IgnoreFriendlyHits"),
    ("ObjectReference", "GetEditorLocation"),
    ("ObjectReference", "Activate"),
    ("ObjectReference", "Lock"),
    ("ObjectReference", "SetLockLevel"),
    ("ObjectReference", "IsLocked"),
    ("ObjectReference", "GetLockLevel"),
    ("ObjectReference", "GetOpenState"),
    ("ObjectReference", "SetOpen"),
    ("ObjectReference", "SetActorOwner"),
    ("ObjectReference", "SetFactionOwner"),
    ("ObjectReference", "GetActorOwner"),
    ("ObjectReference", "GetFactionOwner"),
    ("ObjectReference", "SetDestroyed"),
    ("ObjectReference", "ClearDestruction"),
    ("Faction", "SetAlly"),
    ("Faction", "SetEnemy"),
    ("Faction", "GetReaction"),
    ("Actor", "IsInFaction"),
    ("Actor", "GetFactionRank"),
    ("Actor", "SetFactionRank"),
    ("Actor", "AddToFaction"),
    ("Actor", "RemoveFromFaction"),
    ("Actor", "IsInCombat"),
    ("Actor", "IsCommandedActor"),
    ("Actor", "DamageActorValue"),
    ("Actor", "SetCrimeFaction"),
    ("Actor", "IsDead"),
    ("Actor", "TrapSoul"),
    ("Actor", "Kill"),
    ("Actor", "KillSilent"),
    ("Actor", "Resurrect"),
    ("ActorBase", "IsUnique"),
    ("ActorBase", "GetDeadCount"),
    ("ActorBase", "SetEssential"),
    ("ActorBase", "SetProtected"),
    ("ActorBase", "IsEssential"),
    ("ActorBase", "IsProtected"),
    ("Actor", "IsEssential"),
    ("Actor", "IsGhost"),
    ("Actor", "SetGhost"),
    ("Actor", "SetNotShowOnStealthMeter"),
    ("Actor", "GetLeveledActorBase"),
    ("Actor", "SetAllowFlying"),
    ("Actor", "SetAllowFlyingEx"),
    ("Actor", "IsAllowedToFly"),
    ("Actor", "CanFlyHere"),
    ("Actor", "AllowPCDialogue"),
    ("Location", "SetCleared"),
    ("Location", "IsCleared"),
    ("ActorBase", "SetInvulnerable"),
    ("ActorBase", "IsInvulnerable"),
    ("Actor", "GetLevel"),
    ("Actor", "AddPerk"),
    ("Actor", "AddSpell"),
    ("Actor", "HasSpell"),
    ("Actor", "GetRelationshipRank"),
    ("Actor", "GetActorValuePercentage"),
    ("Actor", "GetActorValueMax"),
    ("Actor", "GetActorValue"),
    ("Actor", "GetBaseActorValue"),
    ("Actor", "SetActorValue"),
    ("Actor", "ModActorValue"),
    ("Actor", "ForceActorValue"),
    ("Actor", "RestoreActorValue"),
    ("Actor", "IsBleedingOut"),
    ("Actor", "SetNoBleedoutRecovery"),
    ("Actor", "GetNoBleedoutRecovery"),
    ("Actor", "GetCombatState"),
    ("Actor", "GetCombatTarget"),
    ("Actor", "StartCombat"),
    ("Actor", "StopCombat"),
    ("Location", "SetKeywordData"),
    ("Location", "GetKeywordData"),
    ("FormList", "AddForm"),
    ("FormList", "GetSize"),
    ("FormList", "GetAt"),
    ("FormList", "HasForm"),
    ("LeveledItem", "AddForm"),
    ("LeveledActor", "AddForm"),
    ("LeveledSpell", "AddForm"),
    ("LeveledItem", "Revert"),
    ("LeveledActor", "Revert"),
    ("LeveledSpell", "Revert"),
    ("Sound", "Play"),
    ("Sound", "PlayAndWait"),
    ("Message", "Show"),
    ("Form", "RegisterForAnimationEvent"),
    ("Form", "UnregisterForAnimationEvent"),
    ("Actor", "HasLOS"),
    ("Form", "RegisterForLOS"),
    ("Form", "RegisterForSingleLOSGain"),
    ("Form", "RegisterForSingleLOSLost"),
    ("Form", "UnregisterForLOS"),
    ("Alias", "RegisterForLOS"),
    ("Alias", "RegisterForSingleLOSGain"),
    ("Alias", "RegisterForSingleLOSLost"),
    ("Alias", "UnregisterForLOS"),
    ("ActiveMagicEffect", "RegisterForLOS"),
    ("ActiveMagicEffect", "RegisterForSingleLOSGain"),
    ("ActiveMagicEffect", "RegisterForSingleLOSLost"),
    ("ActiveMagicEffect", "UnregisterForLOS"),
    ("Alias", "RegisterForAnimationEvent"),
    ("Alias", "UnregisterForAnimationEvent"),
    ("ActiveMagicEffect", "RegisterForAnimationEvent"),
    ("ActiveMagicEffect", "UnregisterForAnimationEvent"),
    ("Debug", "SendAnimationEvent"),
    ("ObjectReference", "PlayAnimation"),
    ("ObjectReference", "PlayAnimationAndWait"),
    ("ObjectReference", "WaitForAnimationEvent"),
    ("Actor", "PlayIdle"),
    ("Actor", "PlayIdleWithTarget"),
    ("Sound", "StopInstance"),
    ("Sound", "SetInstanceVolume"),
    ("MusicType", "Add"),
    ("MusicType", "Remove"),
    ("SoundCategory", "Mute"),
    ("SoundCategory", "UnMute"),
    ("SoundCategory", "Pause"),
    ("SoundCategory", "UnPause"),
    ("SoundCategory", "SetVolume"),
    ("SoundCategory", "SetFrequency"),
    ("Weather", "SetActive"),
    ("Weather", "ForceActive"),
    ("Weather", "ReleaseOverride"),
    ("Weather", "GetCurrentWeather"),
    ("Weather", "GetOutgoingWeather"),
    ("Weather", "GetCurrentWeatherTransition"),
    ("Weather", "GetSkyMode"),
    ("Weather", "FindWeather"),
    ("Weather", "GetClassification"),
    ("Actor", "HasPerk"),
    ("Actor", "RemovePerk"),
    ("Actor", "IsSneaking"),
    ("Actor", "IsDetectedBy"),
    ("Actor", "IsGuard"),
    ("Actor", "GetCrimeFaction"),
    ("Actor", "IsTrespassing"),
    ("Actor", "SendAssaultAlarm"),
    ("Actor", "SendTrespassAlarm"),
    ("Actor", "SetPlayerResistingArrest"),
    ("Actor", "OpenInventory"),
    ("Actor", "SetOutfit"),
    ("Actor", "GetDialogueTarget"),
    ("Actor", "ResetHealthAndLimbs"),
    ("Actor", "ClearExtraArrows"),
    ("Cell", "SetPublic"),
    ("Form", "GetGoldValue"),
    ("Location", "GetRefTypeAliveCount"),
    ("Actor", "SetRelationshipRank"),
    ("Actor", "SetPlayerTeammate"),
    ("Actor", "IsPlayerTeammate"),
    ("Actor", "SetDoingFavor"),
    ("Actor", "IsDoingFavor"),
    ("Actor", "IsArrested"),
    ("Actor", "IsArrestingTarget"),
    ("Faction", "GetCrimeGold"),
    ("Faction", "GetCrimeGoldViolent"),
    ("Faction", "GetCrimeGoldNonViolent"),
    ("Faction", "ModCrimeGold"),
    ("Faction", "SetCrimeGold"),
    ("Faction", "SetCrimeGoldViolent"),
    ("Faction", "CanPayCrimeGold"),
    ("Faction", "PlayerPayCrimeGold"),
    ("Faction", "SendPlayerToJail"),
    ("Faction", "SendAssaultAlarm"),
    ("Faction", "GetInfamy"),
    ("Faction", "GetInfamyViolent"),
    ("Faction", "GetInfamyNonViolent"),
];

fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Topic", "Add") => crate::dialogue::topic_add,
        ("Scene", "Start") => crate::scenes::scene_start,
        ("Scene", "ForceStart") => crate::scenes::scene_force_start,
        ("Scene", "Stop") => crate::scenes::scene_stop,
        ("Scene", "IsPlaying") => crate::scenes::scene_is_playing,
        ("Scene", "GetOwningQuest") => crate::scenes::scene_owning_quest,
        ("Package", "GetOwningQuest") => crate::runtime::package_owning_quest,
        ("Scene", "IsActionComplete") => crate::scenes::scene_is_action_complete,
        ("TopicInfo", "GetOwningQuest") => crate::dialogue::info_owning_quest,
        ("Actor", "IsInDialogueWithPlayer") => crate::dialogue::is_in_dialogue_with_player,
        ("Form", "GetFormID") => get_form_id,
        ("Form", "HasKeyword") => has_keyword,
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForUpdate") => update_every,
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForSingleUpdate") => update_once,
        ("Form" | "Alias" | "ActiveMagicEffect", "UnregisterForUpdate") => update_stop,
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForUpdateGameTime") => game_update_every,
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForSingleUpdateGameTime") => {
            game_update_once
        }
        ("Form" | "Alias" | "ActiveMagicEffect", "UnregisterForUpdateGameTime") => game_update_stop,
        ("ObjectReference", "Enable" | "EnableNoWait") => enable,
        ("ObjectReference", "Disable" | "DisableNoWait") => disable,
        ("ObjectReference", "Delete") => delete,
        ("ObjectReference", "IsDisabled") => is_disabled,
        ("ObjectReference", "Is3DLoaded") => is_3d_loaded,
        ("ObjectReference", "GetPositionX") => get_position_x,
        ("ObjectReference", "GetPositionY") => get_position_y,
        ("ObjectReference", "GetPositionZ") => get_position_z,
        ("ObjectReference", "GetAngleX") => get_angle_x,
        ("ObjectReference", "GetAngleY") => get_angle_y,
        ("ObjectReference", "GetAngleZ") => get_angle_z,
        ("ObjectReference", "SetPosition") => set_position,
        ("ObjectReference", "SetAngle") => set_angle,
        ("ObjectReference", "MoveTo") => move_to,
        ("ObjectReference", "TetherToHorse") => crate::tether::tether_to_horse,
        ("ObjectReference", "AddDependentAnimatedObjectReference")
        | ("ObjectReference", "RemoveDependentAnimatedObjectReference") => {
            crate::scene_idles::function(class, name)?
        }
        ("Actor", "SetVehicle") => crate::vehicle::set_vehicle,
        ("ObjectReference", "SetMotionType") => crate::tether::set_motion_type,
        ("ObjectReference", "TranslateTo") => crate::translate::translate_to,
        ("ObjectReference", "SplineTranslateTo") => crate::translate::spline_translate_to,
        ("ObjectReference", "SplineTranslateToRefNode") => crate::translate::spline_to_node,
        ("ObjectReference", "StopTranslation") => crate::translate::stop_translation,
        ("ObjectReference", "HasNode") => crate::translate::has_node,
        ("ObjectReference", "MoveToNode") => crate::translate::move_to_node,
        ("Game", "FindClosestActor") => crate::translate::find_closest_actor,
        ("ObjectReference", "SetScale") => crate::critters::set_scale,
        ("Game", "FindRandomReferenceOfAnyTypeInList") => crate::critters::find_random_of_any,
        ("ObjectReference", "GetBaseObject") => get_base_object,
        ("ObjectReference", "BlockActivation") => block_activation,
        ("ObjectReference", "IsActivationBlocked") => is_activation_blocked,
        ("ObjectReference", "GetTriggerObjectCount") => crate::triggers::object_count,
        ("Quest", "GetCurrentStageID") => get_stage,
        ("Quest", "SetCurrentStageID") => set_stage,
        ("Quest", "IsStageDone") => is_stage_done,
        ("Quest", "SetObjectiveDisplayed") => set_objective_displayed,
        ("Quest", "SetObjectiveCompleted") => set_objective_completed,
        ("Quest", "SetObjectiveFailed") => set_objective_failed,
        ("Quest", "IsObjectiveDisplayed") => is_objective_displayed,
        ("Quest", "IsObjectiveCompleted") => is_objective_completed,
        ("Quest", "IsObjectiveFailed") => is_objective_failed,
        ("Quest", "IsRunning") => is_running,
        ("Quest", "IsCompleted") => is_completed,
        ("Quest", "CompleteQuest") => complete_quest,
        ("Quest", "Start") => start,
        ("Quest", "Stop") => stop,
        ("Quest", "IsStarting") => not_in_transition,
        ("Quest", "IsStopping") => is_stopping,
        ("Quest", "GetAlias") => get_alias,
        ("Alias", "GetOwningQuest") => get_owning_quest,
        ("Alias", "GetName") => alias_name,
        ("Alias", "GetID") => alias_id,
        ("ReferenceAlias", "GetReference") | ("LocationAlias", "GetLocation") => alias_get,
        ("ReferenceAlias", "ForceRefTo") | ("LocationAlias", "ForceLocationTo") => alias_force,
        ("ReferenceAlias" | "LocationAlias", "Clear") => alias_clear,
        ("GlobalVariable", "GetValue") => global_get,
        ("GlobalVariable", "SetValue") => global_set,
        ("Game", "GetPlayer") => get_player,
        ("Game", "GetFormFromFile") => get_form_from_file,
        ("Game", "GetForm") => get_form,
        ("Game", "IncrementSkill") => increment_skill,
        ("Game", "IncrementSkillBy") => increment_skill_by,
        ("Game", "AdvanceSkill") => advance_skill,
        ("Game", "ShowTrainingMenu") => show_training_menu,
        ("Game", "ShowRaceMenu") => show_race_menu,
        ("Actor", "GetRace") => get_race,
        ("Actor", "GetActorBase") => get_actor_base,
        ("Game", "QueryStat") => query_stat,
        ("Game", "IncrementStat") => increment_stat,
        ("Debug", "Trace" | "TraceStack") => trace,
        ("Debug", "Notification") => notification,
        ("Debug", "MessageBox") => message_box,
        ("Debug", "OpenUserLog") => open_user_log,
        ("Debug", "CloseUserLog") => close_user_log,
        ("Debug", "TraceUser") => trace_user,
        ("Utility", "RandomInt") => random_int,
        ("Utility", "RandomFloat") => random_float,
        _ => {
            return crate::anim_events::function(class, name)
                .or_else(|| crate::sight::function(class, name))
                .or_else(|| crate::natives_world::function(class, name))
                .or_else(|| crate::markers::native(class, name))
                .or_else(|| crate::player_controls::function(class, name))
                .or_else(|| crate::image_space::function(class, name))
                .or_else(|| crate::script_effects::function(class, name))
                .or_else(|| crate::actor_bodies::function(class, name))
                .or_else(|| crate::traps::function(class, name))
                .or_else(|| crate::destruction::lookup(class, name))
                .or_else(|| crate::natives_opening::function(class, name))
                .or_else(|| crate::reset_natives::function(class, name))
                .or_else(|| crate::race_switch::function(class, name))
                .or_else(|| crate::deferred_kill::function(class, name))
                .or_else(|| crate::natives_basics::function(class, name));
        }
    })
}

/// The natives that can start a quest, as latent ones: the runtime resets
/// the started quest's scripts only between two slices of the VM, so the
/// caller waits for that, or the reset would wipe what it writes next.
fn register_quest_starts(vm: &mut Vm, shared: &Shared) {
    let starting: [(&str, &str, Native); 4] = [
        ("Quest", "Start", start),
        ("Quest", "SetStage", set_stage),
        ("Quest", "SetCurrentStageID", set_stage),
        (
            "Keyword",
            "SendStoryEventAndWait",
            crate::natives_world::send_story_event_and_wait,
        ),
    ];
    for (class, name, f) in starting {
        let s = shared.clone();
        vm.register_native(class, name, move |c| {
            let mut st = lock(&s);
            let before = st.commands.len();
            match f(&mut st, c) {
                Ok(v) => {
                    // What this call queued, or for a quest's own natives a
                    // start of it that is still queued.
                    let quest = this_quest(&mut st, c).ok();
                    let pending = st.commands.iter().enumerate().any(|(i, cmd)| {
                        matches!(cmd, Command::QuestStarted { quest: q, reset: true }
                            if i >= before || Some(*q) == quest)
                    });
                    if pending {
                        st.start_waiting.push((c.stack, v));
                        NativeResult::Suspend
                    } else {
                        NativeResult::Return(v)
                    }
                }
                Err(e) => NativeResult::Error(e),
            }
        });
    }
}

pub(crate) fn register(vm: &mut Vm, shared: &Shared) {
    let others = crate::player_controls::NATIVES
        .iter()
        .chain(crate::natives_opening::NATIVES)
        .chain(crate::reset_natives::NATIVES)
        .chain(&crate::race_switch::NATIVES)
        .chain(&crate::deferred_kill::NATIVES)
        .chain(&crate::image_space::NATIVES)
        .chain(&crate::script_effects::NATIVES)
        .chain(&crate::actor_bodies::NATIVES)
        .chain(&crate::traps::NATIVES)
        .chain(&crate::destruction::NATIVES)
        .chain(&crate::natives_basics::NATIVES);
    for &(class, name) in IMPLEMENTED.iter().chain(others) {
        if let Some(f) = function(class, name) {
            bind(vm, shared, class, name, f);
        }
    }
    register_quest_starts(vm, shared);
    crate::sound::register_latent(vm, shared);
    crate::message::register_latent(vm, shared);
    crate::dialogue::register_latent(vm, shared);
    crate::anim_events::register_latent(vm, shared);
    crate::sight::register_latent(vm, shared);
}
