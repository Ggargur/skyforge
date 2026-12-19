//! The real game's start date: the globals `GameDay`, `GameMonth` and
//! `GameYear` of Skyrim.esm name the 17th of Last Seed, 4E 201.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test calendar_real -- --ignored --nocapture
//! ```

use sky_game::calendar::StartDate;
use sky_world::World;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_globals_of_skyrim_esm_name_the_17th_of_last_seed() {
    let Ok(dir) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = World::open(&dir, &["Skyrim.esm"]).expect("world");
    let start = StartDate::from_world(&world);
    eprintln!("{start:?}");
    assert_eq!(start, StartDate::new(17.0, 7.0, 201.0));
    assert_eq!(start.date_text(0.0), "Morndas, 17 Last Seed, 4E 201");
}
