//! A fight that finds someone on furniture (part of #659): they get up
//! first, then draw, and go for the foe.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it seat_fight_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};

use crate::common::Headless;
use crate::common::real::{Place, start};

/// Uthgerd, who sits by the Bannered Mare's fire in the evening.
const UTHGERD: GlobalFormId = GlobalFormId(0x0009_1918);
/// Ulfberth War-Bear, asleep in Warmaidens at night.
const ULFBERTH: GlobalFormId = GlobalFormId(0x000D_15B0);
/// Adrianne Avenicci.
const ADRIANNE: GlobalFormId = GlobalFormId(0x0001_A67C);
/// Her forge, and the wall beside Warmaidens to lean on.
const FORGE: GlobalFormId = GlobalFormId(0x000C_430A);
/// A wall to lean on in the Bee and Barb, and Talen-Jei who works there.
const WALL: GlobalFormId = GlobalFormId(0x0002_0F18);
const TALEN_JEI: GlobalFormId = GlobalFormId(0x0001_9DC9);
/// The Mare's counter.
const COUNTER: GlobalFormId = GlobalFormId(0x0005_8E17);

/// Frames of a second.
const SECOND: usize = 60;

fn object(id: GlobalFormId) -> ObjRef {
    ObjRef::new(sky_runtime::form_handle(id), "ObjectReference")
}

/// Who holds a weapon out in its own graph.
fn graph_armed(r: &Headless, who: GlobalFormId) -> bool {
    r.session
        .ai()
        .and_then(|a| a.driver.animator(who))
        .is_some_and(|a| {
            a.states()
                .iter()
                .any(|s| s == "Weap_Readied_State" || s == "Weap_Equip_State")
        })
}

fn posed(r: &Headless, who: GlobalFormId) -> bool {
    let graph = r.session.ai().and_then(|a| a.driver.animator(who));
    graph.is_some_and(|a| a.posed())
}

fn on_furniture(r: &Headless, who: GlobalFormId) -> bool {
    let graph = r.session.ai().and_then(|a| a.driver.animator(who));
    graph.is_some_and(|a| a.posed() || a.busy())
}

fn feet(r: &Headless, who: GlobalFormId) -> Vec3 {
    let ai = r.session.ai().expect("ai");
    ai.driver.actor_feet(who).expect("the actor runs")
}

fn states(r: &Headless, who: GlobalFormId) -> Vec<String> {
    let graph = r.session.ai().and_then(|a| a.driver.animator(who));
    graph.map(|a| a.states()).unwrap_or_default()
}

/// Steps until `who` has held a pose for a while, at most `seconds` of play.
fn settle(r: &mut Headless, who: GlobalFormId, seconds: usize) {
    let mut held = 0;
    for _ in 0..seconds * SECOND {
        r.wait(1);
        let still = posed(r, who)
            && !r
                .session
                .ai()
                .and_then(|a| a.driver.animator(who))
                .is_some_and(|a| a.busy());
        held = if still { held + 1 } else { 0 };
        if held > 6 * SECOND {
            return;
        }
    }
    panic!(
        "never on furniture: {:?} {}",
        states(r, who),
        r.console(&format!("ai {:x}", who.0))
    );
}

fn attack(r: &mut Headless, who: GlobalFormId) {
    let me = r.session.runtime().expect("runtime").player();
    let foe = Value::Object(object(me));
    let it = object(who);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut().call_method(it, "StartCombat", vec![foe]);
}

/// What a fight made of someone who was on furniture, in frames from its
/// start.
struct Seen {
    up: usize,
    /// How far from where it was posed it stood as it drew.
    drew_at: f32,
}

