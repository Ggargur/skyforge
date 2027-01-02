//! The claw on Arvel and the Dragonstone on the overlord, on the game's
//! data: each is in its holder's inventory as the reference its alias
//! holds, through looting, a save and load, a drop and the hand-over.
//! Needs SKYRIM_DATA.

use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use crate::common::real::{Place, start};

const MS13: GlobalFormId = GlobalFormId(0x39645);
const CLAW: GlobalFormId = GlobalFormId(0x39647);
const ARVEL_ALIAS: u32 = 1;
const LUCAN_ALIAS: u32 = 0;
const CLAW_ALIAS: u32 = 11;
const MQ103: GlobalFormId = GlobalFormId(0xD0800);
const STONE: GlobalFormId = GlobalFormId(0xDF202);
const BOSS_ALIAS: u32 = 52;
const STONE_ALIAS: u32 = 18;
const MQ104: GlobalFormId = GlobalFormId(0x2610C);

fn runtime(s: &mut Session<FakeAudio>) -> &mut Runtime {
    s.runtime_mut().expect("runtime")
}

fn show(s: &mut Session<FakeAudio>, quest: GlobalFormId, objective: i32) {
    let quest = ObjRef::new(form_handle(quest), "Quest");
    let args = vec![Value::Int(objective), true.into()];
    let rt = runtime(s);
    rt.vm_mut()
        .call_method(quest, "SetObjectiveDisplayed", args);
}

/// Where the objective's markers are.
fn targets(s: &mut Session<FakeAudio>, quest: GlobalFormId, objective: u16) -> Vec<GlobalFormId> {
    let t = runtime(s).objective_targets(quest, objective);
    t.iter().map(|t| t.reference).collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn arvel_carries_the_claw_and_the_overlord_the_stone() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    let rt = runtime(&mut r.session);
    let player = rt.player();
    let alias = |rt: &Runtime, q, a| rt.alias_ref(q, a).expect("filled");

    // MS13 runs from the start.
    let claw = alias(rt, MS13, CLAW_ALIAS);
    let arvel = alias(rt, MS13, ARVEL_ALIAS);
    let lucan = alias(rt, MS13, LUCAN_ALIAS);
    assert_eq!(rt.item_count(arvel, CLAW), 1);
    assert!(rt.is_held(claw));
    assert_eq!(rt.loose_item(claw), None, "not at the web");
    show(&mut r.session, MS13, 10);
    r.wait(30);
    assert_eq!(targets(&mut r.session, MS13, 10), [arvel]);

    // Looted from his body.
    let rt = runtime(&mut r.session);
    assert!(rt.kill_outright(arvel, Some(player)));
    rt.fill_inventory(arvel);
    assert_eq!(rt.item_count(arvel, CLAW), 1, "once");
    assert_eq!(rt.transfer(arvel, player, CLAW, 1), 1);
    show(&mut r.session, MS13, 40);
    r.wait(30);
    assert_eq!(targets(&mut r.session, MS13, 40), [lucan], "back to him");
    r.quicksave();
    r.quickload();
    let rt = runtime(&mut r.session);
    assert_eq!(rt.alias_ref(MS13, CLAW_ALIAS), Some(claw));
    assert_eq!(rt.item_count(arvel, CLAW), 0);
    assert_eq!(rt.item_count(player, CLAW), 1);
    assert_eq!(rt.drop_item(player, CLAW, 1), Some(claw));
    r.wait(30);
    assert_eq!(targets(&mut r.session, MS13, 40), [claw], "lies there");
    let rt = runtime(&mut r.session);
    assert!(rt.pick_up(claw, player).is_some());
    assert_eq!(rt.transfer(player, lucan, CLAW, 1), 1);
    assert!(rt.is_held(claw));
    assert_eq!(rt.item_count(lucan, CLAW), 1);

    // MQ103: the stone, on the barrow's boss.
    assert!(rt.start_quest(MQ103));
    let stone = alias(rt, MQ103, STONE_ALIAS);
    let boss = alias(rt, MQ103, BOSS_ALIAS);
    assert_eq!(rt.item_count(boss, STONE), 1);
    assert!(rt.is_held(stone));
    assert!(rt.set_stage(MQ103, 10));
    r.wait(60);
    show(&mut r.session, MQ103, 50);
    r.wait(30);
    assert_eq!(targets(&mut r.session, MQ103, 50), [boss]);
    let rt = runtime(&mut r.session);
    rt.fill_inventory(boss);
    assert_eq!(rt.item_count(boss, STONE), 1, "once");
    assert_eq!(rt.transfer(boss, player, STONE, 1), 1);
    r.until("stage 180", 60, |s, _| {
        let q = s.runtime().and_then(|rt| rt.quest(MQ103));
        q.is_some_and(|q| q.stages_done.contains(&180))
    });
    let rt = runtime(&mut r.session);
    assert_eq!(rt.drop_item(player, STONE, 1), Some(stone));
    assert!(rt.pick_up(stone, player).is_some());

    // Stage 190's fragment: Farengar has the stone, and on to the dragon.
    assert!(rt.set_stage(MQ103, 190));
    r.until("the stone is handed over", 60, |s, _| {
        let rt = s.runtime_mut().expect("runtime");
        rt.item_count(player, STONE) == 0
    });
    r.wait(30);
    let rt = runtime(&mut r.session);
    assert!(!rt.is_held(stone), "nobody has it any more");
    assert!(rt.is_disabled(stone), "deleted, not lying about");
    let q = rt.quest(MQ103).expect("running");
    assert!(q.objectives.get(&80).is_some_and(|o| o.completed));
    assert!(rt.quest(MQ104).is_some_and(|q| q.stages_done.contains(&10)));
}
