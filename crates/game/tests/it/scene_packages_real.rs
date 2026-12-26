//! The packages scenes give their actors, and the group packages of the
//! quests' aliases, over the game's data.

use glam::Vec3;
use sky_ai::{Activity, AiHost, Location, ProcedureKind, Target};
use sky_game::ai::{GameHost, RefCache, load_package};
use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use super::common::Headless;
use super::common::real::{Place, start};

const MQ104: GlobalFormId = GlobalFormId(0x0002_610C);
const INTRO: GlobalFormId = GlobalFormId(0x0005_8F93);
/// `MQ104IrilethRunToFarengar`: travel to within 450 of alias 52.
const RUN_TO_FARENGAR: GlobalFormId = GlobalFormId(0x000D_8B83);
const IRILETH: u32 = 34;
const FARENGAR: u32 = 52;

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

/// Who holds alias `alias` of MQ104 and where the AI has him.
fn at(r: &mut Headless, alias: u32) -> (GlobalFormId, Vec3) {
    let id = rt(r).alias_ref(MQ104, alias).expect("filled");
    let ai = &r.session.ai().expect("ai").driver.ai;
    (id, ai.actor(id).expect("loaded").feet())
}

/// Irileth goes to Farengar when the Jarl takes the player to him: her
/// scene package names him by his alias.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_scene_package_goes_where_its_alias_is() {
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreach"), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ104));
    r.wait(30);
    assert!(rt(&mut r).start_scene(INTRO, true));
    r.until("Irileth's package", 30, |s, _| {
        s.ai().is_some_and(|ai| {
            let ai = &ai.driver.ai;
            ai.actors()
                .iter()
                .any(|a| ai.scene_package(a.reference) == Some(RUN_TO_FARENGAR))
        })
    });
    let (irileth, _) = at(&mut r, IRILETH);
    let near = |r: &mut Headless| at(r, IRILETH).1.distance(at(r, FARENGAR).1);
    let from = near(&mut r);
    assert!(from > 700.0, "she starts away from him: {from}");
    for _ in 0..60 {
        r.wait(30);
        if near(&mut r) <= 500.0 {
            break;
        }
    }
    let to = near(&mut r);
    assert!(to <= 500.0, "{irileth:?} went from {from} to {to}");
}

/// Where the package the scene gave Irileth sends her, as it is bound.
fn sent_to(r: &mut Headless) -> Option<Location> {
    let id = rt(r).alias_ref(MQ104, IRILETH)?;
    let ai = &r.session.ai()?.driver.ai;
    ai.scene_package(id)?;
    Some(ai.actor(id)?.packages[0].location?.place)
}

/// The package follows its alias: filled with someone else while it runs,
/// and after a load, which saves nothing of the binding.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_scene_package_follows_its_alias_as_it_changes() {
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreach"), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ104));
    r.wait(30);
    assert!(rt(&mut r).start_scene(INTRO, true));
    r.wait(10);
    let farengar = rt(&mut r).alias_ref(MQ104, FARENGAR).expect("filled");
    assert_eq!(sent_to(&mut r), Some(Location::NearReference(farengar)));

    let player = rt(&mut r).player();
    force(rt(&mut r), FARENGAR, player);
    r.wait(2);
    assert_eq!(sent_to(&mut r), Some(Location::NearReference(player)));

    r.quicksave();
    force(rt(&mut r), FARENGAR, farengar);
    r.wait(2);
    assert_eq!(sent_to(&mut r), Some(Location::NearReference(farengar)));
    r.quickload();
    r.wait(30);
    assert_eq!(sent_to(&mut r), Some(Location::NearReference(player)));
}

/// `ReferenceAlias.ForceRefTo` on alias `alias` of MQ104.
fn force(rt: &mut Runtime, alias: u32, to: GlobalFormId) {
    let object = |id, class| ObjRef::new(form_handle(id), class);
    let mut call = |on, name, args| {
        let id = rt.vm_mut().call_method(on, name, args);
        rt.run_ops(1_000_000);
        rt.vm_mut().take_result(id).expect("finished")
    };
    let quest = object(MQ104, "Quest");
    let Value::Object(a) = call(quest, "GetAlias", vec![Value::Int(alias as i32)]) else {
        panic!("no alias {alias}");
    };
    let to = Value::Object(object(to, "ObjectReference"));
    call(a, "ForceRefTo", vec![to]);
}

