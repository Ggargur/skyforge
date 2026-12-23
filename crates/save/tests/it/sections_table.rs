//! The table of optional sections (`sky_save::OPTIONAL_SECTIONS`, its
//! versions) and what every entry of it must do: round-trip, survive
//! truncation and mutation without panicking, and write the bytes it
//! always wrote. Needs no game data.

use crate::common;

use common::*;
use sky_loadorder::GlobalFormId;
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};

const PLUGINS: [&str; 1] = ["Test.esm"];

/// The optional sections as they were listed, in order, before the table
/// existed, with the versions they were written at.
const EXPECTED: [([u8; 4], u32); 31] = [
    (*b"AVAL", 2),
    (*b"DLOG", 1),
    (*b"SKY_", 1),
    (*b"INVT", 3),
    (*b"MAGI", 1),
    (*b"SHOU", 1),
    (*b"CRIM", 1),
    (*b"BRTR", 1),
    (*b"THIF", 1),
    (*b"BOOK", 1),
    (*b"CRFT", 1),
    (*b"SOND", 1),
    (*b"AIPR", 2),
    (*b"PHYS", 1),
    (*b"RGDL", 1),
    (*b"STAT", 1),
    (*b"PROG", 1),
    (*b"RSET", 1),
    (*b"SPCH", 1),
    (*b"SCNE", 1),
    (*b"SUMN", 1),
    (*b"STMG", 1),
    (*b"OWNR", 1),
    (*b"FLYR", 1),
    (*b"FAVS", 1),
    (*b"MARK", 1),
    (*b"TEAM", 1),
    (*b"CTRL", 1),
    (*b"CART", 1),
    (*b"CHAR", 1),
    (*b"TRIG", 1),
];

fn f(n: u32) -> GlobalFormId {
    gid(0x800 + n)
}

/// What the game keeps outside the runtime, for the AI, physics and
/// ragdoll sections.
fn world_state() -> sky_save::WorldState {
    use glam::{Quat, Vec3};
    use sky_ai::ActorMemory;
    use sky_ai::ProcedureKind;
    use sky_ai::furniture::{MarkerUse, Seat};
    use sky_ai::procedure::{Patrol, Phase, Procedure, Then};
    use sky_physics::{BodyState, Gait, RagdollBodyState, RagdollState};
    let seat = Seat {
        furniture: gid(LEVER),
        marker: 2,
    };
    let mut walking = Procedure::new(ProcedureKind::Patrol);
    walking.phase = Phase::Going {
        goal: Vec3::new(1.0, 2.0, 3.0),
        gait: Gait::Run,
        tolerance: 48.0,
        then: Then::Patrolled(gid(MARKER)),
    };
    walking.patrol = Some(Patrol {
        trail: vec![gid(MARKER), gid(BARE_LEVER)],
        back: true,
    });
    walking.last = Some(seat);
    walking.tries = 2;
    let mut sitting = Procedure::new(ProcedureKind::Other("Guard".into()));
    sitting.phase = Phase::Using {
        seat,
        kind: MarkerUse::Lean,
        left: Some(12.5),
    };
    sitting.seek_again = true;
    // Listed in reference order, as a read gives them.
    sky_save::WorldState {
        ai: vec![
            ActorMemory {
                reference: gid(CHILD),
                package: gid(START_QUEST),
                seed: 1,
                procedure: sitting,
                yaw: -0.5,
                rng: 3,
                evaluate_in: 0.5,
                side: Some(sky_ai::furniture::Side::Left),
            },
            ActorMemory {
                reference: gid(BOSS),
                package: gid(START_QUEST),
                seed: 77,
                procedure: walking,
                yaw: 1.5,
                rng: 0xDEAD_BEEF,
                evaluate_in: 0.25,
                side: None,
            },
        ],
        bodies: vec![BodyState {
            key: gid(LEVER).0,
            part: 1,
            position: Vec3::new(10.0, 20.0, 30.0),
            rotation: Quat::from_rotation_z(0.5),
            velocity: Vec3::new(0.0, 0.0, -300.0),
            spin: Vec3::new(1.0, 0.0, 0.0),
            asleep: false,
        }],
        ragdolls: vec![RagdollState {
            key: gid(BOSS).0,
            bodies: vec![RagdollBodyState {
                node: 4,
                position: Vec3::new(5.0, 6.0, 7.0),
                rotation: Quat::from_rotation_x(1.0),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
            }],
            asleep: true,
        }],
        summons: vec![sky_save::SummonState {
            creature: GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x42),
            caster: gid(BOSS),
            left: 31.5,
        }],
        flights: vec![sky_ai::FlightMemory {
            reference: gid(BOSS),
            state: sky_ai::FlierState {
                yaw: 1.25,
                pitch: 0.1,
                speed: 1800.0,
                phase: sky_ai::Phase::Flying,
                time: 4.5,
                turning: -0.25,
            },
            order: sky_ai::flight::Order::Circle {
                centre: Vec3::new(100.0, 200.0, 3000.0),
                radius: 2200.0,
                clockwise: true,
            },
            source: sky_ai::flight::Source::Combat,
        }],
    }
}

