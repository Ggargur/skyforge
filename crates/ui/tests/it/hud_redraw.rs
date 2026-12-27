//! The HUD's picture is drawn again only when something in it changed, and
//! is never an old one (issue #602), on the vanilla movie. Needs
//! SKYRIM_DATA; the last test needs a GPU too.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    CompassMarker, CrosshairTarget, Hud, HudState, Menu, StealthHud, SurvivalHud, UiAssets, UiGpu,
    UiLayer, UiOptions,
};
use sky_vfs::Vfs;

const SIZE: (u32, u32) = (1280, 720);

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
}

/// The layer's frames at 60 a second, drawn as the game draws them.
fn frames(ui: &mut UiLayer, state: &HudState, n: usize) {
    for _ in 0..n {
        ui.update(Duration::from_millis(16), state);
        ui.hud().expect("hud").menu_mut().render();
    }
}

fn drawn(ui: &mut UiLayer) -> u64 {
    let hud = ui.hud().expect("hud");
    hud.menu_mut().pictures_drawn().expect("counted")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hud_is_drawn_again_only_when_something_in_it_changed() {
    let mut ui = UiLayer::new(assets(), None, SIZE, UiOptions::default());
    let mut state = HudState::default();
    // The load's animations, and the help and subtitle fields, settle.
    frames(&mut ui, &state, 600);
    let still = drawn(&mut ui);
    frames(&mut ui, &state, 600);
    assert_eq!(drawn(&mut ui), still, "nothing changed");

    type Change = fn(&mut UiLayer, &mut HudState);
    let steps: [(&str, Change); 8] = [
        ("health", |_, s| s.health = 0.5),
        ("heading", |_, s| s.heading = 90.0),
        ("crosshair", |_, s| {
            s.crosshair = Some(CrosshairTarget {
                text: "Open".into(),
            });
        }),
        // The prompt keeps the picture moving for as long as it shows.
        ("crosshair gone", |_, s| s.crosshair = None),
        ("survival", |_, s| {
            s.survival = Some(SurvivalHud {
                cold: 30.0,
                hunger: 10.0,
                exhaustion: 0.0,
                temperature: 2,
            });
        }),
        ("subtitle", |ui, _| ui.subtitle(Some("Vex: Whatever."))),
        ("notification", |ui, _| ui.notify("Gold added")),
        ("quest update", |ui, _| {
            ui.announce(sky_ui::QuestUpdate {
                title: "Bleak Falls Barrow".into(),
                ..Default::default()
            });
        }),
        ("window size", |ui, _| ui.resize(1920, 1080)),
    ];
    for (what, change) in steps {
        // What the change before this one set moving is over, so that the
        // draw counted is this change's own.
        frames(&mut ui, &state, 600);
        let settled = drawn(&mut ui);
        frames(&mut ui, &state, 60);
        let before = drawn(&mut ui);
        // Only the step after the prompt starts from a moving picture: its
        // own draws prove nothing, it is there to quiet the HUD.
        assert!(
            before == settled || what == "crosshair gone",
            "{what}: not settled"
        );
        change(&mut ui, &mut state);
        frames(&mut ui, &state, 10);
        assert!(drawn(&mut ui) > before, "{what}: not drawn");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hud_is_under_no_mouse() {
    let mut ui = UiLayer::new(assets(), None, SIZE, UiOptions::default());
    ui.resize(1920, 1080);
    frames(&mut ui, &HudState::default(), 5);
    let hud = ui.hud().expect("hud").menu_mut();
    assert!(!hud.mouse_in_stage(), "hit tested each step");
}

/// What the movie shows is the same, pixel for pixel, whether a picture was
/// left as it was or drawn again.
#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn a_picture_left_as_it_was_is_the_one_a_new_draw_makes() {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer(SIZE).expect("renderer");
    let renderer = sky_ui::skipping_unchanged(renderer);
    let menu = Menu::load(assets(), "interface/hudmenu.swf", renderer, SIZE).expect("hudmenu");
    let mut hud = Hud::new(menu);
    let read = || {
        let t = texture.lock().unwrap().clone();
        sky_ui::gpu::read_rgba(&gpu.device, &gpu.queue, &t).expect("read")
    };
    let mut state = HudState::default();
    let mut pictures = std::collections::HashSet::new();
    for i in 0..1200 {
        match i {
            60 => state.health = 0.4,
            150 => hud.subtitle(Some("Vex: Whatever.")),
            240 => hud.subtitle(None),
            300 => hud.notify("Gold added"),
            420 => state.heading = 45.0,
            500 => {
                state.crosshair = Some(CrosshairTarget {
                    text: "Open".into(),
                });
            }
            600 => hud.menu_mut().resize(960, 540),
            700 => state.health = 1.0,
            760 => {
                state.stealth = Some(StealthHud {
                    meter: 0.5,
                    detected: false,
                    text: "Hidden".into(),
                });
            }
            820 => hud.help(Some("Press to sneak.")),
            880 => hud.set_mode(Some("InventoryMode")),
            940 => hud.set_mode(None),
            1000 => hud.settings(false, 0.5),
            1060 => {
                state.markers = vec![CompassMarker {
                    bearing: 45.0,
                    alpha: 1.0,
                    frame: 1,
                }];
            }
            _ => {}
        }
        hud.update(&state);
        hud.menu_mut().advance(Duration::from_millis(16));
        hud.menu_mut().render();
        if i % 10 == 9 {
            let left = read();
            hud.menu_mut().render_now();
            assert!(read() == left, "frame {i}: an old picture");
            pictures.insert(left.iter().map(|&b| u64::from(b)).sum::<u64>());
        }
    }
    assert!(pictures.len() > 4, "{}", pictures.len());
}
