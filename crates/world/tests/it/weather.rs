//! Climate and weather lookup: synthetic plugins always, real data when
//! `SKYRIM_DATA` is set and `--ignored` is passed.

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_world::World;
use sky_world::sky::{Timing, pick_weather, sky_state};
use sky_world::weather::PARENT_USE_CLIMATE;

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn file() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut wlst = le(&[0x700, 60, 0]);
    wlst.extend(le(&[0x701, 40, 0]));
    f.extend(group(
        *b"CLMT",
        0,
        &record(
            b"CLMT",
            0,
            0x500,
            &[
                sub(b"EDID", &zstr("TestClimate")),
                sub(b"WLST", &wlst),
                sub(b"FNAM", &zstr("Sky\\Sun.dds")),
                sub(b"GNAM", &zstr("Sky\\SunGlare.dds")),
                sub(b"MODL", &zstr("Sky\\Stars.nif")),
                sub(b"TNAM", &[33, 60, 96, 123, 0, 3]),
            ]
            .concat(),
        ),
    ));
    f.extend(group(
        *b"WTHR",
        0,
        &[
            record(
                b"WTHR",
                0,
                0x700,
                &[
                    sub(b"EDID", &zstr("TestClear")),
                    sub(b"00TX", &zstr("Sky\\Cloud.dds")),
                ]
                .concat(),
            ),
            record(b"WTHR", 0, 0x701, &sub(b"EDID", &zstr("TestRain"))),
        ]
        .concat(),
    ));
    let world = |id: u32, name: &str, extra: &[Vec<u8>]| {
        let mut subs = vec![sub(b"EDID", &zstr(name))];
        subs.extend_from_slice(extra);
        record(b"WRLD", 0, id, &subs.concat())
    };
    let mut worlds = world(0x3C, "Tamriel", &[sub(b"CNAM", &le(&[0x500]))]);
    worlds.extend(world(
        0x3D,
        "Child",
        &[
            sub(b"WNAM", &le(&[0x3C])),
            sub(b"PNAM", &PARENT_USE_CLIMATE.to_le_bytes()),
        ],
    ));
    worlds.extend(world(0x3E, "Bare", &[]));
    f.extend(group(*b"WRLD", 0, &worlds));
    f
}