/// A save with something in every optional section, listed the way a
/// read gives it back (sorted, nothing twice).
fn full_save() -> SaveGame {
    use sky_runtime::actor_values::AvState;
    use sky_runtime::crafting::*;
    use sky_runtime::crime::CrimeRecord;
    use sky_runtime::lockpicking::LockpickSnapshot;
    use sky_runtime::magic::ActiveEffect;
    use sky_runtime::pickpocket::PickpocketSnapshot;
    use sky_runtime::progression::{LevelLocks, ProgressionSnapshot};
    use sky_runtime::{
        ActorValuesSnapshot, InventorySnapshot, ItemsSnapshot, RuntimeSnapshot, SoundPlay,
        WeatherState,
    };
    let made = |n: u32| GlobalFormId::new(sky_runtime::CREATED_PLUGIN, n);
    let effect = |e: u32| CreatedEffect {
        effect: f(e),
        magnitude: 10.0,
        area: 0,
        duration: 30,
    };
    let mut rt = RuntimeSnapshot {
        // `RUNT`
        globals: vec![(f(1), 2.5)],
        user_logs: vec!["mine".into()],
        created_refs: 3,
        rng: 0x1234_5678_9ABC,
        clock_real: 10.5,
        clock_game: 0.25,
        // `AVAL`
        actor_values: vec![ActorValuesSnapshot {
            id: f(1),
            values: vec![(
                "health".into(),
                AvState {
                    base: 100.0,
                    permanent: 5.0,
                    temporary: -2.0,
                    damage: -10.0,
                },
            )],
            bleeding_out: true,
            bleedout_default: 0.25,
            no_bleedout_recovery: true,
        }],
        combat_targets: vec![(f(1), f(2))],
        protected: vec![(f(3), true)],
        // `DLOG`
        dialogue_said: vec![(f(4), 13.5)],
        dialogue_added: vec![f(5)],
        dialogue_talked: vec![f(2)],
        // `SKY_`
        weather: WeatherState {
            current: Some(f(6)),
            outgoing: Some(f(7)),
            transition: 0.5,
            accelerated: true,
            overridden: false,
            hours_to_change: 2.0,
            rng: 77,
        },
        // `INVT`
        inventories: vec![InventorySnapshot {
            holder: f(8),
            items: vec![(f(9), 3), (f(10), 1)],
            equipped: vec![f(10)],
            stolen: vec![(f(9), 1)],
            hands: [Some(f(10)), None],
        }],
        items: ItemsSnapshot {
            filled: vec![f(8)],
            seed: 99,
            held: vec![(f(11), f(8))],
            stacks: vec![(f(12), 5, 2)],
            dropped: vec![(f(12), 40.0, vec![3, 1])],
        },
        // `SOND`
        sound_plays: vec![SoundPlay {
            instance: 1,
            sound: f(13),
            source: Some(f(2)),
        }],
        // `STAT`
        stats: vec![
            ("locations discovered".into(), 4),
            ("quests completed".into(), 2),
        ],
        ..Default::default()
    };
    // `MAGI`
    rt.magic = sky_runtime::magic::MagicSnapshot {
        next_id: 3,
        effects: vec![(
            f(1),
            vec![ActiveEffect {
                id: 1,
                effect: f(14),
                source: f(15),
                index: 0,
                caster: Some(f(2)),
                magnitude: 25.0,
                duration: Some(30.0),
                elapsed: 4.0,
                concentration: false,
            }],
        )],
        abilities: vec![f(1)],
        hands: vec![(f(1), [Some(f(16)), None])],
        charges: vec![(f(1), f(17), 20.0)],
        poisons: vec![(f(1), f(18))],
        dual_effects: vec![1],
    };
    // `SHOU`
    rt.shouts = sky_runtime::shouts::ShoutSnapshot {
        known: vec![f(20), f(21)],
        unlocked: vec![f(20)],
        equipped: vec![(f(20), f(22))],
        recovery: vec![(f(21), 3.0)],
    };
    // `CRIM`
    rt.crime = sky_runtime::crime::CrimeSnapshot {
        bounties: vec![(f(30), 100, 50)],
        infamy: vec![(f(30), 200, 60)],
        crimes: vec![CrimeRecord {
            faction: f(30),
            gold: 100,
            violent: true,
            witnesses: vec![f(2)],
        }],
        resisting: vec![f(30)],
        assaulted: vec![f(2)],
        sentence: Some(sky_runtime::crime::Sentence {
            faction: f(30),
            bounty: sky_runtime::crime::Bounty {
                violent: 100,
                nonviolent: 50,
            },
            days: 2,
            cell: Some(f(31)),
            release: Some(f(32)),
            chest: Some(f(33)),
            taken: vec![(f(34), 3)],
            worn: vec![f(34)],
            hands: [None, Some(f(34))],
            outfit: vec![(f(35), 1)],
        }),
        days_in_jail: 3,
    };
    // `BRTR`
    rt.barter = sky_runtime::barter::BarterSnapshot {
        restocked: vec![(f(31), 4.5)],
        skill_xp: vec![("speechcraft".into(), 12.5)],
    };
    // `THIF`
    rt.lockpicking = LockpickSnapshot {
        health: 0.5,
        picked: vec![f(32)],
    };
    rt.pickpocket = PickpocketSnapshot {
        caught: vec![(f(2), 3.5)],
    };
    // `SPCH`
    rt.speech = sky_runtime::speech::SpeechSnapshot {
        bribed: vec![f(2), f(3)],
        intimidated: vec![f(3)],
    };
    // `SCNE`
    rt.scenes = sky_runtime::scenes::SceneSnapshot {
        playing: vec![sky_runtime::scenes::PlayingSnapshot {
            scene: f(50),
            began: true,
            phase: 1,
            begun: true,
            done: vec![0, 2],
            timers: vec![(1, 2.5)],
        }],
    };
    // `STMG`
    rt.story = sky_runtime::story::StorySnapshot {
        started: vec![(f(60), 12.5)],
        rounds: vec![(f(61), vec![f(60), f(62)])],
        events: vec![(
            f(60),
            sky_runtime::story::StoryEvent {
                kind: *b"ADIA",
                refs: [Some(f(70)), Some(f(71))],
                locations: [Some(f(72)), None],
                keyword: None,
                form: None,
                values: [1, 2],
            },
        )],
    };
    // `CRFT`
    rt.crafting = CraftingSnapshot {
        known_effects: vec![(f(40), 0b0101)],
        known_enchantments: vec![f(41)],
        potions: vec![CreatedPotion {
            id: made(5),
            poison: true,
            name_effect: f(41),
            value: 40,
            effects: vec![effect(41)],
        }],
        enchantments: vec![CreatedEnchantment {
            id: made(6),
            weapon: true,
            effects: vec![effect(41)],
            cost: 12.5,
            charge: 1000,
        }],
        items: vec![CreatedItem {
            id: made(7),
            base: f(42),
            enchantment: made(6),
            charge: 1000,
            name: "Blade of Woe".into(),
            value: 300,
        }],
        tempered: vec![(f(2), f(42), vec![4, 2])],
        worn: vec![(f(2), vec![made(6)])],
    };
    // `CTRL`
    rt.controls = sky_runtime::player_controls::ControlsState {
        disabled: 0b101,
        pov_off: 2,
        chargen: 7,
        restrained: [f(40), f(41)].into(),
        hide_arms: true,
        hud_cart: true,
        cart_lost: true,
        fade: Some(sky_runtime::player_controls::Fade {
            out: false,
            white: true,
            before: 14.0,
            duration: 15.0,
            elapsed: 1.0,
        }),
        seat: Some(1.5),
        turn: None,
    };
    // `CART`
    rt.tethers = vec![(
        f(43),
        sky_runtime::tether::Tether {
            horse: f(44),
            held: true,
            trail: Some(sky_runtime::tether::Trail {
                hitch: [1.0, 2.0],
                carry: 3.0,
                front: [4.0, 5.0],
                back: [6.0, 7.0],
                spin: [0.5, 1.5],
            }),
        },
    )];
    // `FAVS`
    rt.favorites = sky_runtime::favorites::FavoritesSnapshot {
        entries: vec![
            sky_runtime::favorites::Favorite {
                form: f(35),
                hotkey: Some(0),
            },
            sky_runtime::favorites::Favorite {
                form: f(36),
                hotkey: None,
            },
        ],
    };
    // `CHAR`
    rt.character = sky_runtime::character::Character {
        look: Some(sky_runtime::character::Look {
            race: f(60),
            female: true,
        }),
        name: "Ashe".into(),
        features: sky_runtime::character::Features {
            weight: Some(40),
            head_parts: vec![f(61)],
            hair_color: Some(f(62)),
            face_texture: Some(f(63)),
        },
    };
    // `MARK`
    rt.markers = sky_runtime::markers::MarkerSnapshot {
        entries: vec![(f(37), 3), (f(38), 1)],
        travel_off: true,
    };
    // `TEAM`
    rt.teammates = vec![f(39), f(40)];
    // `TRIG`
    rt.triggers = sky_runtime::triggers::TriggerSnapshot {
        inside: vec![(f(39), f(40)), (f(39), f(41))],
    };
    // `BOOK`
    rt.books = sky_runtime::books::BooksSnapshot {
        read: vec![f(33), f(34)],
    };
    // `PROG`
    let mut locks = LevelLocks::default();
    locks.zones.insert(f(50), 9);
    locks.references.insert(f(51), 6);
    rt.progression = ProgressionSnapshot {
        level: 7,
        xp: 12.5,
        perk_points: 2,
        locks,
        trained: 3,
        legendary: {
            let mut l = [0u8; 18];
            l[0] = 1;
            l[17] = 2;
            l
        },
    };
    // `RSET`
    rt.resets = sky_runtime::cell_resets::ResetSnapshot {
        left: vec![(f(60), 100.5, true), (f(61), 7.0, false)],
    };
    // `OWNR`
    rt.owners = sky_runtime::owners::OwnerSnapshot {
        refs: vec![
            sky_runtime::owners::RefOwner {
                id: f(70),
                owner: Some(f(71)),
                rank: Some(2),
            },
            sky_runtime::owners::RefOwner {
                id: f(72),
                owner: None,
                rank: None,
            },
        ],
    };
    SaveGame {
        info: SaveInfo {
            description: "every section".into(),
            game_days: 3.25,
            saved_at: 1_700_000_000,
            plugins: PLUGINS.map(String::from).to_vec(),
            ..Default::default()
        },
        player: Some(PlayerState {
            space: Space::Interior(gid(0x900)),
            position: [1.0, -2.0, 3.5],
            yaw: 1.25,
            pitch: -0.5,
            flying: false,
        }),
        runtime: rt,
        world: world_state(),
    }
}

