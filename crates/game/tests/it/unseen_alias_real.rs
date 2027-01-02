//! People a quest alias sends out of a place never shown (issue #514), over
//! the game's data.

use glam::Vec3;
use sky_game::live::LiveAi;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use super::common::Headless;
use super::common::real::{Place, start};

/// The innkeeper of Kynesgrove, and the marker on the road that
/// `MQ106InnkeeperHoldPosition` (stage 50) holds her at.
const IDDRA: GlobalFormId = GlobalFormId(0x0001_B085);
const MQ106: GlobalFormId = GlobalFormId(0x0003_2926);
const ROAD: GlobalFormId = GlobalFormId(0x000C_7036);
const T03: GlobalFormId = GlobalFormId(0x0001_C48E);
const TREE: GlobalFormId = GlobalFormId(0x0002_158F);
const KARTHWASTEN: GlobalFormId = GlobalFormId(0x0006_22E8);
const SCENE: GlobalFormId = GlobalFormId(0x0006_383F);
const OUTSIDE: GlobalFormId = GlobalFormId(0x0006_3840);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

fn marker(r: &mut Headless, id: GlobalFormId) -> Vec3 {
    Vec3::from(rt(r).placement(id).expect("the marker").position)
}

/// Waits for the AI's reads, then a moment.
fn all_read(r: &mut Headless) {
    r.wait(2);
    r.until("the AI's reads", 60, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0)
    });
    r.wait(30);
}

/// Far from both places, `quest` at `stage`, and a while for the reads.
fn sent(quest: GlobalFormId, stage: i32) -> Option<Headless> {
    let mut r = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {})?;
    assert!(rt(&mut r).start_quest(quest));
    r.wait(30);
    assert!(rt(&mut r).set_stage(quest, stage));
    all_read(&mut r);
    Some(r)
}

/// Where the AI has `who` while he is in its books only.
fn unseen_at(r: &Headless, who: GlobalFormId) -> Option<Vec3> {
    let ai = r.session.ai()?;
    ai.is_unseen(who).then(|| ai.offstage(who).map(|w| w.at))?
}

