//! Combat part 2a (#103) over a synthetic world: the player's gear from
//! its inventory, its swings, blocks, bashes and shots, difficulty, its
//! death, and an NPC with a bow. Every number is worked out here from the
//! records and the actor values, not with `sky_game::combat`'s formulas.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::{ActorSpec, AiConfig, Edge, GameTime, NavMeshData, NavTri};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::ai::{AiDriver, AiFrame};
use sky_game::boot::GameLog;
use sky_game::combat::console_strike::StrikeWith;
use sky_game::combat::{Blow, BlowKind, Difficulty, Gear, NoShot, Phase, SWING_MAX, Tactics};
use sky_game::inventory::{EquipError, equip, unequip};
use sky_game::player_graph::PlayerAct;
use sky_game::sight::Eye;
use sky_hkx::behavior::{BehaviorGraph, CharacterData};
use sky_hkx::graph::Project;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::sight::{SightKind, SightRegistration};
use sky_world::World;
use sky_world::actors::{ActorRecords, EquippedAmmo, EquippedWeapon, Form, SHIELD_SLOT, WornArmor};
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const DT: f32 = 1.0 / 60.0;

const SWORD: u32 = 0x800;
const GREATSWORD: u32 = 0x801;
const BOW: u32 = 0x802;
const CROSSBOW: u32 = 0x803;
const SHIELD: u32 = 0x810;
const CUIRASS: u32 = 0x811;
const ARROW: u32 = 0x820;
const BOLT: u32 = 0x821;
const PROJ: u32 = 0x830;
const GOLD: u32 = 0x840;

/// A form of `Gear.esp`, the second plugin.
fn gear_id(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn weap(
    id: u32,
    edid: &str,
    anim: u8,
    damage: u16,
    weight: f32,
    speed: f32,
    skill: u32,
) -> Vec<u8> {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(weight.to_le_bytes());
    data.extend(damage.to_le_bytes());
    let mut dnam = vec![0u8; 100];
    dnam[0] = anim;
    dnam[4..8].copy_from_slice(&speed.to_le_bytes());
    dnam[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    dnam[32..36].copy_from_slice(&2000.0f32.to_le_bytes());
    dnam[76..80].copy_from_slice(&skill.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &data),
        sub(b"DNAM", &dnam),
    ]
    .concat();
    record(b"WEAP", 0, id, &body)
}

fn armo(id: u32, edid: &str, slots: u32, armor_type: u32, rating_x100: i32) -> Vec<u8> {
    let mut bod2 = slots.to_le_bytes().to_vec();
    bod2.extend(armor_type.to_le_bytes());
    let mut data = 10i32.to_le_bytes().to_vec();
    data.extend(4.0f32.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"BOD2", &bod2),
        sub(b"DATA", &data),
        sub(b"DNAM", &rating_x100.to_le_bytes()),
    ]
    .concat();
    record(b"ARMO", 0, id, &body)
}

fn ammo(id: u32, edid: &str, bolt: bool, damage: f32) -> Vec<u8> {
    let mut data = PROJ.to_le_bytes().to_vec();
    data.extend(if bolt { 0u32 } else { 4u32 }.to_le_bytes());
    data.extend(damage.to_le_bytes());
    data.extend(1u32.to_le_bytes());
    record(
        b"AMMO",
        0,
        id,
        &[sub(b"EDID", &zstr(edid)), sub(b"DATA", &data)].concat(),
    )
}

const ARROW_SPEED: f32 = 3600.0;
const BURSTING: u32 = 0x831;
const BANG: u32 = 0x832;
const BURSTING_BOLT: u32 = 0x833;
const WEB: u32 = 0x834;
/// A combat style that only ever fights from the air.
const AIR_STYLE: u32 = 0x0a77;

fn bursting_bolt() -> Vec<u8> {
    let mut data = BURSTING.to_le_bytes().to_vec();
    data.extend(0u32.to_le_bytes());
    data.extend(10.0f32.to_le_bytes());
    data.extend(1u32.to_le_bytes());
    let body = [sub(b"EDID", &zstr("BurstingBolt")), sub(b"DATA", &data)].concat();
    record(b"AMMO", 0, BURSTING_BOLT, &body)
}
const ARROW_GRAVITY: f32 = 0.35;

fn gear_plugin() -> Vec<u8> {
    let mut proj = vec![0u8; 92];
    proj[2..4].copy_from_slice(&0x40u16.to_le_bytes());
    proj[4..8].copy_from_slice(&ARROW_GRAVITY.to_le_bytes());
    proj[8..12].copy_from_slice(&ARROW_SPEED.to_le_bytes());
    proj[12..16].copy_from_slice(&120_000f32.to_le_bytes());
    let proj = record(
        b"PROJ",
        0,
        PROJ,
        &[
            sub(b"EDID", &zstr("ArrowProjectile")),
            sub(b"MODL", &zstr("Weapons\\Iron\\IronArrowFlight.nif")),
            sub(b"DATA", &proj),
        ]
        .concat(),
    );
    let mut f = tes4(0, 0, &[], None);
    f.extend(group(
        *b"WEAP",
        0,
        &[
            weap(SWORD, "IronSword", 1, 7, 9.0, 1.0, 6),
            weap(GREATSWORD, "IronGreatsword", 5, 15, 16.0, 0.75, 7),
            weap(BOW, "LongBow", 7, 6, 5.0, 1.0, 8),
            weap(CROSSBOW, "Crossbow", 9, 19, 14.0, 1.0, 8),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"ARMO",
        0,
        &[
            armo(SHIELD, "IronShield", SHIELD_SLOT, 1, 2000),
            armo(CUIRASS, "IronCuirass", 1 << 2, 1, 2500),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"AMMO",
        0,
        &[
            ammo(ARROW, "IronArrow", false, 8.0),
            ammo(BOLT, "SteelBolt", true, 10.0),
            bursting_bolt(),
        ]
        .concat(),
    ));
    // The same flying, bursting into 40 damage within 200 units.
    let mut bursting = vec![0u8; 92];
    bursting[0..2].copy_from_slice(&2u16.to_le_bytes());
    bursting[2..4].copy_from_slice(&0x40u16.to_le_bytes());
    bursting[8..12].copy_from_slice(&ARROW_SPEED.to_le_bytes());
    bursting[12..16].copy_from_slice(&120_000f32.to_le_bytes());
    bursting[36..40].copy_from_slice(&BANG.to_le_bytes());
    let bursting = record(b"PROJ", 0, BURSTING, &sub(b"DATA", &bursting));
    f.extend(group(*b"PROJ", 0, &[proj, bursting].concat()));
    let mut bang = vec![0u8; 52];
    bang[28..32].copy_from_slice(&40.0f32.to_le_bytes());
    bang[32..36].copy_from_slice(&200.0f32.to_le_bytes());
    f.extend(group(
        *b"EXPL",
        0,
        &record(b"EXPL", 0, BANG, &sub(b"DATA", &bang)),
    ));
    f.extend(group(
        *b"MISC",
        0,
        &record(b"MISC", 0, GOLD, &sub(b"EDID", &zstr("Gold001"))),
    ));
    // Of 10 health. It has no object bounds, as many ore veins.
    let mut web = sub(b"DEST", &[10, 0, 0, 0, 1, 0, 0, 0]);
    web.extend(sub(b"DSTD", &[&[0, 0, 1, 0][..], &[0; 16]].concat()));
    f.extend(group(*b"ACTI", 0, &record(b"ACTI", 0, WEB, &web)));
    let flight: Vec<u8> = [1.0f32, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let style = record(b"CSTY", 0, AIR_STYLE, &sub(b"CSFL", &flight));
    f.extend(group(*b"CSTY", 0, &style));
    f
}

struct Arena {
    world: Arc<World<'static>>,
    rt: Runtime,
    driver: AiDriver,
    /// The player's feet.
    player: Vec3,
    npc: GlobalFormId,
    hour: f64,
    collision: Option<CollisionWorld>,
}

/// The innkeeper with `gear` at `at`, the player at the origin facing +x.
fn arena(gear: Gear, at: Vec3) -> Arena {
    arena_running(gear, at, Vec::new())
}

/// [`arena`] with the other running `packages`.
fn arena_running(gear: Gear, at: Vec3, packages: Vec<sky_ai::Package>) -> Arena {
    arena_of(gear, at, packages, PlayerConfig::default())
}

/// [`arena_running`] with the other's body moving as `capsule` says.
fn arena_of(gear: Gear, at: Vec3, packages: Vec<sky_ai::Package>, capsule: PlayerConfig) -> Arena {
    let world = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Gear.esp", gear_plugin()),
    ])
    .expect("world");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let npc = fx::gid(fx::INNKEEPER);
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_actor(
        ActorSpec {
            reference: npc,
            packages,
            feet: at,
            // Facing the player.
            yaw: std::f32::consts::PI,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule,
            modes: Default::default(),
        },
        1.0,
        None,
        gear,
    );
    for (name, v) in [
        ("Health", 500.0),
        ("Stamina", 100.0),
        ("OneHanded", 30.0),
        ("Marksman", 40.0),
        ("Block", 25.0),
        ("HeavyArmor", 20.0),
        ("Confidence", 4.0),
    ] {
        rt.set_actor_value(npc, name, v);
    }
    let player = rt.player();
    for (name, v) in [
        ("OneHanded", 20.0),
        ("TwoHanded", 15.0),
        ("Marksman", 50.0),
        ("Block", 40.0),
        ("HeavyArmor", 35.0),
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

    /// Ticks until `done` or `seconds` pass; returns the blows landed.
    fn run(&mut self, seconds: f32, mut done: impl FnMut(&Arena, &[Blow]) -> bool) -> Vec<Blow> {
        let mut blows = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            self.tick();
            blows.extend(self.driver.combat.take_blows());
            if done(self, &blows) {
                break;
            }
        }
        blows
    }

    fn give(&mut self, item: u32, count: u32) {
        let p = self.rt.player();
        assert_eq!(self.rt.add_item(p, gear_id(item), count), count);
    }

    fn equip(&mut self, item: u32) -> Result<Vec<GlobalFormId>, EquipError> {
        let p = self.rt.player();
        let r = equip(&*self.world, &mut self.rt, p, gear_id(item));
        // The gear follows at the next tick.
        self.tick();
        r
    }

    fn av(&self, who: GlobalFormId, name: &str) -> f32 {
        self.rt.actor_value(who, name).expect(name)
    }

    fn swing(&mut self, power: bool) -> Option<Blow> {
        let b = self
            .driver
            .player_attack(&mut self.rt, self.player, 0.0, power);
        self.driver.combat.take_blows();
        b
    }
}

fn weapon(world: &World<'_>, item: u32) -> EquippedWeapon {
    match world.form(gear_id(item)) {
        Some(Form::Weapon(info)) => EquippedWeapon {
            form: gear_id(item),
            info,
        },
        other => panic!("{item:x}: {other:?}"),
    }
}

fn arrows(world: &World<'_>, item: u32) -> EquippedAmmo {
    match world.form(gear_id(item)) {
        Some(Form::Ammo(info)) => {
            let projectile = match info.projectile.and_then(|p| world.form(p)) {
                Some(Form::Projectile(p)) => Some(p),
                _ => None,
            };
            EquippedAmmo {
                form: gear_id(item),
                info,
                projectile,
            }
        }
        other => panic!("{item:x}: {other:?}"),
    }
}

fn world() -> Arc<World<'static>> {
    world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Gear.esp", gear_plugin()),
    ])
    .expect("world")
}

/// What the other wears, and its `SpeedMult`, slow its run at its foe.
#[test]
fn worn_weight_and_speed_mult_slow_the_chase() {
    let run = |weight: f32, speed_mult: f32| {
        let gear = Gear {
            armor: vec![WornArmor {
                weight,
                ..CUIRASS_WORN
            }],
            ..Gear::default()
        };
        let mut a = arena(gear, Vec3::new(1500.0, 0.0, 0.0));
        a.driver.nav.add(Arc::new(walled_floor()));
        // It runs all the way.
        a.driver.combat.config.slowdown = 0.0;
        let npc = a.npc;
        a.rt.set_actor_value(npc, "SpeedMult", speed_mult);
        let player = a.rt.player();
        a.driver.combat.start(npc, player);
        // Past the draw and up to speed.
        a.run(3.5, |_, _| false);
        a.driver.ai.actor(npc).expect("npc").drive_speed()
    };
    let free = run(0.0, 100.0);
    assert!((free - 370.0).abs() < 10.0, "{free}");
    let daedric = run(81.0, 100.0);
    let share = 1.0 - 81.0 * 3.0 / 2300.0;
    assert!((daedric / free - share).abs() < 0.02, "{daedric} {free}");
    let half = run(0.0, 50.0);
    assert!((half / free - 0.5).abs() < 0.02, "{half} {free}");
}

/// Slowed to a stand (two frost spells do) for longer than a walk takes to
/// give up, it goes on at its foe afterwards.
#[test]
fn one_slowed_to_a_stand_goes_on_when_it_ends() {
    let mut a = arena(Gear::default(), Vec3::new(1500.0, 0.0, 0.0));
    a.driver.nav.add(Arc::new(walled_floor()));
    a.driver.combat.config.slowdown = 0.0;
    let (npc, player) = (a.npc, a.rt.player());
    a.driver.combat.start(npc, player);
    a.run(3.0, |_, _| false);
    a.rt.set_actor_value(npc, "SpeedMult", 0.0);
    a.run(0.5, |_, _| false);
    let feet = |a: &Arena| a.driver.ai.actor(npc).expect("npc").feet();
    let stood = feet(&a);
    a.run(20.0, |_, _| false);
    assert!(feet(&a).distance(stood) < 1.0, "{} {stood}", feet(&a));
    a.rt.set_actor_value(npc, "SpeedMult", 100.0);
    a.run(15.0, |_, _| false);
    assert!(feet(&a).distance(a.player) < 200.0, "{}", feet(&a));
}

/// A power attack staggers the player, a normal one does not.
#[test]
fn a_power_attack_staggers_the_player() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut a = arena(gear, Vec3::new(80.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 100_000.0);
    a.driver.combat.start(a.npc, player);
    let (mut power, mut normal) = (false, false);
    for _ in 0..40 {
        let blows = a.run(30.0, |_, blows| !blows.is_empty());
        let hit = blows.first().expect("a blow");
        assert_eq!(a.driver.combat.player_staggered(), hit.power, "{hit:?}");
        power |= hit.power;
        normal |= !hit.power;
        if power && normal {
            break;
        }
        // A load ends it; the fight starts over.
        a.driver.combat.loaded();
        assert!(!a.driver.combat.player_staggered());
        a.driver.combat.start(a.npc, player);
    }
    assert!(power && normal, "{power} {normal}");
}

const CUIRASS_WORN: WornArmor = WornArmor {
    rating: 2500,
    armor_type: 1,
    slots: 1 << 2,
    weight: 0.0,
    form: None,
};
const SHIELD_WORN: WornArmor = WornArmor {
    rating: 2000,
    armor_type: 1,
    slots: SHIELD_SLOT,
    weight: 0.0,
    form: None,
};

