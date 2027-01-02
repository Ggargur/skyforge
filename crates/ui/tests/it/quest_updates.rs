//! The HUD's quest updates, on the vanilla movie. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{HudState, MAX_WAITING, QuestUpdate, UiAssets, UiLayer, UiOptions, Value};
use sky_vfs::Vfs;

const NAME: &str = "_root.HUDMovieBaseInstance.QuestUpdateBaseInstance.AnimatedLetter_mc.QuestName";

fn layer() -> UiLayer {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiLayer::new(
        UiAssets::from_vfs(Arc::new(vfs)),
        None,
        (1280, 720),
        UiOptions::default(),
    )
}

/// Runs frames for `seconds`, and returns the sounds asked for, each with
/// the banner up when it was.
fn run(ui: &mut UiLayer, seconds: u32) -> Vec<(String, String)> {
    let mut heard = Vec::new();
    for _ in 0..seconds * 30 {
        ui.update(Duration::from_millis(33), &HudState::default());
        let sounds = ui.take_hud_sounds();
        if sounds.is_empty() {
            continue;
        }
        let name = banner(ui);
        heard.extend(sounds.into_iter().map(|s| (s, name.clone())));
    }
    heard
}

fn banner(ui: &mut UiLayer) -> String {
    match ui.hud().expect("hud").menu_mut().get(NAME) {
        Value::String(s) => s,
        _ => String::new(),
    }
}

fn started(title: &str, objective: &str) -> QuestUpdate {
    QuestUpdate {
        title: title.into(),
        status: "Started".into(),
        sound: "UIQuestNew",
        objectives: vec![(objective.into(), String::new())],
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn quests_are_announced_one_after_another() {
    let mut ui = layer();
    run(&mut ui, 1);
    ui.announce(started("First", "Do the first thing"));
    ui.announce(started("Second", "Do the second thing"));
    // A discovery waits its turn too.
    ui.discovered("Riverwood discovered");
    let heard = run(&mut ui, 60);
    assert_eq!(ui.hud().expect("hud").waiting(), 0);
    let sounds = |name: &str| {
        let of: Vec<&str> = heard
            .iter()
            .filter(|(_, banner)| banner.ends_with(name))
            .map(|(s, _)| s.as_str())
            .collect();
        of.join(" ")
    };
    // The banner and its sound, then the objective's line in and out
    // (the movie asks for those two), all before the next quest.
    assert_eq!(
        sounds("FIRST"),
        "UIQuestNew UIObjectiveNew UIObjectiveFade",
        "{heard:?}"
    );
    assert_eq!(
        sounds("SECOND"),
        "UIQuestNew UIObjectiveNew UIObjectiveFade",
        "{heard:?}"
    );
    assert!(heard.iter().all(|(_, b)| !b.is_empty()), "{heard:?}");
    assert_eq!(banner(&mut ui), "RIVERWOOD DISCOVERED");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_waits_is_bounded_and_dropped_by_a_load() {
    let mut ui = layer();
    run(&mut ui, 1);
    for i in 0..MAX_WAITING + 5 {
        ui.announce(started(&format!("Quest {i}"), "Go"));
    }
    assert_eq!(ui.hud().expect("hud").waiting(), MAX_WAITING);
    run(&mut ui, 1);
    ui.clear_announcements();
    assert_eq!(ui.hud().expect("hud").waiting(), 0);
    assert_eq!(ui.take_hud_sounds(), Vec::<String>::new());
    // The banner under way ends; nothing follows it.
    let heard = run(&mut ui, 30);
    assert_eq!(heard, [], "no line of the game left slides in");
}

/// A loading screen is drawn alone: the news of the cell just entered
/// waits for the HUD, whoever else has something to show meanwhile.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn nothing_is_announced_under_a_loading_screen() {
    let mut ui = layer();
    run(&mut ui, 1);
    ui.loading().expect("loading screen").open();
    ui.announce(started("First", "Do the first thing"));
    assert_eq!(run(&mut ui, 5), [], "seen and heard by nobody");
    ui.discovered("Riverwood discovered");
    ui.skill_increased("Sneak increased to 16", 1, 0.1, 0.2);
    assert_eq!(run(&mut ui, 5), []);
    assert_eq!(ui.hud().expect("hud").waiting(), 3);
    ui.loading().expect("loading screen").close();
    let heard = run(&mut ui, 30);
    assert_eq!(
        heard.first(),
        Some(&("UIQuestNew".into(), "STARTED: FIRST".into()))
    );
    assert_eq!(ui.hud().expect("hud").waiting(), 0);
}
