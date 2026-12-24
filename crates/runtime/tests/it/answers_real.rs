//! Shipped scripts whose answer a native now gives: a farmer pays for wheat
//! by its value (`GetGoldValue`), Jorgen's house is opened
//! (`SetPublic`), a caravan's soldiers are counted
//! (`GetRefTypeAliveCount`). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it answers_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// `FavorJobsGatherWheat`: a farmer buys the wheat the player picked.
const WHEAT_JOB: GlobalFormId = GlobalFormId(0x000A_8007);
const DA07: GlobalFormId = GlobalFormId(0x0002_40B8);
const GOLD: GlobalFormId = GlobalFormId(0xF);
const FARMER: GlobalFormId = GlobalFormId(0x0001_A6D1);

fn frames(rt: &mut Runtime) {
    for _ in 0..30 {
        rt.advance_time(Duration::from_millis(16), false, 0.0);
        rt.run_ops(200_000);
    }
}

fn game() -> Option<(Arc<World<'static>>, Runtime, MemoryLog)> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world.clone(), Archives(vfs), log.clone());
    rt.start_new_game().expect("startup");
    frames(&mut rt);
    Some((world, rt, log))
}

fn fragment(rt: &mut Runtime, quest: GlobalFormId, script: &str, name: &str) {
    let quest = ObjRef::new(form_handle(quest), script);
    rt.vm_mut().call_method(quest, name, Vec::new());
    frames(rt);
}

#[test]
#[ignore]
fn a_farmer_pays_for_the_wheat_by_its_value() {
    let Some((world, mut rt, log)) = game() else {
        return;
    };
    let script = "FavorJobsGatherWheatScript";
    rt.attach_form(WHEAT_JOB);
    let property =
        |rt: &Runtime, name: &str| match rt.vm().get_variable(form_handle(WHEAT_JOB), script, name)
        {
            Some(Value::Object(o)) => GlobalFormId(o.handle.0),
            other => panic!("{name}: {other:?}"),
        };
    let wheat = property(&rt, "::Wheat_var");
    let value = world.item_info(wheat).expect("an item").value;
    let player = rt.player();
    rt.add_item(player, wheat, 3);
    let before = rt.item_count(player, GOLD);
    // A farmer of the job: Severin Pelagia in Whiterun.
    let farmer = ObjRef::new(form_handle(FARMER), "Actor");
    let quest = ObjRef::new(form_handle(WHEAT_JOB), script);
    rt.vm_mut()
        .call_method(quest, "SellWheat", vec![Value::Object(farmer)]);
    frames(&mut rt);
    let paid = rt.item_count(player, GOLD) - before;
    assert_eq!(paid, 3 * u32::try_from(value).expect("a value"));
    assert!(paid > 0);
    assert_eq!(rt.item_count(player, wheat), 0);
    assert!(
        !log.text()
            .contains("Unbound native function \"GetGoldValue\"")
    );
}

#[test]
#[ignore]
fn jorgens_house_opens_to_the_player() {
    let Some((_, mut rt, _)) = game() else {
        return;
    };
    let script = "QF_DA07_000240B8";
    rt.attach_form(DA07);
    let property = "::MorthalJorganandLamisHouse_var";
    let cell = match rt.vm().get_variable(form_handle(DA07), script, property) {
        Some(Value::Object(o)) => GlobalFormId(o.handle.0),
        other => panic!("{other:?}"),
    };
    assert!(rt.private_cell(cell));
    fragment(&mut rt, DA07, script, "Fragment_42");
    assert!(!rt.private_cell(cell));
}

#[test]
#[ignore]
fn a_caravans_soldiers_are_counted_though_its_list_lacks_them() {
    let Some((world, mut rt, _)) = game() else {
        return;
    };
    let ref_type = world
        .ids_with_signature(*b"LCRT")
        .into_iter()
        .find(|&id| edid(&world, id) == "CWMission07SoldierEnemy")
        .expect("the ref type");
    // The caravan's six soldiers: persistent, with the ref type, in no
    // list, and disabled by their enable parent until the mission.
    let location = GlobalFormId(0x0002_16A7);
    rt.set_disabled(GlobalFormId(0x000D_DE8A), false);
    let count = |rt: &mut Runtime| {
        let t = Value::Object(ObjRef::new(form_handle(ref_type), "LocationRefType"));
        let at = ObjRef::new(form_handle(location), "Location");
        let call = rt.vm_mut().call_method(at, "GetRefTypeAliveCount", vec![t]);
        rt.run_ops(10_000);
        match rt.vm_mut().take_result(call) {
            Some(Value::Int(n)) => n,
            other => panic!("{other:?}"),
        }
    };
    let started = Instant::now();
    let n = count(&mut rt);
    let first = started.elapsed();
    let started = Instant::now();
    assert_eq!(count(&mut rt), n);
    println!(
        "{n} alive; the first count {first:?}, the next {:?}",
        started.elapsed()
    );
    assert_eq!(n, 6, "the script would have ended the mission at 0");
}

fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            sky_esp::Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"EDID")
                .map(|s| sky_records::field::text(s.data).into_owned())
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or_default()
}
