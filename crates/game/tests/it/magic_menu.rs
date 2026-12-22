//! What the magic menu equips and unlocks ([`sky_game::magic_menu`]) over
//! synthetic records: hands, the voice slot, weapons put away, dragon
//! souls, and what a save keeps.

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::boot::GameLog;
use sky_game::combat::Combat;
use sky_game::inventory::{equip, equip_left};
use sky_game::item_menus::hold_scroll;
use sky_game::magic_menu::{self, MagicTexts, Refused};
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_ui::{EquipMark, MagicCard, MagicSection};
use sky_world::World;
use sky_world::magic_fixture as mx;
use sky_world::testutil::{doors_plugin, world_of};

const SWORD: u32 = 0x800;
const GREATSWORD: u32 = 0x801;
const BOTH_HANDS: u32 = 0x900;
const LEFT_HAND: u32 = 0x901;
/// A master spell, held in both hands.
const BLIZZARD: u32 = 0x1900;
/// A spell the left hand only takes.
const LEFT_ONLY: u32 = 0x1901;
/// A lesser power.
const POWER: u32 = 0x1902;
/// A spell of a mod with no school and no name.
const NO_SCHOOL: u32 = 0x1903;

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn weap(id: u32, edid: &str, anim: u8) -> Vec<u8> {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(9.0f32.to_le_bytes());
    data.extend(7u16.to_le_bytes());
    let mut dnam = vec![0u8; 100];
    dnam[0] = anim;
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &data),
        sub(b"DNAM", &dnam),
    ]
    .concat();
    record(b"WEAP", 0, id, &body)
}

/// A spell of `kind` (`SPIT`) in the `EQUP` `slot` (0 none).
fn spell(id: u32, edid: &str, kind: u32, slot: u32, effect: u32) -> Vec<u8> {
    let mut spit = Vec::new();
    for x in [0u32, 0, kind] {
        spit.extend(x.to_le_bytes());
    }
    spit.extend(0.0f32.to_le_bytes());
    spit.extend(1u32.to_le_bytes());
    spit.extend(2u32.to_le_bytes());
    spit.extend([0u8; 12]);
    let mut body = sub(b"EDID", &zstr(edid));
    if slot != 0 {
        body.extend(sub(b"ETYP", &slot.to_le_bytes()));
    }
    body.extend(sub(b"SPIT", &spit));
    body.extend(mx::effect(effect, 10.0, 0, 0, &[]));
    record(b"SPEL", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &[], None);
    f.extend(mx::magic_groups(None));
    let equp = |id, edid: &str| record(b"EQUP", 0, id, &sub(b"EDID", &zstr(edid)));
    f.extend(group(
        *b"EQUP",
        0,
        &[equp(BOTH_HANDS, "BothHands"), equp(LEFT_HAND, "LeftHand")].concat(),
    ));
    f.extend(group(
        *b"WEAP",
        0,
        &[
            weap(SWORD, "IronSword", 1),
            weap(GREATSWORD, "Greatsword", 5),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &[
            spell(BLIZZARD, "Blizzard", 0, BOTH_HANDS, mx::FIRE_EFFECT),
            spell(LEFT_ONLY, "LeftOnly", 0, LEFT_HAND, mx::FIRE_EFFECT),
            spell(POWER, "Power", 3, 0, mx::HEAL_EFFECT),
            spell(NO_SCHOOL, "NoSchool", 0, 0, mx::SCRIPT_EFFECT),
        ]
        .concat(),
    ));
    f
}

fn world() -> Arc<World<'static>> {
    world_of(vec![("Doors.esm", doors_plugin()), ("Magic.esp", plugin())]).expect("world")
}

