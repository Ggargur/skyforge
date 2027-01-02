//! The console's command layer over a headless session: what it answers
//! over the synthetic cell, and (ignored) over the game's data.

use crate::common;

use common::real::{self, Place};
use common::{Headless, boot};
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_world::testutil as fx;
use winit::keyboard::KeyCode;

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
    has(&mut r, "TIM", "tim: not done yet");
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

/// `near` lists what is round the player, nearest first, and `frames` the
/// frames the viewer counted (here the test counts them).
#[test]
fn near_and_frames_read_what_is_round_and_what_a_frame_costs() {
    let mut r = ready();
    let chest = format!("{:08X}", fx::INN_CHEST);
    let all = r.console("near 1e30");
    assert!(all.contains(&chest), "{all}");
    let distances: Vec<f32> = (all.lines().skip(1))
        .map(|l| {
            l.rsplit(", ")
                .nth(2)
                .expect("distance")
                .parse()
                .expect("number")
        })
        .collect();
    assert!(distances.is_sorted() && distances.len() > 1, "{all}");
    let chests = r.console("near 1e30 cont");
    let line = chests.lines().nth(1).expect("the chest");
    assert!(
        line.starts_with(&chest) && line.contains("CONT, "),
        "{chests}"
    );
    assert_eq!(r.console("near 1e30 CONT"), chests);
    assert_eq!(r.console("near 0"), "0 within 0 units");
    assert!(r.console("near 1e30 nosuch").starts_with("0 within"));
    for bad in [
        "near -1",
        "near NaN",
        "near inf",
        "near 1 cont 2",
        "frames 0",
        "frames -1",
        "frames x",
    ] {
        assert!(r.session.console_checked(bad).is_err(), "{bad}");
    }
    assert!(r.session.console_checked("frames").is_err(), "none yet");
    sky_game::frame_parts::end_frame(std::time::Duration::from_millis(20));
    has(&mut r, "frames 5", "last 1 frames: 50.0 frames a second");
    assert!(r.session.console_checked("frames parts").is_err(), "off");
    r.console("frames parts on");
    sky_game::frame_parts::end_frame(std::time::Duration::from_millis(60));
    has(
        &mut r,
        "frames PARTS",
        "1 frames, 1 over 25 ms, 1 over 50 ms",
    );
    assert!(r.session.console_checked("frames parts maybe").is_err());
    r.console("frames parts off");
    assert!(r.session.console_checked("frames parts").is_err(), "off");
    assert_eq!(r.console("slowdisk 2.5"), "cells load up to 2.5 s late");
    for bad in ["slowdisk", "slowdisk -1", "slowdisk 61", "slowdisk NaN"] {
        assert!(r.session.console_checked(bad).is_err(), "{bad}");
    }
}

