//! The game audio over a synthetic plugin and a recording output.

use super::bank::{Answer, Ask};
use super::bank::{MUSIC_CATEGORY, SingleTrack, TrackKind, VOICE_CATEGORY, sound_path};
use super::fake::FakeAudio;
use super::read::{GAIT_RUN, Volume, read_cell_sounds, read_foot_sounds, reading};
use super::*;
use crate::ai::AnimSound;
use sky_audio::Attenuation;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_records::sound::{LOOP, MUST_PALETTE, MUST_SILENT, MUST_SINGLE, SOPM_ATTENUATES};
use sky_world::testutil::world_of;
use std::sync::mpsc::{Sender, channel};

type Fake = FakeAudio;

const CAT_MASTER: u32 = 0x100;
const CAT_FX: u32 = 0x101;
const SOPM: u32 = 0x110;
const SOPM_PLACELESS: u32 = 0x111;
const SOPM_BROKEN: u32 = 0x112;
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
const COMBAT: u32 = 0x152;
const STINGER: u32 = 0x153;
const QUEUELESS: u32 = 0x154;
const ABRUPT: u32 = 0x155;
const WORD: u32 = 0x156;
const COMBAT_TRACK: u32 = 0x164;
const BOSS_TRACK: u32 = 0x165;
const STINGER_TRACK: u32 = 0x166;
/// The condition function the boss track runs
/// (`GetCombatTargetHasKeyword`).
const BOSS_FUNCTION: u16 = 707;
const STONE: u32 = 0x170;
const WOOD: u32 = 0x171;
const STONE_STEP: u32 = 0x172;
const WOOD_STEP: u32 = 0x173;
const IPDS: u32 = 0x174;
const FOOT_LEFT: u32 = 0x175;
const FOOT_LEFT_RUN: u32 = 0x176;
const FSTS: u32 = 0x177;
/// A material with no impact of its own, under wood.
const STAIRS: u32 = 0x178;
const REGION: u32 = 0x180;
/// The region the room's acoustic space takes its sounds from.
const ROOM_REGION: u32 = 0x181;
const ROOM_REVERB: u32 = 0x182;
const CAVE_REVERB: u32 = 0x183;
const ROOM: u32 = 0x900;
const FIELD: u32 = 0x901;
const FIRE_REF: u32 = 0xA00;
const CAVE_REF: u32 = 0xA01;
const FAR_FIRE_REF: u32 = 0xA02;
const DISABLED_FIRE_REF: u32 = 0xA03;
const DOOR: u32 = 0x190;
const CHEST: u32 = 0x191;
const LEVER: u32 = 0x192;
const HUMMING_DOOR: u32 = 0x193;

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

/// A condition item: `function == value`.
fn ctda(function: u16, value: f32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    sub(b"CTDA", &d)
}

/// `PNAM`: priority and ducking in dB.
fn musc_pnam(priority: u16, ducking_db: f32) -> Vec<u8> {
    let mut d = priority.to_le_bytes().to_vec();
    d.extend(((ducking_db * 100.0) as u16).to_le_bytes());
    sub(b"PNAM", &d)
}

