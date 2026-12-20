use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use glam::Vec3;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::root_motion;
use sky_vfs::Vfs;
const DT: f32 = 1.0 / 30.0;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn probe() {
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = Arc::new(sources.build_vfs().unwrap());
    for path in ["meshes/actors/character/defaultmale.hkx", "meshes/actors/canine/wolfproject.hkx"] {
        let Some(p) = vfs_projects(Arc::clone(&vfs))(path) else { println!("no {path}"); continue };
        println!("== {path}");
        for speed in [20.0f32, 40.0, 60.0, 82.0, 100.0, 130.0, 180.0, 250.0, 300.0, 350.0, 400.0] {
            let mut a = Animator::new(Arc::clone(&p), 0.0);
            let mut feet = Vec3::ZERO;
            let mut prev: HashMap<u32, f32> = HashMap::new();
            let mut sum = 0.0; let mut n = 0;
            let mut names = String::new();
            for i in 0..(8.0 / DT) as usize {
                feet.x += speed * DT;
                a.update(feet, 0.0, speed, None, DT);
                let mut v = 0.0;
                let mut cur = HashMap::new();
                for c in a.clips() {
                    cur.insert(c.animation, c.time);
                    let Some(m) = p.motion(c.animation) else { continue };
                    let Some(&b) = prev.get(&c.animation) else { continue };
                    let step = if c.time >= b { root_motion::sample(m, c.time).relative_to(root_motion::sample(m, b)) }
                        else { root_motion::total(m).relative_to(root_motion::sample(m, b)).then(root_motion::sample(m, c.time)) };
                    v += c.weight * step.at.y / DT;
                }
                prev = cur;
                if i as f32 * DT > 4.0 { sum += v; n += 1; }
                if i == 200 { for c in a.clips() { names += &format!("{}:{:.2}@{:.2} ", p.animation_path(c.animation).unwrap_or_default().rsplit('/').next().unwrap_or_default(), c.weight, c.time); } }
            }
            println!("cmd {speed:6.1}  root {:6.1}  {names}", sum / n as f32);
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn races() {
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let world = sources.open_world().unwrap();
    for id in world.ids_with_signature(*b"RACE") {
        let Some(Ok(rec)) = world.record(id) else { continue };
        let Ok(subs) = rec.subrecords() else { continue };
        let mut edid = String::new();
        let mut mv = Vec::new();
        for s in subs.filter_map(|s| s.ok()) {
            let sig = String::from_utf8_lossy(&s.signature.0).to_string();
            if &s.signature.0 == b"EDID" { edid = String::from_utf8_lossy(s.data).trim_end_matches('\0').to_string(); }
            if matches!(sig.as_str(), "WKMV"|"RNMV"|"SWMV"|"FLMV"|"SNMV"|"SPMV"|"MTYP") { mv.push(format!("{sig}={:x?}", s.data)); }
        }
        if edid.contains("Wolf") || edid.contains("Dragon") || edid == "NordRace" || edid.contains("Horse") { println!("{edid} {mv:?}"); }
    }
    for id in world.ids_with_signature(*b"MOVT") {
        let Some(Ok(rec)) = world.record(id) else { continue };
        let Ok(subs) = rec.subrecords() else { continue };
        let mut line = format!("{:08x}", id.0);
        for s in subs.filter_map(|s| s.ok()) {
            let sig = String::from_utf8_lossy(&s.signature.0).to_string();
            if sig == "EDID" || sig == "MNAM" { line += &format!(" {}", String::from_utf8_lossy(s.data).trim_end_matches('\0')); }
            if sig == "SPED" { let f: Vec<f32> = s.data.chunks(4).map(|c| f32::from_le_bytes([c[0],c[1],c[2],c[3]])).collect(); line += &format!(" {f:?}"); }
        }
        println!("{line}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn classes() {
    use std::collections::BTreeMap;
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = sources.build_vfs().unwrap();
    let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut files = 0;
    for p in vfs.list("meshes/actors/").map(String::from).collect::<Vec<_>>() {
        let l = p.to_ascii_lowercase(); let l = l.as_str();
        if !l.starts_with("meshes/actors/") || !l.contains("/behaviors/") || !l.ends_with(".hkx") { continue; }
        let Ok(b) = vfs.read(l) else { continue };
        let Ok(pf) = sky_hkx::packfile::Packfile::parse(&b) else { continue };
        files += 1;
        let mut seen = std::collections::BTreeSet::new();
        for o in pf.objects() {
            let e = counts.entry(o.class.to_string()).or_default();
            e.0 += 1;
            if seen.insert(o.class.to_string()) { e.1 += 1; }
        }
    }
    println!("{files} behavior files");
    let mut v: Vec<_> = counts.into_iter().collect();
    v.sort_by_key(|(_, c)| std::cmp::Reverse(c.0));
    for (k, (n, f)) in v { println!("{n:7} {f:4} {k}"); }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn expressions() {
    use sky_hkx::packfile::{Packfile, field};
    use std::collections::BTreeMap;
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = sources.build_vfs().unwrap();
    let mut all: BTreeMap<String, usize> = BTreeMap::new();
    for p in vfs.list("meshes/actors/").map(String::from).collect::<Vec<_>>() {
        let l = p.to_ascii_lowercase();
        if !l.contains("/behaviors/") || !l.ends_with(".hkx") { continue; }
        let Ok(b) = vfs.read(&l) else { continue };
        let Ok(pf) = Packfile::parse(&b) else { continue };
        for o in pf.objects() {
            if o.class != "hkbExpressionDataArray" { continue; }
            let Ok(arr) = pf.array(field(o.offset, 16).unwrap(), 24, "x") else { continue };
            for i in 0..arr.1 {
                let e = field(arr.0, 24 * i).unwrap();
                let s = pf.string(e).unwrap_or_default();
                let var = pf.i32(field(e, 8).unwrap(), "v").unwrap();
                let ev = pf.i32(field(e, 12).unwrap(), "e").unwrap();
                let mode = pf.u8(field(e, 16).unwrap(), "m").unwrap();
                *all.entry(format!("{s}  ->var {var} ev {ev} mode {mode}")).or_default() += 1;
            }
        }
    }
    let mut v: Vec<_> = all.into_iter().collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in v.iter() { println!("{n:5} {k}"); }
    println!("{} distinct", v.len());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn clip_bindings() {
    use std::collections::BTreeMap;
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = sources.build_vfs().unwrap();
    let mut all: BTreeMap<String, usize> = BTreeMap::new();
    for p in vfs.list("meshes/actors/").map(String::from).collect::<Vec<_>>() {
        let l = p.to_ascii_lowercase();
        if !l.contains("/behaviors/") || !l.ends_with(".hkx") { continue; }
        let Ok(b) = vfs.read(&l) else { continue };
        let Ok(g) = sky_hkx::behavior::BehaviorGraph::parse(&b) else { continue };
        for n in &g.nodes {
            for b in &n.bindings {
                let var = g.variables.get(b.variable as usize).map(|v| v.name.clone()).unwrap_or_default();
                *all.entry(format!("{} {} <- {}", n.class, b.member, var)).or_default() += 1;
            }
        }
    }
    let mut v: Vec<_> = all.into_iter().collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in v.iter().take(70) { println!("{n:5} {k}"); }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn dump_modifiers() {
    use sky_hkx::packfile::{Packfile, field};
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = sources.build_vfs().unwrap();
    let want = ["hkbDampingModifier", "BSSpeedSamplerModifier", "BSIsActiveModifier", "BSInterpValueModifier", "hkbEventDrivenModifier", "hkbModifierList", "hkbEvaluateExpressionModifier", "hkbModifierGenerator"];
    let mut shown: std::collections::BTreeMap<&str, usize> = Default::default();
    for p in ["meshes/actors/character/behaviors/0_master.hkx", "meshes/actors/canine/behaviors/canine.hkx", "meshes/actors/canine/behaviors/wolfbehavior.hkx", "meshes/actors/character/behaviors/mt_behavior.hkx", "meshes/actors/dragon/behaviors/dragonbehavior.hkx"] {
        let Ok(b) = vfs.read(p) else { println!("no {p}"); continue };
        let pf = Packfile::parse(&b).unwrap();
        for o in pf.objects() {
            let Some(&w) = want.iter().find(|w| **w == o.class) else { continue };
            let n = shown.entry(w).or_default();
            if *n >= 2 { continue; }
            *n += 1;
            let mut line = format!("{p} {w} name={:?} ", pf.string(field(o.offset, 56).unwrap()));
            for off in (72..112).step_by(4) {
                let u = pf.u32(field(o.offset, off).unwrap(), "x").unwrap();
                line += &format!("[{off}:{u:x}/{:.3}] ", f32::from_bits(u));
            }
            if let Some(set) = pf.ptr(field(o.offset, 16).unwrap()) {
                let (s, n) = pf.array(field(set, 16).unwrap(), 40, "b").unwrap();
                for i in 0..n {
                    let bb = field(s, 40 * i).unwrap();
                    line += &format!(" bind {:?}<-{} t{}", pf.string(bb), pf.i32(field(bb, 28).unwrap(), "v").unwrap(), pf.u8(field(bb, 33).unwrap(), "t").unwrap());
                }
            }
            println!("{line}");
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn isactive_bytes() {
    use sky_hkx::packfile::{Packfile, field};
    use std::collections::BTreeMap;
    let Some(d) = std::env::var_os("SKYRIM_DATA") else { return };
    let data = PathBuf::from(d);
    let sources = sky_game::load::Sources::from_data(&data, None, None).unwrap();
    let vfs = sources.build_vfs().unwrap();
    let mut pat: BTreeMap<String, usize> = BTreeMap::new();
    let mut speeds: BTreeMap<String, usize> = BTreeMap::new();
    for p in vfs.list("meshes/actors/").map(String::from).collect::<Vec<_>>() {
        let l = p.to_ascii_lowercase();
        if !l.contains("/behaviors/") || !l.ends_with(".hkx") { continue; }
        let Ok(b) = vfs.read(&l) else { continue };
        let Ok(pf) = Packfile::parse(&b) else { continue };
        for o in pf.objects() {
            if o.class == "BSIsActiveModifier" {
                let bytes = pf.bytes(field(o.offset, 72).unwrap(), 12, "b").unwrap();
                *pat.entry(format!("{bytes:?}")).or_default() += 1;
            }
        }
        // bound playbackSpeed variables' initial values
        let Ok(g) = sky_hkx::behavior::BehaviorGraph::parse(&b) else { continue };
        for n in &g.nodes { for bd in &n.bindings { if bd.member == "playbackSpeed" {
            if let Some(v) = g.variables.get(bd.variable as usize) { *speeds.entry(format!("{} initial {}", v.name, v.initial)).or_default() += 1; }
        } } }
    }
    println!("{pat:#?}\n{speeds:#?}");
}
