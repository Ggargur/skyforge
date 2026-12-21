//! Every `SHOU` of the five masters names words and spells that exist,
//! and every `MGEF` names art, shaders, a projectile, a light, an
//! explosion and sounds of the right kinds, each decoding strictly. Run
//! with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test shout_data -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::magic::spell_type;
use sky_records::shout::{art_type, dual_inherit};
use sky_records::{
    Arto, Debr, Dual, Efsh, FormRef, Mgef, Proj, RecordBody, RecordView, Shou, Spel, Woop,
};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// A form by the plugin that made it and its id there.
type Key = (String, u32);

/// The records of the masters, last override winning: signature and
/// payload (decompressed), with the masters of the plugin it is in.
struct Records {
    forms: HashMap<Key, Form>,
}

/// A record's signature, payload and the masters of its plugin.
type Form = ([u8; 4], Vec<u8>, Vec<String>);

fn key_of(f: u32, masters: &[String], plugin: &str) -> Key {
    let i = (f >> 24) as usize;
    let owner = masters.get(i).map_or(plugin, String::as_str);
    (owner.to_lowercase(), f & 0x00ff_ffff)
}

impl Records {
    fn read(dir: &std::path::Path) -> Records {
        let mut forms = HashMap::new();
        for name in MASTERS {
            let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut masters = plugin.header().masters.clone();
            masters.push(name.to_owned());
            for rec in plugin.records() {
                let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
                let sig = rec.signature().0;
                let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
                forms.insert(
                    key_of(rec.form_id(), &masters, name),
                    (sig, body.data().to_vec(), masters.clone()),
                );
            }
        }
        Records { forms }
    }

    /// The signature `f` (as written in a record of a plugin with
    /// `masters`) resolves to.
    fn sig(&self, f: FormRef, masters: &[String]) -> Option<[u8; 4]> {
        let name = masters.last()?;
        self.forms.get(&key_of(f.raw(), masters, name)).map(|r| r.0)
    }

    fn get(&self, f: FormRef, masters: &[String]) -> Option<&Form> {
        let name = masters.last()?;
        self.forms.get(&key_of(f.raw(), masters, name))
    }
}