/// UESP armor: `ceil(base × (1 + k × skill / 100))` a piece (k 1.5 for an
/// NPC, 0.4 for the player), 0.12% a point plus 3% a piece, at most 80%.
fn armor_share(pieces: &[WornArmor], skill: f32, player: bool) -> f32 {
    let k = if player { 0.4 } else { 1.5 };
    let rating: f32 = pieces
        .iter()
        .map(|a| (a.rating as f32 / 100.0 * (1.0 + k * skill / 100.0)).ceil())
        .sum();
    ((rating * 0.12 + 3.0 * pieces.len() as f32) / 100.0).min(0.8)
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} != {b}");
}

#[test]
fn the_player_fights_with_what_it_equips() {
    let mut a = arena(
        Gear {
            armor: vec![CUIRASS_WORN],
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.tick();
    // Bare fists: the unarmed damage (the race's; none in this world).
    let fist = a.swing(false).expect("in reach");
    close(fist.raw, a.av(player, "UnarmedDamage"));
    // Nothing to equip that it does not carry, and gold is not worn.
    assert_eq!(a.equip(SWORD), Err(EquipError::NotCarried));
    a.give(GOLD, 5);
    assert_eq!(a.equip(GOLD), Err(EquipError::NotEquippable));
    a.give(SWORD, 1);
    a.give(GREATSWORD, 1);
    a.give(SHIELD, 1);
    assert_eq!(a.equip(SWORD), Ok(vec![]));
    assert_eq!(a.equip(SHIELD), Ok(vec![]));
    let gear = a.driver.combat.gear(player).expect("gear").clone();
    assert_eq!(gear.weapon.as_ref().map(|w| w.form), Some(gear_id(SWORD)));
    assert!(gear.shield().is_some());
    // Iron sword 7 at One-handed 20: 7 × 1.1, less the cuirass.
    let armor = armor_share(&[CUIRASS_WORN], a.av(a.npc, "HeavyArmor"), false);
    let b = a.swing(false).expect("in reach");
    close(b.raw, 7.0 * 1.1);
    close(b.damage, 7.0 * 1.1 * (1.0 - armor));
    assert_eq!(
        (b.kind, b.blocked, b.power),
        (BlowKind::Melee, false, false)
    );
    // A power attack doubles it and costs 40 + 2 × 9 stamina.
    let stamina = a.av(player, "Stamina");
    let b = a.swing(true).expect("in reach");
    close(b.raw, 2.0 * 7.0 * 1.1);
    close(a.av(player, "Stamina"), stamina - 58.0);
    // Without stamina it is a normal attack.
    a.rt.damage_actor_value(player, "Stamina", 1000.0);
    let b = a.swing(true).expect("in reach");
    assert!(!b.power);
    close(b.raw, 7.0 * 1.1);
    // The greatsword takes both hands: the sword and the shield come off.
    let mut off = a.equip(GREATSWORD).expect("carried");
    off.sort_unstable();
    assert_eq!(off, vec![gear_id(SWORD), gear_id(SHIELD)]);
    let b = a.swing(false).expect("in reach");
    close(b.raw, 15.0 * (1.0 + 15.0 / 200.0));
    // Unequipped: fists again.
    assert!(unequip(&mut a.rt, player, gear_id(GREATSWORD)));
    assert!(!unequip(&mut a.rt, player, gear_id(GREATSWORD)));
    a.tick();
    assert!(a.driver.combat.gear(player).expect("gear").weapon.is_none());
    // The hit target fights back.
    assert_eq!(a.rt.combat_target(a.npc), Some(player));
}

/// CK wiki "Package (Form)", "Combat Style": the style the actor uses while
/// the package is active.
#[test]
fn a_package_that_names_a_combat_style_is_fought_by_it_while_it_runs() {
    let styled = sky_ai::Package {
        combat_style: Some(gear_id(AIR_STYLE)),
        ..waiting(false)
    };
    let mut a = arena_running(Gear::default(), Vec3::new(100.0, 0.0, 0.0), vec![styled]);
    let (npc, player) = (a.npc, a.rt.player());
    a.tick();
    a.driver.combat.start(npc, player);
    a.tick();
    a.tick();
    assert_eq!(a.driver.combat.flight_style(npc).hover_chance, 1.0);
    assert_eq!(a.driver.combat.flight_style(npc).hover_time, 0.25);
    // Another package: its own style again.
    a.driver.ai.set_scene_package(npc, Some(waiting(true)));
    a.tick();
    a.tick();
    assert_eq!(a.driver.combat.flight_style(npc).hover_chance, 0.5);
    // One naming what is no combat style: its own too.
    let odd = sky_ai::Package {
        combat_style: Some(gear_id(SWORD)),
        ..waiting(false)
    };
    a.driver.ai.set_scene_package(npc, Some(odd));
    a.tick();
    a.tick();
    assert_eq!(a.driver.combat.flight_style(npc).hover_chance, 0.5);
}

/// A package that stands, ignoring combat or not.
fn waiting(ignore_combat: bool) -> sky_ai::Package {
    sky_ai::Package {
        id: fx::gid(if ignore_combat { 0x998 } else { 0x999 }),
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
        ignore_combat,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }
}

/// CK wiki "Package Flags", "Ignore Combat": no fighting, though the
/// actor is still in combat.
#[test]
fn a_package_that_ignores_combat_keeps_the_foe_and_does_not_fight_it() {
    for ignore_combat in [true, false] {
        let wait = waiting(ignore_combat);
        let sword = weapon(&world(), SWORD);
        let gear = Gear {
            weapon: Some(sword),
            ..Gear::default()
        };
        let mut a = arena_running(gear, Vec3::new(100.0, 0.0, 0.0), vec![wait]);
        let player = a.rt.player();
        a.tick();
        a.driver.combat.start(a.npc, player);
        let blows = a.run(30.0, |_, b| !b.is_empty());
        assert_eq!(blows.is_empty(), ignore_combat);
        assert_eq!(a.rt.combat_target(a.npc), Some(player));
    }
}

/// CK wiki "SetRestrained - Actor" and "KnockAreaEffect - ObjectReference":
/// a restrained fighter does not fight; a knock staggers those within its
/// radius.
#[test]
fn a_restrained_fighter_holds_its_blows_and_a_knock_staggers_the_near() {
    let gear = Gear {
        weapon: Some(weapon(&world(), SWORD)),
        ..Gear::default()
    };
    let mut a = arena(gear, Vec3::new(100.0, 0.0, 0.0));
    let (player, npc) = (a.rt.player(), a.npc);
    a.tick();
    a.driver.combat.start(npc, player);
    a.rt.edit_controls(|c| {
        c.restrained.insert(npc);
    });
    assert!(a.run(20.0, |_, b| !b.is_empty()).is_empty(), "restrained");
    assert_eq!(a.rt.combat_target(npc), Some(player), "still knows its foe");
    a.rt.edit_controls(|c| c.restrained.clear());
    assert!(!a.run(30.0, |_, b| !b.is_empty()).is_empty(), "let go");

    let staggered = |a: &Arena| {
        let f = a.driver.combat.fighter(npc).expect("a fighter");
        f.phase == sky_game::combat::Phase::Staggered
    };
    a.run(10.0, |a, _| !staggered(a));
    for (radius, near) in [(50.0, false), (500.0, true)] {
        a.rt.knock_area(player, 0.5, radius);
        a.tick();
        assert_eq!(staggered(&a), near, "radius {radius}");
    }
}

#[test]
fn the_players_armor_counts_its_skill_for_less() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.give(CUIRASS, 1);
    a.give(SHIELD, 1);
    a.equip(CUIRASS).expect("carried");
    a.equip(SHIELD).expect("carried");
    a.driver.combat.start(a.npc, player);
    let blows = a.run(30.0, |_, b| !b.is_empty());
    let b = blows.first().expect("the innkeeper hit");
    // Iron sword 7 at the innkeeper's One-handed 30.
    let raw = 7.0 * (1.0 + 30.0 / 50.0) * if b.power { 2.0 } else { 1.0 };
    close(b.raw, raw);
    let armor = armor_share(&[CUIRASS_WORN, SHIELD_WORN], 35.0, true);
    // ceil(25 × 1.14) + ceil(20 × 1.14) = 29 + 23 points and two pieces.
    close(armor, (52.0 * 0.12 + 6.0) / 100.0);
    close(b.damage, raw * (1.0 - armor));
    close(a.av(player, "Health"), 100.0 - b.damage);
}

#[test]
fn difficulty_scales_what_the_player_deals_and_takes_and_nothing_else() {
    use sky_game::combat::DifficultySettings;
    // The vanilla table (UESP Skyrim:Difficulty).
    let table = [
        (Difficulty::Novice, 2.0, 0.5),
        (Difficulty::Apprentice, 1.5, 0.75),
        (Difficulty::Adept, 1.0, 1.0),
        (Difficulty::Expert, 0.75, 1.5),
        (Difficulty::Master, 0.5, 2.0),
        (Difficulty::Legendary, 0.25, 3.0),
    ];
    let d = DifficultySettings::default();
    for (level, by, to) in table {
        assert_eq!(
            (d.by_player[level.index()], d.to_player[level.index()]),
            (by, to)
        );
        // A fall costs the player less below Adept, not more above it.
        assert_eq!(d.on_player_fall(level), to.min(1.0));
        assert_eq!(Difficulty::parse(level.name()), Some(level));
    }
    assert_eq!(Difficulty::default(), Difficulty::Adept);
    assert_eq!(Difficulty::parse("LEGENDARY"), Some(Difficulty::Legendary));
    assert_eq!(Difficulty::parse("3"), Some(Difficulty::Expert));
    assert_eq!(Difficulty::parse("godlike"), None);
    assert!("hard".parse::<Difficulty>().is_err());

    for (level, by, to) in table {
        let sword = weapon(&world(), SWORD);
        let mut a = arena(
            Gear {
                weapon: Some(sword),
                ..Gear::default()
            },
            Vec3::new(100.0, 0.0, 0.0),
        );
        a.driver.combat.config.difficulty = level;
        let player = a.rt.player();
        a.rt.set_actor_value(player, "Health", 10_000.0);
        a.give(SWORD, 1);
        a.equip(SWORD).expect("carried");
        let dealt = a.swing(false).expect("in reach");
        close(dealt.raw, 7.0 * 1.1);
        close(dealt.damage, 7.0 * 1.1 * by);
        close(a.av(a.npc, "Health"), 500.0 - 7.7 * by);
        let blows = a.run(30.0, |_, b| !b.is_empty());
        let taken = blows.first().expect("the innkeeper hit back");
        let raw = 7.0 * 1.6 * if taken.power { 2.0 } else { 1.0 };
        close(taken.raw, raw);
        close(taken.damage, raw * to);
    }
}

#[test]
fn a_raised_shield_takes_its_share_from_the_front_only() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    // Fists do not block.
    a.tick();
    assert!(!a.driver.combat.player_block(&a.rt, true));
    a.give(SWORD, 1);
    a.give(SHIELD, 1);
    a.equip(SHIELD).expect("carried");
    assert!(a.driver.combat.player_block(&a.rt, true));
    a.driver.combat.start(a.npc, player);
    // Shield 20 at Block 40: 45% + 0.2% × 20 × (1 + 40 × 2 / 100) = 52.2%;
    // against a power attack × 0.66.
    let armor = armor_share(&[SHIELD_WORN], 35.0, true);
    let blows = a.run(40.0, |_, b| b.len() >= 3);
    assert!(blows.len() >= 3);
    for b in &blows {
        assert!(b.blocked, "{b:?}");
        let raw = 7.0 * 1.6 * if b.power { 2.0 } else { 1.0 };
        let share = 0.522 * if b.power { 0.66 } else { 1.0 };
        close(b.raw, raw);
        close(b.damage, raw * (1.0 - armor) * (1.0 - share));
    }
    // With the sword alone: 30% + 0.2% × 7 × 1.8 = 32.52%.
    assert!(unequip(&mut a.rt, player, gear_id(SHIELD)));
    a.equip(SWORD).expect("carried");
    assert!(a.driver.combat.player.blocking, "still held");
    let blows = a.run(40.0, |_, b| !b.is_empty());
    let b = blows.first().expect("a hit");
    let raw = 7.0 * 1.6 * if b.power { 2.0 } else { 1.0 };
    let share = 0.3252 * if b.power { 0.66 } else { 1.0 };
    assert!(b.blocked);
    close(b.damage, raw * (1.0 - share));
    // The greatsword blocks the same share: the number that counts is the
    // damage of the weapon that strikes (the attacker's sword, 7).
    a.give(GREATSWORD, 1);
    a.equip(GREATSWORD).expect("carried");
    let blows = a.run(40.0, |_, b| !b.is_empty());
    let b = blows.first().expect("a hit");
    let share = 0.3252 * if b.power { 0.66 } else { 1.0 };
    assert!(b.blocked);
    close(b.damage, b.raw * (1.0 - share));
    // Facing away, the block is no use.
    a.driver.combat.player.yaw = std::f32::consts::PI;
    let blows = a.run(40.0, |_, b| !b.is_empty());
    let b = blows.first().expect("a hit");
    assert!(!b.blocked);
    close(b.damage, b.raw);
    // Lowered.
    assert!(!a.driver.combat.player_block(&a.rt, false));
}

#[test]
fn a_weapon_blocks_fists_by_its_base_share_alone() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.rt.set_actor_value(a.npc, "UnarmedDamage", 50.0);
    a.give(GREATSWORD, 1);
    a.equip(GREATSWORD).expect("carried");
    assert!(a.driver.combat.player_block(&a.rt, true));
    a.driver.combat.start(a.npc, player);
    a.rt.set_actor_value(player, "StaminaRate", 0.0);
    let blows = a.run(40.0, |_, b| !b.is_empty());
    let b = blows.first().expect("a hit");
    assert!(b.blocked && b.source.is_none(), "{b:?}");
    // The block cost a quarter of what came in (`fStaminaBlockDmgMult`).
    close(a.av(player, "Stamina"), 100.0 - 0.25 * b.raw);
    // 30%: neither the greatsword nor the fists' damage adds to it.
    let share = 0.3 * if b.power { 0.66 } else { 1.0 };
    close(b.damage, b.raw * (1.0 - share));
}

#[test]
fn a_bash_costs_stamina_staggers_and_hurts_a_little() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(SHIELD, 1);
    a.equip(SWORD).expect("carried");
    a.equip(SHIELD).expect("carried");
    a.driver.combat.start(a.npc, player);
    a.run(3.0, |a, _| {
        a.driver
            .combat
            .fighter(a.npc)
            .is_some_and(|f| f.phase == Phase::Ready)
    });
    // Attacking while blocking is a bash.
    assert!(a.driver.combat.player_block(&a.rt, true));
    let b = a.swing(false).expect("in bash reach");
    assert_eq!(b.kind, BlowKind::Bash);
    // The player's shield bash: half the shield's 20 rating ×
    // (0.1 + Block 40 / 100 × (0.25 − 0.1)) = 10 × 0.16.
    close(b.raw, 1.6);
    close(b.damage, 1.6);
    close(a.av(player, "Stamina"), 100.0 - 35.0);
    let f = a.driver.combat.fighter(a.npc).expect("fighter");
    assert_eq!(f.phase, Phase::Staggered);
    // A weapon bash (no shield): 7 × 0.16.
    assert!(unequip(&mut a.rt, player, gear_id(SHIELD)));
    a.tick();
    let b = a.swing(false).expect("in bash reach");
    close(b.raw, 7.0 * 0.16);
    // Short of its cost it still bashes, with what there is (UESP
    // "Skyrim:Stamina": a point is enough); 65 − 35 = 30 was left.
    close(a.av(player, "Stamina"), 30.0);
    assert!(a.swing(false).is_some());
    close(a.av(player, "Stamina"), 0.0);
    // With none, nothing happens.
    assert!(a.swing(false).is_none());
    // In god mode it needs none, and takes none.
    a.rt.set_god(true);
    assert!(a.swing(false).is_some());
    close(a.av(player, "Stamina"), 0.0);
    a.rt.set_god(false);
    // Out of reach it still costs.
    a.rt.restore_actor_value(player, "Stamina", 1000.0);
    a.player = Vec3::new(-400.0, 0.0, 0.0);
    assert!(a.swing(false).is_none());
    assert!(a.av(player, "Stamina") < 100.0 - 34.0);
}

