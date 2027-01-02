//! Perks in a fight, detection and sneaking, sneak attacks, and crime:
//! assault, murder, witnesses and the guards. Synthetic records
//! ([`sky_world::perk_fixture`]).

use std::sync::Arc;
use std::time::Duration;

use glam::{Vec2, Vec3};
use sky_ai::{ActorSpec, AiConfig, GameTime};
use sky_esp::testutil::{group, record, sub, zstr};
use sky_game::ai::{AiDriver, AiFrame};
use sky_game::boot::GameLog;
use sky_game::combat::{
    ARREST_EVERY, Blow, BlowKind, CombatConfig, Gear, LOSE_SIGHT_TIME, LOST_AFTER,
    PLAYER_DAMAGE_SKILL, armor_reduction, weapon_damage,
};
use sky_game::crime::{ARREST_WAIT, Law, LawEvent};
use sky_game::inventory::equip;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::ambient::Mood;
use sky_runtime::crime::{Bounty, CrimeEvent, CrimeKind};
use sky_world::World;
use sky_world::actors::{ActorRecords, EquippedWeapon, Form, WornArmor};
use sky_world::perk_fixture as px;
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const DT: f32 = 1.0 / 60.0;
const PI: f32 = std::f32::consts::PI;

/// A form of `Perks.esp`, the second plugin.
fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

/// The base of a beast: an `NPC_` of `Beasts.esp` whose race has not
/// `ActorTypeNPC`.
const BEAST: u32 = 0x800;
/// Bases of `Beasts.esp` off the stealth meter, by their own flag and by
/// their template's.
const SHY: u32 = 0x802;
const HEIR: u32 = 0x803;

fn beast_plugin() -> Vec<u8> {
    let mut f = sky_esp::testutil::tes4(0, 0, &[], None);
    let body = [
        sub(b"EDID", &zstr("Deer")),
        sub(b"RNAM", &0x801_u32.to_le_bytes()),
    ]
    .concat();
    // One that doesn't affect the stealth meter (`ACBS` 0x40), and one
    // that has the flag from its template's base data (template flag
    // 0x80).
    let acbs = |flags: u32, template: u16| {
        let mut b = [0; 24];
        b[..4].copy_from_slice(&flags.to_le_bytes());
        b[18..20].copy_from_slice(&template.to_le_bytes());
        sub(b"ACBS", &b)
    };
    let shy = [
        sub(b"EDID", &zstr("Shy")),
        acbs(0x40, 0),
        sub(b"RNAM", &0x801_u32.to_le_bytes()),
    ]
    .concat();
    let heir = [
        sub(b"EDID", &zstr("Heir")),
        acbs(0, 0x80),
        sub(b"TPLT", &SHY.to_le_bytes()),
        sub(b"RNAM", &0x801_u32.to_le_bytes()),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, BEAST, &body),
        record(b"NPC_", 0, SHY, &shy),
        record(b"NPC_", 0, HEIR, &heir),
    ]
    .concat();
    f.extend(group(*b"NPC_", 0, &npcs));
    f
}

struct Arena {
    world: Arc<World<'static>>,
    rt: Runtime,
    driver: AiDriver,
    collision: Option<CollisionWorld>,
    player: Vec3,
    npc: GlobalFormId,
    hour: f64,
}

/// The innkeeper at `at` facing `yaw`, the player at the origin facing
/// +x. Nobody is aggressive.
fn arena(at: Vec3, yaw: f32) -> Arena {
    let world = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Perks.esp", px::perk_plugin()),
        ("Beasts.esp", beast_plugin()),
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
            packages: Vec::new(),
            feet: at,
            yaw,
            editor_cell: Some(fx::gid(fx::INN)),
            cell: Some(fx::gid(fx::INN)),
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        },
        1.0,
        None,
        Gear::default(),
    );
    for (name, v) in [
        ("Health", 500.0),
        ("Stamina", 100.0),
        ("Sneak", 15.0),
        ("Confidence", 4.0),
    ] {
        rt.set_actor_value(npc, name, v);
    }
    let player = rt.player();
    for (name, v) in [
        ("Health", 10_000.0),
        ("OneHanded", 20.0),
        ("Block", 40.0),
        ("Sneak", 15.0),
    ] {
        rt.set_actor_value(player, name, v);
    }
    Arena {
        world,
        rt,
        driver,
        collision: None,
        player: Vec3::ZERO,
        npc,
        hour: 12.0,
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

    fn run(&mut self, seconds: f32) -> Vec<Blow> {
        let mut blows = Vec::new();
        for _ in 0..(seconds / DT).round() as usize {
            self.tick();
            blows.extend(self.driver.combat.take_blows());
        }
        blows
    }

    fn give_and_equip(&mut self, item: u32) {
        let p = self.rt.player();
        assert_eq!(self.rt.add_item(p, id(item), 1), 1);
        equip(&*self.world, &mut self.rt, p, id(item)).expect("equips");
        self.tick();
    }

    fn swing(&mut self) -> Option<Blow> {
        let b = self
            .driver
            .player_attack(&mut self.rt, self.player, 0.0, false);
        self.driver.combat.take_blows();
        b
    }

    fn sneak(&mut self, light: f32) {
        self.driver.combat.player.light = Some(light);
        assert!(self.driver.combat.player_sneak(&self.rt, true));
    }

    fn fights_player(&self) -> bool {
        self.driver
            .combat
            .fighter(self.npc)
            .is_some_and(|f| f.target == Some(self.rt.player()))
    }

    fn detected(&self) -> bool {
        self.rt.detects(self.npc, self.rt.player())
    }

    fn perk(&mut self, who: GlobalFormId, perk: u32) {
        assert!(self.rt.add_perk(who, id(perk)));
    }
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} != {b}");
}

// ------------------------------------------------------------ detection

#[test]
fn one_in_plain_view_is_noticed_and_one_behind_a_back_is_not() {
    // Very aggressive: it attacks neutrals it notices.
    let mut a = arena(Vec3::new(600.0, 0.0, 0.0), PI);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.run(2.5);
    assert!(a.detected() && a.fights_player());
    assert_eq!(a.driver.combat.stealth_meter(), 1.0);
    assert!(a.driver.combat.player_detected());
    assert_eq!(a.driver.combat.witnesses(&a.rt), vec![a.npc]);

    // Its back turned, the player standing still: nothing to notice.
    let mut a = arena(Vec3::new(600.0, 0.0, 0.0), 0.0);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.run(3.0);
    assert!(!a.detected() && !a.fights_player());
    assert_eq!(a.driver.combat.stealth_meter(), 0.0);
    assert!(a.driver.combat.witnesses(&a.rt).is_empty());
    // Running up behind it is heard.
    for _ in 0..120 {
        a.player.x = (a.player.x + 300.0 * DT).min(450.0);
        a.tick();
    }
    assert!(a.detected() && a.fights_player());
}

