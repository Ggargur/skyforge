//! Footstep events of the vanilla human graphs per second, for the player
//! and for an NPC, on flat ground and on the hills outside Whiterun; never
//! run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it footsteps_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::ai::is_foot_event;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::exterior::ExteriorStream;
use sky_game::physics::{PhysicsSink, Rig, collision_layers, movement, vfs_source};
use sky_game::player_graph::{PlayerFrame, PlayerGraph};
use sky_game::sink::RecordingScene;
use sky_game::stream::StreamConfig;
use sky_hkx::graph::Project;
use sky_physics::{CollisionWorld, Gait, MoveInput, PlayerConfig, STEP};

const THREADS: usize = 4;
/// Seconds each walk is counted, after one of getting going.
const SECONDS: f32 = 20.0;

fn data() -> Option<PathBuf> {
    std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
}

/// Where the feet were at each frame of a walk, whether on the ground, and
/// the heading walked.
type Track = Vec<(Vec3, bool, f32)>;

/// A straight walk on a flat floor.
fn flat(speed: f32) -> Track {
    let n = ((SECONDS + 1.0) / STEP) as usize;
    (0..n)
        .map(|i| (Vec3::new(speed * STEP * i as f32, 0.0, 0.0), true, 0.0))
        .collect()
}

/// Foot events per second: of the player's graph and of an NPC's, over
/// `track`, facing where it walks; the NPC is asked to move at
/// `speed(frame)`.
/// Counted as the game counts them (once per update), each one a sound.
fn count(project: &Arc<Project>, track: &Track, speed: impl Fn(usize) -> f32) -> (f32, f32) {
    let mut player = PlayerGraph::new(Arc::clone(project));
    let mut npc = Animator::new(Arc::clone(project), 0.0);
    let (mut mine, mut theirs) = (0, 0);
    let mut last = track[0].0;
    let steps = |raised: Vec<&str>| {
        let mut seen: Vec<&str> = Vec::new();
        for e in raised {
            if is_foot_event(e) && !seen.contains(&e) {
                seen.push(e);
            }
        }
        seen.len()
    };
    for (i, &(feet, grounded, heading)) in track.iter().enumerate() {
        let moved = (feet - last).truncate().length() / STEP;
        last = feet;
        player.update(
            &PlayerFrame {
                feet,
                yaw: heading,
                speed: moved,
                grounded,
                ..PlayerFrame::default()
            },
            STEP,
        );
        npc.update(feet, heading, speed(i), None, STEP);
        if i as f32 * STEP < 1.0 {
            continue;
        }
        mine += steps(player.raised_events().collect());
        theirs += steps(npc.raised_events().collect());
    }
    let secs = track.len() as f32 * STEP - 1.0;
    (mine as f32 / secs, theirs as f32 / secs)
}

