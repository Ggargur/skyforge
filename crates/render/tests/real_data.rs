//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-render --release --test real_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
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

/// Runs `f` over `paths` on every core, collecting failures.
fn par_check<S: Default + Send>(
    paths: &[&str],
    vfs: &Vfs,
    f: impl Fn(&str, &[u8], &mut S) -> Result<(), String> + Sync,
    merge: impl Fn(&mut S, S) + Sync,
) -> (S, Vec<(String, String)>) {
    let total = Mutex::new((S::default(), Vec::new()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for part in paths.chunks(paths.len().div_ceil(threads).max(1)) {
            let (f, merge, total) = (&f, &merge, &total);
            s.spawn(move || {
                let mut st = S::default();
                let mut fails = Vec::new();
                for p in part {
                    let r = vfs
                        .read(p)
                        .map_err(|e| e.to_string())
                        .and_then(|b| f(p, &b, &mut st));
                    if let Err(e) = r {
                        fails.push((p.to_string(), e));
                    }
                }
                let mut t = total.lock().expect("lock");
                merge(&mut t.0, st);
                t.1.extend(fails);
            });
        }
    });
    total.into_inner().expect("lock")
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

/// Effect meshes draw nothing by default and something with
/// `draw_effects`; `EditorMarker` subtrees never draw; ordinary geometry
/// is unaffected.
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
            .len()
    };
    // (path, lit shapes that stay: creek beds and rocks are ordinary geometry)
    for (p, lit) in [
        ("meshes/effects/ambient/fxsmokelargeclose01.nif", 0),
        ("meshes/effects/ambient/fxglowfillrndlitmid.nif", 0),
        ("meshes/effects/fxcreekflatlong01.nif", 3),
    ] {
        let (def, dbg) = (load(p, ModelOptions::default()), load(p, debug));
        println!("{p}: default {def}, draw_effects {dbg}");
        assert_eq!(def, lit, "{p} draws effect shapes by default");
        assert!(dbg > def, "{p}: draw_effects adds nothing");
    }
    for p in [
        "meshes/markers/fireweaponmarker.nif",
        "meshes/markers/impactmarker01.nif",
    ] {
        assert_eq!(load(p, debug), 0, "{p}");
    }
    for p in [
        "meshes/clutter/barrel01.nif",
        "meshes/architecture/whiterun/wrcitywalls/wrwallmaingate01ext.nif",
    ] {
        let n = load(p, ModelOptions::default());
        assert!(n > 0 && n == load(p, debug), "{p}");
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
