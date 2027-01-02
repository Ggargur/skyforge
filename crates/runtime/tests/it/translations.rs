//! `TranslateTo`: arrival on time, its events once, over a save.

use std::sync::Arc;
use std::time::Duration;

use crate::common::{self, *};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Message, ModelNode, Runtime, form_handle};

fn flyer() -> Runtime {
    let lever = Script::new("LeverScript")
        .extends("ObjectReference")
        .func("", "OnTranslationAlmostComplete", event(&trace("nearly")))
        .func("", "OnTranslationComplete", event(&trace("there")))
        .func("", "OnTranslationFailed", event(&trace("failed")));
    let mut src = MemorySource::default();
    for s in library()
        .iter()
        .chain(game_scripts().iter())
        .chain([&lever])
    {
        src.insert(s.name(), s.build());
    }
    Runtime::new(common::world(), src, MemoryLog::default())
}

/// Seconds pass a tenth at a time.
fn pass(rt: &mut Runtime, tenths: u32) {
    for _ in 0..tenths {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(1_000_000);
    }
}

#[test]
fn a_translation_arrives_on_time_over_a_save_and_says_so_once() {
    let mut rt = flyer();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let made = rt
        .place_at(gid(LEVER_BASE), gid(MARKER), 1)
        .expect("placed");
    rt.reference_loaded(made);
    rt.run_ops(1_000_000);
    let from = rt.position(made).expect("placed");
    // 300 units at 100 a second, turning a quarter on the way.
    let args = [
        from[0] + 300.0,
        from[1],
        from[2],
        0.0,
        0.0,
        90.0,
        100.0,
        0.0,
    ];
    let lever = ObjRef::new(form_handle(made), "ObjectReference");
    call(
        &mut rt,
        lever,
        "TranslateTo",
        args.map(Value::Float).to_vec(),
    );
    pass(&mut rt, 15);
    let half = rt.position(made).expect("placed");
    assert!((half[0] - from[0] - 150.0).abs() < 1.0, "{half:?}");

    let save = rt.snapshot();
    let mut told = traces(&mut rt);
    let mut rt = flyer();
    rt.restore(&save);
    rt.reference_loaded(made);
    pass(&mut rt, 14);
    assert!(rt.translation(made).is_some(), "arrived too early");
    pass(&mut rt, 20);
    assert!(rt.translation(made).is_none());
    assert_eq!(rt.position(made), Some([args[0], args[1], args[2]]));
    told.extend(traces(&mut rt));
    let total = |what| told.iter().filter(|t| *t == what).count();
    assert_eq!(
        (total("nearly"), total("there"), total("failed")),
        (1, 1, 0),
        "{told:?}"
    );
}

#[test]
fn a_node_of_a_plant_placed_larger_lies_further_out() {
    const PLANT: u32 = 0x800;
    const PLACED: u32 = 0x900;
    const MOTH: u32 = 0x901;
    let mut plant = sub(b"EDID", &zstr("Plant"));
    plant.extend(sub(b"MODL", &zstr("plant.nif")));
    let mut f = tes4(0x1, 0, &[], None);
    f.extend(group(*b"ACTI", 0, &record(b"ACTI", 0, PLANT, &plant)));
    let mut refs = Vec::new();
    for (id, scale) in [(PLACED, 2.0f32), (MOTH, 1.0)] {
        let mut b = sub(b"NAME", &PLANT.to_le_bytes());
        b.extend(sub(b"XSCL", &scale.to_le_bytes()));
        b.extend(sub(b"DATA", &[0; 24]));
        refs.extend(record(b"REFR", 0x400, id, &b));
    }
    let label = 0x700u32.to_le_bytes();
    let mut cell = record(b"CELL", 0, 0x700, &sub(b"EDID", &zstr("Meadow")));
    cell.extend(group(label, 6, &group(label, 8, &refs)));
    let block = group(0i32.to_le_bytes(), 3, &cell);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    let mut src = MemorySource::default();
    for s in library() {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Meadow.esm", f)]);
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.set_node_source(Arc::new(|_: &str| {
        vec![ModelNode {
            name: "Landing".into(),
            position: [0.0, 5.0, 30.0],
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        }]
    }));
    let object = |id| ObjRef::new(form_handle(gid(id)), "ObjectReference");
    let args = vec![
        Value::Object(object(PLACED)),
        Value::String("Landing".into()),
    ];
    call(&mut rt, object(MOTH), "MoveToNode", args);
    assert_eq!(rt.position(gid(MOTH)), Some([0.0, 10.0, 60.0]));
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    (rt.take_messages().into_iter())
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}