fn read(bytes: &[u8]) -> sky_save::Result<(SaveGame, sky_save::ReadReport)> {
    sky_save::read(bytes, world().load_order())
}

/// The save's pieces: everything up to the body, and the raw body.
fn parts(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let h = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let at = 24 + h;
    let raw = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
    let body = lz4_flex::block::decompress(&bytes[at + 20..], raw).expect("body");
    (bytes[..at].to_vec(), body)
}

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

/// Re-wraps a body uncompressed with a valid checksum, so mutations reach
/// the section decoders.
fn wrap(head: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = head.to_vec();
    out[12..16].copy_from_slice(&0u32.to_le_bytes());
    out.extend((body.len() as u64).to_le_bytes());
    out.extend((body.len() as u64).to_le_bytes());
    out.extend(crc(body).to_le_bytes());
    out.extend(body);
    out
}

/// FNV-1a, 64 bits: a fingerprint of the bytes that needs no dependency.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// The sections of the save above, each on its own: tag, version, length
/// and fingerprint of its data and of the strings it put in the table. One
/// line a section, by tag: a new one adds its own line and nothing else
/// changes. A change on purpose bumps the version and updates the line.
#[rustfmt::skip]
const PINS: &[([u8; 4], u64, usize, u64)] = &[
    (*b"AIPR", 2, 98, 0x5dbe47e635f35de8),
    (*b"AVAL", 2, 44, 0x764c80677b3063da),
    (*b"BOOK", 1, 9, 0x2042d2b38acca176),
    (*b"BRTR", 1, 20, 0x84566352bd906ca5),
    (*b"CART", 1, 46, 0x9c491746214c9cda),
    (*b"CHAR", 1, 21, 0xd526c7d7bc21b53c),
    (*b"CRFT", 1, 86, 0x8d600ae9cc9fe7f7),
    (*b"CRIM", 1, 75, 0xdd397a0e384098d3),
    (*b"CTRL", 1, 37, 0x4db6fdfc2b7196a2),
    (*b"DLOG", 1, 20, 0x0de3ff711fd34e5a),
    (*b"FAVS", 1, 11, 0x20b5feeb858f3e13),
    (*b"FLYR", 1, 45, 0xd299d9e21c355ed6),
    (*b"INVT", 3, 57, 0x319107540747f81f),
    (*b"MAGI", 1, 70, 0x09d1d0ff5a92f27b),
    (*b"MARK", 1, 12, 0x61ed6889d003a949),
    (*b"OWNR", 1, 17, 0x7c478e397b8ea53e),
    (*b"PHYS", 1, 59, 0xf2e0198dab40d162),
    (*b"PLYR", 1, 25, 0x2b14bdcbdb9ea268),
    (*b"PROG", 1, 24, 0xe7bb9d167b164bc6),
    (*b"PVM_", 1, 30, 0x042a3110292eaa1d),
    (*b"RGDL", 1, 60, 0xd772bef4349378de),
    (*b"RSET", 1, 27, 0x6156589b14aa6b36),
    (*b"RUNT", 1, 60, 0xbc495fdae247ff28),
    (*b"SCNE", 1, 17, 0x0a7ae385c1549ee2),
    (*b"SHOU", 1, 28, 0xedc9dd1465758319),
    (*b"SKY_", 1, 19, 0xd2914715561265ab),
    (*b"SOND", 1, 10, 0xc6292d69324a3600),
    (*b"SPCH", 1, 14, 0xab8c0a52a837638d),
    (*b"STAT", 1, 5, 0x1501c9de8c2422a2),
    (*b"STMG", 1, 51, 0xecdd0626d72c7e90),
    (*b"SUMN", 1, 11, 0x3c412e6e2de7ac05),
    (*b"TEAM", 1, 9, 0x555646742c80f66a),
    (*b"THIF", 1, 22, 0xc366afc658f44b1e),
    (*b"TRIG", 1, 15, 0xacadd049c2830aba),
];

