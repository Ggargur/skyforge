//! Appearance rules over an in-memory record set.

use std::collections::HashMap;

use super::*;
use crate::actor_stats::{base_stats, base_stats_with};
use sky_records::actors::ActorBase;

const NORD: GlobalFormId = GlobalFormId(0x13746);
const IMPERIAL: GlobalFormId = GlobalFormId(0x13744);
const DEFAULT_RACE: GlobalFormId = GlobalFormId(0x19);
const SKIN: GlobalFormId = GlobalFormId(0xD64);
const BODY_AA: GlobalFormId = GlobalFormId(0xD65);
const HANDS_AA: GlobalFormId = GlobalFormId(0xD66);
const FEET_AA: GlobalFormId = GlobalFormId(0xD67);

/// Slot bits: slot `n` is bit `n - 30`.
const fn slot(n: u32) -> u32 {
    1 << (n - 30)
}

#[derive(Default)]
struct Db(HashMap<GlobalFormId, Form>, HashSet<String>, u16);

impl ActorRecords for Db {
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        self.0.get(&id).cloned()
    }
    /// Without a file list every path exists (like a world without a
    /// probe); with one, only the listed paths do.
    fn exists(&self, path: &str) -> bool {
        self.1.is_empty() || self.1.contains(path)
    }
    /// The level the test sets (1 when it sets none).
    fn pick_level(&self, _seed: u64) -> u16 {
        if self.2 == 0 { PICK_LEVEL } else { self.2 }
    }
}

fn id(n: u64) -> GlobalFormId {
    GlobalFormId(n)
}

fn addon(slots: u32, race: GlobalFormId, model: &str) -> Form {
    Form::Addon(AddonInfo {
        slots,
        race: Some(race),
        additional_races: Vec::new(),
        models: [Some(format!("meshes/{model}_1.nif")), None],
        first_person: [Some(format!("meshes/1st{model}_1.nif")), None],
        weight_slider: [true, false],
        priority: [0; 2],
        alternate: Default::default(),
    })
}

fn npc(race: GlobalFormId) -> NpcInfo {
    NpcInfo {
        race: Some(race),
        height: 1.0,
        weight: 50.0,
        ..NpcInfo::default()
    }
}