#[test]
fn the_player_draws_looses_and_runs_out_of_arrows() {
    let at = Vec3::new(1200.0, 0.0, 0.0);
    let mut a = arena(
        Gear {
            armor: vec![CUIRASS_WORN],
            ..Gear::default()
        },
        at,
    );
    a.driver.combat.config.arrow_recovery = 1.0;
    let player = a.rt.player();
    a.tick();
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::NoBow));
    a.give(BOW, 1);
    a.give(BOLT, 3);
    a.give(ARROW, 2);
    a.equip(BOW).expect("carried");
    assert!(
        a.rt.inventory(player).equipped.contains(&gear_id(ARROW)),
        "the bow takes its arrows"
    );
    assert!(unequip(&mut a.rt, player, gear_id(ARROW)));
    a.tick();
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::NoAmmo));
    a.equip(BOLT).expect("carried");
    assert_eq!(
        a.driver.combat.player_draw(&a.rt),
        Err(NoShot::NoAmmo),
        "bolts do not fit a bow"
    );
    a.equip(ARROW).expect("carried");
    // A bow in hand neither swings nor blocks.
    assert!(a.swing(false).is_none());
    assert!(!a.driver.combat.player_block(&a.rt, true));
    let eye = Vec3::Z * 96.0;
    let aim = (at + Vec3::Z * 96.0 - eye).normalize();
    assert_eq!(
        a.driver.combat.player_loose(&mut a.rt, eye, aim),
        Err(NoShot::NotDrawn)
    );
    // Drawn, then let go of by sitting down: the graph is told, and the
    // key released on the seat shoots nothing.
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    assert_eq!(a.driver.combat.release_player(), [PlayerAct::BowRelease]);
    assert_eq!(a.driver.combat.release_player(), []);
    assert_eq!(
        a.driver.combat.player_loose(&mut a.rt, eye, aim),
        Err(NoShot::NotDrawn)
    );
    assert_eq!(a.rt.item_count(player, gear_id(ARROW)), 2);
    // Loosed before the arrow is nocked (0.4 s): no shot, no arrow lost.
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(0.2, |_, _| false);
    assert_eq!(
        a.driver.combat.player_loose(&mut a.rt, eye, aim),
        Err(NoShot::TooSoon)
    );
    assert_eq!(a.rt.item_count(player, gear_id(ARROW)), 2);
    // A full draw (0.4 + 1.66 / 1.0 s) and then some.
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    let shot = a
        .driver
        .combat
        .player_loose(&mut a.rt, eye, aim)
        .expect("a shot");
    // Long bow 6 + iron arrow 8 at Archery 50: 14 × 1.25.
    assert_eq!(shot.power, 1.0);
    close(shot.raw, 14.0 * 1.25);
    close(shot.speed, ARROW_SPEED);
    assert_eq!(shot.left, 1);
    assert_eq!(a.rt.item_count(player, gear_id(ARROW)), 1);
    assert_eq!(a.driver.combat.arrows().len(), 1);
    // It flies as its PROJ says: 1200 units at 3600 a second is a third
    // of a second, less the innkeeper's radius.
    let mut frames = 0;
    let blows = a.run(2.0, |_, b| {
        frames += 1;
        !b.is_empty()
    });
    let b = blows.first().expect("the arrow hit");
    assert_eq!(
        (b.kind, b.attacker, b.target),
        (BlowKind::Shot, player, a.npc)
    );
    let flight = frames as f32 * DT;
    assert!(
        (flight - 1178.0 / ARROW_SPEED).abs() <= DT + 1e-4,
        "{flight}"
    );
    // Where it met the target is kept, for the corpse's push.
    let at = b.at.expect("a place");
    let to = a.driver.ai.actor(a.npc).unwrap().feet();
    assert!(at.distance(to) < 200.0, "{at} {to}");
    let armor = armor_share(&[CUIRASS_WORN], 20.0, false);
    close(b.damage, 17.5 * (1.0 - armor));
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(a.driver.combat.take_arrows_gone().len(), 1);
    // The arrow can be taken back from the one it hit.
    assert_eq!(a.rt.item_count(a.npc, gear_id(ARROW)), 1);
    // Half a pull: 0.35 + 0.65 / 2 of the damage and of the speed.
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(0.4 + 0.83, |_, _| false);
    let shot = a
        .driver
        .combat
        .player_loose(&mut a.rt, eye, aim)
        .expect("a shot");
    assert!((shot.power - 0.675).abs() < 0.02, "{}", shot.power);
    close(shot.raw, 17.5 * shot.power);
    close(shot.speed, ARROW_SPEED * shot.power);
    // The last arrow gone: nothing to draw, and none equipped.
    assert_eq!(shot.left, 0);
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::NoAmmo));
    assert!(!a.rt.inventory(player).equipped.contains(&gear_id(ARROW)));
    a.tick();
    assert!(a.driver.combat.gear(player).expect("gear").ammo.is_none());
}

#[test]
fn a_crossbow_shoots_bolts_at_full_power_once_loaded() {
    let at = Vec3::new(600.0, 0.0, 0.0);
    let mut a = arena(Gear::default(), at);
    a.driver.combat.config.arrow_recovery = 0.0;
    a.give(CROSSBOW, 1);
    a.give(BOLT, 2);
    a.give(ARROW, 2);
    a.equip(CROSSBOW).expect("carried");
    a.equip(ARROW).expect("carried");
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::NoAmmo));
    a.equip(BOLT).expect("carried");
    let eye = Vec3::Z * 96.0;
    let aim = Vec3::X;
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(1.0, |_, _| false);
    assert_eq!(
        a.driver.combat.player_loose(&mut a.rt, eye, aim),
        Err(NoShot::TooSoon)
    );
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.1, |_, _| false);
    let shot = a
        .driver
        .combat
        .player_loose(&mut a.rt, eye, aim)
        .expect("a shot");
    // Crossbow 19 + bolt 10 at Archery 50.
    assert_eq!(shot.power, 1.0);
    close(shot.raw, 29.0 * 1.25);
    let blows = a.run(2.0, |_, b| !b.is_empty());
    assert_eq!(blows.first().map(|b| b.kind), Some(BlowKind::Shot));
    // Recovery off: the bolt is lost.
    assert_eq!(a.rt.item_count(a.npc, gear_id(BOLT)), 0);
}

#[test]
fn an_arrow_that_misses_flies_on_and_falls() {
    let mut a = arena(Gear::default(), Vec3::new(0.0, 3000.0, 0.0));
    a.give(BOW, 1);
    a.give(ARROW, 1);
    a.equip(BOW).expect("carried");
    a.equip(ARROW).expect("carried");
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    let eye = Vec3::Z * 96.0;
    a.driver
        .combat
        .player_loose(&mut a.rt, eye, Vec3::X)
        .expect("a shot");
    let id = a.driver.combat.arrows()[0].id;
    a.run(1.0, |_, _| false);
    // A second on: 3600 units out, and 0.35 × 9.8 m/s² × 69.99125 units/m
    // ÷ 2 down.
    let arrow = &a.driver.combat.arrows()[0];
    let seconds = (1.0f32 / DT).floor() * DT;
    assert!((arrow.position.x - ARROW_SPEED * seconds).abs() < 1.0);
    let drop = 0.5 * ARROW_GRAVITY * 9.8 * 69.99125 * seconds * seconds;
    assert!(
        (96.0 - arrow.position.z - drop).abs() < 1.0,
        "{}",
        arrow.position.z
    );
    assert!(arrow.direction().z < 0.0, "it points where it flies");
    // It does not fly forever.
    let blows = a.run(12.0, |a, _| a.driver.combat.arrows().is_empty());
    assert!(blows.is_empty());
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(a.driver.combat.take_arrows_gone(), vec![id]);
}

#[test]
fn an_npc_shoots_from_afar_and_takes_its_sword_up_close() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ranged: Some(weapon(&w, BOW)),
        ammo: Some(arrows(&w, ARROW)),
        armor: Vec::new(),
        left: None,
    };
    assert!(gear.can_shoot());
    let mut a = arena(gear, Vec3::new(1500.0, 0.0, 0.0));
    a.driver.combat.config.npc_spread = 0.0;
    a.driver.combat.config.arrow_recovery = 1.0;
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    let mut hands = Vec::new();
    let mut aimed = 0usize;
    let blows = a.run(20.0, |a, b| {
        let f = a.driver.combat.fighter(a.npc).expect("fighter");
        aimed += usize::from(f.phase == Phase::Aiming);
        !b.is_empty()
    });
    hands.extend(a.driver.combat.take_weapon_changes());
    assert_eq!(hands, [(a.npc, Some(1))], "the bow in hand");
    let b = blows.first().expect("its arrow hit");
    assert_eq!(
        (b.kind, b.attacker, b.target),
        (BlowKind::Shot, a.npc, player)
    );
    // Long bow 6 + iron arrow 8 at its Archery 40, at full draw.
    close(b.raw, 14.0 * 1.8);
    close(b.damage, 14.0 * 1.8);
    // It drew for the bow's full draw time (2.06 s) at least.
    assert!(aimed as f32 * DT >= 2.06 - 2.0 * DT, "{aimed} frames");
    // The arrow that hit the player is in its inventory.
    assert_eq!(a.rt.item_count(player, gear_id(ARROW)), 1);
    // It never left the spot: it shoots from where it stands.
    let at = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(at.distance(Vec3::new(1500.0, 0.0, 0.0)) < 1.0);

    // The player comes close: the bow goes away, the sword comes out.
    a.player = Vec3::new(1400.0, 0.0, 0.0);
    let blows = a.run(30.0, |_, b| b.iter().any(|b| b.kind == BlowKind::Melee));
    let hands = a.driver.combat.take_weapon_changes();
    assert_eq!(hands, [(a.npc, None), (a.npc, Some(0))]);
    let b = blows
        .iter()
        .find(|b| b.kind == BlowKind::Melee)
        .expect("a swing");
    close(b.raw, 7.0 * 1.6 * if b.power { 2.0 } else { 1.0 });
    assert!(!a.driver.combat.fighter(a.npc).expect("fighter").ranged);
    // And far again: the bow.
    a.player = Vec3::new(0.0, 0.0, 0.0);
    a.run(30.0, |a, _| {
        let f = a.driver.combat.fighter(a.npc).expect("fighter");
        f.ranged && f.drawn
    });
    let hands = a.driver.combat.take_weapon_changes();
    assert_eq!(hands, [(a.npc, None), (a.npc, Some(1))]);
}

/// A load lets go of everyone with the scene still showing them: whoever
/// had a weapon out has it away once run again. Until then (a corpse never
/// is) the weapon stays as it was.
#[test]
fn a_load_puts_away_the_weapons_of_the_game_left_behind() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut a = arena(gear, Vec3::new(1500.0, 0.0, 0.0));
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    a.run(5.0, |a, _| {
        a.driver.combat.fighter(a.npc).is_some_and(|f| f.drawn)
    });
    let told = |a: &mut Arena| -> Vec<Option<u8>> {
        let changes = a.driver.take_weapon_changes();
        changes.into_iter().map(|c| c.1).collect()
    };
    assert_eq!(told(&mut a), [Some(0)]);
    a.driver.reset(Vec::new());
    assert!(told(&mut a).is_empty(), "nothing of one not run");
    let spec = ActorSpec {
        reference: a.npc,
        packages: Vec::new(),
        feet: Vec3::new(1500.0, 0.0, 0.0),
        yaw: 0.0,
        editor_cell: Some(fx::gid(fx::INN)),
        cell: Some(fx::gid(fx::INN)),
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    };
    a.driver.add_actor(spec, 1.0, None, Gear::default());
    assert_eq!(told(&mut a), [None]);
    assert!(told(&mut a).is_empty(), "told once");
}

/// A fighter runs at its foe and walks the last stretch of the way
/// (`fCombatApproachTargetSlowdownDistance`).
#[test]
fn a_fighter_walks_the_last_stretch_of_its_way_to_the_player() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut a = arena(gear, Vec3::new(500.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    let off = |a: &Arena| a.driver.ai.actor(a.npc).expect("actor").feet().length();
    // How far off it was at each step it took, and how fast it went.
    let mut steps = Vec::new();
    let mut was = off(&a);
    a.run(12.0, |a, _| {
        let at = off(a);
        if was - at > 0.1 {
            steps.push((at, (was - at) / DT));
        }
        was = at;
        false
    });
    let end = off(&a);
    assert!(end < 200.0, "it closed in: {end}");
    let top = |lo: f32, hi: f32| {
        let at = steps.iter().filter(|(at, _)| *at > lo && *at < hi);
        at.map(|(_, speed)| *speed).fold(0.0f32, f32::max)
    };
    assert!(top(250.0, 500.0) > 300.0, "{}", top(250.0, 500.0));
    // Within 90 units of where it stops, at a walk.
    let last = top(end, end + 90.0);
    assert!(last > 0.0 && last < 100.0, "{last} ending {end}");
}

/// A 2000 by 2000 floor of 100-unit cells around the arena's player, cut
/// from the near end to the far one by a wall 50 to 150 units in front of
/// it: the way round is about 2000 units.
fn walled_floor() -> NavMeshData {
    const N: u32 = 20;
    let origin = Vec3::new(-350.0, -1000.0, 0.0);
    let open = |x: u32, y: u32| x != 4 || y == N - 1;
    let vertices = (0..=N)
        .flat_map(|y| (0..=N).map(move |x| (x, y)))
        .map(|(x, y)| origin + Vec3::new(x as f32, y as f32, 0.0) * 100.0)
        .collect();
    let v = |x: u32, y: u32| y * (N + 1) + x;
    let edge = |x: u32, y: u32, k: u32, there: bool| {
        if there && open(x, y) {
            Edge::Local((y * N + x) * 2 + k)
        } else {
            Edge::None
        }
    };
    let mut triangles = Vec::new();
    for y in 0..N {
        for x in 0..N {
            // South, east and the diagonal; then the diagonal, north and
            // west.
            let halves = [
                (
                    [v(x, y), v(x + 1, y), v(x + 1, y + 1)],
                    [
                        edge(x, y.wrapping_sub(1), 1, y > 0),
                        edge(x + 1, y, 1, x + 1 < N),
                        edge(x, y, 1, true),
                    ],
                ),
                (
                    [v(x, y), v(x + 1, y + 1), v(x, y + 1)],
                    [
                        edge(x, y, 0, true),
                        edge(x, y + 1, 0, y + 1 < N),
                        edge(x.wrapping_sub(1), y, 0, x > 0),
                    ],
                ),
            ];
            for (vertices, edges) in halves {
                // A wall's cells are degenerate and nothing links to them.
                triangles.push(NavTri {
                    vertices: if open(x, y) { vertices } else { [0; 3] },
                    edges: if open(x, y) { edges } else { [Edge::None; 3] },
                    flags: 0,
                });
            }
        }
    }
    NavMeshData {
        room: None,
        id: fx::gid(0x930),
        vertices,
        triangles,
        doors: Vec::new(),
    }
}

/// The last stretch is of the way left, not of the straight line: a foe
/// close by behind a wall is run to.
#[test]
fn a_fighter_runs_the_long_way_round_to_a_foe_close_behind_a_wall() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut a = arena(gear, Vec3::new(170.0, 0.0, 0.0));
    a.driver.nav.add(Arc::new(walled_floor()));
    let player = a.rt.player();
    a.driver.combat.start(a.npc, player);
    let feet = |a: &Arena| a.driver.ai.actor(a.npc).expect("actor").feet();
    let start = feet(&a);
    a.run(5.0, |a, _| feet(a).distance(start) > 0.1);
    // Half a second after it sets off.
    a.run(0.5, |_, _| false);
    let was = feet(&a);
    a.tick();
    let speed = feet(&a).distance(was) / DT;
    assert!(speed > 200.0, "{speed}");
}

