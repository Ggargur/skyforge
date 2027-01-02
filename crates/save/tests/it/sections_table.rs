//! The table of optional sections (`sky_save::OPTIONAL_SECTIONS`, its
//! versions) and what every entry of it must do: round-trip, survive
//! truncation and mutation without panicking, and write the bytes it
//! always wrote. Needs no game data.

use crate::common;

use common::*;
use sky_loadorder::GlobalFormId;
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};

const PLUGINS: [&str; 1] = ["Test.esm"];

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
                unseated: false,
                told: false,
                branch: None,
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
                unseated: true,
                told: true,
                branch: Some(3),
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
        runes: vec![sky_save::RuneState {
            caster: gid(BOSS),
            spell: gid(LEVER),
            dual: true,
            at: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
        }],
    }
}

fn copy(quality: u16, used: f32) -> sky_runtime::ItemCopy {
    sky_runtime::ItemCopy { quality, used }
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
    use sky_runtime::progression::{LevelLocks, PlacedRoll, ProgressionSnapshot};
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
        ..Default::default()
    };
    // The optional sections' state, by tag.
    // `ANRG`
    rt.anim_registrations = vec![sky_runtime::AnimationRegistration {
        owner: sky_runtime::form_handle(f(47)),
        script: "MQ101QuestScript".into(),
        sender: f(48),
        event: "FlightLanding".into(),
    }];
    // `AVAL`
    rt.actor_values = vec![ActorValuesSnapshot {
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
        stamina_wait: 2.5,
    }];
    rt.combat_targets = vec![(f(1), f(2))];
    rt.protected = vec![(f(3), true)];
    // `BOOK`
    rt.books = sky_runtime::books::BooksSnapshot {
        read: vec![f(33), f(34)],
    };
    // `BRTR`
    rt.barter = sky_runtime::barter::BarterSnapshot {
        restocked: vec![(f(31), 4.5)],
        skill_xp: vec![("speechcraft".into(), 12.5)],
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
    // `PIDL`
    rt.held_idles = vec![sky_runtime::scene_idles::HeldIdle {
        actor: f(45),
        leader: f(46),
        event: "IdleExecutionerChop".into(),
    }];
    // `RCSW`
    rt.race_switch = sky_runtime::race_switch::RaceSwitch {
        race: Some(f(66)),
        worn: vec![f(67)],
        beast: true,
        eaten: vec![f(68)],
    };
    // `DKIL`
    rt.deferred_kills = vec![sky_runtime::deferred_kill::Deferred {
        actor: f(69),
        died: true,
        killer: Some(f(70)),
    }];
    // `CHAR`
    rt.character = sky_runtime::character::Character {
        look: Some(sky_runtime::character::Look {
            race: f(60),
            female: true,
        }),
        name: "Ashe".into(),
        features: sky_runtime::character::Features {
            face: Vec::new(),
            preset: Some(f(65)),
            weight: Some(40),
            head_parts: vec![f(61)],
            hair_color: Some(f(62)),
            face_texture: Some(f(63)),
            tints: vec![sky_runtime::character::TintChoice {
                layer: 14,
                color: f(64),
                value: 80,
            }],
        },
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
        copies: vec![(f(2), f(42), vec![copy(4, 30.0)])],
        worn: vec![(f(2), vec![made(6)])],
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
        publics: vec![(f(31), true)],
    };
    // `CTRL`
    rt.controls = sky_runtime::player_controls::ControlsState {
        ai_driven: false,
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
        view: None,
        modifiers: vec![sky_runtime::image_space::Modifier {
            form: f(48),
            strength: 0.5,
            time: 2.0,
            weight: 0.25,
            rate: -0.5,
            chain: true,
        }],
    };
    // `DLOG`
    rt.dialogue_said = vec![(f(4), 13.5)];
    rt.dialogue_said_by = vec![(f(4), f(2), 15.5)];
    rt.dialogue_said_by_all = vec![f(6)];
    rt.dialogue_added = vec![f(5)];
    rt.dialogue_entered = vec![(f(2), f(7))];
    rt.dialogue_talked = vec![f(2)];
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
    // `INVT`
    rt.inventories = vec![InventorySnapshot {
        holder: f(8),
        items: vec![(f(9), 3), (f(10), 1)],
        equipped: vec![f(10)],
        stolen: vec![(f(9), 1)],
        hands: [Some(f(10)), None],
    }];
    rt.items = ItemsSnapshot {
        filled: vec![f(8)],
        seed: 99,
        held: vec![(f(11), f(8))],
        stacks: vec![(f(12), 5, 2)],
        dropped: vec![(f(12), vec![copy(3, 40.0), copy(1, 0.0)])],
        taken: vec![(f(8), f(13))],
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
        bound: vec![sky_runtime::magic::BoundWeapon {
            effect: 1,
            actor: f(1),
            weapon: f(19),
            both: true,
            left: false,
            items: [Some(f(20)), None],
            spells: [None, Some(f(16))],
            shield: Some(f(21)),
            ammo: None,
        }],
    };
    // `MARK`
    rt.markers = sky_runtime::markers::MarkerSnapshot {
        entries: vec![(f(37), 3), (f(38), 1)],
        travel_off: true,
    };
    // `NATV`
    rt.ghosts = vec![(f(74), true)];
    rt.invulnerable = vec![(f(75), false)];
    rt.pc_dialogue = vec![(f(76), false)];
    rt.cleared = vec![(f(77), true)];
    rt.flying = vec![(f(78), false)];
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
    // `PMRK`
    rt.player_marker = Some(sky_runtime::PlayerMarker {
        space: f(73),
        position: [1.0, -2.0, 3.0],
    });
    // `PROG`
    let mut locks = LevelLocks::default();
    locks.zones.insert(f(50), 9);
    locks.references.insert(f(51), 6);
    let taken = PlacedRoll {
        item: Some(f(52)),
        count: 3,
        generation: 1,
        pinned: true,
    };
    // One whose list gave nothing.
    let nothing = PlacedRoll {
        item: None,
        count: 1,
        ..PlacedRoll::default()
    };
    locks.rolls.extend([(f(53), taken), (f(54), nothing)]);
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
    // `RIDE`
    rt.riders = vec![(f(45), f(43))];
    // `CIDL`
    rt.cart_idles = vec![(f(45), "IdleCartPrisonerCIdle".into())];
    // `RSET`
    rt.resets = sky_runtime::cell_resets::ResetSnapshot {
        left: vec![(f(60), 100.5, true), (f(61), 7.0, false)],
        events: vec![f(62), f(63)],
        flagged: vec![(f(64), true)],
    };
    // `SCNE`
    rt.scenes = sky_runtime::scenes::SceneSnapshot {
        starting: Vec::new(),
        playing: vec![sky_runtime::scenes::PlayingSnapshot {
            scene: f(50),
            began: true,
            phase: 1,
            begun: true,
            done: vec![0, 2],
            timers: vec![(1, 2.5)],
            after: vec![7],
            // Written only where there is one, so the bytes are those of before.
            without: Vec::new(),
            asked: Vec::new(),
        }],
    };
    // `SGHT`
    rt.sight = sky_runtime::sight::SightSnapshot {
        registrations: vec![sky_runtime::sight::SightRegistration {
            owner: sky_runtime::form_handle(f(41)),
            viewer: f(2),
            target: f(42),
            kind: sky_runtime::sight::SightKind::Gain,
            seen: Some(false),
        }],
        waiting: vec![9],
    };
    // `SHOU`
    rt.shouts = sky_runtime::shouts::ShoutSnapshot {
        known: vec![f(20), f(21)],
        unlocked: vec![f(20)],
        equipped: vec![(f(20), f(22))],
        recovery: vec![(f(21), 3.0)],
    };
    rt.powers_used = vec![(f(68), 30.5)];
    // `SKY_`
    rt.weather = WeatherState {
        current: Some(f(6)),
        outgoing: Some(f(7)),
        transition: 0.5,
        accelerated: true,
        overridden: false,
        hours_to_change: 2.0,
        rng: 77,
    };
    // `ASKS`
    let mut args = [0.0; 9];
    args[1] = 2.5;
    rt.questions = vec![sky_runtime::SavedQuestion {
        stack: 7,
        message: Some(f(13)),
        args,
    }];
    // `SOND`
    rt.sound_plays = vec![SoundPlay {
        instance: 1,
        sound: f(13),
        source: Some(f(2)),
    }];
    // `SPCH`
    rt.speech = sky_runtime::speech::SpeechSnapshot {
        bribed: vec![f(2), f(3)],
        intimidated: vec![f(3)],
    };
    // `STAT`
    rt.stats = vec![
        ("locations discovered".into(), 4),
        ("quests completed".into(), 2),
    ];
    // `ALGV`
    rt.aliases_gave = vec![sky_runtime::alias_items::AliasGift {
        quest: GlobalFormId::new(0, 0x701),
        alias: 3,
        items: vec![(GlobalFormId::new(0, 0x900), 2)],
    }];
    // `QRUN`
    rt.earlier_runs = vec![(
        GlobalFormId::new(0, 0x701),
        sky_runtime::EarlierRun {
            counted: true,
            completed: true,
            failed: false,
            objectives: [(
                10,
                sky_runtime::ObjectiveState {
                    shown: false,
                    displayed: true,
                    completed: true,
                    failed: false,
                },
            )]
            .into(),
            log: vec![(10, 0), (200, 0)],
        },
    )];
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
    // `FLWR`
    rt.followers = sky_runtime::followers::FollowersSnapshot {
        ranks: vec![(f(39), f(40), -2)],
        dressed: vec![f(39)],
        no_favor: vec![f(40)],
        outfits: vec![sky_runtime::outfits::OutfitSnapshot {
            actor: f(39),
            outfit: Some(f(41)),
            sleep: Some(f(42)),
            pieces: vec![(f(43), 1)],
        }],
    };
    // `BRTH`
    rt.breath = 17.5;
    // `DELE`
    rt.deleting = vec![f(45)];
    rt.scales = vec![(f(46), 0.5)];
    // `TRAN`
    rt.translations = vec![(
        f(47),
        sky_runtime::Translation {
            from: [1.0, 2.0, 3.0],
            from_angle: [0.0, 0.1, 0.2],
            to: [4.0, 5.0, 6.0],
            to_angle: [0.3, 0.0, 0.4],
            tangent: 100.0,
            speed: 150.0,
            max_turn: 1.5,
            elapsed: 0.25,
            almost: true,
        },
    )];
    // `TRCH`
    rt.torch = 90.5;
    // `HARV`
    rt.harvested = vec![f(44)];
    // `ACTV`
    rt.delayed_activations = vec![(f(1), f(2), 2.5)];
    rt.object_states = vec![(f(3), vec![(1 << 32 | 4, 2)])];
    // `DSTR`
    let wreck = sky_runtime::destruction::Wreck {
        health: 9.9,
        reached: 1,
    };
    rt.wrecks = vec![(f(3), wreck)];
    rt.causes = vec![(f(3), f(39))];
    // `TEAM`
    rt.teammates = vec![f(39), f(40)];
    // `BODY`
    rt.bodies = vec![sky_runtime::actor_bodies::Body {
        actor: f(43),
        alpha: 0.5,
        target: 0.0,
        stage: 4,
        pile: Some(f(44)),
    }];
    // `SCFX`
    rt.script_effects = vec![sky_runtime::script_effects::ScriptEffect {
        target: f(41),
        form: f(42),
        facing: Some(f(2)),
        elapsed: 1.5,
        duration: Some(8.0),
    }];
    // `THIF`
    rt.lockpicking = LockpickSnapshot {
        health: 0.5,
        picked: vec![f(32)],
    };
    rt.pickpocket = PickpocketSnapshot {
        caught: vec![(f(2), 3.5)],
    };
    // `TRIG`
    rt.triggers = sky_runtime::triggers::TriggerSnapshot {
        inside: vec![(f(39), f(40)), (f(39), f(41))],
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
            drawn: false,
            third_person: false,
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
    (*b"ACTV", 1, 25, 0x88b940e7b5bc008b),
    (*b"AIPR", 6, 107, 0x0129934a7bbb198f),
    (*b"ALGV", 1, 11, 0xfb45186a3ed2f6e2),
    (*b"ANRG", 1, 11, 0xe96e9daa4bdd1dd8),
    (*b"ASKS", 1, 43, 0xd1495ec51d50ca26),
    (*b"AVAL", 2, 52, 0xa03e8df00c3e8538),
    (*b"BODY", 1, 18, 0x89e3d92cfc06cb8f),
    (*b"BOOK", 1, 9, 0x2042d2b38acca176),
    (*b"BRTH", 1, 4, 0x4b496d7f9c396b16),
    (*b"BRTR", 1, 20, 0x84566352bd906ca5),
    (*b"CART", 1, 46, 0x9c491746214c9cda),
    (*b"CHAR", 1, 32, 0xf9c5930ce15273ad),
    (*b"CIDL", 1, 6, 0x666e84c9b5f84d94),
    (*b"CRFT", 1, 100, 0x41834ead0cdd3646),
    (*b"CRIM", 1, 81, 0x0c4f07421bc6929e),
    (*b"CTRL", 1, 59, 0x22051d88f5759658),
    (*b"DELE", 1, 14, 0x7e581804c3348fd9),
    (*b"DKIL", 1, 10, 0xa8704b0e0b1317cf),
    (*b"DLOG", 1, 46, 0xcfdd0840772559e1),
    (*b"DSTR", 1, 18, 0x906a436446ecb03e),
    (*b"FAVS", 1, 11, 0x20b5feeb858f3e13),
    (*b"FLWR", 1, 38, 0x2ed52774dec0a8a8),
    (*b"FLYR", 1, 45, 0xd299d9e21c355ed6),
    (*b"HARV", 1, 5, 0xc707cec7b25cf739),
    (*b"INVT", 3, 69, 0x99f110501b2dfc77),
    (*b"MAGI", 1, 96, 0xc0498df9d1cbc3c6),
    (*b"MARK", 1, 12, 0x61ed6889d003a949),
    (*b"NATV", 1, 25, 0x93fcc5154aa19ee2),
    (*b"OWNR", 1, 17, 0x7c478e397b8ea53e),
    (*b"PHYS", 1, 59, 0xf2e0198dab40d162),
    (*b"PIDL", 1, 9, 0x4176c23bf5821977),
    (*b"PLYR", 1, 27, 0xe22350a11b3a3aa8),
    (*b"PMRK", 1, 17, 0xd7c83dd466fb8595),
    (*b"PROG", 1, 44, 0xafbca00362295e01),
    (*b"PVM_", 1, 30, 0x042a3110292eaa1d),
    (*b"PWRS", 1, 13, 0x1667882ddc1be187),
    (*b"QRUN", 1, 19, 0x07ba8c09cc5df6e4),
    (*b"RCSW", 1, 15, 0x7127cc01ebf382ae),
    (*b"RGDL", 1, 60, 0xd772bef4349378de),
    (*b"RIDE", 1, 8, 0x858a978c09449802),
    (*b"RSET", 1, 42, 0xca02decd94e4f5f9),
    (*b"RUNE", 1, 33, 0xf1f85e0c40a63b3a),
    (*b"RUNT", 1, 60, 0xbc495fdae247ff28),
    (*b"SCFX", 1, 21, 0x46d22876e5a10084),
    (*b"SCNE", 1, 19, 0x6ac279df6b75bbb0),
    (*b"SGHT", 1, 17, 0xe54b4ff4e3955c80),
    (*b"SHOU", 1, 28, 0xedc9dd1465758319),
    (*b"SKY_", 1, 19, 0xd2914715561265ab),
    (*b"SOND", 1, 10, 0xc6292d69324a3600),
    (*b"SPCH", 1, 14, 0xab8c0a52a837638d),
    (*b"STAT", 1, 5, 0x1501c9de8c2422a2),
    (*b"STMG", 1, 51, 0xecdd0626d72c7e90),
    (*b"SUMN", 1, 11, 0x3c412e6e2de7ac05),
    (*b"TEAM", 1, 9, 0x555646742c80f66a),
    (*b"THIF", 1, 22, 0xc366afc658f44b1e),
    (*b"TRAN", 1, 74, 0x3c1629acb2bf0a2c),
    (*b"TRCH", 1, 4, 0x4b2b5a7f9c204d3e),
    (*b"TRIG", 1, 15, 0xacadd049c2830aba),
];

/// (header length, header fingerprint): `INFO` and `PLUG`.
const HEADER: (usize, u64) = (82, 0xf9ae_0e93_f5b4_5cd4);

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
        assert_eq!(
            pinned,
            Some(&(*tag, *version, *len, *hash)),
            "{name}: {line}"
        );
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
    b"FAVS", b"MARK", b"TEAM", b"CTRL", b"CART", b"RIDE", b"CHAR", b"TRIG",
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

#[test]
fn the_full_save_reads_back_whole() {
    let save = full_save();
    let bytes = sky_save::write_with_plugins(&save, &PLUGINS);
    let (back, report) = read(&bytes).expect("reads");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back, save);
}