fn body_of(sig: [u8; 4], form_id: u32, data: &[u8]) -> RecordBody<'static> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(data);
    let bytes: &'static [u8] = Vec::leak(v);
    let rec = sky_esp::Record::parse(bytes).expect("record");
    RecordBody::new(&rec).expect("body")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_shout_and_magic_effect_resolves_what_it_names() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let all = Records::read(&dir);
    let mut bad: Vec<String> = Vec::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut keys: Vec<&Key> = all.forms.keys().collect();
    keys.sort();
    for k in keys {
        let (sig, data, masters) = &all.forms[k];
        let body = body_of(*sig, k.1, data);
        match sig {
            b"SHOU" => {
                let s = Shou::decode(&body, false).expect("SHOU");
                assert!(s.unknown.is_empty(), "{}", s.edid);
                *counts.entry("SHOU").or_default() += 1;
                if s.words.is_empty() {
                    *counts.entry("SHOU without words").or_default() += 1;
                }
                for w in &s.words {
                    *counts.entry("words").or_default() += 1;
                    assert!(w.recovery.is_finite() && w.recovery >= 0.0, "{}", s.edid);
                    match all.get(w.word, masters) {
                        // Creatures' and races' shouts (Battle Cry, the
                        // werewolf howls, dragon breaths) name no word.
                        _ if w.word.is_null() => {
                            *counts.entry("words without a word of power").or_default() += 1;
                        }
                        Some((sig, d, _)) if sig.as_slice() == b"WOOP" => {
                            Woop::decode(&body_of(*b"WOOP", 0, d), false).expect("WOOP");
                        }
                        _ => bad.push(format!("{} word {:08x}", s.edid, w.word.raw())),
                    }
                    match all.get(w.spell, masters) {
                        _ if w.spell.is_null() => {
                            *counts.entry("words without a spell").or_default() += 1;
                        }
                        Some((sig, d, _)) if sig.as_slice() == b"SPEL" => {
                            let sp_body = body_of(*b"SPEL", 0, d);
                            let sp = Spel::decode(&sp_body, false).expect("SPEL");
                            let t = sp.data.map_or(u32::MAX, |d| d.spell_type);
                            if t == spell_type::VOICE {
                                *counts.entry("word spells of the voice type").or_default() += 1;
                            } else {
                                *counts.entry("word spells of another type").or_default() += 1;
                                eprintln!("{}: {} is of type {t}", s.edid, sp.edid);
                            }
                        }
                        _ => bad.push(format!("{} spell {:08x}", s.edid, w.spell.raw())),
                    }
                }
            }
            b"DUAL" => {
                let d = Dual::decode(&body, false).expect("DUAL");
                assert!(d.unknown.is_empty(), "{}", d.edid);
                *counts.entry("DUAL").or_default() += 1;
                for (what, f, want) in [
                    ("projectile", d.projectile, &b"PROJ"),
                    ("explosion", d.explosion, &b"EXPL"),
                    ("effect shader", d.effect_shader, &b"EFSH"),
                    ("hit art", d.hit_art, &b"ARTO"),
                    ("impact data", d.impact_data, &b"IPDS"),
                ] {
                    if !f.is_null() && all.sig(f, masters) != Some(**want) {
                        bad.push(format!("{} {what} {:08x}", d.edid, f.raw()));
                    }
                }
                // The only inherit flags set are the three known.
                assert_eq!(d.inherit_scale & !7, 0, "{}", d.edid);
                if d.edid.starts_with("FrostStorm") {
                    // Frost Storm: its own projectile, scaled.
                    assert!(!d.projectile.is_null());
                    assert_eq!(d.inherit_scale, dual_inherit::PROJECTILE);
                }
            }
            b"MGEF" => {
                let m = Mgef::decode(&body, false).expect("MGEF");
                *counts.entry("MGEF").or_default() += 1;
                let d = m.data.expect("DATA");
                let mut want = |what: &'static str, f: FormRef, sigs: &[&[u8; 4]]| {
                    if f.is_null() {
                        return;
                    }
                    *counts.entry(what).or_default() += 1;
                    match all.sig(f, masters) {
                        Some(s) if sigs.contains(&&s) => {}
                        other => bad.push(format!(
                            "{} {what} {:08x}: {:?}",
                            m.edid,
                            f.raw(),
                            other.map(|s| String::from_utf8_lossy(&s).into_owned())
                        )),
                    }
                };
                want("casting art", d.casting_art, &[b"ARTO"]);
                want("hit art", d.hit_art, &[b"ARTO"]);
                want("enchant art", d.enchant_art, &[b"ARTO"]);
                // A dual casting art is a `DUAL` (dual cast data).
                want("dual casting art", d.dual_casting_art, &[b"DUAL"]);
                want("hit shader", d.hit_shader, &[b"EFSH"]);
                want("enchant shader", d.enchant_shader, &[b"EFSH"]);
                want("projectile", d.projectile, &[b"PROJ"]);
                want("casting light", d.casting_light, &[b"LIGH"]);
                want("explosion", d.explosion, &[b"EXPL"]);
                want("impact data", d.impact_data, &[b"IPDS"]);
                for &(t, s) in &m.sounds {
                    assert!(t <= 5, "{} sound type {t}", m.edid);
                    want("sounds", s, &[b"SNDR"]);
                }
                // The art and shaders it names decode, with a model each.
                for f in [d.casting_art, d.hit_art, d.enchant_art] {
                    if let Some((b"ARTO", ad, _)) = all.get(f, masters).map(|r| (&r.0, &r.1, ())) {
                        let a_body = body_of(*b"ARTO", 0, ad);
                        let a = Arto::decode(&a_body, false).expect("ARTO");
                        assert!(a.model.is_some(), "{}", a.edid);
                        assert!(
                            a.art_type
                                .is_some_and(|t| t <= art_type::ENCHANTMENT_EFFECT),
                            "{}",
                            a.edid
                        );
                    }
                }
                for f in [d.hit_shader, d.enchant_shader] {
                    if let Some((b"EFSH", ed, _)) = all.get(f, masters).map(|r| (&r.0, &r.1, ())) {
                        let e_body = body_of(*b"EFSH", 0, ed);
                        let e = Efsh::decode(&e_body, false).expect("EFSH");
                        assert!(e.data.is_some(), "{}", e.edid);
                    }
                }
                if let Some((b"PROJ", pd, _)) =
                    all.get(d.projectile, masters).map(|r| (&r.0, &r.1, ()))
                {
                    let p_body = body_of(*b"PROJ", 0, pd);
                    let p = Proj::decode(&p_body, false).expect("PROJ");
                    let pdata = p.data.expect("PROJ DATA");
                    *counts
                        .entry(match pdata.kind {
                            1 => "projectiles: missile",
                            2 => "projectiles: lobber",
                            4 => "projectiles: beam",
                            8 => "projectiles: flame",
                            0x10 => "projectiles: cone",
                            0x20 => "projectiles: barrier",
                            0x40 => "projectiles: arrow",
                            _ => "projectiles: other",
                        })
                        .or_default() += 1;
                    if p.model.is_none() {
                        *counts.entry("projectiles without a model").or_default() += 1;
                    }
                    if pdata.kind == 0x10 {
                        eprintln!(
                            "{}: cone spread {}, range {}",
                            p.edid, pdata.cone_spread, pdata.range
                        );
                    }
                    if !pdata.light.is_null() && all.sig(pdata.light, masters) != Some(*b"LIGH") {
                        bad.push(format!("{} light", p.edid));
                    }
                }
            }
            b"ARTO" => {
                let a = Arto::decode(&body, false).expect("ARTO");
                assert!(a.unknown.is_empty(), "{}: {:?}", a.edid, a.unknown);
                *counts.entry("ARTO").or_default() += 1;
            }
            b"EFSH" => {
                let e = Efsh::decode(&body, false).expect("EFSH");
                assert!(e.unknown.is_empty(), "{}: {:?}", e.edid, e.unknown);
                assert_eq!(e.subrecords_raw(), data.as_slice());
                *counts.entry("EFSH").or_default() += 1;
            }
            _ => {}
        }
    }
    for (k, n) in &counts {
        eprintln!("{k}: {n}");
    }
    for b in &bad {
        eprintln!("unresolved: {b}");
    }
    assert!(counts["SHOU"] >= 100, "{counts:?}");
    assert!(counts["MGEF"] >= 1500, "{counts:?}");
    assert!(bad.is_empty(), "{} unresolved", bad.len());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn unrelenting_force_has_three_words_with_their_recovery() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let plugin = Plugin::open(dir.join("Skyrim.esm")).expect("Skyrim.esm");
    let rec = plugin
        .records()
        .map(Result::unwrap)
        .find(|r| r.signature().0 == *b"SHOU" && r.form_id() == 0x13e07)
        .expect("UnrelentingForceShout");
    let body = RecordBody::new(&rec).unwrap();
    let s = Shou::decode(&body, false).unwrap();
    assert_eq!(s.edid, "UnrelentingForceShout");
    let w: Vec<(u32, u32, f32)> = s
        .words
        .iter()
        .map(|w| (w.word.raw(), w.spell.raw(), w.recovery))
        .collect();
    // Fus, Ro, Dah; 15, 20 and 45 seconds (UESP "Skyrim:Unrelenting Force").
    assert_eq!(
        w,
        vec![
            (0x13e22, 0x13e09, 15.0),
            (0x13e23, 0x13f39, 20.0),
            (0x13e24, 0x13f3a, 45.0)
        ]
    );
}

