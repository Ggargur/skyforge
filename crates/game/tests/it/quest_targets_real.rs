//! The compass's quest markers on the game's own records. Needs
//! SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::boot::{GameLog, VfsScripts};
use sky_game::quest_targets::QuestMarkers;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_ui::{CompassMarker, QUEST_DOOR_FRAME, QUEST_FRAME};
use sky_world::World;

/// `Skyrim.esm` FormIDs (UESP): "Before the Storm", the worldspaces
/// Tamriel and Whiterun, and Dragonsreach.
const MQ102: GlobalFormId = GlobalFormId(0x4E50D);
const TAMRIEL: GlobalFormId = GlobalFormId(0x3C);
const WHITERUN: GlobalFormId = GlobalFormId(0x1A26F);
const DRAGONSREACH: GlobalFormId = GlobalFormId(0x165A3);

fn game() -> (Arc<World<'static>>, Runtime) {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("load");
    let rt = Runtime::new(
        setup.world.clone(),
        VfsScripts(setup.vfs.clone()),
        GameLog::new(None).expect("log"),
    );
    (setup.world, rt)
}

fn run(rt: &mut Runtime) {
    for _ in 0..200 {
        rt.advance_time(Duration::from_millis(100), false, 0.001);
        rt.update(Duration::from_millis(5));
    }
}

/// Where `door` leads.
fn beyond(world: &World<'_>, door: GlobalFormId) -> GlobalFormId {
    let link = world
        .with_record(door, |info, body| {
            let r = <sky_records::Refr as sky_records::RecordView>::decode(body, false).ok()?;
            let to = r.0.teleport?.destination;
            to.resolve(world.load_order(), info.plugin).ok()
        })
        .and_then(Result::ok)
        .flatten()
        .expect("a load door");
    let cell = world.reference_cell(link).expect("cell");
    world.space_of_cell_id(cell).expect("space")
}

/// The markers once the ways are found.
fn settled(
    markers: &mut QuestMarkers,
    world: &Arc<World<'static>>,
    rt: &mut Runtime,
    from: GlobalFormId,
    at: Vec3,
) -> Vec<CompassMarker> {
    let started = Instant::now();
    loop {
        let shown = markers.compass(world, rt, from, at);
        if !markers.searching() {
            eprintln!("way from {from:?} in {:.2?}: {shown:?}", started.elapsed());
            return shown;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_arrow_leads_from_riverwood_to_the_jarl_through_the_doors() {
    let (world, mut rt) = game();
    rt.start_quest(MQ102);
    // "Talk to the Jarl of Whiterun".
    let quest = ObjRef::new(form_handle(MQ102), "Quest");
    let args = vec![Value::Int(30), Value::Bool(true)];
    rt.vm_mut()
        .call_method(quest, "SetObjectiveDisplayed", args);
    run(&mut rt);
    assert!(rt.set_quest_active(MQ102, true));
    let targets = rt.quest_targets();
    eprintln!("targets: {targets:?}");
    assert_eq!(targets.len(), 1, "the Jarl");
    let jarl = targets[0].reference;
    let cell = rt.parent_cell(jarl).expect("placed");
    assert_eq!(world.space_of_cell_id(cell), Some(DRAGONSREACH));

    // The doors on the way, by their records.
    let none = Default::default();
    let gate = world.door_ways(TAMRIEL, DRAGONSREACH, &none);
    assert!(!gate.is_empty());
    assert!(gate.iter().all(|w| beyond(&world, w.door) == WHITERUN));
    let palace = world.door_ways(WHITERUN, DRAGONSREACH, &none);
    assert!(!palace.is_empty());
    assert!(
        palace
            .iter()
            .all(|w| beyond(&world, w.door) == DRAGONSREACH)
    );

    let mut markers = QuestMarkers::default();
    let riverwood = Vec3::new(20_000.0, -46_000.0, 0.0);
    let shown = settled(&mut markers, &world, &mut rt, TAMRIEL, riverwood);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].frame, QUEST_DOOR_FRAME);
    // Whiterun is north-west of Riverwood.
    assert!((270.0..360.0).contains(&shown[0].bearing), "{shown:?}");
    // Indoors with the target: the Jarl himself.
    let shown = settled(&mut markers, &world, &mut rt, DRAGONSREACH, Vec3::ZERO);
    assert_eq!(shown[0].frame, QUEST_FRAME);
    // And from indoors out to a target outdoors.
    let out = world.door_ways(DRAGONSREACH, TAMRIEL, &none);
    assert!(!out.is_empty());
    assert!(out.iter().all(|w| beyond(&world, w.door) == WHITERUN));
}