#[test]
fn a_fighter_in_the_air_does_not_swing_and_on_the_ground_it_does() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ranged: None,
        ammo: None,
        armor: Vec::new(),
        left: None,
    };
    // Within a sword's reach of the player, in plan view.
    let at = Vec3::new(120.0, 0.0, 0.0);
    let mut a = arena(gear, at);
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    // Up in the air (a flier the game owns): it faces the player, but has
    // no swing for the air.
    a.driver.ai.set_flying(a.npc, true);
    a.driver
        .ai
        .fly(a.npc, at + Vec3::Z * 300.0, std::f32::consts::PI);
    let mut swung = false;
    for _ in 0..(12.0 / DT) as usize {
        a.tick();
        swung |= matches!(
            a.driver.combat.fighter(a.npc).map(|f| f.phase),
            Some(Phase::Attacking { .. })
        );
    }
    assert!(!swung, "it swung in the air");
    assert!(a.driver.combat.take_blows().is_empty());
    // Handed back to the AI, it fights as a walker does.
    a.driver.ai.set_flying(a.npc, false);
    a.driver.ai.fly(a.npc, at, std::f32::consts::PI);
    let mut swung = false;
    for _ in 0..(12.0 / DT) as usize {
        a.tick();
        swung |= matches!(
            a.driver.combat.fighter(a.npc).map(|f| f.phase),
            Some(Phase::Attacking { .. })
        );
    }
    assert!(swung, "it never swung on the ground");
}

#[test]
fn a_flier_that_misses_its_attack_roll_waits_before_the_next() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ranged: None,
        ammo: None,
        armor: Vec::new(),
        left: None,
    };
    let at = Vec3::new(120.0, 0.0, 0.0);
    let mut a = arena(gear, at);
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    a.driver.ai.set_flying(a.npc, true);
    a.driver
        .ai
        .fly(a.npc, at + Vec3::Z * 300.0, std::f32::consts::PI);
    // The arena's style has no flying attack chance: every roll fails, and
    // each failure leaves a pause (rolled once, not every frame).
    // The pause starts above zero and runs down; a failed roll must lift it
    // again.
    let mut last = f32::INFINITY;
    let mut paused = false;
    for _ in 0..(6.0 / DT) as usize {
        a.tick();
        let now = a.driver.combat.fighter(a.npc).map_or(0.0, |f| f.pause());
        paused |= now > last;
        last = now;
    }
    assert!(paused, "a failed flying attack roll set no pause");
}

#[test]
fn a_flier_keeps_its_foe_further_than_a_walker_does() {
    let w = world();
    let gear = || Gear {
        weapon: Some(weapon(&w, SWORD)),
        ranged: None,
        ammo: None,
        armor: Vec::new(),
        left: None,
    };
    // Between the walkers' radius and the fliers'.
    let far = Vec3::new(sky_game::combat::LOSE_RADIUS * 1.5, 0.0, 0.0);
    for flies in [false, true] {
        let mut a = arena(gear(), far);
        let player = a.rt.player();
        a.rt.set_actor_value(player, "Health", 10_000.0);
        a.driver.combat.start(a.npc, player);
        if flies {
            a.driver.ai.set_flying(a.npc, true);
            a.driver.ai.fly(a.npc, far, 0.0);
        }
        for _ in 0..(2.0 / DT) as usize {
            a.tick();
        }
        let kept = a
            .driver
            .combat
            .fighter(a.npc)
            .is_some_and(|f| f.target == Some(player));
        assert_eq!(kept, flies, "flying: {flies}");
    }
}

#[test]
fn an_npc_without_arrows_or_with_the_wrong_ones_does_not_shoot() {
    let w = world();
    for ammo in [None, Some(arrows(&w, BOLT))] {
        let gear = Gear {
            weapon: Some(weapon(&w, SWORD)),
            ranged: Some(weapon(&w, BOW)),
            ammo,
            armor: Vec::new(),
            left: None,
        };
        assert!(!gear.can_shoot());
        let mut a = arena(gear, Vec3::new(100.0, 0.0, 0.0));
        let player = a.rt.player();
        a.rt.set_actor_value(player, "Health", 10_000.0);
        a.driver.combat.start(a.npc, player);
        let blows = a.run(30.0, |_, b| !b.is_empty());
        assert_eq!(blows.first().map(|b| b.kind), Some(BlowKind::Melee));
        assert!(a.driver.combat.arrows().is_empty());
    }
}

#[test]
fn the_player_dies_and_the_fight_is_over() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(BOW, 1);
    a.give(ARROW, 5);
    a.equip(SWORD).expect("carried");
    a.rt.damage_actor_value(player, "Health", 95.0);
    assert!(a.driver.combat.player_block(&a.rt, true));
    a.driver.combat.player.yaw = std::f32::consts::PI;
    a.driver.combat.start(a.npc, player);
    let blows = a.run(40.0, |a, _| a.rt.is_dead(player));
    let last = blows.last().expect("a blow");
    assert_eq!(last.outcome, HitOutcome::Killed);
    assert!(a.rt.is_dead(player));
    assert!(!a.rt.is_bleeding_out(player));
    assert_eq!(a.rt.actor_value(player, "Health"), Some(0.0));
    // Its block is down, and it can do nothing more.
    assert!(!a.driver.combat.player.blocking);
    assert!(!a.driver.combat.player_block(&a.rt, true));
    assert!(a.swing(false).is_none());
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::Dead));
    // The winner stops fighting, and nothing hits the body.
    let blows = a.run(8.0, |_, _| false);
    assert!(blows.is_empty(), "{blows:?}");
    assert_eq!(a.rt.combat_target(a.npc), None);
    let f = a.driver.combat.fighter(a.npc).expect("fighter");
    assert_eq!(f.target, None);
    assert!(!f.drawn, "the sword is away again");
    // A save made now and loaded keeps the gear and the body.
    let snap = a.rt.snapshot();
    assert!(
        snap.inventories.iter().any(|i| {
            i.holder == player && i.equipped == [gear_id(SWORD)] && i.items.len() == 3
        })
    );
}

#[test]
fn the_equipped_gear_comes_back_with_a_loaded_game() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(SHIELD, 1);
    a.give(ARROW, 7);
    a.equip(SWORD).expect("carried");
    a.equip(SHIELD).expect("carried");
    let before = a.driver.combat.gear(player).expect("gear").clone();
    let snap = a.rt.snapshot();
    // The game goes on: everything is dropped.
    for item in [SWORD, SHIELD, ARROW] {
        a.rt.remove_item(player, gear_id(item), 99);
    }
    a.tick();
    assert_eq!(a.driver.combat.gear(player), Some(&Gear::default()));
    // The save is loaded into a fresh runtime, swapped in.
    let mut loaded = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&snap);
    a.rt = loaded;
    a.tick();
    assert_eq!(a.driver.combat.gear(player), Some(&before));
    assert_eq!(a.rt.item_count(player, gear_id(ARROW)), 7);
    let b = a.swing(false).expect("in reach");
    close(b.raw, 7.0 * 1.1);
}

/// A load right after a load: the gear is the second save's, though both
/// fresh runtimes changed their inventories equally often.
#[test]
fn a_load_after_a_load_brings_the_second_saves_gear() {
    let fresh = |a: &Arena| {
        Runtime::new(
            Arc::clone(&a.world),
            MemorySource::default(),
            GameLog::new(None).expect("log"),
        )
    };
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(GREATSWORD, 1);
    a.equip(SWORD).expect("carried");
    let with_sword = a.rt.snapshot();
    a.equip(GREATSWORD).expect("carried");
    let with_greatsword = a.rt.snapshot();
    for snap in [&with_sword, &with_greatsword, &with_sword] {
        let mut loaded = fresh(&a);
        loaded.restore(snap);
        a.rt = loaded;
        a.tick();
        let equipped = a.rt.inventory(player).equipped;
        let held = a.driver.combat.gear(player).expect("gear").weapon.as_ref();
        assert_eq!(held.map(|w| w.form), equipped.first().copied());
    }
    assert_eq!(
        a.driver
            .combat
            .gear(player)
            .and_then(|g| g.weapon.as_ref())
            .map(|w| w.form),
        Some(gear_id(SWORD))
    );
}

/// Arrows in the air or stuck stay in the space they are in: going to
/// another one drops them, and the bow stays drawn.
#[test]
fn leaving_the_space_drops_the_arrows() {
    let mut a = arena(Gear::default(), Vec3::new(0.0, 3000.0, 0.0));
    a.give(BOW, 1);
    a.give(ARROW, 5);
    a.equip(BOW).expect("carried");
    a.equip(ARROW).expect("carried");
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    a.driver
        .combat
        .player_loose(&mut a.rt, Vec3::Z * 96.0, Vec3::X)
        .expect("a shot");
    let id = a.driver.combat.arrows()[0].id;
    a.driver.combat.drop_arrows();
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(a.driver.combat.take_arrows_gone(), vec![id]);
}

/// A bolt whose `PROJ` explodes goes off where it lands: who it hits
/// takes the explosion too, blamed on the shooter, and no bolt stays.
#[test]
fn a_bursting_bolt_goes_off_where_it_lands() {
    let at = Vec3::new(1200.0, 0.0, 0.0);
    let mut lost = Vec::new();
    for bolt in [BOLT, BURSTING_BOLT] {
        let mut a = arena(Gear::default(), at);
        a.give(CROSSBOW, 1);
        a.give(bolt, 1);
        a.equip(CROSSBOW).expect("carried");
        a.equip(bolt).expect("carried");
        a.tick();
        let npc = a.npc;
        let before = a.rt.actor_value(npc, "Health").expect("health");
        assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
        a.run(5.0, |_, _| false);
        let eye = Vec3::Z * 96.0;
        let aim = (at + Vec3::Z * 96.0 - eye).normalize();
        a.driver
            .combat
            .player_loose(&mut a.rt, eye, aim)
            .expect("a shot");
        a.run(1.0, |_, _| false);
        assert!(a.driver.combat.arrows().is_empty());
        lost.push(before - a.rt.actor_value(npc, "Health").expect("health"));
    }
    close(lost[1] - lost[0], 40.0);
}

/// A bolt breaks the web whose collision it meets, whatever its object
/// bounds, and goes off on this side of it, in sight of who stands there.
#[test]
fn a_bursting_bolt_breaks_the_web_it_meets() {
    let mut a = arena(Gear::default(), Vec3::new(330.0, 60.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    let web = a.rt.place_at(gear_id(WEB), player, 1).expect("placed");
    let mut world = crate::magic::sheet(true, 400.0, false);
    let at = glam::Mat4::from_translation(Vec3::X * 400.0);
    world.add_reference(web.0, "meshes/sheet.nif", at);
    assert!(world.settle(std::time::Duration::from_secs(10)));
    a.collision = Some(world);
    a.rt.reference_loaded(web);
    for item in [CROSSBOW, BURSTING_BOLT] {
        a.give(item, 1);
        a.equip(item).expect("carried");
    }
    let before = a.av(npc, "Health");
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(5.0, |_, _| false);
    let combat = &mut a.driver.combat;
    let shot = combat.player_loose(&mut a.rt, Vec3::Z * 96.0, Vec3::X);
    shot.expect("a shot");
    a.run(1.0, |_, _| false);
    assert_eq!(a.rt.destruction_stage(web), 1);
    close(before - a.av(npc, "Health"), 40.0);
}

/// A loaded game has none of the arrows, the block or the draw of the
/// game left behind.
#[test]
fn a_load_leaves_the_arrows_and_the_players_stance_behind() {
    let mut a = arena(Gear::default(), Vec3::new(0.0, 3000.0, 0.0));
    a.give(BOW, 1);
    a.give(ARROW, 5);
    a.give(SWORD, 1);
    a.equip(BOW).expect("carried");
    a.equip(ARROW).expect("carried");
    let snap = a.rt.snapshot();
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    a.driver
        .combat
        .player_loose(&mut a.rt, Vec3::Z * 96.0, Vec3::X)
        .expect("a shot");
    let id = a.driver.combat.arrows()[0].id;
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.driver.combat.loaded();
    assert!(a.driver.combat.arrows().is_empty());
    assert_eq!(a.driver.combat.take_arrows_gone(), vec![id]);
    assert_eq!(a.driver.combat.player.draw, None);
    let mut loaded = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&snap);
    a.rt = loaded;
    a.tick();
    let eye = Vec3::Z * 96.0;
    assert_eq!(
        a.driver.combat.player_loose(&mut a.rt, eye, Vec3::X),
        Err(NoShot::NotDrawn)
    );
    assert_eq!(a.rt.item_count(a.rt.player(), gear_id(ARROW)), 5);
    // The block too.
    a.equip(SWORD).expect("carried");
    assert!(a.driver.combat.player_block(&a.rt, true));
    a.driver.combat.loaded();
    assert!(!a.driver.combat.player.blocking);
}

/// Dropping the actors for a load does not end, in the loaded game, the
/// fights its save restored.
#[test]
fn a_load_keeps_the_restored_combat_targets() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    a.tick();
    a.rt.set_combat_target(npc, Some(player));
    let snap = a.rt.snapshot();
    a.driver.reset(Vec::new());
    let mut loaded = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&snap);
    a.rt = loaded;
    a.tick();
    assert_eq!(a.rt.combat_target(npc), Some(player));
}

