//! The animator on the vanilla human graph; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it animation_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec3;
use sky_ai::furniture::{MarkerUse, Side};
use sky_game::animation::{Animator, Pose, vfs_projects};
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;

fn animator() -> Option<Animator> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let project = vfs_projects(Arc::new(vfs))("meshes/actors/character/defaultmale.hkx")
        .expect("the male project");
    Some(Animator::new(project, 0.0))
}

/// The heaviest clip's file name.
fn top(a: &Animator) -> String {
    let c = a.clips().first().expect("a clip plays");
    a.project()
        .animation_path(c.animation)
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Sits (or lies) at `pose` for `seconds`.
fn hold(a: &mut Animator, pose: Pose, seconds: f32) {
    for _ in 0..(seconds / DT) as usize {
        a.update(Vec3::ZERO, 0.0, 0.0, Some(pose), DT);
    }
}

/// Leaves the furniture and walks off along +x at 80 units/s, as the AI
/// does: standing still while the animator is busy getting up (with
/// `wait`), else from the first frame. Seconds until the walk plays,
/// and the seconds spent getting up.
fn leave(a: &mut Animator, wait: bool) -> (Option<f32>, f32) {
    let mut feet = Vec3::ZERO;
    let mut busy = 0.0;
    for i in 0..(20.0 / DT) as usize {
        let still = wait && a.busy();
        if a.busy() {
            busy += DT;
        }
        let speed = if still { 0.0 } else { 80.0 };
        feet.x += speed * DT;
        a.update(feet, 0.0, speed, None, DT);
        if top(a) == "mt_walkforward.hkx" {
            return (Some(i as f32 * DT), busy);
        }
    }
    (None, busy)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_walk_off_after_getting_up_from_furniture() {
    let Some(mut a) = animator() else { return };
    for (pose, wait, held) in [
        ((MarkerUse::Sit, Side::Front, false), true, "chair_idle"),
        ((MarkerUse::Sit, Side::Left, false), false, "chair_idle"),
        ((MarkerUse::Sleep, Side::Left, false), true, "bed_leftsleep"),
        (
            (MarkerUse::Sleep, Side::Right, true),
            false,
            "bedroll_rightsleep",
        ),
        (
            (MarkerUse::Lean, Side::Behind, false),
            true,
            "wall_idlebackloop",
        ),
    ] {
        hold(&mut a, pose, 12.0);
        let seated = top(&a);
        assert!(
            seated.starts_with(held),
            "{pose:?}: {seated} {:?}",
            a.states()
        );
        let (walking, busy) = leave(&mut a, wait);
        println!("{pose:?} ({seated}): up in {busy:.2} s, walking after {walking:?} s");
        assert!(busy > 0.3, "{pose:?}: no exit clip played");
        let walking = walking.unwrap_or_else(|| panic!("{pose:?}: never walked: {:?}", a.states()));
        // The walk starts soon after the exit clip ends.
        assert!(walking < busy + 1.5, "{pose:?}: {walking} after {busy}");
        // Stop before the next piece of furniture.
        for _ in 0..30 {
            a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        }
        assert_eq!(top(&a), "mt_idle.hkx", "{:?}", a.states());
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_leaving_a_bed_while_getting_in_walk_off() {
    let Some(fresh) = animator() else { return };
    for pose in [
        (MarkerUse::Sleep, Side::Left, false),
        (MarkerUse::Sleep, Side::Right, true),
        (MarkerUse::Sit, Side::Front, false),
    ] {
        for frames in [1, 5, 30, 90, 150, 300, 450] {
            let mut a = fresh.clone();
            hold(&mut a, pose, frames as f32 * DT);
            let (walking, busy) = leave(&mut a, true);
            println!(
                "{pose:?} left after {frames} frames: up in {busy:.2} s, walking after {walking:?}"
            );
            let walking = walking.unwrap_or_else(|| {
                panic!(
                    "{pose:?} after {frames} frames: never walked: {:?}",
                    a.states()
                )
            });
            assert!(walking < 16.0, "{pose:?} after {frames} frames: {walking}");
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn walking_raises_foot_events() {
    let Some(mut a) = animator() else { return };
    let mut feet = Vec3::ZERO;
    let mut steps: Vec<(f32, String)> = Vec::new();
    for i in 0..(6.0 / DT) as usize {
        feet.x += 80.0 * DT;
        a.update(feet, 0.0, 80.0, None, DT);
        for e in a.raised_events() {
            // Blended clips raise the same trigger each (the driver keeps
            // one).
            if sky_game::ai::is_foot_event(e)
                && !steps.iter().any(|s| s.0 == i as f32 * DT && s.1 == e)
            {
                steps.push((i as f32 * DT, e.to_owned()));
            }
        }
    }
    println!(
        "{} foot events: {:?}",
        steps.len(),
        &steps[..steps.len().min(8)]
    );
    assert!(steps.iter().any(|s| s.1 == "FootLeft"));
    assert!(steps.iter().any(|s| s.1 == "FootRight"));
    // About two steps a second at a walk.
    assert!((6..=40).contains(&steps.len()), "{}", steps.len());
}

/// Getting up from a ragdoll on the vanilla human graph: its own events
/// (`RagdollInstant`, `GetUpStart`) play the get-up clips and `GetUpExit`
/// ends them by itself, and the actor is busy until then.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_human_graph_gets_up_from_a_ragdoll_and_lets_go_by_itself() {
    let Some(mut a) = animator() else { return };
    for _ in 0..(1.0 / DT) as usize {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert!(!a.busy());
    assert!(a.get_up(), "the human graph has the events");
    assert!(a.busy());
    let mut seen = Vec::new();
    let mut busy = 0.0;
    for _ in 0..(12.0 / DT) as usize {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        if !a.busy() {
            break;
        }
        busy += DT;
        let t = top(&a);
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    eprintln!("get-up clips {seen:?} for {busy:.1} s");
    assert!(!a.busy(), "the graph exits by itself");
    assert!(
        seen.iter().any(|c| c.contains("getup")),
        "a get-up clip plays: {seen:?}"
    );
    assert!(busy > 1.0 && busy < 8.0, "{busy}");
}

/// Into the saddle and out of it, at once: the rider's gait clips while
/// on the horse, the graph's own walk after (also with a graph made while
/// moving, as after a load).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_graph_rides_and_walks_again() {
    let Some(data) = std::env::var_os("SKYRIM_DATA") else {
        return;
    };
    let data = std::path::PathBuf::from(data);
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let project = vfs_projects(Arc::new(vfs))("meshes/actors/character/defaultmale.hkx")
        .expect("the human project");
    for standing in [true, false] {
        let mut a = sky_game::animation::Animator::new(Arc::clone(&project), 0.0);
        let mut x = 0.0;
        let mut walk = |a: &mut sky_game::animation::Animator, speed: f32| {
            for _ in 0..60 {
                x += speed / 30.0;
                a.update(glam::Vec3::new(x, 0.0, 0.0), 0.0, speed, None, 1.0 / 30.0);
            }
            // The pose under the graph's saddle offset.
            let clips = a.clips().iter().filter_map(|c| {
                let path = a.project().animation_path(c.animation)?;
                (!path.ends_with("saddle_offset.hkx")).then_some((c.weight, path))
            });
            let clip = clips.max_by(|a, b| a.0.total_cmp(&b.0));
            clip.expect("a clip").1
        };
        if standing {
            walk(&mut a, 0.0);
        }
        a.set_mounted(true);
        let riding = walk(&mut a, 80.0);
        assert!(riding.ends_with("horse_rider/walkforward.hkx"), "{riding}");
        a.set_mounted(false);
        let afoot = walk(&mut a, 80.0);
        assert!(
            !afoot.contains("horse_rider") && afoot.contains("walk"),
            "{afoot}"
        );
        let stood = walk(&mut a, 0.0);
        assert!(stood.contains("idle"), "{stood}");
    }
}

/// Issue #525: a body that walks back or to the side while it faces +x
/// plays that way's clip, and the pace of the clip moves it (the human
/// graph and the giant's read `Direction` and `Speed`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_step_back_or_to_the_side_plays_its_clip_and_moves_at_its_pace() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let get = vfs_projects(Arc::new(vfs));
    // Walking speeds: the movement types' of each, about.
    for (path, speed) in [
        ("meshes/actors/character/defaultmale.hkx", 75.0),
        ("meshes/actors/giant/giantproject.hkx", 60.0),
    ] {
        let project = get(path).expect("the project");
        for (way, clip) in [
            (Vec3::NEG_X, "back"),
            (Vec3::Y, "left"),
            (Vec3::NEG_Y, "right"),
        ] {
            let mut a = Animator::new(Arc::clone(&project), 0.0);
            let mut at = Vec3::ZERO;
            for i in 0..120 {
                if i >= 30 {
                    at += way * speed * DT;
                }
                a.update(at, 0.0, if i >= 30 { speed } else { 0.0 }, None, DT);
            }
            let top = top(&a).to_ascii_lowercase();
            assert!(top.contains(clip), "{path} {clip}: {top}");
            let pace = a.pace().expect("a pace");
            assert!((pace - speed).abs() < 0.2 * speed, "{path} {clip}: {pace}");
        }
    }
}
