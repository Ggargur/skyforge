//! Sound natives: scripts queue requests for the host; `PlayAndWait`
//! sleeps until the host reports the instance finished.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, SoundRequest, form_handle, papyrus_type, summarize_log};

const SOUND: u32 = 0x0100_0800;
const MUSIC: u32 = 0x0100_0801;
const CATEGORY: u32 = 0x0100_0802;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn sound_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let soun = [
        sub(b"EDID", &zstr("QSTWolfChest")),
        sub(b"SDSC", &0xEDDu32.to_le_bytes()),
    ]
    .concat();
    f.extend(group(*b"SOUN", 0, &record(b"SOUN", 0, SOUND, &soun)));
    f.extend(group(
        *b"MUSC",
        0,
        &record(b"MUSC", 0, MUSIC, &sub(b"EDID", &zstr("MUSDread"))),
    ));
    f.extend(group(
        *b"SNCT",
        0,
        &record(
            b"SNCT",
            0,
            CATEGORY,
            &sub(b"EDID", &zstr("AudioCategorySFX")),
        ),
    ));
    f
}

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let world = world_of(vec![("Test.esm", plugin()), ("Sounds.esp", sound_plugin())]);
    let (mut rt, log) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_sound_requests();
    (rt, log)
}

fn obj(id: GlobalFormId, class: &str) -> ObjRef {
    ObjRef::new(form_handle(id), class)
}

fn marker() -> Value {
    Value::Object(obj(gid(MARKER), "ObjectReference"))
}

#[test]
fn sound_records_have_their_papyrus_types() {
    assert_eq!(papyrus_type(*b"SOUN"), "Sound");
    assert_eq!(papyrus_type(*b"SNDR"), "SoundDescriptor");
    assert_eq!(papyrus_type(*b"MUSC"), "MusicType");
    assert_eq!(papyrus_type(*b"SNCT"), "SoundCategory");
}

#[test]
fn play_returns_distinct_instances_and_queues_requests() {
    let (mut rt, log) = booted();
    let s = || obj(own(SOUND), "Sound");
    let a = call(&mut rt, s(), "Play", vec![marker()]);
    let b = call(&mut rt, s(), "Play", vec![Value::None]);
    let (Value::Int(a), Value::Int(b)) = (a, b) else {
        panic!("Play returns an int")
    };
    assert!(a > 0 && b > a);
    call_static(
        &mut rt,
        "Sound",
        "SetInstanceVolume",
        vec![Value::Int(a), Value::Float(1.5)],
    );
    call_static(&mut rt, "Sound", "StopInstance", vec![Value::Int(b)]);
    assert_eq!(
        rt.take_sound_requests(),
        vec![
            SoundRequest::Play {
                instance: a,
                sound: own(SOUND),
                source: Some(gid(MARKER)),
            },
            SoundRequest::Play {
                instance: b,
                sound: own(SOUND),
                source: None,
            },
            SoundRequest::SetVolume {
                instance: a,
                volume: 1.0
            },
            SoundRequest::Stop { instance: b },
        ]
    );
    assert!(rt.take_sound_requests().is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn play_and_wait_returns_once_the_host_finishes_the_instance() {
    let (mut rt, _log) = booted();
    let id = rt
        .vm_mut()
        .call_method(obj(own(SOUND), "Sound"), "PlayAndWait", vec![marker()]);
    rt.run_ops(1_000_000);
    assert!(rt.vm_mut().take_result(id).is_none(), "still waiting");
    let reqs = rt.take_sound_requests();
    let [SoundRequest::Play { instance, .. }] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    assert!(!rt.sound_finished(instance + 100), "nobody waits on it");
    assert!(rt.sound_finished(*instance));
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(true))
    ));
    assert!(!rt.sound_finished(*instance), "woken once");
}