/// (header length, header fingerprint): `INFO` and `PLUG`.
const HEADER: (usize, u64) = (80, 0xf534_943e_b55e_ea87);

#[test]
fn every_section_is_written_byte_for_byte_as_before() {
    let full = full_save();
    let (head, _) = parts(&sky_save::write_with_plugins(&full, &PLUGINS));
    assert_eq!((head.len(), fingerprint(&head)), HEADER);
    // What every save has, then each optional section alone beside it.
    let (_, bare) = parts(&none());
    let (bare_strings, bare_sections) = walk(&bare);
    let mut got: Vec<([u8; 4], u64, usize, u64)> = Vec::new();
    let mut pin = |body: &[u8], tag: [u8; 4], version: u64| {
        let (_, from, to) = find_section(body, tag);
        let mut bytes = body[from..to].to_vec();
        for s in &walk(body).0[bare_strings.len()..] {
            bytes.extend(leb(s.len()));
            bytes.extend(*s);
        }
        got.push((tag, version, to - from, fingerprint(&bytes)));
    };
    for &(tag, version, _) in &bare_sections {
        pin(&bare, tag, version);
    }
    for (tag, version) in sky_save::section_versions() {
        pin(&parts(&only(tag)).1, tag, u64::from(version));
    }
    got.sort_unstable();
    for (tag, version, len, hash) in &got {
        let name = String::from_utf8_lossy(tag);
        let line = format!("(*b\"{name}\", {version}, {len}, {hash:#018x}),");
        let pinned = PINS.iter().find(|p| p.0 == *tag);
        assert_eq!(pinned, Some(&(*tag, *version, *len, *hash)), "{name}: {line}");
    }
    // Nothing pinned that is no longer written, and by tag.
    assert!(got.iter().map(|g| g.0).eq(PINS.iter().map(|p| p.0)));
}

