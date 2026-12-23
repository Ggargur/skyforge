//! Which way vanilla's billboard cards lie in their node's own frame,
//! per `BillboardMode`: the data `Billboard::from_mode` is checked
//! against. No GPU needed; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it billboards_real:: -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use glam::{Mat4, Vec3};
use sky_nif::{Block, Nif, NodeKind};
use sky_render::effect::Billboard;
use sky_render::mesh::transform_to_mat4;
use sky_vfs::Vfs;

fn vanilla_with_dlc() -> Vfs {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.ends_with(".bsa")
                    && (n.starts_with("Skyrim - ")
                        || ["Dawnguard", "HearthFires", "Dragonborn"]
                            .iter()
                            .any(|d| n.starts_with(d)))
            })
        })
        .collect();
    archives.sort();
    Vfs::builder().archives(archives).build().expect("mount")
}

/// How a billboard's cards lie, in the node's own frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lie {
    /// Thin along local Z: the face looks along +Z (and the card is
    /// long along Y or X).
    FaceZ,
    /// Thin along local Y: the face looks along +Y, the card is
    /// Z-up and lies flat in XZ.
    FaceY,
    /// Thin along local X.
    FaceX,
    /// Not a flat card (a volume, or a point).
    Other,
}

/// The thin axis of the points `pts` (a card is thinner than a fifth of
/// its widest side along exactly one axis).
fn lie(pts: &[Vec3]) -> Lie {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in pts {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let e = (hi - lo).to_array();
    let widest = e.iter().cloned().fold(0.0, f32::max);
    if widest <= 0.0 {
        return Lie::Other;
    }
    let thin: Vec<usize> = (0..3).filter(|&i| e[i] < widest * 0.2).collect();
    match thin.as_slice() {
        [0] => Lie::FaceX,
        [1] => Lie::FaceY,
        [2] => Lie::FaceZ,
        _ => Lie::Other,
    }
}

/// Per billboard mode, how many cards lie each way, and their files.
type Lies = BTreeMap<u16, BTreeMap<Lie, (usize, Vec<String>)>>;

/// How many files are listed for each way of lying.
const LISTED: usize = 80;

/// The [`Lies`] of every vanilla mesh (per node, its meshes' vertices
/// together).
fn scan(vfs: &Vfs) -> Lies {
    let paths: Vec<String> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .map(str::to_owned)
        .collect();
    let mut out = Lies::new();
    // Merged in the order of the paths: the files listed are the first ones.
    for part in crate::par_blocks(&paths, 64, |block| scan_files(vfs, block)) {
        for (mode, lies) in part {
            for (lie, (n, files)) in lies {
                let entry = out.entry(mode).or_default().entry(lie).or_default();
                entry.0 += n;
                for file in files {
                    if entry.1.len() < LISTED && !entry.1.contains(&file) {
                        entry.1.push(file);
                    }
                }
            }
        }
    }
    out
}

fn scan_files(vfs: &Vfs, paths: &[String]) -> Lies {
    let mut out = Lies::new();
    for path in paths {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(nif) = Nif::parse(&bytes) else {
            continue;
        };
        let mut parent: HashMap<u32, Option<u32>> = HashMap::new();
        let mut world: HashMap<u32, Mat4> = HashMap::new();
        let mut modes: HashMap<u32, u16> = HashMap::new();
        let mut shapes: Vec<u32> = Vec::new();
        for v in nif.walk() {
            if parent.contains_key(&v.index) {
                continue;
            }
            parent.insert(v.index, v.parent);
            world.insert(v.index, transform_to_mat4(&v.transform));
            match v.block {
                Block::Node(n) => {
                    if let NodeKind::NiBillboardNode { mode } = n.kind {
                        modes.insert(v.index, mode);
                    }
                }
                Block::TriShape(_) | Block::Geometry(_) => shapes.push(v.index),
                _ => {}
            }
        }
        if modes.is_empty() {
            continue;
        }
        let mut points: HashMap<u32, Vec<Vec3>> = HashMap::new();
        for s in shapes {
            let Ok(Some(mesh)) = nif.mesh(s) else {
                continue;
            };
            // The nearest billboard above the shape.
            let mut at = parent.get(&s).copied().flatten();
            let mut found = None;
            while let Some(i) = at {
                if modes.contains_key(&i) {
                    found = Some(i);
                    break;
                }
                at = parent.get(&i).copied().flatten();
            }
            let Some(b) = found else { continue };
            let to_local = world[&b].inverse() * world[&s];
            points.entry(b).or_default().extend(
                mesh.positions
                    .iter()
                    .map(|p| to_local.transform_point3(Vec3::from(*p))),
            );
        }
        for (b, pts) in points {
            let entry = out
                .entry(modes[&b])
                .or_default()
                .entry(lie(&pts))
                .or_default();
            entry.0 += 1;
            if entry.1.len() < LISTED && !entry.1.contains(path) {
                entry.1.push(path.clone());
            }
        }
    }
    out
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_billboards_lie_the_way_their_mode_expects() {
    let vfs = vanilla_with_dlc();
    let found = scan(&vfs);
    for (mode, lies) in &found {
        for (l, (n, files)) in lies {
            println!("mode {mode}: {l:?} x{n}: {} files", files.len());
        }
    }
    // Which rule each mode takes is what the cards need: mode 1's face
    // looks along local +Z, mode 5's along local +Y.
    let count = |mode: u16, l: Lie| {
        found
            .get(&mode)
            .and_then(|m| m.get(&l))
            .map_or(0, |(n, _)| *n)
    };
    assert_eq!(Billboard::from_mode(1), Billboard::AboutLongAxis);
    assert_eq!(Billboard::from_mode(5), Billboard::AboutUp);
    assert!(count(1, Lie::FaceZ) > 300, "mode 1 cards face +Z");
    assert!(count(1, Lie::FaceZ) > 20 * count(1, Lie::FaceY));
    assert!(count(5, Lie::FaceY) > 30, "mode 5 cards face +Y");
    assert!(count(5, Lie::FaceY) > 4 * count(5, Lie::FaceZ));
    // The spell hand and cast art, and the Apocrypha respec rooms.
    for file in [
        "meshes/magic/fxfirecloakhandeffects.nif",
        "meshes/dlc02/dungeons/apocrypha/respec/aporespecalchemy.nif",
    ] {
        let listed = found[&5][&Lie::FaceY].1.contains(&file.to_owned());
        assert!(listed, "{file} has a mode-5 card facing +Y");
    }
}
