//! A load order past 128 plugins: FormIDs with a top byte of 0x80 or more
//! are negative as Papyrus ints and as signed `CTDA`/VMAD fields.
use crate::common;

use std::sync::Arc;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::quest::QuestDef;
use sky_runtime::scripts::PropValue;
use sky_runtime::{form_handle, summarize_log};
use sky_world::World;

/// 129 empty plugins (the last has a `KYWD` `00000800`), then `Test.esm` at
/// load-order position 129 (`0x81`), then `Many.esp` at 130, mastered on
/// all of them: a form of the 129th plugin is raw `80000800` there, and
/// `Test.esm`'s vanilla-style FormID has a top byte of `0x81`.
fn many_plugins_world() -> Arc<World<'static>> {
    let names: Vec<String> = (0..129).map(|i| format!("Filler{i:03}.esm")).collect();
    let mut files: Vec<(&str, Vec<u8>)> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let mut f = tes4(1, 0, &[], None);
        if i == 128 {
            f.extend(group(
                *b"KYWD",
                0,
                &record(b"KYWD", 0, 0x800, &sub(b"EDID", &zstr("HighKeyword"))),
            ));
        }
        files.push((n.as_str(), f));
    }
    files.push(("Test.esm", plugin()));
    let mut masters: Vec<&str> = names.iter().map(String::as_str).collect();
    masters.push("Test.esm");
    let mut many = tes4(0, 0, &masters, None);
    let q = [
        sub(b"EDID", &zstr("ManyQuest")),
        sub(
            b"VMAD",
            &vmad(&[(
                "ManyScript",
                vec![
                    ("Marker", P::Obj(0x8100_0A01, -1)),
                    ("Keyword", P::Obj(0x8000_0800, -1)),
                    ("Own", P::Obj(0x8200_0800, 0)),
                ],
            )]),
        ),
        sub(b"DNAM", &[0, 0, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ]
    .concat();
    many.extend(group(*b"QUST", 0, &record(b"QUST", 0, 0x8200_0800, &q)));
    files.push(("Many.esp", many));
    world_of(files)
}

#[test]
fn vmad_objects_past_the_128th_plugin_resolve() {
    let world = many_plugins_world();
    let marker = GlobalFormId::new(129, MARKER);
    let quest = GlobalFormId::new(130, 0x800);
    let def = QuestDef::load(&world, quest)
        .expect("decodes")
        .expect("is a quest");
    let props = &def.scripts[0].properties;
    assert_eq!(props[0].1, PropValue::Form(marker));
    assert_eq!(
        props[1].1,
        PropValue::Form(GlobalFormId::new(128, 0x800)),
        "raw 80000800 is the 129th master"
    );
    assert_eq!(props[2].1, PropValue::Alias { quest, id: 0 });
}

#[test]
fn form_ids_past_the_128th_plugin_are_negative_papyrus_ints() {
    let world = many_plugins_world();
    let marker = GlobalFormId::new(129, MARKER);
    let (mut rt, log) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    // Form.GetFormID is the vanilla-style id, negative from 0x80...
    let raw = 0x8100_0A01u32;
    let r = ObjRef::new(form_handle(marker), "ObjectReference");
    let id = call(&mut rt, r, "GetFormID", vec![]);
    assert!(
        matches!(id, Value::Int(i) if i == raw as i32 && i < 0),
        "{id:?}"
    );
    // ...and Game.GetForm takes it back.
    let back = call_static(&mut rt, "Game", "GetForm", vec![Value::Int(raw as i32)]);
    match back {
        Value::Object(o) => assert_eq!(o.handle, form_handle(marker)),
        other => panic!("{other:?}"),
    }
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}