/// The sections that had their place in the file before the table was kept
/// by tag, in that order. Closed: a section added since is not listed here,
/// it follows these, by tag.
#[rustfmt::skip]
const FIRST: &[&[u8; 4]] = &[
    b"AVAL", b"DLOG", b"SKY_", b"INVT", b"MAGI", b"SHOU", b"CRIM", b"BRTR",
    b"THIF", b"BOOK", b"CRFT", b"SOND", b"AIPR", b"PHYS", b"RGDL", b"STAT",
    b"PROG", b"RSET", b"SPCH", b"SCNE", b"SUMN", b"STMG", b"OWNR", b"FLYR",
    b"FAVS", b"MARK", b"TEAM", b"CTRL", b"CART", b"CHAR", b"TRIG",
];

#[test]
fn the_file_has_its_sections_in_the_order_it_always_had() {
    let (_, body) = parts(&sky_save::write_with_plugins(&full_save(), &PLUGINS));
    let written: Vec<[u8; 4]> = walk(&body).1.iter().map(|s| s.0).collect();
    let mut later: Vec<[u8; 4]> = sky_save::OPTIONAL_SECTIONS.to_vec();
    later.retain(|t| !FIRST.contains(&t));
    later.sort_unstable();
    let expected: Vec<[u8; 4]> = [b"PLYR", b"PVM_", b"RUNT"]
        .into_iter()
        .chain(FIRST.iter().copied())
        .copied()
        .chain(later)
        .collect();
    assert_eq!(written, expected);
}

