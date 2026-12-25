//! Swings on the vanilla graphs: which attacks move the actor by their
//! clips' root motion; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it swings_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec3;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::combat::{Gear, Swing};
use sky_game::player_body::hands;
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_hkx::graph::{Project, bone_weight};
use sky_world::actors::{EquippedWeapon, FIRST_PERSON_BEHAVIOR, WeaponInfo};

const DT: f32 = 1.0 / 30.0;
const RUN: f32 = 370.0;

fn project(path: &str) -> Option<Arc<Project>> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    let load = vfs_projects(Arc::new(sources.build_vfs().expect("vfs")));
    Some(load(path).expect(path))
}

/// Runs the player's graph `seconds` at `speed` along +y; how far its
/// attacks' clips moved the actor.
fn go(g: &mut PlayerGraph, f: &mut PlayerFrame, speed: f32, seconds: f32) -> f32 {
    let mut lunged = 0.0;
    for _ in 0..(seconds / DT).round() as usize {
        f.feet.y += speed * DT;
        f.speed = speed;
        g.update(f, DT);
        lunged += g.take_root_motion().at.length();
    }
    lunged
}

/// A swing cut by a block leaves no `attackStop` of its own: its lunge
/// took the run clips' root motion, whose speed follows the actor's, and
/// flung the player. The power attack's own lunge stays.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_cut_by_a_block_moves_nobody_and_a_power_attack_still_lunges() {
    let Some(p) = project("meshes/actors/character/defaultmale.hkx") else {
        return;
    };
    // IronSword 00012EB7 and ArmorIronShield 00012EB6: hand types 1, 10.
    let armed = || {
        let mut g = PlayerGraph::new(Arc::clone(&p));
        let mut f = PlayerFrame {
            grounded: true,
            yaw: std::f32::consts::FRAC_PI_2,
            drawn: Some(Hands { right: 1, left: 10 }),
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 0.0, 2.0);
        (g, f)
    };
    let swing = |power| PlayerAct::Attack {
        swing: Swing::Right,
        power,
    };
    let (mut g, mut f) = armed();
    g.act(swing(false));
    let mut lunged = go(&mut g, &mut f, 0.0, 0.2);
    g.act(PlayerAct::Block(true));
    lunged += go(&mut g, &mut f, RUN, 3.0);
    assert!(lunged < 0.5, "moved {lunged} by its clips");

    let (mut g, mut f) = armed();
    go(&mut g, &mut f, RUN, 1.0);
    g.act(swing(true));
    let lunged = go(&mut g, &mut f, RUN, 3.0);
    println!("power attack on the run: {lunged}");
    assert!((lunged - 484.0).abs() < 25.0, "{lunged}");
}

/// A wolf's power attack lunges as far as its clips go.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_wolf_s_power_attack_still_lunges() {
    let Some(p) = project("meshes/actors/canine/wolfproject.hkx") else {
        return;
    };
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    for _ in 0..60 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert!(a.send_event("attackStart_ForwardPower"));
    let mut lunged = 0.0;
    for _ in 0..90 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        lunged += a.take_root_motion().at.length();
    }
    println!("wolf: {lunged}");
    assert!((lunged - 477.0).abs() < 25.0, "{lunged}");
}

/// The speed the swings are placed by follows the actor's: a running
/// swing plays its running clip, whose motion moves nobody.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_on_the_run_plays_the_running_clip() {
    let Some(p) = project("meshes/actors/character/defaultmale.hkx") else {
        return;
    };
    let mut g = PlayerGraph::new(Arc::clone(&p));
    let mut f = PlayerFrame {
        grounded: true,
        yaw: std::f32::consts::FRAC_PI_2,
        drawn: Some(Hands { right: 1, left: 0 }),
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 2.0);
    go(&mut g, &mut f, RUN, 2.0);
    g.act(PlayerAct::Attack {
        swing: Swing::Right,
        power: false,
    });
    let lunged = go(&mut g, &mut f, RUN, 0.4);
    let heaviest = g
        .clips()
        .first()
        .and_then(|c| p.animation_path(c.animation));
    let heaviest = heaviest.unwrap_or_default().to_ascii_lowercase();
    assert!(
        heaviest.ends_with("1hm_runfwdattackright.hkx"),
        "{heaviest}"
    );
    assert!(lunged < 0.5, "moved {lunged} by its clips");
}

/// The heaviest clip's file name, lower case.
fn heaviest(g: &PlayerGraph, p: &Project) -> String {
    let path = g
        .clips()
        .first()
        .and_then(|c| p.animation_path(c.animation));
    let path = path.unwrap_or_default().to_ascii_lowercase();
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// The arms' clip: the heaviest that leaves the root to another (a bone
/// switch's child), else the heaviest.
fn arms(g: &PlayerGraph, p: &Project) -> String {
    let off_root = |c: &&sky_hkx::graph::ClipSample| {
        c.mask
            .is_some_and(|m| bone_weight(p.bone_weights(m), 0) == 0.0)
    };
    let c = g.clips().iter().find(off_root).or(g.clips().first());
    let path = c.and_then(|c| p.animation_path(c.animation));
    let path = path.unwrap_or_default().to_ascii_lowercase();
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// A weapon that takes both hands is the left hand's type too: its block
/// is its own, a bow raises none, and a crossbow stands with it held.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_weapon_in_both_hands_blocks_and_stands_with_its_own_clips() {
    let (Some(third), Some(first)) = (
        project("meshes/actors/character/defaultmale.hkx"),
        project(FIRST_PERSON_BEHAVIOR),
    ) else {
        return;
    };
    // The record's types: greatsword, battleaxe, bow, crossbow; then the
    // readied clip in third person and the clip with the block held.
    for (kind, ranged, idle, block) in [
        (5, false, "2hm_idle.hkx", "2hm_blockidle.hkx"),
        (6, false, "2hw_idle.hkx", "2hw_blockidle.hkx"),
        (7, true, "bow_idleheld.hkx", "bow_idleheld.hkx"),
        (9, true, "crossbow_idleheld.hkx", "crossbow_idleheld.hkx"),
    ] {
        let weapon = Some(EquippedWeapon {
            form: sky_loadorder::GlobalFormId(1),
            info: WeaponInfo {
                animation_type: kind,
                ..WeaponInfo::default()
            },
        });
        let gear = Gear {
            weapon: (!ranged).then(|| weapon.clone()).flatten(),
            ranged: ranged.then_some(weapon).flatten(),
            ..Gear::default()
        };
        for (p, third_person) in [(&third, true), (&first, false)] {
            let mut g = if third_person {
                PlayerGraph::new(Arc::clone(p))
            } else {
                PlayerGraph::first_person(Arc::clone(p))
            };
            let mut f = PlayerFrame {
                grounded: true,
                drawn: Some(hands(Some(&gear), ranged, [false; 2])),
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 6.0);
            let name = arms(&g, p);
            assert_eq!(name, idle, "type {kind}, third {third_person}");

            g.act(PlayerAct::Block(true));
            go(&mut g, &mut f, 0.0, 1.0);
            assert_eq!(arms(&g, p), block, "type {kind}, third {third_person}");
        }
    }
}
