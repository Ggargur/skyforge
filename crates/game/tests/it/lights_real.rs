//! Placed lights over the game's data.

use crate::common;

use common::real::{Place, start};
use sky_game::session::Input;

/// The Bannered Mare's fires and candles flicker while the world runs and
/// hold still while it is paused.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mares_lights_flicker_while_the_world_runs() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.until("the cell's lights", 600, |s, _| s.runtime().is_some());
    for _ in 0..30 {
        r.step(&Input::default());
    }
    let mut colours = Vec::new();
    for _ in 0..30 {
        let view = r.step(&Input::default());
        let lit: Vec<f32> = view.lighting.points.iter().map(|p| p.color.x).collect();
        colours.push(lit);
    }
    assert!(colours[0].len() > 8, "lights: {}", colours[0].len());
    let flickering = (0..colours[0].len())
        .filter(|&i| colours.iter().any(|c| (c[i] - colours[0][i]).abs() > 0.01))
        .count();
    assert!(flickering > 0, "no light moved");

    r.session.pause_world(true);
    let held = r.step(&Input::default()).lighting.points;
    for _ in 0..10 {
        assert_eq!(r.step(&Input::default()).lighting.points, held);
    }
}

/// Seven of the Bannered Mare's lights take their colour from a sunlight
/// region (`XEMI`): they follow the hour.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mares_window_lights_follow_the_hour() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.until("the cell's lights", 600, |s, _| s.runtime().is_some());
    let mut at = |hour: &str| {
        let set = r
            .session
            .console_checked(&format!("set gamehour to {hour}"));
        set.expect("the console sets the hour");
        let mut sum = std::collections::HashMap::new();
        for _ in 0..5 {
            for p in r.step(&Input::default()).lighting.points {
                if p.emittance.is_some() && p.flicker.is_none() {
                    sum.insert(p.position.to_array().map(f32::to_bits), p.color);
                }
            }
        }
        sum
    };
    let noon = at("12");
    let night = at("0");
    assert!(!noon.is_empty(), "no light of a region in the frame");
    assert!(
        noon.iter().any(|(k, c)| night.get(k) != Some(c)),
        "midnight as noon: {noon:?}"
    );
}
