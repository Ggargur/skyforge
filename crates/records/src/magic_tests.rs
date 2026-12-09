//! `MGEF`, `SPEL`, `ENCH`, `SCRL` and `CSTY` over synthetic records.

use sky_esp::Record;

use crate::field::{FormRef, RecordBody};
use crate::items::{RecordView, Weap};
use crate::magic::*;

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

/// An `MGEF` `DATA` with the fields the tests look at, at the offsets
/// xEdit gives them.
fn mgef_data() -> Vec<u8> {
    let mut d = vec![0u8; 152];
    let mut put = |at: usize, b: [u8; 4]| d[at..at + 4].copy_from_slice(&b);
    put(0, (MGEF_HOSTILE | MGEF_DETRIMENTAL).to_le_bytes());
    put(4, 1.25f32.to_le_bytes());
    put(8, 0x1234u32.to_le_bytes());
    put(12, 20i32.to_le_bytes());
    put(16, 41i32.to_le_bytes());
    put(28, 0.5f32.to_le_bytes());
    put(60, 0.5f32.to_le_bytes());
    put(64, archetype::DUAL_VALUE_MODIFIER.to_le_bytes());
    put(68, 24i32.to_le_bytes());
    put(72, 0xAAu32.to_le_bytes());
    put(76, 0xBBu32.to_le_bytes());
    put(80, casting::CONCENTRATION.to_le_bytes());
    put(84, delivery::AIMED.to_le_bytes());
    put(88, 25i32.to_le_bytes());
    put(128, 0xCCu32.to_le_bytes());
    put(144, 3.0f32.to_le_bytes());
    put(148, 4.0f32.to_le_bytes());
    d
}

fn ctda(function: u16, value: f32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d
}

fn efit(magnitude: f32, area: u32, duration: u32) -> Vec<u8> {
    let mut d = magnitude.to_le_bytes().to_vec();
    d.extend(area.to_le_bytes());
    d.extend(duration.to_le_bytes());
    d
}

fn spit(cost: u32, flags: u32, kind: u32, cast: u32, deliver: u32) -> Vec<u8> {
    let mut d = Vec::new();
    for x in [cost, flags, kind] {
        d.extend(x.to_le_bytes());
    }
    d.extend(0.5f32.to_le_bytes());
    d.extend(cast.to_le_bytes());
    d.extend(deliver.to_le_bytes());
    d.extend(0.0f32.to_le_bytes());
    d.extend(2000.0f32.to_le_bytes());
    d.extend(0x77u32.to_le_bytes());
    d
}

#[test]
fn a_magic_effect_reads_its_data() {
    let bytes = rec(
        b"MGEF",
        0x100,
        &[
            sub(b"EDID", b"ShockDamageConcAimed\0"),
            sub(b"VMAD", &[5, 0, 2, 0, 0, 0]),
            sub(b"FULL", b"Sparks\0"),
            sub(b"DATA", &mgef_data()),
            sub(b"DNAM", b"Lightning that does <mag> points.\0"),
            sub(b"CTDA", &ctda(14, 1.0)),
        ],
    );
    let b = body(&bytes);
    let m = Mgef::decode(b, false).unwrap();
    assert_eq!(m.edid, "ShockDamageConcAimed");
    let d = m.data.unwrap();
    assert_eq!(d.flags, MGEF_HOSTILE | MGEF_DETRIMENTAL);
    assert_eq!(d.base_cost, 1.25);
    assert_eq!(d.associated, FormRef(0x1234));
    assert_eq!((d.skill, d.resist), (20, 41));
    assert_eq!(d.taper_weight, 0.5);
    assert_eq!(d.second_weight, 0.5);
    assert_eq!(d.archetype, archetype::DUAL_VALUE_MODIFIER);
    assert_eq!((d.actor_value, d.second_actor_value), (24, 25));
    assert_eq!((d.projectile, d.explosion), (FormRef(0xAA), FormRef(0xBB)));
    assert_eq!(
        (d.casting, d.delivery),
        (casting::CONCENTRATION, delivery::AIMED)
    );
    assert_eq!(d.equip_ability, FormRef(0xCC));
    assert_eq!((d.ai_score, d.ai_delay), (3.0, 4.0));
    assert_eq!(m.conditions.len(), 1);
    assert_eq!(m.conditions[0].function, 14);
    // The script data is not this view's; it stays in the raw list.
    assert_eq!(m.unknown.len(), 1);
    assert_eq!(m.subrecords_raw(), b.data());
}