/// `ObjectReference.MoveTo` the player `by` from the marker.
fn go_to(r: &mut Headless, at: GlobalFormId, by: Vec3) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let rt = rt(r);
    let player = rt.player();
    let mut args = vec![Value::Object(object(at))];
    args.extend([by.x, by.y, by.z].map(Value::Float));
    args.push(Value::Bool(false));
    rt.vm_mut().call_method(object(player), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// Goes near the marker and waits for `who` to stand at it.
fn finds(r: &mut Headless, who: GlobalFormId, at: GlobalFormId) {
    go_to(r, at, Vec3::new(-600.0, -600.0, 100.0));
    let goal = marker(r, at);
    r.until("the one sent there", 60, |s, _| {
        s.ai().is_some_and(|ai| {
            let feet = ai.driver.ai.actor(who).map(sky_ai::AiActor::feet);
            feet.is_some_and(|f| f.truncate().distance(goal.truncate()) < 384.0)
        })
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn iddra_is_on_the_road_at_kynesgrove_her_inn_never_entered() {
    let Some(mut r) = sent(MQ106, 50) else { return };
    let road = marker(&mut r, ROAD);
    let at = unseen_at(&r, IDDRA).expect("in the AI's books");
    assert!(at.distance(road) < 256.0, "{at} {road}");
    // Nothing of her for a save to hold.
    assert_eq!(rt(&mut r).moved_actor(IDDRA), None);
    // After a load she is found again, and then she is there to meet.
    r.quicksave();
    r.quickload();
    all_read(&mut r);
    assert!(unseen_at(&r, IDDRA).is_some_and(|a| a.distance(road) < 256.0));
    finds(&mut r, IDDRA, ROAD);
    // Seen: the runtime has her, and a load keeps her there.
    assert!(rt(&mut r).moved_actor(IDDRA).is_some());
    r.quicksave();
    r.quickload();
    finds(&mut r, IDDRA, ROAD);
}

/// Saved while she was still on her way there, she goes on after the load,
/// though the player is nowhere near.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_saved_on_her_way_goes_on_after_the_load() {
    let Some(mut r) = sent(MQ106, 50) else { return };
    let road = marker(&mut r, ROAD);
    // As her walk tells the runtime.
    let on_way = road + Vec3::new(2500.0, 0.0, 0.0);
    let runtime = rt(&mut r);
    let world = runtime.world();
    let space = world.worldspace_id("Tamriel").expect("Tamriel");
    let grid = sky_game::stream::grid_of(on_way.truncate());
    let cell = world.exterior_id(space, grid.0, grid.1).expect("a cell");
    runtime.set_reference_location(IDDRA, on_way.to_array(), [0.0; 3], cell);
    r.quicksave();
    r.quickload();
    all_read(&mut r);
    let far = |ai: Option<&LiveAi>| {
        let at = ai.and_then(|ai| ai.offstage(IDDRA)).map(|w| w.at);
        at.map(|at| at.distance(road))
    };
    let left = far(r.session.ai()).expect("in the AI's books");
    assert!(left > 1000.0, "saved on her way: {left}");
    r.until("her at the marker", 60, |s, _| {
        far(s.ai()).is_some_and(|d| d < 256.0)
    });
}

/// Another quest's, and one whose quest stops before she is seen: Danica
/// waits by the Gildergreen, out of her temple.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn danica_waits_by_the_tree_and_goes_home_with_the_quest() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(T03));
    all_read(&mut r);
    let tree = marker(&mut r, TREE);
    let danica = rt(&mut r)
        .alias_holders()
        .into_iter()
        .find(|&a| unseen_at(&r, a).is_some_and(|at| at.distance(tree) < 256.0))
        .expect("one of T03 by the tree");
    assert_eq!(rt(&mut r).moved_actor(danica), None);
    rt(&mut r).stop_quest(T03);
    r.wait(10);
    let at = r.session.ai().expect("ai").offstage(danica).map(|w| w.at);
    // Forgotten, or kept by another quest's alias: no longer by the tree.
    assert!(at.is_none_or(|at| at.distance(tree) > 256.0), "{at:?}");
}

/// The quarrel at Karthwasten brings Ainethach out of his hall; his alias
/// gives him no package, and the hall is never entered.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_scene_package_moves_one_whose_cell_was_never_read() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(KARTHWASTEN));
    all_read(&mut r);
    let ainethach = rt(&mut r).alias_ref(KARTHWASTEN, 2).expect("Ainethach");
    assert!(rt(&mut r).alias_packages(ainethach).is_empty());
    let outside = marker(&mut r, OUTSIDE);
    assert!(unseen_at(&r, ainethach).is_none());
    assert!(rt(&mut r).start_scene(SCENE, true));
    r.until("Ainethach outside", 60, |s, _| {
        let at = s.ai().and_then(|ai| ai.offstage(ainethach)).map(|w| w.at);
        at.is_some_and(|at| at.distance(outside) < 256.0)
    });
    assert_eq!(rt(&mut r).moved_actor(ainethach), None);
}

/// A script moves her while she is away and still sent: she goes on to her
/// place from where it put her.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_a_script_moves_while_away_goes_back_to_where_she_is_sent() {
    let Some(mut r) = sent(MQ106, 50) else { return };
    let road = marker(&mut r, ROAD);
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let mut args = vec![Value::Object(object(ROAD))];
    args.extend([2500.0, 0.0, 0.0].map(Value::Float));
    args.push(Value::Bool(false));
    let runtime = rt(&mut r);
    runtime.vm_mut().call_method(object(IDDRA), "MoveTo", args);
    runtime.run_ops(1_000_000);
    let far = |ai: Option<&LiveAi>| {
        let at = ai.and_then(|ai| ai.offstage(IDDRA)).map(|w| w.at);
        at.map_or(f32::MAX, |at| at.distance(road))
    };
    r.until("her moved", 60, |s, _| far(s.ai()) > 1000.0);
    r.until("her at the marker again", 60, |s, _| far(s.ai()) < 256.0);
}

/// The scene at Kynesgrove starts while the cells of one who travels there
/// still load, Iddra on her mark but not yet run: her greeting package is
/// not done by that, and she comes and says it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn iddra_greets_a_player_who_travels_to_kynesgrove() {
    let Some(mut r) = sent(MQ106, 50) else { return };
    assert!(rt(&mut r).set_stage(MQ106, 55));
    let road = marker(&mut r, ROAD);
    r.until("her on the road", 60, |s, _| {
        s.ai()
            .and_then(|ai| ai.offstage(IDDRA))
            .is_some_and(|w| w.at.distance(road) < 256.0)
    });
    go_to(&mut r, ROAD, Vec3::new(0.0, -600.0, 30.0));
    // The talk itself wants the menus; that she comes to speak is the
    // greeting package run.
    r.until("her coming to speak", 60, |s, _| s.greeter() == Some(IDDRA));
}