/// The same walks over the collision of the hills around Whiterun. A walk
/// that is told to `turn` takes another heading when something stops it,
/// so that it goes on covering ground.
fn hills(data: &std::path::Path, gait: Gait, headings: &[f32], turn: bool) -> Vec<Track> {
    let setup = sky_game::exterior::open_worldspace(data, None, None, "Tamriel", (4, -3))
        .expect("open Tamriel");
    let world = Arc::clone(&setup.world);
    let mut stream = ExteriorStream::new(
        Arc::clone(&world),
        setup.worldspace,
        StreamConfig::default(),
        THREADS,
    );
    let cfg = PlayerConfig {
        movement: movement(&world),
        ..PlayerConfig::default()
    };
    let cw = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        THREADS,
        collision_layers(&world).unwrap_or_default(),
    );
    let mut rig = Rig::new(cw, cfg, setup.spawn.position);
    let mut scene = RecordingScene::default();
    let mut frame = |rig: &mut Rig, input: &MoveInput| {
        let feet = rig.player().feet();
        stream.update(
            &mut PhysicsSink {
                scene: &mut scene,
                world: Some(&mut rig.world),
            },
            feet,
            STEP,
        );
        rig.frame(input, STEP, stream.ready_around(feet, 0));
    };
    let t = Instant::now();
    while rig.is_held() && t.elapsed() < Duration::from_secs(60) {
        frame(&mut rig, &MoveInput::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!rig.is_held(), "collision never became resident");
    headings
        .iter()
        .map(|&h| {
            let (mut h, mut still) = (h, 0);
            (0..((SECONDS + 1.0) / STEP) as usize)
                .map(|_| {
                    let input = MoveInput {
                        wish: Vec2::new(h.cos(), h.sin()),
                        gait,
                        ..MoveInput::default()
                    };
                    let from = rig.player().feet();
                    frame(&mut rig, &input);
                    let feet = rig.player().feet();
                    let stopped = (feet - from).truncate().length() < STEP * 20.0;
                    still = if stopped { still + 1 } else { 0 };
                    let walked = h;
                    if turn && still > 10 {
                        (h, still) = (h + 2.0, 0);
                    }
                    (feet, rig.player().grounded(), walked)
                })
                .collect()
        })
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn feet_fall_as_often_on_rough_ground_as_on_flat() {
    let Some(data) = data() else { return };
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let project = vfs_projects(vfs)("meshes/actors/character/defaultmale.hkx").expect("male");
    let headings = [0.0f32, 1.57, 3.0, -1.2];
    let mut wrong = Vec::new();
    // The forward clips: two footfalls a cycle of 1.133 s and 0.633 s.
    for (name, gait, speed, annotated) in [
        ("walk", Gait::Walk, 80.1f32, 2.0 / 1.133),
        ("run", Gait::Run, 370.0, 2.0 / 0.633),
    ] {
        let (player, npc) = count(&project, &flat(speed), |_| speed);
        println!("{name} flat: player {player:.2} npc {npc:.2} steps/s (the clip: {annotated:.2})");
        if [player, npc]
            .iter()
            .any(|r| (r / annotated - 1.0).abs() > 0.1)
        {
            wrong.push(format!("{name} flat: {player:.2} {npc:.2}"));
        }
        for (h, track) in headings.iter().zip(hills(&data, gait, &headings, true)) {
            let (mut climbed, mut travelled, mut air) = (0.0, 0.0, 0);
            for w in track.windows(2) {
                climbed += (w[1].0.z - w[0].0.z).abs();
                travelled += (w[1].0 - w[0].0).truncate().length();
                air += u32::from(!w[1].1);
            }
            let (player, npc) = count(&project, &track, |_| speed);
            println!(
                "{name} hills heading {h}: player {player:.2} npc {npc:.2} steps/s; \
                 {travelled:.0} units, {climbed:.0} up and down, {air} frames in the air"
            );
            // The player's graph is told the speed it really moves at,
            // which the slopes lower: only too many steps are wrong.
            if player > annotated * 1.2 || (npc / annotated - 1.0).abs() > 0.2 {
                wrong.push(format!("{name} hills {h}: {player:.2} {npc:.2}"));
            }
        }
    }
    // A speed that wavers across the walk's and run's line.
    let wavering = |i: usize| {
        if (i / 6).is_multiple_of(2) {
            170.0
        } else {
            190.0
        }
    };
    let (_, npc) = count(&project, &flat(180.0), wavering);
    println!("wavering about 178 units/s: npc {npc:.2} steps/s");
    if npc > 2.0 / 0.633 {
        wrong.push(format!("wavering: {npc:.2}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A player that runs into obstacles stands still: it does not shake back
/// and forth between two of their faces (issue #311), and its graph is
/// told a speed of about 0.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_blocked_player_does_not_shake() {
    let Some(data) = data() else { return };
    let headings = [0.0f32, 1.57, 3.0, -1.2];
    let mut wrong = Vec::new();
    for (h, track) in headings
        .iter()
        .zip(hills(&data, Gait::Run, &headings, false))
    {
        let step = |a: Vec3, b: Vec3| (b - a).truncate().length();
        // Half a second of steps that went nowhere over many units.
        let frames = track
            .windows(31)
            .filter(|w| {
                let path: f32 = w.windows(2).map(|s| step(s[0].0, s[1].0)).sum();
                step(w[0].0, w[30].0) < 5.0 && path > 10.0
            })
            .count();
        // The fastest step of the last second, held where it ended up.
        let speed = track[track.len() - 61..]
            .windows(2)
            .map(|s| step(s[0].0, s[1].0) / STEP)
            .fold(0.0f32, f32::max);
        println!("run hills heading {h}: {frames} shaking windows, ends at {speed:.2} units/s");
        if frames > 0 || speed > 5.0 {
            wrong.push(format!("{h}: {frames} windows, {speed:.2} units/s"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
