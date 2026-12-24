//! The world map's movie (`map.swf`) through [`UiLayer`]. Needs
//! SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    HudState, MapEvent, MapIcon, MapSpot, PLAYER_ICON, UiAssets, UiKey, UiLayer, UiMouse,
    UiOptions, Value,
};
use sky_vfs::Vfs;

fn frames(ui: &mut UiLayer, n: usize) {
    for _ in 0..n {
        ui.update(Duration::from_millis(33), &HudState::default());
    }
}

fn get(ui: &mut UiLayer, path: &str) -> Value {
    let path = format!("_root.{path}");
    ui.map().expect("map").menu_mut().get(&path)
}

/// Open, markers, hover, click, close: each opening as the first.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_map_shows_its_markers_rolls_over_and_clicks_them() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    let mut ui = UiLayer::new(assets, None, (1280, 720), UiOptions::default());
    let icon = |name: &str, icon, undiscovered| MapIcon {
        lines: Vec::new(),
        name: name.into(),
        icon,
        undiscovered,
    };
    let spot = |x, y| MapSpot {
        shown: true,
        at: [x, y],
        rotation: 90.0,
    };
    for (round, close) in [UiKey::Tab, UiKey::Escape, UiKey::Letter('m'), UiKey::Tab]
        .into_iter()
        .enumerate()
    {
        assert!(!ui.pauses_game());
        assert!(ui.open_map(), "round {round}");
        assert!(ui.pauses_game() && ui.wants_input() && !ui.hud_drawn());
        // More than the movie makes in one call.
        let mut icons = vec![icon("Riverwood", 2, false); 1];
        icons.extend((0..23).map(|i| icon(&format!("Ruin {i}"), 7, true)));
        icons.push(icon("", PLAYER_ICON, false));
        let spots: Vec<_> = (0..icons.len())
            .map(|i| spot(0.25 + 0.02 * i as f32, 0.5))
            .collect();
        let menu = ui.map().expect("map");
        menu.set_markers(icons);
        menu.place(&spots);
        frames(&mut ui, 5);
        for i in [0, 23, 24] {
            let shown = get(&mut ui, &format!("WorldMap.Markers.{i}._visible"));
            assert_eq!(shown, Value::Bool(true), "round {round}: marker {i}");
        }
        assert_eq!(get(&mut ui, "WorldMap.Markers.24._rotation"), 90.0.into());
        // Shares of the screen, placed on the movie's stage.
        let number = |v| match v {
            Value::Number(n) => n,
            v => panic!("round {round}: {v:?}"),
        };
        let width = number(get(&mut ui, "WorldMap.MapWidth"));
        let x = number(get(&mut ui, "WorldMap.Markers.0._x"));
        assert!(width > 0.0 && (x - 0.25 * width).abs() < 1.0, "{x} {width}");

        ui.map().unwrap().select(Some(0));
        frames(&mut ui, 5);
        let title = get(&mut ui, "WorldMap.MarkerDescriptionObj.Title.text");
        assert_eq!(title, Value::String("Riverwood".into()), "round {round}");
        ui.mouse(UiMouse::Down { x: 320.0, y: 360.0 });
        ui.mouse(UiMouse::Up { x: 320.0, y: 360.0 });
        assert_eq!(ui.take_map_events(), [MapEvent::Picked(0)], "round {round}");
        // A drag is not a click.
        ui.mouse(UiMouse::Down { x: 320.0, y: 360.0 });
        ui.mouse(UiMouse::Move { x: 448.0, y: 360.0 });
        ui.mouse(UiMouse::Up { x: 448.0, y: 360.0 });
        let input = ui.map().unwrap().take_input();
        assert!((input.drag[0] - 0.1).abs() < 1e-4, "{input:?}");
        ui.map().unwrap().select(None);
        ui.key(UiKey::Enter, true);
        assert_eq!(ui.take_map_events(), [], "round {round}: nothing under");

        ui.key(close, true);
        assert_eq!(ui.take_map_events(), [MapEvent::Closed], "round {round}");
        assert!(!ui.map_open() && ui.map().is_none() && !ui.wants_input());
    }
}

/// The local map's title says the place is cleared, in brackets, and no
/// longer once the next title leaves it out.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_local_map_says_a_place_is_cleared() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    let mut ui = UiLayer::new(assets, None, (1280, 720), UiOptions::default());
    assert!(ui.open_map());
    frames(&mut ui, 5);
    assert!(ui.map().expect("map").show_local(true));
    for (cleared, shown) in [(Some("Cleared"), "(Cleared)"), (None, "")] {
        ui.map().expect("map").set_title("Embershard Mine", cleared);
        frames(&mut ui, 5);
        let text = get(&mut ui, "WorldMap.LocalMapMenu.ClearedText.text");
        assert_eq!(text, Value::String(shown.into()));
    }
}
