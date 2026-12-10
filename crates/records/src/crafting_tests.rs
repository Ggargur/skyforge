//! Synthetic `COBJ`, `SLGM` and enchanted `ARMO` records.

use sky_esp::Record;

use super::*;
use crate::crafting::Cobj;
use crate::items::{Armo, Slgm};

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

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn cnto(form: u32, count: i32) -> Vec<u8> {
    let mut v = form.to_le_bytes().to_vec();
    v.extend(count.to_le_bytes());
    v
}

/// `HasPerk SteelSmithing == 1` run on the subject.
fn has_perk(perk: u32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    d[8..10].copy_from_slice(&448u16.to_le_bytes());
    d[12..16].copy_from_slice(&perk.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    d
}

/// Shaped after `RecipeWeaponSteelSword` (UESP): two steel ingots and an
/// iron ingot, a leather strip, at the forge, with Steel Smithing.
#[test]
fn a_recipe_has_its_components_conditions_item_and_bench() {
    let b = rec(
        b"COBJ",
        0x0E5F0,
        &[
            sub(b"EDID", &zs("RecipeWeaponSteelSword")),
            sub(b"COCT", &3u32.to_le_bytes()),
            sub(b"CNTO", &cnto(0x5ACE5, 2)),
            sub(b"CNTO", &cnto(0x5ACE4, 1)),
            sub(b"CNTO", &cnto(0x800E4, 1)),
            sub(b"CTDA", &has_perk(0xCB40D)),
            sub(b"CNAM", &0x13989u32.to_le_bytes()),
            sub(b"BNAM", &0x88105u32.to_le_bytes()),
            sub(b"NAM1", &1u16.to_le_bytes()),
        ],
    );
    let r = body(&b);
    let c = Cobj::decode(r, false).unwrap();
    assert_eq!(c.edid, "RecipeWeaponSteelSword");
    assert_eq!(
        c.components,
        vec![
            (FormRef(0x5ACE5), 2),
            (FormRef(0x5ACE4), 1),
            (FormRef(0x800E4), 1)
        ]
    );
    assert_eq!(c.conditions.len(), 1);
    assert_eq!(c.conditions[0].function, 448);
    assert_eq!(c.created, Some(FormRef(0x13989)));
    assert_eq!(c.workbench, Some(FormRef(0x88105)));
    assert_eq!(c.made(), 1);
    assert!(c.unknown.is_empty());
    assert_eq!(c.subrecords_raw(), r.data());
    // Through the generic decoder.
    assert!(matches!(decode(r, false), Ok(Some(Typed::Cobj(_)))));
}

#[test]
fn a_recipe_without_a_count_makes_one_and_a_bad_component_fails() {
    let b = rec(
        b"COBJ",
        1,
        &[
            sub(b"CNTO", &cnto(0x5ACE4, 1)),
            sub(b"CNAM", &0x13989u32.to_le_bytes()),
        ],
    );
    let c = Cobj::decode(body(&b), false).unwrap();
    assert_eq!(c.made(), 1);
    assert_eq!(c.workbench, None);
    let b = rec(b"COBJ", 1, &[sub(b"CNTO", &[1, 2, 3])]);
    assert!(Cobj::decode(body(&b), false).is_err());
    // NAM1 0 still makes one.
    let b = rec(b"COBJ", 1, &[sub(b"NAM1", &0u16.to_le_bytes())]);
    assert_eq!(Cobj::decode(body(&b), false).unwrap().made(), 1);
}

#[test]
fn a_soul_gem_names_its_filled_form_and_armor_its_enchantment() {
    let b = rec(
        b"SLGM",
        0x2E4E2,
        &[
            sub(b"EDID", &zs("SoulGemPetty")),
            sub(b"SOUL", &[0]),
            sub(b"SLCP", &[1]),
            sub(b"NAM0", &0x2E4E3u32.to_le_bytes()),
        ],
    );
    let g = Slgm::decode(body(&b), false).unwrap();
    assert_eq!((g.soul, g.capacity), (Some(0), Some(1)));
    assert_eq!(g.linked, Some(FormRef(0x2E4E3)));
    assert!(g.unknown.is_empty());

    let b = rec(
        b"ARMO",
        0x1,
        &[
            sub(b"EDID", &zs("EnchArmorIronHelmetAlchemy01")),
            sub(b"EITM", &0x8B65Bu32.to_le_bytes()),
            sub(b"EAMT", &0u16.to_le_bytes()),
        ],
    );
    let a = Armo::decode(body(&b), false).unwrap();
    assert_eq!(a.enchantment, Some(FormRef(0x8B65B)));
    assert_eq!(a.enchantment_amount, Some(0));
    assert!(a.unknown.is_empty());
}