/// The save above, encoded, is these bytes: computed before the sections
/// moved into a table, so a refactor that changes one byte of a section
/// (or its version, or the order) fails here. The header and the body are
/// fingerprinted as the sections wrote them, before compression (which
/// belongs to the `lz4_flex` version). A change on purpose bumps a
/// section version and updates this.
#[test]
fn the_full_save_is_written_byte_for_byte_as_before() {
    let bytes = sky_save::write_with_plugins(&full_save(), &PLUGINS);
    let (head, body) = parts(&bytes);
    let got = (
        head.len(),
        fingerprint(&head),
        body.len(),
        fingerprint(&body),
    );
    assert_eq!(got, GOLDEN, "{got:#x?}");
}

#[test]
fn the_full_save_reads_back_whole() {
    let save = full_save();
    let bytes = sky_save::write_with_plugins(&save, &PLUGINS);
    let (back, report) = read(&bytes).expect("reads");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back, save);
}

/// (header length, header fingerprint, body length, body fingerprint).
/// `AIPR` version 2 appended the entry side (3 bytes in this save),
/// `CRIM` the days served and the sentence's gear (16 bytes, appended
/// without a version bump), `FLYR` the flights (51), `FAVS` the
/// favourites (17), `MARK` the map markers (17) and then the byte of fast
/// travel turned off (1), `TEAM` the teammates (15). `INFO` then appended
/// the place and level (3 in this header); `CTRL` what scripts took from
/// the player; `CART` the tied carts; `CHAR` the character; `TRIG` who is in
/// the trigger volumes; `INFO` then the character's name (1 in this header);
/// `CHAR` then the chosen body and head (15).
const GOLDEN: (usize, u64, usize, u64) = (80, 0xf534_943e_b55e_ea87, 1445, 0x2521_6c71_0618_7e6c);

