//! A bench works with whoever uses it: the grindstone turns and sprays,
//! the forge's bellows blow (points 20 and 21 of the playtest, issue
//! #525).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it bench_work_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// Alvor's sharpening wheel and forge, in Riverwood.
const WHEEL: GlobalFormId = GlobalFormId(0x0001_C785);
const FORGE: GlobalFormId = GlobalFormId(0x000D_6987);
const WHEEL_MODEL: &str = "meshes/furniture/clutter/blacksmithsharpeningwheelanimating.nif";
const FORGE_MODEL: &str = "meshes/furniture/blacksmithforgemarker.nif";
/// Riverwood's smith, and the package that has him hold the grindstone.
const ALVOR: GlobalFormId = GlobalFormId(0x0001_3482);
const HOLD: GlobalFormId = GlobalFormId(0x0002_C30A);
/// Riverwood's sawmill lever and Rorikstead's grain mill.
const SAWMILL: GlobalFormId = GlobalFormId(0x0007_1DFC);
const SAWMILL_MODEL: &str = "meshes/furniture/clutter/milllogpile.nif";
/// The lever that has Riverwood's sawmill cut.
const SAW_LEVER: GlobalFormId = GlobalFormId(0x0001_B752);
const MILL: GlobalFormId = GlobalFormId(0x0001_B55D);

fn riverwood() -> Option<Headless> {
    let mut r = start(
        Place::Spot("Tamriel", Vec3::new(20500.0, -45066.0, 60.0)),
        |_| {},
    )?;
    r.wait(120);
    Some(r)
}

/// The sequences the scene was told `model` plays.
fn playing(r: &Headless, model: &str) -> Vec<String> {
    let told = r.scene.playing.get(model);
    told.map(|p| p.sequences.clone()).unwrap_or_default()
}

/// Plays on until `model` is told `sequence`; returns the frames.
fn until_playing(r: &mut Headless, model: &'static str, sequence: &str, frames: usize) -> usize {
    for n in 0..frames {
        let now = playing(r, model);
        // "" for nothing.
        if now == [sequence] || (sequence.is_empty() && now.is_empty()) {
            return n;
        }
        r.wait(1);
    }
    panic!("no {sequence} in {frames} frames: {:?}", playing(r, model));
}

