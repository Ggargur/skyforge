use sky_loadorder::*;

fn info(name: &str, masters: &[&str], is_master: bool, light: bool) -> PluginInfo {
    PluginInfo::new(
        name,
        masters.iter().map(|s| s.to_string()).collect(),
        is_master,
        light,
    )
}
fn names(lo: &LoadOrder) -> Vec<String> {
    lo.plugins().iter().map(|p| p.name.clone()).collect()
}

// ---------- text parsing ----------

#[test]
fn plugins_txt_parses_active_inactive_comments_crlf() {
    let t = "# comment\r\n*Skyrim.esm\r\n\r\n*Mod A.esp\r\nInactive.esp\r\n  *Spaced.esp  \r\n";
    let e = parse_plugins_txt(t);
    let got: Vec<_> = e.iter().map(|p| (p.name.as_str(), p.active)).collect();
    assert_eq!(
        got,
        vec![
            ("Skyrim.esm", true),
            ("Mod A.esp", true),
            ("Inactive.esp", false),
            ("Spaced.esp", true)
        ]
    );
}

#[test]
fn loadorder_txt_parses_names_only() {
    let t = "# x\nSkyrim.esm\r\n\nA.esp\n";
    assert_eq!(parse_loadorder_txt(t), vec!["Skyrim.esm", "A.esp"]);
}

#[test]
fn implicit_plugins_vanilla_then_cc_existing_only() {
    let ccc = "ccA.esl\nccMissing.esl\n# c\nccB.esm\n";
    let exists = |n: &str| !n.eq_ignore_ascii_case("ccMissing.esl");
    let got = implicit_plugins(Some(ccc), exists);
    assert_eq!(
        got,
        vec![
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
            "ccA.esl",
            "ccB.esm"
        ]
    );
    assert_eq!(implicit_plugins(None, |_| true).len(), 5);
}

#[test]
fn merge_order_puts_implicit_first_case_insensitive() {
    let implicit = vec!["Skyrim.esm".to_string(), "Update.esm".to_string()];
    let listed = vec![
        "a.esp".to_string(),
        "UPDATE.ESM".to_string(),
        "b.esp".to_string(),
    ];
    assert_eq!(
        merge_order(&implicit, &listed),
        vec!["Skyrim.esm", "Update.esm", "a.esp", "b.esp"]
    );
}

// ---------- ordering ----------

#[test]
fn masters_before_non_masters() {
    let infos = vec![
        info("a.esp", &[], false, false),
        info("b.esm", &[], true, false),
        info("c.esp", &[], false, false),
        info("d.esl", &[], true, true),
    ];
    let pref: Vec<String> = ["a.esp", "b.esm", "c.esp", "d.esl"]
        .map(String::from)
        .to_vec();
    let (lo, rep) = LoadOrder::build(infos, &pref);
    assert_eq!(names(&lo), vec!["b.esm", "d.esl", "a.esp", "c.esp"]);
    assert!(rep.is_clean());
}

#[test]
fn lookup_is_case_insensitive_and_dedups() {
    let infos = vec![
        info("Skyrim.esm", &[], true, false),
        info("SKYRIM.ESM", &[], true, false),
    ];
    let (lo, _) = LoadOrder::build(infos, &[]);
    assert_eq!(lo.len(), 1);
    assert_eq!(lo.index_of("skyrim.ESM"), Some(0));
}

#[test]
fn info_from_header_uses_extension_and_flags() {
    assert!(PluginInfo::new("x.esl", vec![], false, false).is_master);
    assert!(PluginInfo::new("x.esl", vec![], false, false).is_light);
    assert!(PluginInfo::new("x.esm", vec![], false, false).is_master);
    assert!(!PluginInfo::new("x.esp", vec![], false, false).is_master);
    assert!(PluginInfo::new("x.esp", vec![], true, true).is_light);
}