// --------------------------------------------------- the table itself

#[test]
fn the_table_lists_the_sections_as_they_were_listed_before_it_existed() {
    let table: Vec<([u8; 4], u32)> = sky_save::section_versions().collect();
    assert_eq!(
        table, EXPECTED,
        "tags, order and versions are the file format"
    );
    let mut tags: Vec<[u8; 4]> = EXPECTED.iter().map(|e| e.0).collect();
    tags.sort_unstable();
    assert_eq!(sky_save::OPTIONAL_SECTIONS.to_vec(), tags);
}

#[test]
fn table_tags_are_unique_and_four_ascii_characters() {
    let mut seen: Vec<[u8; 4]> = Vec::new();
    for (tag, version) in sky_save::section_versions() {
        let name = String::from_utf8_lossy(&tag).into_owned();
        assert!(
            tag.iter().all(|b| b.is_ascii_uppercase() || *b == b'_'),
            "{name}"
        );
        assert!(!seen.contains(&tag), "{name} twice");
        assert!(version >= 1, "{name}");
        // Never a tag a save has other uses for.
        assert!(
            !["INFO", "PLUG", "PLYR", "PVM_", "RUNT"].contains(&name.as_str()),
            "{name}"
        );
        seen.push(tag);
    }
}

/// Every section of the table but `tag`.
fn all_but(tag: [u8; 4]) -> Vec<[u8; 4]> {
    sky_save::section_versions()
        .map(|(t, _)| t)
        .filter(|t| *t != tag)
        .collect()
}

/// `full_save()` written with only the optional section `tag`.
fn only(tag: [u8; 4]) -> Vec<u8> {
    sky_save::write_without(&full_save(), &PLUGINS, &all_but(tag))
}

/// The save above with no optional section.
fn none() -> Vec<u8> {
    let all: Vec<_> = sky_save::section_versions().map(|(t, _)| t).collect();
    sky_save::write_without(&full_save(), &PLUGINS, &all)
}