#[test]
fn a_magic_effect_of_another_size_is_refused() {
    let short = rec(b"MGEF", 1, &[sub(b"DATA", &[0u8; 100])]);
    assert!(Mgef::decode(body(&short), false).is_err());
}

#[test]
fn a_spell_reads_its_data_and_its_effects_with_their_conditions() {
    let bytes = rec(
        b"SPEL",
        0x12FCD,
        &[
            sub(b"EDID", b"Flames\0"),
            sub(b"FULL", b"Flames\0"),
            sub(b"ETYP", &0x13F44u32.to_le_bytes()),
            sub(
                b"SPIT",
                &spit(
                    14,
                    0,
                    spell_type::SPELL,
                    casting::CONCENTRATION,
                    delivery::AIMED,
                ),
            ),
            sub(b"EFID", &0x100u32.to_le_bytes()),
            sub(b"EFIT", &efit(8.0, 0, 1)),
            sub(b"EFID", &0x101u32.to_le_bytes()),
            sub(b"EFIT", &efit(1.0, 15, 30)),
            sub(b"CTDA", &ctda(448, 1.0)),
            sub(b"CIS1", b"x\0"),
            sub(b"CTDA", &ctda(14, 20.0)),
        ],
    );
    let b = body(&bytes);
    let s = Spel::decode(b, false).unwrap();
    let d = s.data.unwrap();
    assert_eq!((d.cost, d.flags, d.spell_type), (14, 0, spell_type::SPELL));
    assert_eq!(
        (d.casting, d.delivery),
        (casting::CONCENTRATION, delivery::AIMED)
    );
    assert_eq!((d.charge_time, d.range), (0.5, 2000.0));
    assert_eq!(d.half_cost_perk, FormRef(0x77));
    assert_eq!(s.equip_type, Some(FormRef(0x13F44)));
    assert_eq!(s.effects.len(), 2);
    assert_eq!(s.effects[0].effect, FormRef(0x100));
    assert_eq!(
        (
            s.effects[0].magnitude,
            s.effects[0].area,
            s.effects[0].duration
        ),
        (8.0, 0, 1)
    );
    assert!(s.effects[0].conditions.is_empty());
    assert_eq!((s.effects[1].area, s.effects[1].duration), (15, 30));
    let c = &s.effects[1].conditions;
    assert_eq!(c.len(), 2);
    assert_eq!((c[0].function, c[1].function), (448, 14));
    assert_eq!(c[0].cis1_str().as_deref(), Some("x"));
    assert!(s.unknown.is_empty());
    assert_eq!(s.subrecords_raw(), b.data());
    // The same list, read from the raw subrecords of any record.
    assert_eq!(effect_items(&s.subrecords).unwrap(), s.effects);
}

#[test]
fn an_effect_entry_out_of_order_is_an_error_and_a_stray_condition_is_not_an_effects() {
    let bad = rec(b"SPEL", 1, &[sub(b"EFIT", &efit(1.0, 0, 0))]);
    assert!(Spel::decode(body(&bad), false).is_err());
    let short = rec(
        b"SPEL",
        1,
        &[sub(b"EFID", &1u32.to_le_bytes()), sub(b"EFIT", &[0u8; 8])],
    );
    assert!(Spel::decode(body(&short), false).is_err());
    let stray = rec(
        b"SPEL",
        1,
        &[
            sub(b"CTDA", &ctda(1, 0.0)),
            sub(b"EFID", &1u32.to_le_bytes()),
        ],
    );
    let s = Spel::decode(body(&stray), false).unwrap();
    assert_eq!(s.unknown.len(), 1);
    assert!(s.effects[0].conditions.is_empty());
    let wrong = rec(b"SPEL", 1, &[sub(b"SPIT", &[0u8; 35])]);
    assert!(Spel::decode(body(&wrong), false).is_err());
}