/// What skill adds to armor is the load order's setting
/// (`fArmorRatingMax`, `fArmorRatingPCMax`), not a fixed number.
#[test]
fn the_armor_skill_factors_are_settings() {
    let mut a = arena(
        Gear {
            armor: vec![CUIRASS_WORN],
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    assert_eq!(a.driver.combat.config.armor_skill, (1.5, 0.4));
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    // The innkeeper's Heavy Armor is 20: ceil(25 x 1.3) = 33 points.
    let b = a.swing(false).expect("in reach");
    close(b.damage, 7.7 * (1.0 - (33.0 * 0.12 + 3.0) / 100.0));
    // A load order where skill adds nothing: 25 points.
    a.driver.combat.config.armor_skill.0 = 0.0;
    let b = a.swing(false).expect("in reach");
    close(b.damage, 7.7 * (1.0 - (25.0 * 0.12 + 3.0) / 100.0));
}

#[test]
fn the_player_dual_wields_and_swings_either_hand_or_both() {
    use sky_game::combat::Swing;
    use sky_game::inventory::equip_left;
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(SHIELD, 1);
    a.give(GREATSWORD, 1);
    a.equip(SWORD).expect("carried");
    a.equip(SHIELD).expect("carried");
    let left = |a: &mut Arena| {
        let r = equip_left(&*a.world, &mut a.rt, player, gear_id(SWORD));
        a.tick();
        r
    };
    // One sword: it moves to the left hand, the shield comes off.
    assert_eq!(left(&mut a), Ok(vec![gear_id(SWORD), gear_id(SHIELD)]));
    assert_eq!(a.rt.hands_of(player), [Some(gear_id(SWORD)), None]);
    // Two: one in each hand.
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    assert_eq!(a.rt.hands_of(player), [Some(gear_id(SWORD)); 2]);
    assert_eq!(a.rt.equipped_item_type(player, 0), 1);
    let gear = a.driver.combat.gear(player).expect("gear").clone();
    assert!(gear.dual() && gear.shield().is_none());
    // Not a one-handed weapon: not for the left hand.
    assert_eq!(
        equip_left(&*a.world, &mut a.rt, player, gear_id(GREATSWORD)),
        Err(EquipError::NotOneHanded)
    );
    let swing = |a: &mut Arena, s: Swing, power: bool| {
        a.driver
            .player_swing(&mut a.rt, (a.player, 0.0), s, power, None);
        a.driver.combat.take_blows()
    };
    // Both swing: a blow from each sword (7 × 1.1).
    let both = swing(&mut a, Swing::Dual, false);
    assert_eq!(both.len(), 2);
    for b in &both {
        close(b.raw, 7.0 * 1.1);
    }
    assert_eq!(swing(&mut a, Swing::Left, false).len(), 1);
    // No race attack data here: a dual power attack doubles each of its
    // three blows.
    let power = swing(&mut a, Swing::Dual, true);
    assert_eq!(power.len(), 3);
    close(power[0].raw, 2.0 * 7.0 * 1.1);
    // The shield takes the left sword off, the greatsword both.
    assert_eq!(a.equip(SHIELD), Ok(vec![gear_id(SWORD)]));
    assert_eq!(a.rt.hands_of(player), [None, Some(gear_id(SWORD))]);
    assert_eq!(swing(&mut a, Swing::Dual, false).len(), 1, "the right only");
    assert!(unequip(&mut a.rt, player, gear_id(SHIELD)));
    assert_eq!(left(&mut a), Ok(vec![]));
    let mut off = a.equip(GREATSWORD).expect("carried");
    off.sort_unstable();
    off.dedup();
    assert_eq!(off, vec![gear_id(SWORD)]);
    assert_eq!(a.rt.hands_of(player), [None, Some(gear_id(GREATSWORD))]);
    assert!(a.driver.combat.gear(player).expect("gear").left.is_none());
}

#[test]
fn a_two_handed_weapon_swings_faster_than_its_record_says() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let player = a.rt.player();
    a.give(SWORD, 1);
    a.give(GREATSWORD, 1);
    a.equip(SWORD).expect("carried");
    close(a.driver.combat.swing_speeds(&a.rt, player)[0], 1.0);
    a.equip(GREATSWORD).expect("carried");
    close(a.driver.combat.swing_speeds(&a.rt, player)[0], 0.75 * 1.5);
    a.driver.combat.config.two_handed_speed = 2.0;
    close(a.driver.combat.swing_speeds(&a.rt, player)[0], 0.75 * 2.0);
}

/// A killmove tree as vanilla's: under the right attack (and its power
/// attack), a paired idle for a blow that kills the last enemy.
pub(crate) fn killmove_tree() -> sky_game::idles::IdleTree {
    killmove_tree_of("KillMoveShortB", "pa_KillMoveShortB")
}

/// [`killmove_tree`] with the idle `edid` playing `event`.
fn killmove_tree_of(edid: &str, event: &str) -> sky_game::idles::IdleTree {
    use sky_conditions::{Against, Cond, Param};
    use sky_records::condition::{Operator, RunOn};
    let cond = |function: u16, on_target: bool| Cond {
        function,
        operator: Some(Operator::Equal),
        or: false,
        swap_subject_target: false,
        against: Against::Float(1.0),
        params: [Param::None, Param::None],
        run_on: if on_target {
            RunOn::Target
        } else {
            RunOn::Subject
        },
        reference: None,
        param3: -1,
        link_keyword: None,
    };
    let action = GlobalFormId::new(0, 0x13005);
    let node = sky_game::idles::IdleNode {
        id: GlobalFormId::new(0, 0x9001),
        edid: edid.into(),
        event: event.into(),
        behavior: String::new(),
        // ShouldAttackKill, IsLastHostileActor on the target.
        conditions: vec![cond(678, false), cond(674, true)],
    };
    sky_game::idles::IdleTree::from_nodes(
        vec![(node, action, None)],
        [
            ("ActionRightAttack".to_owned(), action),
            ("ActionRightPowerAttack".to_owned(), action),
        ]
        .into(),
    )
}

#[test]
fn a_blow_that_kills_the_last_enemy_plays_a_killmove() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    a.driver.set_idles(Arc::new(killmove_tree()));
    // A blow that does not kill is a blow.
    assert!(a.swing(false).is_some());
    assert!(a.driver.combat.take_player_paired().is_empty());
    // Nearly dead: the next blow kills, and plays the pair instead.
    let left = a.av(npc, "Health");
    a.rt.damage_actor_value(npc, "Health", left - 1.0);
    assert!(a.swing(false).is_none(), "no blow yet");
    assert_eq!(
        a.driver.combat.take_player_paired(),
        vec!["pa_KillMoveShortB".to_owned()]
    );
    assert_eq!(a.driver.combat.killmoves().len(), 1);
    assert!(!a.rt.is_dead(npc));
    // Swinging again while the pair plays starts no second one.
    assert!(a.swing(false).is_none());
    assert!(a.driver.combat.take_player_paired().is_empty());
    assert_eq!(a.driver.combat.killmoves().len(), 1);
    // The victim stands in front of the player, facing it, and dies at
    // the end.
    a.tick();
    let victim = a.driver.ai.actor(npc).expect("running");
    assert!((victim.feet().truncate() - glam::Vec2::new(70.0, 0.0)).length() < 1.0);
    assert!((victim.yaw().rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs() < 1e-3);
    a.run(4.0, |a, _| a.rt.is_dead(a.npc));
    assert!(a.rt.is_dead(npc));
    assert!(a.driver.combat.killmoves().is_empty());
}

/// `ShouldAttackKill` is false for an actor the blow cannot kill: an
/// essential one bleeds out, so the blow lands and no pair plays.
#[test]
fn an_essential_actor_gets_no_killmove() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    a.driver.set_idles(Arc::new(killmove_tree()));
    assert!(a.rt.set_essential(npc, true));
    let left = a.av(npc, "Health");
    a.rt.damage_actor_value(npc, "Health", left - 1.0);
    assert!(a.swing(false).is_some(), "a blow, not a pair");
    assert!(a.driver.combat.take_player_paired().is_empty());
    assert!(a.driver.combat.killmoves().is_empty());
    assert!(!a.rt.is_dead(npc));
}

/// Swings and killmoves pass a ghost by, and an invulnerable actor is
/// struck but neither hurt nor killed by a pair.
#[test]
fn a_ghost_is_not_struck_and_the_invulnerable_get_no_killmove() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    a.driver.set_idles(Arc::new(killmove_tree()));
    let left = a.av(npc, "Health");
    a.rt.damage_actor_value(npc, "Health", left - 1.0);
    a.rt.set_ghost(npc, true);
    assert!(a.swing(false).is_none(), "nobody to hit");
    a.rt.set_ghost(npc, false);
    assert!(a.rt.set_invulnerable(npc, true));
    let blow = a.swing(false).expect("a blow, not a pair");
    assert_eq!(blow.target, npc);
    assert!(a.driver.combat.take_player_paired().is_empty());
    assert_eq!(a.av(npc, "Health"), 1.0);
    assert!(!a.rt.is_dead(npc));
}

/// An essential NPC beaten down bleeds out and drops its foe; once up
/// again it fights the same foe (its own aggression would pick nobody).
#[test]
fn an_npc_up_from_bleedout_fights_its_foe_again() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let (npc, player) = (a.npc, a.rt.player());
    assert!(a.rt.set_essential(npc, true));
    a.rt.set_actor_value(npc, "HealRate", 5.0);
    a.driver.combat.start(npc, player);
    a.run(1.0, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), Some(player));
    let left = a.av(npc, "Health");
    assert_eq!(
        a.rt.hit(sky_runtime::actor_values::Hit {
            target: npc,
            attacker: Some(player),
            source: None,
            damage: left + 10.0,
            power: false,
            blocked: false,
        }),
        HitOutcome::BleedingOut
    );
    a.run(1.0, |_, _| false);
    assert_eq!(
        a.driver.combat.fighter(npc).expect("fighter").phase,
        Phase::Down
    );
    assert_eq!(a.rt.combat_target(npc), None);
    // Up again.
    let mut up = false;
    for _ in 0..(120.0 / DT) as usize {
        a.rt.regenerate(DT);
        a.tick();
        a.driver.combat.take_blows();
        if !a.rt.is_bleeding_out(npc) {
            up = true;
            break;
        }
    }
    assert!(up, "it gets up");
    a.run(0.5, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), Some(player));
    let f = a.driver.combat.fighter(npc).expect("fighter");
    assert_eq!(f.target, Some(player));
    assert_ne!(f.phase, Phase::Down);
}

/// A foe that died while it was down is not fought again.
#[test]
fn an_npc_up_from_bleedout_leaves_a_dead_foe() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    assert!(a.rt.set_essential(npc, true));
    a.rt.set_actor_value(npc, "HealRate", 5.0);
    a.driver.combat.start(npc, player);
    a.run(1.0, |_, _| false);
    let left = a.av(npc, "Health");
    a.rt.hit(sky_runtime::actor_values::Hit {
        target: npc,
        attacker: Some(player),
        source: None,
        damage: left + 10.0,
        power: false,
        blocked: false,
    });
    a.run(1.0, |_, _| false);
    assert!(a.rt.kill(player, None));
    for _ in 0..(120.0 / DT) as usize {
        a.rt.regenerate(DT);
        a.tick();
        if !a.rt.is_bleeding_out(npc) {
            break;
        }
    }
    assert!(!a.rt.is_bleeding_out(npc));
    a.run(0.5, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), None);
    assert_eq!(a.driver.combat.fighter(npc).expect("fighter").target, None);
}

/// Beats the essential arena NPC, fighting the player, down to bleeding
/// out.
fn put_down(a: &mut Arena) {
    let (npc, player) = (a.npc, a.rt.player());
    assert!(a.rt.set_essential(npc, true));
    a.rt.set_actor_value(npc, "HealRate", 5.0);
    a.driver.combat.start(npc, player);
    a.run(1.0, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), Some(player));
    let left = a.av(npc, "Health");
    assert_eq!(
        a.rt.hit(sky_runtime::actor_values::Hit {
            target: npc,
            attacker: Some(player),
            source: None,
            damage: left + 10.0,
            power: false,
            blocked: false,
        }),
        HitOutcome::BleedingOut
    );
    a.run(1.0, |_, _| false);
    assert_eq!(
        a.driver.combat.fighter(npc).expect("fighter").phase,
        Phase::Down
    );
}

/// Regenerates until the arena NPC is up from bleeding out, then runs
/// half a second.
fn get_up(a: &mut Arena) {
    let npc = a.npc;
    for _ in 0..(120.0 / DT) as usize {
        a.rt.regenerate(DT);
        a.tick();
        a.driver.combat.take_blows();
        if !a.rt.is_bleeding_out(npc) {
            break;
        }
    }
    assert!(!a.rt.is_bleeding_out(npc), "it gets up");
    a.run(0.5, |_, _| false);
}

/// A save from before the fight, loaded while the NPC is down: once up
/// it does not go back at the foe of the game left behind.
#[test]
fn a_load_forgets_the_foe_of_an_npc_down() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    assert!(a.rt.set_essential(npc, true));
    a.rt.set_actor_value(npc, "HealRate", 5.0);
    let snap = a.rt.snapshot();
    put_down(&mut a);
    a.driver.combat.loaded();
    let mut loaded = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&snap);
    a.rt = loaded;
    a.run(1.0, |_, _| false);
    assert!(!a.rt.is_bleeding_out(npc));
    assert_eq!(a.rt.combat_target(npc), None);
    assert_eq!(a.driver.combat.fighter(npc).expect("fighter").target, None);
}

/// A save made while the NPC was down, loaded once it is up and fighting
/// again: the first frame after the load must not keep the old game's
/// foe for when it gets up.
#[test]
fn a_load_of_an_npc_down_does_not_keep_the_old_games_foe() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    put_down(&mut a);
    assert_eq!(a.rt.combat_target(npc), None);
    let snap = a.rt.snapshot();
    get_up(&mut a);
    assert_eq!(a.rt.combat_target(npc), Some(player), "fighting again");
    assert_ne!(
        a.driver.combat.fighter(npc).expect("fighter").phase,
        Phase::Down
    );
    a.driver.combat.loaded();
    let mut loaded = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&snap);
    a.rt = loaded;
    assert!(a.rt.is_bleeding_out(npc), "down in the save");
    get_up(&mut a);
    assert_eq!(a.rt.combat_target(npc), None);
    assert_eq!(a.driver.combat.fighter(npc).expect("fighter").target, None);
}

/// A guard down when the player's bounty is settled does not fight the
/// player again once up.
#[test]
fn a_bounty_settled_while_down_ends_the_fight() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    let faction = GlobalFormId::new(0, 0x0002_8113);
    a.rt.set_crime_faction(npc, Some(faction));
    put_down(&mut a);
    a.driver.combat.crime_settled(&mut a.rt, faction);
    get_up(&mut a);
    assert_ne!(a.rt.combat_target(npc), Some(player));
    assert_eq!(a.driver.combat.fighter(npc).expect("fighter").target, None);
}

