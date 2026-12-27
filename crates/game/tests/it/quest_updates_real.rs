//! Quest news over the game's data: Bleak Falls Barrow is announced on the
//! HUD, followed, and points the way. Needs SKYRIM_DATA and a GPU.

use crate::common;

use common::Headless;
use common::real::{self, Place};
use sky_loadorder::GlobalFormId;
use sky_ui::Value;

/// `MQ103` "Bleak Falls Barrow".
const QUEST: GlobalFormId = GlobalFormId(0xD0800);
const UPDATES: &str = "_root.HUDMovieBaseInstance.QuestUpdateBaseInstance";

/// The banner's text and the first objective line's, as the movie has them.
fn shown(r: &mut Headless) -> (String, String) {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    let mut read = |path: String| match hud.menu_mut().get(&path) {
        Value::String(s) => s,
        _ => String::new(),
    };
    let banner = read(format!("{UPDATES}.AnimatedLetter_mc.QuestName"));
    let line = (0..8)
        .map(|i| {
            read(format!(
                "{UPDATES}.objective{i}.ObjectiveTextFieldInstance.TextFieldInstance.text"
            ))
        })
        .find(|t| !t.is_empty());
    (banner, line.unwrap_or_default())
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn bleak_falls_barrow_is_announced_and_followed() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |c| c.ui.on = true)
    else {
        return;
    };
    r.until("the string tables", 120, |s, _| !s.names_pending());
    r.wait(30);
    let before: Vec<_> = r
        .session
        .runtime()
        .expect("scripts")
        .running_quests()
        .into_iter()
        .filter(|&q| {
            r.session
                .runtime()
                .and_then(|rt| rt.quest(q))
                .is_some_and(|s| s.active)
        })
        .collect();
    eprintln!("active before: {before:?}");
    r.console("setstage MQ103 10");
    let mut seen: Vec<(String, String)> = Vec::new();
    for _ in 0..600 {
        r.wait(1);
        let now = shown(&mut r);
        if seen.last() != Some(&now) {
            eprintln!("{now:?}");
            seen.push(now);
        }
    }
    let banner = "STARTED: BLEAK FALLS BARROW";
    assert!(
        seen.iter().any(|(b, l)| b == banner && !l.is_empty()),
        "{seen:?}"
    );
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.quest(QUEST).expect("quest").active, "followed");
    assert!(!rt.quest_targets().is_empty(), "points the way");
    r.console("setstage MQ103 50");
    let mut done = false;
    for _ in 0..600 {
        r.wait(1);
        let now = shown(&mut r);
        if seen.last() != Some(&now) {
            eprintln!("{now:?}");
            seen.push(now.clone());
        }
        done |= now.1.starts_with("Completed: ");
    }
    assert!(done, "the objective is said completed: {:?}", shown(&mut r));
}

/// The way out of Helgen: `MQ102` stage 10 completes `MQ101` and then
/// shows its own objective, so it is the one followed.
#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_quest_after_helgen_takes_over_from_unbound() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |c| c.ui.on = true)
    else {
        return;
    };
    r.until("the string tables", 120, |s, _| !s.names_pending());
    r.wait(30);
    let mut banners: Vec<String> = Vec::new();
    let mut play = |r: &mut Headless, line: &str, frames: usize| {
        r.console(line);
        for _ in 0..frames {
            r.wait(1);
            let now = shown(r).0;
            if !now.is_empty() && banners.last() != Some(&now) {
                eprintln!("{now:?}");
                banners.push(now);
            }
        }
    };
    play(&mut r, "setstage MQ101 160", 300);
    let followed = |r: &Headless, id| {
        let rt = r.session.runtime().expect("scripts");
        rt.quest(GlobalFormId(id)).expect("quest").active
    };
    assert!(followed(&r, 0x3372B), "Unbound, the first");
    play(&mut r, "setstage MQ102 10", 900);
    assert!(followed(&r, 0x4E50D), "Before the Storm: {banners:?}");
    assert!(
        banners.contains(&"COMPLETED: UNBOUND".to_owned()),
        "{banners:?}"
    );
    assert!(
        banners.contains(&"STARTED: BEFORE THE STORM".to_owned()),
        "{banners:?}"
    );
}
