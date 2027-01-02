//! Weather natives: scripts steer the sky's weather state; the host
//! advances it and a snapshot keeps it.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{
    Runtime, SKY_MODE_FULL, SKY_MODE_INTERIOR, WeatherState, form_handle, papyrus_type,
    summarize_log,
};

const CLEAR: u32 = 0x0100_0800;
const RAIN: u32 = 0x0100_0801;
const SNOW: u32 = 0x0100_0802;
const PLAIN: u32 = 0x0100_0803;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn weather_plugin() -> Vec<u8> {
    let wthr = |id: u32, name: &str, flags: u8| {
        let mut data = [0u8; 19];
        data[3] = 125;
        data[11] = flags;
        let mut body = sub(b"EDID", &zstr(name));
        body.extend(sub(b"DATA", &data));
        record(b"WTHR", 0, id, &body)
    };
    let mut w = wthr(CLEAR, "TestClear", 0x01);
    w.extend(wthr(RAIN, "TestRain", 0x04));
    w.extend(wthr(SNOW, "TestSnow", 0x08));
    w.extend(wthr(PLAIN, "TestPlain", 0));
    let mut f = tes4(0, 0, &["Test.esm"], None);
    f.extend(group(*b"WTHR", 0, &w));
    f
}

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let world = world_of(vec![("Test.esm", plugin()), ("Sky.esp", weather_plugin())]);
    let (mut rt, log) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn weather(local: u32) -> ObjRef {
    ObjRef::new(form_handle(own(local)), "Weather")
}

fn is_weather(v: &Value, local: u32) -> bool {
    matches!(v, Value::Object(o) if o.handle == form_handle(own(local)))
}

fn current(rt: &mut Runtime) -> Value {
    call_static(rt, "Weather", "GetCurrentWeather", vec![])
}

fn outgoing(rt: &mut Runtime) -> Value {
    call_static(rt, "Weather", "GetOutgoingWeather", vec![])
}

fn transition(rt: &mut Runtime) -> f32 {
    match call_static(rt, "Weather", "GetCurrentWeatherTransition", vec![]) {
        Value::Float(f) => f,
        v => panic!("{v:?}"),
    }
}

#[test]
fn weather_records_are_papyrus_weathers() {
    assert_eq!(papyrus_type(*b"WTHR"), "Weather");
}