#[test]
fn sneaking_hides_in_the_dark_and_light_gives_it_away() {
    let mut a = arena(Vec3::new(400.0, 0.0, 0.0), PI);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.sneak(0.0);
    a.run(3.0);
    assert!(!a.detected() && !a.fights_player());
    assert!(a.rt.is_sneaking(a.rt.player()));
    let dark = a.driver.combat.stealth_meter();
    assert!(dark > 0.0 && dark < 1.0, "{dark}");
    // The same place lit.
    a.driver.combat.player.light = Some(100.0);
    a.run(1.5);
    assert!(a.detected() && a.fights_player());
    assert_eq!(a.driver.combat.stealth_meter(), 1.0);
    // Hidden again for long enough, it gives up.
    a.player = Vec3::new(-1500.0, 0.0, 0.0);
    a.driver.combat.player.light = Some(0.0);
    a.rt.set_actor_value(a.npc, "SpeedMult", 0.0);
    let mut lost = false;
    for _ in 0..((LOSE_SIGHT_TIME + 5.0) / DT) as usize {
        // It never gets near: the player keeps its distance.
        a.player.x -= 400.0 * DT;
        a.tick();
        if !a.fights_player() {
            lost = true;
            break;
        }
    }
    assert!(lost, "it gives up on one it cannot find");
    // The Stealth perk is 20 points of skill: seen later.
    let mut a = arena(Vec3::new(400.0, 0.0, 0.0), PI);
    a.sneak(30.0);
    a.run(1.5);
    let plain = a.driver.combat.fighter(a.npc).expect("fighter").level;
    let p = a.rt.player();
    a.perk(p, px::STEALTH);
    a.run(1.5);
    let perked = a.driver.combat.fighter(a.npc).expect("fighter").level;
    close(plain - perked, 10.0);
}

/// A world whose ground is flat but for a ridge across the line from the
/// player to whoever stands at +x.
fn ridge() -> CollisionWorld {
    ground(true)
}

/// Flat ground around the origin, with the ridge when asked.
fn ground(ridge: bool) -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: not found")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    let mut heights = vec![0.0f32; 33 * 33];
    for row in 0..33 {
        if ridge {
            heights[row * 33 + 12] = 600.0;
        }
    }
    w.add_terrain(1, Vec2::new(-1024.0, -2048.0), heights, [false; 4]);
    assert!(w.settle(Duration::from_secs(5)));
    w
}

#[test]
fn a_wall_between_them_hides_the_player() {
    // Off the lines of the ground's grid.
    let at = Vec3::new(1000.0, 40.0, 0.0);
    let here = Vec3::new(0.0, 25.0, 0.0);
    // The ridge stands at x = 512: between the two.
    let w = ridge();
    assert!(
        w.world_ray(here + Vec3::Z * 100.0, Vec3::X, 1000.0)
            .is_some()
    );
    let mut a = arena(at, PI);
    a.player = here;
    a.collision = Some(w);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.rt.set_actor_value(a.npc, "SpeedMult", 0.0);
    a.run(3.0);
    assert!(!a.detected() && !a.fights_player());
    // Without the wall it sees as far.
    let mut a = arena(at, PI);
    a.player = here;
    a.collision = Some(ground(false));
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.run(3.0);
    assert!(a.detected() && a.fights_player());
}

/// An archer whose shot a wall would stop does not loose: it comes
/// closer instead (#127).
#[test]
fn an_archer_does_not_shoot_at_a_wall() {
    use sky_world::actors::{AmmoInfo, EquippedAmmo, EquippedWeapon};
    let at = Vec3::new(1000.0, 40.0, 0.0);
    let here = Vec3::new(0.0, 25.0, 0.0);
    let shots = |wall: bool| {
        let mut a = arena(at, PI);
        a.player = here;
        a.collision = Some(ground(wall));
        let bow = match a.world.form(id(px::BOW)) {
            Some(Form::Weapon(info)) => EquippedWeapon {
                form: id(px::BOW),
                info,
            },
            other => panic!("{other:?}"),
        };
        a.driver.combat.set_gear(
            a.npc,
            Gear {
                ranged: Some(bow),
                ammo: Some(EquippedAmmo {
                    form: id(0x1BF0),
                    info: AmmoInfo {
                        damage: 8.0,
                        ..AmmoInfo::default()
                    },
                    projectile: None,
                }),
                ..Gear::default()
            },
        );
        a.rt.set_actor_value(a.npc, "SpeedMult", 0.0);
        let p = a.rt.player();
        a.driver.combat.start(a.npc, p);
        let mut loosed = 0;
        for _ in 0..(8.0 / DT) as usize {
            a.tick();
            loosed = loosed.max(a.driver.combat.arrows().len());
        }
        loosed
    };
    assert!(shots(false) > 0, "a clear line: it shoots");
    assert_eq!(shots(true), 0, "a wall in the way: it does not");
}

#[test]
fn the_players_sneak_counts_for_less_than_its_skill() {
    let mut a = arena(Vec3::new(400.0, 0.0, 0.0), 0.0);
    let p = a.rt.player();
    a.sneak(0.0);
    // `fPlayerDetectionSneakBase` 10 + `Mult` 0.4 x Sneak.
    for (sneak, counts) in [(15.0, 16.0), (100.0, 50.0)] {
        a.rt.set_actor_value(p, "Sneak", sneak);
        a.run(0.5);
        close(a.driver.combat.sneaker().skill, counts);
    }
}

#[test]
fn a_load_order_sets_the_skill_settings_of_damage_and_sneak() {
    let gmst = |id: u32, edid: &str, v: f32| {
        let mut b = sub(b"EDID", &zstr(edid));
        b.extend(sub(b"DATA", &v.to_le_bytes()));
        record(b"GMST", 0, id, &b)
    };
    let mut f = sky_esp::testutil::tes4(1, 8, &[], None);
    f.extend(group(
        *b"GMST",
        0,
        &[
            gmst(0x800, "fDamageSkillMin", 2.0),
            gmst(0x801, "fDamageSkillMax", 5.0),
            gmst(0x802, "fDamagePCSkillMin", 0.5),
            gmst(0x803, "fDamagePCSkillMax", f32::NAN),
            gmst(0x804, "fPlayerDetectionSneakBase", 3.0),
            gmst(0x805, "fPlayerDetectionSneakMult", 0.5),
        ]
        .concat(),
    ));
    let world = world_of(vec![("Skyrim.esm", f)]).expect("world");
    let c = CombatConfig::from_world(&world);
    assert_eq!(c.damage_range(false), (2.0, 5.0));
    // What is not a number keeps the default.
    assert_eq!(c.damage_range(true), (0.5, 1.5));
    assert_eq!(c.detection.player_sneak, (3.0, 0.5));
}