fn tes4(flags: u32, masters: &[&str]) -> Vec<u8> {
    let sub = |sig: &[u8; 4], d: &[u8]| {
        let mut v = sig.to_vec();
        v.extend((d.len() as u16).to_le_bytes());
        v.extend(d);
        v
    };
    let mut hedr = 1.71f32.to_le_bytes().to_vec();
    hedr.extend(0i32.to_le_bytes());
    hedr.extend(0x800u32.to_le_bytes());
    let mut body = sub(b"HEDR", &hedr);
    for m in masters {
        let mut z = m.as_bytes().to_vec();
        z.push(0);
        body.extend(sub(b"MAST", &z));
        body.extend(sub(b"DATA", &0u64.to_le_bytes()));
    }
    let mut v = b"TES4".to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(flags.to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend([0u8; 4]);
    v.extend(44u16.to_le_bytes());
    v.extend(0u16.to_le_bytes());
    v.extend(body);
    v
}

#[test]
fn info_from_bytes_reads_header() {
    let i = PluginInfo::from_bytes("Mod.esp", &tes4(0x201, &["Skyrim.esm"])).expect("parse");
    assert_eq!(i.masters, vec!["Skyrim.esm"]);
    assert!(i.is_master && i.is_light);
    assert!(PluginInfo::from_bytes("Bad.esp", b"junk").is_err());
}

// ---------- master validation ----------

#[test]
fn missing_and_misordered_masters_reported_not_fatal() {
    let infos = vec![
        info("base.esm", &[], true, false),
        info("a.esp", &["b.esp", "base.esm"], false, false),
        info("b.esp", &["ghost.esm"], false, false),
    ];
    let pref: Vec<String> = ["base.esm", "a.esp", "b.esp"].map(String::from).to_vec();
    let (lo, rep) = LoadOrder::build(infos, &pref);
    assert_eq!(lo.len(), 3);
    assert!(rep.issues.contains(&Issue::MisorderedMaster {
        plugin: "a.esp".into(),
        master: "b.esp".into()
    }));
    assert!(rep.issues.contains(&Issue::MissingMaster {
        plugin: "b.esp".into(),
        master: "ghost.esm".into()
    }));
    assert_eq!(rep.issues.len(), 2);
}

// ---------- FormID resolution ----------

#[test]
fn resolve_maps_through_master_list() {
    let infos = vec![
        info("A.esm", &[], true, false),
        info("B.esm", &[], true, false),
        info("C.esp", &["B.esm", "A.esm"], false, false),
    ];
    let (lo, rep) = LoadOrder::build(infos, &[]);
    assert!(rep.is_clean());
    let c = lo.index_of("C.esp").expect("c");
    // index 0 -> B (pos 1), 1 -> A (pos 0), 2 -> self (pos 2)
    assert_eq!(
        lo.resolve(c, 0x0000_0123).expect("r"),
        GlobalFormId::new(1, 0x123)
    );
    assert_eq!(
        lo.resolve(c, 0x0100_0456).expect("r"),
        GlobalFormId::new(0, 0x456)
    );
    assert_eq!(
        lo.resolve(c, 0x0200_0789).expect("r"),
        GlobalFormId::new(2, 0x789)
    );
    assert_eq!(GlobalFormId::new(2, 0x789).0, (2u64 << 32) | 0x789);
    assert_eq!(GlobalFormId::new(2, 0x789).plugin_index(), 2);
    assert_eq!(GlobalFormId::new(2, 0x789).local_id(), 0x789);
}

#[test]
fn override_resolves_to_master_global_id() {
    let infos = vec![
        info("A.esm", &[], true, false),
        info("B.esp", &["A.esm"], false, false),
    ];
    let (lo, _) = LoadOrder::build(infos, &[]);
    let a = lo.resolve(0, 0x0000_0D62).expect("a own record");
    let b = lo.resolve(1, 0x0000_0D62).expect("b override");
    assert_eq!(a, b);
    assert_eq!(a, GlobalFormId::new(0, 0xD62));
}

#[test]
fn resolve_errors() {
    let infos = vec![
        info("A.esm", &[], true, false),
        info("B.esp", &["A.esm", "ghost.esm"], false, false),
    ];
    let (lo, _) = LoadOrder::build(infos, &[]);
    assert!(matches!(
        lo.resolve(1, 0x0100_0001),
        Err(Error::MissingMaster { .. })
    ));
    assert!(matches!(lo.resolve(9, 1), Err(Error::NoSuchPlugin(9))));
    assert_eq!(lo.resolve(1, 0).expect("null"), GlobalFormId::NULL);
}

#[test]
fn mod_index_at_or_past_master_count_is_the_plugin_itself() {
    let infos = vec![
        info("A.esm", &[], true, false),
        info("B.esp", &["A.esm"], false, false),
    ];
    let (lo, _) = LoadOrder::build(infos, &[]);
    // A has no masters, yet uses index 1 (vanilla AE Skyrim.esm does).
    assert_eq!(
        lo.resolve(0, 0x0100_0800).expect("a"),
        GlobalFormId::new(0, 0x800)
    );
    // B has one master: index 1 is itself, and so is anything above.
    assert_eq!(
        lo.resolve(1, 0x0100_0800).expect("b"),
        GlobalFormId::new(1, 0x800)
    );
    assert_eq!(
        lo.resolve(1, 0x0500_0800).expect("b"),
        GlobalFormId::new(1, 0x800)
    );
}

#[test]
fn light_plugin_owns_only_12_bits() {
    let infos = vec![
        info("L.esl", &[], true, true),
        info("M.esp", &["L.esl"], false, false),
    ];
    let (lo, _) = LoadOrder::build(infos, &[]);
    // own record inside range
    assert_eq!(
        lo.resolve(0, 0x0000_0FFF).expect("ok"),
        GlobalFormId::new(0, 0xFFF)
    );
    // own record out of range
    assert!(matches!(
        lo.resolve(0, 0x0000_1000),
        Err(Error::LightIdOutOfRange { .. })
    ));
    // reference to light master out of range
    assert!(matches!(
        lo.resolve(1, 0x0000_1000),
        Err(Error::LightIdOutOfRange { .. })
    ));
    assert_eq!(
        lo.resolve(1, 0x0000_0001).expect("ok"),
        GlobalFormId::new(0, 1)
    );
}

// ---------- legacy ----------

#[test]
fn to_legacy_small_order() {
    let infos = vec![
        info("A.esm", &[], true, false),
        info("L1.esl", &[], true, true),
        info("B.esp", &[], false, false),
        info("L2.esl", &[], true, true),
    ];
    let pref: Vec<String> = ["A.esm", "L1.esl", "B.esp", "L2.esl"]
        .map(String::from)
        .to_vec();
    let (lo, _) = LoadOrder::build(infos, &pref);
    // order: A, L1, L2, B
    assert!(lo.legacy_fits());
    assert_eq!(lo.to_legacy(GlobalFormId::new(0, 0x12)), Some(0x0000_0012));
    assert_eq!(lo.to_legacy(GlobalFormId::new(1, 0x34)), Some(0xFE00_0034));
    assert_eq!(lo.to_legacy(GlobalFormId::new(2, 0x34)), Some(0xFE00_1034));
    assert_eq!(lo.to_legacy(GlobalFormId::new(3, 0x56)), Some(0x0100_0056));
    assert_eq!(lo.to_legacy(GlobalFormId::new(99, 1)), None);
}

// ---------- no limit ----------

#[test]
fn no_plugin_limit_300_full_5000_light() {
    let mut infos = Vec::new();
    for i in 0..300 {
        infos.push(info(&format!("full{i}.esp"), &[], false, false));
    }
    for i in 0..5000 {
        infos.push(info(&format!("light{i}.esl"), &[], true, true));
    }
    // last full plugin overrides first light plugin and first full
    infos.push(info("top.esp", &["light0.esl", "full0.esp"], false, false));
    let (lo, rep) = LoadOrder::build(infos, &[]);
    assert!(rep.is_clean());
    assert_eq!(lo.len(), 5301);
    assert!(!lo.legacy_fits());
    let top = lo.index_of("top.esp").expect("top");
    assert_eq!(top, 5300);
    let last_light = lo.index_of("light4999.esl").expect("l");
    let g = lo.resolve(last_light, 0x0000_0ABC).expect("resolve");
    assert_eq!(g, GlobalFormId::new(last_light as u32, 0xABC));
    assert_eq!(lo.to_legacy(g), None);
    let f299 = lo.index_of("full299.esp").expect("f");
    assert_eq!(
        lo.resolve(f299, 0x00FF_FFFF).expect("full").local_id(),
        0xFF_FFFF
    );
    // override of light0 from top
    let o = lo.resolve(top, 0x0000_0042).expect("o");
    assert_eq!(
        o,
        GlobalFormId::new(lo.index_of("light0.esl").expect("l0") as u32, 0x42)
    );
    // distinct from any other plugin's id
    assert_ne!(lo.resolve(f299, 0x42).expect("x"), o);
}

#[test]
fn skyrim_ccc_is_read_from_the_game_folder_only() {
    let t = tempfile::TempDir::new().expect("tmp");
    let data = t.path().join("Data");
    std::fs::create_dir(&data).expect("mkdir");
    assert_eq!(read_ccc(&data), None);
    // A copy inside Data is not what the game reads.
    std::fs::write(data.join("Skyrim.ccc"), "ccInData.esl\n").expect("write");
    assert_eq!(read_ccc(&data), None);
    std::fs::write(t.path().join("Skyrim.ccc"), "ccA.esl\n").expect("write");
    assert_eq!(read_ccc(&data).as_deref(), Some("ccA.esl\n"));
}
