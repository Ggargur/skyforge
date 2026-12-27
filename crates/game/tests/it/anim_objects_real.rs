//! The objects idles put in hands, over the game's data: Whiterun's
//! woodchopping block and Sigurd, whose day starts there
//! (`WhiterunSigurdChopWood8x8`, from 8).

use std::sync::Arc;

use glam::Vec3;
use sky_game::adapt::actor_key;
use sky_game::animation::Animator;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

use super::common::Headless;
use super::common::real::{Place, start};

const SIGURD: u32 = 0x000C_DD73;
/// `WoodChoppingBlock` 000CDD7A, a little to its side.
const BLOCK: Vec3 = Vec3::new(23_700.0, -8_305.0, -3_380.0);

fn holds(r: &Headless) -> Vec<String> {
    let key = actor_key(GlobalFormId::new(0, SIGURD));
    r.scene.held.get(&key).cloned().unwrap_or_default()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn sigurd_holds_his_axe_at_the_block_and_again_after_a_load() {
    let Some(mut r) = start(Place::Spot("WhiterunWorld", BLOCK), |_| {}) else {
        return;
    };
    r.session.console("set gamehour to 9");
    let held = |m: &str| {
        let m = m.to_owned();
        move |_: &mut Session<FakeAudio>, s: &RecordingScene| {
            let key = actor_key(GlobalFormId::new(0, SIGURD));
            s.held
                .get(&key)
                .is_some_and(|h| h.iter().any(|p| p.contains(&m)))
        }
    };
    r.until("his axe", 90, held("animobjectaxe"));
    r.until("the split logs", 30, held("animobjectchopwoodleft"));
    r.quicksave();
    r.quickload();
    r.until("his axe after the load", 90, held("animobjectaxe"));
    // Loaded over the running game and killed: nothing is left in the hand.
    r.session.console("prid 000CDD73");
    r.session.console("kill");
    r.wait(10);
    assert!(holds(&r).is_empty(), "the dead hold {:?}", holds(&r));
    r.quickload();
    r.until("his axe once alive again", 90, held("animobjectaxe"));
    // Another cell: nobody there is told to hold anything of his.
    r.session.console("coc QASmoke");
    r.until("the other cell", 90, |_, s| s.held.is_empty());
    r.quickload();
    r.until("his axe back in Whiterun", 90, held("animobjectaxe"));
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_disabled(GlobalFormId::new(0, SIGURD), true);
    r.wait(10);
    assert!(holds(&r).is_empty(), "disabled, holds {:?}", holds(&r));
}

/// Each idle's event, on the human graph: its object is in hand, and gone
/// once the idle is stopped.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_human_graph_s_idles_hold_their_objects_and_let_go() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
        return;
    };
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let project = sky_hkx::graph::Project::load("meshes/actors/character/defaultmale.hkx", &|p| {
        vfs.read(p).ok().map(|b| b.to_vec())
    });
    let project = Arc::new(project.expect("the human project"));
    // Furniture's idles have an exit; the others the graceful `IdleStop`.
    let leave = "IdleChairExitStart";
    for (idle, object, exit) in [
        ("idleLooseSweepingStart", "AnimObjectSweeping", "IdleStop"),
        ("idleDrinkingStandingStart", "AnimObjectTankard", "IdleStop"),
        ("idleEatingStandingStart", "AnimObjectBread", "IdleStop"),
        ("IdleLuteStart", "AnimObjectLute", "IdleStop"),
        ("IdleDrumStart", "AnimObjectDrum", "IdleStop"),
        ("IdleNoteRead", "AnimObjectNote", "IdleStop"),
        ("IdleHoe", "AnimObjectHoe", "IdleStop"),
        ("IdlePickaxeFloorEnter", "AnimObjectPickAxeWall", leave),
        // These exits raise no unload event.
        ("IdleCookingPotEnter", "AnimObjectSpoon", leave),
        ("IdleCookingSpitEnter", "AnimObjectSpoon", leave),
        (
            "IdleSmelterEnter",
            "AnimObjectShovel",
            "IdleFurnitureExitSlow",
        ),
        (
            "IdleMillLoadStart",
            "AnimObjectHook",
            "IdleFurnitureExitTriggered",
        ),
        ("IdleOvenEnter", "AnimObjectBreadPeel", "IdleFurnitureExit"),
    ] {
        // A stagger, a knockdown or a bleedout leaves the drum's state
        // silently.
        for stop in [
            exit,
            "IdleForceDefaultState",
            "staggerStart",
            "Ragdoll",
            "bleedOutStart",
        ] {
            let mut a = Animator::new(Arc::clone(&project), 0.0);
            let step = |a: &mut Animator, frames: usize| {
                (0..frames).for_each(|_| a.update(Vec3::ZERO, 0.0, 0.0, None, 1.0 / 30.0));
            };
            step(&mut a, 5);
            a.play(idle);
            step(&mut a, 240);
            let held: Vec<&str> = a.held().drawn().collect();
            assert_eq!(held.first(), Some(&object), "{idle}");
            a.play(stop);
            step(&mut a, 300);
            assert!(a.held().is_empty(), "{idle} {stop}: {:?}", a.held());
        }
    }
}