// --------------------------------------------------------- sneak attacks

#[test]
fn a_sneak_attack_multiplies_by_weapon_and_perks() {
    // Behind its back, in the dark.
    let near = Vec3::new(70.0, 0.0, 0.0);
    let mut a = arena(near, 0.0);
    let p = a.rt.player();
    a.give_and_equip(px::SWORD);
    a.sneak(0.0);
    a.run(1.5);
    assert!(!a.detected());
    let raw = weapon_damage(7.0, 20.0, false, PLAYER_DAMAGE_SKILL);
    let b = a.swing().expect("in reach");
    assert_eq!(b.sneak, 3.0);
    close(b.raw, raw);
    close(b.damage, raw * 3.0);
    // It fights back now: the next hit is an ordinary one.
    assert!(a.fights_player());
    let b = a.swing().expect("in reach");
    assert_eq!(b.sneak, 1.0);
    close(b.damage, raw);

    // Backstab doubles it; standing is no sneak attack.
    let mut a = arena(near, 0.0);
    a.give_and_equip(px::SWORD);
    a.perk(p, px::BACKSTAB);
    a.run(1.5);
    // Standing at arm's length, even behind its back, is noticed.
    assert!(a.detected(), "upright at point blank");
    let b = a.swing().expect("in reach");
    assert_eq!(b.sneak, 1.0);
    let mut a = arena(near, 0.0);
    a.give_and_equip(px::SWORD);
    a.perk(p, px::BACKSTAB);
    a.sneak(0.0);
    a.run(1.5);
    assert_eq!(a.swing().expect("in reach").sneak, 6.0);

    // Assassin's Blade: fifteen times with a dagger.
    let mut a = arena(near, 0.0);
    a.give_and_equip(px::DAGGER);
    a.perk(p, px::BACKSTAB);
    a.perk(p, px::ASSASSINS_BLADE);
    a.sneak(0.0);
    a.run(1.5);
    let b = a.swing().expect("in reach");
    assert_eq!(b.sneak, 15.0);
    close(
        b.damage,
        weapon_damage(4.0, 20.0, false, PLAYER_DAMAGE_SKILL) * 15.0,
    );

    // Fists: twice. One that has seen the player takes a plain hit.
    let mut a = arena(near, 0.0);
    a.sneak(0.0);
    a.run(1.5);
    assert_eq!(a.swing().expect("in reach").sneak, 2.0);
    let mut a = arena(near, PI);
    a.sneak(100.0);
    a.run(1.5);
    assert!(a.detected());
    assert_eq!(a.swing().expect("in reach").sneak, 1.0);

    // The left hand's dagger is a weapon, not a fist.
    let mut a = arena(near, 0.0);
    let held = |item| match a.world.form(id(item)) {
        Some(Form::Weapon(info)) => EquippedWeapon {
            form: id(item),
            info,
        },
        other => panic!("{other:?}"),
    };
    let gear = Gear {
        weapon: Some(held(px::SWORD)),
        left: Some(held(px::DAGGER)),
        ..Gear::default()
    };
    a.sneak(0.0);
    a.run(1.5);
    a.driver.combat.set_gear(p, gear);
    a.driver.player_swing(
        &mut a.rt,
        (a.player, 0.0),
        sky_game::combat::Swing::Left,
        false,
        None,
    );
    let blows = a.driver.combat.take_blows();
    assert_eq!(blows.first().map(|b| b.sneak), Some(3.0));
}

// ----------------------------------------------------------------- perks

#[test]
fn perks_change_the_damage_dealt_and_taken() {
    let near = Vec3::new(70.0, 0.0, 0.0);
    let mut a = arena(near, PI);
    let p = a.rt.player();
    a.give_and_equip(px::SWORD);
    let raw = weapon_damage(7.0, 20.0, false, PLAYER_DAMAGE_SKILL);
    close(a.swing().expect("in reach").raw, raw);
    // Armsman: 20% more with a sword, not with fists.
    a.perk(p, px::ARMSMAN);
    let b = a.swing().expect("in reach");
    close(b.raw, raw * 1.2);
    close(b.damage, raw * 1.2);
    assert_eq!(b.kind, BlowKind::Melee);

    // Juggernaut on the one hit: its heavy cuirass is rated 20% higher.
    let cuirass = |world: &World<'_>, item: u32| match world.form(id(item)) {
        Some(Form::Armor(i)) => WornArmor {
            rating: i.rating,
            armor_type: i.armor_type,
            slots: i.slots,
            weight: i.weight,
            form: i.form,
        },
        other => panic!("{other:?}"),
    };
    let worn = |a: &mut Arena, item: u32| {
        let piece = cuirass(&a.world, item);
        assert_eq!(piece.form, Some(id(item)));
        a.driver.combat.set_gear(
            a.npc,
            Gear {
                armor: vec![piece],
                ..Gear::default()
            },
        );
    };
    let mut a = arena(near, PI);
    a.rt.set_actor_value(a.npc, "HeavyArmor", 0.0);
    a.rt.set_actor_value(a.npc, "LightArmor", 0.0);
    let fist = a.rt.actor_value(p, "UnarmedDamage").unwrap_or(0.0);
    a.rt.set_actor_value(p, "UnarmedDamage", fist.max(10.0));
    let fist = weapon_damage(fist.max(10.0), 0.0, false, PLAYER_DAMAGE_SKILL);
    worn(&mut a, px::HEAVY_CUIRASS);
    let plain = a.swing().expect("in reach").damage;
    close(plain, fist * (1.0 - armor_reduction(40.0, 1)));
    let npc = a.npc;
    a.perk(npc, px::JUGGERNAUT);
    let perked = a.swing().expect("in reach").damage;
    close(perked, fist * (1.0 - armor_reduction(48.0, 1)));
    // Not for light armor.
    worn(&mut a, px::LIGHT_CUIRASS);
    close(a.swing().expect("in reach").damage, plain);
}

#[test]
fn shield_wall_raises_what_a_block_stops() {
    let hit = |perk: bool| {
        let mut a = arena(Vec3::new(70.0, 0.0, 0.0), PI);
        let p = a.rt.player();
        a.give_and_equip(px::SWORD);
        if perk {
            a.perk(p, px::SHIELD_WALL);
        }
        assert!(a.driver.combat.player_block(&a.rt, true));
        a.driver.combat.start(a.npc, p);
        a.rt.set_actor_value(a.npc, "UnarmedDamage", 20.0);
        let blows = a.run(8.0);
        let b = blows
            .iter()
            .find(|b| b.target == p && b.blocked && !b.power)
            .copied()
            .expect("a blocked hit");
        b.damage / b.raw
    };
    let (plain, perked) = (hit(false), hit(true));
    // What gets through: 1 - share, and 1 - 1.1 x share.
    let share = 1.0 - plain;
    assert!(share > 0.2, "{share}");
    close(1.0 - perked, share * 1.1);
}

