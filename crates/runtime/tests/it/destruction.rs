//! Things that break: stages, events, natives and saves.
use crate::common;

use std::time::Duration;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::destruction::{MAX_WRECKS, ObjectHit};
use sky_runtime::{Message, Runtime, form_handle};

const WEB: u32 = 0x800;
const ORE: u32 = 0x801;
const FUSE: u32 = 0x802;
const PLAIN: u32 = 0x803;
/// The explosion the fuse's last stage sets off.
const BOOM: u32 = 0x804;
/// An actor with no script, and its reference.
const NOBODY: u32 = 0x805;
const HIM: u32 = 0x910;
/// The references of the four.
const REFS: u32 = 0x900;

/// (percent, model damage stage, flags, self damage, model, explosion)
type Stage = (u8, u8, u8, i32, Option<&'static str>, u32);

fn base(id: u32, health: i32, stages: &[Stage]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("Thing"));
    b.extend(sub(b"VMAD", &vmad(&[("Breaker", vec![])])));
    let mut head = health.to_le_bytes().to_vec();
    head.extend([stages.len() as u8, 0, 0, 0]);
    b.extend(sub(b"DEST", &head));
    for &(percent, stage, flags, own, model, explosion) in stages {
        let mut d = vec![percent, 0, stage, flags];
        d.extend(own.to_le_bytes());
        d.extend(explosion.to_le_bytes());
        d.extend([0; 8]);
        b.extend(sub(b"DSTD", &d));
        if let Some(m) = model {
            b.extend(sub(b"DMDL", &zstr(m)));
        }
        b.extend(sub(b"DSTF", &[]));
    }
    record(b"ACTI", 0, id, &b)
}

fn booted() -> Runtime {
    let mut f = tes4(0x1, 0, &[], None);
    let bases = [
        // As the web of the masters: health 10, capped at 99 percent.
        base(
            WEB,
            10,
            &[(99, 1, 1, 0, None, 0), (0, 2, 0, 0, Some("Gone.nif"), 0)],
        ),
        // As an ore vein: only the object itself gets through.
        base(ORE, 100, &[(50, 0, 9, 0, Some("Mined.nif"), 0)]),
        base(
            FUSE,
            100,
            &[(90, 1, 0, 20, None, 0), (50, 2, 2, 0, None, BOOM)],
        ),
        base(PLAIN, 0, &[]),
    ]
    .concat();
    f.extend(group(*b"ACTI", 0, &bases));
    let mut refs = Vec::new();
    for (i, id) in [WEB, ORE, FUSE, PLAIN].into_iter().enumerate() {
        let mut b = sub(b"NAME", &id.to_le_bytes());
        b.extend(sub(b"XSCL", &2.0f32.to_le_bytes()));
        b.extend(sub(b"DATA", &[0; 24]));
        refs.extend(record(b"REFR", 0x400, REFS + i as u32, &b));
    }
    let him = sub(b"EDID", &zstr("Nobody"));
    f.extend(group(*b"NPC_", 0, &record(b"NPC_", 0, NOBODY, &him)));
    let mut b = sub(b"NAME", &NOBODY.to_le_bytes());
    b.extend(sub(b"DATA", &[0; 24]));
    refs.extend(record(b"ACHR", 0x400, HIM, &b));
    let label = 0x700u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x700, &sub(b"EDID", &zstr("Webs")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));

    let said = |name: &str| {
        Func::new("None")
            .params(&[("a", "Int"), ("b", "Int")])
            .locals(&[("::NoneVar", "None"), ("s", "String"), ("t", "String")])
            .code(&format!(
                "Cast s a\nCast t b\nStrCat s \"{name} \" s\nStrCat s s \" \"\n\
                 StrCat s s t\nCallStatic Debug Trace ::NoneVar s 0"
            ))
    };
    let hit = Func::new("None")
        .params(&[
            ("a", "ObjectReference"),
            ("w", "Form"),
            ("p", "Projectile"),
            ("x", "Bool"),
            ("y", "Bool"),
            ("z", "Bool"),
            ("v", "Bool"),
        ])
        .locals(&[("::NoneVar", "None")])
        .code(&trace("hit"));
    // Holds what it is given as an `ObjectReference` and casts it back.
    let probe = Func::new("None")
        .params(&[("r", "ObjectReference")])
        .locals(&[("::NoneVar", "None"), ("a", "Actor"), ("s", "String")])
        .code("Cast a r\nCast s a\nCallStatic Debug Trace ::NoneVar s 0");
    let breaker = Script::new("Breaker")
        .extends("ObjectReference")
        .func("", "OnDestructionStageChanged", said("stage"))
        .func("", "OnHit", hit)
        .func("", "Probe", probe);
    let mut src = MemorySource::default();
    for s in library().iter().chain([&breaker]) {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Webs.esm", f)]);
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    for i in 0..4 {
        rt.reference_loaded(gid(REFS + i));
    }
    rt.reference_loaded(gid(HIM));
    rt.run_ops(1_000_000);
    rt
}

