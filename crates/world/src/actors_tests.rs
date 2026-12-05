//! Appearance rules over an in-memory record set.

use std::collections::HashMap;

use super::*;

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
struct Db(HashMap<GlobalFormId, Form>);

impl ActorRecords for Db {
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        self.0.get(&id).cloned()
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
        weight_slider: [true, false],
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
            }),
        );
    }
    db.0.insert(
        SKIN,
        Form::Armor(ArmorInfo {
            slots: slot(32) | slot(33) | slot(37),
            addons: vec![BODY_AA, HANDS_AA, FEET_AA],
        }),
    );
    db.0.insert(BODY_AA, addon(slot(32), DEFAULT_RACE, "body"));
    db.0.insert(HANDS_AA, addon(slot(33), DEFAULT_RACE, "hands"));
    db.0.insert(FEET_AA, addon(slot(37), DEFAULT_RACE, "feet"));
    let mut n = npc(NORD);
    n.facegen = Some("meshes/head100.nif".into());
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
        }),
    );
    db.0.insert(id(0x201), addon(slot(32), NORD, "cuirass"));
    db.0.insert(
        helmet,
        Form::Armor(ArmorInfo {
            slots: slot(31),
            addons: vec![id(0x211)],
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
        a.parts[4].hidden_slots, worn,
        "head: hair hidden by the helmet"
    );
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
    };
    db.0.insert(id(0x400), Form::Armor(boots.clone()));
    db.0.insert(id(0x401), addon(slot(37), DEFAULT_RACE, "boots_default"));
    let mut nord = AddonInfo {
        slots: slot(37),
        race: Some(IMPERIAL),
        additional_races: vec![NORD],
        models: [Some("meshes/boots_nord.nif".into()), None],
        weight_slider: [false; 2],
    };
    db.0.insert(id(0x402), Form::Addon(nord.clone()));
    let picked = fitting_addons(&db, &boots, NORD, Some(DEFAULT_RACE));
    assert_eq!(picked.len(), 1, "an exact race match wins");
    assert_eq!(picked[0].0, id(0x402));

    nord.additional_races.clear();
    db.0.insert(id(0x402), Form::Addon(nord));
    let picked = fitting_addons(&db, &boots, NORD, Some(DEFAULT_RACE));
    assert_eq!(picked.len(), 1, "falls back to the armor race");
    assert_eq!(picked[0].0, id(0x401));
    assert!(fitting_addons(&db, &boots, NORD, None).is_empty());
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
    child.facegen = Some("meshes/head500.nif".into());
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
    other.facegen = Some("meshes/head101.nif".into());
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
    assert_eq!(pick_leveled(&high, 3), Some(id(2)));
    // Only the highest qualifying level, unless "from all levels".
    let mixed = list(0, vec![(0, id(1)), (1, id(2))]);
    for s in 0..16 {
        assert_eq!(pick_leveled(&mixed, s), Some(id(2)));
    }
    let all = list(
        sky_records::lists::LVL_FROM_ALL_LEVELS,
        vec![(0, id(1)), (1, id(2))],
    );
    let picks: HashSet<_> = (0..32).filter_map(|s| pick_leveled(&all, s)).collect();
    assert_eq!(picks.len(), 2);
    assert_eq!(pick_leveled(&list(0, Vec::new()), 1), None);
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

#[test]
fn outfit_leveled_items_honour_chance_none_by_seed() {
    let mut db = world();
    db.0.insert(
        id(0x210),
        Form::Armor(ArmorInfo {
            slots: slot(31),
            addons: vec![id(0x211)],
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
fn humans_loop_their_project_idle_and_creatures_keep_the_rest_pose() {
    let m = idle_animation(
        "meshes/actors/character/character assets/skeleton.nif",
        false,
    )
    .unwrap();
    assert_eq!(
        m.skeleton,
        "meshes/actors/character/character assets/skeleton.hkx"
    );
    assert_eq!(
        m.idle,
        "meshes/actors/character/animations/male/mt_idle.hkx"
    );
    let f = idle_animation(
        "meshes/actors/character/character assets female/skeleton_female.nif",
        true,
    )
    .unwrap();
    assert_eq!(
        f.skeleton,
        "meshes/actors/character/character assets female/skeleton_female.hkx"
    );
    assert_eq!(
        f.idle,
        "meshes/actors/character/animations/female/mt_idle.hkx"
    );
    // Beast races share the human project.
    let b = idle_animation(
        "meshes/actors/character/character assets/skeletonbeast.nif",
        false,
    );
    assert_eq!(b, Some(m));
    assert_eq!(
        idle_animation("meshes/actors/draugr/character assets/skeleton.nif", false),
        None
    );
}
