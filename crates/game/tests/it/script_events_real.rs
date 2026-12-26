//! The events of sitting, getting up and a load reaching the game's own
//! scripts (#514).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it script_events_real:: -- --ignored --nocapture
//! ```

use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The carriage driver of Whiterun's stables, whose `CarriageDriverScript`
/// notes that he sits on his linked bench.
const DRIVER: GlobalFormId = GlobalFormId(0x0001_3698);
/// A chair of the Bannered Mare.
const CHAIR: GlobalFormId = GlobalFormId(0x000C_8FC0);

fn variable(r: &mut Headless, on: GlobalFormId, script: &str, var: &str) -> Option<Value> {
    let rt = r.session.runtime_mut()?;
    rt.vm_mut().get_variable(form_handle(on), script, var)
}

fn flag(r: &mut Headless, on: GlobalFormId, script: &str, var: &str) -> bool {
    matches!(variable(r, on, script, var), Some(Value::Bool(true)))
}

/// The player, with one of the game's scripts put on him to hear for it.
fn listen(r: &mut Headless, script: &str) -> GlobalFormId {
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.vm_mut().attach(form_handle(me), script).expect(script);
    me
}

fn on_chair(s: &Session<sky_game::audio::fake::FakeAudio>) -> bool {
    let me = GlobalFormId(0x14);
    s.ai()
        .is_some_and(|a| a.driver.ai.furniture.seat_of(me).is_some())
}

#[test]
#[ignore]
fn the_player_hears_of_sitting_getting_up_and_a_load() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(400);
    // An alias script that notes its bed: it takes any furniture.
    let me = listen(&mut r, "MS12NurelionScript");
    let rt = r.session.runtime_mut().expect("runtime");
    let chair = Value::Object(ObjRef::new(form_handle(CHAIR), "ObjectReference"));
    assert!(
        rt.vm_mut()
            .set_property(form_handle(me), "MS12NurelionScript", "NurelionBed", chair)
    );
    listen(&mut r, "DLC2InitCrossDLCScript");

    r.session.sit(CHAIR);
    r.until("the sit heard", 60, |s, _| on_chair(s));
    r.wait(400);
    assert!(
        flag(&mut r, me, "MS12NurelionScript", "_inDeathBed"),
        "OnSit"
    );

    let done = "::DLC1Initialized_var";
    assert!(
        !flag(&mut r, me, "DLC2InitCrossDLCScript", done),
        "a new game"
    );
    r.quicksave();
    r.quickload();
    r.wait(120);
    assert!(
        flag(&mut r, me, "DLC2InitCrossDLCScript", done),
        "OnPlayerLoadGame"
    );
    // A load stands him up and tells nothing of it.
    assert!(flag(&mut r, me, "MS12NurelionScript", "_inDeathBed"));

    r.session.sit(CHAIR);
    r.until("on the chair again", 60, |s, _| on_chair(s));
    r.wait(400);
    r.tap(winit::keyboard::KeyCode::Space);
    r.wait(400);
    assert!(
        !flag(&mut r, me, "MS12NurelionScript", "_inDeathBed"),
        "OnGetUp"
    );

    // Moved off it by a script, he gets up too.
    r.session.sit(CHAIR);
    r.until("on the chair once more", 60, |s, _| on_chair(s));
    r.wait(400);
    assert!(flag(&mut r, me, "MS12NurelionScript", "_inDeathBed"));
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![
        Value::Object(object(CHAIR)),
        Value::Float(150.0),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(object(me), "MoveTo", args);
    r.wait(200);
    assert!(
        !flag(&mut r, me, "MS12NurelionScript", "_inDeathBed"),
        "moved off"
    );
}

#[test]
#[ignore]
fn a_driver_hears_that_he_sits_on_his_bench() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -4)), |_| {}) else {
        return;
    };
    let sits = |r: &mut Headless| flag(r, DRIVER, "CarriageDriverScript", "::bSitting_var");
    for _ in 0..60 {
        if sits(&mut r) {
            break;
        }
        r.wait(60);
    }
    assert!(sits(&mut r), "OnSit");
    r.quicksave();
    r.quickload();
    r.wait(300);
    assert!(sits(&mut r), "a load gets nobody up");
}
