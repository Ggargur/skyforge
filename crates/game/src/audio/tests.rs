//! The game audio over a synthetic plugin and a recording output.

use super::bank::{Answer, Ask};
use super::bank::{MUSIC_CATEGORY, Track, sound_path};
use super::read::{GAIT_RUN, Volume, read_cell_sounds, read_foot_sounds, reading};
use super::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_records::sound::{LOOP, MUST_PALETTE, MUST_SILENT, MUST_SINGLE, SOPM_ATTENUATES};
use sky_world::testutil::world_of;
use std::sync::mpsc::{Sender, channel};

/// What the game asked of the output.
#[derive(Default)]
struct Fake {
    next: VoiceId,
    playing: HashMap<VoiceId, (String, PlayParams)>,
    played: Vec<(VoiceId, String)>,
    stopped: Vec<VoiceId>,
    volumes: Vec<(VoiceId, f32)>,
    categories: HashMap<u32, (f32, bool)>,
    listener: Option<Listener>,
    events: Vec<Event>,
}

impl Fake {
    /// The voice playing `path`.
    fn voice(&self, path: &str) -> Option<VoiceId> {
        self.playing
            .iter()
            .find(|(_, (p, _))| p == path)
            .map(|(id, _)| *id)
    }

    /// Ends a voice as if its file ran out.
    fn finish(&mut self, id: VoiceId) {
        self.playing.remove(&id);
        self.events.push(Event::Finished(id));
    }
}

