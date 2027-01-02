//! Natives over forms, references and actors that need only the state in
//! [`State`]: quest extras, factions, actors, form and leveled lists,
//! locations, locks, destruction, activation and stored registrations.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::SoundRequest;
use crate::forms::EventKind;
use crate::natives::{
    Native, boolean, float, form_arg, int, this_form, this_quest, this_ref, this_script,
};
use crate::state::{Command, Message, State};

type Res = Result<Value, String>;

/// The called form when it has Papyrus type `class`.
pub(crate) fn this_typed(
    st: &mut State,
    c: &NativeCall<'_>,
    class: &str,
) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.form_type(id) == class {
        Ok(id)
    } else {
        Err(format!("{id:?} is not a {class}"))
    }
}

fn this_actor(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.is_actor(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

/// A form argument that exists and has Papyrus type `class`.
pub(crate) fn typed_arg(
    st: &mut State,
    c: &NativeCall<'_>,
    i: usize,
    class: &str,
) -> Option<GlobalFormId> {
    form_arg(c, i).filter(|&f| st.form_type(f) == class)
}

// ---------------------------------------------------------------- Quest

fn quest_reset(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    st.reset_quest(id);
    Ok(Value::None)
}

fn quest_is_active(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.quest_state(id).active))
}

fn quest_set_active(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(st.set_quest_active(id, boolean(c, 0, true))))
}

fn quest_is_stopped(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    Ok(Value::Bool(!st.quest_state(id).running))
}

fn quest_complete_all(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    st.sweep_objectives(id, true);
    Ok(Value::None)
}

fn quest_fail_all(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_quest(st, c)?;
    st.sweep_objectives(id, false);
    Ok(Value::None)
}

fn quest_update_instance_global(st: &mut State, c: &NativeCall<'_>) -> Res {
    this_quest(st, c)?;
    let is_global = form_arg(c, 0).is_some_and(|g| st.global(g).is_some());
    Ok(Value::Bool(is_global))
}

// ------------------------------------------------- Keyword, registrations

fn send_story_event(st: &mut State, c: &NativeCall<'_>) -> Res {
    story_event(st, c).map(|_| Value::Bool(false))
}

/// `SendStoryEventAndWait`: the same, and true when a quest started.
pub(crate) fn send_story_event_and_wait(st: &mut State, c: &NativeCall<'_>) -> Res {
    story_event(st, c).map(|started| Value::Bool(!started.is_empty()))
}

fn story_event(st: &mut State, c: &NativeCall<'_>) -> Result<Vec<GlobalFormId>, String> {
    let keyword = this_form(c)?;
    let (location, ref1, ref2) = (form_arg(c, 0), form_arg(c, 1), form_arg(c, 2));
    // A negative value is received as 0 (the CK wiki's note).
    let (value1, value2) = (int(c, 3, 0), int(c, 4, 0));
    st.push_message(Message::StoryEvent {
        keyword,
        location,
        ref1,
        ref2,
        value1,
        value2,
    });
    let mut event = crate::story::StoryEvent::new(crate::story::EVENT_SCRIPT);
    event.keyword = Some(keyword);
    event.locations[0] = location;
    event.refs = [ref1, ref2];
    event.values = [value1.max(0), value2.max(0)];
    Ok(st.send_story_event(event))
}

fn register(st: &mut State, c: &NativeCall<'_>, kind: EventKind) -> Res {
    let (h, script) = this_script(c)?;
    st.register_event(h, &script, kind);
    Ok(Value::None)
}

fn register_sleep(st: &mut State, c: &NativeCall<'_>) -> Res {
    register(st, c, EventKind::Sleep)
}

fn unregister_sleep(st: &mut State, c: &NativeCall<'_>) -> Res {
    let (h, script) = this_script(c)?;
    st.forms
        .registrations
        .remove(&(h, script.to_ascii_lowercase(), EventKind::Sleep));
    Ok(Value::None)
}

fn register_tracked_stats(st: &mut State, c: &NativeCall<'_>) -> Res {
    register(st, c, EventKind::TrackedStats)
}

fn add_inventory_filter(st: &mut State, c: &NativeCall<'_>) -> Res {
    let (h, script) = this_script(c)?;
    if let Some(form) = form_arg(c, 0) {
        st.add_inventory_filter(h, &script, form);
    }
    Ok(Value::None)
}

// ------------------------------------------------------ ObjectReference

fn set_no_favor_allowed(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    if let Some(r) = st.reference(id) {
        r.no_favor_allowed = on;
    }
    Ok(Value::None)
}

fn ignore_friendly_hits(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    if let Some(r) = st.reference(id) {
        r.ignores_friendly_hits = on;
    }
    Ok(Value::None)
}

fn get_editor_location(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let loc = st.reference(id).and_then(|r| r.editor_location);
    Ok(loc.map_or(Value::None, |l| st.form_value(l)))
}

/// `GetCurrentLocation` ([`State::current_location`]).
fn get_current_location(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let loc = st.current_location(id);
    Ok(loc.map_or(Value::None, |l| st.form_value(l)))
}

/// `GetLinkedRef(keyword = None)` from `XLKR`.
fn get_linked_ref(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let r = st.linked_ref(id, form_arg(c, 0));
    Ok(r.map_or(Value::None, |r| st.form_value(r)))
}

/// `GetParentCell()`: the cell the reference is in now
/// ([`State::standing_cell`]). TODO(unverified): outdoors the grid cell it
/// stands in, which is what `GetParentCell().IsAttached()`
/// (`DeleteWhenAble`) needs.
fn get_parent_cell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let cell = st.standing_cell(id);
    Ok(cell.map_or(Value::None, |cell| st.form_value(cell)))
}