fn get_up(r: &mut Headless) {
    r.tap(KeyCode::KeyW);
    r.wait(400);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_wheel_turns_and_sprays_while_the_player_grinds() {
    let Some(mut r) = riverwood() else { return };
    let pose = |r: &Headless| r.scene.posed.get(&WHEEL.0).cloned();
    assert!(playing(&r, WHEEL_MODEL).is_empty(), "idle");
    r.session.sit(WHEEL);
    until_playing(&mut r, WHEEL_MODEL, "Sparks", 300);
    let before = pose(&r);
    r.wait(10);
    assert_ne!(pose(&r), before, "the stone stands");
    get_up(&mut r);
    // The way back to the idle and then nothing.
    assert!(playing(&r, WHEEL_MODEL).is_empty(), "still sprays");
    r.wait(700);
    let stands = pose(&r);
    r.wait(30);
    assert_eq!(pose(&r), stands);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_forge_blows_then_waits_and_flares_at_each_blow() {
    let Some(mut r) = riverwood() else { return };
    r.session.sit(FORGE);
    until_playing(&mut r, FORGE_MODEL, "Bellows", 300);
    // The bellows' sequence is 13.8 s long; the smith raises `end`.
    let n = until_playing(&mut r, FORGE_MODEL, "Hammer", 1200);
    assert!(n > 700, "{n}");
    let cue = r.scene.playing[FORGE_MODEL].cue;
    r.wait(240);
    assert!(r.scene.playing[FORGE_MODEL].cue > cue, "one blow only");
    get_up(&mut r);
    assert_eq!(playing(&r, FORGE_MODEL), ["Wait"]);
    // Ten seconds on it is as its graph starts, told nothing.
    r.wait(400);
    assert!(playing(&r, FORGE_MODEL).is_empty());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_and_a_death_leave_the_wheel_standing() {
    let Some(mut r) = riverwood() else { return };
    r.quicksave();
    r.session.sit(WHEEL);
    until_playing(&mut r, WHEEL_MODEL, "Sparks", 300);
    // Saved while grinding: the load finds the player standing.
    r.quicksave();
    r.quickload();
    r.wait(200);
    assert!(playing(&r, WHEEL_MODEL).is_empty(), "sprays for nobody");
    r.session.sit(WHEEL);
    until_playing(&mut r, WHEEL_MODEL, "Sparks", 300);
    let rt = r.session.runtime_mut().expect("runtime");
    let me = sky_papyrus::ObjRef::new(sky_runtime::form_handle(rt.player()), "Actor");
    rt.vm_mut().call_method(me, "Kill", vec![]);
    r.wait(60);
    assert!(playing(&r, WHEEL_MODEL).is_empty(), "sprays for the dead");
}

/// Has Alvor hold `bench`: `MQ102AlvorHoldPosition`, the sit package his
/// quest alias gives him at the grindstone, aimed at `bench`. Its quest
/// conditions are taken off.
fn hold(r: &mut Headless, bench: GlobalFormId) {
    let package = sky_game::ai::load_package(r.session.world(), HOLD);
    let mut package = package.expect("the package");
    package.conditions.clear();
    package.location = Some(sky_ai::PackageLocation {
        place: sky_ai::Location::NearReference(bench),
        radius: 0.0,
    });
    // After a load he is run again a few frames later.
    r.until("Alvor run again", 600, |s, _| {
        s.ai().is_some_and(|ai| ai.driver.ai.actor(ALVOR).is_some())
    });
    let ai = &mut r.session.ai_mut().expect("ai").driver.ai;
    assert!(ai.set_scene_package(ALVOR, Some(package)));
}

/// The test gives Alvor the bench: his own work package is a sandbox, which
/// draws one of the markers about him at random, so that no number of frames
/// has him at either bench.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_smith_who_is_not_the_player_works_the_forge_too() {
    let Some(mut r) = riverwood() else { return };
    let object = |id| Value::Object(ObjRef::new(sky_runtime::form_handle(id), "ObjectReference"));
    let rt = r.session.runtime_mut().expect("runtime");
    let smith = ObjRef::new(sky_runtime::form_handle(ALVOR), "Actor");
    let mut args = vec![object(FORGE)];
    args.extend([0.0, 0.0, 0.0].map(Value::Float));
    args.push(Value::Bool(false));
    rt.vm_mut().call_method(smith, "MoveTo", args);
    r.wait(120);
    hold(&mut r, WHEEL);
    until_playing(&mut r, WHEEL_MODEL, "Sparks", 1800);
    hold(&mut r, FORGE);
    let n = until_playing(&mut r, WHEEL_MODEL, "", 1800);
    assert!(n > 0);
    until_playing(&mut r, FORGE_MODEL, "Bellows", 1800);
    // A load over him at work. A given package is not saved: it is given
    // again, as the alias would.
    r.quicksave();
    r.quickload();
    hold(&mut r, FORGE);
    r.wait(30);
    until_playing(&mut r, FORGE_MODEL, "Bellows", 1200);
    // The old bellows are gone in the frame the player stands again, before
    // Alvor is run again: the hammer and the seat say the work goes on.
    until_playing(&mut r, FORGE_MODEL, "Hammer", 1800);
    let ai = &r.session.ai().expect("ai").driver.ai;
    let seat = ai.furniture.seat_of(ALVOR).map(|s| s.furniture);
    assert_eq!(seat, Some(FORGE));
}

/// Whether the walk key takes the player anywhere.
fn walks(r: &mut Headless) -> bool {
    let before = r.feet();
    r.hold(KeyCode::KeyS, 40);
    r.feet().distance(before) > 30.0
}

/// Whether the player has a marker.
fn seated(r: &Headless) -> bool {
    let me = GlobalFormId(0x14);
    let ai = r.session.ai().expect("ai");
    ai.driver.ai.furniture.seat_of(me).is_some()
}

/// The sawmill's clip leaves the player standing: it is off the lever
/// without a key, and the first one walks it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sawmill_lets_the_player_go_when_its_clip_is_over() {
    let Some(mut r) = riverwood() else { return };
    r.session.sit(SAWMILL);
    r.wait(300);
    assert!(seated(&r));
    // The clip is 13 seconds.
    r.wait(700);
    assert!(!seated(&r), "still on the lever");
    assert!(walks(&mut r), "held");
}

/// The log its loader left on the chute is cut to the end when the lever
/// is pulled at once, though the loader has been gone for ten seconds by
/// then, and though he sat down at the pile again and left meanwhile.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sawmill_cuts_the_log_its_loader_left() {
    let Some(mut r) = riverwood() else { return };
    let pose = |r: &Headless| r.scene.posed.get(&SAWMILL.0).cloned();
    let sawmill = sky_runtime::form_handle(SAWMILL);
    let state = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        match rt.vm().get_variable_on(sawmill, "::ResourceState_var") {
            Some(Value::Int(n)) => n,
            other => panic!("{other:?}"),
        }
    };
    let empty = pose(&r).expect("a pose");
    r.session.sit(SAWMILL);
    // Loaded: its script is ready (2).
    for _ in 0..1500 {
        if state(&mut r) == 2 {
            break;
        }
        r.wait(1);
    }
    assert_eq!(state(&mut r), 2);
    assert!(!seated(&r));
    let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let args = vec![Value::Object(object(SAW_LEVER)), Value::Bool(false)];
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut().call_method(object(SAWMILL), "Activate", args);
    // Past the ten seconds, still cutting (1).
    r.wait(720);
    assert_eq!(state(&mut r), 1, "given up on");
    assert!(playing(&r, SAWMILL_MODEL).contains(&"DustCut".to_owned()));
    // Back at the pile for its clip of 13 seconds, and gone for eleven.
    r.session.sit(SAWMILL);
    r.wait(300);
    assert!(seated(&r));
    r.wait(1200);
    assert!(!seated(&r));
    assert_eq!(state(&mut r), 1, "given up on at the second leaving");
    until_playing(&mut r, SAWMILL_MODEL, "", 2400);
    r.wait(60);
    assert_eq!(state(&mut r), 0);
    // The pile as it was, but for what its idle sways.
    let now = pose(&r).expect("a pose");
    let far = (now.iter().zip(empty.iter()))
        .map(|((_, a), (_, b))| a.w_axis.distance(b.w_axis))
        .fold(0.0, f32::max);
    assert!(far < 1.0, "{far} away");
}

