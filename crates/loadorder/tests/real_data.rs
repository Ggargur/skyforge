use sky_loadorder::*;
use std::path::PathBuf;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn real_data_masters_all_resolve() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut infos = Vec::new();
    let mut listed = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["esm", "esl", "esp"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            })
        })
        .collect();
    files.sort();
    for f in &files {
        let info = PluginInfo::from_path(f).expect("parse plugin");
        listed.push(info.name.clone());
        infos.push(info);
    }
    let ccc = std::fs::read_to_string(dir.join("Skyrim.ccc")).ok();
    let exists = |n: &str| infos.iter().any(|i| i.name.eq_ignore_ascii_case(n));
    let implicit = implicit_plugins(ccc.as_deref(), exists);
    let order = merge_order(&implicit, &listed);
    let (lo, report) = LoadOrder::build(infos, &order);
    assert!(report.is_clean(), "{:?}", report.issues);
    let mut refs = 0usize;
    for (i, p) in lo.plugins().iter().enumerate() {
        for slot in 0..=p.masters.len() {
            lo.resolve(i, (slot as u32) << 24 | 1).expect("resolve");
            refs += 1;
        }
    }
    println!(
        "{} plugins, {} master refs resolved, legacy_fits={}",
        lo.len(),
        refs,
        lo.legacy_fits()
    );
}