// ----------------------------------------------------------------- crime

/// The innkeeper is of the crime faction and sees the player.
fn town(yaw: f32) -> (Arena, GlobalFormId) {
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), yaw);
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    a.run(1.5);
    (a, faction)
}

fn bounty(violent: u32, nonviolent: u32) -> Bounty {
    Bounty {
        violent,
        nonviolent,
    }
}

#[test]
fn hitting_a_citizen_who_sees_it_is_an_assault_once() {
    let (mut a, faction) = town(PI);
    assert!(a.detected());
    let b = a.swing().expect("in reach");
    assert!(matches!(b.outcome, HitOutcome::Damaged(_)));
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
    assert!(a.rt.was_assaulted(a.npc));
    assert_eq!(
        a.rt.take_crime_events(),
        vec![CrimeEvent::Committed {
            kind: CrimeKind::Assault,
            faction,
            gold: 40,
            victim: Some(a.npc),
        }]
    );
    // It fights back; hitting it again adds nothing.
    assert!(a.fights_player());
    a.swing().expect("in reach");
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
}

#[test]
fn an_unseen_crime_is_none_and_killing_the_only_witness_clears_it() {
    // Behind its back, sneaking in the dark: nobody saw the blow.
    let (mut a, faction) = {
        let mut a = arena(Vec3::new(70.0, 0.0, 0.0), 0.0);
        let faction = id(px::CRIME_FACTION);
        a.rt.set_crime_faction(a.npc, Some(faction));
        a.sneak(0.0);
        a.run(1.5);
        (a, faction)
    };
    assert!(!a.detected());
    a.swing().expect("in reach");
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));

    // Seen: an assault; then it dies, and with it the only witness.
    let (mut a, faction) = town(PI);
    a.rt.set_actor_value(a.npc, "Health", 30.0);
    let p = a.rt.player();
    a.rt.set_actor_value(p, "UnarmedDamage", 20.0);
    a.swing().expect("in reach");
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
    let mut killed = false;
    for _ in 0..10 {
        if a.swing().is_some_and(|b| b.outcome == HitOutcome::Killed) {
            killed = true;
            break;
        }
    }
    assert!(killed);
    // A murder nobody else saw adds nothing, and the assault's witness
    // is dead.
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
}

#[test]
fn defending_oneself_is_no_crime() {
    let (mut a, faction) = town(PI);
    let p = a.rt.player();
    // It attacks first.
    a.driver.combat.start(a.npc, p);
    a.run(0.5);
    assert!(a.fights_player());
    a.swing().expect("in reach");
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
    assert!(!a.rt.was_assaulted(a.npc));
}

#[test]
fn a_guard_comes_to_arrest_and_fights_one_who_resists() {
    // Near enough to come straight (there is no navmesh here).
    let mut a = arena(Vec3::new(450.0, 0.0, 0.0), PI);
    // Ground to run on.
    a.collision = Some(ground(false));
    let faction = id(px::CRIME_FACTION);
    let p = a.rt.player();
    a.rt.set_crime_faction(a.npc, Some(faction));
    assert!(a.rt.add_to_faction(a.npc, id(px::GUARD_FACTION)));
    // No bounty: it stays where it is.
    a.run(2.0);
    assert!(a.driver.combat.take_arrests().is_empty());
    let start = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(start.distance(Vec3::new(450.0, 0.0, 0.0)) < 5.0, "{start}");
    // A bounty: it runs up and asks, once in a while.
    assert!(a.rt.mod_crime_gold(faction, 40, true));
    let mut asked = Vec::new();
    for _ in 0..(8.0 / DT) as usize {
        a.tick();
        asked.extend(a.driver.combat.take_arrests());
    }
    assert_eq!(asked, vec![(a.npc, faction)]);
    let feet = a.driver.ai.actor(a.npc).expect("actor").feet();
    assert!(feet.distance(a.player) < 200.0, "{feet}");
    assert!(!a.fights_player());
    // Resisting: the guard attacks.
    a.rt.resist_arrest(a.npc);
    a.run(2.5);
    assert!(a.fights_player());
    // Hitting it back is no new crime (it fights the player).
    let before = a.rt.crime_gold(faction);
    a.player = a.driver.ai.actor(a.npc).expect("actor").feet() - Vec3::X * 60.0;
    a.driver
        .player_attack(&mut a.rt, a.player, 0.0, false)
        .expect("in reach");
    assert_eq!(a.rt.crime_gold(faction), before);
    // Paid: it lets go.
    a.rt.add_item(p, GlobalFormId::new(0, sky_runtime::crime::GOLD), 100);
    assert_eq!(a.rt.pay_crime_gold(faction), 40);
    a.driver.combat.crime_settled(&mut a.rt, faction);
    a.run(1.5);
    assert!(!a.fights_player());
    assert!(a.driver.combat.take_arrests().is_empty());
}

/// A guard near the player, who owes its faction a bounty.
fn guard_arena() -> (Arena, GlobalFormId) {
    let mut a = arena(Vec3::new(450.0, 0.0, 0.0), PI);
    a.collision = Some(ground(false));
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    assert!(a.rt.add_to_faction(a.npc, id(px::GUARD_FACTION)));
    assert!(a.rt.mod_crime_gold(faction, 40, true));
    (a, faction)
}

/// Runs the arena and the law for up to `seconds` in `cell`; the guards
/// that asked for the arrest. With `first`, stops at the first.
fn run_law(
    a: &mut Arena,
    law: &mut Law,
    cell: Option<GlobalFormId>,
    seconds: f32,
    first: bool,
) -> Vec<GlobalFormId> {
    let mut asked = Vec::new();
    for _ in 0..(seconds / DT).round() as usize {
        a.tick();
        for e in law.update(&mut a.rt, &mut a.driver.combat, cell, DT) {
            if let LawEvent::Arrest { guard, .. } = e {
                asked.push(guard);
            }
        }
        if first && !asked.is_empty() {
            break;
        }
    }
    asked
}