/// The grain mill's exit raises no `IdleFurnitureExit`: getting up ends
/// with the graph, not at the 12 seconds it was given up on.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_mill_is_left_when_its_exit_is_over() {
    let at = Vec3::new(-81370.0, 5434.0, -4759.0);
    let Some(mut r) = start(Place::Spot("Tamriel", at), |_| {}) else {
        return;
    };
    r.wait(120);
    r.session.sit(MILL);
    r.wait(300);
    assert!(seated(&r));
    r.tap(KeyCode::KeyW);
    r.wait(240);
    assert!(walks(&mut r), "still held");
}

/// Who holds a marker of `furniture`, Alvor or nobody.
fn alvor_is_on(r: &Headless, furniture: GlobalFormId) -> bool {
    let ai = &r.session.ai().expect("ai").driver.ai;
    ai.furniture.seat_of(ALVOR).map(|s| s.furniture) == Some(furniture)
}

/// A script's `Activate` seats who activates: the forge works for him,
/// and a load leaves him at it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_script_s_activate_puts_a_person_on_the_forge() {
    let Some(mut r) = riverwood() else { return };
    r.until("Alvor run", 600, |s, _| {
        s.ai().is_some_and(|ai| ai.driver.ai.actor(ALVOR).is_some())
    });
    let actor = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let rt = r.session.runtime_mut().expect("runtime");
    let by = Value::Object(actor(ALVOR));
    rt.vm_mut()
        .call_method(actor(FORGE), "Activate", vec![by, Value::Bool(false)]);
    until_playing(&mut r, FORGE_MODEL, "Bellows", 3600);
    assert!(alvor_is_on(&r, FORGE));
    r.quicksave();
    r.quickload();
    // For its first frames the scene still plays the old bellows and
    // Alvor is not run yet (the AI's reads take what the machine gives
    // them): his seat is what says the load has him back.
    r.until("Alvor back on the forge", 600, |s, _| {
        let ai = s.ai().map(|ai| &ai.driver.ai.furniture);
        ai.and_then(|f| f.seat_of(ALVOR)).map(|s| s.furniture) == Some(FORGE)
    });
    until_playing(&mut r, FORGE_MODEL, "Bellows", 1200);
    assert!(alvor_is_on(&r, FORGE));
}

