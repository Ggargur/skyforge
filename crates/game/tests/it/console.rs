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

/// Over the game's data: a real quest, the player's gear and a reference
/// picked, which a load forgets.
#[test]
#[ignore = "needs the game's data"]
fn the_readers_answer_over_the_games_data() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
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
