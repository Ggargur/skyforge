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
const QUEST: u32 = 0xD00;
const TRIGGER: u32 = 0xA01;
const HORSE: u32 = 0xA02;

/// A `PACK` with a fragment for each of `flags` (begin, end, change).
fn package(flags: u8, quest: u32) -> Vec<u8> {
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
    let quest = sub(b"QNAM", &quest.to_le_bytes());
    [sub(b"EDID", &zstr("Ride")), sub(b"VMAD", &d), quest].concat()
}

/// A trigger box of an activator whose interaction keyword is
/// `PlayerKeyword` (`Skyrim.esm`, `0x99306`), around the origin.
const PLAYER_BOX: u32 = 0xA03;

fn player_box() -> (Vec<u8>, Vec<u8>) {
    let acti = 0x803u32;
    let knam = sub(b"KNAM", &0x9_9306u32.to_le_bytes());
    let base = record(
        b"ACTI",
        0,
        acti,
        &[sub(b"EDID", &zstr("Fire")), knam].concat(),
    );
    let mut xprm: Vec<u8> = [100.0f32; 3].iter().flat_map(|v| v.to_le_bytes()).collect();
    xprm.extend([0u8; 16]);
    xprm.extend(1u32.to_le_bytes());
    let at = [0.0f32; 6].map(f32::to_le_bytes).concat();
    let body = [
        sub(b"VMAD", &vmad(&[("Volume", vec![])])),
        sub(b"NAME", &acti.to_le_bytes()),
        sub(b"XPRM", &xprm),
        sub(b"DATA", &at),
    ];
    (base, record(b"REFR", 0x400, PLAYER_BOX, &body.concat()))
}

fn world(flags: u8) -> Arc<World<'static>> {
    let mut f = tes4(1, 0, &[], None);
    let (acti, player_box) = player_box();
    f.extend(group(*b"ACTI", 0, &acti));
    let base = sub(b"EDID", &zstr("Thing"));
    f.extend(group(*b"STAT", 0, &record(b"STAT", 0, BASE, &base)));
    let quest = [sub(b"EDID", &zstr("RideQuest")), sub(b"DNAM", &dnam(0))].concat();
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    f.extend(group(
        *b"PACK",
        0,
        &record(b"PACK", 0, PACK, &package(flags, QUEST)),
    ));
    let refs = [(TRIGGER, "Volume"), (HORSE, "Horse")]
        .map(|(id, script)| {
            let vm = Some(vmad(&[(script, vec![])]));
            placed(b"REFR", id, 0x400, BASE, [0.0; 3], None, vm)
        })
        .concat();
    let refs = [refs, player_box].concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    world_of(vec![("Ride.esm", f)])
}

fn runtime(flags: u8) -> Runtime {
    let mut scripts = library();
    let owner = nat("Quest", &[]);
    scripts.push(
        Script::new("Package")
            .extends("Form")
            .func("", "GetOwningQuest", owner),
    );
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
    // Each fragment traces its name; the end one also starts the quest of
    // its package, as the fragments of the ride do.
    let fragments = handler(
        Script::new("PF_Ride").extends("Package"),
        &["Fragment_0", "Fragment_2"],
        "ObjectReference",
    );
    let end = format!(
        "{}\nCallMethod GetOwningQuest self ::Quest\nCallMethod Start ::Quest ::Done",
        trace("Fragment_1")
    );
    let end = event(&end).params(&[("a", "ObjectReference")]).locals(&[
        ("::NoneVar", "None"),
        ("::Quest", "Quest"),
        ("::Done", "Bool"),
    ]);
    scripts.push(fragments.func("", "Fragment_1", end));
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
    assert!(!rt.quest(gid(QUEST)).is_some_and(|q| q.running));
    let step = |rt: &mut Runtime, phase| {
        rt.package_event(horse, phase, pack);
        traces(rt)
    };
    assert_eq!(
        step(&mut rt, PackagePhase::Begin),
        ["Fragment_0", "OnPackageStart"]
    );
    assert_eq!(
        step(&mut rt, PackagePhase::End),
        ["Fragment_1", "OnPackageEnd"]
    );
    assert_eq!(
        step(&mut rt, PackagePhase::Change),
        ["Fragment_2", "OnPackageChange"]
    );

    assert!(rt.quest(gid(QUEST)).is_some_and(|q| q.running));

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
    // `OnTrigger` again while it stays, about twice a second (CK wiki
    // "OnTrigger - ObjectReference").
    assert_eq!(rt.tick_triggers(0.25), 0);
    rt.tick_triggers(0.25);
    assert_eq!(traces(&mut rt), ["OnTrigger"]);

    let snap = rt.snapshot();
    let mut loaded = runtime(0);
    loaded.restore(&snap);
    loaded.send_trigger(trigger, true, horse);
    assert!(traces(&mut loaded).is_empty(), "it was inside already");
    loaded.send_trigger(trigger, false, horse);
    assert_eq!(traces(&mut loaded), ["OnTriggerLeave"]);
    assert!(loaded.snapshot().triggers.inside.is_empty());
    // One never told it entered has nothing to leave.
    assert_eq!(loaded.send_trigger(trigger, false, horse), 0);
    assert!(traces(&mut loaded).is_empty());
}

/// `Survival_HeatSourceTriggerScript.psc`: "Player filtered by Interaction
/// Keyword on Activator". Its script takes whoever enters for the player.
#[test]
fn a_box_of_an_activator_with_the_player_keyword_takes_only_the_player() {
    let mut rt = runtime(7);
    let (trigger, horse, player) = (gid(PLAYER_BOX), gid(HORSE), rt.player());
    rt.reference_loaded(trigger);
    assert_eq!(rt.send_trigger(trigger, true, Some(horse)), 0);
    assert!(rt.send_trigger(trigger, true, Some(player)) > 0);
    // Any other trigger takes anyone.
    rt.reference_loaded(gid(TRIGGER));
    assert!(rt.send_trigger(gid(TRIGGER), true, Some(horse)) > 0);
}

#[test]
fn a_save_keeps_a_moved_trigger_box_loose_where_it_stands() {
    let mut rt = runtime(7);
    let (trigger, volume) = (gid(PLAYER_BOX), gid(TRIGGER));
    // A box and a plain object: only the box is shown where it was taken.
    for id in [trigger, volume] {
        assert!(rt.set_reference_placement(id, [50.0, 0.0, 0.0], [0.0; 3]));
    }
    // The host's own moves are not looked for.
    assert!(rt.loose_items().is_empty());
    let mut loaded = runtime(7);
    loaded.restore(&rt.snapshot());
    let loose: Vec<_> = loaded.loose_items().iter().map(|i| i.id).collect();
    assert_eq!(loose, [trigger]);
    assert!(loaded.loose_item(volume).is_none());
    // Put back where its record has it, it is in its own cell: the host
    // takes it out of the one it was moved to by this.
    assert!(loaded.set_reference_placement(trigger, [0.0; 3], [0.0; 3]));
    assert_eq!(loaded.loose_item(trigger).map(|l| l.cell), Some(gid(0x900)));
}
