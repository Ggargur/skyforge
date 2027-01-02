//! Casting in the game: the player's and the NPCs' spells, how they
//! reach their targets, weapon enchantments, staves and poisons, and what
//! paralysis, calm and fear do to a fight. Synthetic records
//! ([`sky_world::magic_fixture`]).

use std::sync::Arc;

use glam::Vec3;
use sky_ai::{ActorSpec, AiConfig, GameTime};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::ai::{AiDriver, AiFrame};
use sky_game::boot::GameLog;
use sky_game::combat::player_turn::{CombatFrame, PlayerTurn, player_turn};
use sky_game::combat::swing::Press;
use sky_game::combat::{Blow, BlowKind, Gear, NoCast, Phase, Swing};
use sky_game::inventory::equip;
use sky_game::item_menus::{ItemsContext, ItemsView};
use sky_game::player::Act;
use sky_game::player_graph::{PlayerAct, PlayerFrame, PlayerGraph};
use sky_hkx::behavior::{
    BehaviorGraph, CharacterData, Node, NodeKind, State, StateMachine, Transition, transition_flags,
};
use sky_hkx::graph::Project;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_papyrus::testutil::{Func, Script};
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::magic::{Cast, FEET, HAND_LEFT, HAND_RIGHT};
use sky_runtime::{Message, Runtime};
use sky_world::World;
use sky_world::actors::{ActorRecords, EquippedWeapon, Form};
use sky_world::magic_fixture as mx;
use sky_world::perk_fixture as px;
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const DT: f32 = 1.0 / 60.0;

const SWORD: u32 = 0x800;
/// A sword with [`mx::FIRE_ENCHANTMENT`] and 35 charge.
const FIRE_SWORD: u32 = 0x801;
/// A staff of [`mx::STAFF_ENCHANTMENT`] with 50 charge.
const STAFF: u32 = 0x802;
/// Target location: 30 fire damage within 10 feet of where it lands, as
/// far as its effect's projectile reaches.
const BLAST: u32 = 0x1900;
const BLAST_RANGE: f32 = mx::FLAME_RANGE;
const ETHEREAL_EFFECT: u32 = 0x1b14;
const ETHEREAL: u32 = 0x1b15;
const TRAP_EFFECT: u32 = 0x1b10;
const TRAP_ENCHANTMENT: u32 = 0x1b11;
const TRAP_SWORD: u32 = 0x1b12;
const GEM: u32 = 0x1b13;

/// A form of `Magic.esp`, the second plugin.
fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn weap(id: u32, edid: &str, anim: u8, damage: u16, enchantment: Option<(u32, u16)>) -> Vec<u8> {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(9.0f32.to_le_bytes());
    data.extend(damage.to_le_bytes());
    let mut dnam = vec![0u8; 100];
    dnam[0] = anim;
    dnam[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    dnam[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    dnam[76..80].copy_from_slice(&6u32.to_le_bytes());
    let mut body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &data),
        sub(b"DNAM", &dnam),
    ]
    .concat();
    if let Some((e, charge)) = enchantment {
        body.extend(sub(b"EITM", &e.to_le_bytes()));
        body.extend(sub(b"EAMT", &charge.to_le_bytes()));
    }
    record(b"WEAP", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &[], None);
    f.extend(mx::magic_groups(None));
    f.extend(group(
        *b"WEAP",
        0,
        &[
            weap(SWORD, "IronSword", 1, 7, None),
            weap(
                FIRE_SWORD,
                "FireSword",
                1,
                7,
                Some((mx::FIRE_ENCHANTMENT, 35)),
            ),
            weap(STAFF, "Staff", 8, 0, Some((mx::STAFF_ENCHANTMENT, 50))),
            weap(TRAP_SWORD, "TrapSword", 1, 7, Some((TRAP_ENCHANTMENT, 35))),
        ]
        .concat(),
    ));
    // Become Ethereal: on oneself.
    f.extend(group(
        *b"MGEF",
        0,
        &mx::mgef(&mx::Effect {
            id: ETHEREAL_EFFECT,
            edid: "Ethereal",
            archetype: 41,
            resist: -1,
            skill: -1,
            casting: 1,
            delivery: 0,
            ..mx::Effect::default()
        }),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &mx::spel(
            ETHEREAL,
            "BecomeEthereal",
            mx::Spit {
                casting: 1,
                ..Default::default()
            },
            &[mx::effect(ETHEREAL_EFFECT, 0.0, 0, 8, &[])],
        ),
    ));
    // A Soul Trap enchantment and a gem for what it takes.
    f.extend(group(
        *b"MGEF",
        0,
        &mx::mgef(&mx::Effect {
            id: TRAP_EFFECT,
            edid: "SoulTrapContact",
            archetype: 23,
            resist: -1,
            skill: -1,
            casting: 1,
            delivery: 1,
            ..mx::Effect::default()
        }),
    ));
    f.extend(group(
        *b"ENCH",
        0,
        &mx::ench(
            TRAP_ENCHANTMENT,
            "EnchSoulTrap",
            5,
            (1, 1),
            6,
            &[mx::effect(TRAP_EFFECT, 0.0, 0, 10, &[])],
        ),
    ));
    f.extend(group(
        *b"SLGM",
        0,
        &record(
            b"SLGM",
            0,
            GEM,
            &[sub(b"EDID", &zstr("Gem")), sub(b"SLCP", &[5])].concat(),
        ),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &mx::spel(
            BLAST,
            "Blast",
            mx::Spit {
                casting: 1,
                delivery: 4,
                range: BLAST_RANGE,
                ..Default::default()
            },
            &[mx::effect(mx::FIRE_EFFECT, 30.0, 10, 0, &[])],
        ),
    ));
    f.extend(group(
        *b"MGEF",
        0,
        &mx::mgef(&mx::Effect {
            id: BURST_EFFECT,
            edid: "BurstFFAimed",
            flags: 0x5,
            actor_value: 24,
            resist: -1,
            skill: -1,
            projectile: mx::BOLT_PROJECTILE,
            explosion: BOOM,
            casting: 1,
            delivery: 2,
            ..mx::Effect::default()
        }),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &mx::spel(
            BURST,
            "Burst",
            mx::Spit {
                casting: 1,
                delivery: 2,
                ..Default::default()
            },
            &[mx::effect(BURST_EFFECT, 5.0, 0, 0, &[])],
        ),
    ));
    // Those of each of the first two hold the third's as friend or ally.
    let faction = |form: u32, reaction: Option<u32>| {
        let mut body = sub(b"EDID", &zstr("Side"));
        if let Some(r) = reaction {
            let mut x = id(THEIRS).0.to_le_bytes()[..4].to_vec();
            x[3] = 1;
            x.extend(0i32.to_le_bytes());
            x.extend(r.to_le_bytes());
            body.extend(sub(b"XNAM", &x));
        }
        record(b"FACT", 0, form, &body)
    };
    f.extend(group(
        *b"FACT",
        0,
        &[
            faction(THEIRS, None),
            faction(ALLIES, Some(2)),
            faction(FRIENDS, Some(3)),
        ]
        .concat(),
    ));
    f.extend(sky_world::perk_fixture::dual_casting_group());
    f.extend(group(
        *b"EQUP",
        0,
        &record(b"EQUP", 0, BOTH_HANDS, &sub(b"EDID", &zstr("BothHands"))),
    ));
    // A rune: a lobber waiting for someone within 150 units, going off
    // as [`BOOM`].
    let mut proj = vec![0u8; 92];
    proj[0..2].copy_from_slice(&6u16.to_le_bytes());
    proj[2..4].copy_from_slice(&2u16.to_le_bytes());
    proj[28..32].copy_from_slice(&150.0f32.to_le_bytes());
    proj[36..40].copy_from_slice(&BOOM.to_le_bytes());
    proj[72..76].copy_from_slice(&50.0f32.to_le_bytes());
    let proj = [sub(b"EDID", &zstr("RuneProj")), sub(b"DATA", &proj)].concat();
    f.extend(group(*b"PROJ", 0, &record(b"PROJ", 0, RUNE_PROJ, &proj)));
    f.extend(group(
        *b"MGEF",
        0,
        &mx::mgef(&mx::Effect {
            id: RUNE_EFFECT,
            edid: "RuneFFLocation",
            flags: 0x5,
            actor_value: 24,
            resist: -1,
            skill: -1,
            projectile: RUNE_PROJ,
            casting: 1,
            delivery: 4,
            ..mx::Effect::default()
        }),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &mx::spel(
            RUNE,
            "Rune",
            mx::Spit {
                casting: 1,
                delivery: 4,
                range: 20.0,
                ..Default::default()
            },
            &[mx::effect(RUNE_EFFECT, 50.0, 0, 0, &[])],
        ),
    ));
    // A master spell (both hands, aimed) and a lesser power (on self).
    f.extend(group(
        *b"SPEL",
        0,
        &[
            equip_spell(
                BLIZZARD,
                "Blizzard",
                0,
                (1, 2),
                BOTH_HANDS,
                mx::FIREBOLT_EFFECT,
            ),
            equip_spell(POWER, "Power", 3, (1, 0), 0, mx::HEAL_EFFECT),
            // Cast on oneself: 30 fire damage within 10 feet.
            mx::spel(
                STORM,
                "Storm",
                mx::Spit {
                    casting: 1,
                    delivery: 0,
                    ..Default::default()
                },
                &[mx::effect(mx::FIREBOLT_EFFECT, 30.0, 10, 0, &[])],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"EXPL",
        0,
        &[
            expl(BOOM, 40.0, 200.0, 0.0, 0, None),
            expl(BOOM_THROUGH, 40.0, 2000.0, 0.0, 0x10, None),
            expl(BOOM_WIDE, 40.0, 2000.0, 0.0, 0, None),
            expl(BOOM_FIRE, 0.0, 200.0, 0.0, 0, Some(mx::FIRE_ENCHANTMENT)),
            expl(BOOM_DOWN, 1.0, 200.0, 500.0, 0x4, None),
            expl(BOOM_NAN, f32::NAN, f32::NAN, f32::NAN, 0x4, None),
            expl(BOOM_HUGE, 1.0, 1e30, 1e30, 0, None),
            expl(BOOM_SHOVE, 0.0, 250.0, 1000.0, 0, None),
        ]
        .concat(),
    ));
    f
}

const RUNE_PROJ: u32 = 0x1b20;
const RUNE_EFFECT: u32 = 0x1b21;
const RUNE: u32 = 0x1b22;
const BOOM: u32 = 0x1a00;
const BOOM_THROUGH: u32 = 0x1a01;
const BOOM_WIDE: u32 = 0x1a02;
const BOOM_FIRE: u32 = 0x1a03;
const BOOM_DOWN: u32 = 0x1a04;
const BOOM_NAN: u32 = 0x1a05;
const BOOM_HUGE: u32 = 0x1a06;
const BOOM_SHOVE: u32 = 0x1a07;

fn expl(
    form: u32,
    damage: f32,
    radius: f32,
    force: f32,
    flags: u32,
    enchantment: Option<u32>,
) -> Vec<u8> {
    let mut data = vec![0u8; 52];
    data[24..28].copy_from_slice(&force.to_le_bytes());
    data[28..32].copy_from_slice(&damage.to_le_bytes());
    data[32..36].copy_from_slice(&radius.to_le_bytes());
    data[44..48].copy_from_slice(&flags.to_le_bytes());
    let mut body = sub(b"EDID", &zstr("Boom"));
    if let Some(e) = enchantment {
        body.extend(sub(b"EITM", &e.to_le_bytes()));
    }
    body.extend(sub(b"DATA", &data));
    record(b"EXPL", 0, form, &body)
}

const BOTH_HANDS: u32 = 0x900;
/// A firebolt-like effect that names [`BOOM`], and its spell.
const BURST_EFFECT: u32 = 0x1b00;
const BURST: u32 = 0x1b01;
/// Factions: the caster's, and those holding it as ally and as friend.
const THEIRS: u32 = 0x1b02;
const ALLIES: u32 = 0x1b03;
const FRIENDS: u32 = 0x1b04;
const BLIZZARD: u32 = 0x1901;
const POWER: u32 = 0x1902;
const STORM: u32 = 0x1903;

/// A spell of `kind` (`SPIT`) cast and delivered as `how`, in the `EQUP`
/// `slot` (0 none).
fn equip_spell(id: u32, edid: &str, kind: u32, how: (u32, u32), slot: u32, effect: u32) -> Vec<u8> {
    let mut spit = Vec::new();
    for x in [0u32, 0, kind] {
        spit.extend(x.to_le_bytes());
    }
    spit.extend(0.0f32.to_le_bytes());
    spit.extend(how.0.to_le_bytes());
    spit.extend(how.1.to_le_bytes());
    spit.extend([0u8; 12]);
    let mut body = sub(b"EDID", &zstr(edid));
    if slot != 0 {
        body.extend(sub(b"ETYP", &slot.to_le_bytes()));
    }
    body.extend(sub(b"SPIT", &spit));
    body.extend(mx::effect(effect, 20.0, 0, 0, &[]));
    record(b"SPEL", 0, id, &body)
}

struct Arena {
    world: Arc<World<'static>>,
    rt: Runtime,
    driver: AiDriver,
    player: Vec3,
    npc: GlobalFormId,
    hour: f64,
    collision: Option<CollisionWorld>,
}

/// The innkeeper with `gear` at `at`, the player at the origin facing +x
/// with 200 magicka.
fn arena(gear: impl FnOnce(&World<'_>) -> Gear, at: Vec3) -> Arena {
    arena_with(Vec::new(), gear, at)
}

/// [`arena`] with the plugins `extra` loaded after its own.
fn arena_with(
    extra: Vec<(&str, Vec<u8>)>,
    gear: impl FnOnce(&World<'_>) -> Gear,
    at: Vec3,
) -> Arena {
    arena_over(extra, MemorySource::default(), gear, at)
}

/// [`arena_with`] over the scripts of `src`.
fn arena_over(
    extra: Vec<(&str, Vec<u8>)>,
    src: MemorySource,
    gear: impl FnOnce(&World<'_>) -> Gear,
    at: Vec3,
) -> Arena {
    let mut files = vec![
        ("Doors.esm", doors_plugin()),
        ("Magic.esp", plugin()),
        ("Perks.esp", px::perk_plugin()),
    ];
    files.extend(extra);
    let world = world_of(files).expect("world");
    let mut rt = Runtime::new(Arc::clone(&world), src, GameLog::new(None).expect("log"));
    rt.start_new_game().expect("startup");
    let npc = fx::gid(fx::INNKEEPER);
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_actor(
        ActorSpec {
            reference: npc,
            packages: Vec::new(),
            feet: at,
            yaw: std::f32::consts::PI,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        gear(&world),
    );
    for (name, v) in [
        ("Health", 500.0),
        ("Stamina", 100.0),
        ("Magicka", 0.0),
        ("OneHanded", 30.0),
        ("Confidence", 4.0),
    ] {
        rt.set_actor_value(npc, name, v);
    }
    let player = rt.player();
    for (name, v) in [
        ("Health", 10_000.0),
        ("Magicka", 200.0),
        ("OneHanded", 20.0),
    ] {
        rt.set_actor_value(player, name, v);
    }
    Arena {
        world,
        rt,
        driver,
        player: Vec3::ZERO,
        npc,
        hour: 12.0,
        collision: None,
    }
}

fn bare(_: &World<'_>) -> Gear {
    Gear::default()
}

fn weapon(world: &World<'_>, item: u32) -> EquippedWeapon {
    match world.form(id(item)) {
        Some(Form::Weapon(info)) => EquippedWeapon {
            form: id(item),
            info,
        },
        other => panic!("{item:x}: {other:?}"),
    }
}

impl Arena {
    fn tick(&mut self) {
        self.hour += f64::from(DT) / 3600.0;
        let ready = |_: Vec3| true;
        self.driver.tick(AiFrame {
            world: &self.world,
            runtime: Some(&mut self.rt),
            collision: self.collision.as_mut(),
            player: self.player,
            dt: DT,
            time: GameTime::from_days_since_start(self.hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
    }

    fn run(&mut self, seconds: f32, mut done: impl FnMut(&Arena, &[Blow]) -> bool) -> Vec<Blow> {
        let mut blows = Vec::new();
        for _ in 0..(seconds / DT).round() as usize {
            self.tick();
            blows.extend(self.driver.combat.take_blows());
            if done(self, &blows) {
                break;
            }
        }
        blows
    }

    fn told(&self, what: &str) -> bool {
        self.driver
            .told
            .as_ref()
            .is_some_and(|t| t.iter().any(|e| e == what))
    }

    fn av(&self, who: GlobalFormId, name: &str) -> f32 {
        self.rt.actor_value(who, name).expect(name)
    }

    /// Makes `who`'s current `name` be `v` (not its base).
    fn have(&mut self, who: GlobalFormId, name: &str, v: f32) {
        let now = self.av(who, name);
        if v > now {
            self.rt.restore_actor_value(who, name, v - now);
        } else {
            self.rt.damage_actor_value(who, name, now - v);
        }
        close(self.av(who, name), v);
    }

    fn spell(&mut self, hand: usize, spell: u32) {
        assert!(
            self.driver
                .combat
                .player_equip_spell(&mut self.rt, hand, id(spell))
        );
    }

    /// Lets go of `hand`'s spell from chest height along +x.
    fn release(&mut self, hand: usize) -> Result<sky_game::combat::CastReport, NoCast> {
        self.release_along(hand, Vec3::X)
    }

    fn release_along(
        &mut self,
        hand: usize,
        dir: Vec3,
    ) -> Result<sky_game::combat::CastReport, NoCast> {
        self.driver.player_cast_release(
            &mut self.rt,
            None,
            self.player,
            self.player + Vec3::Z * 90.0,
            dir,
            hand,
        )
    }

    fn give_and_equip(&mut self, item: u32) {
        let p = self.rt.player();
        assert_eq!(self.rt.add_item(p, id(item), 1), 1);
        equip(&*self.world, &mut self.rt, p, id(item)).expect("equips");
        self.tick();
    }
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.05, "{a} != {b}");
}

fn spells(blows: &[Blow]) -> Vec<&Blow> {
    blows.iter().filter(|b| b.kind == BlowKind::Spell).collect()
}

#[test]
fn the_player_charges_a_firebolt_and_it_flies_to_its_target() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
        Err(NoCast::NoSpell)
    );
    assert!(!a.driver.combat.player_casts(&a.rt));
    // A weapon is not a spell.
    assert!(
        !a.driver
            .combat
            .player_equip_spell(&mut a.rt, HAND_RIGHT, id(SWORD))
    );
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    assert!(a.rt.actor_spells(player).contains(&id(mx::FIREBOLT)));
    assert!(a.driver.combat.player_casts(&a.rt));
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let cost = a.rt.spell_cost(player, &item);
    assert!(cost > 0.0 && cost <= 41.0, "{cost}");

    // Let go before it is charged: nothing goes, nothing is paid.
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
        Ok(id(mx::FIREBOLT))
    );
    a.run(0.2, |_, _| false);
    assert_eq!(
        a.driver.combat.player_casting(HAND_RIGHT),
        Some(id(mx::FIREBOLT))
    );
    assert_eq!(a.release(HAND_RIGHT), Err(NoCast::TooSoon));
    assert_eq!(a.release(HAND_RIGHT), Err(NoCast::NotCasting));
    close(a.av(player, "Magicka"), 200.0);

    // Charged for its half second, it goes and is paid for.
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.55, |_, _| false);
    let report = a.release(HAND_RIGHT).expect("goes");
    assert_eq!(report.item, id(mx::FIREBOLT));
    close(report.cost, cost);
    assert_eq!(report.stream, None);
    close(a.av(player, "Magicka"), 200.0 - cost);
    let bolt = a.driver.combat.arrows().first().expect("a bolt").clone();
    assert!(bolt.spell.is_some());
    assert_eq!(bolt.shooter, player);
    close(bolt.velocity.length(), mx::BOLT_SPEED);
    assert_eq!(a.av(a.npc, "Health"), 500.0, "not there yet");

    // 1200 units at 2400 a second, without gravity.
    let mut frames = 0;
    let blows = a.run(2.0, |_, b| {
        frames += 1;
        !b.is_empty()
    });
    assert!(
        (25..=32).contains(&frames),
        "{frames} frames for half a second"
    );
    let b = blows.first().expect("it hit");
    assert_eq!(
        (b.kind, b.attacker, b.target),
        (BlowKind::Spell, player, a.npc)
    );
    close(b.damage, 25.0);
    close(a.av(a.npc, "Health"), 475.0);
    assert!(
        a.driver.combat.arrows().is_empty(),
        "a spell does not stick"
    );
    // The one it hit fights back.
    let f = a.driver.combat.fighter(a.npc).expect("a fighter");
    assert_eq!(f.target, Some(player));

    // Without the magicka there is no cast.
    a.have(player, "Magicka", cost - 1.0);
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
        Err(NoCast::NoMagicka)
    );
    // Spent while it charged: none at release either.
    a.have(player, "Magicka", cost + 1.0);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.55, |_, _| false);
    a.have(player, "Magicka", 1.0);
    assert_eq!(a.release(HAND_RIGHT), Err(NoCast::NoMagicka));
    assert!(a.driver.combat.arrows().is_empty());
}

/// God mode: a cast that costs nothing needs no magicka either.
#[test]
fn god_mode_casts_with_no_magicka_left() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.have(player, "Magicka", 0.0);
    let cast = |a: &mut Arena| a.driver.combat.player_cast(&a.rt, HAND_RIGHT);
    assert_eq!(cast(&mut a), Err(NoCast::NoMagicka));
    a.rt.set_god(true);
    assert!(cast(&mut a).is_ok());
    a.run(0.55, |_, _| false);
    a.have(player, "Magicka", 0.0);
    assert!(a.release(HAND_RIGHT).is_ok());
    assert_eq!(a.av(player, "Magicka"), 0.0);
}

#[test]
fn a_bolt_that_misses_flies_on_and_is_gone() {
    let mut a = arena(bare, Vec3::new(0.0, 1200.0, 0.0));
    a.tick();
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.55, |_, _| false);
    a.release(HAND_RIGHT).expect("goes");
    assert_eq!(a.driver.combat.arrows().len(), 1);
    let blows = a.run(30.0, |a, _| a.driver.combat.arrows().is_empty());
    assert!(blows.is_empty());
    assert!(
        a.driver.combat.arrows().is_empty(),
        "it does not fly forever"
    );
    assert_eq!(a.av(a.npc, "Health"), 500.0);
}

