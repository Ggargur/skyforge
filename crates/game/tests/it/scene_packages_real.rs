//! The packages scenes give their actors, and the group packages of the
//! quests' aliases, over the game's data.

use glam::Vec3;
use sky_ai::{Activity, AiHost, Location, ProcedureKind, Target};
use sky_game::ai::{GameHost, RefCache, load_package};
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
        let rt_has = s.ai().is_some_and(|ai| {
            ai.driver
                .ai
                .actors()
                .iter()
                .any(|a| ai.driver.ai.scene_package(a.reference) == Some(RUN_TO_FARENGAR))
        });
        rt_has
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

/// Ralof's `MQ102RalofEscortPlayerToRiverwood` (template
/// `EscortPlayerWhenNear`), with the player beside him: he escorts her,
/// waiting when she does not follow, instead of running ahead.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guide_waits_for_the_player_he_escorts() {
    const MQ102B: GlobalFormId = GlobalFormId(0x0002_610A);
    const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
    const RALOF: GlobalFormId = GlobalFormId(0x0002_BF9E);
    const ESCORT: GlobalFormId = GlobalFormId(0x0005_4219);
    // On the road into Riverwood: a marker there, and where it stands.
    const ROAD: GlobalFormId = GlobalFormId(0x0010_9C30);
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
    let ralof = |r: &Headless| {
        let ai = &r.session.ai()?.driver.ai;
        let a = ai.actor(RALOF)?;
        Some((
            a.package()?.id,
            a.procedure_kind()?.clone(),
            a.feet(),
            a.activity()?,
        ))
    };
    r.until("Ralof's escort", 60, |s, _| {
        s.ai()
            .and_then(|ai| ai.driver.ai.actor(RALOF)?.package())
            .is_some_and(|p| p.id == ESCORT)
    });
    let (_, kind, from, _) = ralof(&r).expect("Ralof");
    assert_eq!(kind, ProcedureKind::Escort);
    // The player stays: he goes on ahead a little and waits.
    r.wait(900);
    let (_, _, at, doing) = ralof(&r).expect("Ralof");
    let ahead = at.truncate().distance(r.feet().truncate());
    eprintln!("from {from} to {at}, {ahead} ahead, {doing:?}");
    assert!(ahead < 800.0, "he ran ahead: {ahead}");
    assert_eq!(doing, Activity::Going, "waiting is not arriving");
    // Beside him again, he goes on.
    let player = rt(&mut r).player();
    move_to(rt(&mut r), player, RALOF);
    r.wait(300);
    let (_, _, on, _) = ralof(&r).expect("Ralof");
    assert!(on.distance(at) > 200.0, "he stayed at {at}: {on}");
}

/// `ObjectReference.MoveTo`.
fn move_to(rt: &mut Runtime, who: GlobalFormId, to: GlobalFormId) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let to = Value::Object(object(to));
    rt.vm_mut().call_method(object(who), "MoveTo", vec![to]);
    rt.run_ops(1_000_000);
}
