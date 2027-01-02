//! Factions, form lists, locks, actor basics and the remaining startup
//! natives, over the synthetic plugins in `common`.
use crate::common;

use common::social::*;
use common::*;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{EventKind, IMPLEMENTED, Message, Runtime, form_handle, summarize_log};

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn val(local: u32, class: &str) -> Value {
    Value::Object(obj(local, class))
}

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let (mut rt, log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn int(v: Value) -> i32 {
    match v {
        Value::Int(i) => i,
        other => panic!("not an int: {other:?}"),
    }
}

fn flag(v: Value) -> bool {
    match v {
        Value::Bool(b) => b,
        other => panic!("not a bool: {other:?}"),
    }
}

fn float(v: Value) -> f32 {
    match v {
        Value::Float(f) => f,
        other => panic!("not a float: {other:?}"),
    }
}

fn errors(log: &sky_papyrus::MemoryLog) -> usize {
    summarize_log(&log.entries()).errors
}

#[test]
fn factions_start_from_the_base_and_change_per_actor() {
    let (mut rt, log) = booted();
    let guard = || obj(GUARD, "Actor");
    let a = || val(FACT_A, "Faction");
    let b = || val(FACT_B, "Faction");
    assert!(flag(call(&mut rt, guard(), "IsInFaction", vec![a()])));
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![a()])), 2);
    assert!(!flag(call(&mut rt, guard(), "IsInFaction", vec![b()])));
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![b()])), -1);

    // AddToFaction joins at rank 0 and leaves an existing rank alone.
    call(&mut rt, guard(), "AddToFaction", vec![b()]);
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![b()])), 0);
    call(&mut rt, guard(), "AddToFaction", vec![a()]);
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![a()])), 2);
    // SetFactionRank changes the rank, adding the actor if needed.
    call(&mut rt, guard(), "SetFactionRank", vec![a(), Value::Int(5)]);
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![a()])), 5);
    call(
        &mut rt,
        guard(),
        "SetFactionRank",
        vec![val(FACT_C, "Faction"), Value::Int(1)],
    );
    assert!(flag(call(
        &mut rt,
        guard(),
        "IsInFaction",
        vec![val(FACT_C, "Faction")]
    )));
    // RemoveFromFaction: no longer a member, the rank reads -1; joining
    // again starts at rank 0.
    call(&mut rt, guard(), "RemoveFromFaction", vec![b()]);
    assert!(!flag(call(&mut rt, guard(), "IsInFaction", vec![b()])));
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![b()])), -1);
    call(
        &mut rt,
        guard(),
        "RemoveFromFaction",
        vec![val(SPELL, "Faction")],
    );
    call(&mut rt, guard(), "RemoveFromFaction", vec![Value::None]);
    call(&mut rt, guard(), "AddToFaction", vec![b()]);
    assert_eq!(int(call(&mut rt, guard(), "GetFactionRank", vec![b()])), 0);
    // Other actors are not affected; the player starts from its base.
    let pal = obj(PAL, "Actor");
    assert!(!flag(call(&mut rt, pal, "IsInFaction", vec![b()])));
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    assert_eq!(
        int(call(
            &mut rt,
            player,
            "GetFactionRank",
            vec![val(FACT_C, "Faction")]
        )),
        1
    );
    // Not a faction, or None: nothing happens, no panic, no error.
    call(
        &mut rt,
        guard(),
        "AddToFaction",
        vec![val(SPELL, "Faction")],
    );
    call(&mut rt, guard(), "AddToFaction", vec![Value::None]);
    assert!(!flag(call(
        &mut rt,
        guard(),
        "IsInFaction",
        vec![Value::None]
    )));
    assert!(!flag(call(
        &mut rt,
        guard(),
        "IsInFaction",
        vec![val(SPELL, "Faction")]
    )));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn faction_reactions_start_from_xnam_and_are_set_both_ways() {
    let (mut rt, log) = booted();
    let a = || obj(FACT_A, "Faction");
    let b = || obj(FACT_B, "Faction");
    let react = |rt: &mut Runtime, from: ObjRef, to: u32| {
        int(call(rt, from, "GetReaction", vec![val(to, "Faction")]))
    };
    assert_eq!(react(&mut rt, a(), FACT_B), 1, "FactA lists FactB as enemy");
    assert_eq!(react(&mut rt, b(), FACT_A), 0);

    call(&mut rt, a(), "SetAlly", vec![val(FACT_B, "Faction")]);
    assert_eq!(
        (react(&mut rt, a(), FACT_B), react(&mut rt, b(), FACT_A)),
        (2, 2)
    );
    call(
        &mut rt,
        a(),
        "SetAlly",
        vec![
            val(FACT_B, "Faction"),
            Value::Bool(true),
            Value::Bool(false),
        ],
    );
    assert_eq!(
        (react(&mut rt, a(), FACT_B), react(&mut rt, b(), FACT_A)),
        (3, 2)
    );
    call(&mut rt, b(), "SetEnemy", vec![val(FACT_A, "Faction")]);
    assert_eq!(
        (react(&mut rt, a(), FACT_B), react(&mut rt, b(), FACT_A)),
        (1, 1)
    );
    call(
        &mut rt,
        b(),
        "SetEnemy",
        vec![
            val(FACT_A, "Faction"),
            Value::Bool(false),
            Value::Bool(true),
        ],
    );
    assert_eq!(
        (react(&mut rt, b(), FACT_A), react(&mut rt, a(), FACT_B)),
        (1, 0)
    );
    assert_eq!(
        rt.faction_reaction(gid(FACT_B), gid(FACT_A)),
        Some(1),
        "also readable from the host"
    );
    // A non-faction target changes nothing.
    call(&mut rt, a(), "SetAlly", vec![Value::None]);
    call(&mut rt, a(), "SetEnemy", vec![val(SPELL, "Faction")]);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn form_lists_start_from_lnam_and_grow() {
    let (mut rt, log) = booted();
    let list = || obj(FLST, "FormList");
    assert_eq!(int(call(&mut rt, list(), "GetSize", vec![])), 2);
    call(&mut rt, list(), "AddForm", vec![val(OTHER_SPELL, "Form")]);
    // What it holds is not added twice.
    call(&mut rt, list(), "AddForm", vec![val(OTHER_SPELL, "Form")]);
    call(&mut rt, list(), "AddForm", vec![Value::None]);
    call(&mut rt, list(), "AddForm", vec![val(0x7777, "Form")]);
    assert_eq!(int(call(&mut rt, list(), "GetSize", vec![])), 3);
    assert_eq!(
        rt.form_list(gid(FLST)),
        Some(vec![gid(SPELL), gid(PERK), gid(OTHER_SPELL)])
    );
    assert_eq!(rt.form_list(gid(SPELL)), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
    // A form that is not a list is an error, not a panic.
    call(&mut rt, obj(SPELL, "FormList"), "GetSize", vec![]);
    assert_eq!(errors(&log), 1, "{}", log.text());
}

#[test]
fn leveled_lists_record_added_forms() {
    let (mut rt, log) = booted();
    call(
        &mut rt,
        obj(LVLI, "LeveledItem"),
        "AddForm",
        vec![val(SPELL, "Form"), Value::Int(3), Value::Int(2)],
    );
    call(
        &mut rt,
        obj(LVLN, "LeveledActor"),
        "AddForm",
        vec![val(GUARD, "Actor"), Value::Int(10)],
    );
    // Level and count are kept as given.
    let items = rt.leveled_additions(gid(LVLI));
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].form, items[0].level, items[0].count),
        (gid(SPELL), 3, 2)
    );
    let actors = rt.leveled_additions(gid(LVLN));
    assert_eq!(
        (actors[0].form, actors[0].level, actors[0].count),
        (gid(GUARD), 10, 1)
    );
    assert!(rt.leveled_additions(gid(FLST)).is_empty());
    assert_eq!(errors(&log), 0, "{}", log.text());
    // The wrong kind of list, and a missing form.
    call(
        &mut rt,
        obj(FLST, "LeveledItem"),
        "AddForm",
        vec![val(SPELL, "Form"), Value::Int(1), Value::Int(1)],
    );
    call(
        &mut rt,
        obj(LVLI, "LeveledItem"),
        "AddForm",
        vec![Value::None, Value::Int(1), Value::Int(1)],
    );
    assert_eq!(errors(&log), 1, "{}", log.text());
    assert_eq!(rt.leveled_additions(gid(LVLI)).len(), 1);
    // `Revert` takes back the additions of the list it is called on.
    call(&mut rt, obj(LVLI, "LeveledItem"), "Revert", vec![]);
    assert!(rt.leveled_additions(gid(LVLI)).is_empty());
    assert_eq!(rt.leveled_additions(gid(LVLN)).len(), 1);
    call(&mut rt, obj(LVLN, "LeveledActor"), "Revert", vec![]);
    assert!(rt.leveled_additions(gid(LVLN)).is_empty());
}