/// `MQ104SoldiersFollowIrileth` (template `GroupMovement`): the one in
/// its "Actor1" input, Irileth, leads and the others follow her.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_leader_of_a_group_leads_and_the_others_follow() {
    const FOLLOW_IRILETH: GlobalFormId = GlobalFormId(0x000A_2030);
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreach"), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ104));
    r.wait(30);
    let world = r.session.world().clone();
    let package = load_package(&world, FOLLOW_IRILETH).expect("package");
    let mut refs = RefCache::default();
    let chosen = [IRILETH, 25, 30, 31, 42].map(|alias| {
        let rt = rt(&mut r);
        let actor = rt.alias_ref(MQ104, alias).expect("filled");
        let mut bound = package.clone();
        bound.bind_aliases(&|a| rt.alias_ref(MQ104, u32::try_from(a).ok()?));
        let owners = [(actor, vec![(MQ104, bound.clone())])].into();
        let mut host = GameHost {
            world: &world,
            refs: &mut refs,
            runtime: Some(rt),
            ways: None,
            nav: None,
            owners: Some(&owners),
        };
        let choice = bound.resolve(
            &mut |c| host.branch_conditions_pass(actor, FOLLOW_IRILETH, c),
            0,
        );
        (choice.procedure, choice.target)
    });
    let irileth = rt(&mut r).alias_ref(MQ104, IRILETH).expect("filled");
    assert_ne!(chosen[0].0, ProcedureKind::Follow, "{chosen:?}");
    for member in &chosen[1..] {
        assert_eq!(
            *member,
            (ProcedureKind::Follow, Some(Target::Reference(irileth))),
            "{chosen:?}"
        );
    }
}

const MQ102B: GlobalFormId = GlobalFormId(0x0002_610A);
const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
const RALOF: GlobalFormId = GlobalFormId(0x0002_BF9E);
const ESCORT: GlobalFormId = GlobalFormId(0x0005_4219);
/// On the road into Riverwood: a marker there.
const ROAD: GlobalFormId = GlobalFormId(0x0010_9C30);

/// Ralof's `MQ102RalofEscortPlayerToRiverwood` (template
/// `EscortPlayerWhenNear`), with the player beside him: he escorts her,
/// waiting when she does not follow, instead of running ahead.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guide_waits_for_the_player_he_escorts() {
    let spot = Vec3::new(13548.0, -50786.0, 275.0);
    let Some(mut r) = start(Place::Spot("Tamriel", spot), |_| {}) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ102B));
    assert!(rt(&mut r).set_stage(MQ102B, 20));
    // Past the way out of the keep, which `MQ102` 5 to 14 asks of him.
    assert!(rt(&mut r).set_stage(MQ102, 15));
    r.wait(60);
    // Both onto the road: the stages left them up by Helgen.
    for who in [rt(&mut r).player(), RALOF] {
        move_to(rt(&mut r), who, ROAD);
        r.wait(60);
    }
    r.until("Ralof's escort", 60, |s, _| {
        s.ai()
            .and_then(|ai| ai.driver.ai.actor(RALOF)?.package())
            .is_some_and(|p| p.id == ESCORT)
    });
    let (_, kind, from, _) = ralof(&r.session).expect("Ralof");
    assert_eq!(kind, ProcedureKind::Escort);
    // The player stays: he goes on ahead a little and waits.
    r.wait(900);
    let (_, _, at, doing) = ralof(&r.session).expect("Ralof");
    let ahead = at.truncate().distance(r.feet().truncate());
    eprintln!("from {from} to {at}, {ahead} ahead, {doing:?}");
    assert!(ahead < 800.0, "he ran ahead: {ahead}");
    assert_eq!(doing, Activity::Going, "waiting is not arriving");
    // Beside him again, he goes on.
    let player = rt(&mut r).player();
    move_to(rt(&mut r), player, RALOF);
    r.wait(300);
    let (_, _, on, _) = ralof(&r.session).expect("Ralof");
    assert!(on.distance(at) > 200.0, "he stayed at {at}: {on}");
}