/// Nord and Imperial races sharing the naked skin; one NPC (0x100).
fn world() -> Db {
    let mut db = Db::default();
    for (race, height) in [(NORD, 1.03), (IMPERIAL, 1.0)] {
        db.0.insert(
            race,
            Form::Race(RaceInfo {
                skin: Some(SKIN),
                armor_race: Some(DEFAULT_RACE),
                skeletons: [
                    Some("meshes/skeleton.nif".into()),
                    Some("meshes/skeleton_female.nif".into()),
                ],
                height: [height, 1.0],
                ..RaceInfo::default()
            }),
        );
    }
    db.0.insert(
        SKIN,
        Form::Armor(ArmorInfo {
            slots: slot(32) | slot(33) | slot(37),
            addons: vec![BODY_AA, HANDS_AA, FEET_AA],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(BODY_AA, addon(slot(32), DEFAULT_RACE, "body"));
    db.0.insert(HANDS_AA, addon(slot(33), DEFAULT_RACE, "hands"));
    db.0.insert(FEET_AA, addon(slot(37), DEFAULT_RACE, "feet"));
    let mut n = npc(NORD);
    n.facegen = vec!["meshes/head100.nif".into()];
    db.0.insert(id(0x100), Form::Npc(n));
    db
}

fn models(a: &Appearance) -> Vec<&str> {
    a.parts.iter().map(|p| p.model.as_str()).collect()
}

#[test]
fn naked_npc_gets_skin_addons_head_skeleton_and_size() {
    let db = world();
    let a = resolve_appearance(&db, id(0x100), 7).unwrap();
    assert_eq!(a.race, NORD);
    assert_eq!(a.skeleton, "meshes/skeleton.nif");
    assert_eq!(
        models(&a),
        [
            "meshes/body_1.nif",
            "meshes/hands_1.nif",
            "meshes/feet_1.nif",
            "meshes/head100.nif"
        ]
    );
    assert!(a.parts[0].weighted);
    assert!(!a.parts[3].weighted, "the head has no weight variants");
    assert_eq!(a.parts[3].kind, PartKind::Head);
    assert_eq!(a.weight, 0.5);
    assert!((a.height - 1.03).abs() < 1e-6, "race height applies");
    assert!(a.parts.iter().all(|p| p.hidden_slots == 0));
}

#[test]
fn female_uses_her_skeleton_and_falls_back_to_the_male_model() {
    let mut db = world();
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.female = true;
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.skeleton, "meshes/skeleton_female.nif");
    assert_eq!(a.parts[0].model, "meshes/body_1.nif");
    assert!(!a.parts[0].weighted, "female weight slider is off");
}

#[test]
fn worn_armor_masks_the_skin_and_hides_other_slots() {
    let mut db = world();
    let cuirass = id(0x200);
    let helmet = id(0x210);
    db.0.insert(
        cuirass,
        Form::Armor(ArmorInfo {
            slots: slot(32),
            addons: vec![id(0x201)],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(0x201), addon(slot(32), NORD, "cuirass"));
    db.0.insert(
        helmet,
        Form::Armor(ArmorInfo {
            slots: slot(31),
            addons: vec![id(0x211)],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(0x211), addon(slot(31), NORD, "helmet"));
    db.0.insert(id(0x300), Form::Outfit(vec![cuirass, helmet]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(
        models(&a),
        [
            "meshes/cuirass_1.nif",
            "meshes/helmet_1.nif",
            "meshes/hands_1.nif",
            "meshes/feet_1.nif",
            "meshes/head100.nif"
        ],
        "the naked body is replaced by the cuirass"
    );
    let worn = slot(31) | slot(32);
    assert_eq!(
        a.parts[0].hidden_slots,
        slot(31),
        "cuirass: the helmet's slot"
    );
    assert_eq!(a.parts[1].hidden_slots, slot(32));
    assert_eq!(a.parts[2].hidden_slots, worn);
    assert_eq!(
        a.parts[4].hidden_slots,
        slot(31),
        "head: hair hidden by the helmet, nothing by the cuirass"
    );
}

/// An addon's alternate textures (`MO2S`) retexture named shapes of its
/// model: the Whiterun guards wear the Stormcloak cuirass in Whiterun's
/// colours.
#[test]
fn an_addons_alternate_textures_retexture_its_named_shapes() {
    let mut db = world();
    let cuirass = id(0x200);
    let set = id(0x220);
    db.0.insert(
        cuirass,
        Form::Armor(ArmorInfo {
            slots: slot(32),
            addons: vec![id(0x201)],
            ..ArmorInfo::default()
        }),
    );
    let Form::Addon(mut aa) = addon(slot(32), NORD, "cuirass") else {
        unreachable!("an addon")
    };
    aa.alternate[0] = vec![("StormCloak".into(), set)];
    db.0.insert(id(0x201), Form::Addon(aa));
    let mut textures: [Option<String>; 8] = Default::default();
    textures[0] = Some("textures/whiterun.dds".into());
    textures[1] = Some("textures/whiterun_n.dds".into());
    db.0.insert(set, Form::TextureSet(TextureSetInfo { textures }));
    db.0.insert(id(0x300), Form::Outfit(vec![cuirass]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.parts[0].model, "meshes/cuirass_1.nif");
    assert_eq!(
        a.parts[0].shape_textures,
        [(
            "StormCloak".to_owned(),
            vec![
                (0, "textures/whiterun.dds".to_owned()),
                (1, "textures/whiterun_n.dds".to_owned())
            ]
        )]
    );
    assert!(a.parts[1].shape_textures.is_empty(), "the skin's hands");
    // A female with no model of her own wears the male one, retextured.
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.female = true;
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.parts[0].shape_textures.len(), 1);
}

#[test]
fn conflicting_outfit_items_first_one_wins() {
    let mut db = world();
    for (n, model) in [(0x200u64, "robe"), (0x210, "cuirass")] {
        db.0.insert(
            id(n),
            Form::Armor(ArmorInfo {
                slots: slot(32),
                addons: vec![id(n + 1)],
                ..ArmorInfo::default()
            }),
        );
        db.0.insert(id(n + 1), addon(slot(32), NORD, model));
    }
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x200), id(0x210)]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert!(models(&a).contains(&"meshes/robe_1.nif"));
    assert!(!models(&a).contains(&"meshes/cuirass_1.nif"));
}

#[test]
fn addons_match_the_race_then_the_armor_race() {
    let mut db = world();
    let boots = ArmorInfo {
        slots: slot(37),
        addons: vec![id(0x401), id(0x402)],
        ..ArmorInfo::default()
    };
    db.0.insert(id(0x400), Form::Armor(boots.clone()));
    db.0.insert(id(0x401), addon(slot(37), DEFAULT_RACE, "boots_default"));
    let mut nord = AddonInfo {
        slots: slot(37),
        race: Some(IMPERIAL),
        additional_races: vec![NORD],
        models: [Some("meshes/boots_nord.nif".into()), None],
        first_person: [None, None],
        weight_slider: [false; 2],
        priority: [0; 2],
        alternate: Default::default(),
    };
    db.0.insert(id(0x402), Form::Addon(nord.clone()));
    let picked = fitting_addons(&db, &boots, NORD, Some(DEFAULT_RACE), 0);
    assert_eq!(picked.len(), 1, "an exact race match wins");
    assert_eq!(picked[0].0, id(0x402));

    nord.additional_races.clear();
    db.0.insert(id(0x402), Form::Addon(nord));
    let picked = fitting_addons(&db, &boots, NORD, Some(DEFAULT_RACE), 0);
    assert_eq!(picked.len(), 1, "falls back to the armor race");
    assert_eq!(picked[0].0, id(0x401));
    assert!(fitting_addons(&db, &boots, NORD, None, 0).is_empty());
}

#[test]
fn traits_and_inventory_come_from_their_templates() {
    let mut db = world();
    // 0x500 uses traits and inventory of 0x100, which has an outfit.
    db.0.insert(
        id(0x210),
        Form::Armor(ArmorInfo {
            slots: slot(32),
            addons: vec![id(0x211)],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(0x211), addon(slot(32), DEFAULT_RACE, "robe"));
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x210)]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
        n.female = true;
    }
    let mut child = npc(IMPERIAL);
    child.template = Some(id(0x100));
    child.template_flags = template_flags::TRAITS;
    child.facegen = vec!["meshes/head500.nif".into()];
    db.0.insert(id(0x500), Form::Npc(child.clone()));
    let a = resolve_appearance(&db, id(0x500), 0).unwrap();
    assert_eq!(a.traits, id(0x100));
    assert_eq!((a.race, a.female), (NORD, true));
    assert!(
        models(&a).contains(&"meshes/head100.nif"),
        "face of the source"
    );
    assert!(
        !models(&a).contains(&"meshes/robe_1.nif"),
        "inventory is its own"
    );

    child.template_flags = template_flags::INVENTORY;
    db.0.insert(id(0x500), Form::Npc(child));
    let a = resolve_appearance(&db, id(0x500), 0).unwrap();
    assert_eq!(a.race, IMPERIAL, "traits are its own");
    assert!(models(&a).contains(&"meshes/head500.nif"));
    assert!(models(&a).contains(&"meshes/robe_1.nif"));
}

#[test]
fn leveled_templates_pick_deterministically_by_reference() {
    let mut db = world();
    let mut other = npc(IMPERIAL);
    other.facegen = vec!["meshes/head101.nif".into()];
    db.0.insert(id(0x101), Form::Npc(other));
    db.0.insert(
        id(0x600),
        Form::LeveledNpc(LeveledInfo {
            flags: 0,
            chance_none: 0,
            entries: vec![(1, id(0x100)), (1, id(0x101)), (50, id(0x102))],
        }),
    );
    let mut bandit = npc(NORD);
    bandit.template = Some(id(0x600));
    bandit.template_flags = template_flags::TRAITS;
    db.0.insert(id(0x700), Form::Npc(bandit));
    let mut seen = HashSet::new();
    for seed in 0..64u64 {
        let a = resolve_appearance(&db, id(0x700), seed).unwrap();
        assert_eq!(
            a,
            resolve_appearance(&db, id(0x700), seed).unwrap(),
            "same reference, same look"
        );
        seen.insert(a.traits);
    }
    assert_eq!(
        seen,
        HashSet::from([id(0x100), id(0x101)]),
        "both level-1 entries occur, the level-50 one never"
    );
}

#[test]
fn leveled_pick_levels() {
    let list = |flags, entries: Vec<(u16, GlobalFormId)>| LeveledInfo {
        flags,
        chance_none: 0,
        entries,
    };
    // Nothing at or below the pick level: the lowest level is used.
    let high = list(0, vec![(10, id(1)), (5, id(2)), (20, id(3))]);
    assert_eq!(pick_leveled(&high, 3, 1), Some(id(2)));
    // Only the highest qualifying level, unless "from all levels".
    let mixed = list(0, vec![(0, id(1)), (1, id(2))]);
    for s in 0..16 {
        assert_eq!(pick_leveled(&mixed, s, 1), Some(id(2)));
    }
    let all = list(
        sky_records::lists::LVL_FROM_ALL_LEVELS,
        vec![(0, id(1)), (1, id(2))],
    );
    let picks: HashSet<_> = (0..32).filter_map(|s| pick_leveled(&all, s, 1)).collect();
    assert_eq!(picks.len(), 2);
    assert_eq!(pick_leveled(&list(0, Vec::new()), 1, 1), None);
}

#[test]
fn leveled_picks_follow_the_level() {
    let list = |flags, entries: Vec<(u16, GlobalFormId)>| LeveledInfo {
        flags,
        chance_none: 0,
        entries,
    };
    // A bandit list: level 1, 5 and 9 entries.
    let bandits = list(0, vec![(1, id(1)), (5, id(2)), (9, id(3)), (14, id(4))]);
    for s in 0..16 {
        assert_eq!(pick_leveled(&bandits, s, 1), Some(id(1)));
        assert_eq!(pick_leveled(&bandits, s, 7), Some(id(2)));
        assert_eq!(pick_leveled(&bandits, s, 10), Some(id(3)));
        assert_eq!(pick_leveled(&bandits, s, 50), Some(id(4)));
    }
    let all = list(
        sky_records::lists::LVL_FROM_ALL_LEVELS,
        bandits.entries.clone(),
    );
    let picks: HashSet<_> = (0..64).filter_map(|s| pick_leveled(&all, s, 10)).collect();
    assert_eq!(picks, HashSet::from([id(1), id(2), id(3)]));
}

#[test]
fn broken_chains_and_missing_records_are_errors() {
    let mut db = world();
    let mut a = npc(NORD);
    a.template = Some(id(0x801));
    a.template_flags = template_flags::TRAITS;
    let mut b = a.clone();
    b.template = Some(id(0x800));
    db.0.insert(id(0x800), Form::Npc(a));
    db.0.insert(id(0x801), Form::Npc(b));
    assert!(matches!(
        resolve_appearance(&db, id(0x800), 0),
        Err(AppearanceError::TemplateChain(_))
    ));
    assert_eq!(
        resolve_appearance(&db, SKIN, 0),
        Err(AppearanceError::NotAnNpc(SKIN))
    );
    db.0.insert(id(0x900), Form::Npc(NpcInfo::default()));
    assert_eq!(
        resolve_appearance(&db, id(0x900), 0),
        Err(AppearanceError::NoRace(id(0x900)))
    );
}

/// Vanilla `OutfitListGuardWhiterun`: one leveled list flagged "Use All"
/// (`LVLF` 0x04) holding the whole uniform, one entry a nested list.
#[test]
fn a_use_all_leveled_list_wears_every_entry_nested_lists_too() {
    let mut db = world();
    for (n, s, name) in [
        (0x200, 32, "cuirass"),
        (0x210, 31, "helmet"),
        (0x230, 33, "gauntlets"),
        (0x240, 37, "boots"),
    ] {
        db.0.insert(
            id(n),
            Form::Armor(ArmorInfo {
                slots: slot(s),
                addons: vec![id(n + 1)],
                ..ArmorInfo::default()
            }),
        );
        db.0.insert(id(n + 1), addon(slot(s), NORD, name));
    }
    // Boots from a nested list that picks one.
    db.0.insert(
        id(0x250),
        Form::LeveledItem(LeveledInfo {
            flags: 0,
            chance_none: 0,
            entries: vec![(1, id(0x240))],
        }),
    );
    db.0.insert(
        id(0x220),
        Form::LeveledItem(LeveledInfo {
            flags: LVL_USE_ALL,
            chance_none: 0,
            entries: vec![
                (1, id(0x210)),
                (1, id(0x200)),
                (1, id(0x230)),
                (1, id(0x250)),
            ],
        }),
    );
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x220)]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
    }
    for seed in 0..8 {
        let a = resolve_appearance(&db, id(0x100), seed).unwrap();
        let m = models(&a);
        for part in ["helmet", "cuirass", "gauntlets", "boots"] {
            let model = format!("meshes/{part}_1.nif");
            assert!(m.contains(&model.as_str()), "seed {seed}: {m:?}");
        }
    }
    // A "Use All" list's own chance none drops the whole list.
    if let Some(Form::LeveledItem(l)) = db.0.get_mut(&id(0x220)) {
        l.chance_none = 100;
    }
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert!(!models(&a).contains(&"meshes/helmet_1.nif"));
}

#[test]
fn outfit_leveled_items_honour_chance_none_by_seed() {
    let mut db = world();
    db.0.insert(
        id(0x210),
        Form::Armor(ArmorInfo {
            slots: slot(31),
            addons: vec![id(0x211)],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(0x211), addon(slot(31), NORD, "hood"));
    db.0.insert(
        id(0x220),
        Form::LeveledItem(LeveledInfo {
            flags: 0,
            chance_none: 50,
            entries: vec![(1, id(0x210))],
        }),
    );
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x220)]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        n.outfit = Some(id(0x300));
    }
    let hooded = (0..64u64)
        .filter(|&s| {
            let a = resolve_appearance(&db, id(0x100), s).unwrap();
            models(&a).contains(&"meshes/hood_1.nif")
        })
        .count();
    assert!(
        (16..=48).contains(&hooded),
        "about half wear the hood: {hooded}"
    );
}

#[test]
fn actors_get_their_race_behavior_creatures_too() {
    let mut db = world();
    let human = |path: &str| Some(format!("meshes/actors/character/{path}"));
    let Some(Form::Race(r)) = db.0.get_mut(&NORD) else {
        unreachable!()
    };
    r.skeletons = [
        human("character assets/skeleton.nif"),
        human("character assets female/skeleton_female.nif"),
    ];
    r.behaviors = [human("defaultmale.hkx"), human("defaultfemale.hkx")];
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.behavior, human("defaultmale.hkx"));
    // A female without a project of her own uses the male one.
    let mut f = npc(NORD);
    f.female = true;
    db.0.insert(id(0x101), Form::Npc(f));
    let Some(Form::Race(r)) = db.0.get_mut(&NORD) else {
        unreachable!()
    };
    r.behaviors[1] = None;
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert_eq!(a.behavior, human("defaultmale.hkx"));
    // Creatures play their own race's project (#88).
    let Some(Form::Race(r)) = db.0.get_mut(&NORD) else {
        unreachable!()
    };
    r.skeletons = [
        Some("meshes/actors/canine/character assets dog/skeleton.nif".into()),
        None,
    ];
    r.behaviors = [Some("meshes/actors/canine/dogproject.hkx".into()), None];
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(
        a.behavior.as_deref(),
        Some("meshes/actors/canine/dogproject.hkx")
    );
    // The first person skeletons are not animated by a third person
    // project.
    let Some(Form::Race(r)) = db.0.get_mut(&NORD) else {
        unreachable!()
    };
    r.skeletons[0] = Some("meshes/actors/character/_1stperson/skeleton.nif".into());
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.behavior, None);
}

