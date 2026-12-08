//! Synthetic `PERK` records, and the perk and crime fields of `NPC_`.

use sky_esp::Record;

use super::*;
use crate::actors::Npc;
use crate::perk::{
    EFFECT_ABILITY, EFFECT_ENTRY_POINT, EFFECT_QUEST, Perk, PerkEffectKind, PerkParam, entry_point,
    function,
};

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

/// A `CTDA`: `function(param1) == value`, run on the subject.
fn ctda(function: u16, param1: u32, value: f32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d[12..16].copy_from_slice(&param1.to_le_bytes());
    sub(b"CTDA", &d)
}

/// Armsman as the masters have it: one entry point effect that
/// multiplies the attack damage by 1.2 when the weapon is a sword, with
/// the perk's own condition on the One-handed skill.
#[test]
fn an_entry_point_perk_decodes_with_its_tabs_and_value() {
    let bytes = rec(
        b"PERK",
        0x100,
        &[
            sub(b"EDID", &zs("Armsman00")),
            sub(b"FULL", &zs("Armsman")),
            sub(b"DESC", &zs("One-handed weapons do 20% more damage.")),
            // The perk's own condition: comes before its DATA.
            ctda(277, 6, 0.0),
            sub(b"DATA", &[0, 0, 5, 1, 0]),
            sub(b"NNAM", &0x101u32.to_le_bytes()),
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 2]),
            sub(
                b"DATA",
                &[entry_point::MOD_ATTACK_DAMAGE, function::MULTIPLY_VALUE, 3],
            ),
            sub(b"PRKC", &[1]),
            ctda(560, 0x1E711, 1.0),
            ctda(560, 0x1E712, 1.0),
            sub(b"PRKC", &[2]),
            ctda(46, 0, 0.0),
            sub(b"EPFT", &[1]),
            sub(b"EPFD", &1.2f32.to_le_bytes()),
            sub(b"PRKF", &[]),
        ],
    );
    let b = body(&bytes);
    let p = Perk::decode(b, false).expect("perk");
    assert_eq!(p.edid, "Armsman00");
    assert_eq!(p.conditions.len(), 1, "the perk's own condition");
    let d = p.data.expect("data");
    assert!(!d.is_trait && d.playable && !d.hidden);
    assert_eq!((d.level, d.ranks), (0, 5));
    assert_eq!(p.next, Some(FormRef(0x101)));
    assert_eq!(p.effects.len(), 1);
    let e = &p.effects[0];
    assert_eq!(
        e.kind,
        PerkEffectKind::EntryPoint {
            entry_point: entry_point::MOD_ATTACK_DAMAGE,
            function: function::MULTIPLY_VALUE,
            tabs: 3,
        }
    );
    assert_eq!((e.rank, e.priority), (0, 2));
    assert_eq!(e.tab(0).len(), 0, "no conditions on the owner");
    assert_eq!(e.tab(1).len(), 2, "the weapon's tab");
    assert_eq!(e.tab(2).len(), 1, "the target's tab");
    assert_eq!(e.param, PerkParam::Float(1.2));
    assert!(p.unknown.is_empty(), "{:?}", p.unknown);
    assert_eq!(p.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Perk(_)))));
    assert_eq!(
        entry_point::name(entry_point::MOD_ATTACK_DAMAGE),
        Some("Mod Attack Damage")
    );
    assert_eq!(
        entry_point::name(entry_point::MOD_ARMOR_RATING),
        Some("Mod Armor Rating")
    );
}