#[test]
fn an_enchantment_reads_both_sizes_of_its_data() {
    let mut enit = Vec::new();
    enit.extend(25i32.to_le_bytes());
    enit.extend(ENCH_MANUAL_COST.to_le_bytes());
    enit.extend(casting::FIRE_AND_FORGET.to_le_bytes());
    enit.extend(500i32.to_le_bytes());
    enit.extend(delivery::CONTACT.to_le_bytes());
    enit.extend(ENCH_TYPE_ENCHANTMENT.to_le_bytes());
    enit.extend(0.0f32.to_le_bytes());
    enit.extend(0x55u32.to_le_bytes());
    let old = rec(
        b"ENCH",
        2,
        &[
            sub(b"EDID", b"EnchWeaponFireDamage01\0"),
            sub(b"ENIT", &enit),
            sub(b"EFID", &0x100u32.to_le_bytes()),
            sub(b"EFIT", &efit(5.0, 0, 0)),
        ],
    );
    let e = Ench::decode(body(&old), false).unwrap();
    let d = e.data.unwrap();
    assert_eq!((d.cost, d.amount), (25, 500));
    assert_eq!(
        (d.casting, d.delivery),
        (casting::FIRE_AND_FORGET, delivery::CONTACT)
    );
    assert_eq!(d.enchant_type, ENCH_TYPE_ENCHANTMENT);
    assert_eq!(d.base_enchantment, FormRef(0x55));
    assert_eq!(d.worn_restrictions, None);
    assert_eq!(e.effects.len(), 1);
    enit.extend(0x66u32.to_le_bytes());
    let new = rec(b"ENCH", 2, &[sub(b"ENIT", &enit)]);
    let e = Ench::decode(body(&new), false).unwrap();
    assert_eq!(e.data.unwrap().worn_restrictions, Some(FormRef(0x66)));
    enit.push(0);
    let bad = rec(b"ENCH", 2, &[sub(b"ENIT", &enit)]);
    assert!(Ench::decode(body(&bad), false).is_err());
}

#[test]
fn a_scroll_is_an_item_that_holds_a_spell() {
    let mut data = 50u32.to_le_bytes().to_vec();
    data.extend(0.5f32.to_le_bytes());
    let bytes = rec(
        b"SCRL",
        3,
        &[
            sub(b"EDID", b"FireballScroll\0"),
            sub(b"MODL", b"Clutter\\Scroll.nif\0"),
            sub(b"DATA", &data),
            sub(
                b"SPIT",
                &spit(
                    0,
                    SPELL_MANUAL_COST,
                    spell_type::SPELL,
                    casting::SCROLL,
                    delivery::AIMED,
                ),
            ),
            sub(b"EFID", &0x100u32.to_le_bytes()),
            sub(b"EFIT", &efit(40.0, 15, 0)),
        ],
    );
    let b = body(&bytes);
    let s = Scrl::decode(b, false).unwrap();
    assert_eq!(s.item.unwrap().value, 50);
    assert_eq!(s.data.unwrap().casting, casting::SCROLL);
    assert_eq!(s.effects[0].area, 15);
    assert_eq!(s.model.as_deref(), Some("Clutter\\Scroll.nif"));
    assert_eq!(s.subrecords_raw(), b.data());
}

#[test]
fn a_weapon_names_its_enchantment_and_charge() {
    let bytes = rec(
        b"WEAP",
        4,
        &[
            sub(b"EDID", b"StaffFirebolt\0"),
            sub(b"EITM", &0x29B7Du32.to_le_bytes()),
            sub(b"EAMT", &500u16.to_le_bytes()),
        ],
    );
    let w = Weap::decode(body(&bytes), false).unwrap();
    assert_eq!(w.enchantment, Some(FormRef(0x29B7D)));
    assert_eq!(w.enchantment_amount, Some(500));
    assert!(w.unknown.is_empty());
}

