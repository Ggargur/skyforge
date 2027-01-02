//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it real_data:: -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use sky_dds::Dds;
use sky_nif::Nif;
use sky_render::{Model, TextureUpload};
use sky_vfs::Vfs;

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

fn vanilla(prefix: &str) -> Vfs {
    let data = data_dir();
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("read Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".bsa"))
        })
        .collect();
    archives.sort();
    Vfs::builder().archives(archives).build().expect("mount")
}

/// Every vanilla archive: `Skyrim - *` plus the four DLC archives that
/// are present.
fn vanilla_with_dlc() -> Vfs {
    let data = data_dir();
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

/// Runs `f` over `paths` on every core, collecting failures.
fn par_check<S: Default + Send>(
    paths: &[&str],
    vfs: &Vfs,
    f: impl Fn(&str, &[u8], &mut S) -> Result<(), String> + Sync,
    merge: impl Fn(&mut S, S) + Sync,
) -> (S, Vec<(String, String)>) {
    // Small blocks, so no core is left with all the large files at the end.
    let parts = crate::par_blocks(paths, 32, |block| {
        let mut st = S::default();
        let mut fails = Vec::new();
        for p in block {
            let r = vfs
                .read(p)
                .map_err(|e| e.to_string())
                .and_then(|b| f(p, &b, &mut st));
            if let Err(e) = r {
                fails.push((p.to_string(), e));
            }
        }
        (st, fails)
    });
    let mut total = (S::default(), Vec::new());
    for (st, fails) in parts {
        merge(&mut total.0, st);
        total.1.extend(fails);
    }
    total
}

fn report(fails: &[(String, String)]) {
    println!("failures: {}", fails.len());
    for (p, e) in fails.iter().take(20) {
        println!("  {p}: {e}");
    }
}

#[derive(Default)]
struct MeshStats {
    files: usize,
    shapes: usize,
    vertices: usize,
    lit: usize,
    effect: usize,
    blended: usize,
    alpha_tested: usize,
    textures: usize,
    /// Stored NIF bitangent agrees with dP/du / tangent with dP/dv /
    /// counter-clockwise winding agrees with the vertex normal.
    frame_agree: [u64; 3],
    frame_total: u64,
}

fn uv_agreement(nif: &Nif, st: &mut MeshStats) {
    for m in nif.meshes().flatten() {
        if m.tangents.is_empty() || m.uvs.is_empty() {
            continue;
        }
        for t in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(usize::from);
            let p = |i: usize| glam::Vec3::from(m.positions[i]);
            let (e1, e2) = (p(b) - p(a), p(c) - p(a));
            let uv = |i: usize| m.uvs[i];
            let (du1, dv1) = (uv(b)[0] - uv(a)[0], uv(b)[1] - uv(a)[1]);
            let (du2, dv2) = (uv(c)[0] - uv(a)[0], uv(c)[1] - uv(a)[1]);
            let det = du1 * dv2 - du2 * dv1;
            if det.abs() < 1e-8 {
                continue;
            }
            let dpdu = (e1 * dv2 - e2 * dv1) / det;
            let dpdv = (e2 * du1 - e1 * du2) / det;
            if !(dpdu.length_squared() > 1e-12 && dpdv.length_squared() > 1e-12) {
                continue;
            }
            st.frame_total += 1;
            if glam::Vec3::from(m.bitangents[a]).dot(dpdu) > 0.0 {
                st.frame_agree[0] += 1;
            }
            if glam::Vec3::from(m.tangents[a]).dot(dpdv) > 0.0 {
                st.frame_agree[1] += 1;
            }
            if e1.cross(e2).dot(glam::Vec3::from(m.normals[a])) > 0.0 {
                st.frame_agree[2] += 1;
            }
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn pack_and_translate_every_vanilla_nif() {
    let vfs = vanilla("Skyrim - Meshes");
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    assert!(!paths.is_empty());
    let t = Instant::now();
    let (st, fails) = par_check(
        &paths,
        &vfs,
        |_, bytes, st: &mut MeshStats| {
            let nif = Nif::parse(bytes).map_err(|e| e.to_string())?;
            let model = Model::from_nif(&nif).map_err(|e| e.to_string())?;
            st.files += 1;
            st.shapes += model.shapes.len();
            for s in &model.shapes {
                st.vertices += s.mesh.vertices.len();
                match s.material.shading {
                    sky_render::material::Shading::Lit => st.lit += 1,
                    sky_render::material::Shading::Effect => st.effect += 1,
                    sky_render::material::Shading::Water => st.effect += 1,
                }
                st.blended += usize::from(s.material.is_blended());
                st.alpha_tested += usize::from(s.material.alpha.test.is_some());
                for v in &s.mesh.vertices {
                    let ok = v.position.iter().all(|x| x.is_finite())
                        && v.tangent[3].abs() == 1.0
                        && (glam::Vec3::from(v.normal).length() - 1.0).abs() < 1e-3;
                    if !ok {
                        return Err(format!("bad vertex in {:?}: {v:?}", s.name));
                    }
                }
            }
            st.textures += model.texture_paths().len();
            uv_agreement(&nif, st);
            Ok(())
        },
        |t, s| {
            t.files += s.files;
            t.shapes += s.shapes;
            t.vertices += s.vertices;
            t.lit += s.lit;
            t.effect += s.effect;
            t.blended += s.blended;
            t.alpha_tested += s.alpha_tested;
            t.textures += s.textures;
            t.frame_agree[0] += s.frame_agree[0];
            t.frame_agree[1] += s.frame_agree[1];
            t.frame_agree[2] += s.frame_agree[2];
            t.frame_total += s.frame_total;
        },
    );
    println!(
        "files {} shapes {} vertices {} lit {} effect {} blended {} alpha-tested {} texture refs {} in {:?}",
        st.files,
        st.shapes,
        st.vertices,
        st.lit,
        st.effect,
        st.blended,
        st.alpha_tested,
        st.textures,
        t.elapsed()
    );
    let pct = |n: u64| 100.0 * n as f64 / st.frame_total.max(1) as f64;
    println!(
        "tangent frames over {} triangles: NIF bitangent ~ +dP/du {:.1}%, NIF tangent ~ +dP/dv {:.1}%, CCW winding faces the normal {:.1}%",
        st.frame_total,
        pct(st.frame_agree[0]),
        pct(st.frame_agree[1]),
        pct(st.frame_agree[2])
    );
    report(&fails);
    assert!(fails.is_empty(), "{} files failed", fails.len());
    // Pins the Bethesda naming the mesh packer relies on.
    assert!(pct(st.frame_agree[0]) > 90.0 && pct(st.frame_agree[1]) > 90.0);
    // Pins `FrontFace::Ccw` in the pipelines.
    assert!(pct(st.frame_agree[2]) > 90.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn map_every_vanilla_dds() {
    let vfs = vanilla("Skyrim - Textures");
    let mut paths: Vec<&str> = vfs
        .list("textures/")
        .filter(|p| p.ends_with(".dds"))
        .collect();
    paths.sort_unstable();
    assert!(!paths.is_empty());
    let t = Instant::now();
    let (formats, fails) = par_check(
        &paths,
        &vfs,
        |_, bytes, st: &mut BTreeMap<String, usize>| {
            let dds = Dds::parse(bytes).map_err(|e| e.to_string())?;
            let up = TextureUpload::from_dds(&dds).map_err(|e| e.to_string())?;
            if up.levels.is_empty() || up.levels.iter().any(|l| l.bytes_per_row % 256 != 0) {
                return Err("bad level layout".into());
            }
            *st.entry(format!("{:?} -> {:?}", dds.format(), up.format))
                .or_default() += 1;
            Ok(())
        },
        |t, s| {
            for (k, v) in s {
                *t.entry(k).or_default() += v;
            }
        },
    );
    println!("{} textures in {:?}", paths.len(), t.elapsed());
    for (k, v) in &formats {
        println!("  {v:>7}  {k}");
    }
    report(&fails);
    assert!(fails.is_empty(), "{} textures failed", fails.len());
}

/// Fires carry a heat-shimmer plane (`Refraction` + `Fire_Refraction`)
/// whose "diffuse" is a normal map: drawn as colour it is the swirly purple
/// quad near Whiterun's creek (#38).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn heat_shimmer_planes_are_not_drawn_as_colour() {
    use sky_render::ModelOptions;
    let vfs = vanilla("Skyrim - Meshes");
    let debug = ModelOptions {
        draw_effects: true,
        ..ModelOptions::default()
    };
    for p in [
        "meshes/effects/fxfirewithembers01.nif",
        "meshes/clutter/woodfires/campfire01landburning.nif",
    ] {
        let bytes = vfs.read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
        let refracting = |o| {
            Model::from_nif_bytes_with(&bytes, o)
                .unwrap_or_else(|e| panic!("{p}: {e}"))
                .shapes
                .iter()
                .filter(|s| s.material.refraction)
                .count()
        };
        assert_eq!(refracting(ModelOptions::default()), 0, "{p}");
        assert!(refracting(debug) > 0, "{p}: no refraction shape found");
    }
}

/// Issue #105: every drawn shape of the nirnroot models (the plain plant,
/// the Blackreach crimson one and their variants) has a diffuse texture
/// that exists in the vanilla archives and decodes, as does every other
/// texture it binds. The pure white look was the `Own_Emit` colour drawn
/// over the texture (fixed in #108), not a texture that failed to load.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn nirnroot_materials_resolve_their_textures() {
    let vfs = vanilla_with_dlc();
    let models: Vec<String> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif") && p.contains("nirnroot"))
        .map(str::to_owned)
        .collect();
    println!("{models:?}");
    assert!(models.iter().any(|p| p == "meshes/plants/nirnroot01.nif"));
    let mut shapes = 0;
    for p in &models {
        let bytes = vfs.read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
        let model = Model::from_nif_bytes(&bytes).unwrap_or_else(|e| panic!("{p}: {e}"));
        for s in &model.shapes {
            let name = s.name.as_deref().unwrap_or("?");
            let diffuse = s
                .material
                .textures
                .diffuse
                .as_deref()
                .unwrap_or_else(|| panic!("{p} {name}: no diffuse"));
            for t in s.material.textures.iter() {
                let data = vfs
                    .read(t)
                    .unwrap_or_else(|e| panic!("{p} {name}: {t}: {e}"));
                Dds::parse(&data).unwrap_or_else(|e| panic!("{p} {name}: {t}: {e}"));
            }
            println!(
                "{p} {name}: {diffuse} own_emit {} glow_map {}",
                s.material.own_emit, s.material.glow_map
            );
            shapes += 1;
        }
    }
    assert!(shapes >= models.len(), "{shapes} shapes");
}

/// A placed reference draws no effect shape of its own (they are loaded
/// and marked, for the scene to play them), `EditorMarker` subtrees never
/// draw, and ordinary geometry is unaffected.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn effect_and_marker_shapes_are_filtered() {
    use sky_render::ModelOptions;
    let vfs = vanilla("Skyrim - Meshes");
    let debug = ModelOptions {
        draw_effects: true,
        ..ModelOptions::default()
    };
    let load = |p: &str, o: ModelOptions| {
        let bytes = vfs.read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
        Model::from_nif_bytes_with(&bytes, o)
            .unwrap_or_else(|e| panic!("{p}: {e}"))
            .shapes
    };
    // (path, lit shapes that stay: creek beds and rocks are ordinary geometry)
    for (p, lit) in [
        ("meshes/effects/ambient/fxsmokelargeclose01.nif", 0),
        ("meshes/effects/ambient/fxglowfillrndlitmid.nif", 0),
        ("meshes/effects/fxcreekflatlong01.nif", 3),
    ] {
        let def = load(p, ModelOptions::default());
        let still = def.iter().filter(|s| !s.effect).count();
        let effects = def.iter().filter(|s| s.effect).count();
        println!(
            "{p}: {} shapes, {still} still, {effects} effects",
            def.len()
        );
        assert_eq!(still, lit, "{p} draws effect shapes as its own");
        assert!(effects > 0, "{p}: no effect shape to play");
    }
    for p in [
        "meshes/markers/fireweaponmarker.nif",
        "meshes/markers/impactmarker01.nif",
    ] {
        assert_eq!(load(p, debug).len(), 0, "{p}");
    }
    for p in [
        "meshes/clutter/barrel01.nif",
        "meshes/architecture/whiterun/wrcitywalls/wrwallmaingate01ext.nif",
    ] {
        let n = load(p, ModelOptions::default()).len();
        assert!(n > 0 && n == load(p, debug).len(), "{p}");
    }
}

/// Observes the channel layout of model-space normal maps: samples each
/// map at the vertex UVs of the first 40 `Model_Space_Normals` shapes and
/// scores every signed axis permutation against the geometric normals.
/// The shader decodes `(r, b, g) * 2 - 1`, which this pins.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn model_space_normal_maps_store_xzy() {
    let data = data_dir();
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.to_string_lossy();
            n.contains("Skyrim - Textures") || n.contains("Skyrim - Meshes")
        })
        .collect();
    archives.sort();
    let vfs = Vfs::builder().archives(archives).build().expect("mount");
    const PERMS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut score = [0f64; 48];
    let (mut shapes, mut verts) = (0, 0usize);
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    'files: for p in paths {
        let Ok(nif) = vfs
            .read(p)
            .map_err(|_| ())
            .and_then(|b| Nif::parse(&b).map_err(|_| ()))
        else {
            continue;
        };
        for m in nif.meshes().flatten() {
            let mat = sky_render::Material::for_mesh(&nif, &m);
            let Some(tex) = mat.textures.normal.as_deref() else {
                continue;
            };
            if !mat.model_space_normals || m.uvs.is_empty() {
                continue;
            }
            let Ok(bytes) = vfs.read(tex) else { continue };
            let Ok(dds) = Dds::parse(&bytes) else {
                continue;
            };
            let Ok(px) = dds.decode_rgba8(0, 0) else {
                continue;
            };
            let (w, h) = (dds.width() as usize, dds.height() as usize);
            // MSN shapes carry no vertex normals; the packer rebuilds them.
            let packed = sky_render::pack_mesh(&m).expect("pack");
            for (uv, v) in m.uvs.iter().zip(&packed.vertices) {
                let x = (uv[0].rem_euclid(1.0) * w as f32) as usize % w;
                let y = (uv[1].rem_euclid(1.0) * h as f32) as usize % h;
                let t = &px[(y * w + x) * 4..][..3];
                let c = t
                    .iter()
                    .map(|&b| f32::from(b) / 127.5 - 1.0)
                    .collect::<Vec<_>>();
                for (pi, pm) in PERMS.iter().enumerate() {
                    for signs in 0..8 {
                        let d: f32 = (0..3)
                            .map(|k| {
                                let s = if signs >> k & 1 == 1 { -1.0 } else { 1.0 };
                                c[pm[k]] * s * v.normal[k]
                            })
                            .sum();
                        score[pi * 8 + signs] += f64::from(d);
                    }
                }
            }
            verts += m.uvs.len();
            shapes += 1;
            if shapes >= 40 {
                break 'files;
            }
        }
    }
    assert!(shapes > 0, "no model-space normal mapped shapes found");
    let (best, i) = score
        .iter()
        .copied()
        .zip(0..)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .expect("scores");
    let mean = best / verts as f64;
    println!(
        "{shapes} shapes / {verts} vertices: best layout perm {:?} signs {:03b}, mean cos {mean:.3}",
        PERMS[i / 8],
        i % 8
    );
    assert_eq!((PERMS[i / 8], i % 8), ([0, 2, 1], 0));
    assert!(mean > 0.8);
}

