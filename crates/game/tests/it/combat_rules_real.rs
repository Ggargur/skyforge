//! The block and power attack perks' rules with the game's records and
//! graphs: `SKYRIM_DATA=... cargo test -p sky-game --test it
//! combat_rules_real:: -- --ignored --nocapture`

use sky_game::player::Act;
use sky_game::session::{Input, Session};
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::Cast;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn say(r: &mut Headless, line: &str) {
    r.session.console_checked(line).expect(line);
}

fn add_perk(r: &mut Headless, perk: u32) {
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    assert!(rt.add_perk(me, GlobalFormId::new(0, perk)));
}

/// A sword in hand and drawn, on open ground.
fn armed() -> Option<Headless> {
    let mut r = start(Place::Grid("Tamriel", (4, -3)), |_| {})?;
    // Stamina is none of the question.
    say(&mut r, "tgm");
    // Through trees and rocks: a sprint is one that gets somewhere.
    say(&mut r, "tcl");
    say(&mut r, "player.additem IronSword 1");
    say(&mut r, "player.equipitem IronSword");
    r.wait(5);
    r.step(&Input::act(Act::Ready));
    r.wait(90);
    Some(r)
}

/// What the graph raises and the states it goes through in the two
/// seconds after `act`, and the event of the swing it started, if it
/// was one out of a sprint.
fn swing(r: &mut Headless, act: Act) -> (Option<&'static str>, Vec<String>) {
    r.step(&Input::act(act));
    let ai = r.session.ai().expect("ai");
    let sprint = (ai.driver.combat.player_swinging()).and_then(|s| s.sprint);
    let mut raised = Vec::new();
    for _ in 0..120 {
        r.wait(1);
        let graph = r.session.ai().and_then(|a| a.driver.player_graph());
        let graph = graph.expect("graph");
        raised.extend(graph.raised_events().map(str::to_owned));
        // With the states it went through.
        raised.extend(graph.states());
    }
    (sprint, raised)
}

/// With `CriticalCharge` the attacks out of a sprint are the sprint's,
/// which the player's graph plays to its hit; without it they are the
/// usual ones.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn critical_charge_gives_the_attacks_out_of_a_sprint() {
    let Some(mut r) = armed() else { return };
    let sprinting = |r: &mut Headless, act| {
        r.step(&Input::act(Act::Stop));
        r.wait(90);
        r.step(&Input::act(Act::Sprint));
        r.wait(45);
        swing(r, act)
    };
    let (event, _) = sprinting(&mut r, Act::Power);
    assert_eq!(event, None, "no perk yet");
    add_perk(&mut r, 0x000c_b406);
    for (act, want, state) in [
        (
            Act::Power,
            "attackPowerStart_Sprint",
            "AttackPowerForwardSprint",
        ),
        (Act::Attack, "attackStartSprint", "AttackForwardSprint"),
    ] {
        let (event, raised) = sprinting(&mut r, act);
        assert_eq!(event, Some(want));
        let hit = raised.iter().any(|e| e.eq_ignore_ascii_case("HitFrame"));
        assert!(hit, "{want}: {raised:?}");
        assert!(raised.iter().any(|s| s == state), "{want}: {raised:?}");
    }
}

/// `VoiceDisarm1` on `who`, as the shout's blast puts it.
fn disarm(r: &mut Headless, who: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let item = rt.magic_item(GlobalFormId::new(0, 0x0008_bb27)).unwrap();
    rt.apply_magic(Cast {
        item: &item,
        target: who,
        caster: None,
        seconds: None,
        splash: false,
    });
    r.wait(5);
}

fn count(r: &Headless, who: GlobalFormId, form: u32) -> u32 {
    let rt = r.session.runtime().expect("runtime");
    let inv = rt.peek_inventory(who);
    inv.items
        .get(&GlobalFormId::new(0, form))
        .copied()
        .unwrap_or(0)
}

/// The iron sword.
const SWORD: u32 = 0x0001_2eb7;

/// The drawn weapon falls into the world, the player's and an NPC's; a
/// sheathed one stays. An NPC with no other raises its fists.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_disarm_takes_the_drawn_weapon() {
    let Some(mut r) = armed() else { return };
    let me = r.session.runtime().expect("runtime").player();
    r.step(&Input::act(Act::Ready));
    r.wait(90);
    disarm(&mut r, me);
    assert_eq!(count(&r, me, SWORD), 1, "sheathed");
    r.step(&Input::act(Act::Ready));
    r.wait(90);
    disarm(&mut r, me);
    assert_eq!(count(&r, me, SWORD), 0);

    let bandit = GlobalFormId::new(0, 0x0003_9cf5);
    let rt = r.session.runtime_mut().expect("runtime");
    let placed = rt.place_at(bandit, me, 1).expect("the bandit");
    r.wait(60);
    r.step(&Input::act(Act::Provoke));
    let drawn = |s: &Session<_>| {
        let combat = &s.ai()?.driver.combat;
        let gear = combat.gear(placed)?.weapon.as_ref()?.form;
        combat.fighter(placed)?.drawn.then_some(gear)
    };
    r.until("a drawn foe", 30, |s, _| drawn(s).is_some());
    // Its graph takes no `Unequip` while the weapon still comes out.
    r.wait(60);
    let (id, weapon) = (placed, drawn(&r.session).expect("its weapon"));
    let rt = r.session.runtime_mut().expect("runtime");
    rt.fill_inventory(id);
    for (form, n) in rt.inventory(id).items.into_iter().collect::<Vec<_>>() {
        if form != weapon {
            rt.remove_item(id, form, n);
        }
    }
    disarm(&mut r, id);
    let ai = r.session.ai().expect("ai");
    let held = ai.driver.combat.gear(id).and_then(|g| g.weapon.as_ref());
    assert_ne!(held.map(|w| w.form), Some(weapon), "still in hand");
    let right = |s: &Session<_>| s.ai()?.driver.animator(id)?.variable("iRightHandType");
    r.until("its fists", 30, |s, _| right(s) == Some(0.0));
}

/// Block Runner sets the graph's boolean, and with it the raised guard
/// walks as fast as the Shield Charge movement type; without the perk
/// it is false again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn block_runner_sets_the_graph_boolean() {
    let Some(mut r) = armed() else { return };
    say(&mut r, "player.additem ArmorIronShield 1");
    say(&mut r, "player.equipitem ArmorIronShield");
    let flag = |r: &mut Headless| {
        r.wait(5);
        let graph = r.session.ai().and_then(|a| a.driver.player_graph());
        graph.expect("graph").variable("bPerkShieldCharge")
    };
    let guarded_speed = |r: &mut Headless| {
        r.step(&Input::act(Act::Stop));
        r.step(&Input::act(Act::Block));
        r.step(&Input::act(Act::Forward));
        r.wait(90);
        let from = r.feet();
        r.wait(60);
        let moved = r.feet().distance(from);
        r.step(&Input::act(Act::Unblock));
        moved
    };
    assert_eq!(flag(&mut r), Some(0.0));
    let slow = guarded_speed(&mut r);
    add_perk(&mut r, 0x0010_6253);
    assert_eq!(flag(&mut r), Some(1.0));
    let fast = guarded_speed(&mut r);
    eprintln!("a second behind a raised shield: {slow:.0}, with Block Runner {fast:.0}");
    assert!(fast > slow * 1.5, "{slow} {fast}");
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.remove_perk(me, GlobalFormId::new(0, 0x0010_6253));
    assert_eq!(flag(&mut r), Some(0.0));
}