#[test]
fn a_stream_burns_while_it_is_held_within_its_reach() {
    // Flames' projectile reaches 600 units.
    let mut a = arena(bare, Vec3::new(300.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_LEFT, mx::FLAMES);
    let item = a.rt.magic_item(id(mx::FLAMES)).expect("flames");
    let cost = a.rt.spell_cost(player, &item);
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_LEFT),
        Ok(id(mx::FLAMES))
    );
    let blows = a.run(1.0, |_, _| false);
    // 8 a second to health, the magicka by the second.
    close(a.av(a.npc, "Health"), 500.0 - 8.0);
    close(a.av(player, "Magicka"), 200.0 - cost);
    assert!(spells(&blows).len() >= 50, "a blow a frame");
    let report = a.release(HAND_LEFT).expect("ends");
    close(report.cost, cost);
    close(report.stream.expect("a stream"), 1.0);
    // Let go, it stops.
    a.run(0.5, |_, _| false);
    let health = a.av(a.npc, "Health");
    assert!(health >= 500.0 - 8.0 - 8.0 * 0.3, "{health}");
    let magicka = a.av(player, "Magicka");

    // Out of reach it burns no one, and costs all the same.
    a.player = Vec3::new(-400.0, 0.0, 0.0);
    a.have(a.npc, "Health", 500.0);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
    a.run(1.0, |_, _| false);
    assert!(a.av(a.npc, "Health") >= 499.9);
    assert!(a.av(player, "Magicka") < magicka - cost * 0.8);

    // It goes on until the magicka is gone, then ends by itself.
    a.rt.set_actor_value(player, "MagickaRate", 0.0);
    a.have(player, "Magicka", cost * 0.5);
    a.run(1.0, |_, _| false);
    assert_eq!(a.driver.combat.player_casting(HAND_LEFT), None);
    assert_eq!(a.release(HAND_LEFT), Err(NoCast::NotCasting));
}

#[test]
fn a_spell_on_oneself_and_a_touch() {
    let mut a = arena(bare, Vec3::new(120.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.rt.damage_actor_value(player, "Health", 100.0);
    let hurt = a.av(player, "Health");
    a.spell(HAND_LEFT, mx::FAST_HEALING);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
    a.tick();
    a.release(HAND_LEFT).expect("heals");
    close(a.av(player, "Health"), hurt + 50.0);
    assert!(a.driver.combat.take_blows().is_empty(), "no blow in a heal");
    assert!(
        a.driver
            .combat
            .fighter(a.npc)
            .is_none_or(|f| f.target.is_none())
    );

    // Burning hands: 5 a second for 4 seconds on the one in reach.
    a.spell(HAND_RIGHT, mx::BURNING);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.tick();
    a.release(HAND_RIGHT).expect("touches");
    a.run(5.0, |_, _| false);
    close(a.av(a.npc, "Health"), 480.0);
    // Out of reach it touches no one.
    a.player = Vec3::new(-600.0, 0.0, 0.0);
    a.have(a.npc, "Health", 500.0);
    a.tick();
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.tick();
    a.release(HAND_RIGHT).expect("cast into the air");
    a.run(1.0, |_, _| false);
    assert_eq!(a.av(a.npc, "Health"), 500.0);
}

#[test]
fn an_area_reaches_those_near_where_the_spell_lands_but_not_its_caster() {
    // It lands 600 units ahead; the area is 10 feet.
    let near = BLAST_RANGE + 8.0 * FEET;
    let mut a = arena(bare, Vec3::new(near, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, BLAST);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.tick();
    a.release(HAND_RIGHT).expect("goes");
    let blows = a.driver.combat.take_blows();
    assert_eq!(spells(&blows).len(), 1);
    close(a.av(a.npc, "Health"), 470.0);
    assert_eq!(a.av(player, "Health"), 10_000.0);

    // Farther than its area: no one.
    let mut a = arena(bare, Vec3::new(BLAST_RANGE + 14.0 * FEET, 0.0, 0.0));
    a.tick();
    a.spell(HAND_RIGHT, BLAST);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.tick();
    a.release(HAND_RIGHT).expect("goes");
    assert!(a.driver.combat.take_blows().is_empty());
    assert_eq!(a.av(a.npc, "Health"), 500.0);

    // At the caster's feet, the caster is spared.
    let mut a = arena(bare, Vec3::new(0.0, 3000.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, BLAST);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.tick();
    a.driver
        .player_cast_release(
            &mut a.rt,
            None,
            a.player,
            Vec3::Z * 90.0,
            Vec3::new(0.01, 0.0, -1.0),
            HAND_RIGHT,
        )
        .expect("goes");
    assert_eq!(a.av(player, "Health"), 10_000.0);
}

#[test]
fn an_area_spell_on_oneself_burns_the_others_and_teaches_for_them() {
    let mut a = arena(bare, Vec3::new(8.0 * FEET, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, STORM);
    for (health, learns) in [(470.0, true), (470.0, false)] {
        let before = a.rt.skill_xp("destruction");
        a.driver
            .combat
            .player_cast(&a.rt, HAND_RIGHT)
            .expect("cast");
        a.tick();
        a.release(HAND_RIGHT).expect("goes");
        assert_eq!(a.av(player, "Health"), 10_000.0);
        close(a.av(a.npc, "Health"), health);
        assert_eq!(a.rt.skill_xp("destruction") > before, learns);
        // Nobody near: nothing lands, nothing is learnt.
        a.player = Vec3::new(-2000.0, 0.0, 0.0);
        a.tick();
    }
}

#[test]
fn the_empty_hand_beside_a_spell_or_a_staff_punches() {
    let punch = |setup: &dyn Fn(&mut Arena)| {
        let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
        let player = a.rt.player();
        a.rt.set_actor_value(player, "UnarmedDamage", 4.0);
        a.tick();
        setup(&mut a);
        a.tick();
        let at = (a.player, 0.0);
        let press = a
            .driver
            .player_press(&mut a.rt, at, Swing::Left, false, None);
        assert_eq!(press, Press::Started);
        a.driver.combat.player_swinging().expect("a swing").swing
    };
    let spell = punch(&|a| a.spell(HAND_RIGHT, mx::FIREBOLT));
    let staff = punch(&|a| a.give_and_equip(STAFF));
    assert_eq!((spell, staff), (Swing::Left, Swing::Left));
    // Bare hands and a spell in that hand: the right one swings, as before.
    assert_eq!(punch(&|_| {}), Swing::Right);
    let both = punch(&|a| {
        a.spell(HAND_RIGHT, mx::FIREBOLT);
        a.spell(HAND_LEFT, mx::FIREBOLT);
    });
    assert_eq!(both, Swing::Right);
}

#[test]
fn an_enchanted_weapon_burns_on_a_hit_while_it_has_charge() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Enchanting", 0.0);
    a.tick();
    a.give_and_equip(FIRE_SWORD);
    assert!(!a.driver.combat.player_casts(&a.rt), "a sword swings");
    // 35 charge at 10 a hit: three hits burn, the fourth does not.
    for hit in 0..5 {
        let before = a.av(a.npc, "Health");
        let blow = a
            .driver
            .player_attack(&mut a.rt, a.player, 0.0, false)
            .expect("in reach");
        let blows = a.driver.combat.take_blows();
        let burns = spells(&blows);
        let charge = a.rt.weapon_charge(player, id(FIRE_SWORD), 35.0);
        if hit < 3 {
            assert_eq!(burns.len(), 1, "hit {hit}");
            close(burns[0].damage, 10.0);
            close(before - a.av(a.npc, "Health"), blow.damage + 10.0);
            close(charge, 35.0 - 10.0 * (hit + 1) as f32);
        } else {
            assert!(burns.is_empty(), "hit {hit}");
            close(before - a.av(a.npc, "Health"), blow.damage);
            close(charge, 5.0);
        }
        // Until the next swing can go.
        a.run(2.0, |_, _| false);
        a.driver.combat.take_blows();
    }

    // At Enchanting 50 a hit costs 1 − √(50 / 200), half.
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Enchanting", 50.0);
    a.tick();
    a.give_and_equip(FIRE_SWORD);
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    close(a.rt.weapon_charge(player, id(FIRE_SWORD), 35.0), 30.0);

    // An NPC's enchanted weapon does not run out.
    let mut a = arena(
        |w| Gear {
            weapon: Some(weapon(w, FIRE_SWORD)),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    let mut swings = 0;
    let blows = a.run(60.0, |_, b| {
        swings = b.iter().filter(|b| b.kind == BlowKind::Melee).count();
        swings >= 6
    });
    assert!(swings >= 6, "{swings} swings");
    let landed = blows
        .iter()
        .filter(|b| b.kind == BlowKind::Melee && b.damage > 0.0)
        .count();
    assert_eq!(spells(&blows).len(), landed);
}

#[test]
fn a_poisoned_weapon_poisons_once() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.give_and_equip(SWORD);
    assert!(a.rt.poison_weapon(player, id(mx::PARALYSIS_POISON)));
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert!(a.rt.magic_flags(a.npc).paralyzed);
    // Held for its five seconds: it does not strike back.
    let blows = a.run(4.5, |_, _| false);
    assert!(blows.iter().all(|b| b.attacker != a.npc), "{blows:?}");
    assert_eq!(
        a.driver.combat.fighter(a.npc).expect("fighter").phase,
        Phase::Paralyzed
    );
    let blows = a.run(20.0, |a, b| b.iter().any(|b| b.attacker == a.npc));
    assert!(blows.iter().any(|b| b.attacker == a.npc), "it fights again");
    assert!(!a.rt.magic_flags(a.npc).paralyzed);
    // The poison is used up.
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert!(!a.rt.magic_flags(a.npc).paralyzed);
}

/// A blow that leaves the victim alive and whose enchantment finishes it
/// is one blow: murder alone, without the assault.
#[test]
fn a_kill_by_the_enchantment_of_one_blow_is_murder_alone() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    // The second `perk` plugin's crime faction.
    let faction = GlobalFormId::new(2, px::CRIME_FACTION);
    let witness =
        a.rt.place_at(fx::gid(fx::INNKEEPER_BASE), a.npc, 1)
            .expect("a new reference");
    a.driver.add_actor(
        ActorSpec {
            reference: witness,
            packages: Vec::new(),
            feet: Vec3::new(0.0, 200.0, 0.0),
            yaw: -std::f32::consts::FRAC_PI_2,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        Gear::default(),
    );
    for who in [a.npc, witness] {
        a.rt.set_crime_faction(who, Some(faction));
    }
    a.run(1.5, |_, _| false);
    assert!(a.rt.detects(witness, player));
    a.give_and_equip(FIRE_SWORD);
    // The sword takes 7, the fire the rest.
    a.rt.set_actor_value(a.npc, "Health", 8.0);
    let blow = a
        .driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert!(matches!(blow.outcome, HitOutcome::Damaged(_)), "{blow:?}");
    assert!(a.rt.is_dead(a.npc));
    a.run(1.0, |_, _| false);
    assert_eq!(a.rt.crime_gold(faction).violent, 1000);
}

#[test]
fn one_ethereal_takes_no_swing_and_no_hostile_spell() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    a.tick();
    let cast = |a: &mut Arena, spell: u32| {
        let item = a.rt.magic_item(id(spell)).expect("a spell");
        a.rt.apply_magic(Cast {
            item: &item,
            target: a.npc,
            caster: None,
            seconds: None,
            splash: false,
        });
    };
    a.give_and_equip(TRAP_SWORD);
    (a.driver).set_idles(Arc::new(crate::combat::killmove_tree()));
    // Any blow would kill, and a killmove with it.
    a.rt.set_actor_value(a.npc, "Health", 2.0);
    cast(&mut a, ETHEREAL);
    let health = a.rt.actor_value(a.npc, "Health").expect("health");
    cast(&mut a, BLAST);
    let swing = a.driver.player_attack(&mut a.rt, a.player, 0.0, false);
    assert!(swing.is_none(), "it goes through");
    assert!(a.driver.combat.killmoves().is_empty());
    a.tick();
    assert_eq!(a.rt.actor_value(a.npc, "Health"), Some(health));
}

/// UESP "Skyrim:Become Ethereal": fighting ends the shout.
#[test]
fn attacking_ends_become_ethereal() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.give_and_equip(TRAP_SWORD);
    let item = a.rt.magic_item(id(ETHEREAL)).expect("a spell");
    a.rt.apply_magic(Cast {
        item: &item,
        target: player,
        caster: None,
        seconds: None,
        splash: false,
    });
    assert!(a.rt.magic_flags(player).ethereal);
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert!(!a.rt.magic_flags(player).ethereal);
}

#[test]
fn a_soul_trap_weapon_traps_by_its_own_killing_blow() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.give_and_equip(TRAP_SWORD);
    a.rt.add_item(player, id(GEM), 1);
    a.rt.set_actor_value(a.npc, "Health", 2.0);
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert!(a.rt.is_dead(a.npc));
    assert_eq!(a.rt.tempered(player, id(GEM)).len(), 1);
}

#[test]
fn a_staff_casts_from_its_charge() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.give_and_equip(STAFF);
    assert!(a.driver.combat.player_casts(&a.rt));
    // 50 charge at 20 a cast: two casts.
    for cast in 0..2 {
        assert_eq!(
            a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
            Ok(id(mx::STAFF_ENCHANTMENT))
        );
        a.tick();
        let report = a.release(HAND_RIGHT).expect("goes");
        close(report.cost, 20.0);
        let blows = a.run(2.0, |_, b| !b.is_empty());
        close(spells(&blows)[0].damage, 25.0);
        close(
            a.rt.weapon_charge(player, id(STAFF), 50.0),
            50.0 - 20.0 * (cast + 1) as f32,
        );
    }
    close(a.av(player, "Magicka"), 200.0);
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
        Err(NoCast::NoCharge)
    );
}