/// `Actor.GetCurrentPackage()`: the package the AI runs (None before the
/// AI has run the actor).
fn get_current_package(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let p = st.actors.packages.get(&id).copied();
    Ok(p.map_or(Value::None, |p| st.form_value(p)))
}

/// `Actor.EvaluatePackage()`: the AI re-evaluates the actor's package on
/// its next tick.
fn evaluate_package(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    if !st.actors.evaluate.contains(&id) {
        st.actors.evaluate.push(id);
    }
    Ok(Value::None)
}

/// `Location.IsChild(other)`: whether this location is below `other` in
/// the `PNAM` chain (a location is not its own child).
fn location_is_child(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_typed(st, c, "Location")?;
    let child = match typed_arg(st, c, 0, "Location") {
        Some(other) if other != id => st.location_within(id, other),
        _ => false,
    };
    Ok(Value::Bool(child))
}

fn activate(st: &mut State, c: &NativeCall<'_>) -> Res {
    let target = this_ref(st, c)?;
    let activator = form_arg(c, 0);
    // `abDefaultProcessingOnly`: only the default processing runs (also
    // when activation is blocked) and the object's scripts get no
    // `OnActivate`, so `Activate(x, true)` from inside `OnActivate` cannot
    // loop.
    // `BlockActivation` acts at once and this is applied after the VM's
    // slice: the block that counts is the one at the call.
    let blocked = st.reference(target).map(|r| r.activation_blocked);
    st.commands.push_back(Command::Activate {
        target,
        activator,
        default_only: boolean(c, 1, false),
        blocked,
    });
    Ok(Value::Bool(true))
}

fn lock(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    st.set_locked(id, on);
    Ok(Value::None)
}

fn set_lock_level(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let level = int(c, 0, 0).clamp(0, 255) as u8;
    if let Some(r) = st.reference(id) {
        r.lock_level = level;
    }
    Ok(Value::None)
}

fn is_locked(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    Ok(Value::Bool(st.reference(id).is_some_and(|r| r.locked)))
}

fn get_lock_level(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    Ok(Value::Int(
        st.reference(id).map_or(0, |r| i32::from(r.lock_level)),
    ))
}

fn get_open_state(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    Ok(Value::Int(st.reference(id).map_or(0, |r| r.open_state)))
}

fn set_open(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let open = boolean(c, 0, true);
    let want = if open { 1 } else { 3 };
    if let Some(r) = st.reference(id)
        && r.open_state != 0
        && r.open_state != want
    {
        r.open_state = want;
        st.note_open_changed(id);
    }
    Ok(Value::None)
}

/// `SetActorOwner(ActorBase)`: the reference now belongs to that actor
/// (none: to no one; a rented room's bed to the player).
fn set_actor_owner(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    st.give_reference(id, form_arg(c, 0));
    Ok(Value::None)
}

/// `SetFactionOwner(Faction)`: the reference now belongs to that faction
/// (any rank may take it).
fn set_faction_owner(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    st.give_reference(id, form_arg(c, 0));
    Ok(Value::None)
}

/// `GetActorOwner()` and `GetFactionOwner()`: the reference's own owner
/// when it is of that kind. The cell's owner is not consulted: only an
/// explicit owner is returned (CK wiki "GetActorOwner -
/// ObjectReference").
fn owner_value(st: &mut State, c: &NativeCall<'_>, faction: bool) -> Res {
    let id = this_ref(st, c)?;
    let owner = st.reference(id).and_then(|r| r.owner);
    Ok(match owner {
        Some(o) if (st.form_type(o) == "Faction") == faction => st.form_value(o),
        _ => Value::None,
    })
}

fn get_actor_owner(st: &mut State, c: &NativeCall<'_>) -> Res {
    owner_value(st, c, false)
}

fn get_faction_owner(st: &mut State, c: &NativeCall<'_>) -> Res {
    owner_value(st, c, true)
}

fn set_destroyed(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    if let Some(r) = st.reference(id) {
        r.destroyed = on;
    }
    Ok(Value::None)
}

// -------------------------------------------------------------- Faction

fn faction_set(st: &mut State, c: &NativeCall<'_>, ally: bool) -> Res {
    let id = this_typed(st, c, "Faction")?;
    if let Some(other) = typed_arg(st, c, 0, "Faction") {
        st.set_reactions(id, other, ally, boolean(c, 1, false), boolean(c, 2, false));
    }
    Ok(Value::None)
}

fn set_ally(st: &mut State, c: &NativeCall<'_>) -> Res {
    faction_set(st, c, true)
}

fn set_enemy(st: &mut State, c: &NativeCall<'_>) -> Res {
    faction_set(st, c, false)
}

fn get_reaction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_typed(st, c, "Faction")?;
    let reaction = form_arg(c, 0).and_then(|o| st.faction_reaction(id, o));
    Ok(Value::Int(
        reaction.and_then(|r| i32::try_from(r).ok()).unwrap_or(0),
    ))
}

// ---------------------------------------------------------------- Actor

fn is_in_faction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let rank = typed_arg(st, c, 0, "Faction").and_then(|f| st.faction_rank(id, f));
    Ok(Value::Bool(rank.is_some_and(|r| r >= 0)))
}

fn get_faction_rank(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let rank = typed_arg(st, c, 0, "Faction").and_then(|f| st.faction_rank(id, f));
    Ok(Value::Int(rank.unwrap_or(-1)))
}

fn set_faction_rank(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if let Some(f) = typed_arg(st, c, 0, "Faction") {
        st.set_faction_rank(id, f, int(c, 1, 0));
    }
    Ok(Value::None)
}

