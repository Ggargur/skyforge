//! Trigger volumes with any occupant, and the fragments of packages.

use std::sync::Arc;

use crate::common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::{Message, PackagePhase, Runtime};
use sky_world::World;

const BASE: u32 = 0x802;
const PACK: u32 = 0x820;
const TRIGGER: u32 = 0xA01;
const HORSE: u32 = 0xA02;

/// A `PACK` with a fragment for each of `flags` (begin, end, change).
fn package(flags: u8) -> Vec<u8> {
    let w = |s: &str| [&(s.len() as u16).to_le_bytes(), s.as_bytes()].concat();
    let mut d = vmad(&[("PF_Ride", vec![])]);
    d.extend([2, flags]);
    d.extend(w("PF_Ride"));
    for i in 0..3 {
        if flags & (1 << i) != 0 {
            d.push(1);
            d.extend(w("PF_Ride"));
            d.extend(w(&format!("Fragment_{i}")));
        }
    }
    [sub(b"EDID", &zstr("Ride")), sub(b"VMAD", &d)].concat()
}

fn world(flags: u8) -> Arc<World<'static>> {
    let mut f = tes4(1, 0, &[], None);
    let base = sub(b"EDID", &zstr("Thing"));
    f.extend(group(*b"STAT", 0, &record(b"STAT", 0, BASE, &base)));
    f.extend(group(
        *b"PACK",
        0,
        &record(b"PACK", 0, PACK, &package(flags)),
    ));
    let refs = [(TRIGGER, "Volume"), (HORSE, "Horse")]
        .map(|(id, script)| {
            let vm = Some(vmad(&[(script, vec![])]));
            placed(b"REFR", id, 0x400, BASE, [0.0; 3], None, vm)
        })
        .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    world_of(vec![("Ride.esm", f)])
}

fn runtime(flags: u8) -> Runtime {
    let mut scripts = library();
    scripts.push(Script::new("Package").extends("Form"));
    let handler = |mut s: Script, names: &[&str], param: &str| {
        for n in names {
            let f = event(&trace(n)).params(&[("a", param)]);
            s = s.func("", n, f);
        }
        s
    };
    scripts.push(handler(
        Script::new("Volume").extends("ObjectReference"),
        &["OnTriggerEnter", "OnTrigger", "OnTriggerLeave"],
        "ObjectReference",
    ));
    scripts.push(handler(
        Script::new("Horse").extends("ObjectReference"),
        &["OnPackageStart", "OnPackageEnd", "OnPackageChange"],
        "Form",
    ));
    scripts.push(handler(
        Script::new("PF_Ride").extends("Package"),
        &["Fragment_0", "Fragment_1", "Fragment_2"],
        "ObjectReference",
    ));
    let mut src = MemorySource::default();
    for s in &scripts {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world(flags), src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.reference_loaded(gid(TRIGGER));
    rt.reference_loaded(gid(HORSE));
    rt.run_ops(100_000);
    rt.take_messages();
    rt
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(100_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn a_package_runs_its_fragment_and_then_the_event_at_each_step() {
    let mut rt = runtime(7);
    let (horse, pack) = (gid(HORSE), gid(PACK));
    let mut step = |phase| {
        rt.package_event(horse, phase, pack);
        traces(&mut rt)
    };
    assert_eq!(step(PackagePhase::Begin), ["Fragment_0", "OnPackageStart"]);
    assert_eq!(step(PackagePhase::End), ["Fragment_1", "OnPackageEnd"]);
    assert_eq!(
        step(PackagePhase::Change),
        ["Fragment_2", "OnPackageChange"]
    );

    // Only the flags set have a fragment, in bit order.
    let mut rt = runtime(2);
    rt.package_event(horse, PackagePhase::Begin, pack);
    rt.package_event(horse, PackagePhase::End, pack);
    assert_eq!(
        traces(&mut rt),
        ["OnPackageStart", "Fragment_1", "OnPackageEnd"]
    );
}

#[test]
fn an_actor_in_a_trigger_is_counted_and_a_save_keeps_it_inside() {
    let mut rt = runtime(0);
    let (trigger, horse) = (gid(TRIGGER), Some(gid(HORSE)));
    rt.send_trigger(trigger, true, horse);
    assert_eq!(traces(&mut rt), ["OnTriggerEnter", "OnTrigger"]);
    assert_eq!(rt.snapshot().triggers.inside, [(trigger, gid(HORSE))]);
    // `OnTrigger` again while it stays, not sooner than its time.
    assert_eq!(rt.tick_triggers(0.5), 0);
    rt.tick_triggers(0.5);
    assert_eq!(traces(&mut rt), ["OnTrigger"]);

    let snap = rt.snapshot();
    let mut loaded = runtime(0);
    loaded.restore(&snap);
    loaded.send_trigger(trigger, true, horse);
    assert!(traces(&mut loaded).is_empty(), "it was inside already");
    loaded.send_trigger(trigger, false, horse);
    assert_eq!(traces(&mut loaded), ["OnTriggerLeave"]);
    assert!(loaded.snapshot().triggers.inside.is_empty());
}