// --- Head parts, skin tone and hair colour (#64, #65) ---

const FACE: GlobalFormId = GlobalFormId(0xA00);
const MOUTH: GlobalFormId = GlobalFormId(0xA01);
const EYES_DEFAULT: GlobalFormId = GlobalFormId(0xA02);
const HAIR_DEFAULT: GlobalFormId = GlobalFormId(0xA03);
const EYES_BLUE: GlobalFormId = GlobalFormId(0xA04);
const HAIR_LONG: GlobalFormId = GlobalFormId(0xA05);
const BROWS: GlobalFormId = GlobalFormId(0xA06);
const BEARD: GlobalFormId = GlobalFormId(0xA07);
const TXST_FACE: GlobalFormId = GlobalFormId(0xB00);
const TXST_EYES: GlobalFormId = GlobalFormId(0xB01);
const COLOR_RACE: GlobalFormId = GlobalFormId(0xC00);
const COLOR_NPC: GlobalFormId = GlobalFormId(0xC01);

fn head_part(t: HeadPartType, model: &str) -> HeadPartInfo {
    HeadPartInfo {
        part_type: t,
        model: Some(format!("meshes/{model}.nif")),
        ..HeadPartInfo::default()
    }
}

/// `world()` plus head parts: the Nord race defaults to a face, a mouth,
/// default eyes and default hair; 0x101 has no FaceGen file.
fn head_world() -> Db {
    let mut db = world();
    db.1.insert("meshes/skeleton.nif".into());
    db.0.insert(FACE, Form::HeadPart(head_part(HeadPartType::Face, "face")));
    db.0.insert(
        MOUTH,
        Form::HeadPart(head_part(HeadPartType::Misc, "mouth")),
    );
    db.0.insert(
        EYES_DEFAULT,
        Form::HeadPart(head_part(HeadPartType::Eyes, "eyes_default")),
    );
    db.0.insert(
        HAIR_DEFAULT,
        Form::HeadPart(head_part(HeadPartType::Hair, "hair_default")),
    );
    let mut blue = head_part(HeadPartType::Eyes, "eyes");
    blue.texture_set = Some(TXST_EYES);
    db.0.insert(EYES_BLUE, Form::HeadPart(blue));
    db.0.insert(
        HAIR_LONG,
        Form::HeadPart(head_part(HeadPartType::Hair, "hair_long")),
    );
    db.0.insert(
        BROWS,
        Form::HeadPart(head_part(HeadPartType::Eyebrows, "brows")),
    );
    db.0.insert(
        BEARD,
        Form::HeadPart(head_part(HeadPartType::FacialHair, "beard")),
    );
    let mut textures: [Option<String>; 8] = Default::default();
    textures[0] = Some("textures/face.dds".into());
    textures[1] = Some("textures/face_n.dds".into());
    textures[3] = Some("textures/face_sk.dds".into());
    textures[7] = Some("textures/face_s.dds".into());
    db.0.insert(TXST_FACE, Form::TextureSet(TextureSetInfo { textures }));
    let mut textures: [Option<String>; 8] = Default::default();
    textures[0] = Some("textures/eye.dds".into());
    textures[2] = Some("textures/eye_mask.dds".into());
    textures[5] = Some("textures/cube.dds".into());
    db.0.insert(TXST_EYES, Form::TextureSet(TextureSetInfo { textures }));
    db.0.insert(COLOR_RACE, Form::Color([0.5, 0.4, 0.3]));
    db.0.insert(COLOR_NPC, Form::Color([0.9, 0.8, 0.1]));
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.head_parts = [
            vec![HAIR_DEFAULT, FACE, MOUTH, EYES_DEFAULT, BROWS],
            Vec::new(),
        ];
        r.face_texture = [Some(TXST_FACE), None];
        r.hair_color = [Some(COLOR_RACE), None];
    }
    // 0x101: a generic Nord whose FaceGen file does not exist.
    let mut n = npc(NORD);
    n.facegen = vec!["meshes/head101.nif".into()];
    n.head_parts = vec![EYES_BLUE, HAIR_LONG];
    n.skin_tone = Some([0.7, 0.6, 0.5]);
    db.0.insert(id(0x101), Form::Npc(n));
    db
}

fn heads(a: &Appearance) -> Vec<&AppearancePart> {
    a.parts
        .iter()
        .filter(|p| p.kind == PartKind::Head)
        .collect()
}

#[test]
fn facegen_head_is_kept_when_its_file_exists() {
    let mut db = head_world();
    db.1.insert("meshes/head101.nif".into());
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert_eq!(
        heads(&a)
            .iter()
            .map(|p| p.model.as_str())
            .collect::<Vec<_>>(),
        ["meshes/head101.nif"]
    );
    assert_eq!(
        a.hair_color, None,
        "the FaceGen NIF carries the hair colour"
    );
    assert_eq!(
        a.skin_tone,
        Some([0.7, 0.6, 0.5]),
        "the body still needs it"
    );
}

#[test]
fn without_facegen_the_head_is_built_from_head_parts() {
    let db = head_world();
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let h = heads(&a);
    let models: Vec<&str> = h.iter().map(|p| p.model.as_str()).collect();
    // The NPC's own parts first, then the race defaults of the types it
    // lacks (face, mouth, eyebrows); its eyes replace the default eyes,
    // its hair the default hair (as in the vanilla FaceGen heads).
    assert_eq!(
        models,
        [
            "meshes/eyes.nif",
            "meshes/hair_long.nif",
            "meshes/face.nif",
            "meshes/mouth.nif",
            "meshes/brows.nif"
        ]
    );
    assert!(h.iter().all(|p| !p.weighted && p.addon.is_none()));
}

#[test]
fn texture_sets_map_to_nif_slots_and_the_face_uses_the_race_default() {
    let db = head_world();
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let h = heads(&a);
    // TX00 -> 0, TX02 -> 5 (environment mask), TX05 -> 4 (environment).
    assert_eq!(
        h[0].textures,
        [
            (0, "textures/eye.dds".to_owned()),
            (5, "textures/eye_mask.dds".to_owned()),
            (4, "textures/cube.dds".to_owned())
        ]
    );
    assert!(h[1].textures.is_empty(), "hair keeps its NIF textures");
    // TX03 (the skin's subsurface map) -> slot 2; the face keeps its
    // NIF's diffuse (slot 0) and specular (slot 7) maps.
    let face = h[2];
    assert_eq!(
        face.textures,
        [
            (1, "textures/face_n.dds".to_owned()),
            (2, "textures/face_sk.dds".to_owned())
        ]
    );
}