fn build<'a>(files: &'a [(&'a str, Vec<u8>)]) -> World<'a> {
    let infos = files
        .iter()
        .map(|(n, d)| PluginInfo::from_bytes(*n, d).expect("info"))
        .collect();
    let names: Vec<String> = files.iter().map(|(n, _)| (*n).to_owned()).collect();
    let (order, report) = LoadOrder::build(infos, &names);
    assert!(report.is_clean(), "{report:?}");
    let plugins = files
        .iter()
        .map(|(_, d)| Plugin::from_bytes(d).expect("plugin"))
        .collect();
    World::build(order, plugins).expect("world")
}

fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

#[test]
fn climate_comes_from_the_worldspace_cnam_or_its_parent() {
    let files = [("Base.esm", file())];
    let w = build(&files);
    let tam = w.worldspace_id("Tamriel").expect("tamriel");
    assert_eq!(w.worldspace_climate(tam).unwrap(), Some(gid(0x500)));
    let child = w.worldspace_id("Child").expect("child");
    assert_eq!(w.worldspace_climate(child).unwrap(), Some(gid(0x500)));
    let bare = w.worldspace_id("Bare").expect("bare");
    assert_eq!(w.worldspace_climate(bare).unwrap(), None);
}

#[test]
fn climate_and_weather_resolve() {
    let files = [("Base.esm", file())];
    let w = build(&files);
    let c = w.climate(gid(0x500)).unwrap();
    assert_eq!(c.edid, "TestClimate");
    assert_eq!(c.sun_texture.as_deref(), Some("textures/sky/sun.dds"));
    assert_eq!(
        c.glare_texture.as_deref(),
        Some("textures/sky/sunglare.dds")
    );
    assert_eq!(c.model.as_deref(), Some("meshes/sky/stars.nif"));
    assert_eq!(c.timing.unwrap().sunrise_end, 60);
    assert_eq!(c.weathers.len(), 2);
    assert_eq!(c.weathers[1].weather, gid(0x701));
    assert_eq!(c.weathers[1].chance, 40);
    let picks: Vec<_> = c
        .weathers
        .iter()
        .map(|e| sky_world::sky::Pick { chance: e.chance })
        .collect();
    assert_eq!(pick_weather(&picks, 0), Some(0));
    assert_eq!(pick_weather(&picks, 60), Some(1));

    let id = w.weather_id("testclear").expect("weather by edid");
    assert_eq!(id, gid(0x700));
    let t = w.weather(id).unwrap();
    assert_eq!(t.clouds.len(), 1);
    assert_eq!(t.clouds[0].texture, "textures/sky/cloud.dds");
    assert!(w.weather_id("nope").is_none());
    assert_eq!(w.weather_edids().count(), 2);
    // A non-climate record is an error, not a panic.
    assert!(w.climate(gid(0x700)).is_err());
}

fn data_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"))
}

#[test]
#[ignore]
fn tamriel_default_climate_weights_in_vanilla_data() {
    let world = World::open(
        data_dir(),
        &[
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ],
    )
    .expect("world");
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");
    let cid = world
        .worldspace_climate(tam)
        .expect("climate lookup")
        .expect("Tamriel has a climate");
    let climate = world.climate(cid).expect("climate");
    println!("Tamriel climate {} {:?}", climate.edid, climate.timing);
    let timing = Timing::from_climate(&climate.timing.expect("TNAM"));
    assert_eq!(
        timing,
        Timing::default(),
        "vanilla Tamriel: 05:30 10:00 16:00 20:30"
    );

    // Plateaus and window middles.
    let w = timing.weights(12.0);
    assert_eq!((w.day, w.night), (1.0, 0.0));
    assert_eq!(timing.weights(2.0).night, 1.0);
    assert!((timing.weights(7.75).sunrise - 1.0).abs() < 1e-5);
    assert!((timing.weights(18.25).sunset - 1.0).abs() < 1e-5);
    for h in 0..2400 {
        let w = timing.weights(h as f32 / 100.0);
        assert!((w.sunrise + w.day + w.sunset + w.night - 1.0).abs() < 1e-5);
    }

    // Every weather of the climate resolves and its day sky is a colour.
    assert!(!climate.weathers.is_empty());
    for e in &climate.weathers {
        let weather = world.weather(e.weather).expect("weather");
        let s = sky_state(&weather, &timing, 12.0);
        println!(
            "  {} chance {} sky {:?} fog {:?} clouds {}",
            weather.edid,
            e.chance,
            s.sky_upper,
            s.fog.map(|f| (f.near, f.far)),
            s.clouds.len()
        );
        assert!(s.sky_upper.iter().any(|&c| c > 0.0), "{}", weather.edid);
        assert!(s.fog.is_some());
    }

    // The two named weathers every sky test relies on.
    let clear = world.weather_id("SkyrimClear").expect("SkyrimClear");
    let weather = world.weather(clear).unwrap();
    let day = sky_state(&weather, &timing, 12.0);
    let night = sky_state(&weather, &timing, 0.0);
    assert!(day.sky_upper[2] > day.sky_upper[0], "blue day sky");
    assert!(day.sky_upper[2] > night.sky_upper[2], "night is darker");
    assert!(
        day.stars == [0.0; 3] && night.stars == [1.0; 3],
        "stars only at night"
    );
    assert!(weather.clouds.len() >= 10);
}

#[test]
#[ignore]
fn whiterun_tundra_has_regional_weathers_and_deterministic_grass() {
    let world = World::open(
        data_dir(),
        &[
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ],
    )
    .expect("world");
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");

    // The climate lists one weather; the tundra's region lists its own.
    let cid = world.worldspace_climate(tam).unwrap().unwrap();
    let climate = world.climate(cid).expect("climate");
    let choices = world.weather_choices(tam, 2, -4);
    let edids: Vec<String> = choices
        .iter()
        .map(|c| world.weather(c.weather).expect("weather").edid)
        .collect();
    println!(
        "climate {} weathers, tundra {edids:?}",
        climate.weathers.len()
    );
    assert!(choices.len() > climate.weathers.len());
    assert!(edids.iter().any(|e| e == "SkyrimCloudyTU"), "{edids:?}");
    assert!(choices.iter().all(|c| c.chance > 0));
    // The rainy tundra weather has rain particles.
    let rain = edids
        .iter()
        .zip(&choices)
        .find(|(e, _)| e.as_str() == "SkyrimOvercastRainTU")
        .map(|(_, c)| world.weather(c.weather).unwrap())
        .expect("SkyrimOvercastRainTU");
    assert_eq!(rain.classification(), Some(2));
    let p = world
        .precipitation(rain.precipitation.expect("MNAM"))
        .expect("SPGD");
    assert_eq!(p.data.kind, sky_records::weather::PRECIPITATION_RAIN);
    assert!(p.texture.starts_with("textures/"), "{}", p.texture);

    // Grass: the same cell places the same grass every time.
    let cell = world.exterior(tam, 2, -4).expect("cell").expect("exists");
    let land = cell.land.as_ref().expect("LAND");
    let settings = sky_world::grass::GrassSettings::default();
    let water = cell.scene.water.map(|w| w.height);
    let a = world.cell_grass(land, (2, -4), water, &settings);
    let b = world.cell_grass(land, (2, -4), water, &settings);
    println!(
        "tundra cell: {} grass instances of {} types",
        a.instances.len(),
        a.types.len()
    );
    assert!(a.instances.len() > 1000, "{}", a.instances.len());
    assert!(!a.types.is_empty());
    assert_eq!(a.instances, b.instances);
}
