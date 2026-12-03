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
    /// Stored NIF bitangent agrees with dP/du / tangent with dP/dv.
    frame_agree: [u64; 2],
    frame_total: u64,
}

fn uv_agreement(nif: &Nif, st: &mut MeshStats) {
    for m in nif.meshes().flatten() {
        if m.tangents.is_empty() || m.uvs.is_empty() {
            continue;
        }
        for t in m.indices.chunks_exact(3) {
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
        "tangent frames over {} triangles: NIF bitangent ~ +dP/du {:.1}%, NIF tangent ~ +dP/dv {:.1}%",
        st.frame_total,
        pct(st.frame_agree[0]),
        pct(st.frame_agree[1])
    );
    report(&fails);
    assert!(fails.is_empty(), "{} files failed", fails.len());
    // Pins the Bethesda naming the mesh packer relies on.
    assert!(pct(st.frame_agree[0]) > 90.0 && pct(st.frame_agree[1]) > 90.0);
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
