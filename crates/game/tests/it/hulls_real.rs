//! Creatures' hulls on the game's own skeletons; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it hulls_real:: -- --ignored --nocapture`

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use sky_game::physics::{add_actor_capsule, vfs_source};
use sky_physics::{CollisionWorld, Gait, MoveInput, Player, PlayerConfig, STEP};

fn world() -> Option<CollisionWorld> {
    let data = std::path::PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("meshes");
    Some(CollisionWorld::with_layers(
        vfs_source(Arc::new(vfs)),
        2,
        Default::default(),
    ))
}

fn skeleton(of: &str) -> String {
    format!("meshes/actors/{of}/skeleton.nif")
}

/// Ahead, behind and to the side, the hull of `of` at scale 1.
fn sides(w: &mut CollisionWorld, of: &str) -> Option<[f32; 3]> {
    let hull = w.skeleton_hull(&skeleton(of), 1.0)?;
    // Yaw 0: facing +x.
    Some([Vec3::X, -Vec3::X, Vec3::Y].map(|d| hull.extent(Vec3::ZERO, 0.0, d * 100.0)))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn animals_are_as_long_as_their_skeletons_say_and_people_keep_their_capsule() {
    let Some(mut w) = world() else { return };
    // Bounds (half extents): wolf 20x74x39, cow 26x90x50, horse
    // 32x103x85. The deer and the mammoth carry a phantom.
    for (of, want) in [
        ("canine/character assets wolf", [74.0, 74.0, 20.0]),
        ("cow/character assets", [90.0, 90.0, 26.0]),
        ("horse/character assets", [103.0, 103.0, 32.0]),
        ("deer/character assets", [132.0, 81.0, 35.0]),
        ("mammoth/character assets", [200.0, 249.0, 89.0]),
    ] {
        let got = sides(&mut w, of).expect(of);
        eprintln!("{of}: ahead, behind, side {got:?}");
        for (g, x) in got.iter().zip(want) {
            assert!((g - x).abs() < 3.0, "{of}: {got:?}");
        }
    }
    // The human's bumper hangs ahead and is no body; its bound is wider
    // than long. The giant's second capsule hangs ahead too.
    assert_eq!(sides(&mut w, "character/character assets"), None);
    let giant = sides(&mut w, "giant/character assets").expect("phantom");
    assert!(giant.iter().all(|e| (e - 50.0).abs() < 1.0), "{giant:?}");
}

/// The player runs from `from` at the actor at the origin for eight
/// seconds; how close its feet came to each part of the hull, less the
/// part's radius and its own.
fn walks_at(w: &mut CollisionWorld, from: Vec2) -> f32 {
    let radius = PlayerConfig::default().radius;
    let mut p = Player::new(PlayerConfig::default(), from.extend(1.0));
    let input = MoveInput {
        wish: -from.normalize(),
        gait: Gait::Run,
        ..Default::default()
    };
    let hull = w.actor_hull(7).expect("hull").clone();
    let mut gap = f32::MAX;
    for _ in 0..(8.0 / STEP) as usize {
        p.step(w, &input, STEP);
        let at = p.feet();
        let near = hull.nearest(Vec3::ZERO, std::f32::consts::FRAC_PI_2, at);
        for ((near, r), part) in near.zip(hull.parts()) {
            // One whose axis is over the player's head is met by its
            // rounded underside alone, nearer than its radius.
            if part.a.z.min(part.b.z) < PlayerConfig::default().height {
                gap = gap.min((near - at).truncate().length() - r - radius);
            }
        }
    }
    gap
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_stops_at_the_hide_of_a_cow_a_wolf_and_a_mammoth() {
    let Some(mut w) = world() else { return };
    w.insert_box(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4000.0, 4000.0, 10.0));
    assert!(w.settle(std::time::Duration::from_secs(60)));
    for of in [
        "cow/character assets",
        "canine/character assets wolf",
        "mammoth/character assets",
    ] {
        // Drawn unturned, it faces +y.
        add_actor_capsule(&mut w, 7, &Mat4::IDENTITY, &skeleton(of));
        // From every side, and off its middle toward head and rump.
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let gap = walks_at(&mut w, Vec2::from_angle(a) * 700.0);
            assert!(gap > -6.0, "{of} from {k}: {gap} into it");
        }
    }
    // An arrow across the wolf's hind part, past its upright capsule.
    add_actor_capsule(
        &mut w,
        7,
        &Mat4::IDENTITY,
        &skeleton("canine/character assets wolf"),
    );
    let hull = w.actor_hull(7).expect("hull");
    let from = Vec3::new(-200.0, -55.0, 40.0);
    let shot = hull.segment_hit(
        Vec3::ZERO,
        std::f32::consts::FRAC_PI_2,
        from,
        from + Vec3::X * 400.0,
        1.0,
    );
    assert!(shot.is_some(), "missed its hind part");
}