#[test]
fn an_arrest_whose_dialogue_never_begins_is_given_up_and_asked_again() {
    let (mut a, _) = guard_arena();
    let mut law = Law::default();
    assert_eq!(run_law(&mut a, &mut law, None, 8.0, true), vec![a.npc]);
    assert_eq!(
        (law.arresting(), a.rt.arresting()),
        (Some(a.npc), Some(a.npc))
    );
    // The host never starts the dialogue (refused, or the guard gone
    // from view): the arrest is given up, and the guard is calm again.
    assert!(run_law(&mut a, &mut law, None, ARREST_WAIT + 0.1, false).is_empty());
    assert_eq!((law.arresting(), a.rt.arresting()), (None, None));
    // It asks again.
    assert_eq!(
        run_law(&mut a, &mut law, None, ARREST_EVERY + 1.0, true),
        vec![a.npc]
    );
}

#[test]
fn an_arrest_ends_when_the_player_dies_or_a_save_is_loaded() {
    let (mut a, _) = guard_arena();
    let mut law = Law::default();
    assert_eq!(run_law(&mut a, &mut law, None, 8.0, true), vec![a.npc]);
    // A load: the arrest of the game left behind is over.
    law.loaded(&mut a.rt);
    assert_eq!((law.arresting(), a.rt.arresting()), (None, None));
    assert_eq!(
        run_law(&mut a, &mut law, None, ARREST_EVERY + 1.0, true),
        vec![a.npc]
    );
    // The player dies before the dialogue begins.
    let p = a.rt.player();
    assert!(a.rt.kill(p, None));
    run_law(&mut a, &mut law, None, DT, false);
    assert_eq!((law.arresting(), a.rt.arresting()), (None, None));
}

/// Trespass is coming into a private room through a locked door: the
/// innkeeper's cellar through its locked door, not through an open one,
/// and never the inn.
#[test]
fn trespass_needs_a_locked_door_into_a_private_room() {
    let (inn, cellar) = (fx::gid(fx::INN), fx::gid(fx::CELLAR));
    let (locked, open) = (fx::gid(fx::INN_CELLAR_DOOR), fx::gid(fx::INN_FRONT_DOOR));
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), PI);
    assert!(a.rt.private_cell(cellar) && !a.rt.private_cell(inn));
    assert!(a.rt.reference_info(locked).is_some_and(|r| r.locked));
    assert!(a.rt.reference_info(open).is_some_and(|r| !r.locked));
    let mut law = Law::default();
    let enter = |a: &mut Arena, law: &mut Law, door: Option<GlobalFormId>, cell| {
        run_law(a, law, None, DT, false);
        if let Some(d) = door {
            law.entered_by(d);
        }
        run_law(a, law, Some(cell), DT, false);
        (law.trespassing(), a.rt.is_trespassing(a.rt.player()))
    };
    assert_eq!(enter(&mut a, &mut law, Some(open), cellar), (false, false));
    assert_eq!(enter(&mut a, &mut law, None, cellar), (false, false));
    assert_eq!(enter(&mut a, &mut law, Some(locked), inn), (false, false));
    assert_eq!(enter(&mut a, &mut law, Some(locked), cellar), (true, true));
    // A load: the trespass is over, here and in the runtime.
    law.loaded(&mut a.rt);
    assert!(!law.trespassing() && !a.rt.is_trespassing(a.rt.player()));
    run_law(&mut a, &mut law, Some(cellar), DT, false);
    assert!(!law.trespassing() && !a.rt.is_trespassing(a.rt.player()));
    // In again, and the room is made public meanwhile (what
    // `Cell.SetPublic` leaves): over as well.
    assert_eq!(enter(&mut a, &mut law, Some(locked), cellar), (true, true));
    let mut opened = a.rt.snapshot();
    opened.crime.publics = vec![(cellar, true)];
    a.rt.restore(&opened);
    a.rt.set_trespassing(true);
    run_law(&mut a, &mut law, Some(cellar), DT, false);
    assert!(!law.trespassing() && !a.rt.is_trespassing(a.rt.player()));
}

#[test]
fn a_guard_punched_from_behind_with_nobody_else_around_reports_and_arrests() {
    // The guard faces away; nobody else is there.
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), 0.0);
    a.collision = Some(ground(false));
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    assert!(a.rt.add_to_faction(a.npc, id(px::GUARD_FACTION)));
    a.tick();
    assert!(!a.detected(), "not sensed yet");
    let b = a.swing().expect("in reach");
    assert_eq!(b.sneak, 1.0);
    // The one hit knows who hit it: it reports the assault.
    assert!(a.detected());
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
    // Then asks for the arrest.
    let mut law = Law::default();
    assert_eq!(run_law(&mut a, &mut law, None, 8.0, true), vec![a.npc]);
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
}

#[test]
fn an_assault_nobody_saw_is_reported_once_someone_sees_the_player() {
    // A sneak attack in the dark: nobody saw it.
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), 0.0);
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    a.sneak(0.0);
    a.run(1.5);
    assert!(!a.detected());
    let b = a.swing().expect("in reach");
    assert!(b.sneak > 1.0 && matches!(b.outcome, HitOutcome::Damaged(_)));
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
    assert!(a.rt.was_assaulted(a.npc));
    // The player stands up at arm's length: seen, and reported once.
    assert!(!a.driver.combat.player_sneak(&a.rt, false));
    a.run(2.0);
    assert!(a.detected());
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
    a.swing();
    a.run(1.0);
    assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
}

#[test]
fn a_sneak_attack_that_kills_unseen_costs_nothing() {
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), 0.0);
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    a.rt.set_actor_value(a.npc, "Health", 5.0);
    a.give_and_equip(px::DAGGER);
    a.sneak(0.0);
    a.run(1.5);
    let b = a.swing().expect("in reach");
    assert!(b.sneak > 1.0);
    assert_eq!(b.outcome, HitOutcome::Killed);
    a.run(2.0);
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
}

// ---------------------------------------------------------------- murder

impl Arena {
    /// Another actor of `base`, standing at `at` facing `yaw`.
    fn add(&mut self, base: GlobalFormId, at: Vec3, yaw: f32) -> GlobalFormId {
        let r = self
            .rt
            .place_at(base, self.npc, 1)
            .expect("a new reference");
        self.driver.add_actor(
            ActorSpec {
                reference: r,
                packages: Vec::new(),
                feet: at,
                yaw,
                editor_cell: Some(fx::gid(fx::INN)),
                cell: Some(fx::gid(fx::INN)),
                capsule: PlayerConfig::default(),
                modes: Default::default(),
            },
            1.0,
            None,
            Gear::default(),
        );
        for (name, v) in [("Health", 500.0), ("Confidence", 4.0)] {
            self.rt.set_actor_value(r, name, v);
        }
        r
    }

    /// Swings until `who` dies; the blows it took.
    fn swing_to_death(&mut self, who: GlobalFormId) -> usize {
        for n in 1..=40 {
            let b = self.swing().expect("in reach");
            assert_eq!(b.target, who);
            if b.outcome == HitOutcome::Killed {
                return n;
            }
        }
        panic!("it would not die");
    }