#[test]
fn hair_colour_is_the_npcs_then_the_races_and_skin_tone_is_kept() {
    let mut db = head_world();
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert_eq!(a.hair_color, Some([0.5, 0.4, 0.3]), "race default");
    assert_eq!(a.skin_tone, Some([0.7, 0.6, 0.5]));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.hair_color = Some(COLOR_NPC);
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert_eq!(a.hair_color, Some([0.9, 0.8, 0.1]));
}

#[test]
fn extra_parts_follow_their_part_and_loops_end() {
    let mut db = head_world();
    let mut face = head_part(HeadPartType::Face, "face");
    face.extra_parts = vec![BEARD, FACE];
    db.0.insert(FACE, Form::HeadPart(face));
    let mut beard = head_part(HeadPartType::FacialHair, "beard");
    beard.extra_parts = vec![FACE];
    db.0.insert(BEARD, Form::HeadPart(beard));
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let models: Vec<&str> = heads(&a).iter().map(|p| p.model.as_str()).collect();
    assert_eq!(
        models,
        [
            "meshes/eyes.nif",
            "meshes/hair_long.nif",
            "meshes/face.nif",
            "meshes/beard.nif",
            "meshes/mouth.nif",
            "meshes/brows.nif"
        ],
        "each part once, extras right after their part"
    );
}

#[test]
fn head_parts_without_a_model_or_record_are_skipped() {
    let mut db = head_world();
    db.0.insert(
        id(0xA10),
        Form::HeadPart(HeadPartInfo {
            part_type: HeadPartType::Scar,
            ..HeadPartInfo::default()
        }),
    );
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.head_parts = vec![id(0xA10), id(0xA11), EYES_BLUE];
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let models: Vec<&str> = heads(&a).iter().map(|p| p.model.as_str()).collect();
    assert_eq!(
        models,
        [
            "meshes/eyes.nif",
            "meshes/hair_default.nif",
            "meshes/face.nif",
            "meshes/mouth.nif",
            "meshes/brows.nif"
        ]
    );
}

#[test]
fn head_parts_come_from_the_traits_source_and_hide_under_helmets() {
    let mut db = head_world();
    db.0.insert(
        id(0x210),
        Form::Armor(ArmorInfo {
            slots: slot(31),
            addons: vec![id(0x211)],
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(0x211), addon(slot(31), NORD, "helmet"));
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x210)]));
    let mut child = npc(IMPERIAL);
    child.template = Some(id(0x101));
    child.template_flags = template_flags::TRAITS;
    child.outfit = Some(id(0x300));
    child.facegen = vec!["meshes/head500.nif".into()];
    db.0.insert(id(0x500), Form::Npc(child));
    // The template is the traits source; the child's own FaceGen file is
    // not used (and does not matter).
    let a = resolve_appearance(&db, id(0x500), 0).unwrap();
    assert_eq!(a.race, NORD);
    let h = heads(&a);
    assert_eq!(h.len(), 5);
    assert!(h.iter().all(|p| p.hidden_slots == slot(31)));
}

#[test]
fn female_defaults_come_from_the_female_head_data() {
    let mut db = head_world();
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.head_parts[1] = vec![MOUTH];
    }
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.female = true;
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let models: Vec<&str> = heads(&a).iter().map(|p| p.model.as_str()).collect();
    assert_eq!(
        models,
        [
            "meshes/eyes.nif",
            "meshes/hair_long.nif",
            "meshes/mouth.nif"
        ],
        "no female default face"
    );
    assert_eq!(a.hair_color, None, "no female default colour");
}

// --- Face morphs and the face texture set (#72) ---

/// `head_world()` with tri files on the face (race, base and chargen)
/// and the eyes (base and chargen), and face data on 0x101.
fn morph_world() -> Db {
    let mut db = head_world();
    let mut face = head_part(HeadPartType::Face, "face");
    face.edid = "MaleHeadNord".into();
    face.race_tri = Some("meshes/faceraces.tri".into());
    face.tri = Some("meshes/face.tri".into());
    face.chargen_tri = Some("meshes/facechargen.tri".into());
    db.0.insert(FACE, Form::HeadPart(face));
    let mut eyes = head_part(HeadPartType::Eyes, "eyes");
    eyes.texture_set = Some(TXST_EYES);
    eyes.tri = Some("meshes/eyes.tri".into());
    eyes.chargen_tri = Some("meshes/eyeschargen.tri".into());
    db.0.insert(EYES_BLUE, Form::HeadPart(eyes));
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.morph_race = "NordRace".into();
    }
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        let mut m = [0.0; sky_records::actors::FACE_MORPH_COUNT];
        m[0] = 0.5; // nose long
        m[2] = -1.0; // jaw up
        m[17] = -0.25; // eyes back
        m[18] = f32::MAX; // unused
        n.face_morphs = Some(m);
        n.face_presets = Some([13, 0xFFFF_FFFF, 16, 0xFFFF_FFFF]);
        n.weight = 65.0;
    }
    db
}

fn morphs_of<'a>(a: &'a Appearance, model: &str) -> &'a [FaceMorph] {
    &a.parts
        .iter()
        .find(|p| p.model == model)
        .expect("part")
        .morphs
}

fn weights(m: &FaceMorph) -> Vec<(&str, f32)> {
    m.weights.iter().map(|(n, w)| (n.as_str(), *w)).collect()
}

/// An NPC's own parts all stay, two of one type included (vanilla FaceGen
/// heads keep both scars of a left and right gash); hairlines, extra
/// parts, do not stand in for the race's default mouth.
#[test]
fn own_parts_of_one_type_all_stay_and_extras_do_not_replace_defaults() {
    let mut db = head_world();
    let mut line = head_part(HeadPartType::Misc, "hairline");
    line.flags = sky_records::actors::head_part_flags::EXTRA;
    db.0.insert(id(0xA20), Form::HeadPart(line));
    db.0.insert(
        id(0xA21),
        Form::HeadPart(head_part(HeadPartType::Scar, "left")),
    );
    db.0.insert(
        id(0xA22),
        Form::HeadPart(head_part(HeadPartType::Scar, "right")),
    );
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.head_parts = vec![id(0xA20), id(0xA21), id(0xA22), id(0xA21)];
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let models: Vec<&str> = heads(&a).iter().map(|p| p.model.as_str()).collect();
    assert_eq!(
        models,
        [
            "meshes/hairline.nif",
            "meshes/left.nif",
            "meshes/right.nif",
            "meshes/hair_default.nif",
            "meshes/face.nif",
            "meshes/mouth.nif",
            "meshes/eyes_default.nif",
            "meshes/brows.nif"
        ]
    );
}

#[test]
fn head_parts_carry_race_chargen_and_weight_morphs() {
    let db = morph_world();
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let face = morphs_of(&a, "meshes/face.nif");
    let files: Vec<&str> = face.iter().map(|m| m.tri.as_str()).collect();
    assert_eq!(
        files,
        [
            "meshes/faceraces.tri",
            "meshes/facechargen.tri",
            "meshes/face.tri"
        ]
    );
    assert_eq!(weights(&face[0]), [("NordRace", 1.0)]);
    // Sliders: a positive value moves toward the second morph of the
    // pair, a negative one toward the first; presets: nose, eyes, mouth
    // (`0xFFFFFFFF` is none).
    assert_eq!(
        weights(&face[1]),
        [
            ("NoseLong", 0.5),
            ("JawUp", 1.0),
            ("EyesBack", 0.25),
            ("NoseType13", 1.0),
            ("EyesType16", 1.0)
        ]
    );
    // The base file only gives the weight morph: thin at weight 0.
    let skinny = weights(&face[2]);
    assert_eq!(skinny.len(), 1);
    assert_eq!(skinny[0].0, "SkinnyMorph");
    assert!((skinny[0].1 - 0.35).abs() < 1e-6);
    let name = |m: &str| a.parts.iter().find(|p| p.model == m).unwrap().name.clone();
    assert_eq!(name("meshes/face.nif").as_deref(), Some("MaleHeadNord"));
    // Parts without tri files have no morphs.
    assert!(morphs_of(&a, "meshes/mouth.nif").is_empty());
    assert_eq!(morphs_of(&a, "meshes/eyes.nif").len(), 2);
}

#[test]
fn vampires_add_the_vampire_morph_and_heavy_npcs_skip_the_skinny_one() {
    let mut db = morph_world();
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.vampire = true;
    }
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.weight = 100.0;
        n.face_morphs = None;
        n.face_presets = None;
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let face = morphs_of(&a, "meshes/face.nif");
    assert_eq!(face.len(), 2, "race and chargen; no skinny morph at 100");
    assert_eq!(weights(&face[1]), [("VampireMorph", 1.0)]);
}

#[test]
fn facegen_heads_have_no_morphs() {
    let mut db = morph_world();
    db.1.insert("meshes/head101.nif".into());
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert!(a.parts.iter().all(|p| p.morphs.is_empty()));
}