/// Fights `who`, posed, and follows it for `seconds`.
fn fight(r: &mut Headless, who: GlobalFormId, seconds: usize) -> Seen {
    let from = feet(r, who);
    attack(r, who);
    let (mut up, mut armed, mut moved, mut drew_at) = (None, None, None, 0.0);
    for frame in 0..seconds * SECOND {
        r.wait(1);
        let on = on_furniture(r, who);
        if !on {
            up.get_or_insert_with(|| (frame, feet(r, who)));
        }
        if graph_armed(r, who) {
            assert!(
                !on,
                "armed on furniture at {frame}: {:?}\n{}",
                states(r, who),
                r.console(&format!("ai {:x}", who.0))
            );
            if armed.is_none() {
                armed = Some(frame);
                drew_at = feet(r, who).truncate().distance(from.truncate());
            }
        }
        // Going for the foe: well off where it got up, or striking.
        let strikes = states(r, who).iter().any(|s| s == "AttackState");
        if up.is_some_and(|(_, at)| strikes || feet(r, who).distance(at) > 100.0) {
            moved.get_or_insert(frame);
        }
        if let (Some(up), Some(armed), Some(moved)) = (up, armed, moved) {
            let up = up.0;
            eprintln!("up {up}, armed {armed}, went {moved}, drew {drew_at} off");
            return Seen { up, drew_at };
        }
    }
    panic!(
        "up {up:?}, armed {armed:?}, moved {moved:?}: {:?}\n{}",
        states(r, who),
        r.console(&format!("ai {:x}", who.0))
    );
}

fn mare_at_night() -> Option<Headless> {
    let mut r = start(Place::Cell("WhiterunBanneredMare"), |_| {})?;
    r.console("set gamehour to 20");
    r.console("tgm");
    r.wait(2 * SECOND);
    Some(r)
}

/// Seats `who` at `furniture`, as a script's `Activate` does.
fn seat(r: &mut Headless, who: GlobalFormId, furniture: GlobalFormId) {
    r.console(&format!("{:08x}.activate {:08x}", furniture.0, who.0));
    settle(r, who, 90);
}

fn warmaidens() -> Option<Headless> {
    let mut r = start(Place::Cell("WhiterunWarmaidens"), |_| {})?;
    r.console("tgm");
    r.console("set gamehour to 2");
    r.wait(2 * SECOND);
    Some(r)
}