/// `tgm`: nothing harms the player and nothing is spent. `tcl`: no fall, and
/// the movement keys take him along the look. A load ends both.
#[test]
fn god_mode_and_no_collision_are_the_players_and_a_load_ends_them() {
    let mut r = ready();
    r.let_the_player_go();
    r.quicksave();
    let me = r.session.runtime().expect("runtime").player();
    let av = |r: &Headless, name| r.session.runtime().expect("runtime").actor_value(me, name);
    let costs = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_voice_recovery(me, 30.0);
        rt.damage_health(me, None, 5.0);
        rt.spend_magicka(me, 5.0);
        rt.spend_stamina(me, 5.0);
        rt.voice_recovery(me)
    };
    assert_eq!(r.console("tgm"), "god mode on");
    let before = ["health", "magicka", "stamina"].map(|n| av(&r, n));
    assert_eq!(costs(&mut r), 0.0);
    assert_eq!(["health", "magicka", "stamina"].map(|n| av(&r, n)), before);
    // A script's damage is not kept off.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.damage_actor_value(me, "health", 5.0);
    assert_eq!(av(&r, "health"), before[0].map(|h| h - 5.0));

    assert_eq!(r.console("tcl"), "collision off");
    r.wait(1);
    let from = r.feet();
    r.wait(20);
    assert!(
        r.feet().distance(from) < 1.0,
        "no gravity: {:?}",
        r.feet() - from
    );
    r.console("player.setangle x -60");
    r.hold(KeyCode::KeyW, 40);
    let up = r.feet() - from;
    assert!(up.z > 30.0 && up.z > up.truncate().length(), "{up}");
    r.hold(KeyCode::KeyS, 10);
    assert!(r.feet().z - from.z < up.z, "back is down the look");
    // With no stamina left he sprints on (left Alt).
    let went = |r: &mut Headless| {
        let from = r.feet();
        r.hold(KeyCode::KeyW, 20);
        r.feet().distance(from)
    };
    let run = went(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.damage_actor_value(me, "stamina", 1e6);
    assert_eq!(rt.spend_stamina(me, 5.0), 0.0, "nothing to give back");
    r.step(&Input::press(KeyCode::AltLeft));
    let sprint = went(&mut r);
    r.step(&Input::release(KeyCode::AltLeft));
    assert!(sprint > run * 1.1, "{sprint} {run}");

    let chest = format!("{:X}", fx::INN_CHEST);
    has(&mut r, &format!("{chest}.tcl"), "only the player's");
    has(&mut r, &format!("{chest}.tgm"), "only the player's");

    // The save was made with neither on.
    r.tap(KeyCode::F9);
    r.until("the load", 120, |s, _| !s.changing_place());
    r.wait(2);
    let god = r.session.runtime().expect("runtime").god();
    assert!(!god, "a load ends god mode");
    assert!(costs(&mut r) > 0.0);
    assert_eq!(r.console("tcl"), "collision off");
    assert_eq!(r.console("tcl"), "collision on");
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

#[test]
#[should_panic(expected = "not done yet")]
fn a_test_s_console_line_that_is_refused_fails_the_test() {
    ready().console("tim");
}

#[test]
fn set_moves_the_clock_and_a_load_keeps_the_hour() {
    let mut r = ready();
    r.console("set GameHour to 21.5");
    r.wait(2);
    assert!(r.console("state").contains("hour 21.5"));
    r.console("set gamedayspassed to 30");
    r.wait(2);
    assert!(r.console("state").contains("day 30, hour 21.5"));
    r.console("set timescale to 3600");
    r.wait(2);
    assert!(!r.console("state").contains("hour 21.50"));
    r.console("set timescale to 0");
    let still = r.console("state");
    r.wait(5);
    let hour = |s: &str| s.lines().last().map(str::to_owned);
    assert_eq!(hour(&r.console("state")), hour(&still));
    r.console("set gamehour to -1");
    assert!(r.console("state").contains("hour 23.00"));
    r.quicksave();
    r.console("set gamehour to 5");
    r.tap(KeyCode::F9);
    r.until("the load", 60, |s, _| {
        !s.console("state").contains("hour 5.")
    });
    r.wait(2);
    // The hour is the save's; the time scale the launch's again.
    let state = r.console("state");
    assert!(state.contains("day 30, hour 23."), "{state}");
    r.wait(300);
    assert_ne!(hour(&r.console("state")), hour(&state));
    for line in [
        "set gamehour 9",
        "set gamehour to",
        "set gamehour to NaN",
        "set gamehour to 1e39",
        "set timescale to -1",
        "set timescale to 1e30",
        "set gamedayspassed to -1",
        "set gamedayspassed to 1e30",
        "set nothing to 1",
    ] {
        assert!(r.session.console_checked(line).is_err(), "{line}");
    }
}

#[test]
fn the_player_turns_to_what_is_named_and_activates_it() {
    let mut r = ready();
    r.console("player.setangle z 90");
    assert!(r.console("state").contains("facing 90"));
    r.console("player.setangle z -90");
    assert!(r.console("state").contains("facing 270"));
    r.console("player.setangle x 30");
    assert!((r.session.camera().pitch + 30f32.to_radians()).abs() < 1e-3);
    r.console("player.setangle x -1000");
    assert!(r.session.camera().pitch < 1.6);
    let chest = format!("{:X}", fx::INN_CHEST);
    r.console(&format!("lookat {chest}"));
    // The crosshair's ray passes through the chest's position.
    let c = r.session.camera();
    let at = r.session.runtime().expect("runtime");
    let p = at
        .placement(GlobalFormId::new(0, fx::INN_CHEST))
        .expect("placed");
    let to = glam::Vec3::from(p.position) - c.position;
    assert!(c.forward().angle_between(to) < 0.3, "{c:?} {to}");
    for line in [
        "player.setangle y 1",
        "player.setangle z inf",
        &format!("{chest}.setangle z 1"),
        "lookat player",
        "lookat 0",
        "player.activate",
        &format!("{chest}.activate {chest}"),
    ] {
        assert!(r.session.console_checked(line).is_err(), "{line}");
    }
    let cellar = format!("{:X}", fx::INN_CELLAR_DOOR);
    r.console(&format!("{cellar}.unlock"));
    let said = r.console(&format!("{cellar}.activate"));
    assert!(said.contains("activated"), "{said}");
}

/// Over the game's data: the crosshair comes to what `lookat` names (a
/// thing on a table, a person), and `activate` does what the key does with
/// it: takes it, sits down, goes through a door.
#[test]
#[ignore = "needs the game's data"]
fn lookat_puts_the_crosshair_on_it_and_activate_uses_it() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    wait_for_names(&mut r);
    // A tankard, then Orgnar behind his counter.
    for (what, name) in [("60129", "Tankard"), ("13486", "Orgnar")] {
        r.console(&format!("player.moveto {what} 90 0 0"));
        r.until("the player to stand", 300, |s, _| s.stands());
        r.wait(60);
        r.console(&format!("lookat {what}"));
        r.wait(20);
        let state = r.console("state");
        let on = state
            .lines()
            .find(|l| l.starts_with("crosshair "))
            .unwrap_or_default();
        assert!(on.contains(name) && !on.contains('<'), "{state}");
    }
    // In third person the camera stands behind: one `lookat` is enough.
    r.tap(KeyCode::KeyF);
    r.wait(10);
    r.console("lookat 13486");
    r.wait(20);
    let state = r.console("state");
    assert!(state.contains("crosshair Orgnar"), "{state}");
    r.tap(KeyCode::KeyF);
    r.console("player.moveto 60129 90 0 0");
    r.wait(10);
    r.console("60129.activate");
    r.wait(10);
    assert!(r.console("player.inv").contains("Tankard"));
    // It is gone from the table: not to be had twice.
    assert!(r.session.console_checked("60129.activate").is_err());
    assert!(r.session.console_checked("lookat 60129").is_err());
    r.console("36341.activate");
    let chair = sky_ai::furniture::Seat {
        furniture: GlobalFormId::new(0, 0x36341),
        marker: 0,
    };
    r.until("him to sit", 600, |s, _| {
        s.ai()
            .is_some_and(|a| a.driver.ai.furniture.user(chair) == Some(GlobalFormId(0x14)))
    });
    r.console("13419.activate");
    r.until("the way out", 1800, |s, _| {
        s.console("state").contains("worldspace Tamriel")
    });
    // Outdoors, the clock and the sky take the hour.
    r.console("set gamehour to 2");
    r.wait(5);
    assert!(r.console("state").contains("hour 2.0"));
}

