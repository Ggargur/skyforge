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
    put(84, 0.9f32.to_le_bytes());
    put(92, 2u32.to_le_bytes());
    put(124, 1.0f32.to_le_bytes());
    put(132, 0.75f32.to_le_bytes());
    put(196, [1, 2, 3, 0]);
    put(220, 1.0f32.to_le_bytes());
    put(244, 0x1234u32.to_le_bytes());
    put(260, 0.25f32.to_le_bytes());
    put(280, 4u32.to_le_bytes());
    put(316, [7, 8, 9, 0]);
    put(344, 1.5f32.to_le_bytes());
    put(384, 0x8003u32.to_le_bytes());
    put(392, 3.0f32.to_le_bytes());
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
    assert_eq!(data.fill_alpha.full_ratio, 0.9);
    assert_eq!(data.fill_alpha.fade_out, 1.5);
    assert_eq!(data.dest_blend, 2);
    assert_eq!(data.particle.birth.full_ratio, 1.0);
    assert_eq!(data.particle.lifetime, 0.75);
    assert_eq!(data.particle.color_keys[2], [1, 2, 3]);
    assert_eq!(data.particle.color_times[2], 1.0);
    assert_eq!(data.addon_models, FormRef(0x1234));
    assert_eq!(data.holes_values[1], 0.25);
    assert_eq!(data.particle.texture_count, [0, 4]);
    assert_eq!(data.fill_colors[2], [7, 8, 9]);
    assert_eq!(data.color_scale, 1.5);
    assert_eq!(data.flags, 0x8003);
    assert_eq!(data.fill_scale, [0.0, 3.0]);
    // A DATA cut short keeps what it has.
    let mut cut = d.clone();
    cut.truncate(96);
    let b = body(&rec(b"EFSH", 2, &[sub(b"DATA", &cut)]));
    let e = Efsh::decode(b, false).unwrap().data.unwrap();
    assert_eq!((e.dest_blend, e.flags), (2, 0));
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

#[test]
fn an_explosion_reads_its_model_light_and_radius() {
    let mut d = vec![0u8; 52];
    d[0..4].copy_from_slice(&0x1234u32.to_le_bytes());
    d[12..16].copy_from_slice(&0x77u32.to_le_bytes());
    d[32..36].copy_from_slice(&256.0f32.to_le_bytes());
    d[44..48].copy_from_slice(&2u32.to_le_bytes());
    d[4..8].copy_from_slice(&0x88u32.to_le_bytes());
    d[24..28].copy_from_slice(&60.0f32.to_le_bytes());
    d[28..32].copy_from_slice(&80.0f32.to_le_bytes());
    d[36..40].copy_from_slice(&1024.0f32.to_le_bytes());
    let b = body(&rec(
        b"EXPL",
        0x1c,
        &[
            sub(b"EDID", b"FireballExplosion\0"),
            sub(b"MODL", b"Magic\\FireballExplosion.nif\0"),
            sub(b"EITM", &0x99u32.to_le_bytes()),
            sub(b"MNAM", &0xaau32.to_le_bytes()),
            sub(b"DATA", &d),
        ],
    ));
    let e = Expl::decode(b, false).unwrap();
    assert_eq!(e.model.as_deref(), Some("Magic\\FireballExplosion.nif"));
    assert_eq!(e.light, FormRef(0x1234));
    assert_eq!(e.impact_data, FormRef(0x77));
    assert_eq!(e.radius, 256.0);
    assert_eq!(e.flags, 2);
    assert_eq!(e.sounds[0], FormRef(0x88));
    assert_eq!((e.force, e.damage, e.is_radius), (60.0, 80.0, 1024.0));
    assert_eq!(
        (e.enchantment, e.image_space),
        (FormRef(0x99), FormRef(0xaa))
    );
}

/// Records of form version 30 have no spawned projectile: 48 bytes, as
/// `TrapPoisonGasExplosion01`.
#[test]
fn an_explosion_of_48_bytes_has_no_spawned_projectile() {
    let mut d = vec![0u8; 20];
    for x in [0.0f32, 0.0, 50.0, 60.0, 25.0] {
        d.extend(x.to_le_bytes());
    }
    d.extend(0x141u32.to_le_bytes());
    d.extend(2u32.to_le_bytes());
    let b = body(&rec(b"EXPL", 0x1c, &[sub(b"DATA", &d)]));
    let e = Expl::decode(b, false).unwrap();
    assert_eq!((e.force, e.damage, e.radius), (0.0, 0.0, 50.0));
    assert_eq!((e.is_radius, e.vertical_offset), (60.0, 25.0));
    assert_eq!((e.flags, e.spawn), (0x141, FormRef(0)));
}