fn add_to_faction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if let Some(f) = typed_arg(st, c, 0, "Faction") {
        st.add_to_faction(id, f);
    }
    Ok(Value::None)
}

fn remove_from_faction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if let Some(f) = typed_arg(st, c, 0, "Faction") {
        st.remove_from_faction(id, f);
    }
    Ok(Value::None)
}

fn is_dead(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_dead(id).unwrap_or(false)))
}

/// `TrapSoul`: this actor traps the soul of the dead actor argument in
/// a gem it carries (`magicSoulTrapFXScript` calls it when its target
/// dies under Soul Trap).
fn trap_soul(st: &mut State, c: &NativeCall<'_>) -> Res {
    let caster = this_actor(st, c)?;
    let Some(victim) = form_arg(c, 0) else {
        return Ok(Value::Bool(false));
    };
    if !st.is_dead(victim).unwrap_or(false) {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(st.trap_soul(caster, victim)))
}

/// `Kill` and `KillSilent`. An essential actor survives and goes down,
/// bleeding out ([`crate::bleedout`]), and so does a protected one
/// unless the player is the killer. Both send `OnDying` and `OnDeath`
/// with the killer. `KillEssential` is not native: `Actor.psc` clears a
/// unique base's essential flag ([`set_essential`]) and calls `Kill`.
///
/// `Actor.psc` documents `KillSilent` as "Kills this actor without a kill
/// event with the killer being the guilty party". TODO(unverified): that
/// reads as the Story Manager's kill event, which it does not send (and
/// kill credit, not modelled), not the script events, which go out as for
/// `Kill`.
fn kill(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let alive = st.is_dead(id) != Some(true);
    st.script_kill(id, form_arg(c, 0));
    if c.name.eq_ignore_ascii_case("KillSilent") && alive && st.is_dead(id) == Some(true) {
        st.story.silent.insert(id);
    }
    Ok(Value::None)
}

impl State {
    /// `Kill`'s rule, the console's `kill` too: one that survives it goes
    /// down instead.
    pub(crate) fn script_kill(&mut self, id: GlobalFormId, killer: Option<GlobalFormId>) {
        if !self.kill(id, killer) && !self.is_dead(id).unwrap_or(false) {
            self.go_down(id);
        }
    }
}

/// The `NPC_` base an `ActorBase` call is on.
fn this_npc(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.form_type(id) != "ActorBase" {
        return Err(format!("{}.{} needs an ActorBase", c.class, c.name));
    }
    Ok(id)
}

fn is_unique(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    Ok(Value::Bool(st.is_unique_base(base)))
}

/// `ActorBase.SetEssential` (`abEssential` defaults to true): for every
/// actor of the base, for good. Essential clears protected.
fn set_essential(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let on = boolean(c, 0, true);
    st.set_base_essential(base, on);
    Ok(Value::None)
}

/// `ActorBase.SetProtected` (`abProtected` defaults to true): for every
/// actor of the base, for good. Protected clears essential.
fn set_protected(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let on = boolean(c, 0, true);
    st.set_base_protected(base, on);
    Ok(Value::None)
}

/// `Actor.SetGhost` (`abIsGhost` defaults to true).
fn set_ghost(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let on = boolean(c, 0, true);
    st.actors.ghosts.insert(id, on);
    Ok(Value::None)
}

/// `Actor.SetNotShowOnStealthMeter` (`abNotShow`).
fn set_not_show_on_stealth_meter(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if boolean(c, 0, true) {
        st.actors.off_stealth_meter.insert(id);
    } else {
        st.actors.off_stealth_meter.remove(&id);
    }
    Ok(Value::None)
}

/// `ActorBase.SetInvulnerable` (`abInvulnerable` defaults to true): for
/// every actor of the base.
fn set_invulnerable(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let on = boolean(c, 0, true);
    st.actors.invulnerable.insert(base, on);
    Ok(Value::None)
}

fn base_is_invulnerable(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    Ok(Value::Bool(st.base_invulnerable(base)))
}

/// `Actor.GetLeveledActorBase`: the reference's own base, the one whose
/// invulnerable flag the reference reads. The engine makes no base of its
/// own for a leveled actor, so the base answers race and sex as the
/// reference it was last asked of. Not done: the original gives a
/// temporary form made for that actor (CK wiki "GetLeveledActorBase -
/// Actor").
fn get_leveled_actor_base(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let base = st.npc_base(id);
    if let Some(base) = base.filter(|_| id != st.player) {
        st.actors.leveled_asked.insert(base, id);
    }
    Ok(base.map_or(Value::None, |b| st.form_value(b)))
}

/// `Actor.SetAllowFlying` and `SetAllowFlyingEx` (`abAllowed` defaults to
/// true). The game's `Flights::drive` lands a flier that may not.
fn set_allow_flying(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let on = boolean(c, 0, true);
    st.actors.flying.insert(id, on);
    Ok(Value::None)
}

fn set_forced_landing_marker(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    st.force_landing(id, form_arg(c, 0));
    Ok(Value::None)
}

fn get_forced_landing_marker(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let marker = st.forced_landing_marker(id);
    Ok(marker.map_or(Value::None, |m| st.form_value(m)))
}

fn is_allowed_to_fly(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.allowed_to_fly(id)))
}

/// `Actor.CanFlyHere` ("Can this actor fly here?", `Actor.psc`): anywhere
/// but in an interior. TODO(unverified): what the game looks at. The script
/// of Durnehviir's summoning gives the answer to `SetAllowFlying`.
fn can_fly_here(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let cell = st.parent_cell(id);
    let space = cell.and_then(|c| st.world.cell_space(c));
    Ok(Value::Bool(space != Some(sky_world::CellSpace::Interior)))
}

