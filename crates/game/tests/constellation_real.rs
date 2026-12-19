//! The constellation data of the real game: the sky model's ring of
//! slots and its eighteen images, the star and the beam, their textures,
//! and the eighteen skills' perk trees the stars stand for. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-game --test constellation_real -- --ignored --nocapture`

use std::path::PathBuf;

use glam::Vec3;
use sky_esp::Plugin;
use sky_game::constellation::{
    LINE_LENGTH, LINE_MODEL, MODELS, RING_RADIUS, SKY_MODEL, SLOT_OF, SLOTS, STAR_MODEL, slot_yaw,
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
fn the_eighteen_images_stand_on_the_slots_and_every_skill_has_one() {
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
    // The table gives each of the eighteen skills a slot of its own.
    let mut slots = SLOT_OF.to_vec();
    slots.sort_unstable();
    assert_eq!(slots, (0..SLOTS).collect::<Vec<_>>());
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
            perks + edges < sky_game::constellation::MAX_STARS * 4,
            "{av}: {perks} + {edges}"
        );
    }
}