/// Every effect shader's addon models name a `DEBR` that decodes with
/// models; every enchant art is an `ARTO` of the enchantment type.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn effect_shader_addons_are_debris_with_models_and_enchant_art_is_typed() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let all = Records::read(&dir);
    let (mut shaders, mut with_addon, mut models) = (0, 0, 0);
    let (mut enchant_arts, mut enchant_shaders) = (0, 0);
    let mut bad: Vec<String> = Vec::new();
    for ((_, id), (sig, data, masters)) in &all.forms {
        let body = body_of(*sig, *id, data);
        match sig {
            b"EFSH" => {
                let e = Efsh::decode(&body, false).expect("EFSH");
                let d = e.data.expect("DATA");
                shaders += 1;
                if d.addon_models.is_null() {
                    continue;
                }
                with_addon += 1;
                match all.get(d.addon_models, masters) {
                    Some(([b'D', b'E', b'B', b'R'], dd, _)) => {
                        let dbody = body_of(*b"DEBR", 0, dd);
                        let debr = Debr::decode(&dbody, false).expect("DEBR");
                        assert!(!debr.models.is_empty(), "{}", debr.edid);
                        for m in &debr.models {
                            assert!(m.model.to_lowercase().ends_with(".nif"), "{}", m.model);
                            assert!(m.percentage <= 100, "{}", debr.edid);
                        }
                        models += debr.models.len();
                        eprintln!(
                            "{}: fade {}/{} scale {}->{} in {} out {}: {:?}",
                            e.edid,
                            d.addon_fade_in,
                            d.addon_fade_out,
                            d.addon_scale_start,
                            d.addon_scale_end,
                            d.addon_scale_in,
                            d.addon_scale_out,
                            debr.models
                                .iter()
                                .map(|m| (m.percentage, &*m.model))
                                .take(3)
                                .collect::<Vec<_>>()
                        );
                        for f in [d.addon_fade_in, d.addon_fade_out, d.addon_scale_start] {
                            assert!(f.is_finite(), "{}", e.edid);
                        }
                    }
                    other => bad.push(
                        format!("{} addon {other:?}", e.edid)
                            .chars()
                            .take(80)
                            .collect(),
                    ),
                }
            }
            b"MGEF" => {
                let m = Mgef::decode(&body, false).expect("MGEF");
                let d = m.data.expect("DATA");
                if !d.enchant_art.is_null() {
                    enchant_arts += 1;
                    let (s, ad, _) = all.get(d.enchant_art, masters).expect("enchant art");
                    assert_eq!(s, b"ARTO", "{}", m.edid);
                    let abody = body_of(*b"ARTO", 0, ad);
                    let a = Arto::decode(&abody, false).expect("ARTO");
                    if a.art_type != Some(art_type::ENCHANTMENT_EFFECT) {
                        bad.push(format!("{} art type {:?}", m.edid, a.art_type));
                    }
                }
                if !d.enchant_shader.is_null() {
                    enchant_shaders += 1;
                }
            }
            _ => {}
        }
    }
    eprintln!(
        "{shaders} shaders, {with_addon} with an addon, {models} addon models; \
         {enchant_arts} enchant arts, {enchant_shaders} enchant shaders"
    );
    for b in &bad {
        eprintln!("odd: {b}");
    }
    assert!(with_addon >= 3, "{with_addon}");
    assert!(enchant_arts >= 15, "{enchant_arts}");
    assert!(enchant_shaders > 20, "{enchant_shaders}");
}