    /// The crimes committed since the last call.
    fn crimes(&mut self) -> Vec<CrimeKind> {
        self.rt
            .take_crime_events()
            .into_iter()
            .filter_map(|e| match e {
                CrimeEvent::Committed { kind, .. } => Some(kind),
                _ => None,
            })
            .collect()
    }
}

/// A citizen of the crime faction before the player, with `health`, and
/// another of the faction looking on.
fn witnessed(health: f32) -> (Arena, GlobalFormId) {
    let (mut a, faction) = town(PI);
    let other = a.add(
        fx::gid(fx::INNKEEPER_BASE),
        Vec3::new(0.0, 200.0, 0.0),
        -PI / 2.0,
    );
    a.rt.set_crime_faction(other, Some(faction));
    a.run(1.5);
    assert!(a.rt.detects(other, a.rt.player()));
    a.rt.set_actor_value(a.npc, "Health", health);
    let p = a.rt.player();
    a.rt.set_actor_value(p, "UnarmedDamage", 20.0);
    a.rt.take_crime_events();
    (a, faction)
}

#[test]
fn a_kill_of_several_blows_is_one_murder() {
    let (mut a, faction) = witnessed(70.0);
    let npc = a.npc;
    assert!(a.swing_to_death(npc) > 2);
    a.run(1.0);
    assert_eq!(a.crimes(), [CrimeKind::Assault, CrimeKind::Murder]);
    assert_eq!(a.rt.crime_gold(faction), bounty(1040, 0));
}

/// UESP "Skyrim:Crime": a kill in one blow is charged as murder alone.
#[test]
fn a_kill_in_one_blow_is_murder_alone() {
    let (mut a, faction) = witnessed(5.0);
    let npc = a.npc;
    assert_eq!(a.swing_to_death(npc), 1);
    a.run(1.0);
    assert_eq!(a.crimes(), [CrimeKind::Murder]);
    assert_eq!(a.rt.crime_gold(faction), bounty(1000, 0));
}

/// A damage effect (the runtime's `damage_health`) that finishes the
/// victim after the last blow is the player's murder; a death nobody
/// dealt is not.
#[test]
fn a_death_of_a_damage_effect_after_the_last_blow_is_murder() {
    for (killer_is_player, gold) in [(true, 1040), (false, 40)] {
        let (mut a, faction) = witnessed(500.0);
        let npc = a.npc;
        a.swing().expect("in reach");
        let killer = killer_is_player.then(|| a.rt.player());
        assert_eq!(a.rt.damage_health(npc, killer, 1000.0), HitOutcome::Killed);
        a.run(1.0);
        assert_eq!(a.rt.crime_gold(faction), bounty(gold, 0));
    }
}

/// The player attacked first is kept in the save: the kill after a load
/// is still murder.
#[test]
fn a_save_between_the_first_blow_and_the_kill_keeps_the_murder() {
    let (mut a, faction) = witnessed(70.0);
    let npc = a.npc;
    a.swing().expect("in reach");
    let snap = a.rt.snapshot();
    let mut fresh = Runtime::new(
        Arc::clone(&a.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    fresh.restore(&snap);
    a.rt = fresh;
    a.driver.combat.loaded();
    a.run(1.5);
    a.swing_to_death(npc);
    a.run(1.0);
    assert_eq!(a.rt.crime_gold(faction), bounty(1040, 0));
}

/// A bandit (it attacks the player on sight) is no crime to kill, seen
/// yet or not; nor is one that attacked first, however many blows.
#[test]
fn killing_an_aggressor_is_no_murder() {
    let (mut a, faction) = witnessed(5.0);
    let npc = a.npc;
    a.rt.set_actor_value(npc, "Aggression", 2.0);
    a.swing_to_death(npc);
    a.run(1.0);
    assert_eq!(a.crimes(), []);
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));

    let (mut a, faction) = witnessed(70.0);
    let (npc, p) = (a.npc, a.rt.player());
    a.driver.combat.start(npc, p);
    a.run(0.5);
    a.swing_to_death(npc);
    a.run(1.0);
    assert_eq!(a.crimes(), []);
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
}

/// One who joins the fight for the player's victim fights because the
/// player attacked first: killing it is murder.
#[test]
fn killing_one_who_helps_the_victim_is_murder() {
    let (mut a, faction) = witnessed(500.0);
    let (npc, p) = (a.npc, a.rt.player());
    let helper = a.add(
        fx::gid(fx::INNKEEPER_BASE),
        Vec3::new(0.0, -200.0, 0.0),
        PI / 2.0,
    );
    a.rt.set_crime_faction(helper, Some(faction));
    for who in [npc, helper] {
        assert!(a.rt.add_to_faction(who, faction));
    }
    a.rt.set_actor_value(helper, "Assistance", 2.0);
    a.swing().expect("in reach");
    a.run(2.0);
    assert_eq!(
        a.driver.combat.fighter(helper).and_then(|f| f.target),
        Some(p)
    );
    assert_eq!(
        a.rt.damage_health(helper, Some(p), 1000.0),
        HitOutcome::Killed
    );
    a.run(1.0);
    assert_eq!(a.crimes(), [CrimeKind::Assault, CrimeKind::Murder]);
}

/// Paying the bounty settles what the player did: the marks of that
/// faction's actors go (not another's), so one that fights the player
/// later is an aggressor like any other. So does serving the sentence.
#[test]
fn a_settled_bounty_forgets_who_was_attacked() {
    for jail in [false, true] {
        let (mut a, faction) = witnessed(70.0);
        let (npc, p) = (a.npc, a.rt.player());
        a.swing().expect("in reach");
        let stranger = a.add(
            fx::gid(fx::INNKEEPER_BASE),
            Vec3::new(0.0, -600.0, 0.0),
            PI / 2.0,
        );
        a.rt.set_crime_faction(stranger, Some(id(px::GUARD_FACTION)));
        a.rt.note_assaulted(stranger);
        if jail {
            a.rt.send_player_to_jail(faction, true, false);
        } else {
            assert_eq!(a.rt.pay_crime_gold(faction), 40);
        }
        a.driver.combat.crime_settled(&mut a.rt, faction);
        assert!(!a.rt.was_assaulted(npc));
        assert!(a.rt.was_assaulted(stranger));
        a.crimes();
        a.driver.combat.start(npc, p);
        a.run(0.5);
        a.swing_to_death(npc);
        a.run(1.0);
        assert_eq!(a.crimes(), []);
        assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
    }
}

