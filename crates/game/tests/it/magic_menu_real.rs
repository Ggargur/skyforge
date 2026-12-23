//! The magic menu's lists ([`sky_game::magic_menu`]) on the game's own
//! records. Needs SKYRIM_DATA.

use std::sync::Arc;

use sky_game::boot::GameLog;
use sky_game::favorites;
use sky_game::item_menus::{ItemsContext, ItemsView};
use sky_game::magic_menu::{self, MagicTexts};
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_ui::{EquipMark, MagicCard, MagicEntry, MagicSection, magic_section};
use sky_vfs::Vfs;
use sky_world::World;

/// `Skyrim.esm`'s Unrelenting Force.
const UNRELENTING_FORCE: u64 = 0x13E07;

fn find<'a>(entries: &'a [MagicEntry], name: &str) -> &'a MagicEntry {
    entries.iter().find(|e| e.name == name).unwrap_or_else(|| {
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        panic!("no {name}: {names:?}")
    })
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_new_characters_magic_is_listed_and_equipped_from_the_games_records() {
    let dir = std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA");
    let world = Arc::new(
        World::open(
            &dir,
            &[
                "Skyrim.esm",
                "Update.esm",
                "Dawnguard.esm",
                "HearthFires.esm",
                "Dragonborn.esm",
            ],
        )
        .expect("world"),
    );
    let vfs = Vfs::builder()
        .archive(format!("{dir}/Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let (names, _) = Names::load(&world, &vfs, "english");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let me = rt.player();
    // The abilities are on from the start, before any menu: the Nord's
    // resistance to frost, and no armor from the Guild sets worn by nobody
    // (`WornApparelHasKeywordCount == 4`).
    assert_eq!(rt.actor_value(me, "FrostResist"), Some(50.0));
    assert_eq!(rt.actor_value(me, "DamageResist"), Some(0.0));
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.actor_value(me, "FrostResist"), Some(50.0), "once");
    assert_eq!(rt.actor_value(me, "DamageResist"), Some(0.0));
    let texts = MagicTexts::read(&world, Some(&names));
    eprintln!("{texts:?}");
    assert!(!texts.cant_equip.is_empty() && !texts.no_soul.is_empty());

    let shout = GlobalFormId(UNRELENTING_FORCE);
    assert!(rt.add_shout(me, shout));
    let words: Vec<GlobalFormId> = rt
        .shout_def(shout)
        .expect("shout")
        .words
        .iter()
        .filter_map(|w| w.word)
        .collect();
    rt.teach_word(words[0]);
    rt.teach_word(words[1]);
    rt.unlock_word(words[0]);
    rt.mod_actor_value(me, "dragonsouls", 1.0);

    let list = |rt: &mut Runtime| magic_menu::entries(rt, &world, Some(&names), &texts);
    let entries = list(&mut rt);
    for e in &entries {
        eprintln!("{e:?}");
    }
    let flames = find(&entries, "Flames");
    assert_eq!(
        flames.section,
        MagicSection::Spell(Some(magic_section::DESTRUCTION))
    );
    let MagicCard::Spell {
        cost,
        concentration,
        level,
        school,
        ..
    } = &flames.card
    else {
        panic!("{:?}", flames.card)
    };
    assert!(*concentration && *cost > 0.0);
    assert_eq!(level, "Novice");
    assert_eq!(school, "Destruction");
    // The magnitude is filled in.
    assert!(flames.description.contains('8'), "{}", flames.description);
    assert!(!flames.description.contains('<'));
    assert_eq!(
        find(&entries, "Healing").section,
        MagicSection::Spell(Some(magic_section::RESTORATION))
    );

    let force = find(&entries, "Unrelenting Force");
    assert!(
        force.description.starts_with("Your Voice is raw power"),
        "{}",
        force.description
    );
    let MagicCard::Shout {
        words: shown,
        recovery,
        unlockable,
        souls,
    } = &force.card
    else {
        panic!("{:?}", force.card)
    };
    let shown: Vec<(&str, bool)> = shown
        .iter()
        .flatten()
        .map(|w| (w.translation.as_str(), w.unlocked))
        .collect();
    assert_eq!(shown, [("Force", true), ("Balance", false)]);
    assert!(*recovery > 0.0 && *unlockable);
    assert!(souls.starts_with('1'), "{souls}");

    // The second word takes the soul.
    assert!(magic_menu::unlock(&mut rt, UNRELENTING_FORCE));
    assert!(rt.is_word_unlocked(words[1]));
    assert!(!magic_menu::unlock(&mut rt, UNRELENTING_FORCE));

    // Flames to the left hand, Healing to the right, the shout to the
    // voice.
    let (flames, healing) = (flames.id, find(&entries, "Healing").id);
    magic_menu::choose(&mut rt, &world, flames, true).expect("left");
    magic_menu::choose(&mut rt, &world, healing, false).expect("right");
    magic_menu::choose(&mut rt, &world, UNRELENTING_FORCE, false).expect("voice");
    assert_eq!(rt.equipped_spell(me, HAND_LEFT), Some(GlobalFormId(flames)));
    assert_eq!(
        rt.equipped_spell(me, HAND_RIGHT),
        Some(GlobalFormId(healing))
    );
    let entries = list(&mut rt);
    assert_eq!(find(&entries, "Flames").mark, EquipMark::Left);
    assert_eq!(find(&entries, "Healing").mark, EquipMark::Right);
    assert_eq!(find(&entries, "Unrelenting Force").mark, EquipMark::Voice);

    // Favourites of the three: listed with their marks, and a hotkey's
    // press takes each out and puts it back.
    let force = GlobalFormId(UNRELENTING_FORCE);
    let flames = GlobalFormId(flames);
    for (form, key) in [(flames, 0), (force, 1)] {
        assert!(!rt.is_favorite(form));
        rt.toggle_favorite(form);
        assert!(rt.assign_hotkey(form, key));
    }
    assert!(
        list(&mut rt)
            .iter()
            .any(|e| e.favorite && e.name == "Flames")
    );
    let mut view = ItemsView::default();
    let nobody = |_: &Runtime| Vec::new();
    let mut cx = ItemsContext {
        rt: &mut rt,
        world: &world,
        names: Some(&names),
        witnesses: &nobody,
    };
    let listed = favorites::entries(&mut view, &world, Some(&names), cx.rt);
    assert_eq!(
        listed
            .iter()
            .map(|e| (e.name.as_str(), e.mark, e.hotkey))
            .collect::<Vec<_>>(),
        [
            ("Flames", EquipMark::Left, Some(0)),
            ("Unrelenting Force", EquipMark::Voice, Some(1)),
        ]
    );
    view.hotkey(&mut cx, None, 0);
    assert_eq!(cx.rt.equipped_spell(me, HAND_LEFT), None);
    view.hotkey(&mut cx, None, 0);
    assert_eq!(cx.rt.equipped_spell(me, HAND_RIGHT), Some(flames));
    view.hotkey(&mut cx, None, 1);
    assert_eq!(cx.rt.equipped_shout(me), None);
    view.hotkey(&mut cx, None, 1);
    assert_eq!(cx.rt.equipped_shout(me), Some(force));
}

/// The Nord's Battle Cry is a greater power and Night Eye a lesser one by
/// their records, and the refusal has its text.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_games_greater_powers_are_once_a_day_and_its_lesser_ones_are_not() {
    let dir = std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA");
    let world = Arc::new(World::open(&dir, &["Skyrim.esm"]).expect("world"));
    let vfs = Vfs::builder()
        .archive(format!("{dir}/Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let (names, _) = Names::load(&world, &vfs, "english");
    let log = GameLog::new(None).expect("log");
    let mut rt = Runtime::new(Arc::clone(&world), MemorySource::default(), log);
    let power = |edid: &str| {
        world
            .ids_with_signature(*b"SPEL")
            .into_iter()
            .find(|&id| world.edid_of(id).is_some_and(|e| e == edid))
            .unwrap_or_else(|| panic!("no {edid}"))
    };
    for (edid, ready) in [
        ("PowerNordBattleCry", false),
        ("PowerKhajiitNightEye", true),
    ] {
        let id = power(edid);
        rt.use_power(id);
        assert_eq!(rt.power_ready(id), ready, "{edid}");
    }
    let said = names.setting_texts(&world, &["sMagicCastPowerUsed"]).pop();
    assert!(said.flatten().is_some_and(|t| !t.is_empty()));
}

/// The spell card counts the perks as the cast does, a used greater power
/// is marked, and an effect without a text shows its ability's.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_card_counts_the_perks_and_a_used_power_is_marked() {
    let dir = std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA");
    let masters = [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ];
    let world = Arc::new(World::open(&dir, &masters).expect("world"));
    let vfs = Vfs::builder()
        .archive(format!("{dir}/Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let (names, _) = Names::load(&world, &vfs, "english");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let me = rt.player();
    let texts = MagicTexts::read(&world, Some(&names));
    let cry = rt.find_magic_item("PowerNordBattleCry").expect("SPEL");
    let flames = rt.find_magic_item("Flames").expect("SPEL");
    rt.add_spell(me, flames.id);
    rt.add_spell(me, cry.id);
    let card = |rt: &mut Runtime, id: GlobalFormId| {
        let all = magic_menu::entries(rt, &world, Some(&names), &texts);
        all.into_iter().find(|e| e.id == id.0).expect("listed")
    };
    let plain = card(&mut rt, flames.id).description;
    assert!(plain.contains(" 8 "), "{plain}");
    assert_eq!(card(&mut rt, cry.id).card, MagicCard::Power);
    // Augmented Flames: a quarter more, the text and the cast alike.
    let perk = rt.find_perk("AugmentedFlames").expect("Augmented Flames");
    rt.add_perk(me, perk);
    let perked = card(&mut rt, flames.id).description;
    assert!(perked.contains(" 10 "), "{perked}");
    assert_eq!(rt.shown_effects(me, &flames)[0].magnitude, 10.0);
    rt.use_power(cry.id);
    assert_eq!(card(&mut rt, cry.id).card, MagicCard::SpentPower);
    let effects: Vec<MagicEntry> = magic_menu::entries(&mut rt, &world, Some(&names), &texts)
        .into_iter()
        .filter(|e| e.section == MagicSection::Effect)
        .collect();
    let resist = find(&effects, "Resist Frost");
    assert!(!resist.description.is_empty(), "{resist:?}");
}