#[test]
fn music_types_and_categories() {
    let (mut rt, log) = booted();
    let m = || obj(own(MUSIC), "MusicType");
    let c = || obj(own(CATEGORY), "SoundCategory");
    call(&mut rt, m(), "Add", vec![]);
    call(&mut rt, m(), "Remove", vec![]);
    call(&mut rt, c(), "Mute", vec![]);
    call(&mut rt, c(), "SetVolume", vec![Value::Float(0.25)]);
    call(&mut rt, c(), "Pause", vec![]);
    let reqs = rt.take_sound_requests();
    assert_eq!(reqs[0], SoundRequest::MusicAdd(own(MUSIC)));
    assert_eq!(reqs[1], SoundRequest::MusicRemove(own(MUSIC)));
    assert_eq!(
        reqs[2],
        SoundRequest::Category {
            category: own(CATEGORY),
            volume: None,
            frequency: None,
            muted: Some(true),
            paused: None
        }
    );
    assert!(matches!(reqs[3], SoundRequest::Category { volume: Some(v), .. } if v == 0.25));
    assert!(matches!(
        reqs[4],
        SoundRequest::Category {
            paused: Some(true),
            ..
        }
    ));
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn play_and_wait_returns_when_its_request_is_dropped_at_the_cap() {
    let (mut rt, _log) = booted();
    let id = rt
        .vm_mut()
        .call_method(obj(own(SOUND), "Sound"), "PlayAndWait", vec![marker()]);
    rt.run_ops(1_000_000);
    // The host is late: enough plays pile up to push the waited one out.
    for _ in 0..sky_runtime::MAX_SOUND_REQUESTS {
        call(&mut rt, obj(own(SOUND), "Sound"), "Play", vec![Value::None]);
    }
    let reqs = rt.take_sound_requests();
    assert_eq!(reqs.len(), sky_runtime::MAX_SOUND_REQUESTS);
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(true))
    ));
}

#[test]
fn category_frequency_is_a_coefficient() {
    let (mut rt, _log) = booted();
    let c = || obj(own(CATEGORY), "SoundCategory");
    call(&mut rt, c(), "SetFrequency", vec![Value::Float(3.0)]);
    call(&mut rt, c(), "SetFrequency", vec![Value::Float(-1.0)]);
    let f: Vec<_> = rt
        .take_sound_requests()
        .iter()
        .map(|r| match r {
            SoundRequest::Category { frequency, .. } => *frequency,
            _ => None,
        })
        .collect();
    assert_eq!(f, vec![Some(1.0), Some(0.0)]);
}

#[test]
fn natives_on_the_wrong_form_type_are_errors() {
    let (mut rt, log) = booted();
    // A music type called as a sound.
    let id = rt
        .vm_mut()
        .call_method(obj(own(MUSIC), "Sound"), "Play", vec![marker()]);
    rt.run_ops(1_000_000);
    let _ = rt.vm_mut().take_result(id);
    assert!(rt.take_sound_requests().is_empty());
    assert!(summarize_log(&log.entries()).errors > 0);
}

#[test]
fn a_restored_wait_listed_twice_plays_once_and_the_plays_stay_within_the_cap() {
    let (mut rt, _log) = booted();
    rt.vm_mut()
        .call_method(obj(own(SOUND), "Sound"), "PlayAndWait", vec![marker()]);
    rt.run_ops(1_000_000);
    let mut snap = rt.snapshot();
    assert_eq!(snap.sound_waiting.len(), 1);
    let (instance, stack) = snap.sound_waiting[0];
    let play = snap.sound_plays[0];
    // A (hostile) save: the one wait listed twice, and more waited-on
    // plays than the host takes requests for.
    snap.sound_waiting.push((instance, stack));
    for i in 1..=sky_runtime::MAX_SOUND_REQUESTS as i32 + 8 {
        snap.sound_waiting.push((instance + i, stack));
        snap.sound_plays.push(sky_runtime::SoundPlay {
            instance: instance + i,
            ..play
        });
    }
    rt.take_sound_requests();
    rt.restore(&snap);
    let reqs = rt.take_sound_requests();
    assert!(
        reqs.len() <= sky_runtime::MAX_SOUND_REQUESTS,
        "{}",
        reqs.len()
    );
    let firsts = reqs
        .iter()
        .filter(|r| matches!(r, SoundRequest::Play { instance: i, .. } if *i == instance))
        .count();
    assert!(firsts <= 1, "instance {instance} played {firsts} times");
}

#[test]
fn a_restored_wait_plays_its_sound_once() {
    let (mut rt, _log) = booted();
    rt.vm_mut()
        .call_method(obj(own(SOUND), "Sound"), "PlayAndWait", vec![marker()]);
    rt.run_ops(1_000_000);
    let mut snap = rt.snapshot();
    let w = snap.sound_waiting[0];
    snap.sound_waiting.push(w);
    rt.take_sound_requests();
    rt.restore(&snap);
    let reqs = rt.take_sound_requests();
    let [SoundRequest::Play { instance, .. }] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    assert_eq!(*instance, w.0);
}
