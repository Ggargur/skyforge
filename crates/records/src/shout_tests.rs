//! `SHOU`, `WOOP`, `ARTO`, `EFSH` and the `MGEF` sounds over synthetic
//! records.

use sky_esp::Record;

use crate::field::{FormRef, RecordBody};
use crate::items::RecordView;
use crate::magic::{Mgef, sound_type};
use crate::ranged::Proj;
use crate::shout::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn snam(word: u32, spell: u32, recovery: f32) -> Vec<u8> {
    let mut d = word.to_le_bytes().to_vec();
    d.extend(spell.to_le_bytes());
    d.extend(recovery.to_le_bytes());
    sub(b"SNAM", &d)
}

#[test]
fn a_shout_lists_its_words_with_their_spells_and_recovery() {
    // Unrelenting Force as Skyrim.esm stores it.
    let b = body(&rec(
        b"SHOU",
        0x13e07,
        &[
            sub(b"EDID", b"UnrelentingForceShout\0"),
            sub(b"MDOB", &0xa59acu32.to_le_bytes()),
            snam(0x13e22, 0x13e09, 15.0),
            snam(0x13e23, 0x13f39, 20.0),
            snam(0x13e24, 0x13f3a, 45.0),
        ],
    ));
    let s = Shou::decode(b, false).unwrap();
    assert_eq!(s.edid, "UnrelentingForceShout");
    assert_eq!(s.menu_object, Some(FormRef(0xa59ac)));
    assert_eq!(s.words.len(), 3);
    assert_eq!(s.words[0].word, FormRef(0x13e22));
    assert_eq!(s.words[1].spell, FormRef(0x13f39));
    assert_eq!(s.words[2].recovery, 45.0);
    assert!(s.unknown.is_empty());
}

#[test]
fn a_word_of_power_reads_its_name_and_translation() {
    let b = body(&rec(
        b"WOOP",
        0x13e22,
        &[
            sub(b"EDID", b"WordFus\0"),
            sub(b"FULL", b"Fus\0"),
            sub(b"TNAM", b"Force\0"),
        ],
    ));
    let w = Woop::decode(b, false).unwrap();
    assert_eq!(w.edid, "WordFus");
    assert!(w.full.is_some() && w.translation.is_some());
}

#[test]
fn an_art_object_reads_its_model_and_type() {
    let b = body(&rec(
        b"ARTO",
        0x1b211,
        &[
            sub(b"EDID", b"Fireball01HandEffects\0"),
            sub(b"OBND", &[0u8; 12]),
            sub(b"MODL", b"Magic\\Fireball01HandEffects.nif\0"),
            sub(b"DNAM", &art_type::MAGIC_CASTING.to_le_bytes()),
        ],
    ));
    let a = Arto::decode(b, false).unwrap();
    assert_eq!(a.model.as_deref(), Some("Magic\\Fireball01HandEffects.nif"));
    assert_eq!(a.art_type, Some(art_type::MAGIC_CASTING));
}

#[test]
fn an_effect_shader_reads_its_textures_and_colours() {
    let mut d = vec![0u8; 400];
    let mut put = |at: usize, b: [u8; 4]| d[at..at + 4].copy_from_slice(&b);
    put(4, 5u32.to_le_bytes());
    put(8, 1u32.to_le_bytes());
    put(12, 3u32.to_le_bytes());
    put(16, [10, 20, 30, 0]);
    put(20, 0.2f32.to_le_bytes());
    put(28, 1.5f32.to_le_bytes());
    put(48, 0.4f32.to_le_bytes());
    put(52, 0.8f32.to_le_bytes());
    put(56, [0x92, 0x41, 0x05, 0]);
    let b = body(&rec(
        b"EFSH",
        0x1b212,
        &[
            sub(b"EDID", b"FireFXShader\0"),
            sub(b"ICON", b"Effects\\VaporTile01.dds\0"),
            sub(b"ICO2", b"Effects\\FXFireAtlas02.dds\0"),
            sub(b"NAM7", b"\0"),
            sub(b"DATA", &d),
        ],
    ));
    let e = Efsh::decode(b, false).unwrap();
    assert_eq!(e.fill_texture.as_deref(), Some("Effects\\VaporTile01.dds"));
    assert_eq!(e.holes_texture, None);
    let data = e.data.unwrap();
    assert_eq!(data.source_blend, 5);
    assert_eq!(data.fill_color, [10, 20, 30]);
    assert_eq!(data.fill_fade_out, 1.5);
    assert_eq!(data.fill_scroll, [0.0, 0.4]);
    assert_eq!(data.edge_falloff, 0.8);
    assert_eq!(data.edge_color, [0x92, 0x41, 0x05]);
    // Too short to hold the colours.
    let short = body(&rec(b"EFSH", 1, &[sub(b"DATA", &[0u8; 20])]));
    assert!(Efsh::decode(short, false).is_err());
}

#[test]
fn a_magic_effect_lists_its_sounds() {
    let mut sndd = Vec::new();
    for (t, s) in [
        (sound_type::SHEATHE_DRAW, 0x3c8f8u32),
        (sound_type::CAST_LOOP, 0x3e5e4),
    ] {
        sndd.extend(t.to_le_bytes());
        sndd.extend(s.to_le_bytes());
    }
    let b = body(&rec(
        b"MGEF",
        0x13ca9,
        &[sub(b"EDID", b"FireDamageConcAimed\0"), sub(b"SNDD", &sndd)],
    ));
    let m = Mgef::decode(b, false).unwrap();
    assert_eq!(
        m.sounds,
        vec![
            (sound_type::SHEATHE_DRAW, FormRef(0x3c8f8)),
            (sound_type::CAST_LOOP, FormRef(0x3e5e4))
        ]
    );
    let bad = body(&rec(b"MGEF", 1, &[sub(b"SNDD", &[0u8; 6])]));
    assert!(Mgef::decode(bad, false).is_err());
}

#[test]
fn a_projectile_names_its_light_explosion_and_sound() {
    let mut d = vec![0u8; 92];
    d[2..4].copy_from_slice(&8u16.to_le_bytes());
    d[16..20].copy_from_slice(&0x1cbb3u32.to_le_bytes());
    d[20..24].copy_from_slice(&0x1cbb4u32.to_le_bytes());
    d[36..40].copy_from_slice(&0x111u32.to_le_bytes());
    d[40..44].copy_from_slice(&0x222u32.to_le_bytes());
    let b = body(&rec(b"PROJ", 0x12fcf, &[sub(b"DATA", &d)]));
    let p = Proj::decode(b, false).unwrap().data.unwrap();
    assert_eq!(p.kind, 8);
    assert_eq!(p.light, FormRef(0x1cbb3));
    assert_eq!(p.muzzle_light, FormRef(0x1cbb4));
    assert_eq!(p.explosion, FormRef(0x111));
    assert_eq!(p.sound, FormRef(0x222));
}