#[test]
fn dual_cast_data_reads_what_it_replaces_and_what_inherits_the_scale() {
    // Frost Storm's (`FrostStormDualCastData`): only its projectile.
    let mut d = vec![0u8; 24];
    d[0..4].copy_from_slice(&0x2_01f2u32.to_le_bytes());
    d[20..24].copy_from_slice(&dual_inherit::PROJECTILE.to_le_bytes());
    let b = body(&rec(
        b"DUAL",
        0x1c,
        &[sub(b"EDID", b"FrostStormDualCastData\0"), sub(b"DATA", &d)],
    ));
    let r = Dual::decode(b, false).unwrap();
    assert_eq!(r.projectile, FormRef(0x2_01f2));
    assert_eq!(r.explosion, FormRef(0));
    assert_eq!(r.inherit_scale, 2);
    // A `DATA` of another size is refused.
    let bad = body(&rec(b"DUAL", 0x1c, &[sub(b"DATA", &d[..20])]));
    assert!(Dual::decode(bad, false).is_err());
}

#[test]
fn an_addon_node_reads_its_model_and_index() {
    let b = body(&rec(
        b"ADDN",
        0x1c,
        &[
            sub(b"EDID", b"FireballImpactAddon\0"),
            sub(b"MODL", b"Effects\\FireImpact.nif\0"),
            sub(b"DATA", &9u32.to_le_bytes()),
        ],
    ));
    let a = Addn::decode(b, false).unwrap();
    assert_eq!(a.model.as_deref(), Some("Effects\\FireImpact.nif"));
    assert_eq!(a.node_index, Some(9));
}

#[test]
fn a_debris_lists_its_models_with_their_share_and_flags() {
    // As Skyrim.esm stores one: percentage, path, NUL, flags.
    let mut a = vec![100u8];
    a.extend(b"Effects\\ShaderAddons\\Flame.nif\0");
    a.push(0);
    let mut b2 = vec![25u8];
    b2.extend(b"Effects\\B.nif\0");
    b2.push(1);
    let b = body(&rec(
        b"DEBR",
        0x77,
        &[
            sub(b"EDID", b"FireAddonDebris\0"),
            sub(b"DATA", &a),
            sub(b"MODT", &[1, 2, 3]),
            sub(b"DATA", &b2),
        ],
    ));
    let d = Debr::decode(b, false).unwrap();
    assert_eq!(d.edid, "FireAddonDebris");
    assert_eq!(d.models.len(), 2);
    assert_eq!(d.models[0].percentage, 100);
    assert_eq!(d.models[0].model, "Effects\\ShaderAddons\\Flame.nif");
    assert_eq!((d.models[1].percentage, d.models[1].flags), (25, 1));
}

#[test]
fn a_debris_refuses_empty_data_and_caps_hostile_model_lists() {
    let b = body(&rec(b"DEBR", 1, &[sub(b"DATA", &[7])]));
    assert!(Debr::decode(b, false).is_err());
    // A path without its NUL and flags still reads; an empty one is skipped.
    let mut no_nul = vec![5u8];
    no_nul.extend(b"a.nif");
    let b = body(&rec(
        b"DEBR",
        1,
        &[sub(b"DATA", &no_nul), sub(b"DATA", &[9, 0, 0])],
    ));
    let d = Debr::decode(b, false).unwrap();
    assert_eq!(d.models.len(), 1);
    assert_eq!(d.models[0].model, "a.nif");
    // Thousands of models keep the first few.
    let many: Vec<Vec<u8>> = (0..500).map(|_| sub(b"DATA", b"\x01x.nif\0\0")).collect();
    let b = body(&rec(b"DEBR", 1, &many));
    assert_eq!(
        Debr::decode(b, false).unwrap().models.len(),
        MAX_DEBRIS_MODELS
    );
}
