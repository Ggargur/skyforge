//! The game's sounds over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test audio_real -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use std::collections::HashMap;

use sky_audio::{
    Backend, Engine, EngineConfig, Event, Listener, PlayParams, ReverbParams, VoiceId,
};
use sky_conditions::{Against, Cond};
use sky_game::audio::bank::{SoundBank, TrackKind};
use sky_game::audio::music::{Music, MusicInput};
use sky_game::audio::read::{
    GAIT_WALK, actor_footstep_set, read_cell_sounds, read_foot_sounds, read_land_materials,
};
use sky_game::audio::{AudioOut, Rng, vfs_reader};
use sky_game::setup::load_cell;
use sky_game::sky::strike_interval;
use sky_loadorder::GlobalFormId;
use sky_world::weather::WEATHER_SOUND_THUNDER;

fn data() -> Option<PathBuf> {
    std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_cells_and_actors_resolve_to_playable_sounds() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world;
    let vfs = setup.vfs;
    let exists = |p: &str| {
        vfs.exists(p)
            || p.strip_suffix(".wav")
                .is_some_and(|s| vfs.exists(&format!("{s}.xwm")))
    };
    let mut bank = SoundBank::new(world.clone());

    // Every interior cell.
    let t = Instant::now();
    let ids: Vec<_> = world
        .interior_edids()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .iter()
        .filter_map(|e| world.interior_id(e))
        .collect();
    let (mut emitters, mut spaces, mut ambient, mut music) = (0, 0, 0, 0);
    let (mut loops, mut missing, mut unresolved) = (0, Vec::new(), 0);
    for id in &ids {
        let c = read_cell_sounds(&world, *id);
        emitters += c.emitters.len();
        spaces += c.spaces.len();
        ambient += usize::from(c.ambient.is_some());
        music += usize::from(c.music.is_some());
        let sounds = c
            .emitters
            .iter()
            .map(|e| e.sound)
            .chain(c.ambient)
            .chain(c.spaces.iter().filter_map(|s| s.ambient));
        for s in sounds {
            match bank.sound(s) {
                Some(d) => {
                    loops += usize::from(d.looping);
                    for f in &d.files {
                        if !exists(f) {
                            missing.push(f.clone());
                        }
                    }
                }
                None => unresolved += 1,
            }
        }
    }
    println!(
        "{} interiors read in {:.2?}: {emitters} sound markers ({loops} sounds looping), \
         {spaces} placed acoustic spaces, {ambient} with an ambient loop, {music} with music; \
         {unresolved} unresolved, {} missing files {:?}",
        ids.len(),
        t.elapsed(),
        missing.len(),
        &missing[..missing.len().min(10)]
    );
    assert!(ids.len() > 700 && emitters > 1000 && ambient > 500 && music > 500);
    assert_eq!(unresolved, 0);
    assert!(missing.len() * 100 < emitters, "under 1% missing");

    // The inn's actors: their feet sound.
    let mare = world.interior_id("WhiterunBanneredMare").expect("mare");
    let inn = read_cell_sounds(&world, mare);
    println!(
        "Bannered Mare: {} markers, ambient {:?}, music {:?}",
        inn.emitters.len(),
        inn.ambient,
        inn.music
    );
    assert!(inn.music.is_some() && inn.ambient.is_some());
    let actors: Vec<_> = world
        .cell_refs(mare)
        .expect("refs")
        .into_iter()
        .filter(|r| {
            matches!(
                world.with_record(*r, |i, _| &i.signature.0 == b"ACHR"),
                Some(Ok(true))
            )
        })
        .collect();
    let t = Instant::now();
    let mut stepping = 0;
    for a in &actors {
        let Some(set) = actor_footstep_set(&world, *a) else {
            continue;
        };
        let feet = read_foot_sounds(&world, set, true);
        if let Some(def) = feet
            .sound("FootLeft", GAIT_WALK)
            .and_then(|s| bank.sound(s))
        {
            stepping += 1;
            assert!(def.files.iter().all(|f| exists(f)), "{:?}", def.files);
        }
    }
    println!(
        "{stepping} of {} actors have walk footsteps (read in {:.2?})",
        actors.len(),
        t.elapsed()
    );
    assert!(stepping * 2 >= actors.len());

    // The worldspace's music and a region's sounds.
    let tamriel = world.worldspace_id("Tamriel").expect("tamriel");
    let cell = world.exterior_id(tamriel, 4, -3).expect("cell");
    let c = read_cell_sounds(&world, cell);
    println!(
        "Tamriel 4,-3: {} region sounds, music {:?}, {} markers",
        c.region_sounds.len(),
        c.music,
        c.emitters.len()
    );
    assert!(!c.region_sounds.is_empty());

    // The inn's music and ambience decode through the engine.
    let mut engine = Engine::new(
        EngineConfig {
            backend: Backend::Manual,
            ..EngineConfig::default()
        },
        vfs_reader(vfs.clone()),
    );
    let ambient = bank.sound(inn.ambient.unwrap()).expect("ambient");
    let id = engine.play(&ambient.files[0], Default::default());
    let failed = engine.wait_loaded(Duration::from_secs(30));
    assert!(failed.is_empty(), "{failed:?}");
    assert!(engine.is_active(id));
    let mixed = engine.render(48_000);
    assert!(mixed.iter().any(|s| s.abs() > 1e-4), "the loop is heard");
}