#[test]
fn the_face_uses_the_npcs_face_texture_set_first() {
    let mut db = morph_world();
    let mut textures: [Option<String>; 8] = Default::default();
    textures[0] = Some("textures/npcface.dds".into());
    textures[4] = Some("textures/npcdetail.dds".into());
    db.0.insert(id(0xB10), Form::TextureSet(TextureSetInfo { textures }));
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.face_texture = Some(id(0xB10));
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let face = a
        .parts
        .iter()
        .find(|p| p.model == "meshes/face.nif")
        .unwrap();
    // TX04, the detail map, goes to NIF slot 3; the diffuse map stays the
    // NIF's.
    assert_eq!(face.textures, [(3, "textures/npcdetail.dds".to_owned())]);
    // The face part's own set gives the diffuse and specular maps.
    let mut own: [Option<String>; 8] = Default::default();
    own[0] = Some("textures/vampire.dds".into());
    own[1] = Some("textures/vampire_n.dds".into());
    db.0.insert(
        id(0xB11),
        Form::TextureSet(TextureSetInfo { textures: own }),
    );
    if let Some(Form::HeadPart(f)) = db.0.get_mut(&FACE) {
        f.texture_set = Some(id(0xB11));
    }
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    let face = a
        .parts
        .iter()
        .find(|p| p.model == "meshes/face.nif")
        .unwrap();
    assert_eq!(
        face.textures,
        [
            (3, "textures/npcdetail.dds".to_owned()),
            (0, "textures/vampire.dds".to_owned())
        ]
    );
    let eyes = a
        .parts
        .iter()
        .find(|p| p.model == "meshes/eyes.nif")
        .unwrap();
    assert_eq!(eyes.textures[0], (0, "textures/eye.dds".to_owned()));
}

#[test]
fn the_facegen_file_of_an_overriding_plugin_is_the_fallback() {
    let mut db = head_world();
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x101)) {
        n.facegen = vec!["meshes/head101.nif".into(), "meshes/mod/head101.nif".into()];
    }
    db.1.insert("meshes/mod/head101.nif".into());
    let a = resolve_appearance(&db, id(0x101), 0).unwrap();
    assert_eq!(
        heads(&a)
            .iter()
            .map(|p| p.model.as_str())
            .collect::<Vec<_>>(),
        ["meshes/mod/head101.nif"]
    );
    assert_eq!(
        facegen_candidates(&["Skyrim.esm", "Patch.esp", "Mod.esp"], 0x0101_3BBD),
        [
            "meshes/actors/character/facegendata/facegeom/skyrim.esm/00013bbd.nif",
            "meshes/actors/character/facegendata/facegeom/mod.esp/00013bbd.nif",
            "meshes/actors/character/facegendata/facegeom/patch.esp/00013bbd.nif",
        ]
    );
}

#[test]
fn overlapping_addons_of_one_armor_keep_the_higher_priority() {
    let mut db = world();
    let armor = ArmorInfo {
        slots: slot(32),
        addons: vec![id(0x401), id(0x402), id(0x403)],
        ..ArmorInfo::default()
    };
    db.0.insert(id(0x400), Form::Armor(armor.clone()));
    let mk = |slots, priority, model: &str| {
        Form::Addon(AddonInfo {
            slots,
            race: Some(NORD),
            additional_races: Vec::new(),
            models: [Some(format!("meshes/{model}.nif")), None],
            first_person: [None, None],
            weight_slider: [false; 2],
            priority,
            alternate: Default::default(),
        })
    };
    db.0.insert(id(0x401), mk(slot(32), [1, 9], "low"));
    db.0.insert(id(0x402), mk(slot(32), [5, 2], "high"));
    db.0.insert(id(0x403), mk(slot(33), [0, 0], "other_slot"));
    let names = |db: &Db, sex| -> Vec<String> {
        fitting_addons(db, &armor, NORD, None, sex)
            .into_iter()
            .filter_map(|(_, a)| a.models[0].clone())
            .collect()
    };
    assert_eq!(names(&db, 0), ["meshes/high.nif", "meshes/other_slot.nif"]);
    assert_eq!(names(&db, 1), ["meshes/low.nif", "meshes/other_slot.nif"]);
    // Equal priority: the first one stays.
    db.0.insert(id(0x402), mk(slot(32), [1, 9], "same"));
    assert_eq!(names(&db, 0), ["meshes/low.nif", "meshes/other_slot.nif"]);
}

/// An armor `n` for `slots` with one Nord addon `n + 1` drawing `model`.
fn armor(db: &mut Db, n: u64, slots: u32, model: &str, rating: i32, value: i32) {
    db.0.insert(
        id(n),
        Form::Armor(ArmorInfo {
            slots,
            addons: vec![id(n + 1)],
            rating,
            value,
            armor_type: 0,
            ..ArmorInfo::default()
        }),
    );
    db.0.insert(id(n + 1), addon(slots, NORD, model));
}

fn set_npc(db: &mut Db, f: impl FnOnce(&mut NpcInfo)) {
    if let Some(Form::Npc(n)) = db.0.get_mut(&id(0x100)) {
        f(n);
    }
}

#[test]
fn inventory_armor_is_worn_without_an_outfit() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "cuirass", 2500, 100);
    armor(&mut db, 0x210, slot(31), "helmet", 1500, 60);
    set_npc(&mut db, |n| {
        n.inventory = vec![(id(0x200), 1), (id(0x210), 1)];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let m = models(&a);
    assert!(m.contains(&"meshes/cuirass_1.nif"), "{m:?}");
    assert!(m.contains(&"meshes/helmet_1.nif"), "{m:?}");
    assert!(
        !m.contains(&"meshes/body_1.nif"),
        "the cuirass covers the body"
    );
}

#[test]
fn the_best_armor_per_slot_wins_over_outfit_clothes() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "clothes", 0, 5);
    armor(&mut db, 0x210, slot(37), "shoes", 0, 2);
    armor(&mut db, 0x220, slot(32), "cuirass", 2500, 100);
    armor(&mut db, 0x230, slot(32) | slot(37), "robe", 0, 500);
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x200), id(0x210)]));
    set_npc(&mut db, |n| {
        n.outfit = Some(id(0x300));
        n.inventory = vec![(id(0x230), 1), (id(0x220), 1)];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let m = models(&a);
    assert!(m.contains(&"meshes/cuirass_1.nif"), "rating wins: {m:?}");
    assert!(
        m.contains(&"meshes/shoes_1.nif"),
        "the outfit keeps the rest"
    );
    assert!(!m.contains(&"meshes/clothes_1.nif"));
    assert!(
        !m.contains(&"meshes/robe_1.nif"),
        "clothing never beats armor in a slot it shares"
    );
}

#[test]
fn clothing_ties_go_to_the_more_valuable_then_the_outfit() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "rags", 0, 1);
    armor(&mut db, 0x210, slot(32), "fine", 0, 100);
    armor(&mut db, 0x220, slot(31), "hood", 0, 10);
    armor(&mut db, 0x230, slot(31), "cap", 0, 10);
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x200), id(0x220)]));
    set_npc(&mut db, |n| {
        n.outfit = Some(id(0x300));
        n.inventory = vec![(id(0x210), 1), (id(0x230), 1)];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let m = models(&a);
    assert!(m.contains(&"meshes/fine_1.nif"), "{m:?}");
    assert!(m.contains(&"meshes/hood_1.nif"), "equal: the outfit's");
    assert!(!m.contains(&"meshes/rags_1.nif") && !m.contains(&"meshes/cap_1.nif"));
}

#[test]
fn inventory_leveled_items_resolve_and_empty_stacks_are_skipped() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "cuirass", 2000, 50);
    armor(&mut db, 0x210, slot(31), "helmet", 1000, 50);
    db.0.insert(
        id(0x220),
        Form::LeveledItem(LeveledInfo {
            flags: 0,
            chance_none: 0,
            entries: vec![(1, id(0x200))],
        }),
    );
    set_npc(&mut db, |n| {
        n.inventory = vec![(id(0x220), 1), (id(0x210), 0)];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let m = models(&a);
    assert!(m.contains(&"meshes/cuirass_1.nif"), "{m:?}");
    assert!(
        !m.contains(&"meshes/helmet_1.nif"),
        "a count of 0 holds none"
    );
}

#[test]
fn inventory_comes_from_the_inventory_template() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "cuirass", 2000, 50);
    set_npc(&mut db, |n| n.inventory = vec![(id(0x200), 1)]);
    let mut child = npc(NORD);
    child.template = Some(id(0x100));
    child.template_flags = template_flags::INVENTORY;
    db.0.insert(id(0x500), Form::Npc(child.clone()));
    let a = resolve_appearance(&db, id(0x500), 0).unwrap();
    assert!(models(&a).contains(&"meshes/cuirass_1.nif"));
    child.template_flags = 0;
    db.0.insert(id(0x500), Form::Npc(child));
    let a = resolve_appearance(&db, id(0x500), 0).unwrap();
    assert!(!models(&a).contains(&"meshes/cuirass_1.nif"));
}

