//! The console's command layer over a headless session: what it answers
//! over the synthetic cell, and (ignored) over the game's data.

use crate::common;

use common::real::{self, Place};
use common::{Headless, boot};
use sky_loadorder::GlobalFormId;
use sky_world::testutil as fx;

fn ready() -> Headless {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.wait(2);
    r
}

/// The string tables are read by a thread: until they are in, the console
/// names a form by its editor id.
fn wait_for_names(r: &mut Headless) {
    r.until("the string tables", 120, |s, _| !s.names_pending());
}

fn has(r: &mut Headless, line: &str, part: &str) {
    let reply = r.session.console(line);
    assert!(reply.contains(part), "{line}: {reply}");
}

#[test]
fn a_line_is_answered_and_nothing_typed_panics() {
    let mut r = ready();
    has(&mut r, "help", "getstage <quest>");
    has(&mut r, "TGM", "tgm: not done yet");
    has(&mut r, "xyzzy 1", "unknown command: xyzzy");
    assert_eq!(r.session.console("   "), "");
    has(&mut r, &"a".repeat(10_000), "too long");
    for line in [
        "getpos x",
        "player.getpos",
        "player.getpos w",
        "player.getav nonsense",
        "prid ffffffff",
        "prid fe000800",
        "prid 0",
        "prid -1",
        "prid 800",
        "getstage 800",
        "zz.getpos x",
        "player.showinventory extra",
        "a05.getav",
        "\"",
        ".",
        "player.",
    ] {
        let reply = r.session.console(line);
        assert!(!reply.starts_with("frame"), "{line}: {reply}");
    }
}

#[test]
fn the_readers_say_where_things_stand() {
    let mut r = ready();
    let state = r.session.console("state");
    for part in ["place interior Inn", "health ", "menu none", "combat no"] {
        assert!(state.contains(part), "{state}");
    }
    has(&mut r, "player.getav Health", "health >> ");
    has(&mut r, "player.getpos Z", "GetPos >> ");
    // The chest, by prid; then the line needs no prefix.
    has(&mut r, "showinventory", "no reference picked");
    let chest = format!("{:X}", fx::INN_CHEST);
    has(&mut r, &format!("prid {chest}"), "selected Chest");
    let x = r.session.console("getpos x");
    assert_eq!(x, "GetPos >> 0.00");
    has(&mut r, "getav health", "not an actor");
}

/// The commands that change the game, on what the synthetic cell has.
#[test]
fn the_commands_change_the_game_and_refuse_the_rest() {
    let mut r = ready();
    let cellar = format!("{:X}", fx::INN_CELLAR_DOOR);
    has(&mut r, &format!("{cellar}.unlock"), "unlocked");
    has(&mut r, &format!("{cellar}.unlock"), "not locked");
    has(&mut r, "player.setav carryweight 1e39", "not a number");
    has(&mut r, "player.setav carryweight NaN", "not a number");
    has(&mut r, "player.setav nonsense 1", "no actor value");
    has(
        &mut r,
        "player.setav carryweight 1234",
        "carryweight set to 1234",
    );
    has(&mut r, "player.getav carryweight", "carryweight >> 1234");
    has(&mut r, "player.kill", "killed");
    has(&mut r, "player.kill", "dead already");
    // Before the death is seen, the player can be brought back.
    has(&mut r, "player.resurrect", "resurrected");
    has(&mut r, "player.getav health", "health >> ");
    // The player stands by a reference of the cell.
    let bottle = format!("{:X}", fx::INN_BOTTLE);
    has(
        &mut r,
        &format!("player.moveto {bottle} 1e30 0 0"),
        "no place",
    );
    has(&mut r, &format!("player.moveto {bottle} 0 0"), "x y z");
    has(
        &mut r,
        &format!("player.moveto {bottle} 0 -30 0"),
        "moving to",
    );
    has(&mut r, &format!("player.moveto {bottle}"), "not now");
    r.wait(3);
    has(&mut r, "player.getpos x", "GetPos >> 60.00");
    has(&mut r, "player.getpos y", "GetPos >> -30.00");
    for line in [
        "coc Inn",
        "coc nowhere",
        "coc",
        "fw nothing",
        "fw nothing 2",
        "setstage nothing 1",
        "player.additem gold 1",
        "player.addspell flames",
        "player.equipitem F",
    ] {
        let reply = r.session.console(line);
        assert!(reply.contains(": "), "{line}: {reply}");
    }
    let chest = format!("{:X}", fx::INN_CHEST);
    for command in [
        "equipitem F",
        "addspell F",
        "kill",
        "resurrect",
        "setav health 1",
    ] {
        has(&mut r, &format!("{chest}.{command}"), "not an actor");
    }
    has(
        &mut r,
        &format!("{chest}.moveto player"),
        "only player.moveto",
    );
    has(&mut r, "player.kill", "killed");
    r.wait(2);
    has(&mut r, "player.resurrect", "the last save loads");
    has(&mut r, "coc Inn", "coc: ");
}