/// Raw texture strings of one NIF: (block kind, slot, string).
fn nif_texture_refs(nif: &Nif) -> Vec<(&'static str, usize, String)> {
    use sky_nif::Block;
    let mut out = Vec::new();
    for b in nif.blocks() {
        match b {
            Block::TextureSet(t) => out.extend(
                t.textures
                    .iter()
                    .enumerate()
                    .map(|(i, s)| ("set", i, s.clone())),
            ),
            Block::EffectShader(e) => {
                out.push(("effect", 0, e.source_texture.clone()));
                out.push(("effect", 1, e.greyscale_texture.clone()));
            }
            Block::SkyShader(s) => out.push(("sky", 0, s.source_texture.clone())),
            _ => {}
        }
    }
    out
}

/// Raw texture strings `texture_path` rejects (stray C0 control bytes in
/// `leveranimatingmetal.nif`); anything else dropped is a bug.
const REJECTED_RAW: &[&str] = &["\u{8}ERR", "\u{8}NOR"];

/// Texture paths that vanilla NIFs reference (after normalisation) but
/// the vanilla archives do not contain: leftovers of Bethesda's own data.
const MISSING_IN_VANILLA: &[&str] = &[
    // Actor textures of developer test NIFs and renamed or leftover character assets, never shipped.
    "textures/actors/alduin/alduineyes_n.dds",
    "textures/actors/bear/bearfurpass.dds",
    "textures/actors/character/femalechild/handfemale.dds",
    "textures/actors/character/femalechild/handfemale_n.dds",
    "textures/actors/character/femalechild/handfemale_sk.dds",
    "textures/actors/character/femalechild/headhuman.dds",
    "textures/actors/character/femalechild/headhuman_n.dds",
    "textures/actors/character/femalechild/headhuman_sk.dds",
    "textures/actors/character/femalechild/upperbodyfemale_n.dds",
    "textures/actors/character/femalechild/upperbodyfemale_sk.dds",
    "textures/actors/character/hair/hairlong01.dds",
    "textures/actors/character/hair/hairlong01_n.dds",
    "textures/actors/character/hair/hairlongm.dds",
    "textures/actors/character/hair/hairlongm_n.dds",
    "textures/actors/character/male/malebody1024_1_msn.dds",
    "textures/actors/character/male/malehands_0.dds",
    "textures/actors/character/male/malehands_0_msn.dds",
    "textures/actors/character/male/malehands_0_sk.dds",
    "textures/actors/character/male/maleleathercuffs.dds",
    "textures/actors/character/male/maleleathercuffs_em.dds",
    "textures/actors/character/male/maleleathercuffs_n.dds",
    "textures/actors/character/mouth/werewolfmouth.dds",
    "textures/actors/character/mouth/werewolfmouth_msn.dds",
    "textures/actors/character/werewolffemale/femalehead.dds",
    "textures/actors/character/werewolfmale/malehead_msn.dds",
    "textures/actors/dlc02/spider_poison/frostspiderpoison.dds",
    "textures/actors/dlc02/spider_poison/frostspiderpoison_n.dds",
    "textures/actors/dog/dognewuv.dds",
    "textures/actors/dog/dognewuv_n.dds",
    "textures/actors/dragon/dragon_snow_n.dds",
    // Trailer-demo dragon textures: assets of cut trailer meshes, never shipped.
    "textures/actors/dragon/temptrailerdragontextures/dragon4k.dds",
    "textures/actors/dragon/temptrailerdragontextures/dragon4k_n.dds",
    "textures/actors/dragon/temptrailerdragontextures/dragon4kalpha.dds",
    "textures/actors/dragon/temptrailerdragontextures/graddragonholeslgtest.dds",
    "textures/actors/dragon/temptrailerdragontextures/trailerdragon4k.dds",
    "textures/actors/dragon/temptrailerdragontextures/trailerdragon4k_n.dds",
    "textures/actors/dragon/temptrailerdragontextures/trailerdragonallalpha4k.dds",
    // Actor textures of developer test NIFs and renamed or leftover character assets, never shipped.
    "textures/actors/fireatronach/fireatronach.dds",
    "textures/actors/fireatronach/fireatronach_g.dds",
    "textures/actors/fireatronach/fireatronach_h.dds",
    "textures/actors/fireatronach/fireatronach_n.dds",
    "textures/actors/slaughterfish/slaughterfish_sk.dds",
    // Architecture textures whose files were renamed in production (Markarth house doorway, Solitude arch).
    "textures/architecture/markarth/bust1.dds",
    "textures/architecture/markarth/bust1_n.dds",
    "textures/architecture/markarth/darkrock.dds",
    "textures/architecture/markarth/darkrock3_n.dds",
    "textures/architecture/markarth/darkrock_n.dds",
    "textures/architecture/markarth/doorcarvings.dds",
    "textures/architecture/markarth/doorpattern_n.dds",
    "textures/architecture/markarth/housesteps.dds",
    "textures/architecture/markarth/housesteps_n.dds",
    "textures/architecture/markarth/lightrock3.dds",
    "textures/architecture/markarth/lightrock4.dds",
    "textures/architecture/markarth/mossrock1.dds",
    "textures/architecture/markarth/tilepattern1_n.dds",
    "textures/architecture/solitude/sstuccowall02.dds",
    "textures/architecture/solitude/sstuccowall02_n.dds",
    // Windhelm placeholder and "tempassets" kit textures: unused temp meshes, their textures were never shipped.
    "textures/architecture/windhelm/anotherwall1_nrmfdh.dds",
    "textures/architecture/windhelm/arena3b_n.dds",
    "textures/architecture/windhelm/blankslate.dds",
    "textures/architecture/windhelm/blankslate_n.dds",
    "textures/architecture/windhelm/boxn_nrm.dds",
    "textures/architecture/windhelm/deccolumn2n_n.dds",
    "textures/architecture/windhelm/iciccles.dds",
    "textures/architecture/windhelm/iciccles_n.dds",
    "textures/architecture/windhelm/outerheadbust.dds",
    "textures/architecture/windhelm/outerheadbust_n.dds",
    "textures/architecture/windhelm/outerstonewall.dds",
    "textures/architecture/windhelm/outerstonewallalpha_n.dds",
    "textures/architecture/windhelm/outerwallbrick.dds",
    "textures/architecture/windhelm/outerwallbrick_n.dds",
    "textures/architecture/windhelm/pitflag.dds",
    "textures/architecture/windhelm/pitflag_n.dds",
    "textures/architecture/windhelm/puddletest.dds",
    "textures/architecture/windhelm/room1.dds",
    "textures/architecture/windhelm/roomheight.dds",
    "textures/architecture/windhelm/saybdfn.dds",
    "textures/architecture/windhelm/stripeuv.dds",
    "textures/architecture/windhelm/wharenawallstains.dds",
    "textures/architecture/windhelm/whbasemortar.dds",
    "textures/architecture/windhelm/whblockold.dds",
    "textures/architecture/windhelm/whblockold_n.dds",
    "textures/architecture/windhelm/whflatstone01.dds",
    "textures/architecture/windhelm/whflatstone01_n.dds",
    "textures/architecture/windhelm/whice.dds",
    "textures/architecture/windhelm/whice01.dds",
    "textures/architecture/windhelm/whice01_n.dds",
    "textures/architecture/windhelm/whice2.dds",
    "textures/architecture/windhelm/whice_n.dds",
    "textures/architecture/windhelm/whicedecal01.dds",
    "textures/architecture/windhelm/whicedecal01_n.dds",
    "textures/architecture/windhelm/whicess.dds",
    "textures/architecture/windhelm/whirondeco.dds",
    "textures/architecture/windhelm/whqgatestatue01.dds",
    "textures/architecture/windhelm/whqgatestatue01_n.dds",
    "textures/architecture/windhelm/whslate01.dds",
    "textures/architecture/windhelm/whslate01_n.dds",
    "textures/architecture/windhelm/whsnow01.dds",
    "textures/architecture/windhelm/whsnow01_n.dds",
    "textures/architecture/windhelm/whsnowflat.dds",
    "textures/architecture/windhelm/whsnowflat_n.dds",
    "textures/architecture/windhelm/whstairs.dds",
    "textures/architecture/windhelm/whstairs_n.dds",
    "textures/architecture/windhelm/whstonerubble_n.dds",
    "textures/architecture/windhelm/whwindow2.dds",
    "textures/architecture/windhelm/whwindow2_n.dds",
    // Other textures referenced by shipped meshes but never shipped (renamed, test or leftover assets).
    "textures/armor/amuletsandrings/ringofnamira_e.dds",
    "textures/armor/thievesguild/m/thievesguildarmorcapm_nv2.dds",
    "textures/clothes/barkeeper/barkeepmaleoutfit.dds",
    "textures/clothes/barkeeper/barkeepmaleoutfit_n.dds",
    "textures/clothes/prisoner/m/clothesbloody.dds",
    "textures/clothes/prisoner/m/shoesbloody.dds",
    // Creation Club assets: they live in CC archives, outside the vanilla set.
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb00.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb01.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb02.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb03.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb04.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb05.dds",
    "textures/creationclub/_shared/dungeons/ayleidruins/arweb06.dds",
    "textures/creationclub/bgssse037/clutter/welkyndstone/welkyndstone_d.dds",
    "textures/creationclub/bgssse037/clutter/welkyndstone/welkyndstone_n.dds",
    // Build-machine source path (psdtextures, .tga) left in a shipped mesh.
    "textures/current/source/psdtextures/clothes/yarl/f/yarlfemalegloves.tga",
    "textures/current/source/psdtextures/clothes/yarl/f/yarlfemalegloves_n.tga",
    // Dawnguard paths referenced by shipped meshes but absent from the archives (typos, renamed files).
    "textures/dlc01/architecture/byohhouse/byohinterfaceblueprints01.dds",
    "textures/dlc01/architecture/byohhouse/byohinterfaceblueprints01_n.dds",
    "textures/dlc01/architecture/byohhouse/byohinterfaceblueprints02.dds",
    "textures/dlc01/architecture/byohhouse/byohinterfaceblueprints03.dds",
    "textures/dlc01/armor/falmer/falmerheavyhelmet_m.dds",
    "textures/dlc01/clutter/quest/redwaterskooma01_n.dds",
    "textures/dlc01/dungeons/ppdetailovergrowth01.dds",
    "textures/dlc01/dungeons/ppdetailovergrowth01_n.dds",
    "textures/dlc01/effects/gradients/gradsteamsoulcairncrater.dds",
    "textures/dlc01/furniture/oven01.dds",
    "textures/dlc01/furniture/oven01_g.dds",
    "textures/dlc01/furniture/oven01_n.dds",
    // Dragonborn paths referenced by shipped meshes but absent from the archives (typos, renamed files).
    "textures/dlc02/architecture/thirsk/meadhall/dlc2thirskbeam01_n .dds",
    "textures/dlc02/armor/stalhrimshield/stalhrim_shield_m.dds",
    "textures/dlc02/weapons/dwarvenbolts/transparent.dds",
    // Dungeon textures of test meshes (ship shader test, draugr emerge FX) and kit leftovers.
    "textures/dungeons/dwemerruins/dwemetalstrip01.dds",
    "textures/dungeons/dwemerruins/dwemetalstrip01_n.dds",
    "textures/dungeons/misc/shadefade01.dds",
    "textures/dungeons/misc/shadefade01_n.dds",
    "textures/dungeons/ppdetailovergrowth01.dds",
    "textures/dungeons/ppdetailovergrowth01_n.dds",
    "textures/dungeons/riften/ratwaybmudfloor01_disappearingground_draugremergefx.dds",
    "textures/dungeons/ships/specbroke01.dds",
    "textures/dungeons/ships/specbroke01_n.dds",
    // Effect textures of test and working-example meshes, plus a few shipped effects whose gradient or tile is missing.
    "textures/effects/cloudtestbrt.dds",
    "textures/effects/decaldragondamage01_g.dds",
    "textures/effects/fxdragonbones.dds",
    "textures/effects/fxdragonbones_n.dds",
    "textures/effects/fxdragondeathglow.dds",
    "textures/effects/fxdragondeathmeat.dds",
    "textures/effects/fxdragondeathskin.dds",
    "textures/effects/fxfireanim04.dds",
    "textures/effects/fxwatertile01_n_liztest_nrm.dds",
    "textures/effects/fxwatertile01_subtlen.dds",
    "textures/effects/fxwaterwall_liz.dds",
    "textures/effects/gradients/gradghostimpact.dds",
    "textures/effects/gradients/gradhotcoals2.dds",
    "textures/effects/gradients/gradpurple05_blur.dds",
    "textures/effects/waterliz2_darker.dds",
    "textures/effects/waterliz2_darker_n.dds",
    "textures/effects/waterliz2_more_darker.dds",
    "textures/effects/waterliz2_more_darker_n.dds",
    "textures/effects/waterstream00_n_flipped.dds",
    // Other textures referenced by shipped meshes but never shipped (renamed, test or leftover assets).
    "textures/flatnormal.tga",
    "textures/furniture/suburbansinglebed.dds",
    "textures/furniture/suburbansinglebed_n.dds",
    "textures/grey.bmp",
    "textures/interface/intmageconst.dds",
    "textures/interface/inttheifconst.dds",
    "textures/interface/intwarconst.dds",
    "textures/landscape/grass/blackreachgrassobj01.dds",
    "textures/landscape/grass/volcanicashgrass02_n.dds",
    "textures/landscape/rockset.dds",
    "textures/landscape/rocktile01.dds",
    "textures/landscape/rocktile01_n.dds",
    "textures/landscape/rocktile02.dds",
    "textures/landscape/rocktile02_n.dds",
    "textures/landscape/snow03_n.dds",
    "textures/terrain/tamriel/trees/tamrieltreelod_n.dds",
    "textures/trap/falmerclawtrap_n.dds",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_nif_texture_path_resolves_or_is_known_missing() {
    let vfs = vanilla_with_dlc();
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    let (missing, fails) = par_check(
        &paths,
        &vfs,
        |p,
         bytes,
         st: &mut (
            usize,
            BTreeMap<String, String>,
            std::collections::BTreeSet<String>,
        )| {
            let nif = Nif::parse(bytes).map_err(|e| e.to_string())?;
            for (kind, slot, raw) in nif_texture_refs(&nif) {
                let Some(t) = sky_render::material::texture_path(&raw) else {
                    if !raw.trim().is_empty() {
                        st.2.insert(raw.clone());
                    }
                    continue;
                };
                st.0 += 1;
                // A path must never be cut short or carry stray bytes.
                if t.chars().any(char::is_control) {
                    return Err(format!("{p} [{kind}{slot}]: {t:?}"));
                }
                if !vfs.exists(&t) {
                    st.1.entry(t)
                        .or_insert_with(|| format!("{p} [{kind}{slot}]"));
                }
            }
            Ok(())
        },
        |t, s| {
            t.0 += s.0;
            for (k, v) in s.1 {
                t.1.entry(k).or_insert(v);
            }
            t.2.extend(s.2);
        },
    );
    report(&fails);
    println!("rejected raw strings: {:?}", missing.2);
    assert_eq!(
        missing.2.iter().map(String::as_str).collect::<Vec<_>>(),
        REJECTED_RAW,
        "texture_path dropped a different set of strings"
    );
    let unexpected: Vec<_> = missing
        .1
        .iter()
        .filter(|(t, _)| !MISSING_IN_VANILLA.contains(&t.as_str()))
        .collect();
    let stale: Vec<_> = MISSING_IN_VANILLA
        .iter()
        .filter(|t| !missing.1.contains_key(**t))
        .collect();
    println!(
        "{} nifs, {} texture references, {} distinct missing ({} allowlisted)",
        paths.len(),
        missing.0,
        missing.1.len(),
        MISSING_IN_VANILLA.len()
    );
    for (t, ex) in &unexpected {
        println!("  UNEXPECTED {t}  e.g. {ex}");
    }
    for t in &stale {
        println!("  STALE allowlist entry {t}");
    }
    assert!(fails.is_empty());
    assert!(unexpected.is_empty(), "unexpected missing textures");
    assert!(stale.is_empty(), "allowlist entries that now resolve");
}

/// Census of vanilla shapes with the Refraction / Fire_Refraction flags:
/// pure distortion surfaces (heat shimmer, no colour) are hidden by default,
/// refraction shapes with a real colour map still draw.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn refraction_census() {
    use sky_render::ModelOptions;
    let vfs = vanilla_with_dlc();
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    let debug = ModelOptions {
        draw_effects: true,
        ..ModelOptions::default()
    };
    // (shapes with the flag, of which pure distortion, meshes, drawn shapes)
    let (c, fails) = par_check(
        &paths,
        &vfs,
        |p, bytes, st: &mut (usize, usize, Vec<String>, usize)| {
            let all = Model::from_nif_bytes_with(bytes, debug).map_err(|e| e.to_string())?;
            let shown = Model::from_nif_bytes(bytes).map_err(|e| e.to_string())?;
            let n = all.shapes.iter().filter(|s| s.material.refraction).count();
            if n > 0 {
                st.0 += n;
                st.1 += all
                    .shapes
                    .iter()
                    .filter(|s| s.material.is_pure_distortion())
                    .count();
                st.2.push(p.to_owned());
            }
            st.3 += shown
                .shapes
                .iter()
                .filter(|s| s.material.refraction)
                .count();
            Ok(())
        },
        |t, s| {
            t.0 += s.0;
            t.1 += s.1;
            t.2.extend(s.2);
            t.3 += s.3;
        },
    );
    report(&fails);
    println!(
        "refraction-flagged shapes {} in {} meshes: {} pure distortion (hidden), {} drawn with colour",
        c.0,
        c.2.len(),
        c.1,
        c.3
    );
    assert!(fails.is_empty());
    assert!(c.1 > 0, "no pure distortion shapes found");
    assert_eq!(c.0 - c.1, c.3, "coloured refraction shapes must all draw");
}

