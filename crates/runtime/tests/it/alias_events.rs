//! Events sent to a reference also reach the scripts on the aliases that
//! hold it; location aliases do the same for locations.
use crate::common;

use std::sync::Arc;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle, summarize_log};
use sky_world::World;

const BASE: u32 = 0x802;
const LOC: u32 = 0x810;
const QUEST: u32 = 0xD00;
const WATCHED: u32 = 0xA01;
const PLAIN: u32 = 0xA02;

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, BASE, &sub(b"EDID", &zstr("Thing"))),
    ));
    f.extend(group(
        *b"LCTN",
        0,
        &record(b"LCTN", 0, LOC, &sub(b"EDID", &zstr("Place"))),
    ));
    let loc_alias = {
        let mut v = alias(4, "Place", b"ALFL", LOC);
        v[..4].copy_from_slice(b"ALLS");
        v
    };
    let quest = [
        sub(b"EDID", &zstr("WatchQuest")),
        sub(
            b"VMAD",
            &quest_vmad(
                &[],
                "QF_Watch",
                &[],
                QUEST,
                &[
                    (0, "AliasWatchA"),
                    (1, "AliasWatchB"),
                    (2, "AliasWatchC"),
                    (4, "LocWatch"),
                ],
            ),
        ),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        alias(0, "A", b"ALFR", WATCHED),
        alias(1, "B", b"ALFR", WATCHED),
        alias(2, "C", b"ALFR", PLAIN),
        loc_alias,
    ]
    .concat();
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    let refs = [
        placed(
            b"REFR",
            WATCHED,
            0x400,
            BASE,
            [0.0; 3],
            None,
            Some(vmad(&[("RefWatch", vec![])])),
        ),
        placed(b"REFR", PLAIN, 0x400, BASE, [0.0; 3], None, None),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

/// An event handler that traces `text`.
fn says(name: &str, params: &[(&str, &str)], text: &str) -> (String, Func) {
    (name.to_owned(), event(&trace(text)).params(params))
}

fn watcher(name: &str, parent: &str, label: &str) -> Script {
    let obj = [("a", "ObjectReference")];
    let mut s = Script::new(name).extends(parent);
    for (n, f) in [
        says("OnActivate", &obj, &format!("alias {label} activated")),
        says("OnUpdate", &[], &format!("alias {label} update")),
        says("OnPing", &[], &format!("alias {label} ping")),
        says("OnCellLoad", &[], &format!("alias {label} cell load")),
    ] {
        s = s.func("", &n, f);
    }
    s
}

fn runtime() -> (Runtime, MemoryLog) {
    let world = world_of(vec![("Watch.esm", plugin())]);
    runtime_in(world)
}

fn runtime_in(world: Arc<World<'static>>) -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    let mut scripts = library();
    scripts.push(Script::new("LocationAlias").extends("Alias"));
    let obj = [("a", "ObjectReference")];
    let (n, f) = says("OnActivate", &obj, "ref activated");
    let (u, g) = says("OnUpdate", &[], "ref update");
    let (p, h) = says("OnPing", &[], "ref ping");
    scripts.push(
        Script::new("RefWatch")
            .extends("ObjectReference")
            .func("", &n, f)
            .func("", &u, g)
            .func("", &p, h),
    );
    scripts.push(watcher("AliasWatchA", "ReferenceAlias", "A"));
    scripts.push(watcher("AliasWatchB", "ReferenceAlias", "B"));
    scripts.push(watcher("AliasWatchC", "ReferenceAlias", "C"));
    scripts.push(Script::new("LocWatch").extends("LocationAlias").func(
        "",
        "OnPing",
        event(&trace("location alias ping")),
    ));
    for s in &scripts {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    (rt, log)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn reference(local: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), "ObjectReference")
}

fn activate(rt: &mut Runtime, target: u32, activator: u32, default_only: bool) {
    call(
        rt,
        reference(target),
        "Activate",
        vec![
            Value::Object(reference(activator)),
            Value::Bool(default_only),
        ],
    );
}

#[test]
fn activate_reaches_the_ref_scripts_then_the_alias_scripts() {
    let (mut rt, log) = runtime();
    activate(&mut rt, WATCHED, PLAIN, false);
    // The reference's own scripts first, then its aliases in alias order
    // (A and B hold it, C holds another reference).
    assert_eq!(
        traces(&mut rt),
        ["ref activated", "alias A activated", "alias B activated"]
    );
    // The other reference has no scripts of its own; only alias C.
    activate(&mut rt, PLAIN, WATCHED, false);
    assert_eq!(traces(&mut rt), ["alias C activated"]);
    // Default processing only: no event for anyone.
    activate(&mut rt, WATCHED, PLAIN, true);
    assert!(traces(&mut rt).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn an_alias_that_no_longer_holds_the_ref_gets_nothing() {
    let (mut rt, _log) = runtime();
    let alias_a = match call(
        &mut rt,
        ObjRef::new(form_handle(gid(QUEST)), "Quest"),
        "GetAlias",
        vec![Value::Int(0)],
    ) {
        Value::Object(o) => o,
        other => panic!("{other:?}"),
    };
    call(&mut rt, alias_a.clone(), "Clear", vec![]);
    activate(&mut rt, WATCHED, PLAIN, false);
    assert_eq!(traces(&mut rt), ["ref activated", "alias B activated"]);
    // Filling it with the other reference moves its events there.
    call(
        &mut rt,
        alias_a,
        "ForceRefTo",
        vec![Value::Object(reference(PLAIN))],
    );
    activate(&mut rt, PLAIN, WATCHED, false);
    assert_eq!(traces(&mut rt), ["alias A activated", "alias C activated"]);
}

#[test]
fn other_events_sent_to_a_form_are_forwarded_too() {
    let (mut rt, _log) = runtime();
    let n = rt.send_event(gid(WATCHED), "OnPing", vec![]);
    assert_eq!(n, 3, "the ref script and two alias scripts");
    rt.run_ops(100_000);
    assert_eq!(
        traces(&mut rt),
        ["ref ping", "alias A ping", "alias B ping"]
    );
    // A location alias holds a location: its script gets the events of
    // that location.
    assert_eq!(rt.send_event(gid(LOC), "OnPing", vec![]), 1);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["location alias ping"]);
    // A form nobody holds or scripts reaches nothing.
    assert_eq!(rt.send_event(gid(BASE), "OnPing", vec![]), 0);
}

#[test]
fn oncellload_reaches_the_aliases_holding_the_reference() {
    let (mut rt, _log) = runtime();
    rt.reference_loaded(gid(PLAIN));
    assert_eq!(rt.reference_cell_loaded(gid(PLAIN)), 1);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["alias C cell load"]);
}

#[test]
fn updates_stay_with_the_script_that_registered() {
    let (mut rt, log) = runtime();
    let alias_b = match call(
        &mut rt,
        ObjRef::new(form_handle(gid(QUEST)), "Quest"),
        "GetAlias",
        vec![Value::Int(1)],
    ) {
        Value::Object(o) => ObjRef::new(o.handle, "AliasWatchB"),
        other => panic!("{other:?}"),
    };
    // The alias script registers: only that alias script gets OnUpdate,
    // not the reference it holds (nor its other alias).
    call(
        &mut rt,
        alias_b,
        "RegisterForSingleUpdate",
        vec![Value::Float(1.0)],
    );
    rt.advance_time(std::time::Duration::from_secs(2), false, 0.0);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["alias B update"]);
    // The reference's script registers: the aliases get nothing.
    call(
        &mut rt,
        ObjRef::new(form_handle(gid(WATCHED)), "RefWatch"),
        "RegisterForSingleUpdate",
        vec![Value::Float(1.0)],
    );
    rt.advance_time(std::time::Duration::from_secs(2), false, 0.0);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["ref update"]);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}
