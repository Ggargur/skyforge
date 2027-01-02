//! The sounds the behavior graphs ask for, heard over the game's data: what
//! is asked of the mixer.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it action_sounds_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn played(r: &Headless, from: usize) -> Vec<String> {
    let out = &r.session.audio().expect("audio").out;
    (out.played.iter().skip(from))
        .map(|(_, path)| path.to_ascii_lowercase())
        .collect()
}

fn asked(r: &Headless) -> usize {
    r.session.audio().expect("audio").out.played.len()
}

/// The weapon files asked for while the player taps `key`, and a while
/// after.
fn does(r: &mut Headless, key: KeyCode) -> Vec<String> {
    let from = asked(r);
    r.tap(key);
    r.wait(150);
    let all = played(r, from);
    all.into_iter().filter(|p| p.contains("fx/wpn/")).collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_players_weapon_is_heard_in_both_views_and_not_after_a_load() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(120);
    // An iron sword, dagger, war axe, mace, greatsword and warhammer, and a
    // long bow.
    let weapons = [
        "00012EB7", "0001397E", "00013790", "00013982", "0001359D", "00013981", "0003B562",
    ];
    for weapon in weapons {
        r.console(&format!("player.additem {weapon} 1"));
        r.console(&format!("player.equipitem {weapon}"));
        r.wait(60);
        for view in 0..2 {
            let draw = does(&mut r, KeyCode::KeyR);
            // A power attack: a swing, raised on two frames.
            let swing = (weapon != "0003B562").then(|| does(&mut r, KeyCode::F6));
            let sheathe = does(&mut r, KeyCode::KeyR);
            println!("{weapon} view {view}: {draw:?} {swing:?} {sheathe:?}");
            assert_eq!(draw.len(), 1, "{weapon} view {view}: {draw:?}");
            assert_eq!(sheathe.len(), 1, "{weapon} view {view}: {sheathe:?}");
            assert_ne!(draw, sheathe);
            if let Some(swing) = swing {
                assert_eq!(swing.len(), 1, "{weapon} view {view}: {swing:?}");
                assert!(swing[0].contains("swing"), "{swing:?}");
            }
            r.tap(KeyCode::KeyF);
            r.wait(60);
        }
    }
    r.tap(KeyCode::KeyR);
    r.wait(150);
    r.quicksave();
    let from = asked(&r);
    r.quickload();
    r.wait(180);
    let again: Vec<_> = (played(&r, from).into_iter())
        .filter(|p| p.contains("fx/wpn/"))
        .collect();
    assert!(again.is_empty(), "{again:?}");
}

/// How often the graphs ask in a crowd and in a fight.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sounds_of_a_crowd_and_of_a_fight_are_counted() {
    let places = [
        Place::Spot("WhiterunWorld", Vec3::new(25669.7, -7632.93, -3237.44)),
        Place::Cell("WhiterunBanneredMare"),
        Place::Cell("EmbershardMine01"),
    ];
    for (n, place) in places.into_iter().enumerate() {
        let Some(mut r) = start(place, |_| {}) else {
            return;
        };
        r.wait(300);
        if n == 2 {
            // Beside a bandit, seen: a fight.
            r.console("player.moveto 000B6DBB");
            r.tap(KeyCode::KeyR);
        }
        let before = r.session.audio().expect("audio").stats;
        let from = asked(&r);
        let seconds = 30;
        for _ in 0..seconds * 60 {
            r.wait(1);
        }
        let now = r.session.audio().expect("audio").stats;
        let mut files = std::collections::BTreeMap::new();
        for p in played(&r, from) {
            let folder = p.rsplit_once('/').map_or(p.clone(), |x| x.0.to_owned());
            *files.entry(folder).or_insert(0) += 1;
        }
        println!(
            "place {n}: in {seconds} s asked {} heard {} footsteps {}, \
             audio {:?}/frame, worst {:?}\n{files:?}",
            now.cues_raised - before.cues_raised,
            now.cues_heard - before.cues_heard,
            now.footsteps_heard - before.footsteps_heard,
            (now.update_time - before.update_time) / (now.frames - before.frames) as u32,
            now.update_max,
        );
        // A save made mid fight: the load brings no sound of the fight
        // left behind. The bandit does draw again (the port's load starts
        // its fight over), and that draw is heard once.
        if n == 2 {
            assert!(now.cues_heard > before.cues_heard);
            r.quicksave();
            let from = asked(&r);
            r.quickload();
            r.wait(120);
            let after = played(&r, from);
            let has = |what| after.iter().filter(|p| p.contains(what)).count();
            println!("after the load: {after:?}");
            assert!(has("_draw") <= 1, "{after:?}");
            assert_eq!(has("_sheathe") + has("/swing/"), 0, "{after:?}");
        }
    }
}

/// A weapon's record names no sound of being put down: the weapons'
/// default is heard.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dropped_sword_is_heard() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.console("player.additem 00012EB7 1");
    r.wait(60);
    let from = asked(&r);
    r.session
        .drop_item(sky_loadorder::GlobalFormId(0x0001_2EB7), 1)
        .expect("dropped");
    r.wait(60);
    let heard = played(&r, from);
    assert!(
        heard
            .iter()
            .any(|p| p.contains("itm") && p.contains("down")),
        "{heard:?}"
    );
}

/// What the player made has no record of its own: an enchanted sword put
/// on sounds as its base, a brewed potion drunk as a potion.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn made_items_are_heard() {
    use sky_loadorder::GlobalFormId;
    const SWORD: GlobalFormId = GlobalFormId(0x0001_2EB7);
    const GRAND_SOUL: GlobalFormId = GlobalFormId(0x0002_E4FF);
    const WHEAT: GlobalFormId = GlobalFormId(0x0004_B0BA);
    const BLUE_FLOWER: GlobalFormId = GlobalFormId(0x0007_7E1C);
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(60);
    let weapons = r.session.world().ids_with_signature(*b"WEAP");
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    let ench = (weapons.into_iter())
        .find_map(|w| {
            rt.add_item(me, w, 1);
            let e = rt.disenchant(w);
            rt.remove_item(me, w, 1);
            e.ok().filter(|&e| rt.enchantment_fits(e, SWORD))
        })
        .expect("an enchantment for a sword");
    for item in [SWORD, GRAND_SOUL, WHEAT, BLUE_FLOWER] {
        rt.add_item(me, item, 1);
    }
    let sword = rt
        .enchant(SWORD, &[ench], GRAND_SOUL, 1.0, "")
        .expect("enchanted");
    let (potion, _) = rt.mix(&[WHEAT, BLUE_FLOWER]).expect("brewed");
    for (key, item) in [sword, potion].into_iter().enumerate() {
        assert!(rt.toggle_favorite(item));
        assert!(rt.assign_hotkey(item, key as u8));
    }
    r.wait(60);
    for (key, sound) in [(KeyCode::Digit1, "up"), (KeyCode::Digit2, "potion")] {
        let from = asked(&r);
        r.tap(key);
        r.wait(60);
        let heard = played(&r, from);
        let found = |p: &String| p.contains("itm") && p.contains(sound);
        assert!(heard.iter().any(found), "{sound}: {heard:?}");
    }
}