/// The player is a killmove's victim too: an NPC's blow that would kill
/// it plays the pair, the host is told where to hold the player (in
/// front of the killer, facing it), and the player dies when the pair
/// ends.
#[test]
fn an_npc_killmove_holds_the_player_and_kills_it_at_the_end() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.driver.set_idles(Arc::new(killmove_tree()));
    let health = a.av(player, "Health");
    a.rt.damage_actor_value(player, "Health", health - 1.0);
    a.driver.combat.start(a.npc, player);
    a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
    let k = a.driver.combat.killmoves().first().expect("a pair").clone();
    assert_eq!((k.attacker, k.victim), (a.npc, player));
    assert!(a.driver.combat.is_victim(player));
    assert!(!a.rt.is_dead(player), "not before the pair ends");
    a.tick();
    let (at, yaw) = a.driver.combat.player_held().expect("held");
    let killer = a.driver.ai.actor(a.npc).expect("running");
    // The fallback pairing: 70 units ahead of the killer, facing it.
    let ahead = glam::Vec2::from_angle(killer.yaw());
    assert!((at.truncate() - (killer.feet().truncate() + ahead * 70.0)).length() < 1.0);
    let facing = (yaw - killer.yaw()).rem_euclid(std::f32::consts::TAU);
    assert!((facing - std::f32::consts::PI).abs() < 1e-3, "{facing}");
    a.run(4.0, |a, _| a.rt.is_dead(player));
    assert!(a.rt.is_dead(player));
    assert!(a.driver.combat.player_held().is_none());
    assert!(a.driver.combat.killmoves().is_empty());
}

/// A killer beaten down to bleeding out during its pair breaks it: the
/// player is let go and lives.
#[test]
fn a_killer_that_bleeds_out_lets_the_player_go() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let (npc, player) = (a.npc, a.rt.player());
    assert!(a.rt.set_essential(npc, true));
    a.driver.set_idles(Arc::new(killmove_tree()));
    let health = a.av(player, "Health");
    a.rt.damage_actor_value(player, "Health", health - 1.0);
    a.driver.combat.start(npc, player);
    a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
    a.run(0.3, |_, _| false);
    assert!(a.driver.combat.player_held().is_some());
    let left = a.av(npc, "Health");
    assert_eq!(
        a.rt.hit(sky_runtime::actor_values::Hit {
            target: npc,
            attacker: Some(player),
            source: None,
            damage: left + 10.0,
            power: false,
            blocked: false,
        }),
        HitOutcome::BleedingOut
    );
    a.tick();
    assert!(a.driver.combat.killmoves().is_empty());
    assert!(a.driver.combat.player_held().is_none());
    assert_eq!(
        a.driver.combat.fighter(npc).expect("fighter").phase,
        Phase::Down
    );
    a.run(4.0, |_, _| false);
    assert!(!a.rt.is_dead(player));
}

/// A player's beheading of the innkeeper, the head coming off before
/// the end (as `2_Decapitate` before `2_KillActor` in the vanilla
/// clips): returns once it is off.
fn behead_innkeeper(a: &mut Arena) {
    let npc = a.npc;
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    a.driver.set_idles(Arc::new(killmove_tree_of(
        "KillMove1HMDecap",
        "pa_KillMove1HMDecap",
    )));
    let left = a.av(npc, "Health");
    a.rt.damage_actor_value(npc, "Health", left - 1.0);
    assert!(a.swing(false).is_none(), "a pair");
    let k = a.driver.combat.killmove_of_mut(npc).expect("playing");
    assert!(k.decapitation);
    k.pairing.decapitate_at = Some(0.3);
    k.pairing.kill_at = 2.0;
    a.run(1.0, |a, _| a.driver.combat.killmoves()[0].beheaded);
    assert_eq!(a.driver.combat.take_decapitated(), vec![npc]);
    assert!(!a.rt.is_dead(npc), "not before 2_KillActor");
}

/// A victim whose head came off dies even when its killer dies before
/// the killing blow.
#[test]
fn a_beheaded_victim_dies_when_its_killer_dies_first() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    behead_innkeeper(&mut a);
    let player = a.rt.player();
    assert!(a.rt.kill(player, None));
    a.run(1.0, |a, _| a.driver.combat.killmoves().is_empty());
    assert!(a.driver.combat.killmoves().is_empty());
    assert!(a.rt.is_dead(a.npc), "no headless survivor");
}

/// A victim whose head came off dies even when the killing blow does
/// not kill it (it was made essential since).
#[test]
fn a_beheaded_victim_dies_when_the_blow_does_not_kill() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    behead_innkeeper(&mut a);
    assert!(a.rt.set_essential(a.npc, true));
    a.run(3.0, |a, _| a.driver.combat.killmoves().is_empty());
    assert!(a.rt.is_dead(a.npc));
}

/// A headless victim's death is a killing blow: its corpse is thrown.
#[test]
fn a_beheaded_victim_killed_outright_is_a_killing_blow() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    behead_innkeeper(&mut a);
    assert!(a.rt.set_essential(a.npc, true));
    let blows = a.run(3.0, |a, _| a.driver.combat.killmoves().is_empty());
    assert!(a.rt.is_dead(a.npc));
    assert!(
        blows
            .iter()
            .any(|b| b.target == a.npc && b.outcome == HitOutcome::Killed),
        "{blows:?}"
    );
}

/// A save loaded during a beheading: the pair belongs to the game left
/// behind, so neither its blow nor the headless death reaches the
/// loaded one (here, an essential victim at full health).
#[test]
fn a_load_ends_the_killmoves_playing() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    behead_innkeeper(&mut a);
    a.driver.combat.loaded();
    assert!(a.driver.combat.killmoves().is_empty());
    assert!(!a.driver.combat.in_pair(npc));
    assert!(a.driver.combat.take_decapitated().is_empty());
    assert!(a.driver.combat.take_player_paired().is_empty());
    assert!(a.rt.set_essential(npc, true));
    a.rt.restore_actor_value(npc, "Health", 1000.0);
    let full = a.av(npc, "Health");
    assert!(full > 1.0, "{full}");
    a.run(3.0, |_, _| false);
    assert!(!a.rt.is_dead(npc), "no headless death after the load");
    assert_eq!(a.av(npc, "Health"), full, "no killmove blow");
}

/// A save loaded while the player is an NPC's victim: the player is no
/// longer held and does not die when the pair would have ended.
#[test]
fn a_load_frees_the_player_held_as_a_victim() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.driver.set_idles(Arc::new(killmove_tree()));
    let health = a.av(player, "Health");
    a.rt.damage_actor_value(player, "Health", health - 1.0);
    a.driver.combat.start(a.npc, player);
    a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
    a.tick();
    assert!(a.driver.combat.player_held().is_some());
    a.driver.combat.loaded();
    assert!(a.driver.combat.player_held().is_none());
    assert!(!a.driver.combat.is_victim(player));
    a.rt.restore_actor_value(player, "Health", 1000.0);
    a.run(0.5, |_, _| false);
    assert!(a.driver.combat.player_held().is_none());
    assert!(!a.rt.is_dead(player));
}

/// An essential victim (made so after the pair began) keeps its head:
/// no beheading for one that cannot die.
#[test]
fn a_victim_that_cannot_die_keeps_its_head() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    a.driver.set_idles(Arc::new(killmove_tree_of(
        "KillMove1HMDecap",
        "pa_KillMove1HMDecap",
    )));
    let left = a.av(npc, "Health");
    a.rt.damage_actor_value(npc, "Health", left - 1.0);
    assert!(a.swing(false).is_none(), "a pair");
    a.driver
        .combat
        .killmove_of_mut(npc)
        .expect("playing")
        .pairing
        .decapitate_at = Some(0.3);
    assert!(a.rt.set_essential(npc, true));
    a.run(4.0, |a, _| a.driver.combat.killmoves().is_empty());
    assert!(a.driver.combat.take_decapitated().is_empty());
    assert!(!a.rt.is_dead(npc));
}