/// Before Warmaidens in the morning, where Adrianne works.
fn her_yard() -> Option<Headless> {
    let mut r = start(Place::Grid("WhiterunWorld", (4, -3)), |_| {})?;
    r.console("tgm");
    r.console("set gamehour to 9");
    r.wait(2 * SECOND);
    Some(r)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn someone_in_a_chair_gets_up_before_drawing() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    // The quick exit: up and out in under two seconds, and clear of the
    // chair (the plain exit takes her as far).
    let seen = fight(&mut r, UTHGERD, 8);
    assert!(seen.up < 2 * SECOND, "up after {} frames", seen.up);
    assert!(seen.drew_at > 40.0, "drew in the chair: {}", seen.drew_at);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn someone_asleep_gets_up_before_drawing() {
    let Some(mut r) = warmaidens() else { return };
    settle(&mut r, ULFBERTH, 90);
    // The player upstairs with him, some way off (from upstairs he finds
    // no way down to the shop floor, asleep or on his feet).
    r.console("player.moveto d15b0 0 -150 0");
    r.wait(SECOND);
    let seen = fight(&mut r, ULFBERTH, 10);
    assert!(seen.drew_at > 25.0, "drew in the bed: {}", seen.drew_at);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn someone_at_the_counter_draws_and_goes() {
    let Some(mut r) = mare_at_night() else { return };
    seat(&mut r, UTHGERD, COUNTER);
    fight(&mut r, UTHGERD, 8);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn someone_leaning_on_a_wall_draws_and_goes() {
    let Some(mut r) = start(Place::Cell("RiftenBeeandBarb"), |_| {}) else {
        return;
    };
    r.console("tgm");
    seat(&mut r, TALEN_JEI, WALL);
    fight(&mut r, TALEN_JEI, 8);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn someone_at_the_forge_draws_and_goes() {
    let Some(mut r) = her_yard() else { return };
    seat(&mut r, ADRIANNE, FORGE);
    fight(&mut r, ADRIANNE, 8);
}

fn stop(r: &mut Headless, who: GlobalFormId) {
    let it = object(who);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut().call_method(it, "StopCombat", Vec::new());
}

/// The fight over once her weapon is out: it goes away before she sits
/// down again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_weapon_is_put_away_before_sitting_down_again() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    fight(&mut r, UTHGERD, 8);
    stop(&mut r, UTHGERD);
    for frame in 0..60 * SECOND {
        r.wait(1);
        if posed(&r, UTHGERD) {
            assert!(
                !graph_armed(&r, UTHGERD),
                "sat down armed at {frame}: {:?}",
                states(&r, UTHGERD)
            );
            return;
        }
    }
    panic!("never sat again: {}", r.console("ai 91918"));
}

/// The fight over while the weapon comes out, the chair right beside her:
/// she sits down only once it is away, and does sit.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fight_over_mid_draw_ends_with_her_seated() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    attack(&mut r, UTHGERD);
    r.wait(40);
    assert!(graph_armed(&r, UTHGERD), "{:?}", states(&r, UTHGERD));
    stop(&mut r, UTHGERD);
    for frame in 0..30 * SECOND {
        r.wait(1);
        let at = states(&r, UTHGERD);
        assert!(
            !(posed(&r, UTHGERD) && graph_armed(&r, UTHGERD)),
            "sat down armed at {frame}: {at:?}"
        );
        if at.iter().any(|s| s == "ChairIdleState") {
            return;
        }
    }
    panic!("never seated: {:?}", states(&r, UTHGERD));
}

/// One found while still sitting down gets up too.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_still_sitting_down_gets_up_and_draws() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    stop(&mut r, UTHGERD);
    r.console(&format!("{:08x}.activate {:08x}", COUNTER.0, UTHGERD.0));
    for _ in 0..90 * SECOND {
        r.wait(1);
        let graph = r.session.ai().and_then(|a| a.driver.animator(UTHGERD));
        if graph.is_some_and(|a| a.posed() && a.busy()) {
            fight(&mut r, UTHGERD, 14);
            return;
        }
    }
    panic!("never getting in: {}", r.console("ai 91918"));
}

/// The fight gone while she gets up: she ends off the chair, unarmed or
/// with the weapon out as her graph says, never stuck.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fight_over_during_the_getting_up_leaves_nobody_stuck() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    attack(&mut r, UTHGERD);
    r.wait(6);
    assert!(on_furniture(&r, UTHGERD), "{:?}", states(&r, UTHGERD));
    stop(&mut r, UTHGERD);
    for frame in 0..6 * SECOND {
        r.wait(1);
        assert!(
            !graph_armed(&r, UTHGERD),
            "drew at {frame} with no fight left"
        );
    }
    let at = states(&r, UTHGERD);
    let graph = r.session.ai().and_then(|a| a.driver.animator(UTHGERD));
    assert!(!graph.expect("graph").busy(), "held still: {at:?}");
}

/// One who flees was right: she gets up, runs, and holds no weapon.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_who_flees_gets_up_and_runs() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    r.console("91918.setav confidence 0");
    let from = feet(&r, UTHGERD);
    attack(&mut r, UTHGERD);
    let mut up = None;
    for frame in 0..8 * SECOND {
        r.wait(1);
        assert!(!graph_armed(&r, UTHGERD), "armed at {frame}");
        if !on_furniture(&r, UTHGERD) {
            up.get_or_insert(frame);
            if feet(&r, UTHGERD).distance(from) > 150.0 {
                return;
            }
        }
    }
    panic!("up {up:?}: {}", r.console("ai 91918"));
}

/// A stagger takes the graph out of the chair's states, exit under way:
/// the wait for that exit ends and the draw follows.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_staggered_while_getting_up_still_draws_soon() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    attack(&mut r, UTHGERD);
    r.wait(3);
    r.console("91918.stagger");
    for _ in 0..6 * SECOND {
        r.wait(1);
        if graph_armed(&r, UTHGERD) {
            return;
        }
    }
    panic!("not armed: {}", r.console("ai 91918"));
}

