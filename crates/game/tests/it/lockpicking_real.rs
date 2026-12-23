//! How the lock and the pick lie, against the game's own models (#453):
//! the constants of `sky_game::lockpicking`. Needs `SKYRIM_DATA`.

use std::path::PathBuf;

use glam::{Mat3, Quat, Vec3};
use sky_game::lockpicking::*;
use sky_nif::{AnimData, Block, Interpolator, Nif, Transform};

/// The node `name`'s transform from its space to the file's.
fn node(nif: &Nif, name: &str) -> Transform {
    nif.walk_with_roots()
        .find(|v| v.block.av_object().and_then(|a| a.name()) == Some(name))
        .unwrap_or_else(|| panic!("no node {name}"))
        .transform
}

fn mat(t: Transform) -> (Mat3, Vec3) {
    let m = Mat3::from_cols_array_2d(&t.rotation).transpose();
    (m, Vec3::from(<[f32; 3]>::from(t.translation)))
}

/// Where the sequence `Intro` leaves node `name`: its last keys, else its
/// stored pose.
fn intro_end(nif: &Nif, name: &str) -> (Option<Vec3>, Option<Quat>) {
    let seq = nif.blocks().iter().find_map(|b| match b {
        Block::Sequence(s) if s.name.as_deref() == Some("Intro") => Some(s),
        _ => None,
    });
    let seq = seq.expect("Intro");
    let block = seq
        .blocks
        .iter()
        .find(|c| c.node_name.as_deref() == Some(name))
        .expect("animated");
    let Some(Block::Interpolator(i)) = nif.resolve(block.interpolator) else {
        panic!("no interpolator");
    };
    let Interpolator::Transform {
        translation,
        rotation,
        data,
        ..
    } = &**i
    else {
        panic!("not a transform");
    };
    let t = Vec3::from(<[f32; 3]>::from(*translation));
    let mut t = (t.x > -1e30).then_some(t);
    // Stored w, x, y, z.
    let quat = |q: [f32; 4]| (q[0] > -1e30).then(|| Quat::from_xyzw(q[1], q[2], q[3], q[0]));
    let mut r = quat((*rotation).into());
    if let Some(Block::AnimData(d)) = nif.resolve(*data)
        && let AnimData::Transform(keys) = &**d
    {
        let s = keys.evaluate(seq.stop_time);
        t = s
            .translation
            .map(|v| Vec3::from(<[f32; 3]>::from(v)))
            .or(t);
        r = s.rotation.and_then(|q| quat(q.into())).or(r);
    }
    (t, r)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_lock_and_the_pick_lie_as_their_models_say() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("archives");
    let read = |path: &str| Nif::parse(&vfs.read(path).expect(path)).expect(path);
    let lock = read(LOCK_MODEL);
    let pick = read(PICK_MODEL);
    let shiv = read("meshes\\interface\\lockpicking\\lockpickshiv01.nif");
    let half_turn = Mat3::from_rotation_y(LOCK_ROOT_TURN);
    // The lock model's root, and the same lock in the wrench's model.
    for (m, _) in [
        mat(node(&lock, "LockPickLock01")),
        mat(node(&shiv, "LockPickLock01")),
    ] {
        assert!(m.abs_diff_eq(half_turn, 1e-4), "{m}");
    }
    // The core under it, after the wrench's `Intro`.
    let (lock_at, _) = intro_end(&shiv, "LockPickLock01");
    let tumbler = shiv.walk().find(|v| {
        v.block.av_object().and_then(|a| a.name()) == Some("LockPickLockTumble")
    });
    let rest = mat(node(&shiv, "LockPickLock01")).1;
    let (_, world) = mat(tumbler.expect("core").transform);
    let core = world - rest + lock_at.expect("the lock moves");
    assert!(core.abs_diff_eq(CORE, 1e-3), "{core}");
    // The pick's `Intro`, and the pose the file stores.
    let turn = |a| Quat::from_rotation_x(a);
    for (name, at, angle) in [
        ("LockPick01", PICK_NODE, PICK_NODE_TURN),
        ("LockPickBody", PICK_BODY, PICK_BODY_TURN),
    ] {
        let (t, r) = intro_end(&pick, name);
        assert!(t.expect(name).abs_diff_eq(at, 1e-3), "{name}: {t:?}");
        assert!(r.expect(name).dot(turn(angle)).abs() > 0.9999, "{name}: {r:?}");
    }
    let (m, at) = mat(node(&pick, "LockPickBody"));
    let [x, y, z, w] = PICK_BODY_REST.map(Vec3::from);
    assert!(m.abs_diff_eq(Mat3::from_cols(x, y, z), 1e-4), "{m}");
    assert!(at.abs_diff_eq(w, 1e-3), "{at}");
}