/// Over the game's data: what `ai` says of Orgnar, who works at the inn's
/// counter, and of one in a scene's quest nobody runs here.
#[test]
#[ignore = "needs the game's data"]
fn ai_says_what_somebody_is_doing() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    wait_for_names(&mut r);
    r.until("Orgnar's package", 120, |s, _| {
        s.console("ai 13486").contains("\npackage ") && s.console("ai 13486").contains("clips ")
    });
    let said = r.console("ai 13486");
    println!("{said}");
    for part in [
        "Orgnar (00013486): alive, at ",
        "package ",
        "procedure ",
        "move ",
        "furniture held ",
        "fight: target none",
        "left hand ",
        "states ",
        ".hkx ",
    ] {
        assert!(
            said.to_lowercase().contains(&part.to_lowercase()),
            "{part}: {said}"
        );
    }
    assert!(!said.contains("package none"), "{said}");
    r.console("13486.kill");
    r.wait(5);
    assert!(r.console("ai 13486").starts_with("Orgnar (00013486): dead"));
    // Ralof, far from here.
    assert!(r.console("ai 2BF9E").contains("not run by the AI"));
    for line in ["ai player", "ai 60129", "ai zzz", "ai"] {
        assert!(r.session.console_checked(line).is_err(), "{line}");
    }
}