/// A script that clears the bounty (`SetCrimeGold(0)` and its violent
/// twin) settles it too; one that only lowers it does not.
#[test]
fn a_bounty_a_script_clears_forgets_who_was_attacked() {
    let (mut a, faction) = witnessed(70.0);
    let npc = a.npc;
    a.swing().expect("in reach");
    assert!(a.rt.mod_crime_gold(faction, -10, true));
    assert!(a.rt.was_assaulted(npc));
    assert!(a.rt.mod_crime_gold(faction, -30, true));
    assert!(!a.rt.was_assaulted(npc));
}

/// One attacked first that has since come to attack the player on sight
/// is no murder, by a blow or by a damage effect.
#[test]
fn killing_one_who_now_attacks_on_sight_is_no_murder() {
    for by_blow in [true, false] {
        let (mut a, faction) = witnessed(70.0);
        let (npc, p) = (a.npc, a.rt.player());
        a.swing().expect("in reach");
        a.rt.set_actor_value(npc, "Aggression", 2.0);
        a.run(0.5);
        if by_blow {
            a.swing_to_death(npc);
        } else {
            assert_eq!(a.rt.damage_health(npc, Some(p), 1000.0), HitOutcome::Killed);
        }
        a.run(1.0);
        assert_eq!(a.crimes(), [CrimeKind::Assault]);
        assert_eq!(a.rt.crime_gold(faction), bounty(40, 0));
    }
}

/// A beast before the player, `health` strong, and a citizen looking on.
fn hunt(health: f32) -> (Arena, GlobalFormId, GlobalFormId) {
    let mut a = arena(Vec3::new(0.0, 200.0, 0.0), -PI / 2.0);
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    let beast = a.add(GlobalFormId::new(2, BEAST), Vec3::new(70.0, 0.0, 0.0), PI);
    a.run(1.5);
    assert!(a.detected());
    a.rt.set_actor_value(beast, "Health", health);
    let p = a.rt.player();
    a.rt.set_actor_value(p, "UnarmedDamage", 20.0);
    (a, beast, faction)
}

#[test]
fn hunting_a_wild_animal_is_no_crime() {
    for health in [5.0, 70.0] {
        let (mut a, deer, faction) = hunt(health);
        a.swing_to_death(deer);
        a.run(1.0);
        assert_eq!(a.crimes(), []);
        assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
        assert!(!a.rt.was_assaulted(deer));
        assert!(!a.rt.harm_is_crime(deer));
    }
}

/// Livestock is its owner's (`XOWN`): a crime against the owner's crime
/// faction, or a witness's when the owning faction keeps no bounty. The
/// player's own is nobody's loss.
#[test]
fn killing_owned_livestock_is_a_crime() {
    for owner in [px::CRIME_FACTION, px::GUARD_FACTION] {
        let (mut a, cow, faction) = hunt(70.0);
        a.rt.give_reference(cow, Some(id(owner)));
        a.swing_to_death(cow);
        a.run(1.0);
        assert_eq!(a.crimes(), [CrimeKind::Assault, CrimeKind::Murder]);
        assert_eq!(a.rt.crime_gold(faction), bounty(1040, 0));
    }
    let (mut a, cow, faction) = hunt(70.0);
    let p = a.rt.player();
    assert!(a.rt.add_to_faction(p, id(px::GUARD_FACTION)));
    a.rt.give_reference(cow, Some(id(px::GUARD_FACTION)));
    a.swing_to_death(cow);
    a.run(1.0);
    assert_eq!(a.crimes(), []);
    assert_eq!(a.rt.crime_gold(faction), bounty(0, 0));
}

/// #150: an actor lying in a bed sleeps for the runtime (`GetSleeping`,
/// Night Thief), and wakes when it gets up.
#[test]
fn an_actor_in_bed_sleeps_for_the_runtime() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Seat, Side};
    use sky_ai::procedure::Order;
    let mut a = arena(Vec3::new(300.0, 0.0, 0.0), PI);
    let bed = GlobalFormId::new(1, 0xBED);
    let marker = Marker::new(
        Vec3::new(300.0, 100.0, 0.0),
        0.0,
        MarkerUse::Sleep,
        Side::Left,
    );
    a.driver.ai.teleport(a.npc, marker.entry);
    a.driver.ai.furniture.set_cell(
        fx::gid(fx::INN),
        vec![Furniture {
            reference: bed,
            markers: vec![marker],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    assert!(!a.rt.is_sleeping(a.npc));
    let seat = Seat {
        furniture: bed,
        marker: 0,
    };
    // Ticked without the runtime (whose fights would take the order
    // back), then told to it as a tick with the runtime does.
    let ready = |_: Vec3| true;
    let tick = |a: &mut Arena, order: Order| {
        a.driver.ai.set_combat(a.npc, Some(order));
        for _ in 0..30 {
            a.driver.tick(AiFrame {
                world: &a.world,
                runtime: None,
                collision: None,
                player: a.player,
                dt: DT,
                time: GameTime::from_days_since_start(0.5),
                ground_ready: &ready,
                ways: None,
            });
        }
        a.driver.tell_furniture(&mut a.rt);
    };
    // Before the game says anything the furniture functions are unknown.
    assert_eq!(a.rt.with_queries(|q| q.furniture_use(a.npc)), None);
    tick(&mut a, Order::Use(seat));
    let npc = a.driver.ai.actor(a.npc).expect("actor");
    assert_eq!(npc.using(), Some(seat));
    assert!(a.rt.is_sleeping(a.npc), "lying in bed");
    // The runtime's conditions read the furniture use: a bed (animation
    // type 2) entered from the left (`0x80000`), 3 in.
    let u = a.rt.with_queries(|q| q.furniture_use(a.npc)).expect("told");
    assert_eq!(
        (u.anim_type, u.entry_type, u.sitting),
        (2, 0x80000, 3),
        "{u:?}"
    );
    let fn_is = |function: u16, p1: i32, value: f32, who| {
        use sky_conditions::{Against, Param};
        use sky_records::condition::{Operator, RunOn};
        let cond = sky_conditions::Cond {
            function,
            operator: Some(Operator::Equal),
            or: false,
            swap_subject_target: false,
            against: Against::Float(value),
            params: [Param::Number(p1), Param::None],
            run_on: RunOn::Subject,
            reference: None,
            param3: -1,
            link_keyword: None,
        };
        a.rt.conditions_pass(who, &[cond])
    };
    assert!(fn_is(49, 0, 3.0, a.npc), "GetSleeping");
    assert!(fn_is(159, 0, 0.0, a.npc), "GetSitting reads 0 on a bed");
    assert!(fn_is(613, 2, 1.0, a.npc), "IsFurnitureAnimType sleep");
    assert!(fn_is(613, 1, 0.0, a.npc), "not a sit marker");
    assert!(fn_is(614, 0x80000, 1.0, a.npc), "IsFurnitureEntryType left");
    assert!(fn_is(614, 0x40000, 0.0, a.npc), "not from the right");
    tick(&mut a, Order::Stand);
    assert!(a.driver.ai.actor(a.npc).expect("actor").pose().is_none());
    assert!(!a.rt.is_sleeping(a.npc), "got up");
    let u = a.rt.with_queries(|q| q.furniture_use(a.npc)).expect("told");
    assert_eq!(u, sky_conditions::FurnitureUse::default(), "uses none");
    // Gone from the AI: awake for the runtime too.
    tick(&mut a, Order::Use(seat));
    assert!(a.rt.is_sleeping(a.npc));
    a.driver.remove_actor(a.npc);
    a.driver.tell_furniture(&mut a.rt);
    assert!(!a.rt.is_sleeping(a.npc), "unloaded");
}

// ------------------------------------------- what the ambient lines follow

#[test]
fn a_hidden_motionless_player_alerts_nobody() {
    for sneaking in [false, true] {
        // Its back turned, far off in the dark.
        let mut a = arena(Vec3::new(1400.0, 0.0, 0.0), 0.0);
        a.rt.set_actor_value(a.npc, "Aggression", 2.0);
        if sneaking {
            a.sneak(0.0);
        }
        a.run(3.0);
        assert!(!a.detected() && !a.fights_player());
        assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Calm, "{sneaking}");
    }
}

#[test]
fn one_that_hears_the_player_without_detecting_it_is_alert() {
    let mut a = arena(Vec3::new(1000.0, 0.0, 0.0), 0.0);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    let mut moods = Vec::new();
    for _ in 0..240 {
        // Walking behind it, 1000 to 800 units away.
        a.player.x = (a.player.x + 100.0 * DT).min(200.0);
        a.tick();
        moods.push(a.driver.combat.mood(&a.rt, a.npc));
    }
    assert!(moods.contains(&Mood::Alert), "{moods:?}");
    assert!(!moods.contains(&Mood::Lost));
}

#[test]
fn lost_comes_after_seconds_without_sensing_the_player_whatever_its_stance() {
    let mut a = arena(Vec3::new(600.0, 0.0, 0.0), PI);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.run(2.5);
    assert!(a.fights_player());
    assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Combat);
    // Far out of its reach of sense, upright: not lost at once.
    a.player = Vec3::new(-2600.0, 0.0, 0.0);
    a.run(1.0);
    assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Combat);
    a.run(LOST_AFTER);
    assert!(a.fights_player() && !a.detected());
    assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Lost);
    // Crouching and standing up change nothing while it senses nothing.
    a.sneak(0.0);
    a.run(1.0);
    assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Lost);
}