/// Ralof's escort to Riverwood with the player far behind: he goes on,
/// waits once she has caught up and stays behind, goes on when she comes
/// up again, and arrives.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guide_who_set_out_alone_waits_once_the_player_has_caught_up() {
    const GOAL: GlobalFormId = GlobalFormId(0x0003_8B08);
    let spot = Vec3::new(13548.0, -50786.0, 275.0);
    let Some(mut r) = start(Place::Spot("Tamriel", spot), |_| {}) else {
        return;
    };
    let player = rt(&mut r).player();
    assert!(rt(&mut r).start_quest(MQ102B));
    assert!(rt(&mut r).set_stage(MQ102B, 20));
    assert!(rt(&mut r).set_stage(MQ102, 15));
    r.wait(60);
    // The stages left them up by Helgen. The player onto the road first,
    // farther from where he will stand than the branch's 1500.
    move_by(rt(&mut r), player, ROAD, [-2200.0, -1200.0, 600.0]);
    r.wait(120);
    move_to(rt(&mut r), RALOF, ROAD);
    r.until("Ralof's escort package", 60, |s, _| {
        ralof(s).is_some_and(|a| a.0 == ESCORT)
    });
    let goal = Vec3::from(rt(&mut r).position(GOAL).expect("the marker"));
    let apart = |r: &Headless| {
        let at = ralof(&r.session).expect("Ralof").2;
        at.truncate().distance(r.feet().truncate())
    };
    let from = ralof(&r.session).expect("Ralof").2;
    r.wait(300);
    let (_, kind, at, _) = ralof(&r.session).expect("Ralof");
    assert_eq!(
        kind,
        ProcedureKind::Travel,
        "the player is {} off",
        apart(&r)
    );
    assert!(at.distance(from) > 600.0, "he set out: {from} to {at}");

    for stop in 0..2 {
        move_to(rt(&mut r), player, RALOF);
        r.until("the escort", 10, |s, _| {
            ralof(s).is_some_and(|a| a.1 == ProcedureKind::Escort)
        });
        let ai = &r.session.ai().expect("ai").driver.ai;
        let choice = ai.actor(RALOF).and_then(|a| a.choice()).expect("runs");
        assert_eq!(choice.allow.escort_wait, Some(600), "the package's own");
        // She stands: he goes on to 600 ahead and waits there.
        r.wait(420);
        let held = ralof(&r.session).expect("Ralof").2;
        r.wait(180);
        let (_, kind, still, doing) = ralof(&r.session).expect("Ralof");
        let gap = apart(&r);
        // The road bends, so he may take a few steps to stay at 600.
        assert!(
            still.distance(held) < 200.0,
            "stop {stop}: {held} to {still}"
        );
        assert!((500.0..900.0).contains(&gap), "stop {stop}: {gap} ahead");
        assert_eq!((kind, doing), (ProcedureKind::Escort, Activity::Going));
    }
    // She keeps up with him, to the end.
    let mut left = f32::MAX;
    for _ in 0..120 {
        move_to(rt(&mut r), player, RALOF);
        r.wait(60);
        left = ralof(&r.session)
            .expect("Ralof")
            .2
            .truncate()
            .distance(goal.truncate());
        if left <= 200.0 {
            break;
        }
    }
    assert!(left <= 200.0, "{left} short of Riverwood");
}

/// What Ralof runs, how and where.
fn ralof(s: &Session<FakeAudio>) -> Option<(GlobalFormId, ProcedureKind, Vec3, Activity)> {
    let a = s.ai()?.driver.ai.actor(RALOF)?;
    Some((
        a.package()?.id,
        a.procedure_kind()?.clone(),
        a.feet(),
        a.activity()?,
    ))
}

/// `ObjectReference.MoveTo` with offsets.
fn move_by(rt: &mut Runtime, who: GlobalFormId, to: GlobalFormId, by: [f32; 3]) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let mut args = vec![Value::Object(object(to))];
    args.extend(by.map(Value::Float));
    rt.vm_mut().call_method(object(who), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// `ObjectReference.MoveTo`.
fn move_to(rt: &mut Runtime, who: GlobalFormId, to: GlobalFormId) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let to = Value::Object(object(to));
    rt.vm_mut().call_method(object(who), "MoveTo", vec![to]);
    rt.run_ops(1_000_000);
}