/// `Actor.SetRace`: no actor changes race yet. The player is still told
/// the switch is over (`OnRaceSwitchComplete`): the transformation scripts
/// shield the player until then, and on finding the race unchanged they
/// shut the change down.
fn set_race(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    if actor == st.player {
        st.commands.push_back(Command::RaceSwitched { actor });
    }
    Ok(Value::None)
}

/// `Actor.AllowPCDialogue`: "overrides the race flag on an actor and
/// determines if he can talk to the player in dialogue menu"
/// (`Actor.psc`).
fn allow_pc_dialogue(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let on = boolean(c, 0, true);
    st.actors.pc_dialogue.insert(id, on);
    Ok(Value::None)
}

/// `Location.SetCleared` (`abCleared` defaults to true). The cells of the
/// location left so far wait the time of a cleared cell before they
/// reset, or the usual one again.
fn set_cleared(st: &mut State, c: &NativeCall<'_>) -> Res {
    let loc = this_typed(st, c, "Location")?;
    let on = boolean(c, 0, true);
    st.actors.cleared.insert(loc, on);
    st.attach_leveling();
    if st.level_hold_attached() {
        st.world.cells_of_location_cleared(loc, on);
    }
    Ok(Value::None)
}

fn is_cleared(st: &mut State, c: &NativeCall<'_>) -> Res {
    let loc = this_typed(st, c, "Location")?;
    Ok(Value::Bool(st.location_cleared(loc)))
}

/// `ActorBase.IsEssential`: the base's flag as scripts last set it.
fn base_is_essential(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    Ok(Value::Bool(st.base_essential(base)))
}

/// `ActorBase.IsProtected`.
fn base_is_protected(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    Ok(Value::Bool(st.base_protected(base)))
}

/// `ActorBase.GetDeadCount` ([`State::dead_count`]).
fn base_dead_count(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let dead = st.dead_count(base);
    Ok(Value::Int(i32::try_from(dead).unwrap_or(i32::MAX)))
}

/// `ActorBase.GetRace`: the player's base has the race it chose.
fn base_race(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let race = match st.character.look {
        Some(look) if base == st.player_base => Some(look.race),
        _ => {
            let asked = st.actors.leveled_asked.get(&base).copied();
            asked
                .and_then(|a| st.actor_race(a))
                .or_else(|| st.base_race(base))
        }
    };
    Ok(race.map_or(Value::None, |r| st.form_value(r)))
}

/// `ActorBase.GetSex`: 0 male, 1 female (the vanilla `ActorBase` script).
fn base_sex(st: &mut State, c: &NativeCall<'_>) -> Res {
    let base = this_npc(st, c)?;
    let female = match st.character.look {
        Some(look) if base == st.player_base => look.female,
        _ => {
            let asked = st.actors.leveled_asked.get(&base).copied();
            asked
                .and_then(|a| st.actor_is_female(a))
                .unwrap_or_else(|| st.base_female(base))
        }
    };
    Ok(Value::Int(i32::from(female)))
}

/// `Actor.IsEssential`: its base's flag or an alias's.
fn actor_is_essential(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_essential(id).unwrap_or(false)))
}

/// `Resurrect`: alive again, with full health.
fn resurrect(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    st.resurrect(id);
    Ok(Value::None)
}

impl State {
    /// `Resurrect`'s rule, the console's `resurrect` too.
    pub(crate) fn resurrect(&mut self, id: GlobalFormId) {
        self.set_dead(id, false);
        if let Some(v) = self.actor_values(id) {
            v.bleeding_out = false;
            v.stamina_wait = 0.0;
            if let Some(s) = v.entry(crate::actor_values::HEALTH) {
                s.damage = 0.0;
            }
        }
        self.abilities_after_resurrect(id);
        self.controls.restrained.remove(&id);
    }
}

fn is_ghost(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Bool(st.is_ghost(id).unwrap_or(false)))
}

fn get_level(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    Ok(Value::Int(st.actor_level(id).unwrap_or(1)))
}

fn add_perk(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    if let Some(p) = form_arg(c, 0) {
        st.add_perk(id, p);
    }
    Ok(Value::None)
}

fn add_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    let added = form_arg(c, 0).is_some_and(|s| st.add_spell(id, s));
    Ok(Value::Bool(added))
}

fn has_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    let has = form_arg(c, 0).and_then(|s| st.has_spell(id, s));
    Ok(Value::Bool(has.unwrap_or(false)))
}

fn obj(st: &mut State, form: Option<GlobalFormId>) -> Value {
    form.map_or(Value::None, |f| st.form_value(f))
}

fn remove_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    let had = form_arg(c, 0).is_some_and(|s| st.remove_spell(id, s));
    Ok(Value::Bool(had))
}

fn dispel_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    let had = form_arg(c, 0).is_some_and(|s| st.dispel_spell(id, s));
    Ok(Value::Bool(had))
}

fn dispel_all_spells(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.dispel_all(id);
    Ok(Value::None)
}

fn has_magic_effect(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.ensure_abilities(id);
    let has = form_arg(c, 0).is_some_and(|e| st.has_magic_effect(id, e));
    Ok(Value::Bool(has))
}

fn has_magic_effect_with_keyword(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.ensure_abilities(id);
    let has = form_arg(c, 0).is_some_and(|k| st.has_magic_effect_keyword(id, k));
    Ok(Value::Bool(has))
}