/// #461: the `CurrentPlane` sheets across the tall waterfall have no shader
/// property and are not drawn; an emitter mesh without one still emits.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn shapes_with_no_shader_are_not_drawn_and_still_emit() {
    let vfs = vanilla_with_dlc();
    let read = |p: &str| vfs.read(p).expect(p);
    let fall = Model::from_nif_bytes(&read("meshes/effects/fxwaterfallbodytall.nif")).unwrap();
    assert!(!fall.shapes.is_empty());
    let named = |s: &[sky_render::model::ModelShape]| {
        s.iter()
            .filter(|s| {
                s.name
                    .as_deref()
                    .is_some_and(|n| n.starts_with("CurrentPlane"))
            })
            .count()
    };
    assert_eq!(named(&fall.shapes), 0);
    assert!(named(&fall.unshaded) > 0);

    let nif = Nif::parse(&read("meshes/dlc01/effects/powerwordgaan.nif")).unwrap();
    let emitting = (0..nif.blocks().len() as u32)
        .filter_map(|i| sky_render::particles::ParticleSystemDesc::from_nif(&nif, i))
        .flat_map(|d| d.emitters)
        .filter(|e| matches!(&e.volume, sky_render::particles::Volume::Points(p) if !p.is_empty()))
        .count();
    assert!(emitting > 0);
}

