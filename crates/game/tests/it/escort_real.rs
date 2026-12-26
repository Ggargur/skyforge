//! An escort over the game's data: it is over where it leads, and says so.

use glam::Vec3;
use sky_ai::ProcedureKind;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use super::common::Headless;
use super::common::real::{Place, start};

const MQ203: GlobalFormId = GlobalFormId(0x0003_6192);
const DELPHINE: u32 = 44;
const ESBERN: u32 = 52;
/// `MQ203DelphineEscortEsbernToKarthspire`, whose end fragment sets 80.
const TO_KARTHSPIRE: GlobalFormId = GlobalFormId(0x000A_8D5E);
/// `MQ203OutsideKarthspireWaitMarker`, where it leads (radius 500).
const MARKER: GlobalFormId = GlobalFormId(0x000A_8D61);
const AT: Vec3 = Vec3::new(-130_916.0, 1987.0, -7741.0);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

fn done(r: &mut Headless, stage: u16) -> bool {
    let quest = rt(r).quest(MQ203).expect("MQ203");
    quest.stages_done.contains(&stage)
}

/// Delphine and how far she is from the marker over the ground.
fn delphine(r: &mut Headless) -> Option<(GlobalFormId, ProcedureKind, f32)> {
    let id = rt(r).alias_ref(MQ203, DELPHINE)?;
    let a = r.session.ai()?.driver.ai.actor(id)?;
    Some((
        a.package()?.id,
        a.procedure_kind()?.clone(),
        a.feet().truncate().distance(AT.truncate()),
    ))
}

/// `ObjectReference.MoveTo` the marker, `by` from it.
fn move_by(rt: &mut Runtime, who: GlobalFormId, by: [f32; 3]) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let mut args = vec![Value::Object(object(MARKER))];
    args.extend(by.map(Value::Float));
    rt.vm_mut().call_method(object(who), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// Delphine leads Esbern to Karthspire: arriving, her package runs its end
/// fragment, which sets `MQ203` 80.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_escort_that_arrives_runs_its_end_fragment() {
    let Some(mut r) = start(Place::Spot("Tamriel", AT + Vec3::Z * 50.0), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ203));
    r.wait(30);
    // Stage 75 has them meet the player at Karthspire.
    assert!(rt(&mut r).set_stage(MQ203, 75));
    let player = rt(&mut r).player();
    let esbern = rt(&mut r).alias_ref(MQ203, ESBERN).expect("Esbern");
    let guide = rt(&mut r).alias_ref(MQ203, DELPHINE).expect("Delphine");
    for (who, by) in [
        (player, [200.0, -400.0, 100.0]),
        (guide, [-400.0, 1300.0, 100.0]),
        (esbern, [-400.0, 1400.0, 100.0]),
    ] {
        move_by(rt(&mut r), who, by);
        r.wait(30);
    }
    r.until("Delphine's escort", 60, |s, _| {
        s.ai()
            .and_then(|ai| ai.driver.ai.actor(guide)?.package())
            .is_some_and(|p| p.id == TO_KARTHSPIRE)
    });
    r.wait(30);
    let (_, kind, from) = delphine(&mut r).expect("Delphine");
    assert_eq!(kind, ProcedureKind::Escort);
    assert!(from > 600.0, "she starts short of it: {from}");
    assert!(!done(&mut r, 80), "not arrived yet");
    // Saved and loaded on the way, she goes on.
    r.wait(300);
    r.quicksave();
    r.wait(30);
    r.quickload();
    r.wait(30);
    assert!(!done(&mut r, 80), "not arrived yet");
    for _ in 0..360 {
        r.wait(30);
        if done(&mut r, 80) {
            break;
        }
    }
    let (_, _, to) = delphine(&mut r).expect("Delphine");
    eprintln!("from {from} to {to}");
    assert!(done(&mut r, 80), "no end fragment: she is {to} from it");
    assert!(to < 300.0, "stage 80 short of the marker: {to}");
}
