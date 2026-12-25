//! The constellation data of the real game: the sky model's ring of
//! slots and its eighteen images, the star and the beam, their textures,
//! and the eighteen skills' perk trees the stars stand for. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test -p sky-game --test it constellation_real:: -- --ignored --nocapture`

use std::path::PathBuf;

use glam::Vec3;
use sky_esp::Plugin;
use sky_game::constellation::{
    Constellation, LINE_LENGTH, LINE_MODEL, MODELS, RING_RADIUS, SKY_MODEL, SLOTS, STAR_MODEL,
    Star, Tree, slot_yaw,
};
use sky_nif::{Block, Nif};
use sky_records::{Avif, RecordBody, RecordView};
use sky_vfs::Vfs;

fn data() -> Option<PathBuf> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    dir
}

fn vfs(dir: &std::path::Path) -> Vfs {
    let mut b = Vfs::builder();
    for n in ["Skyrim - Meshes0.bsa", "Skyrim - Meshes1.bsa"] {
        b = b.archive(dir.join(n));
    }
    for n in 0..9 {
        let path = dir.join(format!("Skyrim - Textures{n}.bsa"));
        if path.exists() {
            b = b.archive(path);
        }
    }
    b.build().expect("vfs")
}

fn nif(vfs: &Vfs, path: &str) -> Nif {
    Nif::parse(&vfs.read(path).unwrap_or_else(|e| panic!("{path}: {e}")))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The named nodes of a model with their transforms from its root.
fn nodes(nif: &Nif) -> Vec<(String, [f32; 3])> {
    nif.walk()
        .filter_map(|v| match v.block {
            Block::Node(n) => Some((n.name()?.to_string(), v.transform.translation)),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sky_model_has_the_ring_of_slots_the_camera_turns_between() {
    let Some(dir) = data() else { return };
    let vfs = vfs(&dir);
    for m in MODELS {
        assert!(vfs.exists(m), "{m}");
    }
    let sky = nif(&vfs, SKY_MODEL);
    let nodes = nodes(&sky);
    // Point00..17: on the ring, 20 degrees apart, clockwise from +Y.
    for slot in 0..SLOTS {
        let name = format!("Point{slot:02}");
        let (_, at) = nodes
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("{name} missing"));
        let want = Vec3::new(slot_yaw(slot).cos(), slot_yaw(slot).sin(), 0.0) * RING_RADIUS;
        let got = Vec3::new(at[0], at[1], 0.0);
        assert!(
            (got - want).length() < 0.05,
            "{name}: {got} but the camera looks at {want}"
        );
    }
    // The nested domes the sky is made of, out to the 4000-unit background.
    let shapes: Vec<String> = sky
        .meshes()
        .filter_map(|m| m.ok()?.name.map(|n| n.to_string()))
        .collect();
    for dome in ["StarsBackground", "Panarama", "StarsNear01", "WarGas"] {
        assert!(
            shapes.iter().any(|n| n.split(':').next() == Some(dome)),
            "{dome} missing: {shapes:?}"
        );
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_eighteen_images_stand_on_the_slots() {
    let Some(dir) = data() else { return };
    let vfs = vfs(&dir);
    let sky = nif(&vfs, SKY_MODEL);
    let mut at = [None; SLOTS];
    for m in sky.meshes() {
        let m = m.expect("mesh");
        let Some(name) = m.name.as_deref() else {
            continue;
        };
        let Some(n) = name
            .strip_prefix("cImage")
            .and_then(|n| n.parse::<usize>().ok())
        else {
            continue;
        };
        assert!(n < SLOTS, "{name}");
        assert!(!m.positions.is_empty() && m.positions.len() < 200, "{name}");
        // Its middle, in the sky's space: on the ring's side, 92 units out.
        let mut c = Vec3::ZERO;
        for p in &m.positions {
            c += Vec3::from(m.transform.apply(*p));
        }
        c /= m.positions.len() as f32;
        let radius = c.truncate().length();
        assert!((80.0..100.0).contains(&radius), "{name}: {radius}");
        // `cImageNN` is at slot NN, within half a step.
        let yaw = c.y.atan2(c.x);
        let slot_yaw = slot_yaw(n);
        let off = (yaw - slot_yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        assert!(
            off.abs().to_degrees() < 10.0,
            "{name}: {} degrees off its slot",
            off.to_degrees()
        );
        at[n] = Some(c);
    }
    assert!(
        at.iter().all(Option::is_some),
        "an image is missing: {at:?}"
    );
    // The images' atlas and the tree's textures are in the data.
    for t in [
        "textures/interface/intconstellationimages.dds",
        "textures/interface/intperkstars01.dds",
        "textures/interface/intperklines.dds",
        "textures/interface/intstarstile01.dds",
        "textures/interface/intfullnebulapanarama.dds",
    ] {
        assert!(vfs.exists(t), "{t}");
    }
}

/// The part of `intconstellationimages.dds` each slot's quad shows
/// (u0, v0, u1, v1), with what is painted there and the skill the menu
/// puts on that slot. The pictures were looked at once; this pins which
/// one stands where.
const PICTURES: [(&str, [f32; 4]); 18] = [
    // a dagger in an S
    ("enchanting", [0.400, 0.379, 0.528, 0.847]),
    // an anvil
    ("smithing", [0.070, 0.295, 0.181, 0.781]),
    // a horned helmet
    ("heavyarmor", [0.821, 0.574, 0.998, 0.989]),
    // a round shield
    ("block", [0.805, 0.000, 0.995, 0.389]),
    // two hands on a sword
    ("twohanded", [0.119, 0.023, 0.272, 0.603]),
    // one arm with a sword
    ("onehanded", [0.069, 0.534, 0.230, 1.007]),
    // a bow and arrow
    ("marksman", [0.238, 0.792, 0.516, 1.000]),
    // chain links
    ("lightarmor", [0.519, 0.298, 0.692, 0.612]),
    // a snake
    ("sneak", [-0.005, 0.001, 0.182, 0.428]),
    // a lockpick and pins
    ("lockpicking", [-0.002, 0.511, 0.102, 0.985]),
    // a hand with a coin
    ("pickpocket", [0.625, 0.028, 0.813, 0.390]),
    // two faces
    ("speechcraft", [0.484, -0.015, 0.691, 0.462]),
    // a retort
    ("alchemy", [0.288, 0.000, 0.498, 0.232]),
    // three rings
    ("illusion", [0.195, 0.421, 0.400, 0.802]),
    // a portal
    ("conjuration", [0.505, 0.564, 0.655, 0.991]),
    // a burning hand
    ("destruction", [0.628, 0.575, 0.768, 1.000]),
    // a phoenix
    ("restoration", [0.245, 0.134, 0.519, 0.616]),
    // a tree
    ("alteration", [0.688, 0.384, 0.926, 0.926]),
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn each_slot_shows_the_picture_of_the_skill_the_menu_puts_there() {
    let Some(dir) = data() else { return };
    let sky = nif(&vfs(&dir), SKY_MODEL);
    let mut seen = 0;
    for m in sky.meshes() {
        let m = m.expect("mesh");
        let Some(n) = m
            .name
            .as_deref()
            .and_then(|n| n.strip_prefix("cImage"))
            .and_then(|n| n.parse::<usize>().ok())
        else {
            continue;
        };
        let mut uv = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for [u, v] in &m.uvs {
            uv = [uv[0].min(*u), uv[1].min(*v), uv[2].max(*u), uv[3].max(*v)];
        }
        let (skill, want) = PICTURES[n];
        assert_eq!(sky_ui::stats_menu::RING[n], skill, "slot {n}");
        assert!(
            uv.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002),
            "cImage{n:02} ({skill}): {uv:?}, not {want:?}"
        );
        seen += 1;
    }
    assert_eq!(seen, SLOTS);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_star_and_the_beam_are_the_sizes_the_frames_are_built_for() {
    let Some(dir) = data() else { return };
    let vfs = vfs(&dir);
    // The beam ends 56.2 units up its own y axis.
    let line = nodes(&nif(&vfs, LINE_MODEL));
    let (_, end) = line
        .iter()
        .find(|(n, _)| n == "BeamEnd")
        .expect("BeamEnd node");
    assert!((end[1] - LINE_LENGTH).abs() < 0.01, "{end:?}");
    // The star is a billboard of three quads.
    let star = nif(&vfs, STAR_MODEL);
    assert_eq!(star.meshes().filter(|m| m.is_ok()).count(), 3);
    assert!(
        nodes(&star).iter().any(|(n, _)| n == "FacingRoot"),
        "the star's billboard"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_skill_has_a_perk_tree_for_the_stars_to_stand_for() {
    let Some(dir) = data() else { return };
    let plugin = Plugin::open(dir.join("Skyrim.esm")).expect("Skyrim.esm");
    let localized = plugin.header().is_localized();
    let mut trees = std::collections::HashMap::new();
    for rec in plugin.records() {
        let rec = rec.expect("record");
        if rec.signature().0 != *b"AVIF" {
            continue;
        }
        let body = RecordBody::new(&rec).expect("body");
        let a = Avif::decode(&body, localized).expect("avif");
        if !a.nodes.is_empty() {
            let perks = a.nodes.iter().filter(|n| !n.perk.is_null()).count();
            let edges: usize = a.nodes.iter().map(|n| n.children.len()).sum();
            trees.insert(a.edid.to_string(), (perks, edges));
        }
    }
    for av in sky_ui::stats_menu::RING {
        let record = sky_runtime::progression::skill(av).expect("skill").record;
        let (perks, edges) = *trees
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(record))
            .unwrap_or_else(|| panic!("{av} ({record}) has no tree"))
            .1;
        // Perks to put stars on (the root has none) and few enough for
        // the cap on the sky's models.
        assert!((6..64).contains(&perks), "{av}: {perks} perks");
        assert!(
            perks <= sky_game::constellation::MAX_TREE_STARS,
            "{av}: {perks} + {edges}"
        );
    }
}

/// Where the stars of three trees stand in UESP's picture of the menu
/// (File:SR-menu-Skills_Menu.jpg, 1364 by 768, Destruction faced),
/// measured off it.
const PICTURED: [(&str, &[(f32, f32)]); 3] = [
    (
        "AVConjuration",
        &[
            (412.5, 385.0),
            (333.2, 309.3),
            (326.5, 242.3),
            (330.7, 213.7),
            (372.0, 202.2),
            (367.0, 216.8),
            (366.5, 245.2),
            (379.8, 328.0),
            (423.8, 329.8),
            (430.8, 260.8),
            (429.0, 240.7),
            (459.8, 315.7),
            (467.8, 276.3),
            (462.0, 244.3),
            (436.5, 208.0),
        ],
    ),
    (
        "AVDestruction",
        &[
            (671.2, 387.0),
            (732.5, 367.0),
            (747.2, 334.5),
            (711.7, 334.3),
            (735.2, 304.8),
            (707.5, 281.3),
            (721.3, 250.8),
            (720.3, 209.5),
            (683.7, 304.8),
            (683.7, 249.7),
            (660.0, 304.8),
            (655.8, 259.5),
            (628.5, 318.8),
            (623.5, 281.2),
        ],
    ),
    (
        "AVRestoration",
        &[
            (984.4, 384.4),
            (1048.0, 341.6),
            (1073.2, 307.6),
            (1097.6, 264.0),
            (994.0, 327.8),
            (974.4, 270.2),
            (977.8, 218.4),
            (949.6, 205.2),
            (860.2, 317.2),
            (927.4, 328.2),
            (932.6, 261.0),
            (873.8, 265.0),
        ],
    ),
];

/// Every skill's tree of `Skyrim.esm`, in the ring's order.
fn trees(dir: &std::path::Path) -> Vec<Tree> {
    let plugin = Plugin::open(dir.join("Skyrim.esm")).expect("Skyrim.esm");
    let localized = plugin.header().is_localized();
    let mut all = vec![Tree::default(); SLOTS];
    for rec in plugin.records() {
        let rec = rec.expect("record");
        if rec.signature().0 != *b"AVIF" {
            continue;
        }
        let body = RecordBody::new(&rec).expect("body");
        let a = Avif::decode(&body, localized).expect("avif");
        let skill = sky_ui::stats_menu::RING.iter().position(|av| {
            sky_runtime::progression::skill(av)
                .is_some_and(|k| k.record.eq_ignore_ascii_case(&a.edid))
        });
        let Some(slot) = skill else { continue };
        let perks = || a.nodes.iter().filter(|n| !n.perk.is_null());
        all[slot] = Tree {
            columns: perks().map(|n| n.grid.0).max().unwrap_or(0),
            stars: perks()
                .map(|n| Star {
                    grid: (n.grid.0 as f32 + n.offset.0, n.grid.1 as f32 + n.offset.1),
                    ..Star::default()
                })
                .collect(),
        };
    }
    all
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_stars_stand_where_the_games_picture_of_the_menu_has_them() {
    let Some(dir) = data() else { return };
    let trees = trees(&dir);
    let (w, h) = (1364.0, 768.0);
    let mut camera = Constellation::new();
    let faced = |av: &str| {
        let ring = sky_ui::stats_menu::RING.iter();
        ring.copied()
            .position(|r| sky_runtime::progression::skill(r).unwrap().record == av)
            .unwrap()
    };
    camera.open(faced("AVDestruction"));
    let places = camera.places(w / h, &trees);
    for (av, pictured) in PICTURED {
        let ours: Vec<(f32, f32)> = places[faced(av)]
            .iter()
            .flatten()
            .map(|p| (p.0 * w, p.1 * h))
            .collect();
        let mut taken = std::collections::HashSet::new();
        for &(x, y) in pictured {
            let (i, off) = ours
                .iter()
                .enumerate()
                .map(|(i, p)| (i, (p.0 - x).hypot(p.1 - y)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .expect("stars");
            assert!(off < 1.0, "{av}: ({x}, {y}) is {off} pixels off");
            assert!(taken.insert(i), "{av}: two stars at ({x}, {y})");
        }
        assert_eq!(ours.len(), pictured.len(), "{av}");
    }
    // Speech's long branch is on the viewer's left: its tree in record
    // order is the root perk, the five of Allure's branch, the three of
    // Bribery's (the UESP's File:SR-perktree-Speech.jpg shows it so).
    camera.open(faced("AVSpeechcraft"));
    let places = camera.places(w / h, &trees);
    let x: Vec<f32> = places[faced("AVSpeechcraft")]
        .iter()
        .map(|p| p.expect("on screen").0)
        .collect();
    assert_eq!(x.len(), 9);
    let mean = |r: &[f32]| r.iter().sum::<f32>() / r.len() as f32;
    assert!(mean(&x[1..6]) < mean(&x[6..9]), "{x:?}");
}