#[test]
fn a_weapon_in_hand_puts_the_right_hands_spell_away() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.spell(HAND_LEFT, mx::FLAMES);
    a.give_and_equip(SWORD);
    assert_eq!(a.rt.equipped_spell(player, HAND_RIGHT), None);
    assert_eq!(a.rt.equipped_spell(player, HAND_LEFT), Some(id(mx::FLAMES)));
    assert!(!a.driver.combat.player_casts(&a.rt));
    // And a spell in the right hand puts the weapon away.
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.tick();
    assert!(
        !a.driver.combat.player_casts(&a.rt) || a.rt.equipped_spell(player, HAND_RIGHT).is_some()
    );
    assert_eq!(
        a.rt.equipped_spell(player, HAND_RIGHT),
        Some(id(mx::FIREBOLT))
    );
    // The key that cycles goes through the spells it knows that can be
    // cast, and around.
    let first = a.driver.combat.player_next_spell(&mut a.rt).expect("one");
    let second = a.driver.combat.player_next_spell(&mut a.rt).expect("one");
    assert_ne!(first, second);
    assert_eq!(a.rt.equipped_spell(player, HAND_RIGHT), Some(second));
}

#[test]
fn an_npc_mage_casts_from_afar_while_it_has_the_magicka() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    a.rt.set_actor_value(a.npc, "Magicka", 100.0);
    a.rt.set_actor_value(a.npc, "MagickaRate", 0.0);
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let cost = a.rt.spell_cost(a.npc, &item);
    a.driver.combat.start(a.npc, player);
    let mut cast_frames = 0usize;
    let blows = a.run(20.0, |a, b| {
        let f = a.driver.combat.fighter(a.npc).expect("fighter");
        if f.phase == Phase::Casting && spells(b).is_empty() {
            cast_frames += 1;
            assert_eq!(a.driver.combat.casting(a.npc), Some(id(mx::FIREBOLT)));
        }
        !b.is_empty()
    });
    let b = blows.first().expect("its bolt hit");
    assert_eq!(
        (b.kind, b.attacker, b.target),
        (BlowKind::Spell, a.npc, player)
    );
    close(b.damage, 25.0);
    close(a.av(a.npc, "Magicka"), 100.0 - cost);
    // It charged it for the spell's half second.
    assert!(cast_frames as f32 * DT >= 0.5 - 2.0 * DT, "{cast_frames}");
    // It cast from where it stood.
    let at = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(at.distance(Vec3::new(1200.0, 0.0, 0.0)) < 1.0);

    // It casts until it cannot pay.
    let blows = a.run(60.0, |_, _| false);
    let casts = spells(&blows).len() + 1;
    assert_eq!(casts, (100.0 / cost).floor() as usize);
    assert!(a.av(a.npc, "Magicka") < cost);
    assert_eq!(a.driver.combat.casting(a.npc), None);
    // Then it is its fists, once the player is in their reach.
    a.player = Vec3::new(1120.0, 0.0, 0.0);
    let blows = a.run(30.0, |_, b| !b.is_empty());
    assert_eq!(blows.first().map(|b| b.kind), Some(BlowKind::Melee));
}

/// The art of an NPC's cast is pointed at its foe's chest, up or down.
#[test]
fn an_npcs_cast_is_aimed_at_the_chest_of_its_foe() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 400.0));
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    a.rt.set_actor_value(a.npc, "Magicka", 100.0);
    a.driver.combat.start(a.npc, player);
    let mut aimed = None;
    a.run(20.0, |a, _| {
        aimed = a.driver.combat.npc_casts().find_map(|c| c.3);
        aimed.is_some()
    });
    let chest = PlayerConfig::default().height * sky_game::combat::CHEST;
    let at = aimed.expect("a cast at the player");
    assert!(at.distance(Vec3::Z * chest) < 1.0, "{at}");
}

/// The stream an NPC keeps up is drawn from its hand at its foe's chest,
/// its top up: here from above and due north, where the shortest turn
/// of the model lays it on its back.
#[test]
fn an_npcs_stream_is_drawn_at_its_foe_with_its_top_up() {
    use sky_game::spell_fx::{FxFrame, SpellFx};
    let mut data = vec![0u8; 92];
    data[2] = 0x08;
    data[12..16].copy_from_slice(&mx::FLAME_RANGE.to_le_bytes());
    let body = [sub(b"MODL", &zstr("spray.nif")), sub(b"DATA", &data)].concat();
    let mut f = tes4(0, 0, &["Doors.esm", "Magic.esp"], None);
    let flame = 0x0100_0000 | mx::FLAME_PROJECTILE;
    f.extend(group(*b"PROJ", 0, &record(b"PROJ", 0, flame, &body)));
    let at = Vec3::new(0.0, 300.0, 200.0);
    let mut a = arena_with(vec![("Spray.esp", f)], bare, at);
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FLAMES)));
    a.rt.set_actor_value(a.npc, "Magicka", 100.0);
    a.driver.combat.start(a.npc, player);
    a.run(20.0, |a, _| {
        a.driver.combat.npc_casts().any(|c| c.3.is_some())
    });
    let mut scene = sky_game::sink::RecordingScene::default();
    let frame = FxFrame {
        world: &a.world,
        rt: Some(&a.rt),
        combat: &mut a.driver.combat,
        art: &mut Default::default(),
        place: &|_| Some((at, 0.0, 128.0)),
        thing: &|_| None,
        clock: 1.0,
    };
    SpellFx::default().update(frame, &mut scene);
    let drawn = scene.effects.values().find(|e| e.0.ends_with("spray.nif"));
    let m = drawn.expect("a stream").1;
    let chest = Vec3::Z * PlayerConfig::default().height * sky_game::combat::CHEST;
    let way = (chest - m.w_axis.truncate()).normalize();
    assert!(m.y_axis.truncate().distance(way) < 1e-3, "{m} {way}");
    assert!(m.x_axis.z.abs() < 1e-3 && m.z_axis.z > 0.1, "{m}");
}

#[test]
fn an_npc_heals_itself_when_it_is_low() {
    let mut a = arena(
        |w| Gear {
            weapon: Some(weapon(w, SWORD)),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FAST_HEALING)));
    a.rt.set_actor_value(a.npc, "Magicka", 300.0);
    a.rt.set_actor_value(a.npc, "HealRate", 0.0);
    a.driver.combat.start(a.npc, player);
    // Above half its health it fights.
    let blows = a.run(20.0, |_, b| !b.is_empty());
    assert_eq!(blows.first().map(|b| b.kind), Some(BlowKind::Melee));
    assert_eq!(a.av(a.npc, "Health"), 500.0);
    // Below, it heals: 50 a cast.
    a.rt.damage_actor_value(a.npc, "Health", 300.0);
    let mut healing = false;
    a.run(20.0, |a, _| {
        healing |= a.driver.combat.casting(a.npc) == Some(id(mx::FAST_HEALING));
        a.av(a.npc, "Health") >= 250.0
    });
    assert!(healing);
    let health = a.av(a.npc, "Health");
    assert!((250.0..=300.0).contains(&health), "{health}");
    assert!(a.av(a.npc, "Magicka") < 300.0);
    // Healed over half, it stops.
    a.run(10.0, |_, _| false);
    assert!(a.av(a.npc, "Health") <= 300.0);
}

#[test]
fn the_calmed_stop_fighting_and_the_afraid_flee() {
    let mut a = arena(
        |w| Gear {
            weapon: Some(weapon(w, SWORD)),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.rt.set_actor_value(a.npc, "Aggression", 0.0);
    a.driver.combat.start(a.npc, player);
    a.run(20.0, |_, b| !b.is_empty());
    let calm = a.rt.magic_item(id(mx::CALM)).expect("calm");
    a.rt.apply_magic(Cast {
        item: &calm,
        target: a.npc,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    assert!(a.rt.magic_flags(a.npc).calmed);
    a.run(1.0, |_, _| false);
    a.driver.combat.take_blows();
    let blows = a.run(10.0, |_, _| false);
    assert!(blows.is_empty(), "{blows:?}");
    assert_eq!(a.driver.combat.fighter(a.npc).and_then(|f| f.target), None);

    // Fear: it runs, whatever its confidence.
    assert!(a.rt.dispel_spell(a.npc, id(mx::CALM)));
    a.driver.combat.start(a.npc, player);
    a.run(20.0, |_, b| !b.is_empty());
    let fear = a.rt.magic_item(id(mx::FEAR)).expect("fear");
    a.rt.apply_magic(Cast {
        item: &fear,
        target: a.npc,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    assert!(a.rt.magic_flags(a.npc).afraid);
    a.run(3.0, |_, _| false);
    assert_eq!(
        a.driver.combat.fighter(a.npc).expect("fighter").phase,
        Phase::Fleeing
    );
}

#[test]
fn a_paralysed_player_neither_swings_nor_casts() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    let paralyze = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
    a.rt.apply_magic(Cast {
        item: &paralyze,
        target: player,
        caster: Some(a.npc),
        seconds: None,
        splash: false,
    });
    a.tick();
    assert_eq!(a.driver.combat.player_casting(HAND_RIGHT), None);
    assert_eq!(
        a.driver.combat.player_cast(&a.rt, HAND_RIGHT),
        Err(NoCast::Paralyzed)
    );
    assert!(
        a.driver
            .player_attack(&mut a.rt, a.player, 0.0, false)
            .is_none()
    );
    a.run(10.5, |_, _| false);
    assert!(a.driver.combat.player_cast(&a.rt, HAND_RIGHT).is_ok());
}

#[test]
fn a_loaded_game_casts_nothing() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FLAMES)));
    a.tick();
    a.spell(HAND_LEFT, mx::FLAMES);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
    a.tick();
    let snapshot = a.rt.snapshot();
    a.rt.restore(&snapshot);
    a.driver.combat.loaded();
    assert_eq!(a.driver.combat.player_casting(HAND_LEFT), None);
    // What is in the hand came back with the game.
    assert_eq!(a.rt.equipped_spell(player, HAND_LEFT), Some(id(mx::FLAMES)));
    let magicka = a.av(player, "Magicka");
    a.run(0.5, |_, _| false);
    assert!(a.av(player, "Magicka") >= magicka);
}

/// A mage that was casting when the game was saved goes on fighting
/// after the load.
#[test]
fn an_npc_casting_at_a_load_casts_again_after_it() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    a.rt.set_actor_value(a.npc, "Magicka", 1000.0);
    a.driver.combat.start(a.npc, player);
    a.run(20.0, |a, _| {
        a.driver.combat.fighter(a.npc).expect("fighter").phase == Phase::Casting
    });
    assert_eq!(a.driver.combat.casting(a.npc), Some(id(mx::FIREBOLT)));
    let snapshot = a.rt.snapshot();
    a.rt.restore(&snapshot);
    a.driver.combat.loaded();
    assert_eq!(a.driver.combat.casting(a.npc), None);
    assert_ne!(
        a.driver.combat.fighter(a.npc).expect("fighter").phase,
        Phase::Casting
    );
    let blows = a.run(20.0, |_, b| !b.is_empty());
    let b = blows.first().expect("it casts again");
    assert_eq!((b.kind, b.attacker), (BlowKind::Spell, a.npc));
}

/// Unrelenting Force in the player's voice, its words learned and
/// unlocked.
fn give_unrelenting_force(a: &mut Arena) {
    let player = a.rt.player();
    for w in [mx::WORD_FUS, mx::WORD_RO, mx::WORD_DAH] {
        assert!(a.rt.unlock_word(id(w)));
    }
    assert!(a.rt.equip_shout(player, id(mx::UNRELENTING_FORCE)));
}

/// Lets go of the shout key, aiming along +x.
fn shout_release(
    a: &mut Arena,
) -> Result<sky_game::combat::shout::ShoutReport, sky_runtime::shouts::NoShout> {
    a.driver.player_shout_release(
        &mut a.rt,
        None,
        a.player,
        a.player + Vec3::Z * 90.0,
        Vec3::X,
    )
}

#[test]
fn a_tap_of_the_shout_key_shouts_one_word_and_the_voice_recovers() {
    use sky_runtime::shouts::NoShout;
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    // It fights the player already, its fists up.
    a.driver.combat.start(a.npc, player);
    a.run(3.0, |_, _| false);
    assert_eq!(
        a.driver.combat.player_shout(&a.rt),
        Err(NoShout::NoShout),
        "nothing in the voice slot"
    );
    give_unrelenting_force(&mut a);
    assert_eq!(
        a.driver.combat.player_shout(&a.rt),
        Ok(id(mx::UNRELENTING_FORCE))
    );
    a.run(0.1, |_, _| false);
    let s = shout_release(&mut a).expect("shouts").shout;
    assert_eq!((s.words, s.spell), (1, id(mx::PUSH_1)));
    close(s.recovery, mx::RECOVERY[0]);
    // Fus reached the innkeeper in its cone: staggered.
    a.run(0.2, |_, _| false);
    let f = a.driver.combat.fighter(a.npc).expect("fighter");
    assert_eq!(f.phase, Phase::Staggered);
    assert_eq!(f.target, Some(player), "it fights back");
    // The voice recovers: nothing until then.
    assert_eq!(
        a.driver.combat.player_shout(&a.rt),
        Err(NoShout::Recovering)
    );
    a.run(15.0, |_, _| false);
    assert!(a.driver.combat.player_shout(&a.rt).is_ok());
}

#[test]
fn a_held_shout_key_shouts_every_word_once_it_reaches_the_last() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("shout");
    // fShoutTime2 (0.9 s): it goes by itself, with all three words.
    let mut went = None;
    a.run(1.5, |a, _| {
        if went.is_none() && a.driver.combat.player_shouting().is_none() {
            went = Some(a.rt.voice_recovery(player));
        }
        went.is_some()
    });
    let recovery = went.expect("the shout went at the last word");
    assert!(
        (mx::RECOVERY[2] - 1.0..=mx::RECOVERY[2]).contains(&recovery),
        "{recovery}"
    );
    // Too late to let go now.
    assert!(shout_release(&mut a).is_err());
}