/// Over the game's data: the items, spells, stages, weather and trips the
/// commands give, which a quicksave and quickload keep.
#[test]
#[ignore = "needs the game's data"]
fn the_commands_change_the_game_over_the_games_data() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    wait_for_names(&mut r);
    has(&mut r, "player.additem F 100", "added 100 of Gold");
    has(&mut r, "player.additem gold001 -1", "above 0");
    has(&mut r, "player.additem 13480 1", "no item");
    // A leveled list is rolled, as `AddItem` does.
    has(&mut r, "player.additem LItemFoodInnCommon 3", "added 3 of");
    has(&mut r, "player.equipitem IronSword", "equipped Iron Sword");
    has(&mut r, "player.equipitem F", "no item to wear");
    has(&mut r, "player.addspell 43324", "added Candlelight");
    has(&mut r, "player.addspell Candlelight", "already");
    has(&mut r, "player.setav onehanded 55", "set to 55");
    has(&mut r, "setstage MQ103 10", "stage 10 set");
    has(&mut r, "setstage MQ103 10", "done already");
    has(&mut r, "setstage MQ103 11", "not there");
    has(&mut r, "13486.kill", "killed");
    has(&mut r, "13486.resurrect", "resurrected");
    has(&mut r, "13486.equipitem ArmorIronCuirass", "equipped");
    has(&mut r, "fw SkyrimStormRain 1", "weather");
    // A chest nobody opened keeps what its record gives it.
    has(
        &mut r,
        "78C0F.additem F 4294967295",
        "added 1000000 of Gold",
    );
    has(&mut r, "78C0F.inv", "(00034CDF)");
    // Delphine is essential: she goes down instead.
    has(&mut r, "13485.kill", "goes down");
    let check = |r: &mut Headless| {
        has(r, "player.showinventory", "100 - Gold");
        has(r, "player.showinventory", "Iron Sword (00012EB7), equipped");
        has(r, "getstage MQ103", "GetStage >> 10");
        has(r, "player.getav onehanded", "onehanded >> 55");
        has(r, "13486.getav health", "health >> ");
        has(r, "13486.kill", "killed");
        has(r, "13486.resurrect", "resurrected");
        let rt = r.session.runtime_mut().expect("runtime");
        let me = rt.player();
        assert_eq!(rt.has_spell(me, GlobalFormId::new(0, 0x43324)), Some(true));
        let weather = rt.weather_state();
        assert!(weather.overridden);
    };
    check(&mut r);
    r.quicksave();
    r.quickload();
    check(&mut r);
    // To an exterior cell by its editor id, then into a dungeon.
    has(&mut r, "coc Riverwood", "to Riverwood");
    r.until("the trip outdoors", 1800, |s, _| {
        s.console("state").contains("worldspace Tamriel")
    });
    r.wait(2);
    has(&mut r, "coc BleakFallsBarrow01", "to BleakFallsBarrow01");
    r.until("the trip into the barrow", 1800, |s, _| {
        s.console("state").contains("interior BleakFallsBarrow01")
    });
    r.wait(2);
    // To himself is where he is.
    has(&mut r, "player.moveto player", "moving to");
    r.wait(3);
    has(&mut r, "state", "interior BleakFallsBarrow01");
    // Back beside Orgnar, in the inn.
    has(&mut r, "player.moveto 13486", "moving to");
    r.until("the trip to the inn", 1800, |s, _| {
        s.console("state")
            .contains("interior RiverwoodSleepingGiantInn")
    });
}

/// Over the game's data: a real quest, the player's gear and a reference
/// picked, which a load forgets.
#[test]
#[ignore = "needs the game's data"]
fn the_readers_answer_over_the_games_data() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    wait_for_names(&mut r);
    has(&mut r, "getstage mq103", "GetStage >> ");
    let rt = r.session.runtime_mut().expect("runtime");
    let gold = GlobalFormId::new(0, 0xF);
    let me = rt.player();
    rt.add_item(me, gold, 100);
    let quest = GlobalFormId::new(0, 0x000D_0800);
    assert!(rt.set_stage(quest, 10));
    has(&mut r, "getstage D0800", "GetStage >> 10");
    has(&mut r, "sqs MQ103", "10: 1");
    has(&mut r, "sqv MQ103", "QF_MQ103_000D0800.");
    has(&mut r, "player.showinventory", "100 - Gold (0000000F)");
    // Nobody opened Orgnar's pockets or the inn's merchant chest: their
    // records say what is in them, and looking moves nothing in.
    has(&mut r, "13486.showinventory", ", equipped");
    has(&mut r, "78C0F.inv", "(00034CDF)");
    let rt = r.session.runtime_mut().expect("runtime");
    for holder in [0x13486, 0x78C0F] {
        assert!(!rt.is_filled(GlobalFormId::new(0, holder)), "{holder:x}");
    }
    has(&mut r, "prid 14", "selected");
    has(&mut r, "getav OneHanded", "onehanded >> ");
    r.quicksave();
    r.quickload();
    // The console's pick is the game's: a load forgets it.
    has(&mut r, "getpos x", "no reference picked");
    has(&mut r, "getstage MQ103", "GetStage >> 10");
}