/// A killmove on the seated player takes him off the chair (#696, entry
/// 17), and neither his shout key nor the weapon's does anything inside
/// it (entry 16).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_killmove_takes_the_player_off_the_chair() {
    let me = GlobalFormId(0x14);
    let seated = |r: &Headless| {
        let ai = r.session.ai().expect("ai");
        ai.driver.ai.furniture.seat_of(GlobalFormId(0x14)).is_some()
    };
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    attack(&mut r, UTHGERD);
    r.wait(5 * SECOND);
    r.session.sit(GlobalFormId(0));
    r.wait(5 * SECOND);
    assert!(seated(&r), "he sits");
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    let shout = rt.find_shout("UnrelentingForceShout").expect("SHOU");
    for w in &shout.words {
        assert!(rt.unlock_word(w.word.expect("a word")));
    }
    assert!(rt.equip_shout(player, shout.id));
    r.console("tgm");
    let said = r.console(&format!("{:08x}.killmove player", UTHGERD.0));
    eprintln!("{said:?}");
    r.wait(2);
    assert!(!seated(&r), "still on the chair in the pair: {said:?}");
    r.step(&sky_game::session::Input {
        acts: vec![sky_game::player::Act::Shout],
        ..Default::default()
    });
    let ai = r.session.ai().expect("ai");
    assert!(ai.driver.combat.killmoves().iter().any(|k| k.victim == me));
    assert_eq!(ai.driver.combat.player_shouting(), None);
}

/// From Warmaidens' upper floor to a foe on the shop floor: the two floors'
/// navmeshes have no edge link, only a seam at the foot of the stairs.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fighter_upstairs_finds_the_way_down() {
    let Some(mut r) = warmaidens() else { return };
    settle(&mut r, ULFBERTH, 90);
    assert!(feet(&r, ULFBERTH).z > 300.0, "not upstairs");
    let rt = r.session.runtime().expect("runtime");
    let below = rt.position(rt.player()).expect("placed")[2];
    attack(&mut r, ULFBERTH);
    for _ in 0..30 * SECOND {
        r.wait(1);
        if feet(&r, ULFBERTH).z < below + 32.0 {
            return;
        }
    }
    panic!("still upstairs: {}", r.console("ai d15b0"));
}

/// Staggered in her chair with no fight, she lets it go and sits down
/// again, rather than stand in it while she holds it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_staggered_in_a_chair_lets_it_go_and_sits_again() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    r.console("91918.stagger");
    r.wait(2);
    assert!(!posed(&r, UTHGERD), "{:?}", states(&r, UTHGERD));
    let held = r.console("ai 91918");
    assert!(held.contains("in use none"), "{held}");
    settle(&mut r, UTHGERD, 60);
}

/// The quick exit walks to where its clip ends: no jump in any frame.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_quick_exit_ends_without_a_jump() {
    let Some(mut r) = mare_at_night() else { return };
    settle(&mut r, UTHGERD, 90);
    attack(&mut r, UTHGERD);
    let drawn = |r: &Headless| {
        let ai = r.session.ai().expect("ai");
        let placed = ai.driver.animator(UTHGERD).and_then(|a| a.placement());
        placed.map_or_else(|| feet(r, UTHGERD), |p| p.0)
    };
    r.wait(1);
    let mut last = drawn(&r);
    for frame in 0..2 * SECOND {
        r.wait(1);
        let at = drawn(&r);
        assert!(at.distance(last) < 12.0, "{} at {frame}", at.distance(last));
        last = at;
    }
}

/// The player's killmove on Warmaidens' stairs: the victim is set on the
/// step the pair puts it over, not left at the player's height.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_killmove_on_stairs_puts_the_victim_on_its_step() {
    let Some(mut r) = warmaidens() else { return };
    r.console("set gamehour to 10");
    let rt = r.session.runtime().expect("runtime");
    let at = rt.position(ULFBERTH).expect("placed");
    let to = |x: f32, y: f32, z: f32| {
        let (x, y, z) = (x - at[0], y - at[1], z - at[2]);
        format!("player.moveto d15b0 {x} {y} {z}")
    };
    // Half way down the stairs; he is taken from up them.
    let line = to(-345.0, -150.0, 220.0);
    r.console(&line);
    r.wait(2 * SECOND);
    let me = r.session.runtime().expect("runtime").player();
    let mine = r
        .session
        .runtime()
        .expect("runtime")
        .position(me)
        .expect("placed")[2];
    let said = r.console("player.killmove d15b0");
    r.wait(10);
    let theirs = feet(&r, ULFBERTH);
    eprintln!("{said}; player at {mine:.0}, victim at {theirs}");
    let rise = theirs.z - mine;
    assert!((16.0..=70.0).contains(&rise), "{rise} over the player");
}