/// The player held as a killmove's victim cannot fight its way out: no
/// draw, loose, cast, bash or block until the pair ends.
#[test]
fn the_player_as_a_victim_cannot_shoot_cast_or_bash() {
    let sword = weapon(&world(), SWORD);
    let mut a = arena(
        Gear {
            weapon: Some(sword),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.driver.set_idles(Arc::new(killmove_tree()));
    let health = a.av(player, "Health");
    a.rt.damage_actor_value(player, "Health", health - 1.0);
    a.driver.combat.start(a.npc, player);
    a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
    assert!(a.driver.combat.is_victim(player));
    assert_eq!(a.driver.combat.player_draw(&a.rt), Err(NoShot::InKillmove));
    assert_eq!(
        a.driver
            .combat
            .player_loose(&mut a.rt, Vec3::ZERO, Vec3::X)
            .err(),
        Some(NoShot::NotDrawn)
    );
    assert_eq!(
        a.driver
            .combat
            .player_cast(&a.rt, sky_runtime::magic::HAND_RIGHT),
        Err(sky_game::combat::NoCast::InKillmove)
    );
    let stamina = a.av(player, "Stamina");
    assert!(a.driver.player_bash(&mut a.rt, a.player, 0.0).is_none());
    assert_eq!(a.av(player, "Stamina"), stamina, "no stamina spent");
    assert!(!a.driver.combat.player_block(&a.rt, true));
    assert!(a.swing(false).is_none());
}

/// A behavior graph with `events` and no states: it takes none of them.
fn graph_of(events: &[&str]) -> Arc<Project> {
    let graph = BehaviorGraph {
        name: "Root.hkb".into(),
        events: events.iter().map(|e| (*e).to_owned()).collect(),
        ..Default::default()
    };
    Arc::new(Project::new(
        CharacterData::default(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    ))
}

/// The innkeeper with a slow sword (speed 0.6) and `graph`, fighting the
/// player a sword's reach away.
fn slow_swinger(graph: Arc<Project>) -> Arena {
    let w = world();
    let mut sword = weapon(&w, SWORD);
    sword.info.speed = 0.6;
    let gear = Gear {
        weapon: Some(sword),
        ..Default::default()
    };
    let at = Vec3::new(100.0, 0.0, 0.0);
    let mut a = arena(gear.clone(), at);
    a.driver.remove_actor(a.npc);
    let spec = ActorSpec {
        reference: a.npc,
        packages: Vec::new(),
        feet: at,
        yaw: std::f32::consts::PI,
        editor_cell: Some(fx::gid(fx::INN)),
        cell: Some(fx::gid(fx::INN)),
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    };
    a.driver.add_actor(spec, 1.0, Some(graph), gear);
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    a
}

fn swinging(a: &Arena) -> bool {
    matches!(
        a.driver.combat.fighter(a.npc).map(|f| f.phase),
        Some(Phase::Attacking { .. })
    )
}

/// Runs to the NPC's next swing, then through it: seconds to its hit and
/// to its end.
fn time_a_swing(a: &mut Arena) -> (f32, f32) {
    for _ in 0..(20.0 / DT) as usize {
        a.tick();
        if swinging(a) {
            break;
        }
    }
    assert!(swinging(a), "it never swung");
    let (mut t, mut hit, mut end) = (0.0, None, None);
    while end.is_none() && t < 8.0 {
        a.tick();
        t += DT;
        if !a.driver.combat.take_blows().is_empty() {
            hit.get_or_insert(t);
        }
        if !swinging(a) {
            end = Some(t);
        }
    }
    (hit.expect("it hits"), end.expect("it ends"))
}

/// A graph without the attack's event plays no swing: it is timed out at
/// the weapon's speed, no faster than one the graph says nothing of.
#[test]
fn a_swing_no_graph_plays_is_timed_out() {
    let mut a = slow_swinger(graph_of(&[]));
    let (hit, end) = time_a_swing(&mut a);
    assert!(
        (hit - SWING_MAX * 0.5 / 0.6).abs() < 0.1,
        "hit after {hit} s"
    );
    assert!((end - SWING_MAX / 0.6).abs() < 0.1, "over after {end} s");
}

/// A graph that has the event and does not take it drops the swing, as the
/// player's: no blow. One that keeps refusing does not end the fight: the
/// swings run on time-outs.
#[test]
fn a_graph_that_keeps_refusing_swings_on_time_outs() {
    let events = ["attackStart", "attackPowerStartInPlace"];
    let mut a = slow_swinger(graph_of(&events));
    // Its first two attacks are dropped: each leaves only its pause.
    let mut picked = 0;
    let mut pause = 0.0;
    for _ in 0..(20.0 / DT) as usize {
        a.tick();
        let now = a.driver.combat.fighter(a.npc).map_or(0.0, |f| f.pause());
        picked += u32::from(now > pause);
        pause = now;
        if swinging(&a) {
            break;
        }
        assert!(
            a.driver.combat.take_blows().is_empty(),
            "a refused swing hit"
        );
    }
    // The draw leaves a pause too.
    assert_eq!(picked, 4, "pauses before an attack ran");
    let (hit, end) = time_a_swing(&mut a);
    assert!(
        (hit - SWING_MAX * 0.5 / 0.6).abs() < 0.1,
        "hit after {hit} s"
    );
    assert!((end - SWING_MAX / 0.6).abs() < 0.1, "over after {end} s");
}

/// A teammate (the innkeeper) and another of its kind hostile to nobody.
fn with_teammate() -> (Arena, GlobalFormId) {
    let sword = weapon(&world(), SWORD);
    let gear = || Gear {
        weapon: Some(sword.clone()),
        ..Gear::default()
    };
    let mut a = arena(gear(), Vec3::new(100.0, 0.0, 0.0));
    let other =
        a.rt.place_temporary(fx::gid(fx::INNKEEPER_BASE), a.npc)
            .expect("placed");
    a.driver.add_actor(
        ActorSpec {
            reference: other,
            packages: Vec::new(),
            feet: Vec3::new(100.0, 150.0, 0.0),
            yaw: std::f32::consts::PI,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        gear(),
    );
    a.rt.set_actor_value(other, "Health", 500.0);
    a.rt.set_actor_value(other, "Confidence", 4.0);
    a.give(SWORD, 1);
    a.equip(SWORD).expect("carried");
    let npc = a.npc;
    a.rt.set_player_teammate(npc, true);
    (a, other)
}

#[test]
fn a_teammate_takes_on_who_fights_the_player() {
    let (mut a, other) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.run(3.0, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), None, "nobody to fight");
    a.driver.combat.start(other, player);
    a.run(10.0, |a, _| a.rt.combat_target(npc) == Some(other));
    assert_eq!(a.rt.combat_target(npc), Some(other));
}

#[test]
fn a_teammate_forgives_a_stray_blow_and_not_a_beating() {
    let (mut a, _) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    for blow in 1..=4 {
        a.swing(false).expect("in reach");
        let turned = a.driver.combat.fighter(npc).and_then(|f| f.target) == Some(player);
        assert_eq!(turned, blow > 3, "blow {blow}");
        a.run(1.0, |_, _| false);
    }
    assert!(!a.rt.was_assaulted(npc), "no crime");
}

#[test]
fn a_teammates_count_of_blows_loses_each_one_ten_seconds_after_it() {
    let (mut a, _) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    // Blows some 4 s apart: the first has expired when the fourth lands.
    // A fifth soon after it is the fourth inside ten seconds.
    for (blow, wait) in [4.0, 4.0, 4.0, 1.0, 0.0].into_iter().enumerate() {
        a.swing(false).expect("in reach");
        let turned = a.driver.combat.fighter(npc).and_then(|f| f.target) == Some(player);
        assert_eq!(turned, blow == 4, "blow {}", blow + 1);
        a.run(wait, |_, _| false);
    }
}

#[test]
fn an_npcs_left_swing_reaches_as_its_left_weapon_does() {
    use sky_game::combat::Swing;
    let w = world();
    let mut short = weapon(&w, SWORD);
    short.form = gear_id(CROSSBOW);
    // 14 units: short of the player wherever the sword is in reach.
    short.info.reach = 0.1;
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        left: Some(short),
        ..Default::default()
    };
    let mut a = arena(gear, Vec3::new(120.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 100_000.0);
    a.driver.combat.start(a.npc, player);
    // The swing each blow came from.
    let mut swung = None;
    let (mut lefts, mut rights, mut by_left) = (0, 0, 0);
    for _ in 0..(120.0 / DT) as usize {
        a.tick();
        let now = match a.driver.combat.fighter(a.npc).map(|f| f.phase) {
            Some(Phase::Attacking { swing, .. }) => Some(swing),
            _ => None,
        };
        lefts += u32::from(now == Some(Swing::Left) && swung != now);
        rights += u32::from(now == Some(Swing::Right) && swung != now);
        for _ in a.driver.combat.take_blows() {
            by_left += u32::from(now.or(swung) == Some(Swing::Left));
        }
        swung = now.or(swung);
    }
    assert!(lefts > 0 && rights > 0, "{lefts} left, {rights} right");
    assert_eq!(by_left, 0, "a left swing landed from 120 units");
}

/// What scripts ask of who sees what: an actor by its view cone, the
/// player by the camera's picture.
#[test]
fn line_of_sight_is_answered_by_the_actors_and_the_camera() {
    let mut a = arena(Gear::default(), Vec3::new(300.0, 0.0, 0.0));
    let (npc, player) = (a.npc, a.rt.player());
    // What the next save would hold once the game has looked.
    let looked = |a: &mut Arena, viewer, target| {
        let mut save = a.rt.snapshot();
        save.sight.registrations = vec![SightRegistration {
            owner: sky_runtime::form_handle(npc),
            viewer,
            target,
            kind: SightKind::Changes,
            seen: None,
        }];
        a.rt.restore(&save);
        a.tick();
        a.rt.snapshot().sight.registrations[0].seen
    };
    assert_eq!(looked(&mut a, npc, player), Some(true), "facing");
    a.player = Vec3::new(600.0, 0.0, 0.0);
    assert_eq!(looked(&mut a, npc, player), Some(false), "behind its back");
    a.player = Vec3::ZERO;
    let mut eye = Eye {
        position: Vec3::new(0.0, 0.0, 120.0),
        forward: Vec3::X,
        fov_y: 1.0,
    };
    a.driver.look_from(eye);
    assert_eq!(looked(&mut a, player, npc), Some(true));
    eye.forward = -Vec3::X;
    a.driver.look_from(eye);
    assert_eq!(looked(&mut a, player, npc), Some(false), "turned away");
    a.driver.look_from(Eye {
        forward: Vec3::X,
        ..eye
    });
    a.rt.set_disabled(npc, true);
    assert_eq!(looked(&mut a, player, npc), Some(false), "disabled");
    a.rt.set_disabled(npc, false);
    // Nothing is said of one that is not loaded.
    a.driver.remove_actor(npc);
    assert_eq!(looked(&mut a, player, npc), None);
}

/// God mode: an arrow loosed stays in the quiver, and no load is too heavy.
#[test]
fn god_mode_keeps_the_arrows_and_the_load_is_light() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let me = a.rt.player();
    a.give(BOW, 1);
    a.equip(BOW).expect("carried");
    a.give(ARROW, 2);
    a.equip(ARROW).expect("carried");
    a.rt.set_actor_value(me, "carryweight", 0.01);
    assert!(a.rt.is_over_encumbered(me));
    a.rt.set_god(true);
    assert!(!a.rt.is_over_encumbered(me));
    a.tick();
    assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
    a.run(2.2, |_, _| false);
    let eye = Vec3::Z * 96.0;
    assert!(
        a.driver
            .combat
            .player_loose(&mut a.rt, eye, Vec3::X)
            .is_ok()
    );
    assert_eq!(a.rt.item_count(me, gear_id(ARROW)), 2);
}

/// The console's `strike` gives back only the health its brink took: a
/// wounded ghost stays wounded.
#[test]
fn a_strike_on_a_wounded_ghost_heals_nothing() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let (npc, me) = (a.npc, a.rt.player());
    a.rt.damage_actor_value(npc, "Health", 5.0);
    a.rt.set_ghost(npc, true);
    let left = a.av(npc, "Health");
    let sword = gear_id(SWORD);
    let Some(Form::Weapon(info)) = sky_world::actors::ActorRecords::form(&*a.world, sword) else {
        panic!("no sword");
    };
    let at = Vec3::new(100.0, 0.0, 60.0);
    let came = a.driver.combat.console_strike(
        &a.driver.ai,
        &mut a.rt,
        (me, a.player),
        (me, a.player),
        (npc, at),
        StrikeWith::Weapon(sword, info),
    );
    assert_eq!(came, Ok(HitOutcome::Damaged(left)));
    assert_eq!(a.av(npc, "Health"), left);
}

/// A spike wall's hit (`staggerAmount` 0.7) on the arena NPC.
fn trap_strikes(a: &mut Arena, damage: f32) -> Option<HitOutcome> {
    let hit = sky_runtime::traps::TrapHit {
        target: a.npc,
        trap: gear_id(SWORD),
        damage,
        pushback: 45.0,
        velocity: [100.0, 0.0, 0.0],
        stagger: 0.7,
    };
    a.driver.combat.trap_hit(&mut a.rt, &hit)
}

/// A trap staggers who it hurts, and not one it kills or puts down: the
/// bleedout would give way to the stagger.
#[test]
fn a_trap_staggers_the_hurt_and_not_those_it_fells() {
    for felled in [HitOutcome::BleedingOut, HitOutcome::Killed] {
        let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
        let (npc, player) = (a.npc, a.rt.player());
        a.rt.set_essential(npc, felled == HitOutcome::BleedingOut);
        a.driver.combat.start(npc, player);
        let phase = |a: &Arena| a.driver.combat.fighter(npc).expect("fighter").phase;
        a.tick();
        a.run(10.0, |a, _| {
            !matches!(phase(a), Phase::Calm | Phase::Drawing)
        });
        let hurt = trap_strikes(&mut a, 10.0);
        assert!(matches!(hurt, Some(HitOutcome::Damaged(_))), "{hurt:?}");
        assert_eq!(phase(&a), Phase::Staggered);
        a.run(10.0, |a, _| phase(a) != Phase::Staggered);
        assert_ne!(phase(&a), Phase::Staggered);
        assert_eq!(trap_strikes(&mut a, 1e6), Some(felled));
        assert_ne!(phase(&a), Phase::Staggered);
    }
}

/// What an object fires flies into whoever is in the way, and no one is
/// blamed for it: the one hit does not fight.
#[test]
fn a_shot_of_an_object_hurts_and_starts_no_fight() {
    let mut a = arena(Gear::default(), Vec3::new(100.0, 0.0, 0.0));
    let npc = a.npc;
    a.tick();
    let health = a.av(npc, "Health");
    a.driver.combat.trap_shot(sky_runtime::traps::ObjectShot {
        source: gear_id(SWORD),
        weapon: gear_id(SWORD),
        ammo: sky_world::actors::EquippedAmmo {
            form: gear_id(SWORD),
            info: Default::default(),
            projectile: None,
        },
        damage: 5.0,
        enchantment: None,
        from: [40.0, 0.0, 60.0],
        direction: [1.0, 0.0, 0.0],
    });
    a.run(1.0, |a, _| !a.driver.combat.arrows().is_empty());
    assert!(a.driver.combat.arrows().is_empty());
    let took = health - a.av(npc, "Health");
    assert!(took > 1.0 && took <= 5.0, "{took}");
    a.run(2.0, |_, _| false);
    assert_eq!(a.rt.combat_target(npc), None);
}

/// A trap that hurts the killer in a killmove does not break the pair.
#[test]
fn a_trap_does_not_break_a_killmove() {
    let mut a = arena(
        Gear {
            weapon: Some(weapon(&world(), SWORD)),
            ..Gear::default()
        },
        Vec3::new(100.0, 0.0, 0.0),
    );
    let player = a.rt.player();
    a.driver.set_idles(Arc::new(killmove_tree()));
    let health = a.av(player, "Health");
    a.rt.damage_actor_value(player, "Health", health - 1.0);
    a.driver.combat.start(a.npc, player);
    a.run(30.0, |a, _| !a.driver.combat.killmoves().is_empty());
    a.run(0.3, |_, _| false);
    let hurt = trap_strikes(&mut a, 10.0);
    assert!(matches!(hurt, Some(HitOutcome::Damaged(_))), "{hurt:?}");
    a.tick();
    assert_eq!(a.driver.combat.killmoves().len(), 1);
}

/// Swings at the npc a second apart, `n` times: the blow that turned it
/// on the player, if one did.
fn turning_blow(a: &mut Arena, n: u32) -> Option<u32> {
    let (npc, player) = (a.npc, a.rt.player());
    (1..=n).find(|_| {
        a.swing(false).expect("in reach");
        let turned = a.driver.combat.fighter(npc).and_then(|f| f.target) == Some(player);
        a.run(1.0, |_, _| false);
        turned
    })
}

/// [`turning_blow`] of an npc of `rank` with the player.
fn turns_at(rank: i32, in_fight: bool, n: u32) -> Option<u32> {
    let (mut a, other) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Health", 10_000.0);
    a.rt.set_relationship_rank(npc, player, rank);
    if in_fight {
        a.driver.combat.start(npc, other);
        a.tick();
    }
    turning_blow(&mut a, n)
}

/// CK wiki "Friendly Fire", by each group of ranks of "Relationship".
#[test]
fn friendly_fire_follows_the_relationship() {
    // Lover and ally: any number in a fight, three outside one.
    for rank in [4, 3] {
        assert_eq!(turns_at(rank, true, 6), None, "rank {rank}");
        assert_eq!(turns_at(rank, false, 6), Some(4), "rank {rank}");
    }
    // Confidant and friend: three in a fight, none outside one.
    for rank in [2, 1] {
        assert_eq!(turns_at(rank, true, 6), Some(4), "rank {rank}");
        assert_eq!(turns_at(rank, false, 6), Some(1), "rank {rank}");
    }
    // Neutral and enemy: none; a neutral one leaves its own fight too.
    for rank in [0, -1] {
        assert_eq!(turns_at(rank, false, 1), Some(1), "rank {rank}");
        assert_eq!(turns_at(rank, true, 1), Some(1), "rank {rank}");
    }
    assert_eq!(turns_at(-3, false, 1), Some(1));
}

#[test]
fn a_rank_a_script_changes_in_a_fight_counts_at_the_next_blow() {
    let (mut a, other) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Health", 10_000.0);
    a.rt.set_relationship_rank(npc, player, 1);
    a.driver.combat.start(npc, other);
    a.tick();
    for _ in 0..2 {
        a.swing(false).expect("in reach");
        a.run(1.0, |_, _| false);
    }
    assert_eq!(a.rt.forgives(npc, player), Some(true));
    a.rt.set_relationship_rank(npc, player, 0);
    a.swing(false).expect("in reach");
    assert_eq!(a.driver.combat.fighter(npc).unwrap().target, Some(player));
}

/// Whether the npc, of `assistance` and `rank` with `other`, joins it
/// against the player, who struck it.
fn helps_the_other(rank: i32, assistance: f32) -> bool {
    let (mut a, other) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Assistance", assistance);
    a.rt.set_actor_value(npc, "Aggression", 0.0);
    a.rt.set_relationship_rank(npc, other, rank);
    // No friend of the player (one base: set after).
    let third =
        a.rt.place_temporary(fx::gid(fx::INNKEEPER_BASE), a.npc)
            .expect("placed");
    assert_eq!(a.rt.regard(npc, third), a.rt.regard(npc, other));
    a.driver.combat.start(other, player);
    a.rt.note_assaulted(other);
    a.run(3.0, |a, _| a.rt.combat_target(npc).is_some());
    a.rt.combat_target(npc) == Some(player)
}

/// CK wiki "AI Data Tab": whom each `Assistance` helps.
#[test]
fn a_relationship_decides_whom_an_actor_helps() {
    for (rank, friends, allies) in [
        (4, true, true),
        (3, true, true),
        (2, true, false),
        (1, true, false),
        (0, false, false),
        (-1, false, false),
        (-3, false, false),
    ] {
        assert_eq!(helps_the_other(rank, 2.0), friends, "rank {rank}");
        assert_eq!(helps_the_other(rank, 1.0), allies, "rank {rank}");
        assert!(!helps_the_other(rank, 0.0), "rank {rank}");
    }
}

/// An enemy by relationship is attacked on sight by an aggressive actor, a
/// neutral one by a very aggressive one, a friend or an ally only by a
/// frenzied one.
#[test]
fn a_relationship_decides_whom_an_actor_attacks() {
    for (rank, aggression, attacks) in [
        (-4, 1.0, true),
        (-3, 1.0, true),
        (-2, 1.0, false),
        (-2, 2.0, true),
        (1, 2.0, false),
        (3, 2.0, false),
        (3, 3.0, true),
    ] {
        let (mut a, other) = with_teammate();
        let npc = a.npc;
        a.rt.set_player_teammate(npc, false);
        a.rt.set_actor_value(npc, "Aggression", aggression);
        a.rt.set_actor_value(npc, "Assistance", 0.0);
        a.rt.set_relationship_rank(npc, other, rank);
        let player = a.rt.player();
        // An ally of the player, whom nothing but frenzy attacks.
        a.rt.set_relationship_rank(npc, player, 3);
        // The same whichever of the two asks.
        assert_eq!(a.rt.regard(npc, other), a.rt.regard(other, npc));
        a.run(3.0, |a, _| a.rt.combat_target(npc).is_some());
        // A frenzied one takes the nearest: the player.
        let got = match aggression {
            3.0 => a.rt.combat_target(npc) == Some(player),
            _ => a.rt.combat_target(npc) == Some(other),
        };
        assert_eq!(got, attacks, "rank {rank}, aggression {aggression}");
    }
}

/// An enemy behind a wall is not attacked on sight (CK wiki "AI Data
/// Tab": "Will attack Enemies on sight"), one that nothing hides is.
#[test]
fn an_aggressive_actor_does_not_start_on_one_a_wall_hides() {
    for (wall, attacks) in [(true, false), (false, true)] {
        let (mut a, other) = with_teammate();
        let npc = a.npc;
        a.rt.set_player_teammate(npc, false);
        a.rt.set_actor_value(npc, "Aggression", 1.0);
        a.rt.set_relationship_rank(npc, other, -4);
        let player = a.rt.player();
        a.rt.set_relationship_rank(npc, player, 3);
        let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
        let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
        w.insert_box(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4000.0, 4000.0, 10.0));
        if wall {
            w.insert_box(Vec3::new(100.0, 75.0, 100.0), Vec3::new(200.0, 5.0, 100.0));
        }
        assert!(w.settle(std::time::Duration::from_secs(5)));
        a.collision = Some(w);
        a.run(3.0, |a, _| a.rt.combat_target(npc).is_some());
        assert_eq!(
            a.rt.combat_target(npc) == Some(other),
            attacks,
            "wall {wall}"
        );
    }
}