/// The other two effect types, several effects in one perk, and the
/// parameter types.
#[test]
fn quest_and_ability_effects_and_parameter_types() {
    let mut quest = 0x200u32.to_le_bytes().to_vec();
    quest.extend([10, 0, 0, 0]);
    let mut range = 1.0f32.to_le_bytes().to_vec();
    range.extend(2.0f32.to_le_bytes());
    let bytes = rec(
        b"PERK",
        0x100,
        &[
            sub(b"EDID", &zs("Mixed")),
            sub(b"DATA", &[1, 20, 1, 0, 1]),
            sub(b"PRKE", &[EFFECT_QUEST, 0, 0]),
            sub(b"DATA", &quest),
            sub(b"PRKF", &[]),
            sub(b"PRKE", &[EFFECT_ABILITY, 1, 0]),
            sub(b"DATA", &0x300u32.to_le_bytes()),
            sub(b"PRKF", &[]),
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 0]),
            sub(
                b"DATA",
                &[entry_point::MOD_SPELL_COST, function::ADD_RANGE_TO_VALUE, 2],
            ),
            sub(b"EPFT", &[2]),
            sub(b"EPFD", &range),
            sub(b"PRKF", &[]),
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 0]),
            sub(
                b"DATA",
                &[
                    entry_point::APPLY_COMBAT_HIT_SPELL,
                    function::SELECT_SPELL,
                    3,
                ],
            ),
            sub(b"EPFT", &[5]),
            sub(b"EPFD", &0x400u32.to_le_bytes()),
            sub(b"PRKF", &[]),
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 0]),
            sub(
                b"DATA",
                &[entry_point::ACTIVATE, function::ADD_ACTIVATE_CHOICE, 2],
            ),
            sub(b"EPFT", &[4]),
            sub(b"EPF2", &zs("Feed")),
            sub(b"EPF3", &[1, 0, 0, 0]),
            sub(b"EPFD", &0x401u32.to_le_bytes()),
            sub(b"PRKF", &[]),
        ],
    );
    let b = body(&bytes);
    let p = Perk::decode(b, false).expect("perk");
    let d = p.data.expect("data");
    assert!(d.is_trait && !d.playable && d.hidden);
    assert_eq!(d.level, 20);
    assert_eq!(p.effects.len(), 5);
    assert_eq!(
        p.effects[0].kind,
        PerkEffectKind::Quest {
            quest: FormRef(0x200),
            stage: 10
        }
    );
    assert_eq!(
        p.effects[1].kind,
        PerkEffectKind::Ability {
            spell: FormRef(0x300)
        }
    );
    assert_eq!(p.effects[1].rank, 1);
    assert_eq!(p.effects[2].param, PerkParam::Floats(1.0, 2.0));
    assert_eq!(p.effects[3].param, PerkParam::Form(FormRef(0x400)));
    assert_eq!(p.effects[4].param, PerkParam::Form(FormRef(0x401)));
    assert_eq!(p.effects[4].choice_flags, Some(1));
    assert!(p.effects[4].label.is_some());
    assert!(p.unknown.is_empty(), "{:?}", p.unknown);
    assert_eq!(p.subrecords_raw(), b.data());
}

#[test]
fn a_broken_perk_is_an_error() {
    // Conditions of an effect need a tab.
    let orphan = rec(
        b"PERK",
        1,
        &[
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 0]),
            sub(b"DATA", &[35, 3, 3]),
            ctda(46, 0, 0.0),
        ],
    );
    assert!(Perk::decode(body(&orphan), false).is_err());
    // An entry point's DATA is three bytes.
    let short = rec(
        b"PERK",
        1,
        &[
            sub(b"PRKE", &[EFFECT_ENTRY_POINT, 0, 0]),
            sub(b"DATA", &[35, 3]),
        ],
    );
    assert!(Perk::decode(body(&short), false).is_err());
    // The perk's DATA is five.
    let data = rec(b"PERK", 1, &[sub(b"DATA", &[0, 0, 1])]);
    assert!(Perk::decode(body(&data), false).is_err());
    // A parameter outside an effect.
    let stray = rec(b"PERK", 1, &[sub(b"EPFD", &[0; 4])]);
    assert!(Perk::decode(body(&stray), false).is_err());
    // An effect cut off before its end marker is still read.
    let open = rec(
        b"PERK",
        1,
        &[
            sub(b"PRKE", &[EFFECT_ABILITY, 0, 0]),
            sub(b"DATA", &7u32.to_le_bytes()),
        ],
    );
    assert_eq!(
        Perk::decode(body(&open), false)
            .expect("perk")
            .effects
            .len(),
        1
    );
}

#[test]
fn npc_perks_and_crime_faction() {
    let mut prkr = 0x100u32.to_le_bytes().to_vec();
    prkr.extend([2, 0, 0, 0]);
    let bytes = rec(
        b"NPC_",
        0x10,
        &[
            sub(b"EDID", &zs("Guard")),
            sub(b"PRKR", &prkr),
            sub(b"PRKR", &{
                let mut d = 0x101u32.to_le_bytes().to_vec();
                d.extend([0, 0, 0, 0]);
                d
            }),
            sub(b"CRIF", &0x200u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let n = Npc::decode(b, false).expect("npc");
    assert_eq!(n.perks, [(FormRef(0x100), 2), (FormRef(0x101), 0)]);
    assert_eq!(n.crime_faction, Some(FormRef(0x200)));
    assert!(n.unknown.is_empty());
}