/// #461: a particle system with no shader property came out as black
/// squares; one with a shader and no texture still plays.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_particle_system_with_no_shader_is_not_drawn() {
    let vfs = vanilla_with_dlc();
    let systems = |p: &str| {
        let nif = Nif::parse(&vfs.read(p).expect(p)).unwrap();
        (0..nif.blocks().len() as u32)
            .filter_map(|i| sky_render::particles::ParticleSystemDesc::from_nif(&nif, i))
            .filter_map(|d| d.name)
            .collect::<Vec<_>>()
    };
    let gol = systems("meshes/dlc02/dungeons/nordic/powerwordgol.nif");
    assert!(!gol.is_empty());
    assert!(!gol.iter().any(|n| n == "STREAKSARRAY09"), "{gol:?}");
    let rune = systems("meshes/dlc02/effects/runefrenzyprojectile.nif");
    assert!(rune.iter().any(|n| n == "particleSparks01"), "{rune:?}");
}

/// `Cast_Shadows` says what throws a shadow: nearly every solid shape of
/// the buildings, trees, rocks and bodies has it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn solid_shapes_say_that_they_cast_shadows() {
    let vfs = vanilla("Skyrim - Meshes");
    for (folder, least) in [
        ("meshes/architecture/", 0.9),
        ("meshes/landscape/trees/", 0.9),
        ("meshes/landscape/rocks/", 0.9),
        ("meshes/clutter/", 0.9),
        ("meshes/actors/character/character assets/", 0.9),
        ("meshes/armor/", 0.9),
    ] {
        let paths: Vec<&str> = vfs.list(folder).filter(|p| p.ends_with(".nif")).collect();
        let parts = crate::par_blocks(&paths, 32, |block| {
            let (mut casting, mut all) = (0usize, 0usize);
            for p in block {
                let Ok(bytes) = vfs.read(p) else { continue };
                let Ok(model) = Model::from_nif_bytes(&bytes) else {
                    continue;
                };
                for s in &model.shapes {
                    let m = &s.material;
                    let solid = m.shading == sky_render::material::Shading::Lit
                        && m.alpha.blend.is_none()
                        && !m.decal;
                    all += usize::from(solid);
                    casting += usize::from(solid && m.casts_shadows);
                }
            }
            (casting, all)
        });
        let (casting, all) = parts.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let share = casting as f64 / all.max(1) as f64;
        println!("{folder}: {casting} of {all} solid shapes cast ({share:.3})");
        assert!(share >= least, "{folder}");
    }
}