/// More hidden enemies than a frame has rays for take neither their seeker
/// off the one in sight behind them nor the rays of the others who look.
#[test]
fn hidden_enemies_do_not_use_up_the_rays_for_good() {
    let (mut a, hid) = with_teammate();
    let npc = a.npc;
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Aggression", 1.0);
    a.rt.set_relationship_rank(npc, a.rt.player(), 3);
    // Twelve behind a wall, each nearer than the one in sight (the
    // other of the fixture is behind it too).
    let base = fx::gid(fx::INNKEEPER_BASE);
    a.rt.set_relationship_rank(npc, hid, -4);
    let mut seen = None;
    for i in 0..12 {
        let who = a.rt.place_temporary(base, npc).expect("placed");
        if i == 0 {
            seen = Some(who);
        }
        a.rt.set_relationship_rank(npc, who, -4);
        let at = match i {
            0 => Vec3::new(100.0, -600.0, 0.0),
            _ => Vec3::new(100.0, 250.0 + i as f32, 0.0),
        };
        a.driver.add_actor(
            ActorSpec {
                reference: who,
                packages: Vec::new(),
                feet: at,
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
    }
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    w.insert_box(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4000.0, 4000.0, 10.0));
    w.insert_box(
        Vec3::new(100.0, 100.0, 100.0),
        Vec3::new(2000.0, 5.0, 100.0),
    );
    assert!(w.settle(std::time::Duration::from_secs(5)));
    a.collision = Some(w);
    a.run(10.0, |a, _| a.rt.combat_target(npc).is_some());
    assert_eq!(a.rt.combat_target(npc), seen);
}

/// The ranks are saved; the counted blows are not, and a load over a
/// running game drops them.
#[test]
fn a_load_keeps_the_ranks_and_drops_the_blows() {
    let (mut a, _) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Health", 10_000.0);
    a.rt.set_relationship_rank(npc, player, 3);
    let snap = a.rt.snapshot();
    for _ in 0..4 {
        a.swing(false).expect("in reach");
        a.run(1.0, |_, _| false);
    }
    assert_eq!(a.rt.forgives(npc, player), Some(false));
    let count = |a: &Arena| a.rt.with_queries(|q| q.friend_hits(npc));
    assert_eq!(count(&a), 4);
    a.rt.restore(&snap);
    assert_eq!(count(&a), 0);
    assert_eq!(a.rt.relationship_rank(npc, player), 3);
    assert_eq!(a.rt.forgives(npc, player), Some(true));
}

/// CK wiki "Friendly Fire": `GetFriendHit` never passes 1 where any number
/// is allowed, and `IgnoreFriendlyHits` is not needed there.
#[test]
fn an_allys_count_stays_at_one_in_a_fight() {
    let (mut a, other) = with_teammate();
    let npc = a.npc;
    a.rt.set_actor_value(npc, "Health", 10_000.0);
    let count = |a: &Arena| a.rt.with_queries(|q| q.friend_hits(npc));
    assert_eq!(turning_blow(&mut a, 2), None);
    assert_eq!(count(&a), 2, "before the fight");
    a.driver.combat.start(npc, other);
    a.tick();
    assert_eq!(count(&a), 1, "the same blows, in the fight");
    assert_eq!(turning_blow(&mut a, 6), None);
    assert_eq!(count(&a), 1);
}

/// The blows an ally took in a fight, however many, are one blow once the
/// fight is over: it takes two more and turns at the third.
#[test]
fn the_blows_of_a_fight_do_not_turn_an_ally_after_it() {
    for (teammate, rank) in [(true, 0), (false, 3)] {
        let (mut a, other) = with_teammate();
        let (npc, player) = (a.npc, a.rt.player());
        a.rt.set_player_teammate(npc, teammate);
        a.rt.set_relationship_rank(npc, player, rank);
        a.rt.set_actor_value(npc, "Health", 10_000.0);
        a.driver.combat.start(npc, other);
        a.tick();
        assert_eq!(turning_blow(&mut a, 5), None, "rank {rank}");
        a.rt.damage_actor_value(other, "health", 1.0e6);
        a.run(0.2, |_, _| false);
        assert_eq!(a.rt.combat_target(npc), None, "the fight is over");
        assert_eq!(turning_blow(&mut a, 6), Some(3), "rank {rank}");
    }
}

/// Blows on a teammate that lies bleeding out, its fight dropped, do not
/// add up against the player.
#[test]
fn blows_on_a_teammate_that_is_down_are_not_counted() {
    let (mut a, _) = with_teammate();
    let npc = a.npc;
    assert!(a.rt.set_essential(npc, true));
    // It gains less between two blows than a blow takes.
    a.rt.set_actor_value(npc, "Health", 50.0);
    a.rt.damage_actor_value(npc, "health", 1.0e6);
    for _ in 0..4 {
        let blow = a.swing(false).expect("in reach");
        assert_eq!(blow.outcome, HitOutcome::BleedingOut);
        a.run(0.6, |_, _| false);
    }
    assert_eq!(a.rt.with_queries(|q| q.friend_hits(npc)), 0);
}

/// A blow of the player on its own summon does not turn it from its foe.
#[test]
fn a_summon_keeps_its_foe_when_its_caster_strikes_it() {
    let (mut a, other) = with_teammate();
    let (npc, player) = (a.npc, a.rt.player());
    a.rt.set_player_teammate(npc, false);
    a.rt.set_actor_value(npc, "Health", 10_000.0);
    a.driver.combat.summoned(npc, player, 600.0);
    a.driver.combat.start(npc, other);
    a.tick();
    a.swing(false).expect("in reach");
    assert_eq!(a.driver.combat.fighter(npc).unwrap().target, Some(other));
}

/// The innkeeper a sword's length from the player, fighting it by moves:
/// circling or falling back after each swing.
fn moving_fighter(circle: f32, fallback: f32, body: impl Fn(&mut sky_physics::Movement)) -> Arena {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut capsule = PlayerConfig::default();
    body(&mut capsule.movement);
    let mut a = arena_of(gear, Vec3::new(100.0, 0.0, 0.0), Vec::new(), capsule);
    let mut t = Tactics::of(Some(&Default::default()));
    (t.circle, t.fallback, t.flank, t.stalk_time) = (circle, fallback, None, 0.0);
    (t.block_chance, t.avoid_threat) = (0.0, 0.0);
    t.attack_pause = (2.0, 2.0);
    // Its power attacks stagger the player: that cuts no pause short here.
    t.attack_staggered = 0.0;
    a.driver.combat.set_tactics(a.npc, t);
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 100_000.0);
    a.driver.combat.start(a.npc, player);
    a
}

/// How far the fighter's heading is from the player, radians.
fn off_the_foe(a: &Arena) -> f32 {
    let x = a.driver.ai.actor(a.npc).expect("actor");
    let to = a.player - x.feet();
    let d = to.y.atan2(to.x) - x.yaw();
    (d + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Runs `a` for 30 seconds: the frames it spent moving about its foe, the
/// worst angle off the foe in them, and how far it went in them.
fn watch_moves(a: &mut Arena) -> (usize, f32, f32) {
    let (mut frames, mut worst, mut went) = (0, 0.0f32, 0.0);
    let mut last = None;
    a.run(30.0, |a, _| {
        let moving = a
            .driver
            .combat
            .fighter(a.npc)
            .is_some_and(|f| f.maneuver().is_some() && f.phase == Phase::Ready);
        let at = a.driver.ai.actor(a.npc).expect("actor").feet();
        if moving {
            frames += 1;
            // The arena has no capsules: nearer than two of them, the
            // foe goes round it faster than any body turns.
            if at.distance(a.player) > 2.0 * PlayerConfig::default().radius {
                worst = worst.max(off_the_foe(a).abs());
            }
            went += last.map_or(0.0, |l: Vec3| l.distance(at));
        }
        last = moving.then_some(at);
        false
    });
    (frames, worst, went)
}

/// Issue #525: between two swings a fighter circles and backs off facing
/// its foe.
#[test]
fn a_fighter_circles_and_backs_off_facing_its_foe() {
    for (circle, fallback) in [(1.0, 0.0), (0.0, 1.0)] {
        let mut a = moving_fighter(circle, fallback, |_| {});
        let (frames, worst, went) = watch_moves(&mut a);
        assert!(frames > 100 && went > 100.0, "{circle}: {frames} {went}");
        assert!(
            worst < 30f32.to_radians(),
            "{circle}: {}",
            worst.to_degrees()
        );
    }
}

/// A wolf's movement type has no sideways speed: it stands facing its foe
/// where another would circle.
#[test]
fn a_fighter_without_a_side_speed_stands_where_it_would_circle() {
    let mut a = moving_fighter(1.0, 0.0, |m| (m.run.left, m.run.right) = (0.0, 0.0));
    let (frames, worst, went) = watch_moves(&mut a);
    assert!(frames > 100, "{frames}");
    assert!(went < 2.0, "{went}");
    assert!(worst < 30f32.to_radians(), "{}", worst.to_degrees());
}

/// A move that gets nowhere (no speed backwards here, a wall in the game)
/// ends after half a second.
#[test]
fn a_blocked_move_ends_after_half_a_second() {
    let mut a = moving_fighter(0.0, 1.0, |m| m.run.back = 0.0);
    let mut held = 0;
    let mut longest = 0;
    a.run(30.0, |a, _| {
        let f = a.driver.combat.fighter(a.npc);
        let moving = f.is_some_and(|f| f.maneuver().is_some() && f.phase == Phase::Ready);
        held = if moving { held + 1 } else { 0 };
        longest = longest.max(held);
        false
    });
    let seconds = longest as f32 * DT;
    assert!(seconds > 0.3 && seconds < 0.7, "{seconds}");
}

/// Issue #525: with an ally on the same foe it flanks, facing the foe too.
#[test]
fn a_fighter_flanks_facing_its_foe() {
    let mut a = moving_fighter(0.0, 0.0, |_| {});
    let mut t = Tactics::of(Some(&Default::default()));
    (t.circle, t.fallback, t.flank) = (0.0, 0.0, Some(1.5));
    (t.stalk_time, t.block_chance, t.avoid_threat) = (0.0, 0.0, 0.0);
    (t.attack_pause, t.group_pause) = ((2.0, 2.0), (2.0, 2.0));
    a.driver.combat.set_tactics(a.npc, t);
    let ally = fx::gid(fx::INN_PATRON);
    a.driver.add_actor(
        ActorSpec {
            reference: ally,
            packages: Vec::new(),
            feet: Vec3::new(-100.0, 0.0, 0.0),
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
    a.rt.set_actor_value(ally, "Health", 500.0);
    a.driver.combat.start(ally, a.rt.player());
    let (frames, worst, went) = watch_moves(&mut a);
    assert!(frames > 30 && went > 50.0, "{frames} {went}");
    // At NPC_Default_MT's 180 degrees a second it lags a little behind a
    // foe it runs close past.
    assert!(worst < 60f32.to_radians(), "{}", worst.to_degrees());
}

/// Turning about to set off on a move is no stall: a slow turner keeps
/// it, though the turn takes longer than the half second.
#[test]
fn a_slow_turner_keeps_its_move_while_it_turns_to_it() {
    let mut a = moving_fighter(1.0, 0.0, |m| {
        let rate = 30f32.to_radians();
        m.turn = sky_physics::TurnRates {
            standing_walk: rate,
            standing_run: rate,
            moving_run: rate,
        };
    });
    let moving = |a: &Arena| {
        let f = a.driver.combat.fighter(a.npc).expect("fighter");
        f.maneuver().is_some() && f.phase == Phase::Ready
    };
    a.run(20.0, |a, _| moving(a));
    assert!(moving(&a));
    // The foe far off behind it, where it faces the way it goes: the way
    // round it lies behind too.
    let at = a.driver.ai.actor(a.npc).expect("actor").feet();
    a.player = at + Vec3::new(700.0, 0.0, 0.0);
    a.run(1.0, |_, _| false);
    assert!(moving(&a));
}

/// [`arena`] with the other as long as an animal: a hull reaching 150
/// ahead and behind, on a floor.
fn long_arena(gear: Gear, at: Vec3) -> Arena {
    hull_arena(gear, at, 150.0)
}

/// [`long_arena`] with the hull reaching `length` ahead and behind.
fn hull_arena(gear: Gear, at: Vec3, length: f32) -> Arena {
    let mut a = arena(gear, at);
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    w.insert_box(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4000.0, 4000.0, 10.0));
    assert!(w.settle(std::time::Duration::from_secs(5)));
    w.set_actor(a.npc.0, at, 22.0, 128.0);
    let (centre, half) = (Vec3::new(0.0, 0.0, 64.0), Vec3::new(22.0, length, 64.0));
    let hull = sky_physics::Hull::lying(centre, half).map(Arc::new);
    // Facing the player, as the actor is.
    w.set_actor_hull(a.npc.0, hull, std::f32::consts::PI);
    a.collision = Some(w);
    a
}

#[test]
fn the_players_blow_reaches_an_animals_head_and_not_only_its_middle() {
    // Its middle 260 away, past a sword's 141 and its own 22; its head
    // 110 away.
    let at = Vec3::new(260.0, 0.0, 0.0);
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut plain = arena(gear.clone(), at);
    let mut long = long_arena(gear, at);
    for a in [&mut plain, &mut long] {
        a.give(SWORD, 1);
        a.equip(SWORD).expect("carried");
    }
    assert!(plain.swing(false).is_none(), "out of reach");
    assert!(
        long.driver
            .ai
            .actor(long.npc)
            .expect("npc")
            .hull()
            .is_some()
    );
    assert!(long.swing(false).is_some(), "its head is in reach");
}

#[test]
fn an_animal_bites_from_where_its_head_is() {
    let w = world();
    let gear = Gear {
        weapon: Some(weapon(&w, SWORD)),
        ..Gear::default()
    };
    let mut a = long_arena(gear, Vec3::new(260.0, 0.0, 0.0));
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 10_000.0);
    a.driver.combat.start(a.npc, player);
    let blows = a.run(20.0, |_, b| !b.is_empty());
    assert!(!blows.is_empty(), "it never reached the player");
    let feet = a.driver.ai.actor(a.npc).expect("npc").feet();
    assert!(feet.truncate().length() > 200.0, "walked into it: {feet}");
}

/// The bolt lands on the head, 300 from the middle: the blast (200 wide)
/// is measured to the hide, not to the feet.
#[test]
fn a_blast_on_an_animals_head_reaches_it() {
    let at = Vec3::new(1200.0, 0.0, 0.0);
    let lost = [BOLT, BURSTING_BOLT].map(|bolt| {
        let mut a = hull_arena(Gear::default(), at, 300.0);
        a.give(CROSSBOW, 1);
        a.give(bolt, 1);
        a.equip(CROSSBOW).expect("carried");
        a.equip(bolt).expect("carried");
        a.tick();
        let before = a.av(a.npc, "Health");
        assert_eq!(a.driver.combat.player_draw(&a.rt), Ok(()));
        a.run(5.0, |_, _| false);
        let eye = Vec3::Z * 96.0;
        // At the height of the body, at the head end.
        let aim = (Vec3::new(900.0, 0.0, 80.0) - eye).normalize();
        a.driver
            .combat
            .player_loose(&mut a.rt, eye, aim)
            .expect("a shot");
        a.run(1.0, |_, _| false);
        before - a.av(a.npc, "Health")
    });
    assert!(lost[0] > 0.0, "the bolt missed: {lost:?}");
    close(lost[1] - lost[0], 40.0);
}