/// `DoCombatSpellApply(akSpell, akTarget)`: the spell's effects go on the
/// target as if this actor's hit carried them.
fn do_combat_spell_apply(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let (Some(spell), Some(target)) = (form_arg(c, 0), form_arg(c, 1))
        && let Some(item) = st.magic_item(spell)
    {
        st.apply_magic(crate::magic::Cast {
            item: &item,
            target,
            caster: Some(id),
            seconds: None,
            splash: false,
        });
    }
    Ok(Value::None)
}

/// `EquipSpell(akSpell, aiSource)`: 0 the left hand, 1 the right.
fn equip_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let (Some(spell), Ok(hand)) = (form_arg(c, 0), usize::try_from(int(c, 1, 1))) {
        st.equip_spell_by_slot(id, hand, spell);
    }
    Ok(Value::None)
}

fn unequip_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let (Some(spell), Ok(hand)) = (form_arg(c, 0), usize::try_from(int(c, 1, 1)))
        && st.equipped_spell(id, hand) == Some(spell)
    {
        st.clear_spell_slot(id, hand);
    }
    Ok(Value::None)
}

fn get_equipped_spell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    // 2 is the Creation Kit wiki's "Other": the voice slot's power.
    // TODO(unverified): that the original answers a power there.
    let spell = match usize::try_from(int(c, 0, 1)) {
        Ok(2) => st.voice_power(id),
        Ok(hand) => st.equipped_spell(id, hand),
        Err(_) => None,
    };
    Ok(obj(st, spell))
}

/// `Game.TeachWord(akWord)`: the player learns a word of power, and the
/// music of a learnt word plays ([`State::word_music`]).
fn teach_word(st: &mut State, c: &NativeCall<'_>) -> Res {
    if let Some(w) = form_arg(c, 0)
        && st.teach_word(w)
        && let Some(music) = st.word_music()
    {
        st.sounds.push(SoundRequest::MusicAdd(music));
    }
    Ok(Value::None)
}

/// `Game.UnlockWord(akWord)`: the player can use it (and knows it).
fn unlock_word(st: &mut State, c: &NativeCall<'_>) -> Res {
    if let Some(w) = form_arg(c, 0) {
        st.unlock_word(w);
    }
    Ok(Value::None)
}

fn is_word_unlocked(st: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(Value::Bool(
        form_arg(c, 0).is_some_and(|w| st.is_word_unlocked(w)),
    ))
}

fn add_shout(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Bool(
        form_arg(c, 0).is_some_and(|s| st.add_shout(id, s)),
    ))
}

fn remove_shout(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Bool(
        form_arg(c, 0).is_some_and(|s| st.remove_shout(id, s)),
    ))
}

fn equip_shout(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let Some(s) = form_arg(c, 0) {
        st.equip_shout(id, s);
    }
    Ok(Value::None)
}

fn unequip_shout(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let Some(s) = form_arg(c, 0) {
        st.unequip_shout(id, s);
    }
    Ok(Value::None)
}

fn get_equipped_shout(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    // A power in the voice slot is not a shout.
    let s = st
        .equipped_shout(id)
        .filter(|&s| st.form_type(s) == "Shout");
    Ok(obj(st, s))
}

fn get_voice_recovery_time(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Float(st.voice_recovery(id)))
}

fn set_voice_recovery_time(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.set_voice_recovery(id, float(c, 0, 0.0));
    Ok(Value::None)
}

/// `PushActorAway(akActorToPush, afKnockbackForce)`: the game pushes the
/// actor away from this reference.
fn push_actor_away(st: &mut State, c: &NativeCall<'_>) -> Res {
    let source = this_form(c)?;
    if let Some(target) = form_arg(c, 0) {
        st.push_actor_away(source, target, float(c, 1, 0.0));
    }
    Ok(Value::None)
}

/// `KnockAreaEffect(afMagnitude, afRadius)`: the game knocks the actors
/// around this reference.
fn knock_area_effect(st: &mut State, c: &NativeCall<'_>) -> Res {
    let source = this_form(c)?;
    st.knock_area(source, float(c, 0, 0.0), float(c, 1, 0.0));
    Ok(Value::None)
}

/// `Spell.Cast(akSource, akTarget)` and `Scroll.Cast`: the source is
/// blamed when it is an actor.
fn spell_cast(st: &mut State, c: &NativeCall<'_>) -> Res {
    let spell = this_form(c)?;
    if let Some(source) = form_arg(c, 0) {
        let caster = st.is_living_kind(source).then_some(source);
        st.script_cast(spell, source, caster, form_arg(c, 1));
    }
    Ok(Value::None)
}

/// `Spell.RemoteCast(akSource, akBlameActor, akTarget)`.
fn spell_remote_cast(st: &mut State, c: &NativeCall<'_>) -> Res {
    let spell = this_form(c)?;
    if let Some(source) = form_arg(c, 0) {
        st.script_cast(spell, source, form_arg(c, 1), form_arg(c, 2));
    }
    Ok(Value::None)
}

fn spell_is_hostile(st: &mut State, c: &NativeCall<'_>) -> Res {
    let spell = this_form(c)?;
    Ok(Value::Bool(
        st.magic_item(spell).is_some_and(|i| i.hostile()),
    ))
}

/// The effect a script on an `ActiveMagicEffect` runs for; None once it
/// is gone.
fn this_effect(st: &State, c: &NativeCall<'_>) -> Option<(u32, crate::magic::EffectObject)> {
    match c
        .this
        .as_ref()
        .map(|o| crate::handle::handle_target(o.handle))
    {
        Some(crate::handle::Target::Effect(id)) => {
            st.magic.objects.get(&id).map(|o| (id, o.clone()))
        }
        _ => None,
    }
}