#[test]
fn a_shout_reaches_everyone_in_its_cone_and_nobody_behind() {
    let mut a = arena(bare, Vec3::new(-600.0, 0.0, 0.0));
    a.tick();
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("shout");
    shout_release(&mut a).expect("shouts");
    a.run(0.3, |_, _| false);
    assert!(
        a.driver
            .combat
            .fighter(a.npc)
            .is_none_or(|f| f.phase != Phase::Staggered),
        "behind the player"
    );
}

#[test]
fn a_push_slides_its_target_away_staggered() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.start(a.npc, player);
    a.tick();
    let before = a.driver.ai.actor(a.npc).expect("actor").feet();
    // A push under the force that throws down (RAGDOLL_PUSH).
    a.rt.push_actor_away(player, a.npc, 4.5);
    a.run(0.5, |_, _| false);
    assert!(a.driver.combat.take_knockdowns().is_empty());
    let after = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(after.x - before.x > 20.0, "{before} -> {after}");
    assert!((after.y - before.y).abs() < 1.0);
    assert_eq!(
        a.driver.combat.fighter(a.npc).expect("fighter").phase,
        Phase::Staggered
    );
    // The player is pushed by the host's body.
    a.rt.push_actor_away(a.npc, player, 10.0);
    a.tick();
    let v = a.driver.combat.take_player_knock().expect("a push");
    assert!(v.x < 0.0 && v.z > 0.0, "{v}");
}

#[test]
fn a_push_on_the_player_tells_its_graph_what_it_broke_off() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    assert!(a.rt.add_spell(player, id(mx::FLAMES)));
    for hand in [HAND_LEFT, HAND_RIGHT] {
        assert!(
            a.driver
                .combat
                .player_equip_spell(&mut a.rt, hand, id(mx::FLAMES))
        );
        a.driver.combat.player_cast(&a.rt, hand).expect("casts");
    }
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("shout");
    a.tick();
    a.driver.told = Some(Vec::new());
    a.rt.push_actor_away(a.npc, player, 10.0);
    a.tick();
    assert_eq!(a.driver.combat.player_casting(HAND_LEFT), None);
    let told = a.driver.told.take().expect("told");
    for event in [
        "MLh_SpellRelease_Event",
        "MRh_SpellRelease_Event",
        "shoutStop",
    ] {
        assert!(told.iter().any(|t| t == event), "{event}: {told:?}");
    }
}

#[test]
fn a_shout_a_paralysis_breaks_off_is_stopped_in_the_graph() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("shout");
    let paralyze = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
    a.rt.apply_magic(Cast {
        item: &paralyze,
        target: player,
        caster: Some(a.npc),
        seconds: None,
        splash: false,
    });
    a.driver.told = Some(Vec::new());
    a.tick();
    assert_eq!(a.driver.combat.player_shouting(), None);
    let told = a.driver.told.take().expect("told");
    assert_eq!(told, ["shoutStart", "shoutStop"]);
}

#[test]
fn a_swing_reaches_as_far_as_the_weapon_of_its_hand() {
    use sky_game::combat::Swing;
    // Past the fist's reach, within the sword's.
    let mut a = arena(bare, Vec3::new(145.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let gear = Gear {
        left: Some(weapon(&a.world, SWORD)),
        ..Gear::default()
    };
    a.driver.combat.set_gear(player, gear);
    let at = (a.player, 0.0);
    let mut swing = |hand| a.driver.player_swing(&mut a.rt, at, hand, false, None);
    assert_eq!(swing(Swing::Right), None);
    let blow = swing(Swing::Left).expect("in reach");
    assert_eq!(blow.source, Some(id(SWORD)));
}

#[test]
fn a_load_tells_the_players_graph_what_was_up_and_no_more() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.told = Some(Vec::new());
    a.driver.forget_fights();
    assert_eq!(a.driver.told.replace(Vec::new()).unwrap(), ["Block(false)"]);
    assert!(a.rt.add_spell(player, id(mx::FLAMES)));
    assert!(
        a.driver
            .combat
            .player_equip_spell(&mut a.rt, HAND_LEFT, id(mx::FLAMES))
    );
    a.driver
        .combat
        .player_cast(&a.rt, HAND_LEFT)
        .expect("casts");
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("shout");
    a.driver.forget_fights();
    assert_eq!(
        a.driver.told.take().unwrap(),
        [
            "Block(false)",
            "Cast { right: false, on: false }",
            "shoutStop"
        ]
    );
}

#[test]
fn an_npc_with_a_shout_shouts_it_at_its_foe_and_its_voice_recovers() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    assert!(a.rt.add_shout(a.npc, id(mx::UNRELENTING_FORCE)));
    a.driver.combat.start(a.npc, player);
    let mut aimed = false;
    a.driver.told = Some(Vec::new());
    a.run(30.0, |a, _| {
        aimed |= a.driver.combat.casting(a.npc) == Some(id(mx::PUSH_3));
        a.rt.voice_recovery(a.npc) > 0.0
    });
    assert!(aimed, "it aimed its last word's spell");
    let left = a.rt.voice_recovery(a.npc);
    assert!(left > mx::RECOVERY[2] - 1.0, "{left}");
    // A stop at once would cut the exhale of a dragon's graph.
    a.tick();
    assert!(a.told("MT_BreathExhaleLong") && !a.told("shoutStop"));
    // Its voice recovers before it shouts again.
    a.run(10.0, |_, _| false);
    assert_ne!(a.driver.combat.casting(a.npc), Some(id(mx::PUSH_3)));
}

#[test]
fn a_ward_held_in_the_left_hand_breaks_and_the_hand_lets_go() {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_LEFT, mx::LESSER_WARD);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("ward");
    // Up and built.
    a.run(1.5, |_, _| false);
    assert_eq!(
        a.driver.combat.player_casting(HAND_LEFT),
        Some(id(mx::LESSER_WARD))
    );
    close(a.av(player, "WardPower"), mx::WARD_STRENGTH);
    let bolt = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let health = a.av(player, "Health");
    for _ in 0..2 {
        a.rt.apply_magic(Cast {
            item: &bolt,
            target: player,
            caster: Some(a.npc),
            seconds: None,
            splash: false,
        });
    }
    a.driver.told = Some(Vec::new());
    a.tick();
    // 50 against 40: 10 through, and the ward is gone from the hand.
    assert!(a.told(LEFT_OFF), "{:?}", a.driver.told);
    close(a.av(player, "Health"), health - 10.0);
    assert_eq!(a.driver.combat.player_casting(HAND_LEFT), None);
}

#[test]
fn a_summon_comes_for_its_time_follows_and_goes() {
    use sky_game::combat::summon::{FOLLOW_MAX, FOLLOW_MIN};
    let mut a = arena(bare, Vec3::new(3000.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_RIGHT, mx::CONJURE_ATRONACH);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.6, |_, _| false);
    a.release(HAND_RIGHT).expect("goes");
    a.tick();
    let s = a.driver.combat.take_summons();
    let s = s.first().expect("a summon");
    assert_eq!(
        (s.caster, s.creature, s.seconds),
        (player, id(mx::ATRONACH), mx::SUMMON_SECONDS as f32)
    );
    let at = s.at.expect("where it landed");
    assert!(at.x > 0.0, "{at}");
    // The host places it (here: off to the side).
    let creature = a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    a.driver.add_actor(
        ActorSpec {
            reference: creature,
            packages: Vec::new(),
            // Past the follow distance (and near enough to walk straight
            // back without a navmesh).
            feet: Vec3::new(0.0, 480.0, 0.0),
            yaw: 0.0,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        Gear::default(),
    );
    a.driver
        .combat
        .summoned(creature, player, mx::SUMMON_SECONDS as f32);
    // Farther than it may be, it comes back to its caster.
    a.run(10.0, |_, _| false);
    let d = a
        .driver
        .ai
        .actor(creature)
        .expect("actor")
        .feet()
        .distance(a.player);
    assert!((FOLLOW_MIN * 0.5..=FOLLOW_MAX).contains(&d), "{d}");
    assert_eq!(a.driver.combat.summoner(creature), Some(player));
    // A second one sends the first away.
    let second = a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    a.driver.combat.summoned(second, player, 5.0);
    assert_eq!(a.driver.combat.take_dismissed(), vec![creature]);
    // Its time up, it goes.
    a.run(5.5, |_, _| false);
    assert_eq!(a.driver.combat.take_dismissed(), vec![second]);
    assert!(a.driver.combat.summons().is_empty());
}

#[test]
fn twin_souls_lets_a_caster_keep_two_summons_and_a_third_sends_the_oldest_away() {
    let mut a = arena(bare, Vec3::new(3000.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.rt.add_perk(player, GlobalFormId::new(1, px::TWIN_SOULS));
    a.spell(HAND_RIGHT, mx::CONJURE_ATRONACH);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.6, |_, _| false);
    a.release(HAND_RIGHT).expect("goes");
    a.tick();
    let s = a.driver.combat.take_summons();
    assert_eq!(s.first().map(|s| s.limit), Some(2), "{s:?}");
    let place = |a: &mut Arena| a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    let ids = [place(&mut a), place(&mut a), place(&mut a)];
    for &c in &ids[..2] {
        a.driver.combat.summoned_up_to(c, player, 60.0, 2);
    }
    assert_eq!(a.driver.combat.summons().len(), 2);
    assert!(a.driver.combat.take_dismissed().is_empty());
    a.driver.combat.summoned_up_to(ids[2], player, 60.0, 2);
    assert_eq!(a.driver.combat.take_dismissed(), vec![ids[0]]);
    let mine: Vec<_> = a
        .driver
        .combat
        .summons()
        .iter()
        .map(|s| s.creature)
        .collect();
    assert_eq!(mine, vec![ids[1], ids[2]]);
}

#[test]
fn a_summon_with_no_room_to_track_it_is_dismissed_for_the_host_to_delete() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    a.tick();
    let made = |n: u32| GlobalFormId::new(sky_runtime::CREATED_PLUGIN, n);
    for n in 0..sky_save::MAX_SUMMONS as u32 {
        // One caster each: none sends another away.
        a.driver
            .combat
            .summoned(made(n), GlobalFormId::new(1, 0x9000 + n), 60.0);
    }
    assert_eq!(a.driver.combat.summons().len(), sky_save::MAX_SUMMONS);
    assert!(a.driver.combat.take_dismissed().is_empty());
    let extra = made(10_000);
    a.driver
        .combat
        .summoned(extra, GlobalFormId::new(1, 0xA000), 60.0);
    assert_eq!(a.driver.combat.summons().len(), sky_save::MAX_SUMMONS);
    assert_eq!(a.driver.combat.summoner(extra), None);
    assert_eq!(a.driver.combat.take_dismissed(), vec![extra]);
}

#[test]
fn a_load_takes_the_summons_of_the_game_left_behind_and_dismisses_nothing_of_the_loaded_one() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let gone = a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    let here = a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    a.driver.combat.summoned(gone, player, 60.0);
    a.driver.combat.summoned(here, player, 60.0);
    // The first went and the host has not taken it yet; the second is
    // at its caster's side: both are in the save (with the references
    // made at play), listed as summons.
    let snap = a.rt.snapshot();
    assert!(snap.refs.iter().any(|r| r.id == gone));
    assert!(snap.refs.iter().any(|r| r.id == here));
    assert_eq!(a.driver.combat.summons().len(), 1);
    // Before a load both leave the game left behind; the load itself
    // dismisses nothing (an id of theirs may name a loaded reference).
    let mut dropped = a.driver.combat.drop_summons();
    dropped.sort_unstable();
    assert_eq!(dropped, vec![gone, here]);
    for id in dropped {
        assert!(a.rt.delete_reference(id));
        assert!(a.rt.base_of(id).is_none());
    }
    a.driver.combat.loaded();
    assert!(a.driver.combat.take_dismissed().is_empty());
    assert!(a.driver.combat.summons().is_empty());
}

#[test]
fn a_summon_fights_who_fights_its_caster_and_never_the_caster() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let creature = a.rt.place_at(id(mx::ATRONACH), player, 1).expect("placed");
    a.driver.add_actor(
        ActorSpec {
            reference: creature,
            packages: Vec::new(),
            feet: Vec3::new(0.0, 200.0, 0.0),
            yaw: 0.0,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        Gear::default(),
    );
    a.driver.combat.summoned(creature, player, 60.0);
    a.driver.combat.start(a.npc, player);
    a.run(1.0, |_, _| false);
    assert_eq!(
        a.driver.combat.fighter(creature).and_then(|f| f.target),
        Some(a.npc)
    );
    // Told to fight its caster, it does not.
    a.driver.combat.start(creature, player);
    a.tick();
    assert_ne!(
        a.driver.combat.fighter(creature).and_then(|f| f.target),
        Some(player)
    );
}

#[test]
fn a_scroll_in_the_hand_is_read_like_a_spell_and_used_up() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    let scroll = id(mx::FIREBALL_SCROLL);
    a.tick();
    assert!(
        !a.driver
            .combat
            .player_equip_spell(&mut a.rt, HAND_RIGHT, scroll),
        "not carried"
    );
    assert_eq!(a.rt.add_item(player, scroll, 2), 2);
    assert!(
        a.driver
            .combat
            .player_equip_spell(&mut a.rt, HAND_RIGHT, scroll)
    );
    assert!(
        !a.rt.actor_spells(player).contains(&scroll),
        "a scroll is not learned"
    );
    assert!(a.driver.combat.player_casts(&a.rt));
    let mut blows = Vec::new();
    for left in [1, 0] {
        a.driver
            .combat
            .player_cast(&a.rt, HAND_RIGHT)
            .expect("reads");
        blows.extend(a.run(1.0, |_, _| false));
        let r = a.release(HAND_RIGHT).expect("goes");
        assert_eq!((r.item, r.cost), (scroll, 0.0));
        assert_eq!(a.rt.item_count(player, scroll), left);
        close(a.av(player, "Magicka"), 200.0);
    }
    // The last one read, the hand is empty.
    assert_eq!(a.rt.equipped_spell(player, HAND_RIGHT), None);
    blows.extend(a.run(3.0, |_, _| false));
    assert_eq!(spells(&blows).len(), 2, "both flew to the innkeeper");
}

// ------------------------------------------------------------ dual casting

impl Arena {
    /// Both hands charge `spell`; `perk` the player has the school's dual
    /// casting perk.
    fn both_hands(&mut self, spell: u32, perk: bool) {
        let player = self.rt.player();
        if perk {
            self.rt
                .add_perk(player, GlobalFormId::new(1, px::DESTRUCTION_DUAL_CASTING));
        }
        self.spell(HAND_LEFT, spell);
        self.spell(HAND_RIGHT, spell);
        for h in [HAND_LEFT, HAND_RIGHT] {
            self.driver.combat.player_cast(&self.rt, h).expect("cast");
        }
    }
}

#[test]
fn two_hands_with_the_same_spell_and_the_perk_cast_it_once_for_more() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let single = a.rt.spell_cost(player, &item);
    a.both_hands(mx::FIREBOLT, true);
    let dual = a.driver.combat.player_dual(&a.rt).expect("a dual cast");
    assert!(dual.dual_cast);
    a.run(0.55, |_, _| false);
    let report = a.release(HAND_LEFT).expect("goes");
    assert!(report.dual);
    close(report.cost, single * 2.8);
    close(a.av(player, "Magicka"), 200.0 - single * 2.8);
    // One bolt, not two, and the other hand's cast went with it.
    assert_eq!(a.driver.combat.arrows().len(), 1);
    assert_eq!(a.driver.combat.player_casting(HAND_RIGHT), None);
    assert_eq!(a.release(HAND_RIGHT), Err(NoCast::NotCasting));
    // It flies as the dual data says, and hits 2.2 times as hard.
    close(
        a.driver.combat.arrows()[0].velocity.length(),
        mx::DUAL_BOLT_SPEED,
    );
    let blows = a.run(2.0, |_, b| !b.is_empty());
    close(spells(&blows)[0].damage, 25.0 * 2.2);
}

#[test]
fn without_the_perk_two_hands_cast_twice() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let single = a.rt.spell_cost(player, &item);
    a.both_hands(mx::FIREBOLT, false);
    assert!(a.driver.combat.player_dual(&a.rt).is_none());
    a.run(0.55, |_, _| false);
    for h in [HAND_RIGHT, HAND_LEFT] {
        let r = a.release(h).expect("goes");
        assert!(!r.dual);
        close(r.cost, single);
    }
    assert_eq!(a.driver.combat.arrows().len(), 2);
    close(a.av(player, "Magicka"), 200.0 - single * 2.0);
}

