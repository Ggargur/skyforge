//! The block and power attack perks' rules with the game's records and
//! graphs: `SKYRIM_DATA=... cargo test -p sky-game --test it
//! combat_rules_real:: -- --ignored --nocapture`

use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;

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
        (Act::Power, "attackPowerStart_Sprint", "AttackPowerForwardSprint"),
        (Act::Attack, "attackStartSprint", "AttackForwardSprint"),
    ] {
        let (event, raised) = sprinting(&mut r, act);
        assert_eq!(event, Some(want));
        let hit = raised.iter().any(|e| e.eq_ignore_ascii_case("HitFrame"));
        assert!(hit, "{want}: {raised:?}");
        assert!(raised.iter().any(|s| s == state), "{want}: {raised:?}");
    }
}