fn effect_dispel(st: &mut State, c: &NativeCall<'_>) -> Res {
    if let Some((id, _)) = this_effect(st, c) {
        st.dispel_effect(id);
    }
    Ok(Value::None)
}

fn effect_base_object(st: &mut State, c: &NativeCall<'_>) -> Res {
    let form = this_effect(st, c).map(|(_, o)| o.effect);
    Ok(obj(st, form))
}

fn effect_target(st: &mut State, c: &NativeCall<'_>) -> Res {
    let form = this_effect(st, c).map(|(_, o)| o.target);
    Ok(obj(st, form))
}

fn effect_caster(st: &mut State, c: &NativeCall<'_>) -> Res {
    let form = this_effect(st, c).and_then(|(_, o)| o.caster);
    Ok(obj(st, form))
}

fn get_relationship_rank(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let rank = form_arg(c, 0).and_then(|o| st.relationship_rank(id, o));
    Ok(Value::Int(rank.unwrap_or(0)))
}

/// The player or a placed actor.
fn this_living(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.is_living_kind(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

/// Whether the AI has the actor in combat.
fn is_in_combat(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Bool(st.combat_target(id).is_some()))
}

fn get_combat_state(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Int(if st.combat_target(id).is_some() {
        crate::actor_values::COMBAT_ACTIVE
    } else {
        crate::actor_values::COMBAT_NONE
    }))
}

fn get_combat_target(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(st
        .combat_target(id)
        .map_or(Value::None, |t| st.form_value(t)))
}

/// `StartCombat(target)`: queued for the game's AI.
fn start_combat(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    if let Some(t) = form_arg(c, 0).filter(|&t| st.is_living_kind(t)) {
        st.request_combat(id, Some(t));
    }
    Ok(Value::None)
}

fn stop_combat(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.request_combat(id, None);
    Ok(Value::None)
}

fn av_name(c: &NativeCall<'_>) -> String {
    crate::natives::string(c, 0)
}

fn get_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    // What its abilities add counts from the first time it is asked.
    st.ensure_abilities(id);
    Ok(Value::Float(st.av_get(id, &av_name(c)).unwrap_or(0.0)))
}

/// `GetActorValueMax`: the value without its damage.
fn get_actor_value_max(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.ensure_abilities(id);
    let max = st.av_max(id, &av_name(c)).unwrap_or(0.0);
    Ok(Value::Float(max))
}

fn get_base_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Float(st.av_base(id, &av_name(c)).unwrap_or(0.0)))
}

fn set_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.av_set_base(id, &av_name(c), float(c, 1, 0.0));
    Ok(Value::None)
}

fn mod_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.av_mod(id, &av_name(c), float(c, 1, 0.0));
    Ok(Value::None)
}

fn force_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.av_force(id, &av_name(c), float(c, 1, 0.0));
    Ok(Value::None)
}

fn restore_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.av_restore(id, &av_name(c), float(c, 1, 0.0));
    Ok(Value::None)
}

fn is_bleeding_out(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Bool(st.is_bleeding_out(id)))
}

/// `SetNoBleedoutRecovery`: holds the actor down (see
/// [`crate::bleedout`]).
fn set_no_bleedout_recovery(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.set_no_bleedout_recovery(id, boolean(c, 0, false));
    Ok(Value::None)
}

fn get_no_bleedout_recovery(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Bool(st.no_bleedout_recovery(id)))
}

/// Nothing commands actors yet: false.
fn is_commanded_actor(st: &mut State, c: &NativeCall<'_>) -> Res {
    this_actor(st, c)?;
    Ok(Value::Bool(false))
}

/// Damages the value; health at 0 kills (or downs) the actor.
fn damage_actor_value(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    st.av_damage(id, &av_name(c), float(c, 1, 0.0));
    Ok(Value::None)
}

/// Stores the faction; `None` clears it and a form that is not a faction
/// is ignored.
fn set_crime_faction(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_actor(st, c)?;
    let faction = match c.args.first() {
        Some(Value::Object(_)) => typed_arg(st, c, 0, "Faction").map(Some),
        _ => Some(None),
    };
    if let (Some(f), Some(r)) = (faction, st.reference(id)) {
        r.crime_faction = f;
    }
    Ok(Value::None)
}

fn get_actor_value_percentage(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_living(st, c)?;
    Ok(Value::Float(
        st.av_percentage(id, &av_name(c)).unwrap_or(1.0),
    ))
}

// ------------------------------------------------------------- Location

fn set_keyword_data(st: &mut State, c: &NativeCall<'_>) -> Res {
    let loc = this_typed(st, c, "Location")?;
    if let Some(k) = form_arg(c, 0) {
        st.set_keyword_data(loc, k, float(c, 1, 0.0));
    }
    Ok(Value::None)
}

fn get_keyword_data(st: &mut State, c: &NativeCall<'_>) -> Res {
    let loc = this_typed(st, c, "Location")?;
    let v = form_arg(c, 0).map_or(0.0, |k| st.keyword_data(loc, k));
    Ok(Value::Float(v))
}

// ------------------------------------------------------ lists

fn form_list_add(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "FormList")?;
    if let Some(f) = form_arg(c, 0) {
        st.form_list_add(list, f);
    }
    Ok(Value::None)
}

fn form_list_size(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "FormList")?;
    let n = st.form_list(list).map_or(0, |l| l.len());
    Ok(Value::Int(i32::try_from(n).unwrap_or(i32::MAX)))
}

fn form_list_get_at(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "FormList")?;
    let form = usize::try_from(int(c, 0, 0))
        .ok()
        .and_then(|i| st.form_list(list).and_then(|l| l.get(i).copied()));
    Ok(form.map_or(Value::None, |f| st.form_value(f)))
}