#[test]
fn a_dual_cast_is_for_two_hands_of_one_spell_not_a_marked_one() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    a.tick();
    // Two different spells.
    let player = a.rt.player();
    a.rt.add_perk(player, GlobalFormId::new(1, px::DESTRUCTION_DUAL_CASTING));
    a.spell(HAND_LEFT, mx::FIREBALL);
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    for h in [HAND_LEFT, HAND_RIGHT] {
        a.driver.combat.player_cast(&a.rt, h).expect("cast");
    }
    assert!(a.driver.combat.player_dual(&a.rt).is_none());
    let _ = (a.release(HAND_LEFT), a.release(HAND_RIGHT));
    // One hand only.
    a.spell(HAND_LEFT, mx::FIREBOLT);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    assert!(a.driver.combat.player_dual(&a.rt).is_none());
    let _ = (a.release(HAND_LEFT), a.release(HAND_RIGHT));
    // A spell marked "no dual cast".
    a.spell(HAND_LEFT, mx::FIREBOLT_NO_DUAL);
    a.spell(HAND_RIGHT, mx::FIREBOLT_NO_DUAL);
    for h in [HAND_LEFT, HAND_RIGHT] {
        a.driver.combat.player_cast(&a.rt, h).expect("cast");
    }
    assert!(a.driver.combat.player_dual(&a.rt).is_none());
}

#[test]
fn a_dual_cast_needs_the_magicka_of_its_dearer_cost() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.both_hands(mx::FIREBOLT, true);
    a.rt.set_actor_value(player, "MagickaRate", 0.0);
    // Enough for one cast (41), not for two hands (2.8 times that).
    a.have(player, "Magicka", 100.0);
    a.run(0.55, |_, _| false);
    assert_eq!(a.release(HAND_RIGHT), Err(NoCast::NoMagicka));
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(
        a.driver.combat.player_casting(HAND_LEFT),
        None,
        "both let go"
    );
}

#[test]
fn a_dual_stream_is_one_stronger_stream_paid_dearer() {
    // Flames: 8 a second at 300 units.
    let burn = |dual: bool| {
        let mut a = arena(bare, Vec3::new(300.0, 0.0, 0.0));
        let player = a.rt.player();
        a.tick();
        a.rt.set_actor_value(player, "MagickaRate", 0.0);
        if dual {
            a.both_hands(mx::FLAMES, true);
        } else {
            a.spell(HAND_LEFT, mx::FLAMES);
            a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
        }
        a.run(1.0, |_, _| false);
        let report = a.release(HAND_LEFT).expect("ends");
        assert_eq!(report.dual, dual);
        (
            500.0 - a.av(a.npc, "Health"),
            200.0 - a.av(player, "Magicka"),
        )
    };
    let ((one, paid_one), (two, paid_two)) = (burn(false), burn(true));
    assert!(one > 0.0 && paid_one > 0.0);
    assert!((two / one - 2.2).abs() < 0.05, "{one} {two}");
    assert!(
        (paid_two / paid_one - 2.8).abs() < 0.05,
        "{paid_one} {paid_two}"
    );
}

#[test]
fn a_dual_stream_waits_for_the_hand_that_came_later() {
    // Flames that take half a second to charge: the right hand has held
    // for 0.3 s when the left joins it, so the dual stream starts at 0.8 s
    // (the left hand's half second), not at the right hand's.
    let mut a = arena(bare, Vec3::new(300.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.rt.set_actor_value(player, "MagickaRate", 0.0);
    a.rt.add_perk(player, GlobalFormId::new(1, px::DESTRUCTION_DUAL_CASTING));
    a.spell(HAND_LEFT, mx::FLAMES_SLOW);
    a.spell(HAND_RIGHT, mx::FLAMES_SLOW);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.3, |_, _| false);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
    assert!(a.driver.combat.player_dual(&a.rt).is_some());
    // The right hand alone has charged long enough by now; the left has not.
    a.run(0.4, |_, _| false);
    close(a.av(player, "Magicka"), 200.0);
    assert_eq!(a.av(a.npc, "Health"), 500.0);
    a.run(0.5, |_, _| false);
    assert!(a.av(player, "Magicka") < 200.0);
    assert!(a.av(a.npc, "Health") < 500.0);
}

// ------------------------------------------------------- NPC dual casting

/// An NPC mage at 1200 units that knows the firebolt, with `magicka`, the
/// dual casting perk when `perk`, set on the player.
fn npc_mage(perk: bool, magicka: f32) -> Arena {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    if perk {
        a.rt.add_perk(a.npc, GlobalFormId::new(1, px::DESTRUCTION_DUAL_CASTING));
    }
    a.rt.set_actor_value(a.npc, "Magicka", magicka);
    a.rt.set_actor_value(a.npc, "MagickaRate", 0.0);
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    a
}

#[test]
fn an_npc_with_the_perk_casts_a_dual_cast_with_both_hands() {
    let mut a = npc_mage(true, 400.0);
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let single = a.rt.spell_cost(a.npc, &item);
    let mut dual_frames = 0usize;
    let blows = a.run(20.0, |a, b| {
        if a.driver
            .combat
            .npc_casts()
            .any(|(id, _, dual, _)| id == a.npc && dual)
        {
            dual_frames += 1;
            assert!(
                a.rt.is_dual_casting(a.npc),
                "IsDualCasting while it holds one"
            );
        }
        !b.is_empty()
    });
    assert!(dual_frames > 0, "it cast with both hands");
    let b = blows.first().expect("its bolt hit");
    // 2.2 times as hard, for 2.8 times the magicka.
    close(b.damage, 25.0 * 2.2);
    close(a.av(a.npc, "Magicka"), 400.0 - single * 2.8);
    // Once it goes it no longer holds one.
    a.run(0.2, |_, _| false);
    assert!(!a.rt.is_dual_casting(a.npc));
}

#[test]
fn an_npc_without_the_perk_or_the_magicka_casts_one_handed() {
    // No perk.
    let mut a = npc_mage(false, 400.0);
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let single = a.rt.spell_cost(a.npc, &item);
    let blows = a.run(20.0, |a, b| {
        assert!(!a.rt.is_dual_casting(a.npc));
        assert!(a.driver.combat.npc_casts().all(|(_, _, dual, _)| !dual));
        !b.is_empty()
    });
    close(blows[0].damage, 25.0);
    close(a.av(a.npc, "Magicka"), 400.0 - single);
    // The perk, but magicka for one cast and not for the dual cost.
    let mut a = npc_mage(true, single * 1.5);
    let blows = a.run(20.0, |a, b| {
        assert!(a.driver.combat.npc_casts().all(|(_, _, dual, _)| !dual));
        !b.is_empty()
    });
    close(blows[0].damage, 25.0);
    close(a.av(a.npc, "Magicka"), single * 0.5);
}

/// Whoever stops running, or whose game is loaded over, no longer holds
/// `IsDualCasting`.
#[test]
fn a_dual_cast_ends_with_the_caster_running_or_a_load() {
    let mut a = npc_mage(true, 400.0);
    a.run(5.0, |a, _| {
        a.driver.combat.npc_casts().any(|(_, _, dual, _)| dual)
    });
    assert!(a.rt.is_dual_casting(a.npc));
    // A load: what it cast is gone, and the runtime hears so at once;
    // if it casts again, that is a cast of the loaded game.
    a.driver.combat.loaded();
    a.tick();
    let again = a.driver.combat.npc_casts().any(|(_, _, dual, _)| dual);
    assert_eq!(a.rt.is_dual_casting(a.npc), again);
    // It leaves (a cell unloads): the flag goes.
    a.run(5.0, |a, _| {
        a.driver.combat.npc_casts().any(|(_, _, dual, _)| dual)
    });
    assert!(a.rt.is_dual_casting(a.npc));
    a.driver.remove_actor(a.npc);
    a.tick();
    assert!(!a.rt.is_dual_casting(a.npc));
}

#[test]
fn the_player_dual_casts_while_both_hands_hold_the_spell() {
    let mut a = arena(bare, Vec3::new(1200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    assert!(!a.rt.is_dual_casting(player));
    a.both_hands(mx::FIREBOLT, true);
    a.run(0.55, |_, _| false);
    assert!(a.rt.is_dual_casting(player), "both hands charged");
    a.release(HAND_LEFT).expect("goes");
    a.tick();
    assert!(!a.rt.is_dual_casting(player), "let go");
    // One hand alone is not a dual cast.
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(0.55, |_, _| false);
    assert!(!a.rt.is_dual_casting(player));
}

#[test]
fn a_dual_cast_is_posed_charged_at_the_dual_spells_time() {
    // `fMagicDualCastingTimeMult` 2: a firebolt's half second is one.
    let mut gmst = tes4(0, 0, &[], None);
    gmst.extend(group(
        *b"GMST",
        0,
        &record(
            b"GMST",
            0,
            0x900,
            &[
                sub(b"EDID", &zstr("fMagicDualCastingTimeMult")),
                sub(b"DATA", &2.0f32.to_le_bytes()),
            ]
            .concat(),
        ),
    ));
    let at = Vec3::new(1200.0, 0.0, 0.0);
    let mut a = arena_with(vec![("Slow.esp", gmst)], bare, at);
    let player = a.rt.player();
    a.tick();
    a.both_hands(mx::FIREBOLT, true);
    let charged = |a: &Arena| {
        let poses = a.driver.combat.player_cast_poses(player);
        poses.map(|p| p.expect("a pose").charged)
    };
    a.run(0.75, |_, _| false);
    assert_eq!(charged(&a), [false, false]);
    a.run(0.35, |_, _| false);
    assert_eq!(charged(&a), [true, true]);
}

// --------------------------------------------------------- ragdoll pushes

#[test]
fn a_strong_push_throws_its_target_down_instead_of_sliding_it() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.start(a.npc, player);
    a.tick();
    let before = a.driver.ai.actor(a.npc).expect("actor").feet();
    a.rt.push_actor_away(player, a.npc, 15.0);
    a.run(0.2, |_, _| false);
    // The host is asked for a ragdoll pushed away from the pusher, at the
    // speed of its force; the AI does not slide it.
    let down = a.driver.combat.take_knockdowns();
    assert_eq!(down.len(), 1);
    assert_eq!(down[0].actor, a.npc);
    assert_eq!(down[0].foe, Some(player), "it goes back at its foe");
    let v = down[0].velocity;
    close(v.x, 15.0 * sky_game::combat::PUSH_SPEED);
    close(v.y, 0.0);
    assert!(v.z > 0.0, "up too: {v}");
    let after = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(after.distance(before) < 1.0, "{before} -> {after}");
    assert!(a.driver.combat.take_knockdowns().is_empty(), "taken once");
}

#[test]
fn a_stagger_never_throws_down_whatever_its_magnitude() {
    // Unrelenting Force's words stagger with 0.75, 1.25 and 1.5; Turn
    // Undead, Banish Daedra and the Stagger enchantment with 100. Only the
    // push the last word's script gives throws an actor down.
    for spell in [mx::PUSH_1, mx::PUSH_2, mx::PUSH_3, mx::STAGGER_100] {
        let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
        let player = a.rt.player();
        a.tick();
        a.driver.combat.start(a.npc, player);
        a.tick();
        // A fighter that is drawing its weapon is not staggered.
        a.run(3.0, |a, _| {
            a.driver.combat.fighter(a.npc).expect("fighter").phase != Phase::Drawing
        });
        let item = a.rt.magic_item(id(spell)).expect("stagger spell");
        a.rt.apply_magic(Cast {
            item: &item,
            target: a.npc,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
        a.run(0.2, |_, _| false);
        assert!(
            a.driver.combat.take_knockdowns().is_empty(),
            "{spell:#x} only staggers"
        );
        assert!(!a.rt.is_ragdolled(a.npc));
        assert_eq!(
            a.driver.combat.fighter(a.npc).expect("fighter").phase,
            Phase::Staggered,
            "{spell:#x}"
        );
    }
}

#[test]
fn a_push_throws_down_once_even_with_its_spells_stagger() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.start(a.npc, player);
    a.tick();
    let item = a.rt.magic_item(id(mx::PUSH_3)).expect("push spell");
    a.rt.apply_magic(Cast {
        item: &item,
        target: a.npc,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    a.rt.push_actor_away(player, a.npc, 15.0);
    a.run(0.2, |_, _| false);
    let thrown = a.driver.combat.take_knockdowns();
    assert_eq!(thrown.len(), 1, "thrown once: {thrown:?}");
    close(thrown[0].velocity.x, 15.0 * sky_game::combat::PUSH_SPEED);
}

#[test]
fn a_push_that_lands_on_one_already_down_shoves_its_ragdoll() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.start(a.npc, player);
    a.tick();
    assert!(a.rt.ragdoll_actor(a.npc, Some(player)));
    a.rt.push_actor_away(player, a.npc, 15.0);
    a.run(0.2, |_, _| false);
    let thrown = a.driver.combat.take_knockdowns();
    assert_eq!(thrown.len(), 1, "{thrown:?}");
    assert_eq!(thrown[0].actor, a.npc);
    assert_eq!(thrown[0].foe, None, "it is down already: a shove only");
    close(thrown[0].velocity.x, 15.0 * sky_game::combat::PUSH_SPEED);
}

#[test]
fn nobody_is_thrown_down_who_is_dead_down_or_the_player() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.start(a.npc, player);
    a.tick();
    // The player is pushed by its own body.
    a.rt.push_actor_away(a.npc, player, 15.0);
    a.tick();
    assert!(a.driver.combat.take_knockdowns().is_empty());
    assert!(a.driver.combat.take_player_knock().is_some());
    // Someone bleeding out lies there already.
    a.rt.set_essential(a.npc, true);
    a.rt.damage_actor_value(a.npc, "Health", 10_000.0);
    a.run(0.5, |_, _| false);
    a.rt.push_actor_away(player, a.npc, 15.0);
    a.tick();
    assert!(a.driver.combat.take_knockdowns().is_empty());
    // A corpse is not.
    let mut b = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = b.rt.player();
    b.tick();
    assert!(b.rt.kill(b.npc, Some(player)));
    b.rt.push_actor_away(player, b.npc, 15.0);
    b.tick();
    assert!(b.driver.combat.take_knockdowns().is_empty());
}

/// A button held through a paralysis gets no release that would end its
/// block or draw.
#[test]
fn paralysis_ends_the_players_block_and_draw() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.player.blocking = true;
    a.driver.combat.player.draw = Some(1.0);
    let paralyze = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
    a.rt.apply_magic(Cast {
        item: &paralyze,
        target: player,
        caster: Some(a.npc),
        seconds: None,
        splash: false,
    });
    let corpses = |_: GlobalFormId| None;
    let out = player_turn(
        Vec::new(),
        &mut CombatFrame {
            turn: &mut PlayerTurn::default(),
            driver: &mut a.driver,
            rt: &mut a.rt,
            world: &a.world,
            collision: None,
            corpse_at: &corpses,
            dt: DT,
            feet: a.player,
            eye: a.player,
            forward: Vec3::X,
            cell: None,
            asleep: false,
            meet_ref: None,
            meet_distance: 200.0,
        },
    );
    assert!(out.paralyzed);
    assert!(!a.driver.combat.player.blocking);
    assert_eq!(a.driver.combat.player.draw, None);
}

/// One frame of the player's fight with `acts`.
fn acts(a: &mut Arena, turn: &mut PlayerTurn, acts: Vec<Act>) {
    let corpses = |_: GlobalFormId| None;
    player_turn(
        acts,
        &mut CombatFrame {
            turn,
            driver: &mut a.driver,
            rt: &mut a.rt,
            world: &a.world,
            collision: None,
            corpse_at: &corpses,
            dt: DT,
            feet: a.player,
            eye: a.player + Vec3::Z * 100.0,
            forward: Vec3::X,
            cell: None,
            asleep: false,
            meet_ref: None,
            meet_distance: 200.0,
        },
    );
}

/// Staggered and paralysed by the same blow, before the graph was told of
/// the stagger: it is still told that the block comes down.
#[test]
fn a_blow_that_staggers_and_paralyses_lowers_the_block() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.driver.combat.player.blocking = true;
    a.driver.combat.stagger_actor(player);
    let paralyze = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
    a.rt.apply_magic(Cast {
        item: &paralyze,
        target: player,
        caster: Some(a.npc),
        seconds: None,
        splash: false,
    });
    a.driver.told = Some(Vec::new());
    acts(&mut a, &mut PlayerTurn::default(), Vec::new());
    assert!(!a.driver.combat.player.blocking);
    assert!(!a.driver.combat.player_staggered());
    assert_eq!(a.driver.told.take(), Some(vec!["Block(false)".to_owned()]));
    // A load forgets both.
    a.driver.combat.player.blocking = true;
    a.driver.combat.stagger_actor(player);
    a.driver.combat.loaded();
    assert!(!a.driver.combat.player.blocking && !a.driver.combat.player_staggered());
}

/// Furniture, a ride or the water has the body: its graph is told of no
/// stagger, which would take it out of that pose. A block still comes down.
#[test]
fn a_seated_or_swimming_player_is_not_staggered() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    let mut turn = PlayerTurn::default();
    for seated in [true, false] {
        turn.set_seated(seated);
        a.driver.combat.stagger_actor(player);
        a.driver.told = Some(Vec::new());
        acts(&mut a, &mut turn, Vec::new());
        assert_eq!(a.driver.combat.player_staggered(), !seated);
        let told = a.driver.told.take().expect("told");
        assert_eq!(told.is_empty(), seated, "{told:?}");
    }
    // Into the water while it reels, and struck there.
    turn.set_swimming(true);
    for struck in [false, true] {
        a.driver.combat.player.blocking = struck;
        if struck {
            a.driver.combat.stagger_actor(player);
        }
        a.driver.told = Some(Vec::new());
        acts(&mut a, &mut turn, Vec::new());
        assert!(!a.driver.combat.player_staggered(), "{struck}");
        let told = a.driver.told.take().expect("told");
        let block = struck.then(|| "Block(false)".to_owned());
        assert_eq!(told, Vec::from_iter(block));
    }
}

