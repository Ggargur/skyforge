//! Discovery and the compass's markers over the synthetic
//! `marker_fixture`, and on the game's data.

use glam::Vec3;
use sky_game::map_markers::MarkerRules;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_ui::marker_frame;
use sky_world::marker_fixture::*;

fn setup() -> (Runtime, MarkerRules, std::sync::Arc<sky_world::MapMarkers>) {
    let world = marker_world().expect("world");
    let rules = MarkerRules::load(&world);
    let markers = world.map_markers(gid(SKYRIM));
    let rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    (rt, rules, markers)
}

fn west_of(at: [f32; 3], by: f32) -> Vec3 {
    Vec3::from(at) - Vec3::X * by
}

#[test]
fn the_settings_are_the_load_orders() {
    let (_, rules, _) = setup();
    assert_eq!(rules.reveal, 500.0);
    assert_eq!(rules.visible, 12_500.0);
    assert_eq!(rules.fade_start, 10_000.0);
    assert_eq!(rules.compass_max, 20_000.0);
}

#[test]
fn walking_up_to_a_marker_discovers_it_once() {
    let (mut rt, rules, markers) = setup();
    let ids = |found: Vec<sky_world::MapMarker>| -> Vec<u32> {
        found.iter().map(|m| m.id.local_id()).collect()
    };
    // `XRDS` 1000: outside, then inside.
    assert!(
        rules
            .discover(&mut rt, &markers, west_of(TOWN_AT, 1100.0))
            .is_empty()
    );
    assert_eq!(
        ids(rules.discover(&mut rt, &markers, west_of(TOWN_AT, 900.0))),
        [TOWN]
    );
    // Only once; the disabled ruin beside it never.
    assert!(
        rules
            .discover(&mut rt, &markers, Vec3::from(RUIN_AT))
            .is_empty()
    );
    // Without `XRDS`: the reveal distance, and height counts.
    assert!(
        rules
            .discover(&mut rt, &markers, west_of(CAVE_AT, 600.0))
            .is_empty()
    );
    let above = Vec3::from(CAVE_AT) + Vec3::Z * 600.0;
    assert!(rules.discover(&mut rt, &markers, above).is_empty());
    assert_eq!(
        ids(rules.discover(&mut rt, &markers, west_of(CAVE_AT, 400.0))),
        [CAVE]
    );
    // One that allows travel already is not news.
    assert!(
        rules
            .discover(&mut rt, &markers, Vec3::from(CITY_AT))
            .is_empty()
    );
    assert_eq!(rt.query_stat("Locations Discovered"), 2);
    // A load of the save remembers them.
    let snap = rt.snapshot();
    let (mut loaded, ..) = setup();
    loaded.restore(&snap);
    assert!(
        rules
            .discover(&mut loaded, &markers, Vec3::from(TOWN_AT))
            .is_empty()
    );
    assert!(
        rules
            .discover(&mut rt, &markers, Vec3::splat(f32::NAN))
            .is_empty()
    );
}

#[test]
fn the_compass_shows_found_icons_far_and_outlines_near() {
    let (mut rt, rules, markers) = setup();
    let town = |found| marker_frame(2, found).unwrap();
    let cave = marker_frame(4, false).unwrap();
    // 5000 west of the town: its outline due east; the cave is 25,000
    // away, the city farther.
    let shown = rules.compass(&rt, &markers, west_of(TOWN_AT, 5000.0));
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!((shown[0].frame, shown[0].alpha), (town(false), 1.0));
    assert!((shown[0].bearing - 90.0).abs() < 0.01);
    // Fading past 10,000, gone past 12,500.
    let faded = rules.compass(&rt, &markers, west_of(TOWN_AT, 11_250.0));
    assert!((faded[0].alpha - 0.5).abs() < 0.001, "{faded:?}");
    assert!(
        rules
            .compass(&rt, &markers, west_of(TOWN_AT, 13_000.0))
            .is_empty()
    );
    // Found: the icon, out to 20,000. The nearest is drawn last.
    assert!(
        !rules
            .discover(&mut rt, &markers, Vec3::from(TOWN_AT))
            .is_empty()
    );
    let shown = rules.compass(&rt, &markers, west_of(TOWN_AT, 19_000.0));
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].frame, shown[0].alpha), (town(true), 1.0));
    let both = rules.compass(&rt, &markers, west_of(CAVE_AT, 11_000.0));
    assert_eq!(
        both.iter().map(|m| m.frame).collect::<Vec<_>>(),
        [cave, town(true)]
    );
}

/// On the game's data: Tamriel's markers, the discovery of Riverwood and
/// the settings.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn riverwood_is_discovered_once_by_walking_to_it() {
    let dir = std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA");
    let world =
        std::sync::Arc::new(sky_world::World::open(&dir, &["Skyrim.esm"]).expect("Skyrim.esm"));
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let markers = world.map_markers(tamriel);
    eprintln!("Tamriel map markers: {}", markers.all().len());
    // Players count about 343 discoverable locations in the base game
    // (forum tallies; no official list): Skyrim.esm places 347, some of
    // them disabled until a quest.
    assert_eq!(markers.all().len(), 347);
    let whiterun = world.worldspace_id("WhiterunWorld").expect("Whiterun");
    assert_eq!(world.map_markers(whiterun).all().len(), 349);
    let rules = MarkerRules::load(&world);
    assert_eq!(
        (
            rules.reveal,
            rules.visible,
            rules.fade_start,
            rules.compass_max
        ),
        (1000.0, 12_500.0, 10_000.0, 20_000.0)
    );
    for kind in [1, 2, 4, 30] {
        assert!(rules.music(kind).is_some(), "no music for type {kind}");
    }
    let vfs = sky_vfs::Vfs::builder()
        .loose_dir(&dir)
        .archive(std::path::Path::new(&dir).join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let (names, _) = sky_game::names::Names::load(&world, &vfs, "english");
    let riverwood = markers
        .all()
        .iter()
        .find(|m| names.full(&world, m.id).as_deref() == Some("Riverwood"))
        .expect("Riverwood");
    let text = names.setting_texts(&world, &["sDiscoveredText"]);
    eprintln!("Riverwood {riverwood:?}; sDiscoveredText {text:?}");
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    // Walking in from the south, 100 units a step.
    let end = Vec3::from(riverwood.position);
    let mut found = Vec::new();
    let mut y = -8000.0;
    while y <= 0.0 {
        found.extend(rules.discover(&mut rt, &markers, end + Vec3::Y * y));
        y += 100.0;
    }
    assert!(found.iter().any(|m| m.id == riverwood.id), "{found:?}");
    assert_eq!(found.iter().filter(|m| m.id == riverwood.id).count(), 1);
    let snap = rt.snapshot();
    let mut loaded = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    loaded.restore(&snap);
    assert!(rules.discover(&mut loaded, &markers, end).is_empty());
}
