//! The player's spells are cast with their animation, in both views, over
//! the real graphs and records; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it player_casting_real:: -- --ignored --nocapture`

use std::collections::BTreeSet;

use sky_game::player::Act;
use sky_game::player_graph::PlayerGraph;
use sky_game::session::Input;
use sky_hkx::graph::bone_weight;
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

/// The least of the right hand's pose that the dual casting clips give
/// over `seconds`, in either view; `bone` is that hand's in each rig.
fn right_hand_dual(r: &mut Headless, bone: [usize; 2], seconds: f32) -> f32 {
    let mut least = 1.0f32;
    for _ in 0..(seconds * 60.0) as usize {
        r.wait(1);
        let ai = r.session.ai().expect("the AI");
        for (g, bone) in [ai.driver.player_graph(), ai.driver.view_graph()]
            .into_iter()
            .zip(bone)
        {
            let g = g.expect("a graph");
            let p = g.project();
            let (mut dual, mut all) = (0.0, 0.0);
            for c in g.clips().iter().filter(|c| !p.is_additive(c.animation)) {
                let on = c.mask.map_or(1.0, |m| bone_weight(p.bone_weights(m), bone));
                let path = p.animation_path(c.animation).unwrap_or_default();
                all += c.weight * on;
                if path.to_ascii_lowercase().contains("dmag") {
                    dual += c.weight * on;
                }
            }
            least = least.min(dual / all);
        }
    }
    least
}

/// The keys are seldom pressed in one frame: whichever hand comes first, the
/// dual cast has both arms, and its release too.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dual_cast_moves_both_arms() {
    let Some(mut r) = booted() else { return };
    let bone = [
        "character assets/skeleton",
        "_1stperson/characterassets/skeletonfirst",
    ]
    .map(|p| {
        let path = format!("meshes/actors/character/{p}.hkx");
        let rig = r.session.vfs().read(&path).expect("the rig");
        let pf = sky_hkx::Packfile::parse(&rig).expect("a packfile");
        let rig = sky_hkx::AnimationContainer::read(&pf).expect("a rig");
        (rig.skeletons[0].bones.iter())
            .position(|b| b.name == "NPC R Hand [RHnd]")
            .expect("the right hand")
    });
    act(&mut r, &[Act::Ready]);
    for spell in [FIREBOLT, FLAMES] {
        for (first, second) in [(Act::Cast, Act::CastLeft), (Act::CastLeft, Act::Cast)] {
            hold_spells(&mut r, Some(spell), Some(spell));
            run(&mut r, 3.0);
            let at = format!("{spell:x}, {first:?} first");
            act(&mut r, &[first]);
            run(&mut r, 0.1);
            act(&mut r, &[second]);
            run(&mut r, 1.0);
            let held = right_hand_dual(&mut r, bone, 0.5);
            assert!(held > 0.9, "{at}: held {held}");
            act(&mut r, &[Act::Release]);
            if spell == FIREBOLT {
                let gone = right_hand_dual(&mut r, bone, 0.5);
                assert!(gone > 0.9, "{at}: let go {gone}");
            }
            run(&mut r, 2.0);
            at_rest(&r, &at);
        }
    }
    // Let go and pressed again within one frame: both hands' keys, and the
    // right one's alone. The right arm waits for no release of its own.
    let both = [Act::Release, Act::Cast, Act::CastLeft];
    for again in [&both[..], &both[..2]] {
        let at = format!("again within a frame: {again:?}");
        hold_spells(&mut r, Some(FIREBOLT), Some(FIREBOLT));
        run(&mut r, 3.0);
        act(&mut r, &[Act::Cast, Act::CastLeft]);
        run(&mut r, 1.5);
        act(&mut r, again);
        run(&mut r, 1.5);
        if again.len() == both.len() {
            let held = right_hand_dual(&mut r, bone, 0.5);
            assert!(held > 0.9, "{at}: held {held}");
        } else {
            saw(&playing(&r), &["mrh_readyloop"], &at);
        }
        act(&mut r, &[Act::Release]);
        run(&mut r, 2.5);
        at_rest(&r, &at);
    }
    // One hand's cast after it wants its own hand only.
    hold_spells(&mut r, Some(FIREBOLT), Some(HEALING));
    run(&mut r, 3.0);
    act(&mut r, &[Act::Cast]);
    run(&mut r, 1.0);
    for g in [r.session.ai().expect("the AI")]
        .iter()
        .flat_map(|a| [a.driver.player_graph(), a.driver.view_graph()])
    {
        let a = g.expect("a graph").animator();
        assert_eq!(a.variable("bWantCastLeft"), Some(0.0));
        assert_eq!(a.variable("bWantCastRight"), Some(1.0));
    }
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

    // Let go and pressed again within one frame: it goes, and charges
    // again.
    act(&mut r, &on);
    run(&mut r, 1.5);
    act(&mut r, &[off[0], on[0]]);
    // The release is one frame long before the new charge takes over.
    saw(&playing(&r), &["mlh_release"], "within a frame");
    saw(&run(&mut r, 2.5), &["mlh_readyloop"], "within a frame");
    act(&mut r, &off);
    saw(&run(&mut r, 1.0), &["mlh_release"], "within a frame");
    run(&mut r, 3.0);
    at_rest(&r, "within a frame");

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

