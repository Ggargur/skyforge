//! Skinning against vanilla data:
//! `SKYRIM_DATA=... cargo test -p sky-render --release --test skinning_real -- --ignored --nocapture`

use std::path::PathBuf;

use glam::Vec3;
use sky_render::Model;
use sky_render::skin::{Skeleton, palette, skin_point};
use sky_vfs::Vfs;

fn vanilla() -> Vfs {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("read Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(str::to_ascii_lowercase)
                .is_some_and(|n| {
                    n.ends_with(".bsa")
                        && [
                            "skyrim - ",
                            "update",
                            "dawnguard",
                            "hearthfires",
                            "dragonborn",
                        ]
                        .iter()
                        .any(|m| n.starts_with(m))
                })
        })
        .collect();
    archives.sort();
    Vfs::builder().archives(archives).build().expect("mount")
}

/// Skins vanilla body, armor and FaceGen shapes with the race skeleton in
/// its rest pose: bodies and armor stay where their NIF puts them (their
/// bind pose is the skeleton's rest pose) and the head sits on the neck.
#[test]
#[ignore]
fn skinning_with_the_skeleton_keeps_bodies_and_heads_in_place() {
    let vfs = vanilla();
    let bytes = vfs
        .read("meshes/actors/character/character assets/skeleton.nif")
        .expect("skeleton");
    let skel = Skeleton::from_nif_bytes(&bytes).expect("parse skeleton");
    println!("skeleton: {} bones", skel.bones.len());
    assert!(skel.bones.contains_key("npc head [head]"));
    let mut head_z = None;
    for path in [
        "meshes/actors/character/character assets/malebody_1.nif",
        "meshes/actors/character/character assets/malehands_0.nif",
        "meshes/armor/iron/male/cuirassheavy_1.nif",
        "meshes/actors/character/facegendata/facegeom/skyrim.esm/00013ba7.nif",
    ] {
        let model = Model::from_nif_bytes(&vfs.read(path).expect(path)).expect(path);
        assert!(model.is_skinned(), "{path}");
        let mut worst = 0.0f32;
        let mut zs = (f32::MAX, f32::MIN);
        for s in &model.shapes {
            let Some(skin) = &s.skin else { continue };
            let pal = palette(skin, &skel);
            for (v, sv) in s.mesh.vertices.iter().zip(&skin.vertices) {
                let p = Vec3::from(v.position);
                let q = skin_point(&pal, sv, p, 0.0);
                worst = worst.max((q - s.mesh.transform.transform_point3(p)).length());
                zs = (zs.0.min(q.z), zs.1.max(q.z));
            }
        }
        println!("{path}: worst offset from the NIF placement {worst:.3}, z {zs:?}");
        if path.contains("facegeom") {
            head_z = Some(zs);
        } else {
            assert!(worst < 1.0, "{path} moved by {worst}");
        }
    }
    let (lo, hi) = head_z.expect("head");
    assert!(
        lo > 100.0 && hi < 140.0,
        "head between neck and crown: {lo}..{hi}"
    );
}