/// The traces since the last call that begin with `start`.
fn traces(rt: &mut Runtime, start: &str) -> Vec<String> {
    rt.run_ops(1_000_000);
    (rt.take_messages().into_iter())
        .filter_map(|m| match m {
            Message::Trace { text, .. } if text.starts_with(start) => Some(text),
            _ => None,
        })
        .collect()
}

fn object(id: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), "ObjectReference")
}

fn blow(rt: &mut Runtime, id: u32, damage: f32) {
    let hit = ObjectHit {
        damage,
        ..Default::default()
    };
    rt.hit_object(gid(id), hit);
}

#[test]
fn a_capped_stage_takes_a_second_blow() {
    let mut rt = booted();
    let web = gid(REFS);
    assert_eq!(rt.destruction_stage(web), -1);
    // The one with no health too: its script has `OnHit`.
    assert_eq!(rt.breakables().len(), 4);
    assert_eq!(rt.breakables()[0].scale, 2.0);
    blow(&mut rt, REFS, 500.0);
    assert_eq!(rt.destruction_stage(web), 1);
    assert_eq!(rt.damaged_model(web), None);
    blow(&mut rt, REFS, 500.0);
    blow(&mut rt, REFS, 500.0);
    assert_eq!(rt.destruction_stage(web), 2);
    assert_eq!(rt.damaged_model(web).as_deref(), Some("Gone.nif"));
    let said = traces(&mut rt, "");
    let stages: Vec<_> = said.iter().filter(|s| s.starts_with("stage")).collect();
    assert_eq!(stages, ["stage 0 1", "stage 1 2"]);
    assert_eq!(said.iter().filter(|s| *s == "hit").count(), 3);
    assert!(rt.breakables().iter().all(|b| b.id != web));
}

#[test]
fn what_is_guarded_yields_to_the_scripts_damage_only() {
    let mut rt = booted();
    let ore = gid(REFS + 1);
    blow(&mut rt, REFS + 1, 1e30);
    assert_eq!(rt.destruction_stage(ore), -1);
    for bad in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
        call(
            &mut rt,
            object(REFS + 1),
            "DamageObject",
            vec![Value::Float(bad)],
        );
    }
    assert!(traces(&mut rt, "stage").is_empty());
    call(
        &mut rt,
        object(REFS + 1),
        "DamageObject",
        vec![Value::Float(50.0)],
    );
    let stage = call(
        &mut rt,
        object(REFS + 1),
        "GetCurrentDestructionStage",
        vec![],
    );
    assert_eq!(stage.to_int(), 0);
    assert_eq!(traces(&mut rt, "stage"), ["stage 0 0"]);
    call(&mut rt, object(REFS + 1), "ClearDestruction", vec![]);
    assert_eq!(rt.destruction_stage(ore), -1);
    assert_eq!(rt.damaged_model(ore), None);
    assert!(traces(&mut rt, "stage").is_empty(), "no event for it");
    rt.reference_unloaded(ore);
    call(
        &mut rt,
        object(REFS + 1),
        "DamageObject",
        vec![Value::Float(50.0)],
    );
    assert_eq!(rt.destruction_stage(ore), -1, "not loaded");
}