fn form_list_has_form(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "FormList")?;
    let has = form_arg(c, 0).is_some_and(|f| st.form_list(list).is_some_and(|l| l.contains(&f)));
    Ok(Value::Bool(has))
}

fn leveled_item_add(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "LeveledItem")?;
    if let Some(f) = form_arg(c, 0) {
        st.leveled_add("LeveledItem", list, f, int(c, 1, 1), int(c, 2, 1));
    }
    Ok(Value::None)
}

/// `Revert()`: the list is its record's again, without what `AddForm`
/// added.
fn leveled_revert(st: &mut State, c: &NativeCall<'_>, class: &str) -> Res {
    let list = this_typed(st, c, class)?;
    st.leveled_revert(list);
    Ok(Value::None)
}

fn leveled_actor_add(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "LeveledActor")?;
    if let Some(f) = form_arg(c, 0) {
        st.leveled_add("LeveledActor", list, f, int(c, 1, 1), 1);
    }
    Ok(Value::None)
}

fn leveled_spell_add(st: &mut State, c: &NativeCall<'_>) -> Res {
    let list = this_typed(st, c, "LeveledSpell")?;
    if let Some(f) = form_arg(c, 0) {
        st.leveled_add("LeveledSpell", list, f, int(c, 1, 1), 1);
    }
    Ok(Value::None)
}