// --------------------------------------------------- the table itself

/// Entries are added where their tag sorts, so that two branches adding a
/// section each do not meet at the end.
#[test]
fn the_table_is_by_tag() {
    let tags = sky_save::OPTIONAL_SECTIONS;
    assert!(tags.windows(2).all(|w| w[0] < w[1]), "{tags:?}");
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

/// The driving follows the modifiers' list, empty or not.
#[test]
fn the_players_driving_is_saved_with_no_modifier_running() {
    for ai_driven in [false, true] {
        let mut save = full_save();
        save.runtime.controls.modifiers.clear();
        save.runtime.controls.ai_driven = ai_driven;
        let got = read(&sky_save::write_without(&save, &PLUGINS, &[])).expect("read");
        assert_eq!(got.0.runtime.controls, save.runtime.controls);
    }
}

/// A tail of modifiers no game holds is refused.
#[test]
fn a_hostile_tail_of_modifiers_is_refused() {
    use sky_runtime::image_space::{MAX_MODIFIERS, Modifier};
    let refused = |spoil: &dyn Fn(&mut Vec<Modifier>)| {
        let mut save = full_save();
        spoil(&mut save.runtime.controls.modifiers);
        let only = all_but(*b"CTRL");
        read(&sky_save::write_without(&save, &PLUGINS, &only)).is_err()
    };
    assert!(!refused(&|_| {}));
    let other = |m: &Modifier, n| Modifier { form: f(n), ..*m };
    assert!(refused(&|m| m.push(m[0])), "one record twice");
    assert!(refused(&|m| m.push(other(&m[0], 49))), "two on the chain");
    assert!(
        refused(&|m| {
            for n in 0..MAX_MODIFIERS as u32 {
                let new = other(&m[0], 100 + n);
                m.push(Modifier {
                    chain: false,
                    ..new
                });
            }
        }),
        "too many"
    );
    assert!(refused(&|m| m[0].strength = f32::NAN), "strength");
    assert!(refused(&|m| m[0].time = -1.0), "time");
    assert!(refused(&|m| m[0].weight = 2.0), "weight");
    assert!(refused(&|m| m[0].rate = f32::INFINITY), "rate");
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

/// The breath comes back, and one no player holds is refused.
#[test]
fn a_hostile_breath_is_refused() {
    let with = |held: f32| {
        let mut save = full_save();
        save.runtime.breath = held;
        read(&sky_save::write_without(
            &save,
            &PLUGINS,
            &all_but(*b"BRTH"),
        ))
    };
    assert_eq!(with(17.5).expect("read").0.runtime.breath, 17.5);
    assert_eq!(with(0.0).expect("read").0.runtime.breath, 0.0);
    for held in [f32::NAN, f32::INFINITY, -1.0, 1e30] {
        assert!(with(held).is_err(), "{held}");
    }
}

/// The torch's seconds come back, and a time no torch burns is refused.
#[test]
fn a_hostile_torch_is_refused() {
    let with = |burned: f32| {
        let mut save = full_save();
        save.runtime.torch = burned;
        read(&sky_save::write_without(
            &save,
            &PLUGINS,
            &all_but(*b"TRCH"),
        ))
    };
    assert_eq!(with(90.5).expect("read").0.runtime.torch, 90.5);
    for burned in [f32::NAN, f32::INFINITY, -1.0, 1e30] {
        assert!(with(burned).is_err(), "{burned}");
    }
}

/// The harvested plants come back, and one listed twice is refused.
#[test]
fn a_plant_harvested_twice_is_refused() {
    let with = |plants: Vec<sky_loadorder::GlobalFormId>| {
        let mut save = full_save();
        save.runtime.harvested = plants;
        read(&sky_save::write_without(
            &save,
            &PLUGINS,
            &all_but(*b"HARV"),
        ))
    };
    let plant = full_save().runtime.harvested;
    assert_eq!(
        with(plant.clone()).expect("read").0.runtime.harvested,
        plant
    );
    assert!(with([plant.clone(), plant].concat()).is_err());
}