fn weapon(db: &mut Db, n: u64, animation_type: u8, damage: u16, value: u32) {
    db.0.insert(
        id(n),
        Form::Weapon(WeaponInfo {
            model: Some(format!("meshes/weapon{n:x}.nif")),
            damage,
            value,
            animation_type,
            reach: 1.0,
            speed: 1.0,
            ..WeaponInfo::default()
        }),
    );
}

#[test]
fn the_best_melee_weapon_is_equipped_and_worn_armor_is_listed() {
    let mut db = world();
    weapon(&mut db, 0x500, 1, 7, 25); // iron sword
    weapon(&mut db, 0x510, 3, 8, 30); // steel war axe
    weapon(&mut db, 0x520, 7, 19, 200); // a bow: not for melee
    weapon(&mut db, 0x530, 8, 0, 900); // a staff
    armor(&mut db, 0x200, slot(32), "cuirass", 2500, 100);
    db.0.insert(
        id(0x600),
        Form::LeveledItem(LeveledInfo {
            flags: 0,
            chance_none: 0,
            entries: vec![(1, id(0x510))],
        }),
    );
    set_npc(&mut db, |n| {
        n.inventory = vec![
            (id(0x500), 1),
            (id(0x600), 1),
            (id(0x520), 1),
            (id(0x530), 1),
            (id(0x200), 1),
        ];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let w = a.weapon.expect("a weapon");
    assert_eq!(w.form, id(0x510), "the axe hits harder");
    assert_eq!(w.info.damage, 8);
    assert_eq!(a.armor.len(), 1);
    assert_eq!(a.armor[0].rating, 2500);
    // Nothing to fight with: no weapon.
    set_npc(&mut db, |n| n.inventory = vec![(id(0x520), 1)]);
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert!(a.weapon.is_none());
}

fn ammo(db: &mut Db, n: u64, bolt: bool, damage: f32, projectile: Option<u64>) {
    db.0.insert(
        id(n),
        Form::Ammo(AmmoInfo {
            model: Some(format!("meshes/ammo{n:x}.nif")),
            damage,
            bolt,
            projectile: projectile.map(id),
            ..AmmoInfo::default()
        }),
    );
}

#[test]
fn a_bow_is_carried_with_its_best_arrows_beside_the_melee_weapon() {
    let mut db = world();
    weapon(&mut db, 0x500, 1, 7, 25); // iron sword
    weapon(&mut db, 0x520, 7, 6, 30); // long bow
    weapon(&mut db, 0x521, 7, 7, 50); // hunting bow
    weapon(&mut db, 0x530, 9, 19, 120); // crossbow
    ammo(&mut db, 0x540, false, 8.0, Some(0x550)); // iron arrows
    ammo(&mut db, 0x541, false, 10.0, None); // steel arrows
    db.0.insert(
        id(0x550),
        Form::Projectile(ProjectileInfo {
            speed: 3600.0,
            gravity: 0.35,
            ..ProjectileInfo::default()
        }),
    );
    set_npc(&mut db, |n| {
        n.inventory = vec![
            (id(0x500), 1),
            (id(0x520), 1),
            (id(0x521), 1),
            (id(0x530), 1),
            (id(0x540), 12),
        ];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.weapon.as_ref().map(|w| w.form), Some(id(0x500)));
    // The crossbow hits hardest but has no bolts.
    let (bow, arrows) = a.ranged.expect("a bow and arrows");
    assert_eq!(bow.form, id(0x521));
    assert_eq!(arrows.form, id(0x540));
    assert_eq!(arrows.projectile.map(|p| p.speed), Some(3600.0));
    // Better arrows are shot first; their projectile is missing.
    set_npc(&mut db, |n| n.inventory.push((id(0x541), 3)));
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let (_, arrows) = a.ranged.expect("a bow and arrows");
    assert_eq!(arrows.form, id(0x541));
    assert!(arrows.projectile.is_none());
    // Bolts make the crossbow usable.
    ammo(&mut db, 0x542, true, 10.0, None);
    set_npc(&mut db, |n| n.inventory.push((id(0x542), 5)));
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    let (xbow, bolts) = a.ranged.expect("a crossbow and bolts");
    assert_eq!((xbow.form, bolts.form), (id(0x530), id(0x542)));
    // A bow without arrows is not carried to fight with.
    set_npc(&mut db, |n| {
        n.inventory = vec![(id(0x520), 1), (id(0x542), 5)]
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert!(a.ranged.is_none());
    assert!(a.weapon.is_none());
}

#[test]
fn base_stats_auto_calculate_from_race_class_and_level() {
    use crate::actor_stats::base_stats;
    use sky_records::actors::{ActorBase, AiData, ClassData, RaceData};
    let mut db = world();
    let mut rd = RaceData {
        starting_health: 50.0,
        starting_magicka: 50.0,
        starting_stamina: 50.0,
        health_regen: 0.7,
        magicka_regen: 3.0,
        stamina_regen: 5.0,
        unarmed_damage: 4.0,
        unarmed_reach: 96.0,
        ..RaceData::default()
    };
    // Nord: two-handed +10, one-handed +5.
    rd.skill_boosts[0] = (7, 10);
    rd.skill_boosts[1] = (6, 5);
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.data = Some(rd);
    }
    let mut weights = [0u8; 18];
    weights[0] = 2;
    weights[3] = 1;
    weights[5] = 1;
    db.0.insert(
        id(0x700),
        Form::Class(ClassData {
            skill_weights: weights,
            attribute_weights: [1, 1, 1],
            ..ClassData::default()
        }),
    );
    set_npc(&mut db, |n| {
        n.class = Some(id(0x700));
        n.acbs = Some(ActorBase {
            flags: crate::actor_stats::ACBS_AUTO_CALC,
            level: 8,
            health_offset: 10,
            ..ActorBase::default()
        });
        n.ai = Some(AiData {
            aggression: 1,
            confidence: 3,
            ..AiData::default()
        });
    });
    let s = base_stats(&db, id(0x100), 0, 1).unwrap();
    assert_eq!(s.level, 8);
    // 50 + 10 offset + 23 attribute points + 35 per level.
    assert_eq!(s.health, 118.0);
    assert_eq!((s.magicka, s.stamina), (73.0, 74.0));
    // 56 skill points: one-handed 28, block 14, heavy armor 14.
    assert_eq!(s.skills[0], 15.0 + 5.0 + 28.0);
    assert_eq!(s.skills[1], 25.0);
    assert_eq!(s.skills[3], 29.0);
    assert_eq!(s.skills[2], 15.0);
    assert_eq!((s.health_rate, s.stamina_rate), (0.7, 5.0));
    assert_eq!(s.ai.confidence, 3);
    // Not auto-calculated: the DNAM values.
    set_npc(&mut db, |n| {
        n.acbs = Some(ActorBase {
            level: 8,
            health_offset: 10,
            ..ActorBase::default()
        });
        n.stats = Some(sky_records::actors::NpcStats {
            health: 200,
            skill_values: [40; 18],
            ..Default::default()
        });
    });
    let s = base_stats(&db, id(0x100), 0, 1).unwrap();
    assert_eq!(s.health, 210.0);
    assert_eq!(s.skills[0], 40.0);
}

/// A class that trains a skill reports it with the highest level it
/// takes the player to; one with a maximum of 0 (every other class: its
/// `teaches` is then a meaningless 0) or a skill that is none trains
/// nothing.
#[test]
fn a_trainers_class_names_the_skill_and_its_limit() {
    use crate::actor_stats::base_stats;
    use sky_records::actors::ClassData;
    let mut db = world();
    let class = |teaches: i8, max: u8| {
        Form::Class(ClassData {
            teaches,
            max_training_level: max,
            ..ClassData::default()
        })
    };
    for (teaches, max, want) in [
        (2, 50, Some((2, 50))),
        (17, 90, Some((17, 90))),
        (0, 0, None),
        (-1, 75, None),
        (18, 75, None),
    ] {
        db.0.insert(id(0x700), class(teaches, max));
        set_npc(&mut db, |n| n.class = Some(id(0x700)));
        let s = base_stats(&db, id(0x100), 0, 1).unwrap();
        assert_eq!(s.trains, want, "teaches {teaches} up to {max}");
    }
}

#[test]
fn a_style_that_allows_dual_wielding_takes_a_second_one_handed_weapon() {
    use sky_records::magic::{CombatStyle, style_flags};
    let mut db = world();
    weapon(&mut db, 0x500, 1, 7, 25); // iron sword
    weapon(&mut db, 0x510, 3, 8, 30); // steel war axe
    weapon(&mut db, 0x511, 2, 4, 10); // iron dagger
    weapon(&mut db, 0x512, 5, 15, 50); // greatsword: both hands
    let dual = CombatStyle {
        flags: style_flags::ALLOW_DUAL_WIELDING,
        ..CombatStyle::default()
    };
    db.0.insert(id(0x700), Form::CombatStyle(dual));
    db.0.insert(id(0x701), Form::CombatStyle(CombatStyle::default()));
    set_npc(&mut db, |n| {
        n.combat_style = Some(id(0x700));
        n.inventory = vec![
            (id(0x500), 1),
            (id(0x510), 1),
            (id(0x511), 1),
            (id(0x512), 1),
        ];
    });
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    // The greatsword hits hardest, and takes both hands.
    assert_eq!(a.weapon.as_ref().map(|w| w.form), Some(id(0x512)));
    assert!(a.left.is_none());
    // Without it: the axe in the right hand, the sword in the left.
    set_npc(&mut db, |n| n.inventory.retain(|i| i.0 != id(0x512)));
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.weapon.as_ref().map(|w| w.form), Some(id(0x510)));
    assert_eq!(a.left.as_ref().map(|w| w.form), Some(id(0x500)));
    // Two of one sword: one in each hand.
    set_npc(&mut db, |n| n.inventory = vec![(id(0x500), 2)]);
    let a = resolve_appearance(&db, id(0x100), 0).unwrap();
    assert_eq!(a.left.as_ref().map(|w| w.form), Some(id(0x500)));
    // One alone stays in the right hand.
    set_npc(&mut db, |n| n.inventory = vec![(id(0x500), 1)]);
    assert!(
        resolve_appearance(&db, id(0x100), 0)
            .unwrap()
            .left
            .is_none()
    );
    // A shield takes the left hand.
    armor(&mut db, 0x200, SHIELD_SLOT, "shield", 2000, 50);
    set_npc(&mut db, |n| {
        n.inventory = vec![(id(0x500), 1), (id(0x510), 1), (id(0x200), 1)]
    });
    assert!(
        resolve_appearance(&db, id(0x100), 0)
            .unwrap()
            .left
            .is_none()
    );
    // A style that does not allow it: one weapon.
    set_npc(&mut db, |n| {
        n.combat_style = Some(id(0x701));
        n.inventory = vec![(id(0x500), 1), (id(0x510), 1)];
    });
    assert!(
        resolve_appearance(&db, id(0x100), 0)
            .unwrap()
            .left
            .is_none()
    );
}

#[test]
fn dual_wielding_follows_the_ai_datas_combat_style() {
    use sky_records::actors::template_flags::{AI_DATA, STATS};
    use sky_records::magic::{CombatStyle, style_flags};
    let mut db = world();
    weapon(&mut db, 0x500, 1, 7, 25); // iron sword
    let dual = CombatStyle {
        flags: style_flags::ALLOW_DUAL_WIELDING,
        ..CombatStyle::default()
    };
    db.0.insert(id(0x700), Form::CombatStyle(dual));
    // Its stats from the template, its AI data its own, and the reverse.
    for (flag, own, theirs, dual) in [
        (STATS, Some(0x700), None, true),
        (STATS, None, Some(0x700), false),
        (AI_DATA, None, Some(0x700), true),
        (AI_DATA, Some(0x700), None, false),
    ] {
        let mut template = npc(NORD);
        template.combat_style = theirs.map(id);
        db.0.insert(id(0x101), Form::Npc(template));
        set_npc(&mut db, |n| {
            n.template = Some(id(0x101));
            n.template_flags = flag;
            n.combat_style = own.map(id);
            n.inventory = vec![(id(0x500), 2)];
        });
        let a = resolve_appearance(&db, id(0x100), 0).unwrap();
        assert_eq!(a.left.is_some(), dual, "{flag:#x} {own:?}");
    }
}

/// The player's own equipment stands in for its outfit and inventory:
/// what it wears is drawn, and hides the slots it covers.
#[test]
fn a_worn_list_replaces_the_outfit_and_hides_its_slots() {
    let mut db = world();
    armor(&mut db, 0x200, slot(32), "cuirass", 2500, 100);
    armor(&mut db, 0x210, slot(31), "helmet", 1500, 60);
    db.0.insert(id(0x300), Form::Outfit(vec![id(0x200)]));
    set_npc(&mut db, |n| n.outfit = Some(id(0x300)));
    let opts = AppearanceOptions {
        worn: Some(vec![id(0x210)]),
        ..AppearanceOptions::default()
    };
    let a = resolve_appearance_with(&db, id(0x100), 0, &opts).unwrap();
    assert_eq!(
        models(&a),
        [
            "meshes/helmet_1.nif",
            "meshes/body_1.nif",
            "meshes/hands_1.nif",
            "meshes/feet_1.nif",
            "meshes/head100.nif"
        ],
        "the outfit's cuirass is not worn: the naked body shows"
    );
    assert_eq!(a.parts[1].hidden_slots, slot(31));
    assert_eq!(a.parts[4].hidden_slots, slot(31), "hair under the helmet");
    assert_eq!(a.armor.len(), 1);
    // Nothing worn: naked.
    let naked = AppearanceOptions {
        worn: Some(Vec::new()),
        ..AppearanceOptions::default()
    };
    let a = resolve_appearance_with(&db, id(0x100), 0, &naked).unwrap();
    assert!(models(&a).contains(&"meshes/body_1.nif"));
    assert!(a.armor.is_empty());
}

/// First person: the `_1stperson` skeleton and behavior, every addon's
/// first-person model (`MOD4`/`MOD5`), no head; an addon without a
/// first-person model is not drawn.
#[test]
fn first_person_draws_the_addons_first_person_models_without_a_head() {
    let mut db = world();
    armor(&mut db, 0x200, slot(33), "gauntlets", 500, 10);
    armor(&mut db, 0x210, slot(31), "helmet", 500, 10);
    armor(&mut db, 0x220, slot(36), "ring", 500, 10);
    for aa in [FEET_AA, id(0x211), id(0x221)] {
        if let Some(Form::Addon(a)) = db.0.get_mut(&aa) {
            a.first_person = [None, None];
        }
    }
    let opts = AppearanceOptions {
        worn: Some(vec![id(0x200), id(0x210), id(0x220)]),
        first_person: true,
        ..AppearanceOptions::default()
    };
    let a = resolve_appearance_with(&db, id(0x100), 0, &opts).unwrap();
    assert_eq!(a.skeleton, FIRST_PERSON_SKELETON);
    assert_eq!(a.behavior.as_deref(), Some(FIRST_PERSON_BEHAVIOR));
    assert_eq!(
        models(&a),
        [
            "meshes/1stgauntlets_1.nif",
            "meshes/ring_1.nif",
            "meshes/1stbody_1.nif"
        ],
        "the gauntlets cover the hands; a ring without a first-person model \
         wears its third-person one, the helmet and the skin's feet are not \
         drawn"
    );
    assert!(a.parts.iter().all(|p| p.kind != PartKind::Head));
    assert_eq!(a.parts[2].hidden_slots, slot(31) | slot(33) | slot(36));
    // A female with no first-person model of her own wears the male one.
    set_npc(&mut db, |n| n.female = true);
    let a = resolve_appearance_with(&db, id(0x100), 0, &opts).unwrap();
    assert_eq!(a.skeleton, FIRST_PERSON_SKELETON);
    assert_eq!(a.parts[0].model, "meshes/1stgauntlets_1.nif");
}

// ------------------------------------------------------------ leveled spells

const SPELL_LOW: GlobalFormId = GlobalFormId(0xA01);
const SPELL_MID: GlobalFormId = GlobalFormId(0xA02);
const SPELL_HIGH: GlobalFormId = GlobalFormId(0xA03);
const PLAIN_SPELL: GlobalFormId = GlobalFormId(0xA10);
const SPELL_LIST: GlobalFormId = GlobalFormId(0xA20);

fn leveled_spells(db: &mut Db, list: GlobalFormId, flags: u8, chance_none: u8) {
    db.0.insert(
        list,
        Form::LeveledSpell(LeveledInfo {
            flags,
            chance_none,
            entries: vec![(1, SPELL_LOW), (10, SPELL_MID), (20, SPELL_HIGH)],
        }),
    );
}

fn spells_at(db: &Db) -> Vec<GlobalFormId> {
    base_stats(db, id(0x100), 7, 1).unwrap().spells
}

#[test]
fn a_leveled_spell_in_an_npcs_list_is_picked_at_the_actors_level() {
    let mut db = world();
    leveled_spells(&mut db, SPELL_LIST, 0, 0);
    set_npc(&mut db, |n| n.spells = vec![PLAIN_SPELL, SPELL_LIST]);
    for (level, spell) in [
        (1, SPELL_LOW),
        (9, SPELL_LOW),
        (10, SPELL_MID),
        (25, SPELL_HIGH),
    ] {
        db.2 = level;
        set_npc(&mut db, |n| {
            n.acbs = Some(ActorBase {
                level: 1,
                ..ActorBase::default()
            })
        });
        // A fixed-level actor ignores the level it was leveled at: its
        // own level (1) picks.
        assert_eq!(spells_at(&db), [PLAIN_SPELL, SPELL_LOW], "fixed at {level}");
        // One that scales with the player takes the level it stands for.
        set_npc(&mut db, |n| {
            n.acbs = Some(ActorBase {
                flags: crate::actor_stats::ACBS_PC_LEVEL_MULT,
                level: 1000,
                ..ActorBase::default()
            })
        });
        assert_eq!(spells_at(&db), [PLAIN_SPELL, spell], "scaled at {level}");
    }
}

#[test]
fn an_actors_scale_sets_the_level_a_leveled_spell_is_picked_at() {
    let mut db = world();
    leveled_spells(&mut db, SPELL_LIST, 0, 0);
    set_npc(&mut db, |n| {
        n.spells = vec![SPELL_LIST];
        // Half the player's level: 40 stands for 20 here.
        n.acbs = Some(ActorBase {
            flags: crate::actor_stats::ACBS_PC_LEVEL_MULT,
            level: 500,
            ..ActorBase::default()
        });
    });
    db.2 = 25;
    assert_eq!(spells_at(&db), [SPELL_MID]);
    db.2 = 40;
    assert_eq!(spells_at(&db), [SPELL_HIGH]);
}

#[test]
fn leveled_spell_flags_chance_none_all_levels_and_use_all() {
    use sky_records::lists::{LVL_FROM_ALL_LEVELS, LVL_USE_ALL};
    let mut db = world();
    set_npc(&mut db, |n| {
        n.spells = vec![SPELL_LIST];
        n.acbs = Some(ActorBase {
            flags: crate::actor_stats::ACBS_PC_LEVEL_MULT,
            level: 1000,
            ..ActorBase::default()
        });
    });
    db.2 = 12;
    // Chance none 100: nothing, and the plain list is untouched.
    leveled_spells(&mut db, SPELL_LIST, 0, 100);
    assert!(spells_at(&db).is_empty());
    // "All levels up to": any entry at or below the level.
    leveled_spells(&mut db, SPELL_LIST, LVL_FROM_ALL_LEVELS, 0);
    let seen: HashSet<_> = (0..64)
        .map(|seed| base_stats(&db, id(0x100), seed, 1).unwrap().spells[0])
        .collect();
    assert_eq!(seen, HashSet::from([SPELL_LOW, SPELL_MID]));
    // "Use all": every entry up to the level.
    leveled_spells(&mut db, SPELL_LIST, LVL_USE_ALL, 0);
    assert_eq!(spells_at(&db), [SPELL_LOW, SPELL_MID]);
    db.2 = 30;
    assert_eq!(spells_at(&db), [SPELL_LOW, SPELL_MID, SPELL_HIGH]);
}

#[test]
fn leveled_spells_nest_and_come_from_the_race_and_additions() {
    let mut db = world();
    leveled_spells(&mut db, SPELL_LIST, 0, 0);
    // A list holding itself and a nested list.
    db.0.insert(
        id(0xA21),
        Form::LeveledSpell(LeveledInfo {
            flags: 0,
            chance_none: 0,
            entries: vec![(1, id(0xA21)), (1, SPELL_LIST)],
        }),
    );
    set_npc(&mut db, |n| {
        n.spells = vec![id(0xA21)];
        n.acbs = Some(ActorBase {
            flags: crate::actor_stats::ACBS_PC_LEVEL_MULT,
            level: 1000,
            ..ActorBase::default()
        });
    });
    db.2 = 15;
    for seed in 0..16 {
        // Nothing loops; whatever is picked is a spell or nothing.
        let s = base_stats(&db, id(0x100), seed, 1).unwrap().spells;
        assert!(s.is_empty() || s == [SPELL_MID], "{s:?}");
    }
    // The race's list is leveled alike, without repeating a spell.
    if let Some(Form::Race(r)) = db.0.get_mut(&NORD) {
        r.spells = vec![SPELL_LIST, PLAIN_SPELL];
    }
    set_npc(&mut db, |n| n.spells = vec![SPELL_LIST]);
    assert_eq!(spells_at(&db), [SPELL_MID, PLAIN_SPELL]);
    // `LeveledSpell.AddForm`: an entry added to the list takes part.
    let added = |list: GlobalFormId| {
        if list == SPELL_LIST {
            vec![(14, id(0xA04))]
        } else {
            Vec::new()
        }
    };
    let s = base_stats_with(&db, id(0x100), 7, 1, &added)
        .unwrap()
        .spells;
    assert_eq!(s, [id(0xA04), PLAIN_SPELL]);
}

#[test]
fn a_hostile_spell_list_of_lists_is_cut_short() {
    use sky_records::lists::LVL_USE_ALL;
    let mut db = world();
    // 64 lists each holding the next 64 times, all "use all", empty at
    // the bottom: 64^n visits unless cut.
    for n in 0..64u64 {
        db.0.insert(
            id(0xB00 + n),
            Form::LeveledSpell(LeveledInfo {
                flags: LVL_USE_ALL,
                chance_none: 0,
                entries: vec![(1, id(0xB00 + n + 1)); 64],
            }),
        );
    }
    set_npc(&mut db, |n| n.spells = vec![id(0xB00)]);
    let s = base_stats(&db, id(0x100), 0, 1).unwrap().spells;
    assert!(s.len() <= MAX_SPELLS);
}

/// Own packages first, then the default list, then the default object's;
/// the list follows the template only with its own flag.
#[test]
fn default_lists_lie_under_the_own_packages() {
    use sky_records::actors::template_flags;
    let mut db = world();
    let race = NORD;
    let pack = |n: u64| id(0x9000 + n);
    let (mine, theirs, last) = (id(0x8001), id(0x8002), id(0x8003));
    db.0.insert(mine, Form::List(vec![pack(2), pack(1)]));
    db.0.insert(theirs, Form::List(vec![pack(3)]));
    db.0.insert(last, Form::List(vec![pack(4), pack(2), pack(4)]));
    let mut template = npc(race);
    template.packages = vec![pack(9)];
    template.default_packages = Some(theirs);
    db.0.insert(id(0x7002), Form::Npc(template));
    let mut base = npc(race);
    base.packages = vec![pack(1)];
    base.default_packages = Some(mine);
    base.template = Some(id(0x7002));
    let actor = id(0x7001);
    let stack = |db: &Db| package_stack(db, actor, 1, Some(last)).unwrap();
    db.0.insert(actor, Form::Npc(base.clone()));
    assert_eq!(stack(&db), [pack(1), pack(2), pack(4)]);
    base.template_flags = template_flags::DEF_PACK_LIST;
    db.0.insert(actor, Form::Npc(base.clone()));
    assert_eq!(stack(&db), [pack(1), pack(3), pack(4), pack(2)]);
    // No list, and one that is not there or no form list.
    base.template_flags = 0;
    for list in [None, Some(id(0xDEAD)), Some(actor)] {
        base.default_packages = list;
        db.0.insert(actor, Form::Npc(base.clone()));
        assert_eq!(stack(&db), [pack(1), pack(4), pack(2)], "{list:?}");
    }
    assert_eq!(package_stack(&db, actor, 1, None).unwrap(), [pack(1)]);
}

/// A modded list of any length costs a bounded number of packages.
#[test]
fn a_default_list_is_cut_off() {
    let mut db = world();
    let list = id(0x8001);
    let forms = (0..2000).map(|n| id(0x10_0000 + n)).collect();
    db.0.insert(list, Form::List(forms));
    db.0.insert(id(0x7001), Form::Npc(npc(NORD)));
    let stack = package_stack(&db, id(0x7001), 1, Some(list)).unwrap();
    assert_eq!(stack.len(), 512);
}

/// An ambusher's script may be on its own record although it uses its
/// template's scripts too: the runtime runs both.
#[test]
fn an_ambush_script_of_its_own_beside_use_script_keeps_an_actor_waiting() {
    use sky_esp::testutil::{group, record, sub, tes4};

    let npc = |id: u32, template: Option<u32>, script: Option<&str>| {
        let mut body = Vec::new();
        if let Some(name) = script {
            // Version 5, object format 2, one script without properties.
            let mut vmad = [5i16, 2, 1].map(i16::to_le_bytes).concat();
            vmad.extend((name.len() as u16).to_le_bytes());
            vmad.extend(name.as_bytes());
            vmad.extend([0, 0, 0]);
            body.extend(sub(b"VMAD", &vmad));
        }
        let mut acbs = [0u8; 24];
        if let Some(t) = template {
            acbs[18..20].copy_from_slice(&template_flags::SCRIPT.to_le_bytes());
            body.extend(sub(b"TPLT", &t.to_le_bytes()));
        }
        body.extend(sub(b"ACBS", &acbs));
        record(b"NPC_", 0, id, &body)
    };
    let npcs = [
        npc(1, None, None),
        npc(2, Some(1), Some("myAmbushScript")),
        npc(3, Some(1), Some("myTalkScript")),
        npc(4, Some(2), None),
    ];
    let mut plugin = tes4(1, 0, &[], None);
    plugin.extend(group(*b"NPC_", 0, &npcs.concat()));
    let world = crate::testutil::world_of(vec![("Test.esm", plugin)]).unwrap();
    let id = crate::testutil::gid;
    let waits = |base| world.waits_where_put(id(base), id(0x99));
    assert_eq!([1, 2, 3, 4].map(waits), [false, true, false, true]);
}