fn runtime(world: &Arc<World<'static>>) -> Runtime {
    let mut rt = Runtime::new(
        Arc::clone(world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    rt
}

fn knowing(spells: &[u32]) -> (Arc<World<'static>>, Runtime) {
    let w = world();
    let mut rt = runtime(&w);
    let me = rt.player();
    for &s in spells {
        rt.add_spell(me, id(s));
    }
    (w, rt)
}

fn choose(rt: &mut Runtime, w: &World<'_>, spell: u32, left: bool) -> Result<(), Refused> {
    magic_menu::choose(rt, w, id(spell).0, left)
}

fn hands(rt: &Runtime) -> [Option<GlobalFormId>; 2] {
    let me = rt.player();
    [HAND_LEFT, HAND_RIGHT].map(|h| rt.equipped_spell(me, h))
}

/// What the game does when the gear changes.
fn put_away(db: &World<'static>, rt: &mut Runtime) {
    Combat::new(Default::default()).sync_player(db, rt);
}

#[test]
fn a_spell_goes_in_the_hand_chosen_and_choosing_it_again_empties_it() {
    let (w, mut rt) = knowing(&[mx::FLAMES, mx::HEALING]);
    choose(&mut rt, &w, mx::FLAMES, false).expect("right");
    assert_eq!(hands(&rt), [None, Some(id(mx::FLAMES))]);
    choose(&mut rt, &w, mx::HEALING, true).expect("left");
    assert_eq!(hands(&rt), [Some(id(mx::HEALING)), Some(id(mx::FLAMES))]);
    // The same spell in both hands.
    choose(&mut rt, &w, mx::FLAMES, true).expect("left");
    assert_eq!(hands(&rt), [Some(id(mx::FLAMES)); 2]);
    choose(&mut rt, &w, mx::FLAMES, false).expect("off");
    assert_eq!(hands(&rt), [Some(id(mx::FLAMES)), None]);
}

#[test]
fn the_hands_of_the_record_win_over_the_click() {
    let (w, mut rt) = knowing(&[BLIZZARD, LEFT_ONLY, mx::FLAMES]);
    choose(&mut rt, &w, LEFT_ONLY, false).expect("left only");
    assert_eq!(hands(&rt), [Some(id(LEFT_ONLY)), None]);
    choose(&mut rt, &w, BLIZZARD, false).expect("both");
    assert_eq!(hands(&rt), [Some(id(BLIZZARD)); 2]);
    // One hand given to another spell lets go of the master spell.
    choose(&mut rt, &w, mx::FLAMES, true).expect("left");
    assert_eq!(hands(&rt), [Some(id(mx::FLAMES)), None]);
    choose(&mut rt, &w, BLIZZARD, true).expect("both");
    choose(&mut rt, &w, BLIZZARD, true).expect("off");
    assert_eq!(hands(&rt), [None, None]);
}

#[test]
fn a_spell_puts_the_weapon_of_its_hand_away_and_a_weapon_puts_the_spell_away() {
    let (w, mut rt) = knowing(&[mx::FLAMES, mx::HEALING, BLIZZARD]);
    let me = rt.player();
    rt.add_item(me, id(SWORD), 2);
    rt.add_item(me, id(GREATSWORD), 1);
    let db: &World<'static> = &w;
    equip(db, &mut rt, me, id(SWORD)).unwrap();
    equip_left(db, &mut rt, me, id(SWORD)).unwrap();
    choose(&mut rt, &w, mx::FLAMES, true).expect("left");
    assert_eq!(
        rt.hands_of(me),
        [None, Some(id(SWORD))],
        "the right keeps it"
    );
    choose(&mut rt, &w, mx::HEALING, false).expect("right");
    assert_eq!(rt.hands_of(me), [None, None]);
    assert!(rt.inventory(me).equipped.is_empty());
    // A two-handed weapon goes for one hand's spell.
    equip(db, &mut rt, me, id(GREATSWORD)).unwrap();
    put_away(db, &mut rt);
    assert_eq!(hands(&rt), [None, None], "the weapon takes both hands");
    choose(&mut rt, &w, mx::FLAMES, true).expect("left");
    assert!(rt.inventory(me).equipped.is_empty());
    // A one-handed weapon leaves the left hand's spell, unless it was one
    // of both hands.
    equip(db, &mut rt, me, id(SWORD)).unwrap();
    put_away(db, &mut rt);
    assert_eq!(hands(&rt), [Some(id(mx::FLAMES)), None]);
    sky_game::inventory::unequip(&mut rt, me, id(SWORD));
    choose(&mut rt, &w, BLIZZARD, false).expect("both");
    equip(db, &mut rt, me, id(SWORD)).unwrap();
    put_away(db, &mut rt);
    assert_eq!(hands(&rt), [None, None]);
}

#[test]
fn powers_and_shouts_go_in_the_voice_slot_and_what_cannot_be_is_refused() {
    let (w, mut rt) = knowing(&[POWER, mx::FROST_ABILITY]);
    let me = rt.player();
    let uf = mx::UNRELENTING_FORCE;
    rt.add_shout(me, id(uf));
    // No word unlocked.
    rt.teach_word(id(mx::WORD_FUS));
    assert_eq!(choose(&mut rt, &w, uf, false), Err(Refused::CantEquip));
    assert_eq!(rt.equipped_shout(me), None);
    rt.unlock_word(id(mx::WORD_FUS));
    choose(&mut rt, &w, uf, false).expect("shout");
    assert_eq!(rt.equipped_shout(me), Some(id(uf)));
    choose(&mut rt, &w, POWER, false).expect("power");
    assert_eq!(rt.voice_power(me), Some(id(POWER)));
    assert_eq!(hands(&rt), [None, None]);
    // An ability, a spell it does not know, nothing at all.
    for s in [mx::FROST_ABILITY, mx::FLAMES, 0xDEAD] {
        assert_eq!(choose(&mut rt, &w, s, false), Err(Refused::CantEquip));
    }
}

#[test]
fn a_word_is_unlocked_with_a_dragon_soul_in_the_order_it_was_learned() {
    let (_, mut rt) = knowing(&[]);
    let me = rt.player();
    let uf = id(mx::UNRELENTING_FORCE);
    rt.add_shout(me, uf);
    rt.teach_word(id(mx::WORD_FUS));
    rt.teach_word(id(mx::WORD_RO));
    assert!(!magic_menu::unlock(&mut rt, uf.0), "no soul");
    assert!(!rt.is_word_unlocked(id(mx::WORD_FUS)));
    rt.mod_actor_value(me, "DragonSouls", 1.0);
    assert!(magic_menu::unlock(&mut rt, uf.0));
    assert!(rt.is_word_unlocked(id(mx::WORD_FUS)));
    assert_eq!(rt.actor_value(me, "DragonSouls"), Some(0.0));
    assert!(!magic_menu::unlock(&mut rt, uf.0), "spent");
    rt.mod_actor_value(me, "DragonSouls", 2.0);
    assert!(magic_menu::unlock(&mut rt, uf.0));
    // Dah is not learned.
    assert!(!magic_menu::unlock(&mut rt, uf.0));
    assert_eq!(rt.actor_value(me, "DragonSouls"), Some(1.0));
}

#[test]
fn what_is_equipped_is_there_after_a_save_and_a_load() {
    let (w, mut rt) = knowing(&[mx::FLAMES, POWER, BLIZZARD]);
    let me = rt.player();
    choose(&mut rt, &w, BLIZZARD, false).expect("both");
    choose(&mut rt, &w, POWER, false).expect("power");
    let snap = rt.snapshot();
    let mut copy = runtime(&w);
    copy.restore(&snap);
    assert_eq!(hands(&copy), [Some(id(BLIZZARD)); 2]);
    assert_eq!(copy.voice_power(me), Some(id(POWER)));
}

#[test]
fn the_list_shows_spells_powers_and_shouts_with_their_marks() {
    let (w, mut rt) = knowing(&[
        mx::FLAMES,
        mx::FAST_HEALING,
        mx::FROST_ABILITY,
        POWER,
        NO_SCHOOL,
    ]);
    let me = rt.player();
    rt.add_shout(me, id(mx::UNRELENTING_FORCE));
    choose(&mut rt, &w, mx::FLAMES, true).expect("left");
    choose(&mut rt, &w, POWER, false).expect("power");
    let texts = MagicTexts::default();
    let list = magic_menu::entries(&mut rt, &w, None, &texts);
    let find = |local: u32| list.iter().find(|e| e.id == id(local).0);
    let flames = find(mx::FLAMES).expect("flames");
    assert_eq!(flames.mark, EquipMark::Left);
    assert_eq!(
        flames.section,
        MagicSection::Spell(Some(sky_ui::magic_section::DESTRUCTION))
    );
    let cost = rt.spell_cost(me, &rt.magic_item(id(mx::FLAMES)).unwrap());
    assert!(
        matches!(&flames.card, MagicCard::Spell { cost: c, concentration: true, level, .. }
            if *c == cost && level == "Novice"),
        "{:?}",
        flames.card
    );
    assert!(matches!(
        find(mx::FAST_HEALING).expect("heal").card,
        MagicCard::Spell {
            concentration: false,
            ..
        }
    ));
    // Without a school or a name: a blank line under "All", with its cost.
    let odd = find(NO_SCHOOL).expect("the mod's");
    assert_eq!(odd.name, "");
    assert_eq!(odd.section, MagicSection::Spell(None));
    assert!(matches!(odd.card, MagicCard::Plain { .. }));
    let power = find(POWER).expect("power");
    assert_eq!(
        (power.section, power.mark),
        (MagicSection::Power, EquipMark::Voice)
    );
    // An ability is no line; a shout with no learned word is none yet.
    assert!(find(mx::FROST_ABILITY).is_none());
    assert!(find(mx::UNRELENTING_FORCE).is_none());
    rt.teach_word(id(mx::WORD_FUS));
    let list = magic_menu::entries(&mut rt, &w, None, &texts);
    let shout = list
        .iter()
        .find(|e| e.id == id(mx::UNRELENTING_FORCE).0)
        .expect("shout");
    let MagicCard::Shout {
        words, unlockable, ..
    } = &shout.card
    else {
        panic!("{:?}", shout.card);
    };
    assert!(words[0].as_ref().is_some_and(|w| !w.unlocked));
    assert!(words[1].is_none());
    assert!(unlockable);
}

#[test]
fn a_player_with_no_spells_lists_none() {
    let (w, mut rt) = knowing(&[]);
    let list = magic_menu::entries(&mut rt, &w, None, &MagicTexts::default());
    assert!(
        list.iter().all(|e| e.section == MagicSection::Effect),
        "{list:?}"
    );
    assert_eq!(
        choose(&mut rt, &w, mx::FLAMES, false),
        Err(Refused::CantEquip)
    );
}

#[test]
fn a_scroll_takes_the_spell_of_both_hands_out_of_both() {
    let (w, mut rt) = knowing(&[BLIZZARD]);
    let me = rt.player();
    let scroll = id(mx::FIREBALL_SCROLL);
    rt.add_item(me, scroll, 1);
    choose(&mut rt, &w, BLIZZARD, false).expect("both");
    hold_scroll(&w, &mut rt, scroll);
    assert_eq!(hands(&rt), [None, Some(scroll)]);
    hold_scroll(&w, &mut rt, scroll);
    assert_eq!(hands(&rt), [None, None]);
}

#[test]
fn a_scripts_equip_keeps_a_spell_of_both_hands_whole() {
    let (_, mut rt) = knowing(&[BLIZZARD, mx::FLAMES]);
    let me = rt.player();
    assert!(rt.equip_spell_by_slot(me, HAND_RIGHT, id(BLIZZARD)));
    assert_eq!(hands(&rt), [Some(id(BLIZZARD)); 2]);
    assert!(rt.equip_spell_by_slot(me, HAND_RIGHT, id(mx::FLAMES)));
    assert_eq!(hands(&rt), [None, Some(id(mx::FLAMES))]);
    // Not a spell: nothing changes.
    assert!(!rt.equip_spell_by_slot(me, HAND_RIGHT, id(SWORD)));
    assert_eq!(hands(&rt), [None, Some(id(mx::FLAMES))]);
}
