//! The packages scenes give their actors, and the group packages of the
//! quests' aliases, over the game's data.

use glam::Vec3;
use sky_ai::{AiHost, Location, ProcedureKind, Target};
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