#[test]
fn there_is_no_weather_until_one_is_set() {
    let (mut rt, log) = booted();
    assert!(matches!(current(&mut rt), Value::None));
    assert!(matches!(outgoing(&mut rt), Value::None));
    assert_eq!(transition(&mut rt), 1.0);
    assert_eq!(rt.weather_state(), WeatherState::default());
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn force_active_shows_at_once_and_set_active_fades() {
    let (mut rt, log) = booted();
    call(
        &mut rt,
        weather(CLEAR),
        "ForceActive",
        vec![Value::Bool(false)],
    );
    assert!(is_weather(&current(&mut rt), CLEAR));
    assert!(matches!(outgoing(&mut rt), Value::None));
    assert_eq!(transition(&mut rt), 1.0);

    call(
        &mut rt,
        weather(RAIN),
        "SetActive",
        vec![Value::Bool(false), Value::Bool(false)],
    );
    assert!(is_weather(&current(&mut rt), RAIN));
    assert!(is_weather(&outgoing(&mut rt), CLEAR));
    assert_eq!(transition(&mut rt), 0.0);
    let s = rt.weather_state();
    assert!(!s.overridden && !s.accelerated);

    // The host advances the fade and puts the state back.
    let mut s = rt.weather_state();
    s.advance_transition(16.0, 125, 16.0);
    rt.set_weather_state(s);
    assert!((transition(&mut rt) - 0.5).abs() < 1e-6);
    let mut s = rt.weather_state();
    s.advance_transition(17.0, 125, 16.0);
    rt.set_weather_state(s);
    assert!(matches!(outgoing(&mut rt), Value::None));
    assert_eq!(transition(&mut rt), 1.0);
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn override_and_accelerate_reach_the_state_and_release_clears_the_override() {
    let (mut rt, _log) = booted();
    call(
        &mut rt,
        weather(CLEAR),
        "ForceActive",
        vec![Value::Bool(true)],
    );
    assert!(rt.weather_state().overridden);
    call(
        &mut rt,
        weather(SNOW),
        "SetActive",
        vec![Value::Bool(true), Value::Bool(true)],
    );
    let s = rt.weather_state();
    assert!(s.overridden && s.accelerated && s.in_transition());
    call_static(&mut rt, "Weather", "ReleaseOverride", vec![]);
    let s = rt.weather_state();
    assert!(!s.overridden);
    assert_eq!(s.current, Some(own(SNOW)), "the weather itself stays");
}

#[test]
fn classification_sky_mode_and_find_weather() {
    let (mut rt, log) = booted();
    let class = |rt: &mut Runtime, w: u32| call(rt, weather(w), "GetClassification", vec![]);
    assert!(matches!(class(&mut rt, CLEAR), Value::Int(0)));
    assert!(matches!(class(&mut rt, RAIN), Value::Int(2)));
    assert!(matches!(class(&mut rt, SNOW), Value::Int(3)));
    assert!(matches!(class(&mut rt, PLAIN), Value::Int(-1)));

    let mode = |rt: &mut Runtime| call_static(rt, "Weather", "GetSkyMode", vec![]);
    let find =
        |rt: &mut Runtime, t: i32| call_static(rt, "Weather", "FindWeather", vec![Value::Int(t)]);
    assert!(
        matches!(mode(&mut rt), Value::Int(0)),
        "no sky before the host says"
    );
    assert!(
        matches!(find(&mut rt, 2), Value::None),
        "no place, no weather"
    );
    rt.set_sky_place(SKY_MODE_FULL, &[own(PLAIN), own(CLEAR), own(RAIN)]);
    assert!(matches!(mode(&mut rt), Value::Int(3)));
    assert!(is_weather(&find(&mut rt, 2), RAIN));
    assert!(is_weather(&find(&mut rt, 0), CLEAR));
    assert!(
        matches!(find(&mut rt, 3), Value::None),
        "the place has no snow"
    );
    rt.set_sky_place(SKY_MODE_INTERIOR, &[]);
    assert!(matches!(mode(&mut rt), Value::Int(1)));
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn weather_natives_on_other_forms_are_errors() {
    let (mut rt, log) = booted();
    let glob = ObjRef::new(form_handle(gid(GLOB)), "Weather");
    let id = rt
        .vm_mut()
        .call_method(glob, "ForceActive", vec![Value::Bool(false)]);
    rt.run_ops(1_000_000);
    rt.vm_mut().take_result(id);
    assert_eq!(rt.weather_state().current, None);
    assert!(summarize_log(&log.entries()).errors > 0);
}

#[test]
fn a_snapshot_keeps_the_weather_mid_transition() {
    let (mut rt, _log) = booted();
    call(
        &mut rt,
        weather(CLEAR),
        "ForceActive",
        vec![Value::Bool(false)],
    );
    call(
        &mut rt,
        weather(RAIN),
        "SetActive",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    let mut s = rt.weather_state();
    s.advance_transition(8.0, 125, 16.0);
    rt.set_weather_state(s);
    let snap = rt.snapshot();
    assert_eq!(snap.weather, s);
    assert_eq!(snap.weather.outgoing, Some(own(CLEAR)));
    assert!((snap.weather.transition - 0.25).abs() < 1e-6);

    let world = world_of(vec![("Test.esm", plugin()), ("Sky.esp", weather_plugin())]);
    let (mut copy, _) = runtime_over(world);
    copy.restore(&snap);
    assert_eq!(copy.weather_state(), s);
    assert!(is_weather(&current(&mut copy), RAIN));
    assert!(is_weather(&outgoing(&mut copy), CLEAR));
    assert_eq!(copy.snapshot().weather, s);
}

#[test]
fn set_active_and_force_active_default_to_no_override_and_hold() {
    use sky_world::weather::ClimateWeather;
    let (mut rt, _log) = booted();
    let place = [ClimateWeather {
        weather: own(CLEAR),
        chance: 100,
        global: GlobalFormId::NULL,
    }];
    call(&mut rt, weather(CLEAR), "ForceActive", vec![]);
    // The place lists only CLEAR; a script sets RAIN with the defaults.
    call(&mut rt, weather(RAIN), "SetActive", vec![]);
    let mut s = rt.weather_state();
    assert!(!s.overridden && !s.accelerated);
    // The host runs the fade and its per-frame change check: RAIN stays.
    for _ in 0..40 {
        s.advance_transition(1.0, 125, 16.0);
        assert!(!s.advance_change(0.001, &place, false));
    }
    rt.set_weather_state(s);
    assert!(is_weather(&current(&mut rt), RAIN));
    assert!(matches!(outgoing(&mut rt), Value::None));

    call(&mut rt, weather(SNOW), "ForceActive", vec![]);
    let mut s = rt.weather_state();
    assert!(!s.overridden);
    assert!(!s.advance_change(0.001, &place, false));
    assert_eq!(s.current, Some(own(SNOW)));
}

#[test]
fn conditions_read_the_classification_of_the_current_weather() {
    let (mut rt, log) = booted();
    let class = |rt: &Runtime| rt.with_queries(|q| q.weather_classification());
    // IsRaining, IsSnowing and IsPleasant read it: unknown until a weather
    // shows, and for one without a class flag.
    assert_eq!(class(&rt), None);
    for (w, expected) in [
        (CLEAR, Some(0)),
        (RAIN, Some(2)),
        (SNOW, Some(3)),
        (PLAIN, None),
        // Back to one asked before: the cache follows the weather.
        (RAIN, Some(2)),
    ] {
        call(&mut rt, weather(w), "ForceActive", vec![Value::Bool(true)]);
        assert_eq!(class(&rt), expected, "{w:x}");
    }
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}