/// The hand beside a spell strikes: the empty one punches, the sword
/// swings, whether the spell was taken in hand before the weapons came
/// out or with a weapon already out.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hand_beside_a_spell_strikes_in_both_views() {
    let Some(mut r) = booted() else { return };
    let world = std::sync::Arc::clone(r.session.world());
    act(&mut r, &[Act::Ready]);
    // The weapon out first, the hand a spell is then put in, the key of
    // the other hand and the swing it must play.
    const GREATSWORD: u32 = 0x0001_359D;
    let cases: [(Option<u32>, usize, Act, &str); 6] = [
        (None, HAND_RIGHT, Act::Left, "h2h_attackleft"),
        (None, HAND_LEFT, Act::Attack, "h2h_attackright"),
        (Some(IRON_SWORD), HAND_RIGHT, Act::Left, "h2h_attackleft"),
        (Some(IRON_SWORD), HAND_LEFT, Act::Attack, "1hm_attackright"),
        (Some(GREATSWORD), HAND_RIGHT, Act::Left, "h2h_attackleft"),
        (Some(GREATSWORD), HAND_LEFT, Act::Attack, "h2h_attackright"),
    ];
    for (weapon, hand, key, clip) in cases {
        hold_spells(&mut r, None, None);
        let rt = r.session.runtime_mut().expect("a runtime");
        let me = rt.player();
        for w in [IRON_SWORD, GREATSWORD] {
            sky_game::inventory::unequip(rt, me, id(w));
        }
        if let Some(w) = weapon {
            rt.add_item(me, id(w), 1);
            sky_game::inventory::equip(&*world, rt, me, id(w)).expect("the weapon");
        }
        run(&mut r, 3.0);
        // As the magic menu does it, the weapons out.
        let rt = r.session.runtime_mut().expect("a runtime");
        if hand == HAND_RIGHT || weapon == Some(GREATSWORD) {
            sky_game::inventory::free_hand(&*world, rt, me, HAND_RIGHT);
        }
        rt.add_spell(me, id(FLAMES));
        assert!(rt.equip_spell(me, hand, Some(id(FLAMES))));
        run(&mut r, 3.0);
        let at = format!("{weapon:x?}, spell in hand {hand}");
        act(&mut r, &[key]);
        saw(&run(&mut r, 1.0), &[clip], &at);
        run(&mut r, 2.0);
    }
}

/// One press of the cast button reads one scroll of a concentration spell,
/// however long it is held (#696, entry 13).
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn holding_a_concentration_scroll_does_not_eat_the_stack() {
    use crate::common::real::{Place, start};
    const DETECT_LIFE_SCROLL: sky_loadorder::GlobalFormId =
        sky_loadorder::GlobalFormId(0x0010_19AE);
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(120);
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_item(me, DETECT_LIFE_SCROLL, 3);
    assert!(rt.equip_spell(me, sky_runtime::magic::HAND_RIGHT, Some(DETECT_LIFE_SCROLL)));
    r.wait(30);
    let cast = |r: &mut crate::common::Headless, act| {
        r.step(&sky_game::session::Input {
            acts: vec![act],
            ..Default::default()
        });
        r.wait(60);
    };
    cast(&mut r, sky_game::player::Act::Cast);
    cast(&mut r, sky_game::player::Act::Release);
    let rt = r.session.runtime_mut().expect("a runtime");
    assert_eq!(rt.item_count(me, DETECT_LIFE_SCROLL), 2);
}