/// Hod's package that saws a log (`HodSawmillSawLog8x11`, an `Activate`
/// of the lever), given to Alvor: the activation puts him on the lever,
/// and sitting down there is no second one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_activate_package_puts_a_person_on_the_lever() {
    const SAW: GlobalFormId = GlobalFormId(0x0001_E604);
    let Some(mut r) = riverwood() else { return };
    r.until("Alvor run", 600, |s, _| {
        s.ai().is_some_and(|ai| ai.driver.ai.actor(ALVOR).is_some())
    });
    let package = sky_game::ai::load_package(r.session.world(), SAW);
    let mut package = package.expect("the package");
    package.conditions.clear();
    package.schedule = Default::default();
    let ai = &mut r.session.ai_mut().expect("ai").driver.ai;
    assert!(ai.set_scene_package(ALVOR, Some(package)));
    r.until("Alvor on the lever", 120, |s, _| {
        let ai = &s.ai().expect("ai").driver.ai;
        ai.furniture.seat_of(ALVOR).map(|s| s.furniture) == Some(SAW_LEVER)
            && ai.actor(ALVOR).is_some_and(|a| a.pose().is_some())
    });
    // From now on the lever's script blocks it whenever it is activated.
    let lever = sky_runtime::form_handle(SAW_LEVER);
    let rt = r.session.runtime_mut().expect("runtime");
    let on = Value::Bool(true);
    assert!(
        rt.vm_mut()
            .set_property(lever, "TrapLever", "blockActivate", on)
    );
    r.until("Alvor off the lever", 120, |s, _| {
        let ai = &s.ai().expect("ai").driver.ai;
        ai.furniture.seat_of(ALVOR).is_none()
    });
    r.wait(60);
    let rt = r.session.runtime_mut().expect("runtime");
    let again = rt.activate(SAW_LEVER, None).action;
    assert_eq!(again, sky_runtime::DefaultAction::UseFurniture);
}

/// Who of Riverwood is on a marker their sandbox took, and which.
fn sandbox_sitter(r: &Headless) -> Option<(GlobalFormId, sky_ai::furniture::Seat)> {
    r.session.ai()?.driver.ai.actors().iter().find_map(|a| {
        let package = a.package()?;
        let sandbox = package.procedure == sky_ai::ProcedureKind::Sandbox;
        a.pose()?;
        sandbox.then_some((a.reference, a.using()?))
    })
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sandboxing_person_takes_up_their_marker_again_after_a_load() {
    let Some(mut r) = riverwood() else { return };
    r.until("somebody sandboxing on a marker", 120, |s, _| {
        s.ai().is_some_and(|ai| {
            (ai.driver.ai.actors().iter()).any(|a| {
                let sandbox = a
                    .package()
                    .is_some_and(|p| p.procedure == sky_ai::ProcedureKind::Sandbox);
                sandbox && a.using().is_some() && a.pose().is_some()
            })
        })
    });
    let (who, seat) = sandbox_sitter(&r).expect("the sitter");
    r.quicksave();
    r.quickload();
    r.until("back on the marker", 30, |s, _| {
        let actor = s.ai().and_then(|ai| ai.driver.ai.actor(who));
        actor.is_some_and(|a| a.using() == Some(seat) && a.pose().is_some())
    });
}