/// What the music asked to play.
#[derive(Default)]
struct Heard {
    next: VoiceId,
    playing: HashMap<VoiceId, String>,
}

impl AudioOut for Heard {
    fn play(&mut self, path: &str, _: PlayParams) -> VoiceId {
        self.next += 1;
        self.playing.insert(self.next, path.to_owned());
        self.next
    }
    fn stop(&mut self, id: VoiceId, _: f32) {
        self.playing.remove(&id);
    }
    fn set_position(&mut self, _: VoiceId, _: [f32; 3]) {}
    fn set_volume(&mut self, _: VoiceId, _: f32) {}
    fn set_category(&mut self, _: u32, _: f32, _: bool) {}
    fn set_listener(&mut self, _: Listener) {}
    fn is_active(&self, id: VoiceId) -> bool {
        self.playing.contains_key(&id)
    }
    fn set_reverb(&mut self, _: Option<ReverbParams>) {}
    fn update(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

/// `GetCombatTargetHasKeyword` (707): whether the combat target is a
/// dragon.
const TARGET_HAS_KEYWORD: u16 = 707;

/// Whether a track's dragon condition (`== 1` for the boss tracks, `== 0`
/// for the others) passes in a fight with a dragon or not.
fn dragon_fight(dragon: bool) -> impl Fn(&[Cond]) -> bool {
    move |cs: &[Cond]| {
        cs.iter()
            .filter(|c| c.function == TARGET_HAS_KEYWORD)
            .all(|c| matches!(c.against, Against::Float(v) if (v == 1.0) == dragon))
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_music_reverb_weather_and_ground_materials() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world;
    let vfs = setup.vfs;
    let exists = |p: &str| {
        vfs.exists(p)
            || p.strip_suffix(".wav")
                .is_some_and(|s| vfs.exists(&format!("{s}.xwm")))
    };
    let mut bank = SoundBank::new(world.clone());

    // Every music track: cue points, finales, loops and conditions.
    let (mut tracks, mut cued, mut finales, mut loops, mut conditioned) = (0, 0, 0, 0, 0);
    for id in world.ids_with_signature(*b"MUST") {
        let Some(t) = bank.track(id) else { continue };
        tracks += 1;
        conditioned += usize::from(!t.conditions.is_empty());
        if let TrackKind::Single(s) = &t.kind {
            cued += usize::from(!s.cues.is_empty());
            loops += usize::from(s.loop_region.is_some());
            if let Some(f) = &s.finale {
                finales += 1;
                assert!(exists(f), "finale {f}");
            }
        }
    }
    println!(
        "{tracks} music tracks: {cued} with cue points, {finales} finales, {loops} loop regions, \
         {conditioned} with conditions"
    );
    assert!(tracks > 100 && cued > 10 && finales > 5 && loops >= 1 && conditioned > 50);

    // Combat music: the default object, ducking, and the dragon tracks
    // only against a dragon.
    let combat = bank
        .defaults()
        .and_then(|d| d.combat_music)
        .expect("DOBJ BTMS");
    let m = bank.music_type(combat).expect("combat music");
    println!(
        "{}: priority {}, ducking {} dB, fade {} s, {} tracks, flags {:#x}",
        m.edid,
        m.priority,
        m.ducking,
        m.fade,
        m.tracks.len(),
        m.flags
    );
    assert!(m.ducks() && m.priority < 10 && m.tracks.len() >= 4);
    let mut first_track = |dragon: bool| {
        let mut music = Music::default();
        let mut out = Heard::default();
        let mut rng = Rng::new(3);
        let pass = dragon_fight(dragon);
        for _ in 0..3 {
            music.update(
                &mut out,
                &mut bank,
                &mut rng,
                &MusicInput {
                    location: None,
                    combat: Some(combat),
                    pass: &pass,
                    dt: 0.1,
                },
            );
        }
        music.track.clone().expect("a combat track plays")
    };
    let (normal, boss) = (first_track(false), first_track(true));
    println!("combat track {normal}, against a dragon {boss}");
    assert_ne!(normal, boss);
    assert!(exists(&normal) && exists(&boss));

    // Reverb: interiors' acoustic spaces name one.
    let mut with_reverb = 0;
    let interiors: Vec<_> = world
        .interior_edids()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .iter()
        .filter_map(|e| world.interior_id(e))
        .collect();
    for id in &interiors {
        let c = read_cell_sounds(&world, *id);
        with_reverb += usize::from(c.reverb.is_some());
        if let Some(r) = c.reverb {
            assert!(r.decay > 0.0 && r.decay < 30.0 && r.density <= 1.0, "{r:?}");
        }
    }
    let mare = world.interior_id("WhiterunBanneredMare").expect("mare");
    println!(
        "{with_reverb} of {} interiors have a reverb; the Bannered Mare's {:?}",
        interiors.len(),
        read_cell_sounds(&world, mare).reverb
    );
    assert!(with_reverb > 300);

    // Weathers: their sounds, and thunder for the stormy ones.
    let (mut weathers, mut stormy, mut sounding) = (0, 0, 0);
    let mut unresolved = Vec::new();
    for id in world.ids_with_signature(*b"WTHR") {
        let Ok(w) = world.weather(id) else { continue };
        weathers += 1;
        sounding += usize::from(!w.sounds.is_empty());
        let strikes = w
            .data
            .and_then(|d| strike_interval(d.thunder_frequency))
            .is_some();
        let thunder = w.sounds.iter().any(|s| s.1 == WEATHER_SOUND_THUNDER);
        if strikes && thunder {
            stormy += 1;
        }
        for (s, _) in &w.sounds {
            match bank.sound(*s) {
                Some(def) => assert!(def.files.iter().all(|f| exists(f)), "{:?}", def.files),
                None => unresolved.push((w.edid.clone(), *s)),
            }
        }
    }
    println!(
        "{weathers} weathers, {sounding} with sounds, {stormy} with lightning and thunder; \
         sounds that are no sound: {unresolved:?}"
    );
    assert!(sounding > 20 && stormy >= 3 && unresolved.len() < 5);

    // Ground materials: every MATT by Havok id, the land's by texture.
    let materials = bank.materials().expect("materials");
    let tamriel = world.worldspace_id("Tamriel").expect("tamriel");
    // Sound markers of the worldspace's persistent cell.
    let persistent: usize = world
        .persistent_cells(tamriel)
        .iter()
        .map(|c| read_cell_sounds(&world, *c).emitters.len())
        .sum();
    println!("Tamriel's persistent cell: {persistent} sound markers");
    let land = read_land_materials(&world, tamriel, 4, -3);
    let mut seen: HashMap<GlobalFormId, usize> = HashMap::new();
    for m in land.points.iter().flatten() {
        *seen.entry(*m).or_default() += 1;
    }
    println!(
        "{} materials; Tamriel 4,-3 land: {} of {} points with a material, {seen:?}",
        materials.by_havok.len(),
        land.points.iter().flatten().count(),
        land.points.len()
    );
    assert!(materials.by_havok.len() >= 70);
    assert_eq!(land.points.len(), 4 * 17 * 17);
    assert!(land.points.iter().flatten().count() * 10 >= land.points.len() * 9);
    assert!(!seen.is_empty());
    // The Havok ids of stone and wood (nif.xml `SkyrimHavokMaterial`)
    // name their MATTs, and sound unlike each other under the player.
    let stone = materials.by_havok[&3_741_512_247];
    let wood = materials.by_havok[&500_811_281];
    // The player's base (`NPC_` 0x7): its reference is the engine's.
    let player = GlobalFormId::new(0, 7);
    let set = actor_footstep_set(&world, player).expect("the player's footstep set");
    let feet = read_foot_sounds(&world, set, true);
    let step = feet.step("FootLeft", GAIT_WALK).expect("walk");
    println!(
        "player footsteps {set:?}: {} materials, stone {:?}, wood {:?}",
        step.impacts.len(),
        step.on(&[stone]),
        step.on(&[wood])
    );
    assert!(step.impacts.len() > 5);
    assert_ne!(step.on(&[stone]), step.on(&[wood]));
    for m in seen.keys() {
        assert!(
            step.on(&materials.chain(*m)).is_some(),
            "land material {m:?}"
        );
    }
}