/// The natives of this module, by `(class, function)`.
pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Quest", "Reset") => quest_reset,
        ("Quest", "IsActive") => quest_is_active,
        ("Quest", "SetActive") => quest_set_active,
        ("Quest", "IsStopped") => quest_is_stopped,
        ("Quest", "CompleteAllObjectives") => quest_complete_all,
        ("Quest", "FailAllObjectives") => quest_fail_all,
        ("Quest", "UpdateCurrentInstanceGlobal") => quest_update_instance_global,
        ("Keyword", "SendStoryEvent") => send_story_event,
        ("Keyword", "SendStoryEventAndWait") => send_story_event_and_wait,
        ("Form" | "Alias" | "ActiveMagicEffect", "RegisterForSleep") => register_sleep,
        ("Form" | "Alias" | "ActiveMagicEffect", "UnregisterForSleep") => unregister_sleep,
        ("Form" | "Alias", "RegisterForTrackedStatsEvent") => register_tracked_stats,
        ("ObjectReference" | "ReferenceAlias", "AddInventoryEventFilter") => add_inventory_filter,
        ("ObjectReference", "SetNoFavorAllowed") => set_no_favor_allowed,
        ("ObjectReference", "IgnoreFriendlyHits") => ignore_friendly_hits,
        ("ObjectReference", "GetEditorLocation") => get_editor_location,
        ("ObjectReference", "Activate") => activate,
        ("ObjectReference", "GetCurrentLocation") => get_current_location,
        ("ObjectReference", "GetLinkedRef") => get_linked_ref,
        ("ObjectReference", "GetParentCell") => get_parent_cell,
        ("Actor", "GetCurrentPackage") => get_current_package,
        ("Actor", "EvaluatePackage") => evaluate_package,
        ("Actor", "OpenInventory") => crate::followers::open_inventory,
        ("Actor", "SetOutfit") => crate::outfits::set_outfit,
        ("Actor", "SetRelationshipRank") => crate::followers::set_relationship_rank,
        ("Actor", "SetPlayerTeammate") => crate::teammates::set_player_teammate,
        ("Actor", "IsPlayerTeammate") => crate::teammates::is_player_teammate,
        ("Actor", "SetDoingFavor") => crate::favor::set_doing_favor,
        ("Actor", "IsDoingFavor") => crate::favor::is_doing_favor,
        ("Location", "IsChild") => location_is_child,
        ("ObjectReference", "Lock") => lock,
        ("ObjectReference", "SetLockLevel") => set_lock_level,
        ("ObjectReference", "IsLocked") => is_locked,
        ("ObjectReference", "GetLockLevel") => get_lock_level,
        ("ObjectReference", "GetOpenState") => get_open_state,
        ("ObjectReference", "SetOpen") => set_open,
        ("ObjectReference", "SetActorOwner") => set_actor_owner,
        ("ObjectReference", "SetFactionOwner") => set_faction_owner,
        ("ObjectReference", "GetActorOwner") => get_actor_owner,
        ("ObjectReference", "GetFactionOwner") => get_faction_owner,
        ("ObjectReference", "SetDestroyed") => set_destroyed,
        ("Faction", "SetAlly") => set_ally,
        ("Faction", "SetEnemy") => set_enemy,
        ("Faction", "GetReaction") => get_reaction,
        ("Actor", "IsInFaction") => is_in_faction,
        ("Actor", "GetFactionRank") => get_faction_rank,
        ("Actor", "SetFactionRank") => set_faction_rank,
        ("Actor", "AddToFaction") => add_to_faction,
        ("Actor", "RemoveFromFaction") => remove_from_faction,
        ("Actor", "IsInCombat") => is_in_combat,
        ("Actor", "IsCommandedActor") => is_commanded_actor,
        ("Actor", "DamageActorValue") => damage_actor_value,
        ("Actor", "SetCrimeFaction") => set_crime_faction,
        ("Actor", "IsDead") => is_dead,
        ("Actor", "TrapSoul") => trap_soul,
        ("Actor", "Kill" | "KillSilent") => kill,
        ("ActorBase", "IsUnique") => is_unique,
        ("ActorBase", "GetDeadCount") => base_dead_count,
        ("ActorBase", "GetRace") => base_race,
        ("ActorBase", "GetSex") => base_sex,
        ("ActorBase", "SetEssential") => set_essential,
        ("ActorBase", "SetProtected") => set_protected,
        ("ActorBase", "IsEssential") => base_is_essential,
        ("ActorBase", "IsProtected") => base_is_protected,
        ("Actor", "IsEssential") => actor_is_essential,
        ("Actor", "Resurrect") => resurrect,
        ("Actor", "IsGhost") => is_ghost,
        ("Actor", "GetLeveledActorBase") => get_leveled_actor_base,
        ("Actor", "SetAllowFlying") | ("Actor", "SetAllowFlyingEx") => set_allow_flying,
        ("Actor", "SetForcedLandingMarker") => set_forced_landing_marker,
        ("Actor", "GetForcedLandingMarker") => get_forced_landing_marker,
        ("Actor", "IsAllowedToFly") => is_allowed_to_fly,
        ("Actor", "CanFlyHere") => can_fly_here,
        ("Actor", "SetRace") => set_race,
        ("Actor", "SetGhost") => set_ghost,
        ("Actor", "SetNotShowOnStealthMeter") => set_not_show_on_stealth_meter,
        ("Actor", "AllowPCDialogue") => allow_pc_dialogue,
        ("Location", "SetCleared") => set_cleared,
        ("Location", "IsCleared") => is_cleared,
        ("ActorBase", "SetInvulnerable") => set_invulnerable,
        ("ActorBase", "IsInvulnerable") => base_is_invulnerable,
        ("Actor", "GetLevel") => get_level,
        ("Actor", "AddPerk") => add_perk,
        ("Actor", "AddSpell") => add_spell,
        ("Actor", "HasSpell") => has_spell,
        ("Actor", "RemoveSpell") => remove_spell,
        ("Actor", "DispelSpell") => dispel_spell,
        ("Actor", "DispelAllSpells") => dispel_all_spells,
        ("Actor", "HasMagicEffect") => has_magic_effect,
        ("Actor", "HasMagicEffectWithKeyword") => has_magic_effect_with_keyword,
        ("Actor", "DoCombatSpellApply") => do_combat_spell_apply,
        ("Actor", "EquipSpell") => equip_spell,
        ("Actor", "UnequipSpell") => unequip_spell,
        ("Actor", "GetEquippedSpell") => get_equipped_spell,
        ("Game", "TeachWord") => teach_word,
        ("Game", "UnlockWord") => unlock_word,
        ("Game", "IsWordUnlocked") => is_word_unlocked,
        ("Actor", "AddShout") => add_shout,
        ("Actor", "RemoveShout") => remove_shout,
        ("Actor", "EquipShout") => equip_shout,
        ("Actor", "UnequipShout") => unequip_shout,
        ("Actor", "GetEquippedShout") => get_equipped_shout,
        ("Actor", "GetVoiceRecoveryTime") => get_voice_recovery_time,
        ("Actor", "SetVoiceRecoveryTime") => set_voice_recovery_time,
        ("ObjectReference", "PushActorAway") => push_actor_away,
        ("ObjectReference", "KnockAreaEffect") => knock_area_effect,
        ("Spell" | "Scroll", "Cast") => spell_cast,
        ("Spell", "RemoteCast") => spell_remote_cast,
        ("Spell", "IsHostile") => spell_is_hostile,
        ("ActiveMagicEffect", "Dispel") => effect_dispel,
        ("ActiveMagicEffect", "GetBaseObject") => effect_base_object,
        ("ActiveMagicEffect", "GetTargetActor") => effect_target,
        ("ActiveMagicEffect", "GetCasterActor") => effect_caster,
        ("Actor", "GetRelationshipRank") => get_relationship_rank,
        ("Actor", "GetActorValuePercentage") => get_actor_value_percentage,
        ("Actor", "GetActorValue") => get_actor_value,
        ("Actor", "GetActorValueMax") => get_actor_value_max,
        ("Actor", "GetBaseActorValue") => get_base_actor_value,
        ("Actor", "SetActorValue") => set_actor_value,
        ("Actor", "ModActorValue") => mod_actor_value,
        ("Actor", "ForceActorValue") => force_actor_value,
        ("Actor", "RestoreActorValue") => restore_actor_value,
        ("Actor", "IsBleedingOut") => is_bleeding_out,
        ("Actor", "SetNoBleedoutRecovery") => set_no_bleedout_recovery,
        ("Actor", "GetNoBleedoutRecovery") => get_no_bleedout_recovery,
        ("Actor", "GetCombatState") => get_combat_state,
        ("Actor", "GetCombatTarget") => get_combat_target,
        ("Actor", "StartCombat") => start_combat,
        ("Actor", "StopCombat") => stop_combat,
        ("Location", "SetKeywordData") => set_keyword_data,
        ("Location", "GetKeywordData") => get_keyword_data,
        ("FormList", "AddForm") => form_list_add,
        ("FormList", "GetSize") => form_list_size,
        ("FormList", "GetAt") => form_list_get_at,
        ("FormList", "HasForm") => form_list_has_form,
        ("LeveledItem", "AddForm") => leveled_item_add,
        ("LeveledActor", "AddForm") => leveled_actor_add,
        ("LeveledSpell", "AddForm") => leveled_spell_add,
        ("LeveledItem", "Revert") => |st, c| leveled_revert(st, c, "LeveledItem"),
        ("LeveledActor", "Revert") => |st, c| leveled_revert(st, c, "LeveledActor"),
        ("LeveledSpell", "Revert") => |st, c| leveled_revert(st, c, "LeveledSpell"),
        _ => return crate::natives_answers::function(class, name),
    })
}