impl AudioOut for Fake {
    fn play(&mut self, path: &str, params: PlayParams) -> VoiceId {
        self.next += 1;
        self.playing
            .insert(self.next, (path.to_owned(), params.clone()));
        self.played.push((self.next, path.to_owned()));
        self.next
    }
    fn stop(&mut self, id: VoiceId, _: f32) {
        self.stopped.push(id);
        if self.playing.remove(&id).is_some() {
            self.events.push(Event::Finished(id));
        }
    }
    fn set_position(&mut self, _: VoiceId, _: [f32; 3]) {}
    fn set_volume(&mut self, id: VoiceId, volume: f32) {
        self.volumes.push((id, volume));
    }
    fn set_category(&mut self, category: u32, volume: f32, paused: bool) {
        self.categories.insert(category, (volume, paused));
    }
    fn set_listener(&mut self, listener: Listener) {
        self.listener = Some(listener);
    }
    fn is_active(&self, id: VoiceId) -> bool {
        self.playing.contains_key(&id)
    }
    fn update(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}

const CAT_MASTER: u32 = 0x100;
const CAT_FX: u32 = 0x101;
const SOPM: u32 = 0x110;
const FIRE_LOOP: u32 = 0x120;
const STEP: u32 = 0x121;
const ROOM_LOOP: u32 = 0x122;
const CAVE_LOOP: u32 = 0x123;
const BIRDS: u32 = 0x124;
const DRIPS: u32 = 0x125;
const FIRE_SOUN: u32 = 0x130;
const STEP_SOUN: u32 = 0x131;
const ROOM_SPACE: u32 = 0x140;
const CAVE_SPACE: u32 = 0x141;
const EXPLORE: u32 = 0x150;
const DREAD: u32 = 0x151;
const EXPLORE_TRACK: u32 = 0x160;
const DREAD_PALETTE: u32 = 0x161;
const DREAD_TRACK: u32 = 0x162;
const QUIET: u32 = 0x163;
const STONE: u32 = 0x170;
const WOOD: u32 = 0x171;
const STONE_STEP: u32 = 0x172;
const WOOD_STEP: u32 = 0x173;
const IPDS: u32 = 0x174;
const FOOT_LEFT: u32 = 0x175;
const FOOT_LEFT_RUN: u32 = 0x176;
const FSTS: u32 = 0x177;
const REGION: u32 = 0x180;
/// The region the room's acoustic space takes its sounds from.
const ROOM_REGION: u32 = 0x181;
const ROOM: u32 = 0x900;
const FIELD: u32 = 0x901;
const FIRE_REF: u32 = 0xA00;
const CAVE_REF: u32 = 0xA01;
const FAR_FIRE_REF: u32 = 0xA02;
const DISABLED_FIRE_REF: u32 = 0xA03;

fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn rec(sig: &[u8; 4], id: u32, edid: &str, subs: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    for s in subs {
        b.extend(s);
    }
    group(*sig, 0, &record(sig, 0, id, &b))
}

fn sndr(id: u32, file: &str, looping: bool, model: bool, db: u16) -> Vec<u8> {
    let mut subs = vec![
        sub(b"CNAM", &u32s(&[sky_records::sound::SNDR_STANDARD])),
        sub(b"GNAM", &u32s(&[CAT_FX])),
        sub(b"ANAM", &zstr(file)),
    ];
    if model {
        subs.push(sub(b"ONAM", &u32s(&[SOPM])));
    }
    subs.push(sub(b"LNAM", &[0, if looping { LOOP } else { 0 }, 0, 0]));
    let mut bnam = vec![0, 0, 0, 0];
    bnam.extend(db.to_le_bytes());
    subs.push(sub(b"BNAM", &bnam));
    record(
        b"SNDR",
        0,
        id,
        &[sub(b"EDID", &zstr(file)), subs.concat()].concat(),
    )
}

fn placed(id: u32, flags: u32, base: u32, pos: [f32; 3], extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    b.extend(sub(
        b"DATA",
        &f32s(&[pos[0], pos[1], pos[2], 0.0, 0.0, 0.0]),
    ));
    record(b"REFR", flags, id, &b)
}

fn cell(id: u32, edid: &str, subs: &[Vec<u8>], refs: &[u8]) -> Vec<u8> {
    let mut body = [sub(b"EDID", &zstr(edid)), sub(b"DATA", &[1, 0])].concat();
    for s in subs {
        body.extend(s);
    }
    let mut v = record(b"CELL", 0, id, &body);
    let label = id.to_le_bytes();
    v.extend(group(label, 6, &group(label, 9, refs)));
    v
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let snct = [
        record(
            b"SNCT",
            0,
            CAT_MASTER,
            &[
                sub(b"EDID", &zstr("AudioCategoryMaster")),
                sub(b"VNAM", &32768u16.to_le_bytes()),
            ]
            .concat(),
        ),
        record(
            b"SNCT",
            0,
            CAT_FX,
            &[
                sub(b"EDID", &zstr("AudioCategorySFX")),
                sub(b"PNAM", &u32s(&[CAT_MASTER])),
                sub(b"VNAM", &0xFFFFu16.to_le_bytes()),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"SNCT", 0, &snct));
    let mut anam = vec![0u8; 4];
    anam.extend(f32s(&[100.0, 2000.0]));
    anam.extend([100, 50, 25, 10, 0, 0, 0, 0]);
    f.extend(rec(
        b"SOPM",
        SOPM,
        "SOMStandard",
        &[
            sub(b"NAM1", &[SOPM_ATTENUATES, 0, 0, 0]),
            sub(b"ANAM", &anam),
        ],
    ));
    let sounds = [
        sndr(FIRE_LOOP, "fx\\amb\\fire_lp.wav", true, true, 600),
        sndr(STEP, "Data\\Sound\\FX\\step.wav", false, true, 0),
        sndr(ROOM_LOOP, "fx\\amb\\room_lp.wav", true, false, 0),
        sndr(CAVE_LOOP, "fx\\amb\\cave_lp.wav", true, false, 0),
        sndr(BIRDS, "fx\\amb\\birds.wav", false, true, 0),
        sndr(DRIPS, "fx\\amb\\drips_lp.wav", true, false, 0),
    ]
    .concat();
    f.extend(group(*b"SNDR", 0, &sounds));
    let soun = [
        record(
            b"SOUN",
            0,
            FIRE_SOUN,
            &[
                sub(b"EDID", &zstr("Fire")),
                sub(b"SDSC", &u32s(&[FIRE_LOOP])),
            ]
            .concat(),
        ),
        record(
            b"SOUN",
            0,
            STEP_SOUN,
            &[sub(b"EDID", &zstr("Step")), sub(b"SDSC", &u32s(&[STEP]))].concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"SOUN", 0, &soun));
    let aspc = [
        record(
            b"ASPC",
            0,
            ROOM_SPACE,
            &[
                sub(b"EDID", &zstr("Room")),
                sub(b"SNAM", &u32s(&[ROOM_LOOP])),
                sub(b"RDAT", &u32s(&[ROOM_REGION])),
            ]
            .concat(),
        ),
        record(
            b"ASPC",
            0,
            CAVE_SPACE,
            &[
                sub(b"EDID", &zstr("Cave")),
                sub(b"SNAM", &u32s(&[CAVE_LOOP])),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"ASPC", 0, &aspc));
    let musc = [
        record(
            b"MUSC",
            0,
            EXPLORE,
            &[
                sub(b"EDID", &zstr("MUSExplore")),
                sub(b"WNAM", &f32s(&[2.0])),
                sub(b"TNAM", &u32s(&[EXPLORE_TRACK])),
            ]
            .concat(),
        ),
        record(
            b"MUSC",
            0,
            DREAD,
            &[
                sub(b"EDID", &zstr("MUSDread")),
                sub(b"TNAM", &u32s(&[QUIET, DREAD_PALETTE])),
                // Cycle tracks: play them in order.
                sub(b"FNAM", &u32s(&[sky_records::sound::MUSC_CYCLE_TRACKS])),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"MUSC", 0, &musc));
    let must = [
        record(
            b"MUST",
            0,
            EXPLORE_TRACK,
            &[
                sub(b"EDID", &zstr("MUSExploreA")),
                sub(b"CNAM", &u32s(&[MUST_SINGLE])),
                sub(b"ANAM", &zstr("Data\\Music\\Explore\\explore_a.wav")),
            ]
            .concat(),
        ),
        record(
            b"MUST",
            0,
            DREAD_PALETTE,
            &[
                sub(b"EDID", &zstr("MUSDreadPalette")),
                sub(b"CNAM", &u32s(&[MUST_PALETTE])),
                sub(b"SNAM", &u32s(&[DREAD_TRACK])),
            ]
            .concat(),
        ),
        record(
            b"MUST",
            0,
            DREAD_TRACK,
            &[
                sub(b"EDID", &zstr("MUSDreadA")),
                sub(b"CNAM", &u32s(&[MUST_SINGLE])),
                sub(b"ANAM", &zstr("Data\\Music\\Dread\\dread_a.wav")),
            ]
            .concat(),
        ),
        record(
            b"MUST",
            0,
            QUIET,
            &[
                sub(b"EDID", &zstr("MUSSilence")),
                sub(b"CNAM", &u32s(&[MUST_SILENT])),
                sub(b"FLTV", &f32s(&[5.0])),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"MUST", 0, &must));
    let matt = [
        record(b"MATT", 0, STONE, &sub(b"EDID", &zstr("MaterialStone"))),
        record(b"MATT", 0, WOOD, &sub(b"EDID", &zstr("MaterialWood"))),
    ]
    .concat();
    f.extend(group(*b"MATT", 0, &matt));
    let ipct = [
        record(
            b"IPCT",
            0,
            STONE_STEP,
            &[
                sub(b"EDID", &zstr("StoneStep")),
                sub(b"SNAM", &u32s(&[STEP])),
            ]
            .concat(),
        ),
        record(
            b"IPCT",
            0,
            WOOD_STEP,
            &[
                sub(b"EDID", &zstr("WoodStep")),
                sub(b"SNAM", &u32s(&[BIRDS])),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"IPCT", 0, &ipct));
    f.extend(rec(
        b"IPDS",
        IPDS,
        "Steps",
        &[
            sub(b"PNAM", &u32s(&[WOOD, WOOD_STEP])),
            sub(b"PNAM", &u32s(&[STONE, STONE_STEP])),
        ],
    ));
    let fstp = [
        record(
            b"FSTP",
            0,
            FOOT_LEFT,
            &[
                sub(b"EDID", &zstr("WalkLeft")),
                sub(b"DATA", &u32s(&[IPDS])),
                sub(b"ANAM", &zstr("FootLeft")),
            ]
            .concat(),
        ),
        record(
            b"FSTP",
            0,
            FOOT_LEFT_RUN,
            &[
                sub(b"EDID", &zstr("RunLeft")),
                sub(b"DATA", &u32s(&[IPDS])),
                sub(b"ANAM", &zstr("FootLeft")),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"FSTP", 0, &fstp));
    f.extend(rec(
        b"FSTS",
        FSTS,
        "Feet",
        &[
            sub(b"XCNT", &u32s(&[1, 1, 0, 0, 0])),
            sub(b"DATA", &u32s(&[FOOT_LEFT, FOOT_LEFT_RUN])),
        ],
    ));
    let mut rdsa = Vec::new();
    for (s, flags, chance) in [
        (CAVE_LOOP, 1u32, 1.0f32),
        (BIRDS, 1, 1.0),
        (FIRE_LOOP, 4, 1.0),
    ] {
        rdsa.extend(s.to_le_bytes());
        rdsa.extend(flags.to_le_bytes());
        rdsa.extend(chance.to_le_bytes());
    }
    let mut drips = DRIPS.to_le_bytes().to_vec();
    drips.extend(1u32.to_le_bytes());
    drips.extend(1f32.to_le_bytes());
    let regions = [
        record(
            b"REGN",
            0,
            REGION,
            &[
                sub(b"EDID", &zstr("Field")),
                sub(b"RDAT", &[7, 0, 0, 0, 0, 0x32, 0, 0]),
                sub(b"RDMO", &u32s(&[DREAD])),
                sub(b"RDSA", &rdsa),
            ]
            .concat(),
        ),
        record(
            b"REGN",
            0,
            ROOM_REGION,
            &[
                sub(b"EDID", &zstr("RoomDrips")),
                sub(b"RDAT", &[7, 0, 0, 0, 0, 0x32, 0, 0]),
                sub(b"RDSA", &drips),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"REGN", 0, &regions));
    let mut xprm = f32s(&[200.0, 100.0, 100.0, 1.0, 1.0, 1.0, 1.0]);
    xprm.extend(u32s(&[1]));
    let room_refs = [
        placed(FIRE_REF, 0, FIRE_SOUN, [1000.0, 0.0, 0.0], &[]),
        placed(
            CAVE_REF,
            0,
            CAVE_SPACE,
            [0.0, 5000.0, 0.0],
            &[sub(b"XPRM", &xprm)],
        ),
        placed(FAR_FIRE_REF, 0, FIRE_SOUN, [100_000.0, 0.0, 0.0], &[]),
        placed(DISABLED_FIRE_REF, 0x800, FIRE_SOUN, [0.0, 0.0, 0.0], &[]),
    ]
    .concat();
    let cells = [
        cell(
            ROOM,
            "Room",
            &[
                sub(b"XCAS", &u32s(&[ROOM_SPACE])),
                sub(b"XCMO", &u32s(&[EXPLORE])),
            ],
            &room_refs,
        ),
        cell(FIELD, "Field", &[sub(b"XCLR", &u32s(&[REGION]))], &[]),
    ]
    .concat();
    let subblock = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn world() -> Arc<World<'static>> {
    world_of(vec![("Sounds.esm", plugin())]).expect("world")
}

/// Records read at once, so a frame sees them (see [`audio_held`]).
fn audio() -> GameAudio<Fake> {
    let mut a = GameAudio::new(Fake::default(), world());
    a.bank = SoundBank::new(Arc::clone(a.bank.world()));
    a
}

/// Records read on a reader that waits for each job until the sender
/// is dropped, so a test knows nothing was read yet.
fn audio_held() -> (GameAudio<Fake>, Sender<()>) {
    let w = world();
    let (open, gate) = channel::<()>();
    let mut read = reading(Arc::clone(&w));
    let reader = Reader::spawn_with(move |job| {
        let _ = gate.recv();
        read(job)
    });
    (GameAudio::with_reader(Fake::default(), w, reader), open)
}

fn frame(at: Vec3, cells: &[GlobalFormId], here: Option<GlobalFormId>) -> AudioFrame<'_> {
    AudioFrame {
        listener: Listener {
            position: at.to_array(),
            ..Listener::default()
        },
        dt: 0.1,
        cells,
        here,
        worldspace: None,
        footsteps: Vec::new(),
        runtime: None,
    }
}

/// Runs frames until the cells are read.
fn settle(a: &mut GameAudio<Fake>, at: Vec3, cells: &[GlobalFormId], here: GlobalFormId) {
    a.update(frame(at, cells, Some(here)));
    a.settle(Duration::from_secs(5));
    a.update(frame(at, cells, Some(here)));
}

#[test]
fn stored_paths_map_to_the_vfs() {
    assert_eq!(sound_path("fx\\amb\\x.wav"), "sound/fx/amb/x.wav");
    assert_eq!(sound_path("Data\\Sound\\FX\\X.wav"), "sound/fx/x.wav");
    assert_eq!(sound_path("\\Data\\Music\\a.xwm"), "music/a.xwm");
    assert_eq!(
        sound_path("C:\\Projects\\Skyrim\\Build\\PC\\Data\\Sound\\fx\\a.wav"),
        "sound/fx/a.wav"
    );
    assert_eq!(sound_path("Sound\\Voice\\a.fuz"), "sound/voice/a.fuz");
}

#[test]
fn sounds_resolve_through_descriptors_models_and_categories() {
    let mut bank = SoundBank::new(world());
    let fire = bank.sound(gid(FIRE_SOUN)).expect("fire");
    assert_eq!(fire.id, gid(FIRE_LOOP), "a SOUN plays its descriptor");
    assert_eq!(fire.files, vec!["sound/fx/amb/fire_lp.wav"]);
    assert!(fire.looping);
    // 6 dB of static attenuation.
    assert!((fire.volume - 0.501).abs() < 1e-3, "{}", fire.volume);
    let a = fire.attenuation.expect("positional");
    assert_eq!((a.min, a.max), (100.0, 2000.0));
    assert_eq!(a.curve, [1.0, 0.5, 0.25, 0.1, 0.0]);
    assert_eq!(fire.category, Some(gid(CAT_FX)));
    // A descriptor plays as itself; anything else does not play.
    assert_eq!(
        bank.sound(gid(STEP)).unwrap().files,
        vec!["sound/fx/step.wav"]
    );
    assert!(bank.sound(gid(ROOM)).is_none());
    assert!(bank.sound(gid(0xFFF)).is_none());
    // The category chain: the child's volume times its parent's.
    let changes = bank.take_category_changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
    let fx = bank.category(gid(CAT_FX)).unwrap();
    let (v, paused) = bank.effective(gid(CAT_FX));
    assert!((v - 0.5).abs() < 1e-3 && !paused);
    assert!(changes.contains(&(fx.key, v, false)));
    assert!(bank.take_category_changes().is_empty(), "only when changed");
    // Scripts mute or pause a parent: the child follows.
    bank.change_category(gid(CAT_MASTER), None, None, Some(true));
    bank.change_category(gid(CAT_MASTER), Some(0.5), None, None);
    let (v, paused) = bank.effective(gid(CAT_FX));
    assert!((v - 0.25).abs() < 1e-3 && paused);
    bank.change_category(gid(CAT_MASTER), None, Some(true), None);
    assert_eq!(bank.effective(gid(CAT_FX)).0, 0.0);
    assert!(!bank.take_category_changes().is_empty());
}

#[test]
fn picks_apply_position_only_to_attenuated_sounds() {
    let mut bank = SoundBank::new(world());
    let mut rng = Rng::new(1);
    let fire = bank.sound(gid(FIRE_SOUN)).unwrap();
    let (file, p) = fire.pick(&mut rng, Some(Vec3::X)).unwrap();
    assert_eq!(file, "sound/fx/amb/fire_lp.wav");
    assert_eq!(p.position, Some([1.0, 0.0, 0.0]));
    assert!(p.looping);
    // No output model: positional with the default attenuation.
    let room = bank.sound(gid(ROOM_LOOP)).unwrap();
    assert!(room.attenuation.is_some());
    assert_eq!(room.pick(&mut rng, None).unwrap().1.position, None);
}

#[test]
fn music_types_and_tracks_resolve() {
    let mut bank = SoundBank::new(world());
    let m = bank.music_type(gid(EXPLORE)).unwrap();
    assert_eq!((m.fade, m.tracks.clone()), (2.0, vec![gid(EXPLORE_TRACK)]));
    assert!(!m.in_order());
    assert!(bank.music_type(gid(DREAD)).unwrap().in_order());
    assert_eq!(
        *bank.track(gid(EXPLORE_TRACK)).unwrap(),
        Track::Single {
            file: "music/explore/explore_a.wav".into(),
            fade_out: 0.0
        }
    );
    assert_eq!(
        *bank.track(gid(DREAD_PALETTE)).unwrap(),
        Track::Palette {
            tracks: vec![gid(DREAD_TRACK)]
        }
    );
    assert_eq!(
        *bank.track(gid(QUIET)).unwrap(),
        Track::Silent { duration: 5.0 }
    );
}

#[test]
fn cells_read_their_markers_spaces_regions_and_music() {
    let w = world();
    let room = read_cell_sounds(&w, gid(ROOM));
    let markers: Vec<_> = room.emitters.iter().map(|e| e.reference).collect();
    assert_eq!(
        markers,
        vec![gid(FIRE_REF), gid(FAR_FIRE_REF)],
        "not disabled ones"
    );
    assert_eq!(room.emitters[0].position, Vec3::new(1000.0, 0.0, 0.0));
    assert_eq!(room.ambient, Some(gid(ROOM_LOOP)));
    assert_eq!(room.music, Some(gid(EXPLORE)));
    // The interior's acoustic space takes its sounds from a region.
    let sounds: Vec<_> = room.region_sounds.iter().map(|s| s.sound).collect();
    assert_eq!(sounds, vec![gid(DRIPS)]);
    let [cave] = room.spaces.as_slice() else {
        panic!("{:?}", room.spaces)
    };
    assert_eq!(cave.ambient, Some(gid(CAVE_LOOP)));
    assert!(
        matches!(cave.volume, Volume::Box { half, .. } if half == Vec3::new(200.0, 100.0, 100.0))
    );
    assert!(cave.contains(Vec3::new(150.0, 5050.0, 0.0)));
    assert!(!cave.contains(Vec3::new(0.0, 5150.0, 0.0)));

    let field = read_cell_sounds(&w, gid(FIELD));
    assert_eq!(field.music, Some(gid(DREAD)), "the region's music");
    let sounds: Vec<_> = field.region_sounds.iter().map(|s| s.sound).collect();
    assert_eq!(
        sounds,
        vec![gid(CAVE_LOOP), gid(BIRDS)],
        "pleasant weather only"
    );
}

#[test]
fn footstep_sets_pick_a_sound_per_tag_and_gait() {
    let w = world();
    let inside = read_foot_sounds(&w, gid(FSTS), true);
    assert_eq!(inside.sound("FootLeft", GAIT_WALK), Some(gid(STEP)));
    assert_eq!(inside.sound("footleft", GAIT_RUN), Some(gid(STEP)));
    assert_eq!(inside.sound("FootRight", GAIT_WALK), None);
    // Outside neither preferred material is there: the first entry.
    let outside = read_foot_sounds(&w, gid(FSTS), false);
    assert_eq!(outside.sound("FootLeft", GAIT_WALK), Some(gid(BIRDS)));
}

#[test]
fn markers_loop_near_the_listener_and_stop_away() {
    let mut a = audio();
    let cells = [gid(ROOM)];
    settle(&mut a, Vec3::ZERO, &cells, gid(ROOM));
    let fire = a.out.voice("sound/fx/amb/fire_lp.wav").expect("fire loop");
    let (_, p) = &a.out.playing[&fire];
    assert_eq!(p.position, Some([1000.0, 0.0, 0.0]));
    assert!(p.looping && p.fade_in > 0.0);
    assert_eq!(a.ambience.markers_playing(), 1, "the far one is silent");
    let fx = a.bank.category(gid(CAT_FX)).unwrap().key;
    assert_eq!(p.category, fx);
    assert!((a.out.categories[&fx].0 - 0.5).abs() < 1e-3);
    // The room's own acoustic space plays unpositioned.
    let room = a.out.voice("sound/fx/amb/room_lp.wav").expect("room loop");
    assert_eq!(a.out.playing[&room].1.position, None);
    // Walking out of range stops the marker.
    a.update(frame(Vec3::new(-3000.0, 0.0, 0.0), &cells, Some(gid(ROOM))));
    assert!(a.out.stopped.contains(&fire));
    assert_eq!(a.ambience.markers_playing(), 0);
    // Back in range it starts again.
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert_eq!(a.ambience.markers_playing(), 1);
    // A loop that dies on its own (a missing file) is not retried.
    let again = a.out.voice("sound/fx/amb/fire_lp.wav").unwrap();
    a.out.finish(again);
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert!(a.out.voice("sound/fx/amb/fire_lp.wav").is_none());
}

#[test]
fn placed_acoustic_spaces_take_over_inside_their_box() {
    let mut a = audio();
    let cells = [gid(ROOM)];
    settle(&mut a, Vec3::ZERO, &cells, gid(ROOM));
    assert_eq!(a.ambience.space_loop(), Some(gid(ROOM_LOOP)));
    let room = a.out.voice("sound/fx/amb/room_lp.wav").unwrap();
    a.update(frame(Vec3::new(0.0, 5000.0, 0.0), &cells, Some(gid(ROOM))));
    assert_eq!(a.ambience.space_loop(), Some(gid(CAVE_LOOP)));
    assert!(a.out.stopped.contains(&room));
    assert!(a.out.voice("sound/fx/amb/cave_lp.wav").is_some());
    // Unloading the cell silences everything of it.
    a.update(frame(Vec3::new(0.0, 5000.0, 0.0), &[], None));
    assert_eq!(a.ambience.space_loop(), None);
    assert_eq!(a.ambience.markers_playing(), 0);
}

#[test]
fn region_loops_play_and_one_shots_roll() {
    let mut a = audio();
    let cells = [gid(FIELD)];
    settle(&mut a, Vec3::ZERO, &cells, gid(FIELD));
    assert_eq!(a.ambience.region_loops(), 1);
    assert!(a.out.voice("sound/fx/amb/cave_lp.wav").is_some());
    // Birds (chance 1) play once per roll, around the listener.
    for _ in 0..105 {
        a.update(frame(Vec3::ZERO, &cells, Some(gid(FIELD))));
    }
    let birds: Vec<_> = a
        .out
        .played
        .iter()
        .filter(|(_, p)| p == "sound/fx/amb/birds.wav")
        .collect();
    assert_eq!(birds.len(), 1, "one roll in ~10.7 s");
    // Leaving the region stops its loop.
    a.update(frame(Vec3::ZERO, &cells, None));
    assert_eq!(a.ambience.region_loops(), 0);
}

#[test]
fn music_follows_the_location_and_the_script_stack() {
    let mut a = audio();
    let cells = [gid(ROOM), gid(FIELD)];
    settle(&mut a, Vec3::ZERO, &cells, gid(ROOM));
    assert_eq!(a.music.current(), Some(gid(EXPLORE)));
    let explore = a.out.voice("music/explore/explore_a.wav").expect("explore");
    let p = &a.out.playing[&explore].1;
    assert_eq!(
        (p.category, p.position, p.looping),
        (MUSIC_CATEGORY, None, false)
    );
    // A script's music type wins: the track fades out, the dread type
    // plays its tracks in order (5 s of silence, then the palette).
    a.requests(vec![SoundRequest::MusicAdd(gid(DREAD))], |_| None);
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert!(a.out.stopped.contains(&explore));
    assert_eq!(a.music.current(), Some(gid(DREAD)));
    for _ in 0..40 {
        a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    }
    assert!(
        a.out.voice("music/dread/dread_a.wav").is_none(),
        "still silent"
    );
    for _ in 0..30 {
        a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    }
    let dread = a.out.voice("music/dread/dread_a.wav").expect("dread");
    // Its track ends: after a gap the next (the silence) comes.
    a.out.finish(dread);
    for _ in 0..20 {
        a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    }
    assert!(a.out.voice("music/dread/dread_a.wav").is_none());
    // Removed: the location's music comes back; the field's region
    // music is the dread type.
    a.requests(vec![SoundRequest::MusicRemove(gid(DREAD))], |_| None);
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert_eq!(a.music.current(), Some(gid(EXPLORE)));
    a.update(frame(Vec3::ZERO, &cells, Some(gid(FIELD))));
    assert_eq!(a.music.current(), Some(gid(DREAD)));
}

#[test]
fn footsteps_play_at_the_feet_from_the_actors_set() {
    let mut a = audio();
    let actor = gid(0xB00);
    let step = |speed| Footstep {
        actor,
        event: "FootLeft".into(),
        feet: Vec3::new(10.0, 20.0, 0.0),
        speed,
    };
    let mut f = frame(Vec3::ZERO, &[], None);
    f.footsteps = vec![step(100.0)];
    a.update(f);
    // The actor's set is being read: the first steps are silent.
    assert!(a.out.played.is_empty());
    a.settle(Duration::from_secs(5));
    // This actor is no placed NPC: no set, so silent; give it one.
    a.feet.insert(
        actor,
        Some(Arc::new(read_foot_sounds(a.bank.world(), gid(FSTS), true))),
    );
    let mut f = frame(Vec3::ZERO, &[], None);
    f.footsteps = vec![step(100.0), step(400.0)];
    a.update(f);
    assert_eq!(a.stats.footsteps_heard, 2);
    let (id, path) = &a.out.played[0];
    assert_eq!(path, "sound/fx/step.wav");
    assert_eq!(a.out.playing[id].1.position, Some([10.0, 20.0, 0.0]));
    let mut f = frame(Vec3::ZERO, &[], None);
    f.footsteps = vec![Footstep {
        event: "FootRight".into(),
        ..step(100.0)
    }];
    a.update(f);
    assert_eq!(a.stats.footsteps_silent, 1);
}

#[test]
fn script_sounds_play_stop_and_report_their_end() {
    let mut a = audio();
    let marker = gid(0xC00);
    a.requests(
        vec![
            SoundRequest::Play {
                instance: 1,
                sound: gid(STEP_SOUN),
                source: Some(marker),
            },
            SoundRequest::Play {
                instance: 2,
                sound: gid(FIRE_SOUN),
                source: None,
            },
            SoundRequest::SetVolume {
                instance: 2,
                volume: 0.5,
            },
            // Not a sound: ends at once so a waiting script goes on.
            SoundRequest::Play {
                instance: 3,
                sound: gid(ROOM),
                source: None,
            },
        ],
        |r| (r == marker).then_some([1.0, 2.0, 3.0]),
    );
    let step = a.out.voice("sound/fx/step.wav").unwrap();
    let fire = a.out.voice("sound/fx/amb/fire_lp.wav").unwrap();
    assert_eq!(a.out.playing[&step].1.position, Some([1.0, 2.0, 3.0]));
    assert_eq!(a.out.volumes, vec![(fire, 0.5)]);
    assert_eq!(a.ended, vec![3]);
    a.requests(vec![SoundRequest::Stop { instance: 2 }], |_| None);
    assert!(a.out.stopped.contains(&fire));
    a.out.finish(step);
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.ended, vec![3, 2, 1]);
    assert_eq!((a.stats.script_plays, a.stats.script_unresolved), (2, 1));
    // Category changes reach the mixer.
    a.requests(
        vec![SoundRequest::Category {
            category: gid(CAT_FX),
            volume: Some(0.5),
            frequency: None,
            muted: None,
            paused: Some(true),
        }],
        |_| None,
    );
    a.update(frame(Vec3::ZERO, &[], None));
    let fx = a.bank.category(gid(CAT_FX)).unwrap().key;
    let (v, paused) = a.out.categories[&fx];
    assert!((v - 0.25).abs() < 1e-3 && paused);
}

#[test]
fn records_are_read_off_the_frame_and_used_once_read() {
    let (mut a, open) = audio_held();
    let cells = [gid(ROOM)];
    // Script plays wait for their sound's record; changes made meanwhile
    // apply when it plays, a stop ends it unplayed.
    a.requests(
        vec![
            SoundRequest::Play {
                instance: 1,
                sound: gid(STEP_SOUN),
                source: Some(gid(0xC00)),
            },
            SoundRequest::SetVolume {
                instance: 1,
                volume: 0.25,
            },
            SoundRequest::Play {
                instance: 2,
                sound: gid(FIRE_SOUN),
                source: None,
            },
            SoundRequest::Stop { instance: 2 },
        ],
        |_| Some([5.0, 0.0, 0.0]),
    );
    // However long the frame is late, the reads are held back.
    std::thread::sleep(Duration::from_millis(50));
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert!(a.out.played.is_empty(), "nothing is read in the frame");
    assert_eq!(a.ended, vec![2]);
    drop(open);
    for _ in 0..4 {
        a.settle(Duration::from_secs(5));
        a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    }
    assert_eq!(a.bank.pending(), 0);
    let step = a.out.voice("sound/fx/step.wav").expect("the script's play");
    assert_eq!(a.out.playing[&step].1.position, Some([5.0, 0.0, 0.0]));
    assert_eq!(a.out.volumes, vec![(step, 0.25)]);
    // The ambience, the room's music and its category came along.
    assert!(a.out.voice("sound/fx/amb/fire_lp.wav").is_some());
    assert!(a.out.voice("sound/fx/amb/room_lp.wav").is_some());
    assert!(a.out.voice("sound/fx/amb/drips_lp.wav").is_some());
    assert!(a.out.voice("music/explore/explore_a.wav").is_some());
    let fx = a.bank.category(gid(CAT_FX)).unwrap().key;
    assert!((a.out.categories[&fx].0 - 0.5).abs() < 1e-3);
}

#[test]
fn a_waiting_play_of_a_missing_sound_leaves_nothing_behind() {
    let (mut a, open) = audio_held();
    a.requests(
        vec![
            SoundRequest::Play {
                instance: 7,
                sound: gid(0xDEAD),
                source: Some(gid(0xC00)),
            },
            SoundRequest::SetVolume {
                instance: 7,
                volume: 0.5,
            },
        ],
        |_| Some([1.0, 0.0, 0.0]),
    );
    assert!(a.is_deferred(7));
    drop(open);
    a.settle(Duration::from_secs(5));
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.ended, vec![7], "the script goes on");
    assert!(a.out.played.is_empty());
    assert!(a.deferred.is_empty());
    assert!(a.deferred_at.is_empty());
    assert!(a.deferred_volume.is_empty());
}

#[test]
fn a_panicking_read_answers_missing_and_the_reader_goes_on() {
    let reader = Reader::spawn_with(|job| match job {
        Job::Record(Ask::Sound(id)) if id == gid(1) => panic!("a bad record"),
        other => missing_not_expected(other),
    });
    reader.ask(Job::Record(Ask::Sound(gid(1))));
    reader.ask(Job::Cell(gid(2)));
    let first = reader
        .take_timeout(Duration::from_secs(5))
        .expect("an answer");
    assert!(matches!(
        first,
        Done::Record(Answer::Sound(id, None, ref chain)) if id == gid(1) && chain.is_empty()
    ));
    let second = reader
        .take_timeout(Duration::from_secs(5))
        .expect("still reading");
    assert!(matches!(second, Done::Cell(ref c) if c.cell == gid(2) && c.music == Some(gid(3))));
}

/// A read that works (for the panic test).
fn missing_not_expected(job: Job) -> Done {
    match job {
        Job::Cell(cell) => {
            let Done::Cell(c) = super::read::missing(job) else {
                unreachable!()
            };
            let mut c = (*c).clone();
            c.cell = cell;
            c.music = Some(gid(3));
            Done::Cell(Arc::new(c))
        }
        other => super::read::missing(other),
    }
}

#[test]
fn forgotten_script_voices_end_their_instance() {
    let mut a = audio();
    let plays = (0..=MAX_SCRIPT_VOICES as i32)
        .map(|i| SoundRequest::Play {
            instance: i + 1,
            sound: gid(STEP_SOUN),
            source: None,
        })
        .collect();
    a.requests(plays, |_| None);
    // The oldest was forgotten: a PlayAndWait on it must not hang.
    assert_eq!(a.ended, vec![1]);
}

#[test]
fn the_listener_follows_the_frame() {
    let mut a = audio();
    a.update(frame(Vec3::new(1.0, 2.0, 3.0), &[], None));
    assert_eq!(a.out.listener.unwrap().position, [1.0, 2.0, 3.0]);
}

#[test]
fn engine_output_mixes_a_game_sound() {
    // The real engine behind the trait (manual backend, no device).
    let wav = |n: usize| {
        let mut d = Vec::new();
        let data: Vec<u8> = (0..n).flat_map(|_| 8192i16.to_le_bytes()).collect();
        d.extend(b"RIFF");
        d.extend((36 + data.len() as u32).to_le_bytes());
        d.extend(b"WAVEfmt ");
        d.extend(16u32.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(100u32.to_le_bytes());
        d.extend(200u32.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        d.extend(16u16.to_le_bytes());
        d.extend(b"data");
        d.extend((data.len() as u32).to_le_bytes());
        d.extend(data);
        d
    };
    let engine = Engine::new(
        sky_audio::EngineConfig {
            backend: sky_audio::Backend::Manual,
            sample_rate: 100,
            ..Default::default()
        },
        Arc::new(move |p: &str| (p == "sound/fx/step.wav").then(|| wav(50))),
    );
    // As the viewer runs: the record is read on the reader thread, the
    // play waits for it.
    let mut a = GameAudio::new(engine, world());
    a.requests(
        vec![SoundRequest::Play {
            instance: 7,
            sound: gid(STEP_SOUN),
            source: None,
        }],
        |_| None,
    );
    assert_eq!(a.out.active_voices(), 0, "the SOUN is being read");
    a.settle(Duration::from_secs(5));
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.out.active_voices(), 1);
    a.out.wait_loaded(Duration::from_secs(5));
    let mixed = a.out.render(100);
    assert!(mixed.iter().any(|s| s.abs() > 0.01));
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.ended, vec![7]);
}

#[test]
fn speech_plays_at_the_speaker_and_reports_how_it_ended() {
    let mut a = audio();
    let said = a.speak(
        "sound/voice/p.esm/femalenord/q_t_00012345_1.fuz",
        [10.0, 20.0, 30.0],
    );
    let (path, params) = &a.out.playing[&said];
    assert_eq!(path, "sound/voice/p.esm/femalenord/q_t_00012345_1.fuz");
    assert_eq!(params.position, Some([10.0, 20.0, 30.0]));
    assert!(!params.looping);
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.take_speech_ended(), vec![]);
    a.out.finish(said);
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.take_speech_ended(), vec![(said, true)]);
    assert_eq!(a.take_speech_ended(), vec![]);

    // A file that cannot be read.
    let missing = a.speak("sound/voice/p.esm/femalenord/none.fuz", [0.0; 3]);
    a.out.playing.remove(&missing);
    a.out.events.push(Event::Failed(missing, "no file".into()));
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.take_speech_ended(), vec![(missing, false)]);

    // Cutting a line off is not reported: the caller did it.
    let cut = a.speak("sound/voice/p.esm/femalenord/cut.fuz", [0.0; 3]);
    a.stop_speech(cut);
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.out.stopped, vec![cut]);
    assert_eq!(a.take_speech_ended(), vec![]);
}
