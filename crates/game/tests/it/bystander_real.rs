//! The bystander's lines over the real data: the player walks into inns,
//! shops and houses with a drawn sword, and then without clothes, and the
//! people there remark on it. He never says their lines.

use sky_game::audio::fake::FakeAudio;
use sky_game::travel::SpaceKey;
use winit::keyboard::KeyCode;

use super::common::Headless;
use super::common::real::{Place, start};

const PLACES: [&str; 5] = [
    "WhiterunDrunkenHuntsman",
    "WhiterunBanneredMare",
    "WhiterunBreezehome",
    "WhiterunBelethorsGeneralGoods",
    "WhiterunHouseBattleBorn",
];

/// Enters each place with `WIChangeLocation`'s wait over, and gives its
/// scenes and greetings time.
fn visit(r: &mut Headless, places: &[&str]) {
    for &name in places {
        r.console("set WINextChangeLoc to 0");
        r.console(&format!("coc {name}"));
        let id = r.session.world().interior_id(name).expect("the interior");
        let there = SpaceKey::Interior(id);
        r.until(name, 180, |s, _| s.space() == there && s.stands());
        r.wait(420);
    }
}

fn heard(r: &Headless, quest: &str) -> usize {
    let audio = r.session.audio().expect("audio");
    let played = audio.out.played.iter();
    played.filter(|p| p.1.contains(quest)).count()
}

fn starts() -> Option<Headless> {
    start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.audio = Some(Box::new(FakeAudio::timed));
    })
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_drawn_sword_is_remarked_on_by_those_there() {
    let Some(mut r) = starts() else { return };
    r.wait(60);
    r.console("tgm");
    // Farm clothes, so that only the sword is wrong with him.
    r.console("player.additem 1be1a 1");
    r.console("player.equipitem 1be1a");
    r.console("player.additem 12eb7 1");
    r.console("player.equipitem 12eb7");
    r.wait(60);
    r.tap(KeyCode::KeyR);
    r.wait(120);
    visit(&mut r, &PLACES);
    assert_eq!(r.session.player_lines(), 0);
    assert!(heard(&r, "wichangeloc") > 0, "nobody remarked");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn going_without_clothes_is_remarked_on_by_those_there() {
    let Some(mut r) = starts() else { return };
    // He starts with nothing on.
    r.wait(60);
    visit(&mut r, &PLACES);
    assert_eq!(r.session.player_lines(), 0);
    assert!(heard(&r, "wichangeloc") > 0, "nobody remarked");
}