#[test]
fn a_stage_burns_on_until_the_next_and_a_save_keeps_it() {
    let mut rt = booted();
    let fuse = gid(REFS + 2);
    blow(&mut rt, REFS + 2, 10.0);
    let second = Duration::from_secs(1);
    rt.advance_time(second, true, 0.0);
    assert_eq!(rt.destruction_stage(fuse), 1, "not in a menu");
    rt.advance_time(second, false, 0.0);
    assert_eq!(traces(&mut rt, "stage"), ["stage 0 1"]);
    let snap = rt.snapshot();
    assert_eq!(snap.wrecks.len(), 1);
    assert_eq!(snap.wrecks[0].1.health, 70.0);

    let mut back = booted();
    back.restore(&snap);
    assert_eq!(back.destruction_stage(fuse), 1);
    assert!(traces(&mut back, "stage").is_empty(), "no event");
    for _ in 0..3 {
        back.advance_time(second, false, 0.0);
    }
    assert_eq!(back.destruction_stage(fuse), 2);
    assert!(back.is_disabled(fuse), "the stage disables");
    assert_eq!(traces(&mut back, "stage"), ["stage 1 2"]);
    call(&mut back, object(REFS + 2), "ClearDestruction", vec![]);
    assert!(!back.is_disabled(fuse), "enabled again");
}

#[test]
fn a_stages_explosion_goes_off_where_it_stands_and_names_who_caused_it() {
    let mut rt = booted();
    let fuse = object(REFS + 2);
    let him = Value::Object(ObjRef::new(form_handle(gid(HIM)), "Actor"));
    call(&mut rt, fuse.clone(), "SetActorCause", vec![him]);
    assert!(rt.take_blasts().is_empty());
    blow(&mut rt, REFS + 2, 100.0);
    blow(&mut rt, REFS + 2, 100.0);
    let blasts = rt.take_blasts();
    assert_eq!(blasts.len(), 1, "{blasts:?}");
    let blast = blasts[0];
    assert_eq!(blast.base, gid(BOOM));
    assert_eq!(Some(blast.position), rt.position(gid(REFS + 2)));
    assert_eq!(blast.cell, gid(0x700));
    assert_eq!(blast.cause, Some(gid(HIM)));
}

#[test]
fn a_full_list_of_causes_still_takes_another_for_one_of_them() {
    let mut rt = booted();
    let mut snap = rt.snapshot();
    let fuse = gid(REFS + 2);
    let others = (1..MAX_WRECKS as u64).map(|i| (GlobalFormId(1 << 40 | i), gid(HIM)));
    snap.causes = std::iter::once((fuse, gid(HIM))).chain(others).collect();
    rt.restore(&snap);
    let other = Value::Object(object(REFS));
    call(&mut rt, object(REFS + 2), "SetActorCause", vec![other]);
    let causes = rt.snapshot().causes;
    assert!(causes.contains(&(fuse, gid(REFS))), "replaced");
    assert_eq!(causes.len(), MAX_WRECKS);
}

#[test]
fn an_actor_with_no_script_casts_back_to_an_actor() {
    let mut rt = booted();
    let him = Value::Object(object(HIM));
    call(&mut rt, object(REFS), "Probe", vec![him]);
    let said = rt.take_messages();
    let none = |m: &Message| matches!(m, Message::Trace { text, .. } if text == "None");
    let trace = |m: &Message| matches!(m, Message::Trace { .. });
    assert!(said.iter().any(trace) && !said.iter().any(none), "{said:?}");
}