#[test]
fn location_keyword_data_is_stored_per_location_and_keyword() {
    let (mut rt, log) = booted();
    let loc = || obj(LCTN, "Location");
    let kw = || val(KW, "Keyword");
    assert_eq!(
        float(call(&mut rt, loc(), "GetKeywordData", vec![kw()])),
        0.0
    );
    call(
        &mut rt,
        loc(),
        "SetKeywordData",
        vec![kw(), Value::Float(2.5)],
    );
    assert_eq!(
        float(call(&mut rt, loc(), "GetKeywordData", vec![kw()])),
        2.5
    );
    call(
        &mut rt,
        loc(),
        "SetKeywordData",
        vec![kw(), Value::Float(-1.0)],
    );
    assert_eq!(
        float(call(&mut rt, loc(), "GetKeywordData", vec![kw()])),
        -1.0
    );
    // None keyword: nothing stored, reads 0.
    call(
        &mut rt,
        loc(),
        "SetKeywordData",
        vec![Value::None, Value::Float(4.0)],
    );
    assert_eq!(
        float(call(&mut rt, loc(), "GetKeywordData", vec![Value::None])),
        0.0
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn locks_open_state_destruction_and_editor_location() {
    let (mut rt, log) = booted();
    let r = |l| obj(l, "ObjectReference");
    // XLOC: locked at level 50.
    assert!(flag(call(&mut rt, r(LOCKED_DOOR), "IsLocked", vec![])));
    assert_eq!(
        int(call(&mut rt, r(LOCKED_DOOR), "GetLockLevel", vec![])),
        50
    );
    assert!(!flag(call(&mut rt, r(PLAIN_DOOR), "IsLocked", vec![])));
    call(
        &mut rt,
        r(LOCKED_DOOR),
        "Lock",
        vec![Value::Bool(false), Value::Bool(false)],
    );
    assert!(!flag(call(&mut rt, r(LOCKED_DOOR), "IsLocked", vec![])));
    call(
        &mut rt,
        r(LOCKED_DOOR),
        "SetLockLevel",
        vec![Value::Int(75)],
    );
    call(
        &mut rt,
        r(LOCKED_DOOR),
        "Lock",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    assert!(flag(call(&mut rt, r(LOCKED_DOOR), "IsLocked", vec![])));
    assert_eq!(
        int(call(&mut rt, r(LOCKED_DOOR), "GetLockLevel", vec![])),
        75
    );
    // UESP: level 0 is "Novice", a real lock level, so a level-0 XLOC is
    // locked.
    assert!(flag(call(&mut rt, r(LEVEL0_DOOR), "IsLocked", vec![])));
    assert_eq!(
        int(call(&mut rt, r(LEVEL0_DOOR), "GetLockLevel", vec![])),
        0
    );
    // Locking an unlocked door works; levels clamp to a byte.
    call(
        &mut rt,
        r(PLAIN_DOOR),
        "Lock",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    call(
        &mut rt,
        r(PLAIN_DOOR),
        "SetLockLevel",
        vec![Value::Int(1000)],
    );
    assert!(flag(call(&mut rt, r(PLAIN_DOOR), "IsLocked", vec![])));
    assert_eq!(
        int(call(&mut rt, r(PLAIN_DOOR), "GetLockLevel", vec![])),
        255
    );
    call(&mut rt, r(PLAIN_DOOR), "SetLockLevel", vec![Value::Int(-3)]);
    assert_eq!(int(call(&mut rt, r(PLAIN_DOOR), "GetLockLevel", vec![])), 0);

    // Doors and containers start closed; other objects have no open state.
    assert_eq!(
        int(call(&mut rt, r(LOCKED_DOOR), "GetOpenState", vec![])),
        3
    );
    assert_eq!(int(call(&mut rt, r(CHEST), "GetOpenState", vec![])), 3);
    assert_eq!(int(call(&mut rt, r(STATIC_REF), "GetOpenState", vec![])), 0);
    call(&mut rt, r(LOCKED_DOOR), "SetOpen", vec![Value::Bool(true)]);
    assert_eq!(
        int(call(&mut rt, r(LOCKED_DOOR), "GetOpenState", vec![])),
        1
    );
    call(&mut rt, r(LOCKED_DOOR), "SetOpen", vec![Value::Bool(false)]);
    assert_eq!(
        int(call(&mut rt, r(LOCKED_DOOR), "GetOpenState", vec![])),
        3
    );
    call(&mut rt, r(STATIC_REF), "SetOpen", vec![Value::Bool(true)]);
    assert_eq!(int(call(&mut rt, r(STATIC_REF), "GetOpenState", vec![])), 0);

    let info = rt.reference_info(gid(LOCKED_DOOR)).expect("info");
    assert!(!info.destroyed);
    call(
        &mut rt,
        r(LOCKED_DOOR),
        "SetDestroyed",
        vec![Value::Bool(true)],
    );
    assert!(rt.reference_info(gid(LOCKED_DOOR)).expect("info").destroyed);
    call(&mut rt, r(LOCKED_DOOR), "ClearDestruction", vec![]);
    assert!(!rt.reference_info(gid(LOCKED_DOOR)).expect("info").destroyed);

    // The editor location is that of the cell it was placed in.
    let loc = |rt: &mut Runtime, l| match call(rt, r(l), "GetEditorLocation", vec![]) {
        Value::Object(o) => Some((o.handle, o.class.to_string())),
        Value::None => None,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        loc(&mut rt, STATIC_REF),
        Some((form_handle(gid(LCTN)), "Location".into()))
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn kill_and_resurrect_change_is_dead_and_report_the_actor() {
    let (mut rt, log) = booted();
    rt.take_changed_references();
    let actor = |l| obj(l, "Actor");
    let dead = |rt: &mut Runtime, l| flag(call(rt, actor(l), "IsDead", vec![]));
    assert!(!dead(&mut rt, GUARD));
    // Protected: others (or no one) cannot kill it, the player can.
    call(&mut rt, actor(GUARD), "Kill", vec![val(SCALER, "Actor")]);
    call(&mut rt, actor(GUARD), "KillSilent", vec![Value::None]);
    assert!(!dead(&mut rt, GUARD));
    let player = Value::Object(ObjRef::new(form_handle(rt.player()), "Actor"));
    call(&mut rt, actor(GUARD), "Kill", vec![player]);
    assert!(dead(&mut rt, GUARD));
    assert!(rt.is_dead(gid(GUARD)));
    assert_eq!(rt.take_changed_references(), vec![gid(GUARD)]);
    // Killing the dead changes nothing.
    call(&mut rt, actor(GUARD), "Kill", vec![Value::None]);
    assert!(rt.take_changed_references().is_empty());
    // An essential actor does not die of Kill. KillEssential (a script
    // function in Actor.psc) clears the flag of a unique base only, for
    // good, then kills.
    call(&mut rt, actor(SCALER), "Kill", vec![val(GUARD, "Actor")]);
    call(&mut rt, actor(SCALER), "KillEssential", vec![Value::None]);
    assert!(!dead(&mut rt, SCALER), "essential, not unique");
    call(&mut rt, actor(HERO), "Kill", vec![Value::None]);
    assert!(!dead(&mut rt, HERO));
    call(&mut rt, actor(HERO), "KillEssential", vec![Value::None]);
    assert!(dead(&mut rt, HERO), "essential and unique");
    call(&mut rt, actor(HERO), "Resurrect", vec![]);
    call(&mut rt, actor(HERO), "Kill", vec![Value::None]);
    assert!(dead(&mut rt, HERO), "no longer essential");
    call(&mut rt, actor(PAL), "KillSilent", vec![Value::None]);
    assert!(dead(&mut rt, PAL));
    // A corpse placed dead comes back.
    rt.take_changed_references();
    call(&mut rt, actor(GHOST), "Resurrect", vec![]);
    assert!(!dead(&mut rt, GHOST));
    assert_eq!(rt.take_changed_references(), vec![gid(GHOST)]);
    // Not an actor: nothing.
    call(&mut rt, obj(STATIC_REF, "Actor"), "Kill", vec![Value::None]);
    assert!(!rt.is_dead(gid(STATIC_REF)));
    assert_eq!(errors(&log), 1, "Kill on a non-actor: {}", log.text());
}

#[test]
fn actor_basics_dead_ghost_level_spells_perks_relationships() {
    let (mut rt, log) = booted();
    let actor = |l| obj(l, "Actor");
    assert!(flag(call(&mut rt, actor(GHOST), "IsDead", vec![])));
    assert!(!flag(call(&mut rt, actor(GUARD), "IsDead", vec![])));
    assert!(flag(call(&mut rt, actor(GHOST), "IsGhost", vec![])));
    assert!(!flag(call(&mut rt, actor(GUARD), "IsGhost", vec![])));
    assert_eq!(int(call(&mut rt, actor(GUARD), "GetLevel", vec![])), 7);
    // Level multiplier 2.5 at player level 1 is 2, raised to the minimum 3.
    assert_eq!(int(call(&mut rt, actor(SCALER), "GetLevel", vec![])), 3);
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    assert_eq!(int(call(&mut rt, player.clone(), "GetLevel", vec![])), 1);
    assert!(!flag(call(&mut rt, player, "IsDead", vec![])));
    // No ACBS at all: level 1.
    assert_eq!(int(call(&mut rt, actor(PAL), "GetLevel", vec![])), 1);

    // Spells: the base's SPLO, then runtime additions.
    let has = |rt: &mut Runtime, l, s| flag(call(rt, actor(l), "HasSpell", vec![val(s, "Form")]));
    assert!(has(&mut rt, GUARD, SPELL));
    assert!(!has(&mut rt, GUARD, OTHER_SPELL));
    assert!(!has(&mut rt, PAL, SPELL));
    let add = |rt: &mut Runtime, l, s| {
        flag(call(
            rt,
            actor(l),
            "AddSpell",
            vec![val(s, "Spell"), Value::Bool(true)],
        ))
    };
    assert!(!add(&mut rt, GUARD, SPELL), "already known");
    assert!(add(&mut rt, GUARD, OTHER_SPELL));
    assert!(!add(&mut rt, GUARD, OTHER_SPELL));
    assert!(has(&mut rt, GUARD, OTHER_SPELL));
    assert!(!has(&mut rt, PAL, OTHER_SPELL));
    assert!(!add(&mut rt, GUARD, PERK), "not a spell");
    assert!(!flag(call(
        &mut rt,
        actor(GUARD),
        "AddSpell",
        vec![Value::None, Value::Bool(true)]
    )));
    call(&mut rt, actor(GUARD), "AddPerk", vec![val(PERK, "Perk")]);
    call(&mut rt, actor(GUARD), "AddPerk", vec![val(SPELL, "Perk")]);
    assert_eq!(rt.actor_perks(gid(GUARD)), [gid(PERK)]);

    // RELA: rank 1 (ally) is 3, rank 7 (enemy) is -3, in either direction;
    // no relationship is 0 (acquaintance).
    let rel = |rt: &mut Runtime, a, b| {
        int(call(
            rt,
            actor(a),
            "GetRelationshipRank",
            vec![val(b, "Actor")],
        ))
    };
    assert_eq!(rel(&mut rt, GUARD, PAL), 3);
    assert_eq!(rel(&mut rt, PAL, GUARD), 3);
    assert_eq!(rel(&mut rt, GHOST, GUARD), -3);
    assert_eq!(rel(&mut rt, GUARD, GHOST), -3);
    assert_eq!(rel(&mut rt, PAL, GHOST), 0);
    assert_eq!(
        int(call(
            &mut rt,
            actor(GUARD),
            "GetRelationshipRank",
            vec![Value::None]
        )),
        0
    );

    assert_eq!(
        float(call(
            &mut rt,
            actor(GUARD),
            "GetActorValuePercentage",
            vec![Value::from("Health")]
        )),
        1.0
    );
    assert_eq!(errors(&log), 0, "{}", log.text());

    // A static is not an actor: an error, not a panic.
    call(&mut rt, obj(STATIC_REF, "Actor"), "IsDead", vec![]);
    call(&mut rt, obj(STATIC_REF, "Actor"), "GetLevel", vec![]);
    assert_eq!(errors(&log), 2, "{}", log.text());
}

#[test]
fn reference_flags_and_event_registrations_are_stored() {
    let (mut rt, log) = booted();
    let r = |l| obj(l, "ObjectReference");
    assert_eq!(
        rt.reference_info(gid(GUARD)).map(|i| i.no_favor_allowed),
        Some(false)
    );
    call(
        &mut rt,
        r(GUARD),
        "SetNoFavorAllowed",
        vec![Value::Bool(true)],
    );
    call(
        &mut rt,
        obj(GUARD, "Actor"),
        "IgnoreFriendlyHits",
        vec![Value::Bool(true)],
    );
    let info = rt.reference_info(gid(GUARD)).expect("info");
    assert!(info.no_favor_allowed && info.ignores_friendly_hits);
    call(
        &mut rt,
        r(GUARD),
        "SetNoFavorAllowed",
        vec![Value::Bool(false)],
    );
    assert!(
        !rt.reference_info(gid(GUARD))
            .expect("info")
            .no_favor_allowed
    );

    // Registrations belong to the calling script instance.
    let watched = obj(WATCHED, "WatchScript");
    let h = form_handle(gid(WATCHED));
    assert!(!rt.is_registered(h, "WatchScript", EventKind::Sleep));
    call(&mut rt, watched.clone(), "RegisterForSleep", vec![]);
    call(
        &mut rt,
        watched.clone(),
        "RegisterForTrackedStatsEvent",
        vec![],
    );
    assert!(rt.is_registered(h, "watchscript", EventKind::Sleep));
    assert!(rt.is_registered(h, "WatchScript", EventKind::TrackedStats));
    assert!(!rt.is_registered(form_handle(gid(GUARD)), "WatchScript", EventKind::Sleep));

    call(
        &mut rt,
        watched.clone(),
        "AddInventoryEventFilter",
        vec![val(SPELL, "Form")],
    );
    call(
        &mut rt,
        watched.clone(),
        "AddInventoryEventFilter",
        vec![val(SPELL, "Form")],
    );
    call(
        &mut rt,
        watched,
        "AddInventoryEventFilter",
        vec![Value::None],
    );
    assert_eq!(rt.inventory_event_filters(h, "WatchScript"), [gid(SPELL)]);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn story_events_are_logged_and_sent_to_the_story_manager() {
    let (mut rt, log) = booted();
    rt.take_messages();
    let sent = call(
        &mut rt,
        obj(KW, "Keyword"),
        "SendStoryEvent",
        vec![
            val(LCTN, "Location"),
            val(GUARD, "ObjectReference"),
            Value::None,
            Value::Int(4),
            Value::Int(5),
        ],
    );
    assert!(!flag(sent), "the native has no result");
    assert_eq!(
        rt.take_messages(),
        [Message::StoryEvent {
            keyword: gid(KW),
            location: Some(gid(LCTN)),
            ref1: Some(gid(GUARD)),
            ref2: None,
            value1: 4,
            value2: 5,
        }]
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn activate_sends_on_activate_to_the_targets_scripts() {
    let (mut rt, log) = booted();
    rt.take_messages();
    let player = rt.player();
    let sent = call(
        &mut rt,
        obj(WATCHED, "ObjectReference"),
        "Activate",
        vec![
            Value::Object(ObjRef::new(form_handle(player), "ObjectReference")),
            Value::Bool(false),
        ],
    );
    assert!(flag(sent));
    rt.run_ops(1_000_000);
    let t: Vec<_> = rt
        .take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(t, ["activated by 20"]);
    // Default processing only: OnActivate is not sent
    // (a script calling Activate(x, true) from OnActivate must not loop).
    let sent = call(
        &mut rt,
        obj(WATCHED, "ObjectReference"),
        "Activate",
        vec![
            Value::Object(ObjRef::new(form_handle(player), "ObjectReference")),
            Value::Bool(true),
        ],
    );
    assert!(flag(sent));
    rt.run_ops(1_000_000);
    assert!(rt.take_messages().is_empty());
    // A reference without scripts, and a None activator, do not fail.
    call(
        &mut rt,
        obj(STATIC_REF, "ObjectReference"),
        "Activate",
        vec![Value::None, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn function_backed_properties_run_their_setter_before_on_init() {
    let (mut rt, log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let t: Vec<_> = rt
        .take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    // One form with two scripts, each with a function-backed property of
    // the same name: each setter gets its own VMAD value, and each OnInit
    // sees what its own setter stored (B adds 100).
    let at = |s: &str| t.iter().position(|x| x == s);
    for (set, init) in [
        ("SetterScript set 4", "SetterScript init 4"),
        ("SetterScriptB set 7", "SetterScriptB init 107"),
    ] {
        let (set_at, init_at) = (at(set), at(init));
        assert!(set_at.is_some() && init_at.is_some(), "{t:?}");
        assert!(set_at < init_at, "{set} must come before {init}: {t:?}");
    }
    assert_eq!(rt.stats().setters_run, 2);
    assert!(rt.stats().unfilled_properties.is_empty());
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn quest_reset_active_stopped_and_objective_sweeps() {
    let (mut rt, log) = common::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let q = || obj(START_QUEST, "Quest");
    // Running, followed since its start-up stage showed an objective, not
    // stopped.
    assert!(flag(call(&mut rt, q(), "IsActive", vec![])));
    call(&mut rt, q(), "SetActive", vec![Value::Bool(false)]);
    assert!(!flag(call(&mut rt, q(), "IsStopped", vec![])));
    assert!(!flag(call(&mut rt, q(), "IsActive", vec![])));
    assert!(flag(call(
        &mut rt,
        q(),
        "SetActive",
        vec![Value::Bool(true)]
    )));
    assert!(flag(call(&mut rt, q(), "IsActive", vec![])));
    assert!(rt.quest(gid(START_QUEST)).expect("state").active);
    assert!(flag(call(
        &mut rt,
        q(),
        "SetActive",
        vec![Value::Bool(false)]
    )));
    assert!(!flag(call(&mut rt, q(), "IsActive", vec![])));

    // A quest that is not running cannot become active.
    let later = || obj(LATER_QUEST, "Quest");
    assert!(flag(call(&mut rt, later(), "IsStopped", vec![])));
    assert!(!flag(call(
        &mut rt,
        later(),
        "SetActive",
        vec![Value::Bool(true)]
    )));
    assert!(!flag(call(&mut rt, later(), "IsActive", vec![])));

    // QOBJ 10 is defined; the sweeps reach it whatever its state.
    call(&mut rt, q(), "CompleteAllObjectives", vec![]);
    assert!(rt.quest(gid(START_QUEST)).expect("state").objectives[&10].completed);
    call(&mut rt, q(), "FailAllObjectives", vec![]);
    assert!(rt.quest(gid(START_QUEST)).expect("state").objectives[&10].failed);

    // Reset clears stage, stages done, objectives and the completed and
    // failed flags; the quest keeps running and stays active.
    call(&mut rt, q(), "SetActive", vec![Value::Bool(true)]);
    assert!(rt.set_stage(gid(START_QUEST), 10));
    rt.run_ops(1_000_000);
    let s = rt.quest(gid(START_QUEST)).expect("state");
    assert!(s.completed && s.stage == 10);
    call(&mut rt, q(), "Reset", vec![]);
    let s = rt.quest(gid(START_QUEST)).expect("state");
    assert_eq!(s.stage, 0);
    assert!(s.stages_done.is_empty() && s.objectives.is_empty());
    assert!(!s.completed && !s.failed);
    assert!(s.running && s.active);
    assert!(rt.set_stage(gid(START_QUEST), 10), "stage 10 can run again");

    // Stopping the quest makes it inactive.
    call(&mut rt, q(), "Stop", vec![]);
    assert!(!flag(call(&mut rt, q(), "IsActive", vec![])));
    assert!(flag(call(&mut rt, q(), "IsStopped", vec![])));
    assert!(flag(call(&mut rt, q(), "Start", vec![])));

    // The text display global: true for a global, false for anything else.
    assert!(flag(call(
        &mut rt,
        q(),
        "UpdateCurrentInstanceGlobal",
        vec![val(GLOB, "GlobalVariable")]
    )));
    assert!(!flag(call(
        &mut rt,
        q(),
        "UpdateCurrentInstanceGlobal",
        vec![val(START_QUEST, "GlobalVariable")]
    )));
    assert!(!flag(call(
        &mut rt,
        q(),
        "UpdateCurrentInstanceGlobal",
        vec![Value::None]
    )));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn quest_alias_inventory_filters_are_stored() {
    let (mut rt, log) = common::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let alias = call(
        &mut rt,
        obj(START_QUEST, "Quest"),
        "GetAlias",
        vec![Value::Int(0)],
    );
    let Value::Object(alias) = alias else {
        panic!("{alias:?}");
    };
    call(
        &mut rt,
        alias.clone(),
        "AddInventoryEventFilter",
        vec![val(GLOB, "Form")],
    );
    assert_eq!(
        rt.inventory_event_filters(alias.handle, "MarkerAlias"),
        [gid(GLOB)]
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn form_list_get_at_and_has_form_read_the_merged_contents() {
    let (mut rt, log) = booted();
    let list = || obj(FLST, "FormList");
    let at = |rt: &mut Runtime, i: i32| match call(rt, list(), "GetAt", vec![Value::Int(i)]) {
        Value::Object(o) => Some((o.handle, o.class.to_string())),
        _ => None,
    };
    assert_eq!(
        at(&mut rt, 0),
        Some((form_handle(gid(SPELL)), "Spell".to_owned()))
    );
    assert_eq!(
        at(&mut rt, 1),
        Some((form_handle(gid(PERK)), "Perk".to_owned()))
    );
    // Out of range, either way: None.
    assert_eq!(at(&mut rt, 2), None);
    assert_eq!(at(&mut rt, -1), None);
    // Additions by scripts come after the record's entries.
    call(&mut rt, list(), "AddForm", vec![val(OTHER_SPELL, "Form")]);
    assert_eq!(
        at(&mut rt, 2),
        Some((form_handle(gid(OTHER_SPELL)), "Spell".to_owned()))
    );
    let has = |rt: &mut Runtime, f: Value| flag(call(rt, list(), "HasForm", vec![f]));
    assert!(has(&mut rt, val(SPELL, "Form")));
    assert!(has(&mut rt, val(OTHER_SPELL, "Form")));
    assert!(!has(&mut rt, val(GLOB, "Form")));
    assert!(!has(&mut rt, Value::None));
    assert_eq!(errors(&log), 0, "{}", log.text());
    // A form that is not a list is an error, not a panic.
    call(
        &mut rt,
        obj(SPELL, "FormList"),
        "GetAt",
        vec![Value::Int(0)],
    );
    call(
        &mut rt,
        obj(SPELL, "FormList"),
        "HasForm",
        vec![Value::None],
    );
    assert_eq!(errors(&log), 2, "{}", log.text());
}

#[test]
fn crime_faction_and_commanded_actor() {
    let (mut rt, log) = booted();
    let guard = || obj(GUARD, "Actor");
    let crime = |rt: &Runtime| rt.reference_info(gid(GUARD)).expect("ref").crime_faction;
    // Nothing commands actors.
    assert!(!flag(call(&mut rt, guard(), "IsCommandedActor", vec![])));
    // The crime faction is stored per actor.
    assert_eq!(crime(&rt), None);
    call(
        &mut rt,
        guard(),
        "SetCrimeFaction",
        vec![val(FACT_B, "Faction")],
    );
    assert_eq!(crime(&rt), Some(gid(FACT_B)));
    // A non-faction is ignored; None clears it.
    call(
        &mut rt,
        guard(),
        "SetCrimeFaction",
        vec![val(SPELL, "Faction")],
    );
    assert_eq!(crime(&rt), Some(gid(FACT_B)));
    call(&mut rt, guard(), "SetCrimeFaction", vec![Value::None]);
    assert_eq!(crime(&rt), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
    // A static is not an actor.
    call(&mut rt, obj(STATIC_REF, "Actor"), "IsInCombat", vec![]);
    assert_eq!(errors(&log), 1, "{}", log.text());
}

fn av(rt: &mut Runtime, who: u32, name: &str) -> f32 {
    float(call(
        rt,
        obj(who, "Actor"),
        "GetActorValue",
        vec![Value::from(name)],
    ))
}

fn av_call(rt: &mut Runtime, who: u32, f: &str, name: &str, x: f32) {
    call(
        rt,
        obj(who, "Actor"),
        f,
        vec![Value::from(name), Value::Float(x)],
    );
}

#[test]
fn actor_values_damage_restore_modify_and_force() {
    let (mut rt, log) = booted();
    let health = f32::from(GUARD_HEALTH);
    // Not auto-calculated: the DNAM health and skills.
    assert_eq!(av(&mut rt, GUARD, "Health"), health);
    assert_eq!(av(&mut rt, GUARD, "health"), health, "names ignore case");
    assert_eq!(av(&mut rt, GUARD, "OneHanded"), 20.0);
    assert_eq!(av(&mut rt, GUARD, "Archery"), 20.0, "the menu name");
    // Damage and restore move the current value, never past the maximum.
    av_call(&mut rt, GUARD, "DamageActorValue", "Health", 50.0);
    assert_eq!(av(&mut rt, GUARD, "Health"), health - 50.0);
    let pct = |rt: &mut Runtime| {
        float(call(
            rt,
            obj(GUARD, "Actor"),
            "GetActorValuePercentage",
            vec![Value::from("Health")],
        ))
    };
    assert!((pct(&mut rt) - (health - 50.0) / health).abs() < 1e-6);
    av_call(&mut rt, GUARD, "RestoreActorValue", "Health", 500.0);
    assert_eq!(av(&mut rt, GUARD, "Health"), health);
    assert_eq!(pct(&mut rt), 1.0);
    // Mod raises the maximum; the base stays.
    av_call(&mut rt, GUARD, "ModActorValue", "Health", 30.0);
    assert_eq!(av(&mut rt, GUARD, "Health"), health + 30.0);
    let base = call(
        &mut rt,
        obj(GUARD, "Actor"),
        "GetBaseActorValue",
        vec![Value::from("Health")],
    );
    assert_eq!(float(base), health);
    // Force sets the current value.
    av_call(&mut rt, GUARD, "ForceActorValue", "Stamina", 10.0);
    assert_eq!(av(&mut rt, GUARD, "Stamina"), 10.0);
    // Values nobody set have their defaults; script variables work.
    assert_eq!(av(&mut rt, GUARD, "SpeedMult"), 100.0);
    assert_eq!(av(&mut rt, GUARD, "Variable01"), 0.0);
    av_call(&mut rt, GUARD, "SetActorValue", "Variable01", 5.0);
    assert_eq!(av(&mut rt, GUARD, "Variable01"), 5.0);
    // The player has 100 of each attribute.
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    let hp = call(
        &mut rt,
        player,
        "GetActorValue",
        vec![Value::from("Health")],
    );
    assert_eq!(float(hp), 100.0);
    assert_eq!(rt.actor_value(gid(GUARD), "Health"), Some(health + 30.0));
    assert_eq!(rt.actor_value(gid(STATIC_REF), "Health"), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn health_at_zero_kills_or_downs_the_actor() {
    use sky_runtime::actor_values::{Hit, HitOutcome};
    let (mut rt, log) = booted();
    // Pal is neither essential nor protected: damage to 0 kills.
    assert!(!rt.is_dead(gid(PAL)));
    av_call(&mut rt, PAL, "DamageActorValue", "Health", 1000.0);
    assert!(rt.is_dead(gid(PAL)));
    assert_eq!(av(&mut rt, PAL, "Health"), 0.0, "never below 0");
    // The guard is protected: only the player kills it.
    let player = rt.player();
    let hit = |attacker, damage| Hit {
        target: gid(GUARD),
        attacker: Some(attacker),
        source: None,
        damage,
        power: false,
        blocked: false,
    };
    assert_eq!(rt.hit(hit(gid(PAL), 1000.0)), HitOutcome::BleedingOut);
    assert!(!rt.is_dead(gid(GUARD)));
    assert!(rt.is_bleeding_out(gid(GUARD)));
    // Down, it gets back `fBleedoutRecover` (5%) of its health a second
    // and stands at its class's bleedout default, here (no class) at
    // `fBleedoutDefault` (15%), once it has been down `fBleedoutMin` (5 s).
    rt.regenerate(1.0);
    assert!(rt.is_bleeding_out(gid(GUARD)), "5% back");
    rt.regenerate(2.1);
    assert!(rt.is_bleeding_out(gid(GUARD)), "15.5% back, down 3.1 s");
    rt.regenerate(2.0);
    assert!(!rt.is_bleeding_out(gid(GUARD)), "down 5.1 s");
    // The player's hits kill it.
    rt.restore_actor_value(gid(GUARD), "Health", 1000.0);
    let left = f32::from(GUARD_HEALTH) - 30.0;
    assert_eq!(rt.hit(hit(player, 30.0)), HitOutcome::Damaged(left));
    assert_eq!(rt.hit(hit(player, 1000.0)), HitOutcome::Killed);
    assert!(rt.is_dead(gid(GUARD)));
    assert_eq!(rt.hit(hit(player, 1.0)), HitOutcome::Ignored);
    // Resurrect brings it back at full health.
    call(&mut rt, obj(GUARD, "Actor"), "Resurrect", vec![]);
    assert!(!rt.is_dead(gid(GUARD)));
    assert_eq!(av(&mut rt, GUARD, "Health"), f32::from(GUARD_HEALTH));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// A script's `Kill` downs an essential actor as health at 0 does;
/// `SetNoBleedoutRecovery` holds it down until cleared.
#[test]
fn kill_downs_the_essential_and_scripts_can_hold_it_down() {
    let (mut rt, log) = booted();
    let hero = || obj(HERO, "Actor");
    assert!(!flag(call(&mut rt, hero(), "IsBleedingOut", vec![])));
    call(&mut rt, hero(), "Kill", vec![Value::None]);
    assert!(!rt.is_dead(gid(HERO)));
    assert!(flag(call(&mut rt, hero(), "IsBleedingOut", vec![])));
    assert_eq!(av(&mut rt, HERO, "Health"), 0.0, "down at 0 health");
    call(
        &mut rt,
        hero(),
        "SetNoBleedoutRecovery",
        vec![Value::Bool(true)],
    );
    assert!(flag(call(&mut rt, hero(), "GetNoBleedoutRecovery", vec![])));
    for _ in 0..30 {
        rt.regenerate(1.0);
    }
    assert!(rt.is_bleeding_out(gid(HERO)), "held down");
    assert_eq!(av(&mut rt, HERO, "Health"), 0.0, "and not healing");
    call(
        &mut rt,
        hero(),
        "SetNoBleedoutRecovery",
        vec![Value::Bool(false)],
    );
    for _ in 0..6 {
        rt.regenerate(1.0);
    }
    assert!(!rt.is_bleeding_out(gid(HERO)), "up again");
    // The dead do not go down.
    call(&mut rt, obj(PAL, "Actor"), "Kill", vec![Value::None]);
    assert!(rt.is_dead(gid(PAL)));
    assert!(!rt.is_bleeding_out(gid(PAL)));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// An essential actor gets up with a third of its health back, and out
/// of combat it then heals five times as fast as its `HealRate` says
/// (`fEssentialHealthPercentReGain`, `fEssentialNonCombatHealRateBonus`);
/// in combat it does not heal (an NPC), and a protected actor never gets
/// the bonus. It used to stay at the quarter it got up with.
#[test]
fn an_essential_actor_up_from_bleedout_heals_fast_out_of_combat() {
    let (mut rt, log) = booted();
    let hero = gid(HERO);
    let player = rt.player();
    av_call(&mut rt, HERO, "SetActorValue", "HealRate", 1.0);
    av_call(&mut rt, GUARD, "SetActorValue", "HealRate", 1.0);
    call(&mut rt, obj(HERO, "Actor"), "Kill", vec![Value::None]);
    assert!(rt.is_bleeding_out(hero));
    let max = rt.actor_value_max(hero, "Health").expect("max");
    let mut seconds = 0;
    while rt.is_bleeding_out(hero) {
        rt.regenerate(0.5);
        seconds += 1;
        assert!(seconds < 60, "never got up");
    }
    // Not at the 15% of a class's default: a third, down at least 5 s.
    let up = rt.actor_value(hero, "Health").expect("health");
    assert!(up >= 0.3 * max - 1e-3, "{up} of {max}");
    // In combat it does not heal.
    rt.set_combat_target(hero, Some(player));
    rt.regenerate(1.0);
    assert_eq!(rt.actor_value(hero, "Health"), Some(up));
    // Out of it: 1% of the maximum a second, five times over.
    rt.set_combat_target(hero, None);
    rt.regenerate(1.0);
    let gained = rt.actor_value(hero, "Health").expect("health") - up;
    assert!((gained - max * 0.01 * 5.0).abs() < 1e-3, "{gained}");
    // A protected actor heals at its own rate.
    rt.damage_actor_value(gid(GUARD), "Health", 50.0);
    let hurt = rt.actor_value(gid(GUARD), "Health").expect("health");
    let guard_max = rt.actor_value_max(gid(GUARD), "Health").expect("max");
    rt.regenerate(1.0);
    let gained = rt.actor_value(gid(GUARD), "Health").expect("health") - hurt;
    assert!((gained - guard_max * 0.01).abs() < 1e-3, "{gained}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// `ActorBase.SetEssential` and `SetProtected` exclude each other, and
/// `IsEssential`/`IsProtected` read what scripts set.
#[test]
fn essential_and_protected_overrides_exclude_each_other() {
    let (mut rt, log) = booted();
    let base = |rt: &mut Runtime, l| call(rt, obj(l, "Actor"), "GetBaseObject", vec![]);
    let guard_base = base(&mut rt, GUARD);
    let Value::Object(gb) = guard_base else {
        panic!("no base: {guard_base:?}");
    };
    let gb = ObjRef::new(gb.handle, "ActorBase");
    let is = |rt: &mut Runtime, f: &str| flag(call(rt, gb.clone(), f, vec![]));
    assert!(is(&mut rt, "IsProtected"), "the guard's ACBS flag");
    assert!(!is(&mut rt, "IsEssential"));
    // Essential clears protected.
    call(&mut rt, gb.clone(), "SetEssential", vec![Value::Bool(true)]);
    assert!(is(&mut rt, "IsEssential"));
    assert!(!is(&mut rt, "IsProtected"));
    assert!(flag(call(
        &mut rt,
        obj(GUARD, "Actor"),
        "IsEssential",
        vec![]
    )));
    call(&mut rt, gb.clone(), "SetProtected", vec![Value::Bool(true)]);
    assert!(is(&mut rt, "IsProtected"));
    assert!(!is(&mut rt, "IsEssential"));
    call(
        &mut rt,
        gb.clone(),
        "SetProtected",
        vec![Value::Bool(false)],
    );
    assert!(!is(&mut rt, "IsProtected"));
    // Neither: the player is no longer needed to kill it.
    call(&mut rt, obj(GUARD, "Actor"), "Kill", vec![Value::None]);
    assert!(rt.is_dead(gid(GUARD)));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// `Game.QueryStat` and `IncrementStat`: any case, 0 when never counted.
#[test]
fn misc_stats_count_by_name() {
    let (mut rt, log) = booted();
    let q =
        |rt: &mut Runtime, n: &str| int(call_static(rt, "Game", "QueryStat", vec![Value::from(n)]));
    assert_eq!(q(&mut rt, "People Killed"), 0);
    call_static(
        &mut rt,
        "Game",
        "IncrementStat",
        vec![Value::from("People Killed"), Value::Int(1)],
    );
    call_static(
        &mut rt,
        "Game",
        "IncrementStat",
        vec![Value::from("people killed"), Value::Int(2)],
    );
    assert_eq!(q(&mut rt, "PEOPLE KILLED"), 3);
    assert_eq!(rt.query_stat("People Killed"), 3);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn in_combat_npcs_regenerate_no_health_and_less_stamina() {
    let (mut rt, log) = booted();
    let player = rt.player();
    for who in [gid(GUARD), player] {
        rt.damage_actor_value(who, "Health", 50.0);
        rt.damage_actor_value(who, "Stamina", 50.0);
    }
    av_call(&mut rt, GUARD, "SetActorValue", "HealRate", 1.0);
    av_call(&mut rt, GUARD, "SetActorValue", "StaminaRate", 10.0);
    rt.set_combat_target(gid(GUARD), Some(player));
    rt.set_combat_target(player, Some(gid(GUARD)));
    let hp = rt.actor_value(gid(GUARD), "Health");
    let player_hp = rt.actor_value(player, "Health").expect("player");
    let st = rt.actor_value(gid(GUARD), "Stamina").expect("stamina");
    rt.regenerate(1.0);
    // `fCombatHealthRegenRateMult` is 0 in vanilla (and by default).
    assert_eq!(rt.actor_value(gid(GUARD), "Health"), hp);
    // `fCombatStaminaRegenRateMult` 0.35: 10% of the maximum × 0.35.
    let max = rt.actor_value_max(gid(GUARD), "Stamina").expect("max");
    let gained = rt.actor_value(gid(GUARD), "Stamina").expect("stamina") - st;
    assert!((gained - max * 0.1 * 0.35).abs() < 1e-3, "{gained}");
    // The player's own `CombatHealthRegenMult` (0.7) still lets it heal.
    assert_eq!(
        rt.actor_value(player, "Health"),
        Some(player_hp),
        "no rate yet"
    );
    call(
        &mut rt,
        ObjRef::new(form_handle(player), "Actor"),
        "SetActorValue",
        vec![Value::from("HealRate"), Value::Float(1.0)],
    );
    rt.regenerate(1.0);
    let healed = rt.actor_value(player, "Health").expect("player") - player_hp;
    assert!((healed - 100.0 * 0.01 * 0.7).abs() < 1e-3, "{healed}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn combat_state_follows_the_ai_and_scripts_request_combat() {
    let (mut rt, log) = booted();
    let guard = || obj(GUARD, "Actor");
    assert!(!flag(call(&mut rt, guard(), "IsInCombat", vec![])));
    assert_eq!(int(call(&mut rt, guard(), "GetCombatState", vec![])), 0);
    call(&mut rt, guard(), "StartCombat", vec![val(PAL, "Actor")]);
    call(&mut rt, guard(), "StopCombat", vec![]);
    assert_eq!(
        rt.take_combat_requests(),
        [(gid(GUARD), Some(gid(PAL))), (gid(GUARD), None)]
    );
    assert!(rt.take_combat_requests().is_empty());
    // The AI says who fights whom.
    assert!(rt.set_combat_target(gid(GUARD), Some(gid(PAL))));
    assert!(!rt.set_combat_target(gid(GUARD), Some(gid(PAL))));
    assert_eq!(rt.attackers_of(gid(PAL)), [gid(GUARD)]);
    assert!(rt.attackers_of(gid(GUARD)).is_empty());
    assert!(flag(call(&mut rt, guard(), "IsInCombat", vec![])));
    assert_eq!(int(call(&mut rt, guard(), "GetCombatState", vec![])), 1);
    let t = call(&mut rt, guard(), "GetCombatTarget", vec![]);
    assert!(matches!(t, Value::Object(o) if o.handle == form_handle(gid(PAL))));
    // Dying ends combat.
    let player = rt.player();
    assert!(rt.kill(gid(GUARD), Some(player)));
    assert_eq!(rt.combat_target(gid(GUARD)), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn every_implemented_native_is_bound() {
    let (rt, _log) = common::social::runtime();
    for (class, name) in IMPLEMENTED {
        assert!(rt.vm().is_native_bound(class, name), "{class}.{name}");
    }
    let mut seen = std::collections::HashSet::new();
    assert!(IMPLEMENTED.iter().all(|n| seen.insert(*n)), "duplicates");
}

#[test]
fn current_package_follows_the_ai_and_evaluate_package_is_queued() {
    let (mut rt, log) = booted();
    let actor = |l| obj(l, "Actor");
    let current = |rt: &mut Runtime| call(rt, actor(GUARD), "GetCurrentPackage", vec![]);
    assert!(matches!(current(&mut rt), Value::None));
    rt.package_changed(gid(GUARD), None, Some(gid(SPELL)));
    let v = current(&mut rt);
    assert!(
        matches!(&v, Value::Object(o) if o.handle == form_handle(gid(SPELL))),
        "{v:?} {}",
        log.text()
    );
    rt.package_changed(gid(GUARD), Some(gid(SPELL)), None);
    assert!(matches!(current(&mut rt), Value::None));
    call(&mut rt, actor(GUARD), "EvaluatePackage", vec![]);
    call(&mut rt, actor(PAL), "EvaluatePackage", vec![]);
    call(&mut rt, actor(GUARD), "EvaluatePackage", vec![]);
    assert_eq!(rt.take_package_evaluations(), [gid(GUARD), gid(PAL)]);
    assert!(rt.take_package_evaluations().is_empty());
    assert!(rt.conditions_pass(gid(GUARD), &[]));
    // An actor that leaves the loaded cells is forgotten.
    rt.package_changed(gid(GUARD), None, Some(gid(SPELL)));
    rt.package_changed(gid(PAL), None, Some(gid(SPELL)));
    call(&mut rt, actor(GUARD), "EvaluatePackage", vec![]);
    call(&mut rt, actor(PAL), "EvaluatePackage", vec![]);
    rt.forget_actor_packages(&[gid(GUARD)]);
    assert!(matches!(current(&mut rt), Value::None));
    assert!(matches!(
        call(&mut rt, actor(PAL), "GetCurrentPackage", vec![]),
        Value::Object(_)
    ));
    assert_eq!(rt.take_package_evaluations(), [gid(PAL)]);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// `KillEssential` is a script function of `Actor.psc`, not a native: the
/// runtime does not bind it, and the test library declares its body.
#[test]
fn kill_essential_is_not_native() {
    assert!(!IMPLEMENTED.contains(&("Actor", "KillEssential")));
    assert!(IMPLEMENTED.contains(&("ActorBase", "IsUnique")));
    assert!(IMPLEMENTED.contains(&("ActorBase", "SetEssential")));
    let actor = library()
        .into_iter()
        .find(|s| s.name() == "Actor")
        .expect("Actor");
    let pex = sky_pex::Pex::parse(&actor.build()).expect("pex");
    let f = pex
        .objects
        .iter()
        .flat_map(|o| o.states.iter())
        .flat_map(|st| st.functions.iter())
        .find(|f| {
            pex.string(f.name)
                .is_some_and(|n| n.eq_ignore_ascii_case("KillEssential"))
        })
        .expect("declared");
    assert!(!f.function.is_native());
}

#[test]
fn a_deferred_kill_dies_when_it_ends() {
    let (mut rt, _log) = booted();
    let guard = || obj(GUARD, "Actor");
    let player = rt.player();
    call(&mut rt, guard(), "StartDeferredKill", vec![]);
    rt.damage_health(gid(GUARD), Some(player), 1e30);
    rt.script_kill(gid(GUARD));
    assert!(!rt.is_bleeding_out(gid(GUARD)));
    assert!(!rt.kill(gid(GUARD), Some(player)));
    assert!(!rt.is_dead(gid(GUARD)));
    assert!(rt.actor_value(gid(GUARD), "health") <= Some(0.0));
    // Nothing heals a death that waits, and a save holds it.
    rt.regenerate(30.0);
    assert!(rt.actor_value(gid(GUARD), "health") <= Some(0.0));
    let held = rt.snapshot().deferred_kills;
    assert_eq!(held.len(), 1);
    assert!(held[0].died && held[0].killer == Some(player));
    call(&mut rt, guard(), "EndDeferredKill", vec![]);
    assert!(rt.is_dead(gid(GUARD)));
    assert!(rt.snapshot().deferred_kills.is_empty());
}