/// Each section on its own writes something, reads back and writes the
/// same again: what it writes is what it reads.
#[test]
fn every_section_round_trips_on_its_own() {
    let bare = none();
    for (tag, _) in sky_save::section_versions() {
        let name = String::from_utf8_lossy(&tag).into_owned();
        let bytes = only(tag);
        assert_ne!(
            parts(&bytes).1,
            parts(&bare).1,
            "{name}: the fixture leaves it empty"
        );
        let (back, report) = read(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(report, sky_save::ReadReport::default(), "{name}");
        let again = sky_save::write_without(&back, &PLUGINS, &all_but(tag));
        assert_eq!(parts(&again), parts(&bytes), "{name}");
    }
}

/// Without a section, a save reads as one that never had it, and each
/// section's state differs from the one the others leave.
#[test]
fn every_section_left_out_reads_as_older_saves_did() {
    let full = full_save();
    let bytes = sky_save::write_with_plugins(&full, &PLUGINS);
    let (whole, _) = read(&bytes).expect("whole");
    for (tag, _) in sky_save::section_versions() {
        let name = String::from_utf8_lossy(&tag).into_owned();
        let old = sky_save::write_without(&full, &PLUGINS, &[tag]);
        let (back, report) = read(&old).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(report.unknown_sections.is_empty(), "{name}");
        assert_ne!(back, whole, "{name}: left out, nothing changes");
    }
}

/// A raw body's string table and its sections: tag, version, and where
/// the section, its data and what follows it start.
#[allow(clippy::type_complexity)]
fn walk(body: &[u8]) -> (Vec<&[u8]>, Vec<([u8; 4], u64, [usize; 3])>) {
    fn leb(b: &[u8], at: &mut usize) -> u64 {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let x = b[*at];
            *at += 1;
            v |= u64::from(x & 0x7F) << shift;
            if x & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
    }
    let mut at = 0;
    let mut strings = Vec::new();
    for _ in 0..leb(body, &mut at) {
        let n = leb(body, &mut at) as usize;
        strings.push(&body[at..at + n]);
        at += n;
    }
    let mut sections = Vec::new();
    while at < body.len() {
        let start = at;
        let tag = body[at..at + 4].try_into().expect("tag");
        at += 4;
        let version = leb(body, &mut at);
        let len = leb(body, &mut at) as usize;
        sections.push((tag, version, [start, at, at + len]));
        at += len;
    }
    (strings, sections)
}

/// Where the section `tag` starts, its data starts and it ends.
fn find_section(body: &[u8], tag: [u8; 4]) -> (usize, usize, usize) {
    let found = walk(body).1.into_iter().find(|s| s.0 == tag);
    let [start, data, end] = found
        .unwrap_or_else(|| panic!("no section {}", String::from_utf8_lossy(&tag)))
        .2;
    (start, data, end)
}

fn leb(mut v: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

/// `body` with the data of the section found at `at` (`find_section`)
/// replaced by `data`.
fn with_data(body: &[u8], tag: [u8; 4], data: &[u8]) -> Vec<u8> {
    let (start, data_at, end) = find_section(body, tag);
    // Tag and version stay; the length changes, so its bytes are rebuilt.
    let len_at = body[start + 4..data_at]
        .iter()
        .position(|b| b & 0x80 == 0)
        .map(|i| start + 4 + i + 1)
        .expect("version");
    let mut out = body[..len_at].to_vec();
    out.extend(leb(data.len()));
    out.extend(data);
    out.extend(&body[end..]);
    out
}

/// A section cut short at every length, and with each of its bytes
/// changed, is read or refused, never a panic; what is read can be
/// written again.
#[test]
fn every_section_survives_truncation_and_mutation() {
    for (tag, _) in sky_save::section_versions() {
        let name = String::from_utf8_lossy(&tag).into_owned();
        let (head, body) = parts(&only(tag));
        let (_, from, to) = find_section(&body, tag);
        let data = body[from..to].to_vec();
        assert!(!data.is_empty(), "{name}");
        let mut cases: Vec<Vec<u8>> = (0..data.len()).map(|n| data[..n].to_vec()).collect();
        for i in 0..data.len() {
            for flip in [0xFF, 0x80, 0x01, 0x7F] {
                let mut d = data.clone();
                d[i] ^= flip;
                cases.push(d);
            }
        }
        // A count far past what the bytes hold, in front of the rest.
        cases.push([&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F][..], &data].concat());
        for d in cases {
            let bytes = wrap(&head, &with_data(&body, tag, &d));
            if let Ok((back, _)) = read(&bytes) {
                let _ = sky_save::write_with_plugins(&back, &PLUGINS);
            }
        }
        // The cut that leaves nothing is refused whenever the section
        // has anything to say first (every section here does).
        let bytes = wrap(&head, &with_data(&body, tag, &[]));
        assert!(read(&bytes).is_err(), "{name}: an empty section");
    }
}

/// A section written by a build that is ahead of this one is refused.
#[test]
fn every_section_of_a_newer_version_is_refused() {
    for (tag, version) in sky_save::section_versions() {
        let name = String::from_utf8_lossy(&tag).into_owned();
        let (head, mut body) = parts(&only(tag));
        let (start, ..) = find_section(&body, tag);
        assert!(version < 0x7F, "{name}");
        assert_eq!(body[start + 4], version as u8, "{name}");
        body[start + 4] = version as u8 + 1;
        let r = read(&wrap(&head, &body));
        assert!(
            matches!(&r, Err(sky_save::Error::SectionTooNew { section, .. }) if *section == name),
            "{name}: {r:?}"
        );
    }
}