#[test]
fn a_two_handed_spell_is_cast_once_by_the_left_key_too() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.add_spell(player, id(BLIZZARD));
    sky_game::magic_menu::choose(&mut a.rt, &a.world, id(BLIZZARD).0, false).expect("both");
    let mut turn = PlayerTurn::default();
    // The left hand's key, as the block button sends it.
    acts(&mut a, &mut turn, vec![Act::Block]);
    assert!(a.driver.combat.player_casting(HAND_RIGHT).is_some());
    assert!(a.driver.combat.player_casting(HAND_LEFT).is_none());
    acts(&mut a, &mut turn, vec![Act::Unblock]);
    assert!(a.driver.combat.player_casting(HAND_RIGHT).is_none());
}

#[test]
fn the_shout_key_casts_the_power_in_the_voice_slot() {
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.add_spell(player, id(POWER));
    sky_game::magic_menu::choose(&mut a.rt, &a.world, id(POWER).0, false).expect("voice");
    a.rt.damage_actor_value(player, "Health", 50.0);
    let before = a.rt.actor_value(player, "Health").unwrap();
    let mut turn = PlayerTurn::default();
    acts(&mut a, &mut turn, vec![Act::Shout]);
    acts(&mut a, &mut turn, vec![Act::ShoutRelease]);
    let after = a.rt.actor_value(player, "Health").unwrap();
    assert!(after - before > 19.0, "{before} -> {after}");
    assert!(a.driver.combat.player_shouting().is_none());
}

#[test]
fn the_left_swords_enchantment_burns_and_it_is_worn() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.rt.add_item(player, id(FIRE_SWORD), 1);
    let gear = Gear {
        weapon: Some(weapon(&a.world, SWORD)),
        left: Some(weapon(&a.world, FIRE_SWORD)),
        ..Gear::default()
    };
    a.driver.combat.set_gear(player, gear.clone());
    a.driver.player_swing(
        &mut a.rt,
        (a.player, 0.0),
        sky_game::combat::Swing::Left,
        false,
        None,
    );
    let blows = a.driver.combat.take_blows();
    assert_eq!(spells(&blows).len(), 1);
    assert!(a.rt.weapon_charge(player, id(FIRE_SWORD), 35.0) < 35.0);
    // An NPC's left weapon is kept on it, as its right one is.
    a.driver.combat.set_gear(a.npc, gear);
    assert!(a.driver.combat.worn(a.npc).contains(&id(FIRE_SWORD)));
}

#[test]
fn a_left_blow_uses_the_charge_of_the_left_hands_sword() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.rt.add_item(player, id(FIRE_SWORD), 2);
    for hand in [HAND_RIGHT, HAND_LEFT] {
        assert!(a.rt.set_hand(player, hand, Some(id(FIRE_SWORD))));
    }
    let gear = Gear {
        weapon: Some(weapon(&a.world, FIRE_SWORD)),
        left: Some(weapon(&a.world, FIRE_SWORD)),
        ..Gear::default()
    };
    a.driver.combat.set_gear(player, gear);
    a.driver.player_swing(
        &mut a.rt,
        (a.player, 0.0),
        sky_game::combat::Swing::Left,
        false,
        None,
    );
    let left = |hand| a.rt.hand_charge(player, hand, id(FIRE_SWORD), 35.0);
    assert!(left(HAND_LEFT) < 35.0, "{}", left(HAND_LEFT));
    close(left(HAND_RIGHT), 35.0);
}

/// What the player's graph is told when its left hand stops casting.
const LEFT_OFF: &str = "Cast { right: false, on: false }";

#[test]
fn a_stream_that_runs_dry_ends_in_the_graph() {
    let mut a = arena(bare, Vec3::new(300.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.spell(HAND_LEFT, mx::FLAMES);
    a.rt.set_actor_value(player, "MagickaRate", 0.0);
    a.have(player, "Magicka", 5.0);
    a.driver.told = Some(Vec::new());
    a.driver
        .combat
        .player_cast(&a.rt, HAND_LEFT)
        .expect("flames");
    a.run(5.0, |_, _| false);
    assert_eq!(a.driver.combat.player_casting(HAND_LEFT), None, "dry");
    assert!(a.told(LEFT_OFF), "{:?}", a.driver.told);
}

#[test]
fn an_npcs_cast_ends_in_its_graph() {
    let mut a = npc_mage(false, 400.0);
    a.driver.told = Some(Vec::new());
    a.run(20.0, |_, b| !b.is_empty());
    assert!(a.told("MRh_SpellRelease_Event"), "{:?}", a.driver.told);
}

#[test]
fn a_power_attack_does_not_stagger_the_paralysed() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.tick();
    a.give_and_equip(SWORD);
    a.rt.set_actor_value(player, "Stamina", 100.0);
    a.driver.combat.start(a.npc, player);
    let spell = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
    a.rt.apply_magic(Cast {
        item: &spell,
        target: a.npc,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    a.run(0.2, |_, _| false);
    let phase = |a: &Arena| a.driver.combat.fighter(a.npc).map(|f| f.phase);
    assert_eq!(phase(&a), Some(Phase::Paralyzed));
    let hit = a.driver.player_attack(&mut a.rt, a.player, 0.0, true);
    assert!(hit.is_some_and(|b| b.power));
    assert_eq!(phase(&a), Some(Phase::Paralyzed));
}

/// Nor does a spell's stagger, as a blow's and a trap's do not.
#[test]
fn a_spell_does_not_stagger_the_paralysed() {
    let mut a = arena(bare, Vec3::new(200.0, 0.0, 0.0));
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    a.tick();
    for spell in [mx::PARALYZE, mx::STAGGER_100] {
        let item = a.rt.magic_item(id(spell)).expect("spell");
        a.rt.apply_magic(Cast {
            item: &item,
            target: a.npc,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
        a.run(0.2, |_, _| false);
    }
    let phase = a.driver.combat.fighter(a.npc).map(|f| f.phase);
    assert_eq!(phase, Some(Phase::Paralyzed));
}

#[test]
fn a_foe_gone_within_the_draw_time_leaves_no_draw_behind() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    a.tick();
    let phase = |a: &Arena| a.driver.combat.fighter(a.npc).map(|f| f.phase);
    assert_eq!(phase(&a), Some(Phase::Drawing));
    a.rt.set_combat_target(a.npc, None);
    a.run(30.0, |_, _| false);
    assert!(
        matches!(phase(&a), None | Some(Phase::Calm)),
        "{:?}",
        phase(&a)
    );
}

#[test]
fn a_cast_broken_off_by_the_foes_going_ends_in_the_graph() {
    let mut a = npc_mage(false, 400.0);
    a.run(20.0, |a, _| {
        a.driver.combat.npc_casts().any(|c| c.0 == a.npc)
    });
    assert!(a.driver.combat.npc_casts().any(|c| c.0 == a.npc), "casting");
    a.driver.told = Some(Vec::new());
    a.rt.set_combat_target(a.npc, None);
    a.run(0.2, |_, _| false);
    assert!(a.told("MRh_SpellRelease_Event"), "{:?}", a.driver.told);
}

#[test]
fn a_greater_power_is_refused_for_a_day_after_its_use_and_says_so() {
    use sky_runtime::Message;
    use sky_runtime::shouts::NoShout;
    let mut a = arena(bare, Vec3::new(400.0, 0.0, 0.0));
    let (player, power) = (a.rt.player(), id(mx::DAILY_POWER));
    a.rt.add_spell(player, power);
    sky_game::magic_menu::choose(&mut a.rt, &a.world, power.0, false).expect("voice");
    let mut turn = PlayerTurn::default();
    // Pressed is not yet used: it is once it goes.
    acts(&mut a, &mut turn, vec![Act::Shout]);
    assert!(a.rt.power_ready(power));
    acts(&mut a, &mut turn, vec![Act::ShoutRelease]);
    assert!(!a.rt.power_ready(power));
    a.rt.take_messages();
    assert_eq!(a.driver.combat.player_shout(&a.rt), Err(NoShout::PowerUsed));
    acts(&mut a, &mut turn, vec![Act::Shout]);
    assert!(a.driver.combat.player_shouting().is_none());
    let said = a.rt.take_messages();
    assert!(
        said.contains(&Message::Setting("sMagicCastPowerUsed")),
        "{said:?}"
    );
    a.rt.advance_time(std::time::Duration::ZERO, false, 24.0);
    assert!(a.driver.combat.player_shout(&a.rt).is_ok());
}

/// A player graph that inhales on `shoutStart` and, when `exhales`,
/// exhales on the short exhale's event, raising `raises` on the way in;
/// `shoutStop` leaves it, and so does a block.
fn voice_graph(exhales: bool, raises: &[&str]) -> PlayerGraph {
    let names = [
        "shoutStart",
        "shoutStop",
        "MT_BreathExhaleShort",
        "Voice_SpellFire_Event",
        "blockStart",
    ];
    let index = |n: &str| names.iter().position(|e| *e == n).expect(n) as i32;
    let on = |event: &str, to_state: i32| Transition {
        event: index(event),
        to_state,
        to_nested_state: 0,
        priority: 0,
        flags: transition_flags::DISABLE_CONDITION,
        condition: None,
        blend: None,
        self_transition: 0,
    };
    let state = |id: i32, transitions, enter: &[&str]| State {
        id,
        name: format!("S{id}"),
        generator: None,
        transitions,
        enter_events: enter.iter().map(|n| index(n)).collect(),
        exit_events: Vec::new(),
        enter_payloads: Vec::new(),
        exit_payloads: Vec::new(),
        probability: 1.0,
        enable: true,
    };
    let inhale = if exhales {
        vec![on("MT_BreathExhaleShort", 2), on("shoutStop", 0)]
    } else {
        vec![on("shoutStop", 0)]
    };
    let root = Node {
        class: "hkbStateMachine".into(),
        name: "Root".into(),
        bindings: Vec::new(),
        kind: NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, vec![on("shoutStart", 1)], &[]),
                state(1, inhale, &[]),
                state(2, vec![on("shoutStop", 0), on("blockStart", 0)], raises),
            ],
            wildcard: Vec::new(),
            self_transition: 0,
            sync_variable: None,
        }),
    };
    let graph = BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root".into(),
        root: Some(0),
        variables: Vec::new(),
        events: names.iter().map(|n| (*n).to_owned()).collect(),
        nodes: vec![root],
    };
    let p = Project::new(CharacterData::default(), vec![("Root.hkx".into(), graph)]);
    PlayerGraph::new(Arc::new(p))
}

/// Frames with the player's graph running.
fn frames(a: &mut Arena, frames: usize) {
    for _ in 0..frames {
        let f = PlayerFrame {
            grounded: true,
            feet: a.player,
            ..PlayerFrame::default()
        };
        let player = a.rt.player();
        a.driver.animate_player(&f, DT, player);
        a.tick();
    }
}

/// An arena with `power` in the player's voice and `graph` on the player.
fn with_power(power: u32, graph: PlayerGraph) -> Arena {
    let mut a = arena(bare, Vec3::new(600.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.add_spell(player, id(power));
    sky_game::magic_menu::choose(&mut a.rt, &a.world, id(power).0, false).expect("voice");
    a.driver.set_player_graph(Some(graph));
    a.tick();
    a
}

fn press_and_release(a: &mut Arena) {
    let _ = a.driver.combat.player_shout(&a.rt);
    let _ = shout_release(a);
}

#[test]
fn a_power_goes_once_on_its_clip_s_mark() {
    let mark = "Voice_SpellFire_Event";
    let mut a = with_power(mx::DAILY_POWER, voice_graph(true, &[mark, mark]));
    let player = a.rt.player();
    let before = a.av(player, "FrostResist");
    press_and_release(&mut a);
    // Not on the key.
    assert_eq!(a.av(player, "FrostResist"), before);
    assert!(a.rt.power_ready(id(mx::DAILY_POWER)));
    // Pressed again while it is cast: nothing more.
    press_and_release(&mut a);
    frames(&mut a, 30);
    assert_eq!(a.av(player, "FrostResist") - before, 1.0);
    assert!(!a.rt.power_ready(id(mx::DAILY_POWER)));
    // The voice is busy until the clip is over (here: the wait's end).
    use sky_runtime::shouts::NoShout;
    let busy = a.driver.combat.player_shout(&a.rt);
    assert_eq!(busy, Err(NoShout::Recovering));
    frames(&mut a, 600);
    assert_eq!(a.av(player, "FrostResist") - before, 1.0);
    let after = a.driver.combat.player_shout(&a.rt);
    assert_eq!(after, Err(NoShout::PowerUsed));
}

#[test]
fn a_power_broken_off_before_its_mark_does_nothing_and_is_not_used() {
    type Break = fn(&mut Arena);
    let breaks: [(&str, Break); 3] = [
        ("a menu, a door", |a| a.driver.combat.break_player_power()),
        ("a load", |a| a.driver.forget_fights()),
        ("death", |a| {
            let player = a.rt.player();
            a.rt.kill(player, None);
        }),
    ];
    for (what, broken) in breaks {
        let graph = voice_graph(true, &["Voice_SpellFire_Event"]);
        let mut a = with_power(mx::DAILY_POWER, graph);
        let player = a.rt.player();
        let before = a.av(player, "FrostResist");
        press_and_release(&mut a);
        broken(&mut a);
        frames(&mut a, 600);
        assert_eq!(a.av(player, "FrostResist"), before, "{what}");
        assert!(a.rt.power_ready(id(mx::DAILY_POWER)), "{what}");
    }
}

#[test]
fn a_power_whose_graph_refuses_or_gives_no_mark_still_goes_once() {
    // Refused: at once. No mark: once the wait is over.
    for (graph, soon) in [(voice_graph(false, &[]), 4), (voice_graph(true, &[]), 600)] {
        let mut a = with_power(mx::DAILY_POWER, graph);
        let player = a.rt.player();
        let before = a.av(player, "FrostResist");
        press_and_release(&mut a);
        frames(&mut a, soon);
        assert_eq!(a.av(player, "FrostResist") - before, 1.0, "{soon}");
        frames(&mut a, 600);
        assert_eq!(a.av(player, "FrostResist") - before, 1.0, "{soon}");
    }
}

#[test]
fn a_power_whose_clip_is_left_before_the_mark_goes_then_and_frees_the_voice() {
    let mut a = with_power(mx::DAILY_POWER, voice_graph(true, &[]));
    let player = a.rt.player();
    let before = a.av(player, "FrostResist");
    press_and_release(&mut a);
    frames(&mut a, 5);
    assert_eq!(a.av(player, "FrostResist"), before, "still cast");
    a.driver.player_act(PlayerAct::Block(true));
    frames(&mut a, 3);
    assert_eq!(a.av(player, "FrostResist") - before, 1.0);
    use sky_runtime::shouts::NoShout;
    let after = a.driver.combat.player_shout(&a.rt);
    assert_eq!(after, Err(NoShout::PowerUsed), "not busy");
}

/// Paralysis on the killer breaks its pair, the NPC's or the player's:
/// nobody is held and the victim lives.
#[test]
fn a_paralysed_killer_s_pair_breaks() {
    for npc_kills in [true, false] {
        let mut a = arena(
            |w| Gear {
                weapon: Some(weapon(w, SWORD)),
                ..Gear::default()
            },
            Vec3::new(100.0, 0.0, 0.0),
        );
        let player = a.rt.player();
        a.tick();
        a.driver.set_idles(Arc::new(crate::combat::killmove_tree()));
        let (killer, victim) = if npc_kills {
            (a.npc, player)
        } else {
            a.give_and_equip(SWORD);
            (player, a.npc)
        };
        let health = a.rt.actor_value(victim, "Health").expect("health");
        a.rt.damage_actor_value(victim, "Health", health - 1.0);
        if npc_kills {
            a.driver.combat.start(a.npc, player);
            a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
        } else {
            a.driver.player_attack(&mut a.rt, a.player, 0.0, false);
        }
        assert_eq!(a.driver.combat.killmoves()[0].attacker, killer);
        a.run(0.3, |_, _| false);
        let paralyze = a.rt.magic_item(id(mx::PARALYZE)).expect("paralyze");
        a.rt.apply_magic(Cast {
            item: &paralyze,
            target: killer,
            caster: Some(victim),
            seconds: None,
            splash: false,
        });
        assert!(a.rt.magic_flags(killer).paralyzed);
        a.tick();
        assert!(a.driver.combat.killmoves().is_empty(), "{npc_kills}");
        assert!(a.driver.combat.player_held().is_none());
        if npc_kills {
            let phase = a.driver.combat.fighter(a.npc).expect("fighter").phase;
            assert_eq!(phase, Phase::Paralyzed);
        }
        a.run(4.0, |_, _| false);
        assert!(!a.rt.is_dead(victim), "{npc_kills}");
    }
}

/// A dart's enchantment (the poison) goes into whoever it hurts.
#[test]
fn a_shot_of_an_object_brings_its_enchantment() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    let health = a.av(npc, "Health");
    let enchantment = a.rt.magic_item(id(mx::FIRE_ENCHANTMENT));
    a.driver.combat.trap_shot(sky_runtime::traps::ObjectShot {
        source: id(SWORD),
        weapon: id(SWORD),
        ammo: sky_world::actors::EquippedAmmo {
            form: id(SWORD),
            info: Default::default(),
            projectile: None,
        },
        damage: 5.0,
        enchantment,
        from: [40.0, 0.0, 60.0],
        direction: [1.0, 0.0, 0.0],
    });
    a.run(1.0, |a, _| !a.driver.combat.arrows().is_empty());
    a.run(1.0, |_, _| false);
    // 5 of the shot, less armour, and 10 of fire.
    let took = health - a.av(npc, "Health");
    assert!(took > 11.0 && took <= 15.0, "{took}");
    assert_eq!(a.rt.combat_target(npc), None);
}

/// The inn's wall stands at x = 100 and faces +y: the object that casts.
fn statue(a: &mut Arena) -> GlobalFormId {
    let statue = fx::gid(fx::INN_WALL);
    a.rt.reference_loaded(statue);
    statue
}

#[test]
fn an_objects_stream_burns_who_it_faces_and_nobody_is_blamed() {
    let mut a = arena(bare, Vec3::new(100.0, 300.0, 0.0));
    let (player, npc) = (a.rt.player(), a.npc);
    a.tick();
    let statue = statue(&mut a);
    a.rt.cast_from(id(mx::FLAMES), statue, None, None);
    let blows = a.run(1.0, |_, _| false);
    close(a.av(npc, "Health"), 500.0 - 8.0);
    close(a.av(player, "Magicka"), 200.0);
    assert!(spells(&blows).is_empty(), "nobody struck: {blows:?}");
    assert_eq!(a.rt.combat_target(npc), None);
    assert_eq!(a.driver.combat.object_streams().count(), 1);

    // Interrupted, it ends.
    a.rt.interrupt_cast(statue);
    a.tick();
    assert_eq!(a.driver.combat.object_streams().count(), 0);
    let health = a.av(npc, "Health");
    a.run(1.0, |_, _| false);
    assert!(a.av(npc, "Health") >= health - 0.2);

    // So it does when its object goes, or a game is loaded.
    a.rt.cast_from(id(mx::FLAMES), statue, None, None);
    a.tick();
    assert_eq!(a.driver.combat.object_streams().count(), 1);
    a.rt.set_disabled(statue, true);
    a.tick();
    assert_eq!(a.driver.combat.object_streams().count(), 0);
    a.rt.set_disabled(statue, false);
    a.rt.cast_from(id(mx::FLAMES), statue, None, None);
    a.tick();
    a.driver.combat.loaded();
    assert_eq!(a.driver.combat.object_streams().count(), 0);
}

#[test]
fn an_objects_stream_does_not_burn_who_stands_behind_it() {
    let mut a = arena(bare, Vec3::new(100.0, -300.0, 0.0));
    let npc = a.npc;
    a.tick();
    let statue = statue(&mut a);
    a.rt.cast_from(id(mx::FLAMES), statue, None, None);
    a.run(1.0, |_, _| false);
    close(a.av(npc, "Health"), 500.0);
}

#[test]
fn a_remote_cast_blames_its_actor() {
    let mut a = arena(bare, Vec3::new(100.0, 300.0, 0.0));
    let (player, npc) = (a.rt.player(), a.npc);
    a.tick();
    let statue = statue(&mut a);
    a.rt.cast_from(id(mx::FLAMES), statue, Some(player), None);
    let blows = a.run(1.0, |_, _| false);
    assert!(
        spells(&blows).iter().all(|b| b.attacker == player) && !spells(&blows).is_empty(),
        "{blows:?}"
    );
    assert_eq!(a.rt.combat_target(npc), Some(player));
}

/// A ridge of ground across the way along +y, at y = 512.
fn ridge_along_x() -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: not found")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    let mut heights = vec![-200.0f32; 33 * 33];
    for col in 0..33 {
        heights[12 * 33 + col] = 600.0;
    }
    w.add_terrain(1, glam::Vec2::new(-2048.0, -1024.0), heights, [false; 4]);
    assert!(w.settle(std::time::Duration::from_secs(5)));
    w
}