#[test]
fn one_next_to_the_player_has_not_lost_it() {
    let mut a = arena(Vec3::new(90.0, 0.0, 0.0), PI);
    a.rt.set_actor_value(a.npc, "Aggression", 2.0);
    a.run(2.5);
    assert!(a.fights_player());
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Sneak", 100.0);
    a.sneak(50.0);
    for _ in 0..(10.0 / DT) as usize {
        a.tick();
        assert_eq!(a.driver.combat.mood(&a.rt, a.npc), Mood::Combat);
    }
    assert!(!a.detected(), "the test needs a player it does not detect");
}

// ------------------------------------------------- who moves the eye

/// Far out of everyone's reach: the innkeeper of [`arena`] stands aside.
const ASIDE: Vec3 = Vec3::new(50_000.0, 0.0, 0.0);

/// An actor of `base` 200 units before the lit sneaker, facing it; the
/// innkeeper out of reach.
fn watched(base: GlobalFormId) -> (Arena, GlobalFormId) {
    let mut a = arena(ASIDE, 0.0);
    a.sneak(100.0);
    let who = a.add(base, Vec3::new(200.0, 0.0, 0.0), PI);
    (a, who)
}

/// Whether `who` detects the player, and what the eye shows.
fn eye(a: &mut Arena, who: GlobalFormId) -> (bool, bool, f32) {
    a.run(1.5);
    let c = &a.driver.combat;
    (
        a.rt.detects(who, a.rt.player()) && c.player_detected(),
        c.eye_detected(),
        c.stealth_meter(),
    )
}

#[test]
fn one_that_does_not_affect_the_meter_detects_and_leaves_the_eye_shut() {
    for base in [SHY, HEIR] {
        let (mut a, who) = watched(GlobalFormId::new(2, base));
        assert_eq!(eye(&mut a, who), (true, false, 0.0), "{base:x}");
        assert_eq!(a.driver.combat.witnesses(&a.rt), [who]);
        // An ordinary actor beside it still opens the eye.
        let other = a.add(
            fx::gid(fx::INNKEEPER_BASE),
            Vec3::new(0.0, 200.0, 0.0),
            -PI / 2.0,
        );
        assert_eq!(eye(&mut a, other), (true, true, 1.0), "{base:x}");
    }
}

#[test]
fn teammates_and_the_player_s_summons_leave_the_eye_shut() {
    let base = fx::gid(fx::INNKEEPER_BASE);
    let (mut a, mate) = watched(base);
    a.rt.set_player_teammate(mate, true);
    assert_eq!(eye(&mut a, mate), (true, false, 0.0));
    let (mut a, summoned) = watched(base);
    let p = a.rt.player();
    a.driver.combat.summoned(summoned, p, 60.0);
    assert_eq!(eye(&mut a, summoned), (true, false, 0.0));
}

#[test]
fn one_a_script_keeps_off_the_meter_counts_once_hostile() {
    let (mut a, who) = watched(fx::gid(fx::INNKEEPER_BASE));
    a.rt.set_not_shown_on_stealth_meter(who, true);
    assert_eq!(eye(&mut a, who), (true, false, 0.0));
    // Attacking on sight is hostile.
    a.rt.set_actor_value(who, "Aggression", 2.0);
    assert_eq!(eye(&mut a, who), (true, true, 1.0));
}

#[test]
fn an_unbothered_actor_leaves_the_eye_shut_and_some_light_opens_it_part_way() {
    // Its back turned, the player still.
    for distance in [600.0, 2000.0] {
        let mut a = arena(Vec3::new(distance, 0.0, 0.0), 0.0);
        a.sneak(100.0);
        a.run(2.0);
        assert!(!a.detected());
        assert_eq!(a.driver.combat.stealth_meter(), 0.0, "{distance}");
    }
    // Facing it, in little light.
    let mut a = arena(Vec3::new(1000.0, 0.0, 0.0), PI);
    a.sneak(10.0);
    a.run(2.0);
    let meter = a.driver.combat.stealth_meter();
    assert!(!a.detected() && meter > 0.0 && meter < 1.0, "{meter}");
}
