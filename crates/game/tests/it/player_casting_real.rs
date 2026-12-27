//! The player's spells are cast with their animation, in both views, over
//! the real graphs and records; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it player_casting_real:: -- --ignored --nocapture`

use std::collections::BTreeSet;

use sky_game::player::Act;
use sky_game::player_graph::PlayerGraph;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

use super::common::Headless;
use super::common::real::{Place, start};

const FIREBOLT: u32 = 0x0001_2FD0;
const FLAMES: u32 = 0x0001_2FCD;
const HEALING: u32 = 0x0001_2FCC;
const WARD: u32 = 0x0001_3018;
const IRON_SWORD: u32 = 0x0001_2EB7;
const DESTRUCTION_DUAL: u32 = 0x0001_53CF;

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

/// The clips of both graphs (third person, first), by file name.
fn playing(r: &Headless) -> [BTreeSet<String>; 2] {
    let ai = r.session.ai().expect("the AI");
    [ai.driver.player_graph(), ai.driver.view_graph()].map(|g| {
        let g: &PlayerGraph = g.expect("a graph");
        g.clips()
            .iter()
            .filter_map(|c| g.project().animation_path(c.animation))
            .map(|p| {
                p.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            })
            .collect()
    })
}

fn act(r: &mut Headless, acts: &[Act]) {
    r.step(&Input {
        acts: acts.to_vec(),
        ..Input::default()
    });
}

/// `seconds` of play; every clip seen in each view.
fn run(r: &mut Headless, seconds: f32) -> [BTreeSet<String>; 2] {
    let mut seen: [BTreeSet<String>; 2] = Default::default();
    for _ in 0..(seconds * 60.0) as usize {
        r.wait(1);
        for (all, now) in seen.iter_mut().zip(playing(r)) {
            all.extend(now);
        }
    }
    seen
}

fn booted() -> Option<Headless> {
    let mut r = start(Place::Cell("QASmoke"), |c| c.fly = false)?;
    r.until("the graphs", 120, |s, _| {
        s.ai()
            .is_some_and(|a| a.driver.player_graph().is_some() && a.driver.view_graph().is_some())
    });
    Some(r)
}

/// Puts `right` and `left` in the player's hands, with the magicka to cast.
fn hold_spells(r: &mut Headless, right: Option<u32>, left: Option<u32>) {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_perk(me, id(DESTRUCTION_DUAL));
    rt.set_actor_value(me, "Magicka", 1000.0);
    for (hand, spell) in [(HAND_RIGHT, right), (HAND_LEFT, left)] {
        if let Some(s) = spell {
            rt.add_spell(me, id(s));
        }
        rt.equip_spell(me, hand, spell.map(id));
    }
}

/// The acts that press and let go of each hand's key.
fn keys(right: bool, left: bool) -> (Vec<Act>, Vec<Act>) {
    let hands = [
        (right, Act::Cast, Act::Release),
        (left, Act::CastLeft, Act::ReleaseLeft),
    ];
    let held = hands.iter().filter(|h| h.0);
    (
        held.clone().map(|h| h.1).collect(),
        held.map(|h| h.2).collect(),
    )
}

/// Every clip of `want` was seen in both views.
fn saw(seen: &[BTreeSet<String>; 2], want: &[&str], at: &str) {
    for (view, clips) in ["third", "first"].iter().zip(seen) {
        for w in want {
            let name = format!("{w}.hkx");
            assert!(clips.contains(&name), "{at}, {view}: no {name}: {clips:?}");
        }
    }
}