#[test]
fn a_wall_stops_what_an_object_casts() {
    for wall in [false, true] {
        let mut a = arena(bare, Vec3::new(100.0, 900.0, 0.0));
        let npc = a.npc;
        a.collision = wall.then(ridge_along_x);
        a.tick();
        let statue = statue(&mut a);
        a.rt.reference_loaded(npc);
        a.rt.cast_from(id(mx::FIREBOLT), statue, None, Some(npc));
        a.run(1.5, |_, _| false);
        assert_eq!(a.av(npc, "Health") < 500.0, !wall, "{wall}");
    }
}

/// Storm Call places a new caster for each of its victims.
#[test]
fn a_remote_cast_blames_its_actor_however_many_objects_cast_before() {
    let mut a = arena(bare, Vec3::new(100.0, 300.0, 0.0));
    let (player, npc) = (a.rt.player(), a.npc);
    a.tick();
    let at = statue(&mut a);
    a.rt.cell_shown(fx::gid(fx::INN));
    // Each sends a missile the other way and is gone.
    for _ in 0..70 {
        let caster = a.rt.place_at(fx::gid(fx::WALL_BASE), at, 1);
        let caster = caster.expect("placed");
        let back = [0.0, 0.0, std::f32::consts::PI];
        (a.rt).set_reference_placement(caster, [100.0, 0.0, 0.0], back);
        a.rt.cast_from(id(mx::FIREBOLT), caster, Some(player), None);
        a.tick();
        assert_eq!(a.driver.combat.arrows().last().unwrap().shooter, caster);
        assert!(a.rt.delete_reference(caster));
    }
    a.run(10.0, |a, _| a.driver.combat.arrows().is_empty());
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(a.rt.combat_target(npc), None);

    // The missile is blamed on the player also once its caster is gone.
    a.rt.cast_from(id(mx::FIREBOLT), at, Some(player), None);
    a.tick();
    a.rt.set_disabled(at, true);
    let blows = a.run(1.0, |_, _| false);
    let hits = spells(&blows);
    assert_eq!(hits.len(), 1, "{blows:?}");
    assert_eq!(hits[0].attacker, player);
    assert_eq!(a.rt.combat_target(npc), Some(player));
}

#[test]
fn a_stream_goes_from_where_its_object_is_moved_to() {
    let mut a = arena(bare, Vec3::new(2100.0, 300.0, 0.0));
    let npc = a.npc;
    a.tick();
    let statue = statue(&mut a);
    a.rt.cast_from(id(mx::FLAMES), statue, None, None);
    a.run(0.5, |_, _| false);
    close(a.av(npc, "Health"), 500.0);
    (a.rt).set_reference_placement(statue, [2100.0, 0.0, 0.0], [0.0; 3]);
    a.run(1.0, |_, _| false);
    close(a.av(npc, "Health"), 500.0 - 8.0);
}

/// Sets off `expl` at `at`, by the player when `blamed`, and runs a frame
/// past it; returns what the innkeeper lost.
fn goes_off(a: &mut Arena, expl: u32, at: Vec3, blamed: bool) -> f32 {
    let (player, npc) = (a.rt.player(), a.npc);
    let before = a.av(npc, "Health");
    a.driver
        .combat
        .set_off(id(expl), at, blamed.then_some(player));
    a.tick();
    before - a.av(npc, "Health")
}

#[test]
fn an_explosion_reaches_who_stands_within_its_radius() {
    for (x, lost) in [(199.0, 40.0), (201.0, 0.0)] {
        let mut a = arena(bare, Vec3::new(x, 0.0, 0.0));
        a.tick();
        close(goes_off(&mut a, BOOM, Vec3::ZERO, false), lost);
        assert_eq!(a.driver.combat.take_went_off().len(), 1);
    }
}

#[test]
fn what_stands_between_shields_from_an_explosion_unless_it_ignores_that() {
    for (expl, lost) in [(BOOM_WIDE, 0.0), (BOOM_THROUGH, 40.0)] {
        let mut a = arena(bare, Vec3::new(100.0, 900.0, 0.0));
        a.collision = Some(ridge_along_x());
        a.tick();
        close(
            goes_off(&mut a, expl, Vec3::new(100.0, 200.0, 0.0), false),
            lost,
        );
    }
}

#[test]
fn an_explosion_is_blamed_on_who_did_it_and_on_nobody_else() {
    for blamed in [false, true] {
        let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
        let (player, npc) = (a.rt.player(), a.npc);
        a.tick();
        assert!(goes_off(&mut a, BOOM, Vec3::ZERO, blamed) > 0.0);
        let blows = a.driver.combat.take_blows();
        assert_eq!(blows.iter().any(|b| b.attacker == player), blamed);
        a.tick();
        assert_eq!(a.rt.combat_target(npc) == Some(player), blamed);
        // The player stood at its middle.
        assert!(a.av(player, "Health") < 10_000.0);
    }
}

#[test]
fn an_explosions_enchantment_goes_on_who_it_reaches() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    goes_off(&mut a, BOOM_FIRE, Vec3::ZERO, false);
    assert!(a.av(npc, "Health") < 500.0);
}

#[test]
fn an_explosion_that_knocks_down_throws_who_it_reaches() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    goes_off(&mut a, BOOM_DOWN, Vec3::ZERO, false);
    let thrown = a.driver.combat.take_knockdowns();
    assert_eq!(thrown.len(), 1);
    assert_eq!(thrown[0].actor, npc);
    // Away from it, no faster than the port's cap.
    let v = thrown[0].velocity;
    assert!(v.x > 0.0 && v.y == 0.0 && v.z > 0.0 && v.x <= 1000.0, "{v}");
}

#[test]
fn a_load_drops_the_explosion_about_to_go_off() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    a.driver.combat.set_off(id(BOOM), Vec3::ZERO, None);
    a.driver.combat.loaded();
    a.tick();
    close(a.av(npc, "Health"), 500.0);
    assert!(a.driver.combat.take_went_off().is_empty());
}

#[test]
fn hostile_explosions_stay_finite_and_bounded() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    close(goes_off(&mut a, BOOM_NAN, Vec3::ZERO, false), 0.0);
    close(
        goes_off(&mut a, BOOM, Vec3::new(f32::NAN, 0.0, 0.0), false),
        0.0,
    );
    close(goes_off(&mut a, BOOM_HUGE, Vec3::ZERO, false), 1.0);
    for _ in 0..100 {
        a.driver.combat.set_off(id(BOOM_HUGE), Vec3::ZERO, None);
    }
    a.tick();
    // No more than 32 wait at once.
    close(a.av(npc, "Health"), 500.0 - 1.0 - 32.0);
    assert!(a.driver.ai.actor(npc).unwrap().feet().is_finite());
}

/// The innkeeper's race, with `DATA` flags `flags`.
fn of_a_race(flags: u32) -> Arena {
    let mut data = [0u8; 128];
    data[32..36].copy_from_slice(&flags.to_le_bytes());
    let race = 0x0100_0800u32;
    let mut f = tes4(0, 0, &["Doors.esm"], None);
    let body = [sub(b"EDID", &zstr("Beast")), sub(b"DATA", &data)].concat();
    f.extend(group(*b"RACE", 0, &record(b"RACE", 0, race, &body)));
    let body = [
        sub(b"EDID", &zstr("Innkeeper")),
        sub(b"RNAM", &race.to_le_bytes()),
    ]
    .concat();
    let npc = record(b"NPC_", 0, fx::INNKEEPER_BASE, &body);
    f.extend(group(*b"NPC_", 0, &npc));
    arena_with(vec![("Race.esp", f)], bare, Vec3::new(100.0, 0.0, 0.0))
}

const NOT_PUSHABLE: u32 = 0x400;
const NO_KNOCKDOWNS: u32 = 0x40_0000;

#[test]
fn a_race_not_pushed_or_never_knocked_down_stands_through_an_explosion() {
    for (flags, thrown) in [(0, true), (NOT_PUSHABLE, false), (NO_KNOCKDOWNS, false)] {
        let mut a = of_a_race(flags);
        let npc = a.npc;
        a.tick();
        let before = a.driver.ai.actor(npc).expect("actor").feet();
        goes_off(&mut a, BOOM_DOWN, Vec3::ZERO, false);
        let down = a.driver.combat.take_knockdowns();
        assert_eq!(down.len(), usize::from(thrown), "{flags:#x}");
        a.run(0.5, |_, _| false);
        let after = a.driver.ai.actor(npc).expect("actor").feet();
        assert!(after.distance(before) < 1.0, "{flags:#x}: {before} {after}");
    }
}

#[test]
fn a_race_never_knocked_down_is_not_thrown_by_a_push_either() {
    let mut a = of_a_race(NO_KNOCKDOWNS);
    let player = a.rt.player();
    a.tick();
    a.rt.push_actor_away(player, a.npc, 15.0);
    a.run(0.2, |_, _| false);
    assert!(a.driver.combat.take_knockdowns().is_empty());
}

#[test]
fn an_explosion_that_does_not_knock_down_leaves_those_standing_where_they_are() {
    // At the actor's own feet, a step off them, and well beside it.
    for x in [100.0, 101.0, 200.0] {
        let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
        let npc = a.npc;
        a.tick();
        let before = a.driver.ai.actor(npc).expect("actor").feet();
        goes_off(&mut a, BOOM_SHOVE, Vec3::new(x, 0.0, 0.0), false);
        assert!(a.driver.combat.take_player_knock().is_none(), "{x}");
        a.run(1.0, |_, _| false);
        let after = a.driver.ai.actor(npc).expect("actor").feet();
        assert!(after.distance(before) < 1.0, "{x}: {before} {after}");
    }
}

#[test]
fn nobody_is_shoved_from_the_middle_of_an_explosion() {
    let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
    a.tick();
    goes_off(&mut a, BOOM_DOWN, Vec3::new(99.0, 0.0, 0.0), false);
    // The player stands well beside this one.
    assert!(a.driver.combat.take_player_knock().is_some());
    let thrown = a.driver.combat.take_knockdowns();
    assert_eq!(thrown.len(), 1);
    let v = thrown[0].velocity;
    assert!(v.x == 0.0 && v.y == 0.0 && v.z > 0.0, "{v}");
    goes_off(&mut a, BOOM_DOWN, Vec3::ZERO, false);
    assert!(a.driver.combat.take_player_knock().is_none());
}

/// A square mesh of `bhkNiTriStripsShape` through the origin, one side of
/// it wound each way: `across` picks a wall across x, else a ceiling.
pub(crate) fn sheet(across: bool, at: f32, turned: bool) -> CollisionWorld {
    use sky_physics::testutil::{NifWriter, rigid_body};
    // `bhkNiTriStripsShape` geometry is in game units.
    let h = 1000.0;
    let mut corners = [(-h, -h), (h, -h), (-h, h), (h, h)];
    if turned {
        corners.swap(1, 2);
    }
    let verts = corners.map(|(u, v)| if across { [0.0, u, v] } else { [u, v, 0.0] });
    let mut w = NifWriter::new();
    w.node(&[], 1, [0.0; 3], 1.0);
    w.collision_object(0, 2);
    w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
    w.tri_strips_shape(&[4], [1.0; 3]);
    w.tri_strips_data(&verts);
    let bytes = w.bytes();
    let source: sky_physics::ModelSource = Arc::new(move |_: &str| Ok(bytes.clone()));
    let mut world = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    let at = if across { Vec3::X * at } else { Vec3::Z * at };
    world.add_reference(1, "meshes/sheet.nif", glam::Mat4::from_translation(at));
    // Ground to stand on.
    let level = vec![0.0f32; 33 * 33];
    world.add_terrain(2, glam::Vec2::new(-2048.0, -2048.0), level, [false; 4]);
    assert!(world.settle(std::time::Duration::from_secs(10)));
    let (from, dir) = match across {
        true => (Vec3::Z * 90.0, Vec3::X),
        false => (Vec3::X * 7.0, Vec3::Z),
    };
    let hit = world.world_ray(from, dir, 2000.0).expect("the sheet");
    assert!((hit - at.dot(dir)).abs() < 2.0, "{hit}");
    world
}