#[test]
fn a_combat_style_reads_what_it_has_and_defaults_the_rest() {
    let mut csgd = Vec::new();
    for x in [0.7f32, 0.3, 1.0, 0.25, 2.0] {
        csgd.extend(x.to_le_bytes());
    }
    let short = rec(
        b"CSTY",
        5,
        &[sub(b"EDID", b"csMage\0"), sub(b"CSGD", &csgd)],
    );
    let g = Csty::decode(body(&short), false).unwrap().general.unwrap();
    assert_eq!((g.offensive_mult, g.melee, g.magic), (0.7, 0.25, 2.0));
    assert_eq!(g.ranged, CombatStyleGeneral::default().ranged);
    for x in [0.5f32, 0.0, 1.0, 3.0, 0.1] {
        csgd.extend(x.to_le_bytes());
    }
    let full = rec(b"CSTY", 5, &[sub(b"CSGD", &csgd)]);
    let g = Csty::decode(body(&full), false).unwrap().general.unwrap();
    assert_eq!((g.ranged, g.staff, g.avoid_threat_chance), (0.5, 3.0, 0.1));
}

fn floats(xs: &[f32]) -> Vec<u8> {
    xs.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn a_combat_style_reads_its_melee_ranges_flight_and_flags() {
    // csHumanMeleeLvl1's numbers, and an old record whose close range
    // ends after the fallback.
    let bytes = rec(
        b"CSTY",
        5,
        &[
            sub(b"EDID", b"csHumanMeleeLvl1\0"),
            sub(
                b"CSGD",
                &floats(&[0.32, 0.11, 0.41, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.2]),
            ),
            sub(
                b"CSME",
                &floats(&[0.38, 0.0, 0.76, 0.76, 0.76, 0.76, 0.76, 0.1]),
            ),
            sub(b"CSCR", &floats(&[0.73, 0.42])),
            sub(b"CSLR", &floats(&[0.3])),
            sub(b"CSFL", &floats(&[0.33, 1.0, 0.5])),
            sub(b"DATA", &5u32.to_le_bytes()),
        ],
    );
    let v = Csty::decode(body(&bytes), false).unwrap();
    assert!(v.unknown.is_empty());
    let s = v.style();
    assert_eq!(s.general.offensive_mult, 0.32);
    let m = s.melee;
    assert_eq!(
        (
            m.attack_staggered,
            m.power_attack_staggered,
            m.power_attack_blocking
        ),
        (0.38, 0.0, 0.76)
    );
    assert_eq!(
        (m.bash, m.bash_recoil, m.bash_attack, m.bash_power_attack),
        (0.76, 0.76, 0.76, 0.76)
    );
    assert_eq!(m.special_attack, 0.1);
    let c = s.close;
    assert_eq!((c.circle, c.fallback), (0.73, 0.42));
    let d = CombatStyleClose::default();
    assert_eq!(
        (c.flank_distance, c.stalk_time),
        (d.flank_distance, d.stalk_time)
    );
    assert_eq!(s.long.strafe, 0.3);
    assert_eq!(
        (s.flight.hover_chance, s.flight.dive_bomb_chance),
        (0.33, 1.0)
    );
    assert_eq!(s.flight.ground_attack_chance, 0.5);
    assert!(s.dueling() && !s.flanking() && s.allows_dual_wielding());
    assert_eq!(v.subrecords_raw(), body(&bytes).data());
}

#[test]
fn a_combat_style_without_its_parts_reads_the_defaults() {
    let bytes = rec(b"CSTY", 5, &[sub(b"EDID", b"csEmpty\0")]);
    let s = Csty::decode(body(&bytes), false).unwrap().style();
    assert_eq!(s, CombatStyle::default());
    assert!(!s.allows_dual_wielding());
}