fn music_type(
    id: u32,
    edid: &str,
    flags: u32,
    pnam: Vec<u8>,
    fade: f32,
    tracks: &[u32],
) -> Vec<u8> {
    record(
        b"MUSC",
        0,
        id,
        &[
            sub(b"EDID", &zstr(edid)),
            sub(b"FNAM", &u32s(&[flags])),
            pnam,
            sub(b"WNAM", &f32s(&[fade])),
            sub(b"TNAM", &u32s(tracks)),
        ]
        .concat(),
    )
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
            // 40% to the reverb.
            sub(b"NAM1", &[SOPM_ATTENUATES, 0, 0, 40]),
            sub(b"ANAM", &anam),
        ],
    ));
    // One without a place (as `SOMDialogue2D`), and one whose radius is
    // no number.
    f.extend(rec(
        b"SOPM",
        SOPM_PLACELESS,
        "SOMFlat",
        &[sub(b"NAM1", &[0, 0, 0, 0])],
    ));
    let mut broken = vec![0u8; 4];
    broken.extend(f32s(&[f32::NAN, f32::INFINITY]));
    broken.extend([100, 50, 25, 10, 0, 0, 0, 0]);
    f.extend(rec(
        b"SOPM",
        SOPM_BROKEN,
        "SOMBroken",
        &[
            sub(b"NAM1", &[SOPM_ATTENUATES, 0, 0, 0]),
            sub(b"ANAM", &broken),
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
                sub(b"BNAM", &u32s(&[ROOM_REVERB])),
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
                sub(b"BNAM", &u32s(&[CAVE_REVERB])),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"ASPC", 0, &aspc));
    let revb = |id: u32, edid: &str, decay_ms: u16| {
        let mut d = decay_ms.to_le_bytes().to_vec();
        d.extend(5000u16.to_le_bytes());
        // Room, room HF, reflections, reverb: dB.
        d.extend([0i8 as u8, (-6i8) as u8, (-20i8) as u8, (-6i8) as u8]);
        // HF ratio %, delays ms, diffusion %, density %, unknown.
        d.extend([50, 10, 20, 100, 80, 0]);
        record(
            b"REVB",
            0,
            id,
            &[sub(b"EDID", &zstr(edid)), sub(b"DATA", &d)].concat(),
        )
    };
    f.extend(group(
        *b"REVB",
        0,
        &[
            revb(ROOM_REVERB, "RoomReverb", 1200),
            revb(CAVE_REVERB, "CaveReverb", 4000),
        ]
        .concat(),
    ));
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
    use sky_records::sound::{
        MUSC_ABRUPT_TRANSITION, MUSC_CYCLE_TRACKS, MUSC_DOES_NOT_QUEUE, MUSC_DUCKS_CURRENT_TRACK,
        MUSC_PLAYS_ONE_SELECTION,
    };
    let musc = [
        musc,
        music_type(
            COMBAT,
            "MUSCombat",
            MUSC_DUCKS_CURRENT_TRACK | MUSC_CYCLE_TRACKS,
            musc_pnam(2, 100.0),
            9.0,
            &[BOSS_TRACK, COMBAT_TRACK],
        ),
        music_type(
            STINGER,
            "MUSDiscovery",
            MUSC_DUCKS_CURRENT_TRACK | MUSC_PLAYS_ONE_SELECTION,
            musc_pnam(3, 6.0),
            1.0,
            &[STINGER_TRACK],
        ),
        music_type(
            WORD,
            "MUSWord",
            MUSC_DUCKS_CURRENT_TRACK | MUSC_PLAYS_ONE_SELECTION,
            musc_pnam(1, 30.0),
            1.0,
            &[STINGER_TRACK],
        ),
        music_type(
            QUEUELESS,
            "MUSQueueless",
            MUSC_DOES_NOT_QUEUE,
            musc_pnam(60, 0.0),
            1.0,
            &[EXPLORE_TRACK],
        ),
        music_type(
            ABRUPT,
            "MUSAbrupt",
            MUSC_ABRUPT_TRANSITION,
            musc_pnam(1, 0.0),
            1.0,
            &[DREAD_TRACK],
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
    let mut lnam = f32s(&[2.0, 4.0]);
    lnam.extend(3u32.to_le_bytes());
    let must = [
        must,
        record(
            b"MUST",
            0,
            COMBAT_TRACK,
            &[
                sub(b"EDID", &zstr("MUSCombatA")),
                sub(b"CNAM", &u32s(&[MUST_SINGLE])),
                sub(b"ANAM", &zstr("Data\\Music\\Combat\\combat_a.wav")),
                sub(b"BNAM", &zstr("Data\\Music\\Combat\\combat_a_finale.wav")),
                sub(b"FNAM", &f32s(&[3.0, 6.0])),
                sub(b"LNAM", &lnam),
            ]
            .concat(),
        ),
        record(
            b"MUST",
            0,
            BOSS_TRACK,
            &[
                sub(b"EDID", &zstr("MUSCombatBoss")),
                sub(b"CNAM", &u32s(&[MUST_SINGLE])),
                sub(b"ANAM", &zstr("Data\\Music\\Combat\\boss.wav")),
                sub(b"CITC", &u32s(&[1])),
                ctda(BOSS_FUNCTION, 1.0),
            ]
            .concat(),
        ),
        record(
            b"MUST",
            0,
            STINGER_TRACK,
            &[
                sub(b"EDID", &zstr("MUSDiscoveryA")),
                sub(b"CNAM", &u32s(&[MUST_SINGLE])),
                sub(b"ANAM", &zstr("Data\\Music\\Special\\discovery.wav")),
            ]
            .concat(),
        ),
    ]
    .concat();
    f.extend(group(*b"MUST", 0, &must));
    // The default objects: the combat music.
    let mut dnam = b"BTMS".to_vec();
    dnam.extend(COMBAT.to_le_bytes());
    dnam.extend(*b"DOP2");
    dnam.extend(SOPM.to_le_bytes());
    f.extend(rec(
        b"DOBJ",
        super::bank::DEFAULT_OBJECTS,
        "DefaultObjectManager",
        &[sub(b"DNAM", &dnam)],
    ));
    let matt = [
        record(b"MATT", 0, STONE, &sub(b"EDID", &zstr("MaterialStone"))),
        record(b"MATT", 0, WOOD, &sub(b"EDID", &zstr("MaterialWood"))),
        record(
            b"MATT",
            0,
            STAIRS,
            &[
                sub(b"EDID", &zstr("MaterialWoodStairs")),
                sub(b"PNAM", &u32s(&[WOOD])),
                sub(b"MNAM", &zstr("MaterialStairsWood")),
            ]
            .concat(),
        ),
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
    let sounds = |sig: &[u8; 4], id, open: &[u8; 4], close: &[u8; 4]| {
        let subs = [sub(open, &u32s(&[BIRDS])), sub(close, &u32s(&[STEP_SOUN]))];
        rec(sig, id, "Thing", &subs)
    };
    f.extend(sounds(b"DOOR", DOOR, b"SNAM", b"ANAM"));
    f.extend(sounds(b"CONT", CHEST, b"SNAM", b"QNAM"));
    f.extend(sounds(b"ACTI", LEVER, b"VNAM", b"ZZZZ"));
    let loops = [sub(b"SNAM", &u32s(&[FIRE_SOUN]))];
    f.extend(rec(b"DOOR", HUMMING_DOOR, "Hums", &loops));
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
        world_dt: 0.1,
        cells,
        here,
        worldspace: None,
        footsteps: Vec::new(),
        runtime: None,
        weather: None,
    }
}

/// Runs frames until the cells are read.
fn settle(a: &mut GameAudio<Fake>, at: Vec3, cells: &[GlobalFormId], here: GlobalFormId) {
    a.update(frame(at, cells, Some(here)));
    a.settle(Duration::from_secs(5));
    a.update(frame(at, cells, Some(here)));
}

#[test]
fn music_goes_on_through_a_door_to_a_cell_still_read() {
    let mut a = audio();
    settle(&mut a, Vec3::ZERO, &[gid(ROOM)], gid(ROOM));
    let before = a.music.current();
    assert!(before.is_some());
    // The next cell is only asked for in this frame: not known yet.
    a.update(frame(Vec3::ZERO, &[gid(FIELD)], Some(gid(FIELD))));
    assert_eq!(a.music.current(), before);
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
        bank.track(gid(EXPLORE_TRACK)).unwrap().kind,
        TrackKind::Single(SingleTrack {
            file: "music/explore/explore_a.wav".into(),
            fade_out: 0.0,
            cues: Vec::new(),
            finale: None,
            loop_region: None,
        })
    );
    assert_eq!(
        bank.track(gid(DREAD_PALETTE)).unwrap().kind,
        TrackKind::Palette {
            tracks: vec![gid(DREAD_TRACK)]
        }
    );
    assert_eq!(
        bank.track(gid(QUIET)).unwrap().kind,
        TrackKind::Silent { duration: 5.0 }
    );
    // Cue points, a finale, a loop region and conditions.
    let combat = bank.music_type(gid(COMBAT)).unwrap();
    assert_eq!(
        (combat.priority, combat.ducking, combat.fade),
        (2, 100.0, 9.0)
    );
    assert!(combat.ducks() && combat.in_order() && !combat.abrupt());
    assert!(bank.music_type(gid(QUEUELESS)).unwrap().does_not_queue());
    assert!(bank.music_type(gid(ABRUPT)).unwrap().abrupt());
    assert!(bank.music_type(gid(STINGER)).unwrap().plays_one());
    let TrackKind::Single(t) = bank.track(gid(COMBAT_TRACK)).unwrap().kind.clone() else {
        panic!("a file track");
    };
    assert_eq!(t.cues, vec![3.0, 6.0]);
    assert_eq!(
        t.finale.as_deref(),
        Some("music/combat/combat_a_finale.wav")
    );
    assert_eq!(
        t.loop_region,
        Some(sky_audio::LoopRegion {
            begin: 2.0,
            end: 4.0,
            count: 3
        })
    );
    let boss = bank.track(gid(BOSS_TRACK)).unwrap();
    assert_eq!(boss.conditions.len(), 1);
    assert_eq!(boss.conditions[0].function, BOSS_FUNCTION);
    assert_eq!(
        bank.defaults().and_then(|d| d.combat_music),
        Some(gid(COMBAT))
    );
}

#[test]
fn cells_read_their_markers_spaces_regions_and_music() {
    let w = world();
    let room = read_cell_sounds(&w, gid(ROOM));
    let markers: Vec<_> = room.emitters.iter().map(|e| e.reference).collect();
    assert_eq!(
        markers,
        vec![gid(FIRE_REF), gid(FAR_FIRE_REF), gid(DISABLED_FIRE_REF)],
        "a disabled one too: a script may enable it"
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
        vec![gid(CAVE_LOOP), gid(BIRDS), gid(FIRE_LOOP)],
        "every weather class"
    );
    assert_eq!(field.region_sounds[2].flags, 4, "rainy");
}

#[test]
fn region_sounds_follow_the_weather_class_and_the_weather_plays_its_loops_and_thunder() {
    use sky_records::sound::{REGION_SOUND_PLEASANT, REGION_SOUND_RAINY};
    let mut a = audio();
    let cells = [gid(FIELD)];
    let weather = |class, gain: f32, thunder: bool| crate::sky::WeatherSounds {
        loops: vec![(gid(ROOM_LOOP), gain)],
        class,
        thunder: if thunder {
            vec![gid(BIRDS)]
        } else {
            Vec::new()
        },
    };
    let mut f = frame(Vec3::ZERO, &cells, Some(gid(FIELD)));
    f.weather = Some(weather(REGION_SOUND_PLEASANT, 1.0, false));
    a.update(f);
    a.settle(Duration::from_secs(5));
    let mut f = frame(Vec3::ZERO, &cells, Some(gid(FIELD)));
    f.weather = Some(weather(REGION_SOUND_PLEASANT, 1.0, false));
    a.update(f);
    assert!(a.out.voice("sound/fx/amb/cave_lp.wav").is_some());
    assert!(a.out.voice("sound/fx/amb/fire_lp.wav").is_none());
    let rain = a
        .out
        .voice("sound/fx/amb/room_lp.wav")
        .expect("the weather loop");
    assert_eq!(a.weather.loops_playing(), 1);
    // Rain: the rainy region loop plays, the pleasant one stops; the
    // weather loop follows its gain; a strike's thunder plays.
    let mut f = frame(Vec3::ZERO, &cells, Some(gid(FIELD)));
    f.weather = Some(weather(REGION_SOUND_RAINY, 0.5, true));
    a.update(f);
    assert!(a.out.voice("sound/fx/amb/cave_lp.wav").is_none());
    assert!(a.out.voice("sound/fx/amb/fire_lp.wav").is_some());
    assert_eq!(
        a.out.volumes.iter().rev().find(|v| v.0 == rain),
        Some(&(rain, 0.5))
    );
    assert_eq!(a.weather.thunder_played, 1);
    assert!(a.out.voice("sound/fx/amb/birds.wav").is_some());
    // Indoors (no weather): the loop stops.
    a.update(frame(Vec3::ZERO, &cells, Some(gid(FIELD))));
    assert!(!a.out.is_active(rain));
    assert_eq!(a.weather.loops_playing(), 0);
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

/// A word wall's script enables its chant and disables it once the word
/// is learned.
#[test]
fn markers_follow_what_scripts_enable_and_disable() {
    let mut a = audio();
    let cells = [gid(ROOM)];
    settle(&mut a, Vec3::ZERO, &cells, gid(ROOM));
    let log = sky_papyrus::MemoryLog::default();
    let mut rt = Runtime::new(world(), sky_papyrus::MemorySource::default(), log);
    let at = |a: &mut GameAudio<Fake>, rt: &mut Runtime| {
        let mut f = frame(Vec3::ZERO, &cells, Some(gid(ROOM)));
        f.runtime = Some(rt);
        a.update(f);
        a.ambience.markers_playing()
    };
    // The near one and the initially disabled one share the place's sound.
    assert_eq!(at(&mut a, &mut rt), 1);
    let fire = a.out.voice("sound/fx/amb/fire_lp.wav").expect("fire loop");
    rt.set_disabled(gid(FIRE_REF), true);
    assert_eq!(at(&mut a, &mut rt), 0);
    assert!(a.out.stopped.contains(&fire));
    rt.set_disabled(gid(DISABLED_FIRE_REF), false);
    assert_eq!(at(&mut a, &mut rt), 1);
    // One stopped this way plays again, not taken for a loop that died.
    rt.set_disabled(gid(FIRE_REF), false);
    rt.set_disabled(gid(DISABLED_FIRE_REF), true);
    assert_eq!(at(&mut a, &mut rt), 1);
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
    // Its reverb too.
    assert_eq!(a.out.reverb.map(|r| r.decay), Some(4.0));
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert_eq!(a.out.reverb.map(|r| r.decay), Some(1.2));
    a.update(frame(Vec3::new(0.0, 5000.0, 0.0), &cells, Some(gid(ROOM))));
    // Unloading the cell silences everything of it.
    a.update(frame(Vec3::new(0.0, 5000.0, 0.0), &[], None));
    assert_eq!(a.ambience.space_loop(), None);
    assert_eq!(a.ambience.markers_playing(), 0);
    assert_eq!(a.out.reverb, None);
}

#[test]
fn reverbs_and_reverb_sends_are_read() {
    let w = world();
    let room = read_cell_sounds(&w, gid(ROOM));
    let r = room.reverb.expect("the room's reverb");
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    assert!(near(r.decay, 1.2) && near(r.hf_ratio, 0.5) && near(r.hf_reference, 5000.0));
    assert!(near(r.room, 1.0) && near(r.room_hf, 0.501_187) && near(r.reflections, 0.1));
    assert!(near(r.reflections_delay, 0.01) && near(r.reverb_delay, 0.02));
    assert!(near(r.diffusion, 1.0) && near(r.density, 0.8));
    assert_eq!(room.spaces[0].reverb.map(|r| r.decay), Some(4.0));
    assert_eq!(read_cell_sounds(&w, gid(FIELD)).reverb, None);
    // The output model's send goes with every play.
    let mut bank = SoundBank::new(w);
    let fire = bank.sound(gid(FIRE_SOUN)).unwrap();
    assert!(near(fire.reverb_send, 0.4));
    let mut rng = Rng::new(1);
    assert!(near(fire.pick(&mut rng, None).unwrap().1.reverb_send, 0.4));
    assert_eq!(bank.sound(gid(ROOM_LOOP)).unwrap().reverb_send, 0.0);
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
fn a_load_stops_what_scripts_played_pushed_and_changed() {
    let mut a = audio();
    let cells = [gid(ROOM)];
    settle(&mut a, Vec3::ZERO, &cells, gid(ROOM));
    a.requests(
        vec![
            SoundRequest::Play {
                instance: 1,
                sound: gid(FIRE_SOUN),
                source: None,
            },
            SoundRequest::MusicAdd(gid(DREAD)),
            SoundRequest::Category {
                category: gid(CAT_FX),
                volume: Some(0.5),
                frequency: None,
                muted: None,
                paused: None,
            },
        ],
        |_| None,
    );
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert_eq!(a.music.current(), Some(gid(DREAD)));
    let voice = a.script_voices[&1];
    let key = a.bank.category(gid(CAT_FX)).expect("category").key;
    let changed = a.out.categories[&key].0;
    a.forget_game();
    assert!(a.out.stopped.contains(&voice));
    assert!(a.script_voices.is_empty() && a.script_instances.is_empty());
    a.update(frame(Vec3::ZERO, &cells, Some(gid(ROOM))));
    assert_eq!(a.music.current(), Some(gid(EXPLORE)));
    assert_eq!(a.out.categories[&key].0, changed * 2.0);
}

#[test]
fn doors_and_containers_are_heard_once_their_records_are_read() {
    let mut a = audio();
    let at = Vec3::new(5.0, 6.0, 7.0);
    let none: [GlobalFormId; 0] = [];
    let heard = |a: &mut GameAudio<Fake>| {
        a.update(frame(Vec3::ZERO, &none, None));
        a.settle(Duration::from_secs(5));
        a.update(frame(Vec3::ZERO, &none, None));
        a.settle(Duration::from_secs(5));
        a.update(frame(Vec3::ZERO, &none, None));
        let out = &mut a.out;
        let played = std::mem::take(&mut out.played);
        for (id, _) in &played {
            assert_eq!(out.playing[id].1.position, Some(at.to_array()));
        }
        played.into_iter().map(|p| p.1).collect::<Vec<_>>()
    };
    a.play_object(gid(DOOR), Act::Open, at);
    let open = heard(&mut a);
    assert_eq!(open.len(), 1, "{open:?}");
    a.play_object(gid(DOOR), Act::Close, at);
    let close = heard(&mut a);
    assert_eq!(close.len(), 1);
    assert_ne!(open, close);
    // A container: once as its menu comes up, once as it goes.
    let chest = Some((gid(0xB00), gid(CHEST), at));
    a.show_container(chest);
    a.show_container(chest);
    assert_eq!(heard(&mut a), open);
    a.show_container(None);
    a.show_container(None);
    assert_eq!(heard(&mut a), close);
    // Up when another game is loaded: it goes without a sound.
    a.show_container(chest);
    heard(&mut a);
    a.forget_game();
    a.show_container(None);
    assert!(heard(&mut a).is_empty());
    // An activator's, as it is activated.
    a.play_object(gid(LEVER), Act::Activate, at);
    assert_eq!(heard(&mut a), open);
    // Out of earshot is not started, nor a looping sound of a thing, which
    // nothing would stop: read or not yet.
    for _ in 0..2 {
        a.play_object(gid(DOOR), Act::Open, Vec3::new(90_000.0, 0.0, 0.0));
        a.play_object(gid(HUMMING_DOOR), Act::Open, at);
        assert!(heard(&mut a).is_empty());
    }
    // A record with no such sounds, and more asks than are kept.
    for _ in 0..100 {
        a.play_object(gid(ROOM_SPACE), Act::Open, at);
    }
    assert!(a.objects.waiting.len() <= MAX_QUEUED);
    assert!(heard(&mut a).is_empty());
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
        ground: Ground::Unknown,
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
fn footsteps_sound_of_the_material_under_them() {
    use sky_records::sound::havok_material_id;
    let mut a = audio();
    let actor = gid(0xB00);
    // Indoors first (entering clears the sets read for outdoors).
    a.update(frame(Vec3::ZERO, &[], None));
    a.feet.insert(
        actor,
        Some(Arc::new(read_foot_sounds(a.bank.world(), gid(FSTS), true))),
    );
    let materials = a.bank.materials().expect("read at once");
    assert_eq!(
        materials.by_havok.get(&havok_material_id("MaterialWood")),
        Some(&gid(WOOD))
    );
    assert_eq!(
        materials.chain(gid(STAIRS)),
        vec![gid(STAIRS), gid(WOOD)],
        "named by MNAM, under its parent"
    );
    let step = |ground| Footstep {
        actor,
        event: "FootLeft".into(),
        feet: Vec3::ZERO,
        speed: 100.0,
        ground,
    };
    let played = |a: &mut GameAudio<Fake>, ground| {
        let mut f = frame(Vec3::ZERO, &[], None);
        f.footsteps = vec![step(ground)];
        let before = a.out.played.len();
        a.update(f);
        a.out.played[before..]
            .iter()
            .map(|p| p.1.clone())
            .collect::<Vec<_>>()
    };
    // Wood under the foot: the wood impact's sound, not the stone one
    // an unknown ground indoors gets.
    let wood = Ground::Havok(havok_material_id("materialwood"));
    assert_eq!(played(&mut a, wood), vec!["sound/fx/amb/birds.wav"]);
    assert_eq!(played(&mut a, Ground::Unknown), vec!["sound/fx/step.wav"]);
    // A material without an impact takes its parent's.
    let stairs = Ground::Havok(havok_material_id("MaterialStairsWood"));
    assert_eq!(played(&mut a, stairs), vec!["sound/fx/amb/birds.wav"]);
    // A material no record has: the default.
    assert_eq!(played(&mut a, Ground::Havok(1)), vec!["sound/fx/step.wav"]);
    assert_eq!(a.stats.footsteps_on_material, 2);
    // Indoors there is no landscape to look up.
    assert_eq!(played(&mut a, Ground::Land), vec!["sound/fx/step.wav"]);
}

#[test]
fn land_materials_are_looked_up_by_quadrant_and_point() {
    let mut points = vec![None; 4 * 289];
    // Quadrant 3 (north-east), row 2, column 1.
    points[3 * 289 + 2 * 17 + 1] = Some(gid(STONE));
    points[0] = Some(gid(WOOD));
    let land = super::read::LandMaterials { points };
    assert_eq!(land.at(2048.0 + 128.0, 2048.0 + 256.0), Some(gid(STONE)));
    assert_eq!(land.at(2048.0 + 150.0, 2048.0 + 230.0), Some(gid(STONE)));
    assert_eq!(land.at(10.0, 10.0), Some(gid(WOOD)));
    assert_eq!(land.at(300.0, 10.0), None);
    assert_eq!(super::read::LandMaterials::default().at(0.0, 0.0), None);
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
fn the_players_volumes_reach_categories_music_and_speech_at_once() {
    let mut a = audio();
    let fx = gid(CAT_FX);
    let key = a.bank.category(fx).expect("category").key;
    let before = a.bank.effective(fx).0;
    let sliders = [
        (fx, ("AudioCategorySFX", 0.5)),
        (gid(0x900), ("AudioCategoryMUS", 0.25)),
    ];
    a.set_user_volumes(0.5, &sliders.into_iter().collect());
    let heard = |a: &GameAudio<Fake>, key| a.out.categories[&key].0;
    assert!((heard(&a, key) - before * 0.25).abs() < 1e-6);
    assert_eq!(heard(&a, 0), 0.5);
    assert_eq!(heard(&a, MUSIC_CATEGORY), 0.125);
    assert_eq!(heard(&a, VOICE_CATEGORY), 0.5);
    let said = a.speak("sound/voice/a.fuz", Some([0.0; 3]), None);
    assert_eq!(a.out.playing[&said].1.category, VOICE_CATEGORY);
}

#[test]
fn held_voices_stay_held_when_the_volumes_change() {
    let mut a = audio();
    let heard = |a: &GameAudio<Fake>| a.out.categories[&VOICE_CATEGORY];
    let sliders = [(gid(0x901), ("AudioCategoryVOCGeneral", 0.5))];
    a.set_user_volumes(1.0, &sliders.into_iter().collect());
    a.hold_voices(true);
    assert_eq!(heard(&a), (0.5, true));
    // The settings are changed in the menu that holds them.
    a.set_user_volumes(0.5, &sliders.into_iter().collect());
    assert_eq!(heard(&a), (0.25, true));
    a.hold_voices(false);
    assert_eq!(heard(&a), (0.25, false));
}

#[test]
fn a_line_falls_off_as_its_output_model_says() {
    let mut a = audio();
    let range = |m: Option<Attenuation>| m.map(|m| (m.min, m.max));
    // The dialogue output model, and a response's override of it.
    assert_eq!(range(a.voice_model(None)), Some((100.0, 2000.0)));
    assert_eq!(a.voice_model(Some(gid(SOPM_PLACELESS))), None);
    let broken = a.voice_model(Some(gid(SOPM_BROKEN))).expect("placed");
    assert!(broken.min.is_finite() && broken.max.is_finite());
    let flat = a.speak(
        "sound/voice/a.fuz",
        Some([1.0; 3]),
        Some(gid(SOPM_PLACELESS)),
    );
    assert_eq!(a.out.playing[&flat].1.position, None);
    // In the player's head: no place, though its model attenuates.
    let inside = a.speak("sound/voice/a.fuz", None, None);
    assert_eq!(a.out.playing[&inside].1.position, None);
}

#[test]
fn speech_plays_at_the_speaker_and_reports_how_it_ended() {
    let mut a = audio();
    let said = a.speak(
        "sound/voice/p.esm/femalenord/q_t_00012345_1.fuz",
        Some([10.0, 20.0, 30.0]),
        None,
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
    let missing = a.speak(
        "sound/voice/p.esm/femalenord/none.fuz",
        Some([0.0; 3]),
        None,
    );
    a.out.playing.remove(&missing);
    a.out.events.push(Event::Failed(missing, "no file".into()));
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.take_speech_ended(), vec![(missing, false)]);

    // Cutting a line off is not reported: the caller did it.
    let cut = a.speak("sound/voice/p.esm/femalenord/cut.fuz", Some([0.0; 3]), None);
    a.stop_speech(cut);
    a.update(frame(Vec3::ZERO, &[], None));
    assert_eq!(a.out.stopped, vec![cut]);
    assert_eq!(a.take_speech_ended(), vec![]);
}

/// Music over the synthetic plugin, records read at once.
struct MusicRig {
    music: Music,
    out: Fake,
    bank: SoundBank,
    rng: Rng,
}

impl MusicRig {
    fn new() -> MusicRig {
        MusicRig {
            music: Music::default(),
            out: Fake::default(),
            bank: SoundBank::new(world()),
            rng: Rng::new(7),
        }
    }

    /// `frames` frames of 0.1 s; the boss track's condition fails.
    fn run(&mut self, frames: usize, location: Option<u32>, combat: Option<u32>) {
        let pass = |c: &[sky_conditions::Cond]| c.iter().all(|c| c.function != BOSS_FUNCTION);
        for _ in 0..frames {
            self.music.update(
                &mut self.out,
                &mut self.bank,
                &mut self.rng,
                &music::MusicInput {
                    location: location.map(gid),
                    combat: combat.map(gid),
                    pass: &pass,
                    dt: 0.1,
                },
            );
        }
    }

    /// The last volume set on `v`, else the one it started with.
    fn volume(&self, v: VoiceId) -> f32 {
        self.out
            .volumes
            .iter()
            .rev()
            .find(|(id, _)| *id == v)
            .map(|x| x.1)
            .unwrap_or_else(|| self.out.playing[&v].1.volume)
    }
}

#[test]
fn a_track_is_heard_through_its_loop_region() {
    use music::file_position;
    let r = Some(sky_audio::LoopRegion {
        begin: 2.0,
        end: 4.0,
        count: 3,
    });
    assert_eq!(file_position(3.0, r), 3.0);
    assert_eq!(file_position(5.0, r), 3.0, "once back to the start");
    assert_eq!(file_position(9.5, r), 3.5, "the third time round");
    assert_eq!(file_position(11.0, r), 5.0, "then on");
    assert_eq!(file_position(11.0, None), 11.0);
}

#[test]
fn combat_music_ducks_the_location_then_hands_back_at_a_cue_with_its_finale() {
    let mut m = MusicRig::new();
    m.run(2, Some(EXPLORE), None);
    let explore = m.out.voice("music/explore/explore_a.wav").expect("explore");
    // Combat: the explore track goes on, lowered by the combat type's
    // ducking; the boss track's condition fails, the next track plays
    // with its loop region.
    m.run(2, Some(EXPLORE), Some(COMBAT));
    assert_eq!(m.music.current(), Some(gid(COMBAT)));
    assert_eq!(m.music.ducked(), Some(gid(EXPLORE)));
    assert!((m.volume(explore) - music::MUSIC_VOLUME * bank::db_to_gain(100.0)).abs() < 1e-9);
    assert!(m.out.voice("music/combat/boss.wav").is_none());
    let combat = m.out.voice("music/combat/combat_a.wav").expect("combat");
    assert_eq!(
        m.out.playing[&combat].1.loop_region.map(|r| r.count),
        Some(3)
    );
    // Combat ends: the track plays on to its next cue point (3 s in)...
    m.run(10, Some(EXPLORE), None);
    assert_eq!(m.music.current(), Some(gid(COMBAT)));
    assert_eq!(m.music.switching_to(), Some(gid(EXPLORE)));
    assert!(m.out.is_active(combat));
    // ...where it stops, its finale plays and the explore track comes
    // back up.
    m.run(25, Some(EXPLORE), None);
    assert!(!m.out.is_active(combat));
    assert!(m.out.voice("music/combat/combat_a_finale.wav").is_some());
    assert_eq!(m.music.finales_started, 1);
    assert_eq!(m.music.current(), Some(gid(EXPLORE)));
    assert_eq!(m.music.ducked(), None);
    assert!(m.out.is_active(explore));
    assert_eq!(m.volume(explore), music::MUSIC_VOLUME);
}

#[test]
fn a_ducking_stinger_plays_once_over_the_track_then_leaves() {
    let mut m = MusicRig::new();
    m.run(2, Some(EXPLORE), None);
    let explore = m.out.voice("music/explore/explore_a.wav").expect("explore");
    m.music.add(gid(STINGER));
    m.run(2, Some(EXPLORE), None);
    assert_eq!(m.music.current(), Some(gid(STINGER)));
    assert!((m.volume(explore) - music::MUSIC_VOLUME * bank::db_to_gain(6.0)).abs() < 1e-6);
    let sting = m.out.voice("music/special/discovery.wav").expect("stinger");
    m.out.finish(sting);
    m.run(2, Some(EXPLORE), None);
    assert_eq!(m.music.current(), Some(gid(EXPLORE)));
    assert!(m.out.is_active(explore), "the same track goes on");
    assert_eq!(m.volume(explore), music::MUSIC_VOLUME);
    m.run(30, Some(EXPLORE), None);
    assert_eq!(
        m.out
            .played
            .iter()
            .filter(|(_, p)| p.ends_with("discovery.wav"))
            .count(),
        1
    );
}

#[test]
fn a_higher_ducking_type_plays_at_once_over_combat_music() {
    let mut m = MusicRig::new();
    m.run(2, Some(EXPLORE), None);
    let explore = m.out.voice("music/explore/explore_a.wav").expect("explore");
    m.run(2, Some(EXPLORE), Some(COMBAT));
    let combat = m.out.voice("music/combat/combat_a.wav").expect("combat");
    m.music.add(gid(WORD));
    m.run(2, Some(EXPLORE), Some(COMBAT));
    assert_eq!(
        m.music.current(),
        Some(gid(WORD)),
        "no wait for a cue point"
    );
    assert!(m.out.is_active(combat) && m.out.is_active(explore));
    let sting = m
        .out
        .voice("music/special/discovery.wav")
        .expect("the word's");
    m.out.finish(sting);
    m.run(2, Some(EXPLORE), Some(COMBAT));
    assert_eq!(m.music.current(), Some(gid(COMBAT)));
    assert_eq!(m.volume(combat), music::MUSIC_VOLUME);
    assert_eq!(m.music.ducked(), Some(gid(EXPLORE)));
    assert!(m.volume(explore) < music::MUSIC_VOLUME);
}

#[test]
fn an_abrupt_type_cuts_in_and_a_type_that_does_not_queue_is_dropped() {
    let mut m = MusicRig::new();
    m.run(2, Some(EXPLORE), Some(COMBAT));
    m.run(2, Some(EXPLORE), Some(COMBAT));
    let combat = m.out.voice("music/combat/combat_a.wav").expect("combat");
    // Priority 1 beats combat, at once: no cue point, no finale.
    m.music.add(gid(ABRUPT));
    m.run(1, Some(EXPLORE), Some(COMBAT));
    assert_eq!(m.music.current(), Some(gid(ABRUPT)));
    assert!(!m.out.is_active(combat));
    assert_eq!(m.music.finales_started, 0);
    m.music.remove(gid(ABRUPT));
    m.run(1, Some(EXPLORE), None);
    assert_eq!(m.music.current(), Some(gid(EXPLORE)));
    // Priority 60 loses to the location's 50: dropped, it does not play
    // once the location has no music.
    m.music.add(gid(QUEUELESS));
    m.run(1, Some(EXPLORE), None);
    m.run(1, None, None);
    assert_eq!(m.music.current(), None);
    // A type that queues waits for its turn.
    m.music.add(gid(DREAD));
    m.run(1, None, Some(COMBAT));
    assert_eq!(m.music.current(), Some(gid(COMBAT)));
    // It is not abrupt: it waits for the combat track's cue point.
    m.run(1, None, None);
    assert_eq!(m.music.switching_to(), Some(gid(DREAD)));
    m.run(40, None, None);
    assert_eq!(m.music.current(), Some(gid(DREAD)));
}

/// The quadratic reference: every layer's share, then the first largest.
fn top_layer_naive(opacities: &[f32]) -> usize {
    let mut weights = vec![1.0f32];
    for &a in opacities {
        let a = a.clamp(0.0, 1.0);
        for w in weights.iter_mut() {
            *w *= 1.0 - a;
        }
        weights.push(a);
    }
    (0..weights.len()).fold(
        0,
        |best, k| if weights[k] > weights[best] { k } else { best },
    )
}

#[test]
fn top_layer_picks_the_layer_that_shows_most() {
    use super::read::top_layer;
    let top = |o: &[f32]| top_layer(o.iter().copied());
    assert_eq!(top(&[]), 0);
    assert_eq!(top(&[0.0]), 0);
    assert_eq!(top(&[0.25]), 0);
    // Half and half: the tie goes to the lower layer.
    assert_eq!(top(&[0.5]), 0);
    assert_eq!(top(&[0.75]), 1);
    assert_eq!(top(&[1.0, 0.5]), 1);
    assert_eq!(top(&[1.0, 0.75]), 2);
    assert_eq!(top(&[1.0, 0.25, 0.25]), 1);
    // Out-of-range opacities clamp; NaN counts as transparent.
    assert_eq!(top(&[2.0, -1.0]), 1);
    assert_eq!(top(&[f32::NAN]), 0);
    // Dyadic opacities keep every product exact, so the linear walk must
    // agree with the quadratic reference everywhere.
    let steps = [0.0, 0.125, 0.25, 0.5, 0.75, 0.875, 1.0];
    let mut seed = 0x2545_f491u32;
    for len in 0..7 {
        for _ in 0..400 {
            let o: Vec<f32> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    steps[seed as usize % steps.len()]
                })
                .collect();
            assert_eq!(top(&o), top_layer_naive(&o), "{o:?}");
        }
    }
}

#[test]
fn top_layer_is_linear_in_the_layer_count() {
    // A corrupt LAND with tens of thousands of layers must not stall the
    // reader: the quadratic walk would take minutes here.
    // Transparent layers leave everything uncovered, so no early stop.
    let o = vec![0.0f32; 200_000];
    let t = cpu_time::ThreadTime::now();
    for _ in 0..16 {
        std::hint::black_box(super::read::top_layer(o.iter().copied()));
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn animations_name_their_sounds_in_the_event() {
    use cues::{CueKind, sound_cue};
    assert_eq!(
        sound_cue("SoundPlay.WPNBowFire"),
        Some((CueKind::Play, "WPNBowFire"))
    );
    assert_eq!(sound_cue("soundStop.X"), Some((CueKind::Stop, "X")));
    assert_eq!(sound_cue("SoundRelease.X"), Some((CueKind::Release, "X")));
    let swing = |left| CueKind::Weapon {
        act: Act::Swing,
        left,
    };
    assert_eq!(sound_cue("weaponSwing").map(|c| c.0), Some(swing(false)));
    assert_eq!(sound_cue("weaponLeftSwing").map(|c| c.0), Some(swing(true)));
    // Not of the one whose graph it is, or no name.
    for other in [
        "SoundPlay",
        "SoundPlay.",
        "2_SoundPlay.X",
        "NPCSoundPlay.X",
        "FootLeft",
    ] {
        assert_eq!(sound_cue(other), None, "{other}");
    }
}

fn cue(actor: u32, kind: cues::CueKind, name: &str) -> AnimSound {
    AnimSound {
        actor: gid(actor),
        kind,
        name: name.to_owned(),
    }
}

/// Asks, reads what is asked, and gives the frame that follows.
fn cued(a: &mut GameAudio<Fake>, new: Vec<AnimSound>, at: Option<Vec3>) {
    a.play_cues(new, &|_, _| at, &|_, _| None, Vec3::ZERO, 0.0);
    for _ in 0..3 {
        a.settle(Duration::from_secs(5));
        let mut f = frame(Vec3::ZERO, &[], None);
        f.dt = 0.0;
        a.update(f);
        a.play_cues(Vec::new(), &|_, _| at, &|_, _| None, Vec3::ZERO, 0.0);
    }
    // Long enough for the same event to count again.
    a.play_cues(Vec::new(), &|_, _| at, &|_, _| None, Vec3::ZERO, 1.0);
}

#[test]
fn an_animations_sound_plays_once_where_its_actor_is_if_it_can_be_heard() {
    use cues::CueKind::Play;
    let mut a = audio();
    let at = Vec3::new(10.0, 20.0, 0.0);
    cued(
        &mut a,
        vec![cue(0xB00, Play, "STEP"), cue(0xB00, Play, "NoSuch")],
        Some(at),
    );
    assert_eq!((a.stats.cues_raised, a.stats.cues_heard), (2, 1));
    let (id, path) = a.out.played[0].clone();
    assert_eq!(path, "sound/fx/step.wav");
    assert_eq!(a.out.playing[&id].1.position, Some(at.to_array()));
    // Out of earshot, and of an actor that is gone: nothing.
    cued(&mut a, vec![cue(0xB00, Play, "Step")], Some(Vec3::X * 1e6));
    cued(&mut a, vec![cue(0xB00, Play, "Step")], None);
    assert_eq!(a.out.played.len(), 1);
}

#[test]
fn a_bare_fists_swing_is_not_the_other_hands_weapons() {
    let asks = |held_left: bool, act, left| {
        let mut a = audio();
        let weapon = |_, left| (left == held_left).then_some(gid(0xE00));
        let new = vec![cue(0xB00, cues::CueKind::Weapon { act, left }, "weapon")];
        a.play_cues(new, &|_, _| Some(Vec3::X), &weapon, Vec3::ZERO, 0.0);
        a.objects.waiting.len()
    };
    assert_eq!(asks(true, Act::Swing, false), 0, "a right fist");
    assert_eq!(asks(false, Act::Swing, true), 0, "a left fist");
    assert_eq!(asks(true, Act::Swing, true), 1);
    assert_eq!(asks(false, Act::Swing, false), 1);
    // One event draws or sheathes for both hands.
    assert_eq!(asks(true, Act::Draw, false), 1);
    assert_eq!(asks(true, Act::Sheathe, false), 1);
}

#[test]
fn the_dead_still_cry_out_but_keep_no_loop() {
    let mut a = audio();
    let dead = |_, looping: bool| (!looping).then_some(Vec3::X);
    let both = |k| vec![cue(0xB00, k, "Step"), cue(0xB00, k, "Fire")];
    for _ in 0..3 {
        let new = both(cues::CueKind::Play);
        a.play_cues(new, &dead, &|_, _| None, Vec3::ZERO, 1.0);
        a.settle(Duration::from_secs(5));
        a.update(frame(Vec3::ZERO, &[], None));
    }
    assert!(!a.out.played.is_empty());
    let loops = a.out.played.iter().filter(|p| p.1.contains("fire")).count();
    assert_eq!(loops, 0, "{:?}", a.out.played);
}

#[test]
fn an_animations_loop_plays_once_until_stopped_released_or_its_actor_goes() {
    use cues::CueKind::{Play, Release, Stop};
    let at = Some(Vec3::X);
    let loop_of = |a: &GameAudio<Fake>| a.out.playing.len();
    let mut a = audio();
    for ends in [Stop, Release] {
        cued(&mut a, vec![cue(0xB00, Play, "Fire")], at);
        cued(&mut a, vec![cue(0xB00, Play, "fire")], at);
        assert_eq!(loop_of(&a), 1, "once per actor");
        // Another's stop is not this one's.
        cued(&mut a, vec![cue(0xB01, ends, "Fire")], at);
        assert_eq!(loop_of(&a), 1);
        cued(&mut a, vec![cue(0xB00, ends, "Fire")], at);
        assert_eq!(loop_of(&a), 0, "{ends:?}");
    }
    // A release lets a one-shot run out; a stop cuts it.
    cued(&mut a, vec![cue(0xB00, Play, "Step")], at);
    cued(&mut a, vec![cue(0xB00, Release, "Step")], at);
    assert_eq!(loop_of(&a), 1);
    cued(&mut a, vec![cue(0xB00, Stop, "Step")], at);
    assert_eq!(loop_of(&a), 0);
    // Gone, loaded over, or left behind.
    cued(&mut a, vec![cue(0xB00, Play, "Fire")], at);
    cued(&mut a, Vec::new(), None);
    assert_eq!(loop_of(&a), 0, "gone");
    cued(&mut a, vec![cue(0xB00, Play, "Fire")], at);
    a.forget_game();
    assert_eq!(loop_of(&a), 0, "loaded");
    cued(&mut a, vec![cue(0xB00, Play, "Fire")], at);
    a.leave();
    assert_eq!(loop_of(&a), 0, "left");
    // Stopped before it was read: it never starts.
    let mut b = audio();
    let now = vec![cue(0xB00, Play, "Fire")];
    b.play_cues(now, &|_, _| at, &|_, _| None, Vec3::ZERO, 0.0);
    cued(&mut b, vec![cue(0xB00, Stop, "Fire")], at);
    assert!(b.out.played.is_empty());
}