/// No casting clip plays: the arms are only idle.
fn at_rest(r: &Headless, at: &str) {
    for clips in playing(r) {
        let casting = |c: &&String| {
            (c.starts_with("mrh_") || c.starts_with("mlh") || c.starts_with("dmag"))
                && !c.ends_with("_idle.hkx")
        };
        let up: Vec<_> = clips.iter().filter(casting).collect();
        assert!(up.is_empty(), "{at}: still casting {up:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_players_spells_play_their_casts_in_both_views() {
    let Some(mut r) = booted() else { return };
    act(&mut r, &[Act::Ready]);
    // The spells, the clips while the key is held, and once it is let go.
    type Case = (
        &'static str,
        Option<u32>,
        Option<u32>,
        &'static [&'static str],
        &'static [&'static str],
    );
    let cases: [Case; 7] = [
        (
            "firebolt",
            Some(FIREBOLT),
            None,
            &["mrh_precharge", "mrh_readyloop"],
            &["mrh_release"],
        ),
        (
            "flames",
            Some(FLAMES),
            None,
            &["mrh_preaimedcon", "mrh_aimedconcentration"],
            &[],
        ),
        (
            "healing",
            None,
            Some(HEALING),
            &["mlh_preselfcon", "mlh_selfconcentration"],
            &[],
        ),
        (
            "ward",
            None,
            Some(WARD),
            &["mlh_prewardloop", "mlh_wardloop"],
            &[],
        ),
        (
            "one in each hand",
            Some(FLAMES),
            Some(HEALING),
            &["mrh_preaimedcon", "mlh_selfconcentration"],
            &[],
        ),
        (
            "dual flames",
            Some(FLAMES),
            Some(FLAMES),
            &["dmagpreaimcon", "dmagaimconloop"],
            &[],
        ),
        (
            "dual firebolt",
            Some(FIREBOLT),
            Some(FIREBOLT),
            &["dmagpreaimconcharge", "dmagaimconcharge"],
            &["dmagaimrelease"],
        ),
    ];
    for (name, right, left, held, gone) in cases {
        hold_spells(&mut r, right, left);
        run(&mut r, 3.0);
        at_rest(&r, name);
        let (on, off) = keys(right.is_some(), left.is_some());
        act(&mut r, &on);
        saw(&run(&mut r, 2.0), held, name);
        act(&mut r, &off);
        let after = run(&mut r, 0.5);
        println!("{name} let go {after:?}");
        saw(&after, gone, name);
        run(&mut r, 2.0);
        at_rest(&r, name);
    }

    // One of two let go: its arm comes down, the other goes on.
    hold_spells(&mut r, Some(FIREBOLT), Some(HEALING));
    run(&mut r, 3.0);
    act(&mut r, &[Act::Cast, Act::CastLeft]);
    run(&mut r, 2.0);
    act(&mut r, &[Act::Release]);
    run(&mut r, 2.0);
    saw(
        &playing(&r),
        &["mlh_selfconcentration", "mrh_idle"],
        "one left",
    );
    act(&mut r, &[Act::ReleaseLeft]);
    run(&mut r, 3.0);
    at_rest(&r, "both let go");
}

/// Beside a sword the left hand's spell is cast; and a cast that is broken
/// off (put away, saved and loaded) leaves no arm up.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_cast_beside_a_sword_and_one_broken_off() {
    let Some(mut r) = booted() else { return };
    let world = std::sync::Arc::clone(r.session.world());
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_item(me, id(IRON_SWORD), 1);
    sky_game::inventory::equip(&*world, rt, me, id(IRON_SWORD)).expect("the sword");
    hold_spells(&mut r, None, Some(FIREBOLT));
    act(&mut r, &[Act::Ready]);
    run(&mut r, 3.0);
    let (on, off) = keys(false, true);
    act(&mut r, &on);
    saw(
        &run(&mut r, 2.0),
        &["mlh_precharge", "mlh_readyloop"],
        "sword",
    );
    act(&mut r, &off);
    saw(&run(&mut r, 1.0), &["mlh_release"], "sword");
    run(&mut r, 2.0);
    at_rest(&r, "sword");

    // Put away mid charge: nothing is owed to the hands raised again.
    act(&mut r, &on);
    run(&mut r, 0.3);
    act(&mut r, &[Act::Ready]);
    run(&mut r, 3.0);
    act(&mut r, &[Act::Ready]);
    let up = run(&mut r, 3.0);
    for clips in &up {
        assert!(!clips.iter().any(|c| c.contains("release")), "{clips:?}");
    }
    at_rest(&r, "put away");

    // Pressed again while the release still plays: it charges again.
    act(&mut r, &on);
    run(&mut r, 1.5);
    act(&mut r, &off);
    run(&mut r, 0.1);
    act(&mut r, &on);
    saw(&run(&mut r, 2.5), &["mlh_readyloop"], "pressed again");
    act(&mut r, &off);
    run(&mut r, 3.0);
    at_rest(&r, "pressed again");

    // Saved mid charge and loaded.
    act(&mut r, &on);
    run(&mut r, 1.0);
    r.quicksave();
    r.quickload();
    run(&mut r, 3.0);
    at_rest(&r, "loaded");
    act(&mut r, &on);
    saw(&run(&mut r, 2.0), &["mlh_readyloop"], "after the load");
}

/// A staff is cast by its own clips; a ritual, not animated yet (issue
/// #602), takes no hand's.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_staff_casts_and_a_ritual_moves_no_hand() {
    let Some(mut r) = booted() else { return };
    // Fire Storm, a spell of both hands.
    hold_spells(&mut r, Some(0x0007_A82B), None);
    act(&mut r, &[Act::Ready]);
    run(&mut r, 3.0);
    act(&mut r, &[Act::Cast]);
    run(&mut r, 2.0);
    at_rest(&r, "ritual");
    act(&mut r, &[Act::Release]);

    hold_spells(&mut r, None, None);
    let world = std::sync::Arc::clone(r.session.world());
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    // The Staff of Fireballs.
    rt.add_item(me, id(0x0002_9B82), 1);
    sky_game::inventory::equip(&*world, rt, me, id(0x0002_9B82)).expect("the staff");
    run(&mut r, 3.0);
    act(&mut r, &[Act::Cast]);
    saw(&run(&mut r, 2.0), &["stfmagicright_readyloop"], "staff");
    act(&mut r, &[Act::Release]);
    saw(&run(&mut r, 1.0), &["stfmagicright_release"], "staff");
}
