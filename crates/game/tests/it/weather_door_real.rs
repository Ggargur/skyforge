//! The sky on going out again; never run in CI: `SKYRIM_DATA=... cargo
//! test -p sky-game --test it weather_door_real:: -- --ignored --nocapture`

use sky_game::travel::SpaceKey;

use crate::common::real::{self, Place};

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn going_out_shows_the_weather_one_went_in_from() {
    let riverwood = Place::Grid("Tamriel", (5, -12));
    let Some(mut r) = real::start(riverwood, |_| {}) else {
        return;
    };
    const STORM: &str = "SkyrimStormRain";
    r.session.set_weather(STORM);
    r.until("the storm", 60, |s, _| s.shown_weather() == Some(STORM));
    let outside = r.session.space();
    r.console("coc RiverwoodSleepingGiantInn");
    r.until("inside", 180, |s, _| {
        matches!(s.space(), SpaceKey::Interior(_)) && s.stands()
    });
    assert_eq!(r.session.shown_weather(), None);
    r.console("coc Riverwood");
    // The first frame that has a sky again shows the storm.
    r.until("a sky", 180, |s, _| {
        s.space() == outside && s.shown_weather().is_some()
    });
    assert_eq!(r.session.shown_weather(), Some(STORM));
}