#[test]
fn a_spell_that_bursts_on_a_wall_reaches_those_beside_it() {
    for turned in [false, true] {
        for y in [60.0, -60.0, 120.0] {
            let mut a = arena(bare, Vec3::new(320.0, y, 0.0));
            a.collision = Some(sheet(true, 400.0, turned));
            let npc = a.npc;
            a.tick();
            a.spell(HAND_RIGHT, BURST);
            a.driver
                .combat
                .player_cast(&a.rt, HAND_RIGHT)
                .expect("casts");
            a.run(0.55, |_, _| false);
            a.release(HAND_RIGHT).expect("cast");
            a.run(1.0, |_, _| false);
            let lost = 500.0 - a.av(npc, "Health");
            assert!((lost - 40.0).abs() < 1.0, "{turned} {y}: {lost}");
        }
    }
}

#[test]
fn a_spell_that_bursts_on_a_ceiling_reaches_those_below() {
    for turned in [false, true] {
        // It goes off 4 and less than 3 units under it.
        for dir in [Vec3::Z, Vec3::new(1.0, 0.0, 1.0)] {
            let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
            a.collision = Some(sheet(false, 160.0, turned));
            let npc = a.npc;
            a.tick();
            a.spell(HAND_RIGHT, BURST);
            a.driver
                .combat
                .player_cast(&a.rt, HAND_RIGHT)
                .expect("casts");
            a.run(0.55, |_, _| false);
            a.release_along(HAND_RIGHT, dir.normalize()).expect("cast");
            a.run(1.0, |_, _| false);
            let lost = 500.0 - a.av(npc, "Health");
            assert!((lost - 40.0).abs() < 1.0, "{turned} {dir}: {lost}");
        }
    }
}

/// A script's explosion is at a thing's own place, and those of the game's
/// data often lie some units under the mesh of the floor they stand on.
#[test]
fn an_explosion_placed_a_little_under_the_floor_reaches_those_on_it() {
    for turned in [false, true] {
        for under in [0.5, 4.0, 10.0, 15.0] {
            let mut a = arena(bare, Vec3::new(100.0, 0.0, 40.0));
            a.collision = Some(sheet(false, 40.0, turned));
            a.tick();
            let lost = goes_off(&mut a, BOOM_WIDE, Vec3::Z * (40.0 - under), false);
            assert!((lost - 40.0).abs() < 1.0, "{turned} {under}: {lost}");
        }
    }
}

/// The caster is another than the player, whose friends take its blows as
/// friendly fire says, area or not.
#[test]
fn an_explosions_enchantment_starts_no_fight_among_friends_and_allies() {
    for (side, fights) in [(Some(FRIENDS), false), (Some(ALLIES), false), (None, true)] {
        let mut a = arena(bare, Vec3::new(100.0, 0.0, 0.0));
        let npc = a.npc;
        let other = a.rt.place_at(fx::gid(fx::INNKEEPER_BASE), npc, 1);
        let other = other.expect("placed");
        // Running, or nobody could fight it.
        let spec = ActorSpec {
            reference: other,
            packages: Vec::new(),
            feet: Vec3::new(0.0, 600.0, 0.0),
            yaw: 0.0,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        };
        a.driver.add_actor(spec, 1.0, None, Gear::default());
        a.rt.set_actor_value(other, "Health", 500.0);
        if let Some(side) = side {
            assert!(a.rt.add_to_faction(other, id(THEIRS)));
            assert!(a.rt.add_to_faction(npc, id(side)));
        }
        a.tick();
        a.driver
            .combat
            .set_off(id(BOOM_FIRE), Vec3::ZERO, Some(other));
        a.tick();
        assert!(a.av(npc, "Health") < 500.0);
        a.run(0.5, |_, _| false);
        let target = a.rt.combat_target(npc);
        assert_eq!(target == Some(other), fights, "{side:?}");
    }
}

/// The book of what an NPC casts holds its style's weight for magic: a
/// package that names a style with none stops it casting while it runs.
#[test]
fn a_package_s_combat_style_weighs_an_npc_s_magic() {
    const NO_MAGIC: u32 = 0x0100_0a11;
    let weights: Vec<u8> = [0.5f32, 0.5, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.2]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut plugin = tes4(0, 0, &["Doors.esm"], None);
    let style = record(b"CSTY", 0, NO_MAGIC, &sub(b"CSGD", &weights));
    plugin.extend(group(*b"CSTY", 0, &style));
    let mut a = arena_with(
        vec![("Style.esp", plugin)],
        bare,
        Vec3::new(1200.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    a.rt.set_actor_value(a.npc, "Magicka", 1000.0);
    a.driver.combat.start(a.npc, player);
    // It casts by its own style first, so its book is made.
    let casts = |a: &Arena, _: &[Blow]| {
        a.driver.combat.fighter(a.npc).expect("fighter").phase == Phase::Casting
    };
    a.run(20.0, casts);
    let styled = sky_ai::Package {
        id: fx::gid(0x999),
        edid: "Wait".to_owned(),
        procedure: sky_ai::ProcedureKind::Other(String::new()),
        schedule: sky_records::package::PackageSchedule {
            month: -1,
            day_of_week: -1,
            date: 0,
            hour: -1,
            minute: -1,
            unused: [0; 3],
            duration: 0,
        },
        conditions: Vec::new(),
        location: None,
        target: None,
        gait: sky_physics::Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: Some(GlobalFormId::new(3, 0x0a11)),
        default_list: false,
        greet: None,
        act: None,
    };
    assert!(a.driver.ai.set_scene_package(a.npc, Some(styled)));
    a.run(5.0, |_, _| false);
    for _ in 0..200 {
        a.tick();
        assert_eq!(a.driver.combat.casting(a.npc), None);
    }
    a.driver.ai.set_scene_package(a.npc, None);
    a.run(20.0, casts);
    assert_eq!(a.driver.combat.casting(a.npc), Some(id(mx::FIREBOLT)));
}

/// An arena whose player and innkeeper are aliases of a quest, with a
/// script that traces each `OnSpellCast` it hears.
fn listening(at: Vec3) -> Arena {
    let text = |s: &str| [&(s.len() as u16).to_le_bytes()[..], s.as_bytes()].concat();
    let object = |alias: i16| {
        let mut d = vec![0u8, 0];
        d.extend(alias.to_le_bytes());
        d.extend(0x0100_0800_u32.to_le_bytes());
        d
    };
    // VMAD 5.2: no scripts, no fragments, a script on each of two aliases.
    let mut vmad = [5i16.to_le_bytes(), 2i16.to_le_bytes(), 0i16.to_le_bytes()].concat();
    vmad.push(2);
    vmad.extend(0u16.to_le_bytes());
    vmad.extend(text("QF"));
    vmad.extend(2u16.to_le_bytes());
    for (alias, script) in [(0, "PlayerCasts"), (1, "ManCasts")] {
        vmad.extend(object(alias));
        for n in [5i16, 2, 1] {
            vmad.extend(n.to_le_bytes());
        }
        vmad.extend(text(script));
        vmad.push(0);
        vmad.extend(0u16.to_le_bytes());
    }
    let alias = |id: u32, to: u32| {
        [
            sub(b"ALST", &id.to_le_bytes()),
            sub(b"ALID", &zstr("A")),
            sub(b"FNAM", &0u32.to_le_bytes()),
            sub(b"ALFR", &to.to_le_bytes()),
            sub(b"ALED", &[]),
        ]
        .concat()
    };
    let mut dnam = vec![0u8; 12];
    dnam[0] = 1; // Start game enabled.
    let quest = [
        sub(b"EDID", &zstr("Listen")),
        sub(b"VMAD", &vmad),
        sub(b"DNAM", &dnam),
        alias(0, 0x14),
        alias(1, fx::INNKEEPER),
    ]
    .concat();
    let mut file = tes4(0, 0, &["Doors.esm"], None);
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, 0x0100_0800, &quest)));

    let mut src = MemorySource::default();
    let debug = Script::new("Debug").func(
        "",
        "Trace",
        Func::new("None")
            .params(&[("s", "String"), ("i", "Int")])
            .native()
            .global(),
    );
    let hears = |name: &str, who: &str| {
        let code = format!(
            "Cast ::s a\nStrCat ::s \"{who} \" ::s\nCallStatic Debug Trace ::NoneVar ::s 0"
        );
        let heard = Func::new("None")
            .params(&[("a", "Form")])
            .locals(&[("::NoneVar", "None"), ("::s", "String")])
            .code(&code);
        Script::new(name)
            .extends("ReferenceAlias")
            .func("", "OnSpellCast", heard)
    };
    for script in [
        Script::new("Form"),
        Script::new("ReferenceAlias"),
        debug,
        hears("PlayerCasts", "player"),
        hears("ManCasts", "man"),
    ] {
        src.insert(script.name(), script.build());
    }
    arena_over(vec![("Listen.esp", file)], src, bare, at)
}

/// Who was heard to cast what (the form's low id) since the last call.
fn casts(a: &mut Arena) -> Vec<(String, u32)> {
    a.rt.run_ops(100_000);
    a.rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => {
                let who = text.split_whitespace().next()?.to_owned();
                let id = text.rsplit_once('(')?.1.split(')').next()?;
                Some((
                    who,
                    (u64::from_str_radix(id, 16).ok()? & 0x00FF_FFFF) as u32,
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn scripts_hear_each_cast_once_as_it_goes() {
    let mut a = listening(Vec3::new(1200.0, 0.0, 0.0));
    a.tick();
    let player = |id| ("player".to_owned(), id);
    // Charged, not yet gone.
    a.spell(HAND_RIGHT, mx::FIREBOLT);
    a.driver
        .combat
        .player_cast(&a.rt, HAND_RIGHT)
        .expect("cast");
    a.run(1.0, |_, _| false);
    assert_eq!(casts(&mut a), []);
    a.release(HAND_RIGHT).expect("goes");
    assert_eq!(casts(&mut a), [player(mx::FIREBOLT)]);
    // A stream: once, however long it is held.
    a.spell(HAND_LEFT, mx::FLAMES);
    a.driver.combat.player_cast(&a.rt, HAND_LEFT).expect("cast");
    a.run(1.0, |_, _| false);
    a.release(HAND_LEFT).expect("ends");
    assert_eq!(casts(&mut a), [player(mx::FLAMES)]);
    // A potion drunk.
    a.rt.add_item(a.rt.player(), id(mx::HEALTH_POTION), 1);
    assert!(a.rt.toggle_favorite(id(mx::HEALTH_POTION)));
    assert!(a.rt.assign_hotkey(id(mx::HEALTH_POTION), 0));
    let witnesses = |_: &Runtime| Vec::new();
    let mut cx = ItemsContext {
        rt: &mut a.rt,
        world: &a.world,
        names: None,
        witnesses: &witnesses,
    };
    ItemsView::default().hotkey(&mut cx, None, 0);
    assert_eq!(casts(&mut a), [player(mx::HEALTH_POTION)]);
    // A greater power: the shout key casts it.
    a.rt.add_spell(a.rt.player(), id(mx::DAILY_POWER));
    assert!(a.rt.equip_voice_power(a.rt.player(), id(mx::DAILY_POWER)));
    a.driver.combat.player_shout(&a.rt).expect("starts");
    a.run(0.5, |_, _| false);
    assert_eq!(casts(&mut a), [player(mx::DAILY_POWER)]);
}

#[test]
fn scripts_hear_an_npcs_casts_and_a_shout() {
    let mut a = listening(Vec3::new(400.0, 0.0, 0.0));
    let target = a.rt.player();
    assert!(a.rt.add_spell(a.npc, id(mx::FIREBOLT)));
    a.rt.set_actor_value(a.npc, "Magicka", 100.0);
    a.rt.set_actor_value(a.npc, "MagickaRate", 0.0);
    let item = a.rt.magic_item(id(mx::FIREBOLT)).expect("firebolt");
    let cost = a.rt.spell_cost(a.npc, &item);
    a.driver.combat.start(a.npc, target);
    a.run(20.0, |_, _| false);
    let man = ("man".to_owned(), mx::FIREBOLT);
    assert_eq!(casts(&mut a), vec![man; (100.0 / cost) as usize]);
    // A shout is told by the spell of the words shouted.
    give_unrelenting_force(&mut a);
    a.driver.combat.player_shout(&a.rt).expect("starts");
    let shouted = shout_release(&mut a).expect("goes").shout;
    assert_eq!(
        casts(&mut a),
        [("player".to_owned(), shouted.spell.local_id())]
    );
}

/// UESP "Skyrim:Crime": a strong enough Calm stops the guards from
/// attacking one who resists arrest.
#[test]
fn a_calmed_guard_leaves_one_who_resists_arrest_alone() {
    let mut a = arena(|_| Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    let faction = GlobalFormId::new(2, px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    assert!(a.rt.add_to_faction(a.npc, GlobalFormId::new(2, px::GUARD_FACTION)));
    assert!(a.rt.mod_crime_gold(faction, 40, true));
    a.rt.resist_arrest(a.npc);
    let target = |a: &Arena| a.driver.combat.fighter(a.npc).and_then(|f| f.target);
    a.run(3.0, |_, _| false);
    assert_eq!(target(&a), Some(player));
    let calm = a.rt.magic_item(id(mx::CALM)).expect("calm");
    a.rt.apply_magic(Cast {
        item: &calm,
        target: a.npc,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    a.run(2.0, |_, _| false);
    assert_eq!(target(&a), None);
}

/// A rune lies on the floor the player looks at, one at a time, and goes
/// off for an enemy that comes near or a spell that flies into it, not for
/// one who means no harm.
#[test]
fn a_rune_waits_for_an_enemy_or_a_shot() {
    let laid = Vec3::new(200.0, 0.0, 0.0);
    let down = laid - Vec3::Z * 90.0;
    for (hostile, shot) in [(false, false), (true, false), (false, true)] {
        let mut a = arena(bare, laid);
        a.collision = Some(flat());
        a.tick();
        let player = a.rt.player();
        a.spell(HAND_RIGHT, RUNE);
        let cast = |a: &mut Arena, dir| {
            let c = &mut a.driver.combat;
            c.player_cast(&a.rt, HAND_RIGHT).expect("cast");
            a.run(1.0, |_, _| false);
            let from = a.player + Vec3::Z * 90.0;
            a.driver.player_cast_release(
                &mut a.rt,
                a.collision.as_ref(),
                a.player,
                from,
                dir,
                HAND_RIGHT,
            )
        };
        // Nothing within the range: nothing cast, nothing paid.
        assert_eq!(cast(&mut a, Vec3::Z), Err(NoCast::NoSurface));
        close(a.av(player, "Magicka"), 200.0);
        if hostile {
            a.rt.set_actor_value(a.npc, "Aggression", 3.0);
        }
        // The one far off is replaced by the one at the NPC's feet.
        cast(&mut a, Vec3::new(-200.0, 0.0, -90.0)).expect("goes");
        cast(&mut a, down).expect("goes");
        if shot {
            let states = a.driver.combat.rune_states();
            assert_eq!(states.len(), 1);
            assert!(Vec3::from(states[0].at).distance(laid) < 1.0);
        }
        a.run(0.5, |_, _| false);
        if shot {
            assert_eq!(a.driver.combat.rune_states().len(), 1);
            a.spell(HAND_RIGHT, mx::FIREBOLT);
            cast(&mut a, down).expect("goes");
            a.run(0.5, |_, _| false);
        }
        let went = hostile || shot;
        assert_eq!(a.driver.combat.rune_states().is_empty(), went, "{hostile}");
        assert_eq!(a.av(a.npc, "Health") < 500.0, went, "{hostile} {shot}");
        assert_eq!(a.av(player, "Health"), 10_000.0);
    }
}

/// An NPC that knows a rune lays it at its foe's feet.
#[test]
fn an_npc_lays_a_rune_at_its_foes_feet() {
    let mut a = arena(bare, Vec3::new(300.0, 0.0, 0.0));
    a.collision = Some(flat());
    a.rt.add_spell(a.npc, id(RUNE));
    a.rt.set_actor_value(a.npc, "Magicka", 100.0);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    let player = a.rt.player();
    a.run(8.0, |a, _| a.av(a.rt.player(), "Health") < 10_000.0);
    assert!(a.av(player, "Health") < 10_000.0);
    assert_eq!(a.av(a.npc, "Health"), 500.0);
}

/// A floor at 0.
fn flat() -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: not found")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    w.add_terrain(
        1,
        glam::Vec2::new(-2048.0, -2048.0),
        vec![0.0; 33 * 33],
        [false; 4],
    );
    assert!(w.settle(std::time::Duration::from_secs(5)));
    w
}
