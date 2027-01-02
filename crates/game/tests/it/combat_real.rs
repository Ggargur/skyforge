//! Melee combat over the real data (#100): a Falkreath guard brought into
//! Embershard Mine fights a bandit there; every hit matches the UESP formula,
//! and the loser dies. Needs `SKYRIM_DATA` (and a GPU for the pictures).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::{AiConfig, GameTime};
use sky_game::ai::{AiDriver, AiFrame, CellAi};
use sky_game::boot::{GameLog, boot};
use sky_game::combat::{BlowKind, Phase};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_records::RecordView;
use sky_runtime::actor_values::{HitOutcome, NAMES};
use sky_runtime::{Runtime, form_handle};
use sky_world::{ActorInstance, World};

pub(crate) const DT: f32 = 1.0 / 60.0;

pub(crate) fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The first `EDID` of a record.
fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            let d = body.data();
            if d.len() >= 6 && &d[..4] == b"EDID" {
                let n = u16::from_le_bytes([d[4], d[5]]) as usize;
                let s = d.get(6..6 + n).unwrap_or_default();
                String::from_utf8_lossy(s).trim_end_matches('\0').to_owned()
            } else {
                format!("{id:?}")
            }
        })
        .and_then(Result::ok)
        .unwrap_or_else(|| format!("{id:?}"))
}

pub(crate) struct Fight {
    pub(crate) setup: sky_game::setup::CellSetup,
    pub(crate) driver: AiDriver,
    pub(crate) rt: Runtime,
    pub(crate) guard: ActorInstance,
    pub(crate) bandit: ActorInstance,
    /// Where the player stands: above the fight, out of the bandit's
    /// sight, near enough for the actors to run every frame.
    pub(crate) player: Vec3,
    pub(crate) hour: f64,
    /// The vanilla block settings, read here independently:
    /// `fBlockWeaponBase`, `fBlockWeaponScaling`, `fBlockSkillMult`,
    /// `fBlockPowerAttackMult`, `fBlockMax`.
    block: [f32; 5],
}

/// Embershard Mine with one bandit, and a Falkreath guard placed near it.
pub(crate) fn fight(data: &Path) -> Fight {
    fight_with(data, None)
}

/// Like [`fight`], with the bandit placed as `placed` when given.
fn fight_with(data: &Path, placed: Option<u32>) -> Fight {
    fight_of(data, placed, None)
}

/// Like [`fight_with`], with the actor placed as `foe` standing in for the
/// guard when given.
pub(crate) fn fight_of(data: &Path, placed: Option<u32>, foe: Option<u32>) -> Fight {
    let setup = sky_game::setup::load_cell(data, None, None, "EmbershardMine01").expect("load");
    let world = Arc::clone(&setup.world);
    let t = Instant::now();
    let log = GameLog::new(None).expect("log");
    let rt = boot(Arc::clone(&world), Arc::clone(&setup.vfs), log)
        .expect("script startup")
        .runtime;
    eprintln!("scripts started in {:.2?}", t.elapsed());
    let cell = setup.interior.cell;
    let scene = world.interior_cell(cell).expect("cell");
    let bandit = scene
        .actors
        .iter()
        .find(|a| {
            placed.map_or_else(
                || edid(&world, a.base) == "LvlBanditMeleeEvenTonedM",
                |r| a.reference == GlobalFormId::new(0, r),
            ) && !rt.is_disabled(a.reference)
                && !rt.is_dead(a.reference)
        })
        .expect("a bandit with a sword")
        .clone();
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let mut guard = match foe {
        Some(r) => {
            let r = GlobalFormId::new(0, r);
            let cell = world.reference_cell(r).expect("its cell");
            let scene = world.interior_cell(cell).expect("cell");
            scene.actors.into_iter().find(|a| a.reference == r)
        }
        None => world
            .persistent_cells(tamriel)
            .into_iter()
            .filter_map(|c| world.interior_cell(c).ok())
            .flat_map(|s| s.actors)
            .find(|a| {
                edid(&world, a.base).starts_with("LvlFalkreathHoldGuardImperial")
                    && !rt.is_disabled(a.reference)
                    && !rt.is_dead(a.reference)
            }),
    }
    .expect("a foe for the bandit");
    let capsule = setup.physics.player();
    let mut c = CellAi::read(&world, cell, std::slice::from_ref(&bandit), capsule);
    // The guard, on the navmesh a few steps from the bandit.
    let mut nav = sky_ai::NavWorld::new();
    for m in &c.navmeshes {
        nav.add(Arc::clone(m));
    }
    let at = Vec3::from(bandit.transform.position);
    let spot = (0..16)
        .find_map(|k| {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let p = at + Vec3::new(a.cos(), a.sin(), 0.0) * 300.0;
            nav.locate(p + Vec3::Z * 32.0)
                .map(|(_, q)| q)
                .filter(|q| q.truncate().distance(p.truncate()) < 2.0 && (q.z - at.z).abs() < 64.0)
        })
        .expect("room beside the bandit");
    guard.transform.position = spot.to_array();
    let g = CellAi::read(&world, cell, std::slice::from_ref(&guard), capsule);
    c.actors.extend(g.actors);
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene, &mut c);
    assert!(
        c.actors.iter().all(|a| a.project.is_some()),
        "behavior graphs"
    );
    let mut driver = AiDriver::new(AiConfig::default());
    driver.combat.config = sky_game::combat::CombatConfig::from_world(&world);
    driver.add_cell(c);
    let gmst = sky_world::settings::float_settings(
        &world,
        &[
            "fBlockWeaponBase",
            "fBlockWeaponScaling",
            "fBlockSkillMult",
            "fBlockPowerAttackMult",
            "fBlockMax",
        ],
    );
    let block = [0, 1, 2, 3, 4].map(|i| gmst[i].expect("GMST"));
    // The player's level is fixed at 1 (#156), so the leveled bandit is
    // level 1 with 35 health against a level 8 guard with 252: it falls to
    // two power attacks before it can swing. Tougher (as `ModActorValue`
    // makes it), it lasts long enough to fight back.
    let mut rt = rt;
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(bandit.reference), "Actor"),
        "ModActorValue",
        vec![Value::from("Health"), Value::Float(150.0)],
    );
    rt.run_ops(100_000);
    Fight {
        player: at + Vec3::Z * 3000.0,
        setup,
        driver,
        rt,
        guard,
        bandit,
        hour: 12.0,
        block,
    }
}

impl Fight {
    pub(crate) fn tick(&mut self) -> Duration {
        self.hour += f64::from(DT) / 3600.0;
        let ready = |_: Vec3| true;
        let t = Instant::now();
        self.driver.tick(AiFrame {
            world: &self.setup.world,
            runtime: Some(&mut self.rt),
            collision: None,
            player: self.player,
            dt: DT,
            time: GameTime::from_days_since_start(self.hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
        t.elapsed()
    }

    fn name(&self, id: GlobalFormId) -> &'static str {
        if id == self.guard.reference {
            "guard"
        } else {
            "bandit"
        }
    }
}

/// What the vanilla perks of `attacker` make of its weapon damage against
/// `target`, by their editor ids: the bandits' `crNerfDamage05` halves
/// it, the guards' `CWGuardExtraDamageToPlayer` adds a quarter against
/// the player (`CWSoldierExtraDamageToPlayer` only from level 15).
fn perk_damage(f: &Fight, attacker: GlobalFormId, target: GlobalFormId) -> f32 {
    f.rt.actor_perks(attacker)
        .into_iter()
        .map(|p| match f.rt.perk(p).expect("perk").edid.as_str() {
            "crNerfDamage05" => 0.5,
            "CWGuardExtraDamageToPlayer" if target == f.rt.player() => 1.25,
            _ => 1.0,
        })
        .product()
}

/// What a weapon skill multiplies damage by: the player's 1 + skill / 200,
/// anybody else's 1 + skill / 50 (UESP "Skyrim:One-handed": +0.5% and +2% a
/// point).
fn skill_factor(f: &Fight, attacker: GlobalFormId, skill: f32) -> f32 {
    let points = if attacker == f.rt.player() {
        200.0
    } else {
        50.0
    };
    1.0 + skill / points
}

/// The UESP damage of a hit, worked out here from the records and the
/// actor values (not with `sky_game::combat`).
fn expected_damage(
    f: &Fight,
    attacker: &ActorInstance,
    target: &ActorInstance,
    power: bool,
    blocked: bool,
    kind: sky_game::combat::BlowKind,
) -> f32 {
    use sky_game::combat::BlowKind;
    let shield_of = |a: &ActorInstance| a.appearance.armor.iter().find(|a| a.is_shield()).copied();
    let raw = match kind {
        BlowKind::Melee => {
            let w = attacker.appearance.weapon.as_ref().expect("armed");
            let skill =
                f.rt.actor_value(attacker.reference, NAMES[w.info.skill as usize])
                    .expect("skill");
            f32::from(w.info.damage)
                * skill_factor(f, attacker.reference, skill)
                * if power { 2.0 } else { 1.0 }
                * perk_damage(f, attacker.reference, target.reference)
        }
        // An NPC's bash: half the shield's rating (or the weapon's damage)
        // x (0.05 + Block / 100 x (0.25 - 0.05)), less armor as any blow.
        BlowKind::Bash => {
            let b = f.rt.actor_value(attacker.reference, "Block").unwrap();
            let base = match shield_of(attacker) {
                Some(s) => s.rating as f32 / 100.0 * 0.5,
                None => f32::from(
                    attacker
                        .appearance
                        .weapon
                        .as_ref()
                        .expect("armed")
                        .info
                        .damage,
                ),
            };
            base * (0.05 + b / 100.0 * 0.2)
        }
        BlowKind::Spell => unreachable!("no one casts here"),
        BlowKind::Shot => {
            let (bow, ammo) = attacker.appearance.ranged.as_ref().expect("a bow");
            let skill = f.rt.actor_value(attacker.reference, "Marksman").unwrap();
            (f32::from(bow.info.damage) + ammo.info.damage)
                * skill_factor(f, attacker.reference, skill)
                * perk_damage(f, attacker.reference, target.reference)
        }
    };
    let light = f.rt.actor_value(target.reference, "LightArmor").unwrap();
    let heavy = f.rt.actor_value(target.reference, "HeavyArmor").unwrap();
    let mut rating = 0.0;
    let mut pieces = 0.0;
    for a in target.appearance.armor.iter().filter(|a| a.armor_type != 2) {
        let skill = if a.armor_type == 1 { heavy } else { light };
        rating += (a.rating as f32 / 100.0 * (1.0 + 1.5 * skill / 100.0)).ceil();
        pieces += 1.0;
    }
    let armor = ((rating * 0.12 + 3.0 * pieces) / 100.0).min(0.8);
    let block = if blocked {
        let [base, scaling, mult, power_mult, max] = f.block;
        assert_eq!((base, scaling, mult, max), (0.3, 0.2, 2.0, 0.7));
        let b = f.rt.actor_value(target.reference, "Block").unwrap();
        // The blocker's shield (45% and its base rating), or with a
        // weapon the base damage of the one that strikes.
        let (base, with) = match shield_of(target) {
            Some(s) => (0.45, s.rating as f32 / 100.0),
            None => {
                let w = attacker.appearance.weapon.as_ref().expect("armed");
                (base, f32::from(w.info.damage))
            }
        };
        ((base + scaling * with * (1.0 + b * mult / 100.0) / 100.0)
            * if power { power_mult } else { 1.0 })
        .min(max)
    } else {
        0.0
    };
    raw * (1.0 - armor) * (1.0 - block)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guard_and_a_bandit_fight_until_one_dies() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    eprintln!(
        "guard {} ({:?}) {:?} health {:?}; bandit {} health {:?}; reaction {}",
        edid(&f.setup.world, f.guard.base),
        guard,
        f.guard.appearance.weapon.as_ref().map(|w| w.info.damage),
        f.rt.actor_value(guard, "Health"),
        edid(&f.setup.world, f.bandit.base),
        f.rt.actor_value(bandit, "Health"),
        f.rt.actor_reaction(guard, bandit),
    );
    // The guard goes for the bandit (as `StartCombat` would); the bandit
    // fights back.
    f.driver.combat.start(guard, bandit);
    let mut health = [
        f.rt.actor_value(guard, "Health").unwrap(),
        f.rt.actor_value(bandit, "Health").unwrap(),
    ];
    let mut blows = Vec::new();
    let mut times = Vec::new();
    let mut drawn = false;
    // The sword each draws reaches its graph.
    let mut in_hand = [false; 2];
    // Game settings were read at boot: never in a frame.
    let reads = f.setup.world.settings_reads();
    for _ in 0..(120.0 / DT) as usize {
        times.push(f.tick());
        drawn |= f.driver.take_weapon_changes().iter().any(|c| c.1.is_some());
        for (seen, id) in in_hand.iter_mut().zip([guard, bandit]) {
            let var = |name| f.driver.animator(id).and_then(|a| a.variable(name));
            let right = var("iRightHandEquipped");
            *seen |= right.is_some_and(|r| r > 0.0) && right == var("iRightHandType");
        }
        for b in f.driver.combat.take_blows() {
            let (attacker, target) = if b.attacker == guard {
                (&f.guard, &f.bandit)
            } else {
                (&f.bandit, &f.guard)
            };
            let want = expected_damage(&f, attacker, target, b.power, b.blocked, b.kind);
            eprintln!(
                "{} hits {}: raw {:.2} damage {:.2} (want {:.2}) power {} blocked {} -> {:?}",
                f.name(b.attacker),
                f.name(b.target),
                b.raw,
                b.damage,
                want,
                b.power,
                b.blocked,
                b.outcome
            );
            // A killmove's kill takes all there is, whatever the weapon.
            if b.raw < 1e8 {
                assert!((b.damage - want).abs() < 1e-3, "{b:?} want {want}");
            } else {
                assert_eq!(b.outcome, HitOutcome::Killed);
            }
            let i = usize::from(b.target == bandit);
            let now = f.rt.actor_value(b.target, "Health").unwrap();
            assert!(
                (health[i] - b.damage).max(0.0) - now < 1e-3,
                "health {} - {} != {now}",
                health[i],
                b.damage
            );
            health[i] = now;
            blows.push(b);
        }
        // Regeneration between hits.
        health = [
            f.rt.actor_value(guard, "Health").unwrap(),
            f.rt.actor_value(bandit, "Health").unwrap(),
        ];
        if f.rt.is_dead(guard) || f.rt.is_dead(bandit) {
            break;
        }
    }
    assert_eq!(in_hand, [true; 2], "the guard and the bandit hold weapons");
    let mean = times.iter().sum::<Duration>() / times.len().max(1) as u32;
    let max = times.iter().max().copied().unwrap_or_default();
    eprintln!(
        "{} blows in {:.1} s; AI tick with combat: mean {:.3} ms, max {:.3} ms",
        blows.len(),
        times.len() as f32 * DT,
        mean.as_secs_f64() * 1000.0,
        max.as_secs_f64() * 1000.0
    );
    assert_eq!(
        f.setup.world.settings_reads(),
        reads,
        "settings read in a frame"
    );
    assert!(drawn, "nobody drew a weapon");
    assert!(blows.iter().any(|b| b.attacker == guard));
    assert!(
        blows.iter().any(|b| b.attacker == bandit),
        "the bandit fought back"
    );
    let dead = [guard, bandit]
        .into_iter()
        .filter(|&a| f.rt.is_dead(a))
        .count();
    assert_eq!(dead, 1, "one of them died");
    let last = blows.last().expect("blows");
    assert_eq!(last.outcome, HitOutcome::Killed);
    assert!(f.rt.is_dead(last.target));
    assert_eq!(f.rt.actor_value(last.target, "Health"), Some(0.0));
    // The winner leaves combat once its foe is dead (a killmove's, when
    // its clips end).
    for _ in 0..(8.0 / DT) as usize {
        if f.rt.combat_target(last.attacker).is_none() {
            break;
        }
        f.tick();
    }
    assert_eq!(f.rt.combat_target(last.attacker), None);
}

/// The viewer's attack key: the player punches the bandit in front of it
/// (the race's unarmed damage, less the bandit's armor), and the bandit
/// turns on the player.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_punches_a_bandit_who_fights_back() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let bandit = f.bandit.reference;
    let at = f.driver.ai.actor(bandit).expect("bandit").feet();
    let feet = at - Vec3::X * 60.0;
    f.player = feet;
    let player = f.rt.player();
    assert!(
        f.driver
            .player_attack(&mut f.rt, feet, std::f32::consts::PI, false)
            .is_none(),
        "facing away"
    );
    let b = f
        .driver
        .player_attack(&mut f.rt, feet, 0.0, false)
        .expect("in reach");
    assert_eq!(b.target, bandit);
    let fists = f.rt.actor_value(player, "UnarmedDamage").expect("player");
    eprintln!("punch: {b:?}; player unarmed damage {fists}");
    assert!(fists > 0.0);
    assert_eq!(b.raw, fists);
    assert!(matches!(b.outcome, HitOutcome::Damaged(_)), "{b:?}");
    assert!(b.damage < b.raw, "the bandit's armor");
    f.tick();
    assert_eq!(f.rt.combat_target(bandit), Some(player));
}

/// Vanilla bandits are Very Aggressive (2) and neutral to the player: a
/// bandit that sees the player close by attacks.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_attacks_the_player_on_sight() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    let player = f.rt.player();
    assert_eq!(f.rt.actor_value(bandit, "Aggression"), Some(2.0));
    assert_eq!(f.rt.actor_reaction(bandit, player), 0, "neutral");
    // The player where the guard stood, a few steps from the bandit.
    f.player = f.driver.ai.actor(guard).expect("guard").feet();
    f.driver.remove_actor(guard);
    let full = f.rt.actor_value(player, "Health").expect("player");
    let mut hit = None;
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        if let Some(b) = f.driver.combat.take_blows().into_iter().next() {
            hit = Some(b);
            break;
        }
    }
    let b = hit.expect("the bandit attacked");
    eprintln!("bandit hits the player: {b:?}");
    assert_eq!((b.attacker, b.target), (bandit, player));
    assert_eq!(f.rt.combat_target(bandit), Some(player));
    assert!(f.rt.actor_value(player, "Health").expect("player") < full);
}

/// Follows an NPC's swings and bashes by its graph: each is to raise
/// `HitFrame` unless a stagger breaks it off.
struct Swings {
    id: GlobalFormId,
    /// The one under way: whether `HitFrame` came, and whether it counts.
    now: Option<(bool, bool)>,
    staggers: u32,
    /// Swings after the first stagger that raised `HitFrame`, and those
    /// that ran out without it.
    hit: u32,
    silent: u32,
    was: Phase,
    /// Swings and bashes begun; seconds since the last while free to
    /// swing, and the longest so.
    begun: u32,
    idle: f32,
    longest_idle: f32,
}

impl Swings {
    fn new(id: GlobalFormId) -> Swings {
        Swings {
            id,
            now: None,
            staggers: 0,
            hit: 0,
            silent: 0,
            was: Phase::Calm,
            begun: 0,
            idle: 0.0,
            longest_idle: 0.0,
        }
    }

    fn look(&mut self, f: &Fight) {
        let Some(phase) = f.driver.combat.fighter(self.id).map(|x| x.phase) else {
            return;
        };
        let a = f.driver.animator(self.id).expect("graph");
        let swinging = |p| matches!(p, Phase::Attacking { .. } | Phase::Bashing { .. });
        if phase == Phase::Staggered && self.was != Phase::Staggered {
            self.staggers += 1;
        }
        // From the first swing on: the draw and the walk up do not count.
        if swinging(phase) || phase == Phase::Staggered || self.begun == 0 {
            self.idle = 0.0;
        } else {
            self.idle += DT;
            self.longest_idle = self.longest_idle.max(self.idle);
        }
        if swinging(phase) && !swinging(self.was) {
            self.begun += 1;
            // Not counted: one begun while a shout plays (a centurion's
            // breath), whose graph takes no attack until it ends.
            let shout = a.states().iter().any(|s| s == "Shout_State");
            self.now = Some((false, self.staggers > 0 && !shout));
        }
        if let Some((hit, _)) = &mut self.now {
            *hit |= a.raised("HitFrame");
        }
        if !swinging(phase)
            && let Some((hit, counts)) = self.now.take()
            && counts
        {
            if hit {
                self.hit += 1;
            } else if phase != Phase::Staggered {
                self.silent += 1;
                eprintln!(
                    "{}: a swing with no HitFrame, {:?}",
                    f.name(self.id),
                    a.states()
                );
            }
        }
        self.was = phase;
    }

    fn check(&self, name: &str) {
        eprintln!(
            "{name}: {} staggers, {} swings after them hit, {} did not",
            self.staggers, self.hit, self.silent
        );
        assert!(self.staggers > 0, "{name} was never staggered");
        assert!(self.hit >= 3, "{name} swung again after a stagger");
        assert_eq!(self.silent, 0, "{name} swung without its clip");
        self.check_busy(name);
    }

    /// It never stood long in the fight without a swing.
    fn check_busy(&self, name: &str) {
        eprintln!(
            "{name}: {} swings, at most {:.1} s without one",
            self.begun, self.longest_idle
        );
        assert!(
            self.longest_idle < 15.0,
            "{name} stopped swinging for {:.1} s",
            self.longest_idle
        );
    }
}

/// Makes `id` outlast a long fight.
pub(crate) fn hardy(f: &mut Fight, id: GlobalFormId) {
    f.rt.vm_mut().call_method(
        ObjRef::new(form_handle(id), "Actor"),
        "ModActorValue",
        vec![Value::from("Health"), Value::Float(5000.0)],
    );
    f.rt.run_ops(100_000);
}

/// A guard and a bandit fight for a minute and a half, staggering each
/// other: every swing after a stagger still plays (#305).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn npcs_keep_swinging_after_a_stagger() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    hardy(&mut f, guard);
    hardy(&mut f, bandit);
    f.driver.combat.start(guard, bandit);
    let mut swings = [Swings::new(guard), Swings::new(bandit)];
    for _ in 0..(90.0 / DT) as usize {
        f.tick();
        swings.iter_mut().for_each(|s| s.look(&f));
    }
    swings[0].check("guard");
    swings[1].check("bandit");
}

/// Creatures whose graphs end a stagger unarmed: a placed reference and
/// its race.
const UNARMED_BY_A_STAGGER: [(u32, &str); 7] = [
    // LvlDraugrMelee1HFemale, Bleak Falls Barrow.
    (0x0f4a39, "DraugrRace"),
    // LvlSkeletonMeleeMixed, Brittleshin Pass.
    (0x082278, "SkeletonRace"),
    // LvlFalmerAmbushMelee, Kagrenzel.
    (0x023565, "FalmerRace"),
    // LvlDwarvenSphereAmbush, Alftand.
    (0x0927a2, "DwarvenSphereRace"),
    // LvlDwarvenCenturionAmbush, Mzinchaleft. (MS04's vision centurion runs a
    // package that ignores combat.)
    (0x0a2d05, "DwarvenCenturionRace"),
    // dunPOIAggroTroll1024.
    (0x03e972, "TrollRace"),
    // LvlSprigganAmbush, Shroud Hearth.
    (0x0ec332, "SprigganRace"),
];

/// A leveled draugr, skeleton, falmer, Dwarven sphere and centurion, a
/// troll and a spriggan, whose graphs end a stagger unarmed: each takes its
/// weapon out again and every swing after plays (#315). The draugr is of
/// the race it is drawn with.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn creatures_keep_swinging_after_a_stagger() {
    let Some(data) = data_dir() else { return };
    for (reference, race) in UNARMED_BY_A_STAGGER {
        let mut f = fight_of(&data, None, Some(reference));
        let (foe, bandit) = (f.guard.reference, f.bandit.reference);
        let of = f.rt.actor_race(foe).expect("race");
        assert_eq!(edid(&f.setup.world, of), race);
        hardy(&mut f, foe);
        hardy(&mut f, bandit);
        f.driver.combat.start(foe, bandit);
        let mut swings = Swings::new(foe);
        for _ in 0..(90.0 / DT) as usize {
            f.tick();
            swings.look(&f);
        }
        swings.check(race);
    }
}

/// Staggers `reference` as soon as it has its weapon out, before its
/// first swing or shot: its graph has it armed again well before the
/// equip's safeguard of 6 s, and it then attacks (a `ranged` one looses an
/// arrow).
fn staggered_before_its_first_attack(data: &Path, reference: u32, race: &str, ranged: bool) {
    let mut f = fight_of(data, None, Some(reference));
    let (foe, bandit) = (f.guard.reference, f.bandit.reference);
    let of = f.rt.actor_race(foe).expect("race");
    assert_eq!(edid(&f.setup.world, of), race);
    hardy(&mut f, foe);
    hardy(&mut f, bandit);
    if ranged {
        // The bow alone: it shoots at any range.
        let mut gear = f.driver.combat.gear(foe).expect("gear").clone();
        gear.weapon = None;
        gear.left = None;
        f.driver.combat.set_gear(foe, gear);
    }
    f.driver.combat.start(foe, bandit);
    let phase = |f: &Fight| f.driver.combat.fighter(foe).map(|x| x.phase);
    let mut ready = false;
    for _ in 0..(20.0 / DT) as usize {
        f.tick();
        ready = phase(&f) == Some(Phase::Ready);
        if ready {
            break;
        }
    }
    assert!(ready, "{race} never drew");
    f.driver.combat.stagger_actor(foe);
    // The draw under way and the longest: the bandit may stagger it again,
    // and it then takes its weapon out once more.
    let (mut drawing, mut longest, mut free) = (0.0f32, 0.0f32, None);
    let mut attacked = false;
    for frame in 0..(30.0 / DT) as usize {
        f.tick();
        let now = phase(&f).expect("fighter");
        if now == Phase::Drawing {
            drawing += DT;
            longest = longest.max(drawing);
        } else {
            drawing = 0.0;
            if now != Phase::Staggered {
                free.get_or_insert(frame as f32 * DT);
            }
        }
        let a = f.driver.animator(foe).expect("graph");
        attacked = if ranged {
            a.states().iter().any(|s| s == "Bow_Release")
        } else {
            matches!(now, Phase::Attacking { .. }) && a.raised("HitFrame")
        };
        if attacked {
            break;
        }
    }
    eprintln!("{race}: free after {free:?}, {longest:.1} s drawing at most");
    assert!(longest > 0.0, "{race} took nothing out again");
    assert!(longest < 5.5, "{race} stood for {longest:.1} s");
    assert!(attacked, "{race} did not attack after the stagger");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn creatures_staggered_before_their_first_swing_are_soon_armed() {
    let Some(data) = data_dir() else { return };
    for (reference, race) in UNARMED_BY_A_STAGGER {
        staggered_before_its_first_attack(&data, reference, race, false);
    }
}

/// An archer's graph takes none of its race's attacks while the bow is in
/// hand: the start of a shot tells it is armed again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_draugr_archer_is_soon_armed_again_after_a_stagger() {
    let Some(data) = data_dir() else { return };
    // LvlDraugrMissileMaleHoldPosition256, Dead Men's Respite.
    staggered_before_its_first_attack(&data, 0x06_2840, "DraugrRace", true);
}

/// The same against the player, who staggers the bandit with power attacks
/// and bashes.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_keeps_swinging_at_the_player_after_a_stagger() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    outfit(&mut f, &[("IronSword", 1), ("ArmorIronShield", 1)]);
    hardy(&mut f, me);
    hardy(&mut f, bandit);
    let feet = f.driver.ai.actor(bandit).expect("bandit").feet() - Vec3::X * 70.0;
    f.player = feet;
    let mut swings = Swings::new(bandit);
    for frame in 0..(60.0 / DT) as usize {
        let to = f.driver.ai.actor(bandit).expect("bandit").feet() - f.player;
        let yaw = to.y.atan2(to.x);
        f.driver.combat.player.yaw = yaw;
        // Every seven seconds a power attack, then a bash.
        let at = frame % (7.0 / DT) as usize;
        if at == 0 || at == (3.5 / DT) as usize {
            f.rt.restore_actor_value(me, "Stamina", 1000.0);
            f.driver.combat.player_block(&f.rt, at != 0);
            f.driver.player_attack(&mut f.rt, f.player, yaw, at == 0);
            f.driver.combat.player_block(&f.rt, false);
        }
        f.tick();
        swings.look(&f);
    }
    swings.check("bandit");
}

/// Saved mid-fight and loaded into a fresh runtime, the fight goes on:
/// the actor values and combat targets come back, nobody leaves combat on
/// the first frames, and one of them still dies.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fight_saved_midway_goes_on_after_a_load() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.combat.start(guard, bandit);
    let mut blows = 0;
    for _ in 0..(120.0 / DT) as usize {
        f.tick();
        blows += f.driver.combat.take_blows().len();
        if blows >= 2 {
            break;
        }
    }
    assert!(blows >= 2, "the fight started");
    assert!(!f.rt.is_dead(guard) && !f.rt.is_dead(bandit));
    let world = Arc::clone(&f.setup.world);
    let save = sky_save::SaveGame {
        runtime: f.rt.snapshot(),
        ..Default::default()
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    let log = GameLog::new(None).expect("log");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        sky_game::boot::VfsScripts(Arc::clone(&f.setup.vfs)),
        log,
    );
    rt.restore(&back.runtime);
    for (id, name) in [(guard, "Health"), (bandit, "Health"), (guard, "Stamina")] {
        assert_eq!(
            rt.actor_value(id, name),
            f.rt.actor_value(id, name),
            "{name}"
        );
    }
    let targets = [f.rt.combat_target(guard), f.rt.combat_target(bandit)];
    assert_eq!(targets, [Some(bandit), Some(guard)]);
    assert_eq!([rt.combat_target(guard), rt.combat_target(bandit)], targets);
    // The loaded game takes over (the AI keeps running, as the viewer's).
    f.rt = rt;
    for _ in 0..30 {
        f.tick();
        assert_eq!(
            [f.rt.combat_target(guard), f.rt.combat_target(bandit)],
            targets,
            "still fighting"
        );
    }
    for _ in 0..(120.0 / DT) as usize {
        f.tick();
        if f.rt.is_dead(guard) || f.rt.is_dead(bandit) {
            break;
        }
    }
    assert!(f.rt.is_dead(guard) || f.rt.is_dead(bandit), "one died");
}

/// Every weapon type draws and sheathes in the vanilla graph, and the
/// sheathe ends (the two-handed and bow unequip clips are Loop mode in
/// vanilla; they must not keep playing).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_weapon_type_draws_and_sheathes_once() {
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let project = Arc::clone(
        f.driver
            .animator(f.guard.reference)
            .expect("graph")
            .project(),
    );
    let names = |a: &sky_game::animation::Animator| -> Vec<String> {
        a.clips()
            .iter()
            .filter(|c| c.weight > 0.01)
            .map(|c| {
                let p = a.project().animation_path(c.animation).unwrap_or_default();
                p.rsplit('/').next().unwrap_or_default().to_owned()
            })
            .collect()
    };
    for hand in [1u8, 2, 3, 4, 5, 6, 7, 8] {
        let mut a = sky_game::animation::Animator::new(Arc::clone(&project), 0.0);
        let run = |a: &mut sky_game::animation::Animator, secs: f32, event: &str| {
            let mut at = None;
            for i in 0..(secs / DT) as usize {
                a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
                if at.is_none() && a.raised(event) {
                    at = Some(i as f32 * DT);
                }
            }
            at
        };
        a.set_variable("iRightHandType", f32::from(hand));
        a.set_variable("iLeftHandType", 0.0);
        a.set_variable("bAttached", 1.0);
        a.set_variable("currentDefaultState", 10.0);
        a.send_event("WeapEquip");
        let drawn = run(&mut a, 3.0, "weaponDraw");
        let held = names(&a);
        a.set_variable("bAttached", 0.0);
        a.send_event("Unequip");
        let sheathed = run(&mut a, 3.0, "weaponSheathe");
        let after = names(&a);
        // Long after, nothing of the sheathe plays.
        run(&mut a, 5.0, "weaponSheathe");
        let later = names(&a);
        eprintln!(
            "type {hand}: draw at {drawn:?} -> {held:?}; sheathe at {sheathed:?} -> {after:?}; later {later:?}"
        );
        assert!(drawn.is_some(), "type {hand} draws");
        assert!(sheathed.is_some(), "type {hand} sheathes");
        assert!(
            later.iter().all(|c| !c.contains("unequip")),
            "type {hand} still sheathing: {later:?}"
        );
    }
}

/// The glow of a weapon hung from a hand is where the update that asked
/// for it then poses the hand, not where it was when asked.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_hung_glow_is_on_the_weapon_of_the_same_frame() {
    use sky_render::{Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let mut scene = Scene::new(f.setup.vfs.clone(), 4);
    let actor = sky_game::adapt::actor_instance(&f.guard);
    let key = actor.model.clone();
    let start = actor.transform;
    scene.add_instances(vec![actor]);
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    scene.update(&mut renderer, 0);
    let before = scene.actor_node_world(&key, "weapon").expect("hand");
    scene.set_model_membrane(7, "meshes/x.nif", before, false, Default::default());
    scene.hang_model_membrane(7, &key, "weapon");
    // The actor steps aside in the same frame.
    let step = glam::Mat4::from_translation(Vec3::new(40.0, 0.0, 0.0));
    scene.set_actor_motion(&key, step * start, None);
    scene.update(&mut renderer, 0);
    let hand = scene.actor_node_world(&key, "weapon").expect("hand");
    assert!((hand.w_axis - before.w_axis).length() > 30.0, "moved");
    assert_eq!(scene.model_membrane_transform(7), Some(hand));
}

const SIZE: (u32, u32) = (1280, 720);

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save_png(path: &Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

/// Pictures of the guard with its weapon sheathed, drawn, and mid-swing,
/// to look at.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_a_drawn_weapon_and_a_swing() {
    use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(f.setup.vfs.clone(), 4);
    // The cell without its other bandits (they would stand in the way).
    let bandit_key = sky_game::adapt::actor_key(f.bandit.reference);
    scene.add_instances(
        f.setup
            .instances
            .iter()
            .filter(|i| i.actor.is_none() || i.model == bandit_key)
            .cloned()
            .collect::<Vec<_>>(),
    );
    scene.add_instances(vec![sky_game::adapt::actor_instance(&f.guard)]);
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    let guard = f.guard.reference;
    let dir = out_dir();
    let mut shoot = |f: &mut Fight, scene: &mut Scene, label: &str| {
        for (key, m, pose) in f.driver.motions() {
            scene.set_actor_motion(key, m, pose);
        }
        for (key, drawn) in f.driver.take_weapon_changes() {
            scene.set_actor_weapon_drawn(key, drawn);
        }
        scene.update(&mut renderer, 0);
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(60)));
        scene.update(&mut renderer, 0);
        let a = f.driver.ai.actor(guard).expect("guard");
        let foe = f
            .driver
            .ai
            .actor(f.bandit.reference)
            .map_or(a.feet() + Vec3::X, |b| b.feet());
        // From the side away from the bandit, a little behind the guard
        // (the sheath hangs at its left hip, the sword in its right hand).
        let away = (a.feet() - foe).with_z(0.0).normalize_or(Vec3::X);
        let left = Vec3::new(-away.y, away.x, 0.0);
        let side = (away * 0.8 + left * 0.6).normalize();
        let camera = FlyCamera {
            position: a.feet() + side * 160.0 + Vec3::Z * 100.0,
            yaw: (-side.y).atan2(-side.x),
            pitch: -0.2,
            ..FlyCamera::default()
        };
        let plan = scene.frame_plan(camera.position);
        renderer.render(
            &target.view,
            SIZE,
            &camera,
            &f.setup.lighting,
            &plan,
            wgpu::Color::BLACK,
        );
        let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
        let path = dir.join(format!("combat-{label}.png"));
        save_png(&path, &px);
        let clips: Vec<String> = f
            .driver
            .animator(guard)
            .map(|anim| {
                anim.clips()
                    .iter()
                    .map(|c| {
                        let p = anim
                            .project()
                            .animation_path(c.animation)
                            .unwrap_or_default();
                        format!(
                            "{} t {:.2} w {:.2}",
                            p.rsplit('/').next().unwrap_or_default(),
                            c.time,
                            c.weight
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        eprintln!("{label}: {clips:?} -> {}", path.display());
    };
    for _ in 0..30 {
        f.tick();
    }
    shoot(&mut f, &mut scene, "sheathed");
    f.driver.combat.start(guard, f.bandit.reference);
    let mut drawn = false;
    let mut swung = false;
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        let phase = f.driver.combat.fighter(guard).map(|x| x.phase);
        if !drawn && phase == Some(Phase::Ready) && f.driver.combat.fighter(guard).unwrap().drawn {
            // Let the draw settle into the ready idle.
            for _ in 0..20 {
                f.tick();
            }
            shoot(&mut f, &mut scene, "drawn");
            drawn = true;
        }
        if drawn
            && let Some(Phase::Attacking { .. }) = phase
            && f.driver.animator(guard).is_some_and(|a| {
                a.clips().first().is_some_and(|c| {
                    c.time > 0.25
                        && a.project()
                            .animation_path(c.animation)
                            .is_some_and(|p| p.to_ascii_lowercase().contains("attack"))
                })
            })
        {
            shoot(&mut f, &mut scene, "swing");
            swung = true;
            break;
        }
    }
    assert!(drawn && swung, "drawn {drawn} swung {swung}");
    // Its shield raised (the guard gets health to last until it blocks).
    f.rt.set_actor_value(guard, "Health", 5000.0);
    f.rt.set_actor_value(f.bandit.reference, "Health", 5000.0);
    let mut blocked = false;
    // A block is a chance taken while the foe's swing is yet to hit
    // (a fraction of a second each): it may take a few minutes.
    for _ in 0..(600.0 / DT) as usize {
        f.tick();
        if f.driver.combat.fighter(guard).map(|x| x.phase) == Some(Phase::Blocking) {
            for _ in 0..25 {
                f.tick();
            }
            shoot(&mut f, &mut scene, "shield-block");
            blocked = true;
            break;
        }
    }
    assert!(blocked, "the guard raised its shield");
    // Its bow: the bandit gone, it shoots the player from afar.
    let me = f.rt.player();
    f.driver.remove_actor(f.bandit.reference);
    f.rt.set_actor_value(me, "Health", 5000.0);
    f.player = f.driver.ai.actor(guard).expect("guard").feet() + Vec3::X * 1500.0;
    f.driver.combat.start(guard, me);
    let mut aimed = 0;
    let mut bow = false;
    for _ in 0..(60.0 / DT) as usize {
        f.tick();
        if f.driver.combat.fighter(guard).map(|x| x.phase) == Some(Phase::Aiming) {
            aimed += 1;
        } else {
            aimed = 0;
        }
        // Two seconds into the draw: the bow is drawn.
        if aimed == 120 {
            shoot(&mut f, &mut scene, "bow-drawn");
            bow = true;
            break;
        }
    }
    assert!(bow, "the guard drew its bow");
    assert_eq!(
        scene.actor_weapon_drawn(&sky_game::adapt::actor_key(guard)),
        Some(1)
    );
}

// --- Combat part 2a (#103): the player's gear, shields, bows ---

/// The clips playing on an actor, by file name.
fn clips(f: &Fight, id: GlobalFormId) -> Vec<String> {
    let a = f.driver.animator(id).expect("graph");
    a.clips()
        .iter()
        .filter(|c| c.weight > 0.01)
        .map(|c| {
            let p = a.project().animation_path(c.animation).unwrap_or_default();
            p.rsplit('/').next().unwrap_or_default().to_owned()
        })
        .collect()
}

/// Gives the player `items` (editor ids and counts) and equips them.
fn outfit(f: &mut Fight, items: &[(&str, u32)]) -> Vec<GlobalFormId> {
    let world = Arc::clone(&f.setup.world);
    let me = f.rt.player();
    let ids: Vec<GlobalFormId> = items
        .iter()
        .map(|&(name, n)| {
            let id = sky_game::player::find_item(&world, name)
                .unwrap_or_else(|| panic!("no item {name}"));
            assert_eq!(f.rt.add_item(me, id, n), n);
            sky_game::inventory::equip(&*world, &mut f.rt, me, id).expect("equips");
            id
        })
        .collect();
    f.tick();
    ids
}

/// UESP armor of the bandit: rating by skill, 0.12% a point, 3% a piece.
fn bandit_armor(f: &Fight) -> f32 {
    let t = &f.bandit;
    let light = f.rt.actor_value(t.reference, "LightArmor").unwrap();
    let heavy = f.rt.actor_value(t.reference, "HeavyArmor").unwrap();
    let (mut rating, mut pieces) = (0.0, 0.0);
    for a in t.appearance.armor.iter().filter(|a| a.armor_type != 2) {
        let skill = if a.armor_type == 1 { heavy } else { light };
        rating += (a.rating as f32 / 100.0 * (1.0 + 1.5 * skill / 100.0)).ceil();
        pieces += 1.0;
    }
    ((rating * 0.12 + 3.0 * pieces) / 100.0f32).min(0.8)
}

/// Every vanilla `AMMO` decodes and names a `PROJ` that flies; the iron
/// arrow and its projectile hold the values UESP lists.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_ammunition_has_a_projectile_that_flies() {
    use sky_world::actors::{ActorRecords, Form};
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "EmbershardMine01").expect("load");
    let world = &setup.world;
    let t = Instant::now();
    let ammo = world.ids_with_signature(*b"AMMO");
    let (mut arrows, mut bolts, mut speeds) = (0, 0, Vec::new());
    for &id in &ammo {
        let Some(Form::Ammo(a)) = world.form(id) else {
            panic!("{} does not decode", edid(world, id));
        };
        assert!(
            a.damage.is_finite() && a.damage >= 0.0,
            "{}",
            edid(world, id)
        );
        if a.bolt {
            bolts += 1;
        } else {
            arrows += 1;
        }
        let Some(p) = a.projectile else { continue };
        let Some(Form::Projectile(p)) = world.form(p) else {
            panic!("{}: its projectile does not decode", edid(world, id));
        };
        assert!(
            p.speed.is_finite() && p.gravity.is_finite(),
            "{}",
            edid(world, id)
        );
        speeds.push(p.speed);
    }
    let projectiles = world.ids_with_signature(*b"PROJ");
    for &id in &projectiles {
        assert!(
            matches!(world.form(id), Some(Form::Projectile(_))),
            "{}",
            edid(world, id)
        );
    }
    eprintln!(
        "{} AMMO ({arrows} arrows, {bolts} bolts), {} PROJ, reduced in {:.2?}; arrow speeds {:?}..{:?}",
        ammo.len(),
        projectiles.len(),
        t.elapsed(),
        speeds.iter().copied().fold(f32::INFINITY, f32::min),
        speeds.iter().copied().fold(0.0, f32::max),
    );
    assert!(arrows > 20 && bolts >= 2, "{arrows} arrows, {bolts} bolts");
    let iron = sky_game::player::find_item(world, "IronArrow").expect("IronArrow");
    let Some(Form::Ammo(a)) = world.form(iron) else {
        panic!("iron arrow")
    };
    // UESP: iron arrow, damage 8.
    assert_eq!((a.damage, a.bolt), (8.0, false));
    let Some(Form::Projectile(p)) = world.form(a.projectile.expect("projectile")) else {
        panic!("iron arrow projectile")
    };
    eprintln!("iron arrow: {a:?}\n  flies as {p:?}");
    assert!(p.speed > 1000.0 && p.gravity > 0.0, "{p:?}");
    assert!(p.model.as_deref().is_some_and(|m| m.ends_with(".nif")));
    // UESP: hunting bow, damage 7, speed 0.9375.
    let bow = sky_game::player::find_item(world, "HuntingBow").expect("HuntingBow");
    let Some(Form::Weapon(w)) = world.form(bow) else {
        panic!("hunting bow")
    };
    assert_eq!((w.damage, w.animation_type, w.speed), (7, 7, 0.9375));
    assert!(w.shoots(&a));
}

/// The player with an iron sword and shield against the bandit: its
/// swing, its shield block and its bash, each against the UESP numbers.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_fights_a_bandit_with_sword_and_shield() {
    use sky_game::combat::BlowKind;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    outfit(&mut f, &[("IronSword", 1), ("ArmorIronShield", 1)]);
    let gear = f.driver.combat.gear(me).expect("gear").clone();
    let shield = gear.shield().expect("the shield");
    // UESP: iron sword 7 damage, iron shield 20 armor.
    assert_eq!(gear.weapon.as_ref().map(|w| w.info.damage), Some(7));
    assert_eq!(shield.rating, 2000);
    let one_handed = f.rt.actor_value(me, "OneHanded").unwrap();
    let block = f.rt.actor_value(me, "Block").unwrap();
    let heavy = f.rt.actor_value(me, "HeavyArmor").unwrap();
    eprintln!("player: One-handed {one_handed}, Block {block}, Heavy Armor {heavy}");
    let at = f.driver.ai.actor(bandit).expect("bandit").feet();
    let feet = at - Vec3::X * 70.0;
    f.player = feet;
    // The swing.
    let b = f
        .driver
        .player_attack(&mut f.rt, feet, 0.0, false)
        .expect("in reach");
    f.driver.combat.take_blows();
    let raw = 7.0 * (1.0 + one_handed / 200.0);
    let armor = bandit_armor(&f);
    eprintln!(
        "swing: {b:?} (want {raw} raw, {} after armor)",
        raw * (1.0 - armor)
    );
    assert!((b.raw - raw).abs() < 1e-3 && (b.damage - raw * (1.0 - armor)).abs() < 1e-3);
    // The block: the bandit's blows land on the shield.
    assert!(f.driver.combat.player_block(&f.rt, true));
    let [_, scaling, mult, power_mult, max] = f.block;
    // The player's own armor: its shield, by the player's formula.
    let own = ((20.0f32 * (1.0 + 0.4 * heavy / 100.0)).ceil() * 0.12 + 3.0) / 100.0;
    let mut blocked = 0;
    for _ in 0..(60.0 / DT) as usize {
        let to = f.driver.ai.actor(bandit).expect("bandit").feet() - f.player;
        f.driver.combat.player.yaw = to.y.atan2(to.x);
        f.tick();
        for b in f.driver.combat.take_blows() {
            assert_eq!(
                (b.attacker, b.target, b.kind),
                (bandit, me, BlowKind::Melee)
            );
            assert!(b.blocked, "{b:?}");
            let share = ((0.45 + scaling * 20.0 * (1.0 + block * mult / 100.0) / 100.0)
                * if b.power { power_mult } else { 1.0 })
            .min(max);
            let want = b.raw * (1.0 - own) * (1.0 - share);
            eprintln!(
                "blocked: raw {:.2} -> {:.2} (want {want:.2}; shield takes {:.1}%, armor {:.1}%)",
                b.raw,
                b.damage,
                share * 100.0,
                own * 100.0
            );
            assert!((b.damage - want).abs() < 1e-3, "{b:?} want {want}");
            blocked += 1;
        }
        if blocked >= 2 {
            break;
        }
    }
    assert!(blocked >= 2, "the bandit hit the shield");
    // The bash: attacking with the block up.
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    let stamina = f.rt.actor_value(me, "Stamina").unwrap();
    let to = f.driver.ai.actor(bandit).expect("bandit").feet() - f.player;
    let b = f
        .driver
        .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), false)
        .expect("in bash reach");
    f.driver.combat.take_blows();
    // Half the shield's rating x (0.1 + Block / 100 x 0.15), less armor.
    let raw = 10.0 * (0.1 + block / 100.0 * 0.15);
    eprintln!("bash: {b:?} (want {raw} raw)");
    assert_eq!(b.kind, BlowKind::Bash);
    assert!((b.raw - raw).abs() < 1e-3 && (b.damage - raw * (1.0 - armor)).abs() < 1e-3);
    assert!((f.rt.actor_value(me, "Stamina").unwrap() - (stamina - 35.0)).abs() < 1e-3);
    // With `PowerBashPerk`, the key held: three times the damage, for
    // `fStaminaPowerBashBase`.
    assert!(f.rt.add_perk(me, GlobalFormId::new(0, 0x05_8f67)));
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    let to = f.driver.ai.actor(bandit).expect("bandit").feet() - f.player;
    let b = f
        .driver
        .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), true)
        .expect("in bash reach");
    f.driver.combat.take_blows();
    assert!(b.power && (b.raw - 3.0 * raw).abs() < 1e-3, "{b:?}");
    assert!((f.rt.actor_value(me, "Stamina").unwrap() - (stamina - 55.0)).abs() < 1e-3);
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    f.rt.remove_perk(me, GlobalFormId::new(0, 0x05_8f67));
    let stamina = f.rt.actor_value(me, "Stamina").unwrap();
    let b = f
        .driver
        .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), true);
    assert!(b.is_none_or(|b| !b.power));
    f.driver.combat.take_blows();
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    assert!(stamina > 0.0);
    assert_eq!(
        f.driver.combat.fighter(bandit).expect("fighter").phase,
        Phase::Staggered
    );
    f.tick();
    eprintln!("bashed bandit plays {:?}", clips(&f, bandit));
}

/// Fighting Stance: a one-handed power attack costs a quarter less
/// stamina. The perk checks the weapon's type on its tab 1.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn fighting_stance_makes_a_one_handed_power_attack_cheaper() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    f.driver.remove_actor(bandit);
    let me = f.rt.player();
    outfit(&mut f, &[("IronSword", 1)]);
    let weight = f
        .driver
        .combat
        .gear(me)
        .and_then(|g| g.weapon.as_ref())
        .map(|w| w.info.weight)
        .expect("the sword");
    let full = sky_game::combat::power_attack_cost(weight);
    let spent = |f: &mut Fight| {
        f.rt.restore_actor_value(me, "Stamina", 1000.0);
        let before = f.rt.actor_value(me, "Stamina").unwrap();
        let feet = f.player;
        f.driver.player_attack(&mut f.rt, feet, 0.0, true);
        f.driver.combat.take_blows();
        before - f.rt.actor_value(me, "Stamina").unwrap()
    };
    let unperked = spent(&mut f);
    assert!((unperked - full).abs() < 1e-3, "{unperked} want {full}");
    let perk = f.rt.find_perk("FightingStance").expect("FightingStance");
    assert!(f.rt.add_perk(me, perk));
    let perked = spent(&mut f);
    eprintln!("power attack with an iron sword: {unperked} stamina, {perked} with Fighting Stance");
    assert!(
        (perked - full * 0.75).abs() < 1e-3,
        "{perked} want {}",
        full * 0.75
    );
}

/// A critical hit adds the weapon's `CRDT` damage past armor, Bone
/// Breaker takes 75% off a mace's armor share, and Hack and Slash makes a
/// war axe's target bleed (its conditions ask `IsUndead`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn critical_hits_and_the_perks_that_reach_a_blow() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    hardy(&mut f, bandit);
    let at = f.driver.ai.actor(bandit).expect("bandit").feet();
    let feet = at - Vec3::X * 70.0;
    f.player = feet;
    let swing = |f: &mut Fight| {
        let b = f
            .driver
            .player_attack(&mut f.rt, feet, 0.0, false)
            .expect("in reach");
        f.driver.combat.take_blows();
        b
    };
    outfit(&mut f, &[("IronMace", 1)]);
    let mace = f.driver.combat.gear(me).and_then(|g| g.weapon.as_ref());
    let bonus = f32::from(mace.expect("the mace").info.crit_damage);
    assert!(bonus > 0.0);
    let armor = bandit_armor(&f);
    let plain = swing(&mut f);
    assert!(!plain.critical, "no perk, no chance: {plain:?}");
    let perk = f.rt.find_perk("BoneBreaker90").expect("BoneBreaker90");
    assert!(f.rt.add_perk(me, perk));
    f.rt.mod_actor_value(me, "CritChance", 100.0);
    let b = swing(&mut f);
    let want = b.raw * (1.0 - armor * 0.25) + bonus;
    assert!(b.critical && (b.damage - want).abs() < 1e-3, "{b:?} {want}");

    outfit(&mut f, &[("IronWarAxe", 1)]);
    let perk = f.rt.find_perk("HackAndSlash30").expect("HackAndSlash30");
    assert!(f.rt.add_perk(me, perk));
    swing(&mut f);
    // `PerkBleedingDamage`, 1 a second for 3 s with an iron axe.
    let bleeding = GlobalFormId::new(0, 0x000C_367A);
    let on = f.rt.active_effects(bandit);
    assert!(on.iter().any(|e| e.effect == bleeding), "{on:?}");
}

/// The player shoots the bandit with a hunting bow and iron arrows: the
/// draw, the arrow's flight by its `PROJ`, the damage, the arrow spent.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_shoots_a_bandit_with_a_hunting_bow() {
    use sky_game::combat::{BlowKind, NoShot};
    use sky_world::actors::{ActorRecords, Form};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    let ids = outfit(&mut f, &[("HuntingBow", 1), ("IronArrow", 3)]);
    let world = Arc::clone(&f.setup.world);
    let Some(Form::Ammo(arrow)) = world.form(ids[1]) else {
        panic!("iron arrow")
    };
    let Some(Form::Projectile(proj)) = world.form(arrow.projectile.expect("projectile")) else {
        panic!("projectile")
    };
    // Above the bandit and out of its sight (no walls in this test).
    let marksman = f.rt.actor_value(me, "Marksman").unwrap();
    let eye = f.player + Vec3::Z * 96.0;
    assert_eq!(f.driver.combat.player_draw(&f.rt), Ok(()));
    // UESP: 0.4 s to nock, then 1.66 s / 0.9375 to the full draw.
    let full = 0.4 + 1.66 / 0.9375;
    // The full draw first, at the bandit while it does not know of the
    // player: once it fights, its combat style sidesteps a drawn bow
    // (`avoid threat`), and a dodged arrow measures nothing.
    assert_eq!(f.driver.combat.player_draw(&f.rt), Ok(()));
    for _ in 0..((full + 0.1) / DT) as usize {
        f.tick();
    }
    f.driver.combat.take_blows();
    assert_eq!(f.rt.combat_target(bandit), None, "the bandit is unaware");
    let chest = |f: &Fight| f.driver.ai.actor(bandit).expect("bandit").feet() + Vec3::Z * 90.0;
    let aim = sky_game::archery::aim(eye, chest(&f), proj.speed, proj.gravity * 9.8 * 69.99125);
    let shot = f
        .driver
        .combat
        .player_loose(&mut f.rt, eye, aim)
        .expect("a shot");
    let raw = (7.0 + 8.0) * (1.0 + marksman / 200.0);
    eprintln!(
        "shot: {shot:?} (want {raw} raw at {} units/s); Archery {marksman}",
        proj.speed
    );
    assert_eq!((shot.power, shot.left), (1.0, 2));
    assert!((shot.raw - raw).abs() < 1e-3);
    assert_eq!(shot.speed, proj.speed);
    assert_eq!(f.rt.item_count(me, ids[1]), 2);
    let distance = (chest(&f) - eye).length();
    let mut flown = 0;
    let mut hit = None;
    for _ in 0..(5.0 / DT) as usize {
        f.tick();
        flown += 1;
        if let Some(b) = f.driver.combat.take_blows().into_iter().next() {
            hit = Some(b);
            break;
        }
    }
    let b = hit.expect("the arrow hit the bandit");
    let armor = bandit_armor(&f);
    eprintln!(
        "arrow: {distance:.0} units in {:.2} s; {b:?} (want {:.2})",
        flown as f32 * DT,
        raw * (1.0 - armor)
    );
    assert_eq!((b.attacker, b.target, b.kind), (me, bandit, BlowKind::Shot));
    assert!((b.damage - raw * (1.0 - armor)).abs() < 1e-3);
    let want = distance / proj.speed;
    assert!((flown as f32 * DT - want).abs() < 0.1, "flight {want} s");
    // Shot, the bandit fights the player.
    f.tick();
    assert_eq!(f.rt.combat_target(bandit), Some(me));
    // Let go before the full draw: a weaker shot.
    assert_eq!(f.driver.combat.player_draw(&f.rt), Ok(()));
    for _ in 0..((full - 0.2) / DT) as usize {
        f.tick();
    }
    let toward = (chest(&f) - eye).normalize();
    let early = f
        .driver
        .combat
        .player_loose(&mut f.rt, eye, toward)
        .expect("a shot");
    assert!(early.power < 1.0 && early.power > 0.8, "{early:?}");
    assert!(early.speed < proj.speed, "{early:?}");
    assert_eq!(early.left, 1);
    // The last arrow, then none.
    assert_eq!(f.driver.combat.player_draw(&f.rt), Ok(()));
    for _ in 0..(1.0 / DT) as usize {
        f.tick();
    }
    let last = f
        .driver
        .combat
        .player_loose(&mut f.rt, eye, Vec3::Z)
        .expect("a shot");
    assert_eq!(last.left, 0);
    assert_eq!(f.driver.combat.player_draw(&f.rt), Err(NoShot::NoAmmo));
}

/// A guard carries a bow, arrows, a sword and a shield: far from its
/// target it shoots, with the bow in hand and the bow's clips playing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guard_shoots_from_afar_with_its_bow() {
    use sky_game::combat::BlowKind;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(bandit);
    let me = f.rt.player();
    let (bow, ammo) = f
        .guard
        .appearance
        .ranged
        .clone()
        .expect("a guard has a bow");
    eprintln!(
        "guard: bow {} damage {} speed {}, {} damage {} ({:?}); melee {:?}; shield {}",
        edid(&f.setup.world, bow.form),
        bow.info.damage,
        bow.info.speed,
        edid(&f.setup.world, ammo.form),
        ammo.info.damage,
        ammo.projectile.as_ref().map(|p| (p.speed, p.gravity)),
        f.guard
            .appearance
            .weapon
            .as_ref()
            .map(|w| edid(&f.setup.world, w.form)),
        f.guard.appearance.armor.iter().any(|a| a.is_shield()),
    );
    assert!(f.driver.combat.gear(guard).expect("gear").can_shoot());
    // The player 1200 units off, level with the guard; a lot of health.
    let at = f.driver.ai.actor(guard).expect("guard").feet();
    f.player = at + Vec3::X * 1200.0;
    f.rt.set_actor_value(me, "Health", 5000.0);
    f.driver.combat.config.npc_spread = 0.0;
    f.driver.combat.start(guard, me);
    let marksman = f.rt.actor_value(guard, "Marksman").unwrap();
    // Guards hit the player a quarter harder (their perk).
    assert_eq!(perk_damage(&f, guard, me), 1.25);
    let raw = (f32::from(bow.info.damage) + ammo.info.damage) * (1.0 + marksman / 50.0) * 1.25;
    let mut hands = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut shots = Vec::new();
    let mut times = Vec::new();
    let mut most = 0;
    // The arrow on its string: put on and let go, and on at times.
    let (mut nocked, mut arrows_put_on) = (false, 0);
    for _ in 0..(40.0 / DT) as usize {
        times.push(f.tick());
        most = most.max(f.driver.combat.arrows().len());
        hands.extend(f.driver.take_weapon_changes().into_iter().map(|c| c.1));
        let now = f.driver.animator(guard).expect("graph").mix().nocked();
        arrows_put_on += usize::from(now && !nocked);
        nocked = now;
        for c in clips(&f, guard) {
            if !seen.contains(&c) {
                seen.push(c);
            }
        }
        for b in f.driver.combat.take_blows() {
            eprintln!("guard's arrow: {b:?} (want {raw:.2} raw)");
            assert_eq!((b.attacker, b.target, b.kind), (guard, me, BlowKind::Shot));
            assert!((b.raw - raw).abs() < 1e-3, "{b:?}");
            shots.push(b);
        }
        if shots.len() >= 3 {
            break;
        }
    }
    let mean = times.iter().sum::<Duration>() / times.len().max(1) as u32;
    eprintln!(
        "{} shots in {:.1} s; hands {hands:?}; clips {seen:?}; AI tick mean {:.3} ms, max {:.3} ms, {most} arrows at most",
        shots.len(),
        times.len() as f32 * DT,
        mean.as_secs_f64() * 1e3,
        times.iter().max().unwrap().as_secs_f64() * 1e3,
    );
    assert!(shots.len() >= 3, "the guard shot the player");
    assert!(arrows_put_on >= 3, "{arrows_put_on} arrows on the string");
    assert_eq!(hands.first(), Some(&Some(1)), "the bow in hand");
    // The graph's own draw and release play.
    for clip in ["bow_idleheld.hkx", "bow_drawlight.hkx", "bow_release.hkx"] {
        assert!(seen.iter().any(|c| c == clip), "{clip} of {seen:?}");
    }
    assert!(
        !seen.iter().any(|c| c.starts_with("1hm_attack")),
        "{seen:?}"
    );
    let stood = f.driver.ai.actor(guard).expect("guard").feet();
    assert!(stood.distance(at) < 200.0, "it shoots from where it stands");
    // The player walks up: it changes to its sword.
    f.player = stood + Vec3::X * 150.0;
    let mut melee = None;
    for _ in 0..(40.0 / DT) as usize {
        f.tick();
        hands.extend(f.driver.take_weapon_changes().into_iter().map(|c| c.1));
        melee = f
            .driver
            .combat
            .take_blows()
            .into_iter()
            .find(|b| b.kind != BlowKind::Shot);
        if melee.is_some() {
            break;
        }
    }
    eprintln!(
        "up close: {melee:?}; hands {hands:?}; clips {:?}",
        clips(&f, guard)
    );
    assert!(melee.is_some(), "the guard took its sword");
    assert_eq!(hands.last(), Some(&Some(0)));
}

/// On Legendary the bandit's blows count three times; the player dies of
/// them (it is not essential), and the bandit's fight is over.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_dies_to_a_bandit_on_legendary() {
    use sky_game::combat::Difficulty;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    let me = f.rt.player();
    f.player = f.driver.ai.actor(guard).expect("guard").feet();
    f.driver.remove_actor(guard);
    f.driver.combat.config.difficulty = Difficulty::Legendary;
    let d = f.driver.combat.config.difficulty_settings;
    eprintln!("difficulty settings: {d:?}");
    assert_eq!(d.to_player, [0.5, 0.75, 1.0, 1.5, 2.0, 3.0]);
    assert_eq!(d.by_player, [2.0, 1.5, 1.0, 0.75, 0.5, 0.25]);
    // `fArmorRatingMax` 2.5 and `fArmorRatingPCMax` 1.4, from the files.
    let (npc, pc) = f.driver.combat.config.armor_skill;
    assert!(
        (npc - 1.5).abs() < 1e-6 && (pc - 0.4).abs() < 1e-6,
        "{npc} {pc}"
    );
    let mut blows = Vec::new();
    for _ in 0..(120.0 / DT) as usize {
        f.tick();
        for b in f.driver.combat.take_blows() {
            eprintln!("bandit hits the player: {b:?}");
            assert!((b.damage - b.raw * 3.0).abs() < 1e-3, "{b:?}");
            blows.push(b);
        }
        if f.rt.is_dead(me) {
            break;
        }
    }
    assert!(f.rt.is_dead(me), "the player died");
    assert!(!f.rt.is_bleeding_out(me));
    assert_eq!(blows.last().map(|b| b.outcome), Some(HitOutcome::Killed));
    // The bandit's perk halves its 12 damage: 100 health at 3 x 6 (or
    // 12 for a power attack), eight blows at most.
    assert_eq!(perk_damage(&f, bandit, me), 0.5);
    assert!(blows.len() <= 8, "{} blows", blows.len());
    for _ in 0..(10.0 / DT) as usize {
        f.tick();
    }
    assert!(f.driver.combat.take_blows().is_empty());
    assert_eq!(f.rt.combat_target(bandit), None);
    assert!(!f.driver.combat.fighter(bandit).is_some_and(|x| x.drawn));
    // And on Novice the player's blows count double.
    let mut f = fight(&data);
    f.driver.combat.config.difficulty = Difficulty::Novice;
    let at = f
        .driver
        .ai
        .actor(f.bandit.reference)
        .expect("bandit")
        .feet();
    let b = f
        .driver
        .player_attack(&mut f.rt, at - Vec3::X * 60.0, 0.0, false)
        .expect("in reach");
    let armor = bandit_armor(&f);
    assert!(
        (b.damage - b.raw * (1.0 - armor) * 2.0).abs() < 1e-3,
        "{b:?}"
    );
}

/// A common bandit against a new player at each difficulty, by the
/// settings of the game's files; and what the player's Sneak counts as.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandits_skill_and_the_players_sneak_count_by_the_games_settings() {
    use sky_game::combat::Difficulty;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    let me = f.rt.player();
    // Skyrim.esm sets the player's pair and the Sneak pair; no master
    // sets the others' pair, so the engine's defaults are ours.
    let set = |name: &str| sky_world::settings::float_settings(&f.setup.world, &[name])[0];
    assert_eq!(set("fDamageSkillMin"), None);
    assert_eq!(set("fDamageSkillMax"), None);
    assert_eq!(set("fDamagePCSkillMax"), Some(1.5));
    assert_eq!(set("fPlayerDetectionSneakBase"), Some(10.0));
    assert_eq!(set("fPlayerDetectionSneakMult"), Some(0.4));
    let c = &f.driver.combat.config;
    assert_eq!(c.damage_skill, ((1.0, 3.0), (1.0, 1.5)));
    assert_eq!(c.detection.player_sneak, (10.0, 0.4));

    f.driver.remove_actor(guard);
    f.player = f.driver.ai.actor(bandit).expect("bandit").feet() + Vec3::X * 70.0;
    f.rt.set_actor_value(me, "Health", 5000.0);
    f.rt.set_actor_value(me, "Sneak", 100.0);
    assert!(f.driver.combat.player_sneak(&f.rt, true));
    f.tick();
    assert_eq!(f.driver.combat.sneaker().skill, 50.0);
    f.driver.combat.player_sneak(&f.rt, false);

    let skill = f.rt.actor_value(bandit, "OneHanded").expect("skill");
    let base = f32::from(
        f.bandit
            .appearance
            .weapon
            .as_ref()
            .expect("armed")
            .info
            .damage,
    );
    let raw = base * (1.0 + skill / 50.0) * perk_damage(&f, bandit, me);
    eprintln!("bandit: One-handed {skill}, weapon {base}");
    for (difficulty, mult) in Difficulty::ALL
        .into_iter()
        .zip([0.5, 0.75, 1.0, 1.5, 2.0, 3.0])
    {
        f.driver.combat.config.difficulty = difficulty;
        f.driver.combat.take_blows();
        let blow = (0..(120.0 / DT) as usize)
            .find_map(|_| {
                f.tick();
                f.driver
                    .combat
                    .take_blows()
                    .into_iter()
                    .find(|b| b.attacker == bandit && !b.power && b.kind == BlowKind::Melee)
            })
            .expect("the bandit hits");
        eprintln!("{difficulty:?}: {} raw, {} damage", blow.raw, blow.damage);
        assert!((blow.raw - raw).abs() < 1e-3, "{blow:?}");
        assert!((blow.damage - raw * mult).abs() < 1e-3, "{blow:?}");
    }
}

/// The axis an arrow's flight model lies along, which [`arrow_transform`]
/// turns into its flight.
///
/// [`arrow_transform`]: sky_game::live::arrow_transform
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_model_lies_along_the_axis_it_is_drawn_by() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "EmbershardMine01").expect("load");
    for path in [
        "meshes/weapons/iron/ironarrowflight.nif",
        "meshes/weapons/steel/steelarrowflight.nif",
    ] {
        let bytes = setup.vfs.read(path).expect("the model");
        let nif = sky_nif::Nif::parse(&bytes).expect("parse");
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for m in nif.meshes().filter_map(Result::ok) {
            eprintln!("{path}: {:?} transform {:?}", m.name, m.transform);
            for p in &m.positions {
                lo = lo.min(Vec3::from(*p));
                hi = hi.max(Vec3::from(*p));
            }
        }
        eprintln!("{path}: {lo:?}..{hi:?}");
        // Long along Y (the trail included), thin across.
        let size = hi - lo;
        assert!(size.y > 10.0 * size.x && size.y > 10.0 * size.z, "{size:?}");
    }
}

/// The human skeleton has every node a weapon hangs from, sheathed and in
/// hand.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_skeleton_has_the_nodes_weapons_hang_from() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "EmbershardMine01").expect("load");
    let bytes = setup
        .vfs
        .read("meshes/actors/character/character assets/skeleton.nif")
        .expect("the skeleton");
    let skeleton =
        sky_render::skin::Skeleton::from_nif(&sky_nif::Nif::parse(&bytes).expect("parse"));
    let mut names: Vec<&String> = skeleton
        .index
        .keys()
        .filter(|n| {
            ["weapon", "shield", "bow", "quiver"]
                .iter()
                .any(|k| n.contains(k))
        })
        .collect();
    names.sort();
    eprintln!("{names:?}");
    // The staff's `WeaponStaff` is not in this skeleton (it comes with
    // the staff models); the others are.
    for kind in [1u8, 2, 3, 4, 5, 6, 7, 9] {
        let a = sky_render::WeaponAttach::for_animation_type(kind).expect("attach");
        for node in [&a.sheathed, &a.drawn] {
            assert!(
                skeleton.index.contains_key(node),
                "type {kind}: no node {node}"
            );
        }
    }
}

/// Firebolt over the real records: the player charges and casts it, it
/// flies as its `PROJ` and burns the bandit for the spell's 25 points;
/// the bandit, taught the spell, casts it back.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_and_a_bandit_cast_firebolt() {
    use sky_game::combat::{BlowKind, NoCast};
    use sky_runtime::magic::HAND_RIGHT;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    let t = cpu_time::ThreadTime::now();
    let item = f.rt.find_magic_item("Firebolt").expect("Firebolt");
    eprintln!(
        "Firebolt found in {:.2?} (the lookups were read at startup)",
        t.elapsed()
    );
    assert!(t.elapsed() < Duration::from_millis(5));
    let proj =
        f.rt.spell_projectile(item.projectile().expect("a projectile"))
            .expect("PROJ");
    let cost = f.rt.spell_cost(me, &item);
    let magnitude = item.effects[0].magnitude;
    eprintln!(
        "Firebolt: {magnitude} fire, {cost:.1} magicka for the player ({:.1} base), charge {:.2} s, \
         projectile {:.0} units/s gravity {}",
        item.base_cost(),
        item.charge_time,
        proj.speed,
        proj.gravity
    );
    assert_eq!(magnitude, 25.0);
    assert!(
        f.driver
            .combat
            .player_equip_spell(&mut f.rt, HAND_RIGHT, item.id)
    );
    f.tick();
    let before = f.rt.actor_value(me, "Magicka").unwrap();
    assert!(before >= cost, "{before} magicka");
    let eye = f.player + Vec3::Z * 96.0;
    let chest = |f: &Fight| f.driver.ai.actor(bandit).expect("bandit").feet() + Vec3::Z * 90.0;
    assert_eq!(f.driver.combat.player_cast(&f.rt, HAND_RIGHT), Ok(item.id));
    f.tick();
    let release = |f: &mut Fight| {
        let dir = chest(f) - eye;
        f.driver
            .player_cast_release(&mut f.rt, None, f.player, eye, dir, HAND_RIGHT)
    };
    if item.charge_time > 2.0 * DT {
        assert_eq!(release(&mut f), Err(NoCast::TooSoon));
        assert_eq!(f.driver.combat.player_cast(&f.rt, HAND_RIGHT), Ok(item.id));
    }
    for _ in 0..((item.charge_time + 0.05) / DT) as usize {
        f.tick();
    }
    let health = f.rt.actor_value(bandit, "Health").unwrap();
    let report = release(&mut f).expect("it goes");
    assert!((report.cost - cost).abs() < 1e-3);
    let after = f.rt.actor_value(me, "Magicka").unwrap();
    assert!((before - after - cost).abs() < 0.5, "{before} -> {after}");
    let distance = (chest(&f) - eye).length();
    let mut flown = 0;
    let mut hit = None;
    for _ in 0..(8.0 / DT) as usize {
        f.tick();
        flown += 1;
        if let Some(b) = f.driver.combat.take_blows().into_iter().next() {
            hit = Some(b);
            break;
        }
    }
    let b = hit.expect("the bolt hit the bandit");
    let resist = f.rt.actor_value(bandit, "FireResist").unwrap_or(0.0)
        + f.rt.actor_value(bandit, "MagicResist").unwrap_or(0.0);
    eprintln!(
        "bolt: {distance:.0} units in {:.2} s; {b:?}; the bandit resists {resist}",
        flown as f32 * DT
    );
    assert_eq!(
        (b.attacker, b.target, b.kind),
        (me, bandit, BlowKind::Spell)
    );
    assert_eq!(resist, 0.0, "a bandit without resistances");
    assert!((b.damage - 25.0).abs() < 1e-3);
    // The burning that follows is the same effect's, if it has a duration.
    let lost = health - f.rt.actor_value(bandit, "Health").unwrap();
    assert!((lost - 25.0).abs() < 1.0, "{lost}");
    let want = distance / proj.speed;
    assert!((flown as f32 * DT - want).abs() < 0.1, "flight {want} s");
    f.tick();
    assert_eq!(f.rt.combat_target(bandit), Some(me));

    // The bandit learns it and has the magicka: it casts it back.
    assert!(f.rt.add_spell(bandit, item.id));
    f.rt.set_actor_value(bandit, "Magicka", 200.0);
    f.driver.combat.loaded();
    f.driver.combat.start(bandit, me);
    f.rt.set_actor_value(me, "Health", 1000.0);
    let health = f.rt.actor_value(me, "Health").unwrap();
    let mut hit = None;
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        if let Some(b) = f
            .driver
            .combat
            .take_blows()
            .into_iter()
            .find(|b| b.target == me)
        {
            hit = Some(b);
            break;
        }
    }
    let b = hit.expect("the bandit's bolt hit the player");
    eprintln!("the bandit's bolt: {b:?}");
    assert_eq!((b.attacker, b.kind), (bandit, BlowKind::Spell));
    assert!((b.damage - 25.0).abs() < 1e-3, "adept: as written");
    assert!((health - f.rt.actor_value(me, "Health").unwrap() - 25.0).abs() < 1.0);
    assert!(f.rt.actor_value(bandit, "Magicka").unwrap() < 200.0);
}

/// Unrelenting Force from the records: a tap of the shout key shouts Fus
/// (`VoiceUnrelentingForce1`), the voice then recovers for 15 s, and the
/// bandit in front is pushed back staggered. Then Conjure Flame Atronach
/// brings its atronach for 60 s.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_shouts_unrelenting_force_and_conjures_a_flame_atronach() {
    use sky_runtime::magic::HAND_RIGHT;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    let uf = f.rt.find_shout("UnrelentingForceShout").expect("SHOU");
    assert_eq!(uf.words.len(), 3);
    let recovery: Vec<f32> = uf.words.iter().map(|w| w.recovery).collect();
    assert_eq!(recovery, vec![15.0, 20.0, 45.0]);
    for w in &uf.words {
        assert!(f.rt.unlock_word(w.word.expect("a word of power")));
    }
    assert!(f.rt.actor_shouts(me).contains(&uf.id), "had with the words");
    assert!(f.rt.equip_shout(me, uf.id));
    // The player stands 300 units from the bandit, on its level.
    let feet = |f: &Fight| f.driver.ai.actor(bandit).expect("bandit").feet();
    let start = feet(&f);
    f.player = start - Vec3::X * 300.0;
    f.driver.combat.start(bandit, me);
    for _ in 0..(1.0 / DT) as usize {
        f.tick();
    }
    let start = feet(&f);
    f.player = start - Vec3::X * 300.0;
    assert_eq!(f.driver.combat.player_shout(&f.rt), Ok(uf.id));
    f.tick();
    let eye = f.player + Vec3::Z * 96.0;
    let dir = start + Vec3::Z * 90.0 - eye;
    let s = f
        .driver
        .player_shout_release(&mut f.rt, None, f.player, eye, dir)
        .expect("Fus")
        .shout;
    eprintln!("{s:?}");
    assert_eq!((s.words, s.spell), (1, uf.words[0].spell.expect("spell")));
    assert_eq!(s.recovery, 15.0);
    let mut staggered = false;
    for _ in 0..(1.0 / DT) as usize {
        f.tick();
        staggered |= f
            .driver
            .combat
            .fighter(bandit)
            .is_some_and(|x| x.phase == Phase::Staggered);
    }
    eprintln!(
        "Fus moved the bandit {:.0} units; staggered: {staggered}",
        feet(&f).truncate().distance(start.truncate())
    );
    assert!(staggered, "Fus staggers (its effects are Stagger)");
    assert!(f.rt.voice_recovery(me) > 13.0);

    // All three words: Dah's `VoicePushEffectScript` pushes with force 15.
    f.rt.set_voice_recovery(me, 0.0);
    for _ in 0..(3.0 / DT) as usize {
        f.tick();
    }
    let start = feet(&f);
    f.player = start - Vec3::X * 300.0;
    assert_eq!(f.driver.combat.player_shout(&f.rt), Ok(uf.id));
    let mut shouted = None;
    for _ in 0..(2.0 / DT) as usize {
        // The player keeps the bandit in sight while the key is held.
        let eye = f.player + Vec3::Z * 96.0;
        let at = feet(&f) + Vec3::Z * 90.0;
        sky_game::combat::player_turn::aim(
            &mut f.driver,
            sky_game::combat::Difficulty::Adept,
            eye,
            (at - eye).normalize(),
            true,
            12.0,
            false,
        );
        f.tick();
        if f.driver.combat.player_shouting().is_none() {
            shouted = Some(());
            break;
        }
    }
    assert!(shouted.is_some(), "the held key shouts all three words");
    assert_eq!(f.rt.voice_recovery(me).round(), 45.0);
    // The words' staggers (0.75, 1.25, 1.5) only stagger: nobody is
    // thrown down by them.
    for _ in 0..(2.0 / DT) as usize {
        f.tick();
    }
    assert!(
        f.driver.combat.take_knockdowns().is_empty(),
        "a stagger never throws down"
    );
    // Dah's script then pushes with 15 (`PushActorAway`): that throws the
    // bandit to the ground, the live AI makes the ragdoll of the request.
    f.rt.push_actor_away(me, bandit, 15.0);
    let mut thrown = Vec::new();
    for _ in 0..(1.0 / DT) as usize {
        f.tick();
        thrown.extend(f.driver.combat.take_knockdowns());
    }
    let down = thrown.first().expect("Fus Ro Dah throws the bandit down");
    eprintln!(
        "Fus Ro Dah threw the bandit at {:.0} units a second",
        down.velocity.truncate().length()
    );
    assert_eq!(down.actor, bandit);
    assert_eq!(down.foe, Some(me));
    // Away from the player, along X.
    assert!(down.velocity.x > 100.0, "{}", down.velocity);
    assert!(down.velocity.z > 0.0, "{}", down.velocity);

    let conjure =
        f.rt.find_magic_item("ConjureFlameAtronach")
            .expect("Conjure Flame Atronach");
    f.rt.set_actor_value(me, "Magicka", 500.0);
    assert!(
        f.driver
            .combat
            .player_equip_spell(&mut f.rt, HAND_RIGHT, conjure.id)
    );
    f.tick();
    assert_eq!(
        f.driver.combat.player_cast(&f.rt, HAND_RIGHT),
        Ok(conjure.id)
    );
    for _ in 0..((conjure.charge_time + 0.05) / DT) as usize {
        f.tick();
    }
    let eye = f.player + Vec3::Z * 96.0;
    f.driver
        .player_cast_release(&mut f.rt, None, f.player, eye, Vec3::X, HAND_RIGHT)
        .expect("it goes");
    let mut summons = Vec::new();
    for _ in 0..(2.0 / DT) as usize {
        f.tick();
        summons.extend(f.driver.combat.take_summons());
        if !summons.is_empty() {
            break;
        }
    }
    let s = summons.first().expect("a summon");
    let name = edid(&f.setup.world, s.creature);
    eprintln!("summoned {name} for {} s", s.seconds);
    assert_eq!(s.caster, me);
    assert!(
        name.contains("Atronach") && name.contains("Flame"),
        "{name}"
    );
    assert_eq!(s.seconds, 60.0);

    // Its scroll is a magic item too: cast for nothing.
    let scroll =
        f.rt.find_magic_item("ConjureFlameAtronachScroll")
            .expect("SCRL");
    assert_eq!(scroll.kind, sky_runtime::magic::MagicKind::Scroll);
    assert_eq!(f.rt.spell_cost(me, &scroll), 0.0);
}

/// Sneaking behind the Embershard bandit with an iron dagger: it does not
/// notice, and the blow is a sneak attack, x3 for a one-handed weapon,
/// x6 with Backstab (UESP), on top of Armsman's x1.2.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_sneak_attacks_a_bandit_from_behind() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    outfit(&mut f, &[("IronDagger", 1)]);
    for perk in ["Backstab", "Armsman00"] {
        let id = f.rt.find_perk(perk).expect("the perk");
        assert!(f.rt.add_perk(me, id), "{perk}");
    }
    assert!(f.driver.combat.player_sneak(&f.rt, true));
    f.driver.combat.player.light = Some(sky_game::crime::light_on_player(false, 12.0, false));
    f.driver.combat.player.exterior = false;
    // Behind its back, standing still.
    let (at, facing) = {
        let a = f.driver.ai.actor(bandit).expect("bandit");
        (a.feet(), a.yaw())
    };
    let feet = at - glam::Vec2::from_angle(facing).extend(0.0) * 90.0;
    f.player = feet;
    f.driver.combat.player.yaw = facing;
    for _ in 0..(3.0 / DT) as usize {
        f.tick();
    }
    let fighter = f.driver.combat.fighter(bandit).expect("fighter");
    eprintln!(
        "behind the bandit: level {:.1}, detects {}, meter {:.2}",
        fighter.level,
        fighter.detects_player,
        f.driver.combat.stealth_meter()
    );
    assert!(!fighter.detects_player && !f.driver.combat.player_detected());
    assert_eq!(fighter.target, None);
    let (at, facing) = {
        let a = f.driver.ai.actor(bandit).expect("bandit");
        (a.feet(), a.yaw())
    };
    let to = at - f.player;
    eprintln!(
        "bandit faces {facing:.2}, the player is {:.0} away",
        to.length()
    );
    let b = f
        .driver
        .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), false)
        .expect("in reach");
    f.driver.combat.take_blows();
    let one_handed = f.rt.actor_value(me, "OneHanded").unwrap();
    // UESP: iron dagger 4 damage.
    let raw = 4.0 * (1.0 + one_handed / 200.0) * 1.2;
    let armor = bandit_armor(&f);
    eprintln!("sneak attack: {b:?} (want {raw} raw)");
    assert_eq!(b.sneak, 6.0);
    assert!((b.raw - raw).abs() < 1e-3 && (b.damage - raw * 6.0 * (1.0 - armor)).abs() < 1e-3);
    // No crime: a bandit has no crime faction.
    assert!(f.rt.take_crime_events().is_empty());
    // Hit, it knows: the next blow is an ordinary one.
    for _ in 0..(1.0 / DT) as usize {
        f.tick();
    }
    if !f.rt.is_dead(bandit) {
        assert!(f.driver.combat.player_detected());
        let to = f.driver.ai.actor(bandit).expect("bandit").feet() - f.player;
        if let Some(b) = f
            .driver
            .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), false)
        {
            assert_eq!(b.sneak, 1.0, "{b:?}");
        }
    }
}

/// The Falkreath guard and the law: it is a guard of its hold's crime
/// faction; a punch it sees is an assault worth `iCrimeGoldAttack` (40,
/// UESP); with a bounty it comes up to arrest the player, and paid it
/// lets the player be.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guard_arrests_the_player_for_its_bounty() {
    use sky_runtime::crime::{CrimeEvent, CrimeKind};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(bandit);
    let me = f.rt.player();
    assert!(f.rt.is_guard(guard));
    let faction = f.rt.actor_crime_faction(guard).expect("a crime faction");
    assert_eq!(f.rt.find_faction("CrimeFactionFalkreath"), Some(faction));
    assert_eq!(f.rt.crime_gold(faction).total(), 0);
    // In front of the guard, in plain sight.
    let (at, facing) = {
        let a = f.driver.ai.actor(guard).expect("guard");
        (a.feet(), a.yaw())
    };
    f.player = at + glam::Vec2::from_angle(facing).extend(0.0) * 90.0;
    f.driver.combat.player.light = Some(100.0);
    for _ in 0..(2.0 / DT) as usize {
        let to = f.driver.ai.actor(guard).expect("guard").feet() - f.player;
        f.driver.combat.player.yaw = to.y.atan2(to.x);
        f.tick();
    }
    assert!(f.driver.combat.player_detected());
    assert!(f.driver.combat.take_arrests().is_empty(), "no bounty yet");
    let to = f.driver.ai.actor(guard).expect("guard").feet() - f.player;
    let b = f
        .driver
        .player_attack(&mut f.rt, f.player, to.y.atan2(to.x), false)
        .expect("in reach");
    eprintln!("punch: {b:?}");
    f.driver.combat.take_blows();
    let events = f.rt.take_crime_events();
    eprintln!("{events:?}");
    assert!(events.contains(&CrimeEvent::Committed {
        kind: CrimeKind::Assault,
        faction,
        gold: 40,
        victim: Some(guard),
    }));
    assert_eq!(f.rt.crime_gold(faction).total(), 40);
    // It comes for the arrest.
    let mut asked = Vec::new();
    for _ in 0..(20.0 / DT) as usize {
        f.tick();
        asked.extend(f.driver.combat.take_arrests());
        if !asked.is_empty() {
            break;
        }
    }
    assert_eq!(asked, vec![(guard, faction)]);
    // What it has to say (the arrest dialogue, as far as it runs).
    // The arrest dialogue of `DialogueCrimeGuards`: its force-greet line,
    // then jail or resistance, and the fine once the player has the gold.
    f.rt.set_arresting(Some(guard));
    let (names, _) = sky_game::names::Names::load(&f.setup.world, &f.setup.vfs, "english");
    let said = |f: &mut Fight, lines: &[sky_runtime::DialogueLine]| -> String {
        let mut out = String::new();
        for (l, r) in lines
            .iter()
            .flat_map(|l| l.responses.iter().map(move |r| (l, r)))
        {
            out += &sky_game::dialogue::resolve_text(
                &mut f.rt,
                Some(&names),
                l.topic,
                r.text.as_ref(),
            );
            out.push(' ');
        }
        out
    };
    let choices = |f: &mut Fight| -> Vec<(GlobalFormId, String)> {
        f.rt.dialogue_topics(guard)
            .into_iter()
            .map(|t| {
                let text = sky_game::dialogue::resolve_text(
                    &mut f.rt,
                    Some(&names),
                    t.topic,
                    t.text.as_ref(),
                );
                (t.topic, text)
            })
            .collect()
    };
    let lines = f.rt.dialogue_start(guard);
    let text = said(&mut f, &lines);
    eprintln!("guard says: {text}");
    // The force-greet topic has two greetings of equal conditions, one of
    // them picked at random: either is the arrest greeting.
    assert!(
        text.contains("You have committed crimes") || text.contains("By order of the Jarl"),
        "{text}"
    );
    let topics = choices(&mut f);
    eprintln!("{topics:?}");
    assert!(topics.iter().any(|(_, t)| t.contains("jail")));
    assert!(topics.iter().any(|(_, t)| t.contains("rather die")));
    assert!(!topics.iter().any(|(_, t)| t.contains("pay")), "no gold");
    f.rt.dialogue_close(guard);
    // With the gold, the fine is offered; chosen, its script pays.
    let gold = GlobalFormId::new(me.plugin_index(), sky_runtime::crime::GOLD);
    f.rt.add_item(me, gold, 100);
    assert!(f.rt.can_pay_crime_gold(faction));
    f.rt.dialogue_start(guard);
    let topics = choices(&mut f);
    eprintln!("{topics:?}");
    let pay = topics
        .iter()
        .find(|(_, t)| t.contains("pay off my bounty. (40 gold)"))
        .expect("the fine")
        .0;
    let lines = f.rt.dialogue_choose(guard, pay);
    eprintln!("guard says: {}", said(&mut f, &lines));
    f.rt.run_ops(100_000);
    for l in &lines {
        f.rt.dialogue_line_ended(l);
    }
    f.rt.run_ops(100_000);
    f.rt.dialogue_close(guard);
    f.rt.set_arresting(None);
    assert_eq!(f.rt.crime_gold(faction).total(), 0);
    assert_eq!(f.rt.item_count(me, gold), 60);
    let events = f.rt.take_crime_events();
    assert!(
        events.contains(&CrimeEvent::Paid { faction, gold: 40 }),
        "{events:?}"
    );
    f.driver.combat.crime_settled(&mut f.rt, faction);
    for _ in 0..(5.0 / DT) as usize {
        f.tick();
        assert!(f.driver.combat.take_arrests().is_empty());
        let blows = f.driver.combat.take_blows();
        assert!(blows.is_empty(), "{blows:?}");
    }
    assert_eq!(
        f.driver.combat.fighter(guard).expect("fighter").target,
        None
    );
}

/// Wanted, the player tells the guard it would rather die: the script
/// has it resist, and the guard attacks.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guard_attacks_the_player_that_resists_arrest() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(bandit);
    let me = f.rt.player();
    let faction = f.rt.actor_crime_faction(guard).expect("a crime faction");
    assert!(f.rt.mod_crime_gold(faction, 1000, true));
    let (at, facing) = {
        let a = f.driver.ai.actor(guard).expect("guard");
        (a.feet(), a.yaw())
    };
    f.player = at + glam::Vec2::from_angle(facing).extend(0.0) * 120.0;
    f.driver.combat.player.light = Some(100.0);
    let mut asked = Vec::new();
    for _ in 0..(10.0 / DT) as usize {
        f.tick();
        asked.extend(f.driver.combat.take_arrests());
        if !asked.is_empty() {
            break;
        }
    }
    assert_eq!(asked, vec![(guard, faction)]);
    assert!(f.driver.combat.take_blows().is_empty());
    f.rt.set_arresting(Some(guard));
    let (names, _) = sky_game::names::Names::load(&f.setup.world, &f.setup.vfs, "english");
    f.rt.dialogue_start(guard);
    let resist =
        f.rt.dialogue_topics(guard)
            .into_iter()
            .find(|t| {
                sky_game::dialogue::resolve_text(&mut f.rt, Some(&names), t.topic, t.text.as_ref())
                    .contains("rather die")
            })
            .expect("the way out")
            .topic;
    let lines = f.rt.dialogue_choose(guard, resist);
    f.rt.run_ops(100_000);
    for l in &lines {
        f.rt.dialogue_line_ended(l);
    }
    f.rt.run_ops(100_000);
    f.rt.dialogue_close(guard);
    f.rt.set_arresting(None);
    assert!(f.rt.resists_arrest(faction));
    assert_eq!(f.rt.crime_gold(faction).total(), 1000);
    let mut hit = false;
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        assert!(f.driver.combat.take_arrests().is_empty());
        if f.driver
            .combat
            .take_blows()
            .iter()
            .any(|b| b.attacker == guard && b.target == me)
        {
            hit = true;
            break;
        }
    }
    assert_eq!(
        f.driver.combat.fighter(guard).expect("fighter").target,
        Some(me)
    );
    assert!(hit, "the guard struck");
}

/// The guard's and the bandit's combat styles (`CSTY`, from their class
/// or base) shape how they fight: each one's tactics follow its record's
/// numbers, and they fight it out.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guard_and_a_bandit_fight_by_their_combat_styles() {
    use sky_game::combat::Tactics;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    let styles = [guard, bandit].map(|a| f.rt.combat_style(a).expect("a combat style"));
    for (who, s) in ["guard", "bandit"].iter().zip(&styles) {
        eprintln!(
            "{who}: offensive {} defensive {} melee {} ranged {} circle {} fallback {} \
             flank {} stalk {} flags {:#x}",
            s.general.offensive_mult,
            s.general.defensive_mult,
            s.general.melee,
            s.general.ranged,
            s.close.circle,
            s.close.fallback,
            s.close.flank_distance,
            s.close.stalk_time,
            s.flags
        );
    }
    let [g, b] = styles.map(|s| Tactics::of(Some(&s)));
    for (t, s) in [(&g, &styles[0]), (&b, &styles[1])] {
        let pause = (0.5 / s.general.offensive_mult.max(0.05)).clamp(0.25, 4.0);
        let want = sky_game::combat::ATTACK_PAUSE.0 * pause;
        assert!((t.attack_pause.0 - want).abs() < 1e-5);
        let block =
            (sky_game::combat::BLOCK_CHANCE * s.general.defensive_mult / 0.5).clamp(0.0, 0.9);
        assert!((t.block_chance - block).abs() < 1e-5);
        assert!(t.moves, "a style record moves about its foe");
    }
    assert_ne!(styles[0], styles[1], "a guard does not fight as a bandit");
    f.driver.combat.start(guard, bandit);
    let mut blows = Vec::new();
    let mut moved = 0usize;
    let mut last = [Vec3::ZERO; 2];
    for _ in 0..(120.0 / DT) as usize {
        f.tick();
        blows.extend(f.driver.combat.take_blows());
        // Between swings they move about (circle, fall back, flank).
        for (i, a) in [guard, bandit].into_iter().enumerate() {
            if let Some(p) = f.driver.ai.actor(a).map(|x| x.feet()) {
                if p.distance(last[i]) > 0.5 {
                    moved += 1;
                }
                last[i] = p;
            }
        }
        if f.rt.is_dead(guard) || f.rt.is_dead(bandit) {
            break;
        }
    }
    eprintln!("{} blows, {moved} frames moving", blows.len());
    assert!(blows.iter().any(|b| b.attacker == guard));
    assert!(blows.iter().any(|b| b.attacker == bandit));
    assert!(
        f.rt.is_dead(guard) || f.rt.is_dead(bandit),
        "one of them died"
    );
}

/// The bandit's sword against the guard (an `ActorTypeNPC`): a blow that
/// would kill picks a sword killmove from the vanilla idle tree under the
/// attack's action, facing each other at arm's length; one that would not
/// picks none.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sword_picks_a_killmove_on_a_humanoid() {
    use sky_game::combat::Swing;
    use sky_game::combat::killmove::{self, KillAsk};
    use sky_game::idles::IdleTree;
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    // The runtime learns what each holds at the first tick.
    f.tick();
    assert_eq!(f.rt.equipped_item_type(bandit, 1), 1, "the bandit's sword");
    let tree = IdleTree::read(&f.setup.world);
    // The sword killmoves: under KillMoveShortBlade00.
    let group = f
        .setup
        .world
        .ids_with_signature(*b"IDLE")
        .into_iter()
        .find(|&id| edid(&f.setup.world, id) == "KillMoveShortBlade00")
        .expect("the short blade killmoves");
    let mut events = Vec::new();
    let mut stack = vec![group];
    while let Some(id) = stack.pop() {
        for n in tree.children(id) {
            if !n.event.is_empty() {
                events.push(n.event.clone());
            }
            stack.push(n.id);
        }
    }
    eprintln!("sword killmoves: {events:?}");
    assert!(events.iter().any(|e| e == "pa_KillMoveShortB"));
    let at = Vec3::new(0.0, 0.0, 0.0);
    let (victim_at, victim_yaw) = killmove::align(at, 0.0, &killmove::Pairing::fallback());
    let ask = |would_kill| KillAsk {
        attacker: bandit,
        target: guard,
        attacker_feet: at,
        attacker_yaw: 0.0,
        target_feet: victim_at,
        target_yaw: victim_yaw,
        would_kill,
        last_hostile: true,
        attacker_staggered: false,
        target_staggered: false,
        attacker_paired: false,
        target_paired: false,
    };
    let mut rng = sky_ai::Rng::new(7);
    let mut picked = std::collections::BTreeSet::new();
    for power in [false, true] {
        for _ in 0..20 {
            let node = f.rt.with_queries(|q| {
                killmove::pick(
                    &tree,
                    killmove::HUMAN_BEHAVIOR,
                    &ask(true),
                    (Swing::Right, power),
                    q,
                    &mut rng,
                )
                .cloned()
            });
            let node = node.expect("a killmove");
            assert!(
                events.contains(&node.event),
                "{} ({}) is not a sword killmove",
                node.edid,
                node.event
            );
            // The bandit has no Savage Strike: no decapitation.
            assert!(!killmove::decapitates(&node), "{}", node.edid);
            picked.insert(node.event);
        }
    }
    eprintln!("picked: {picked:?}");
    let none = f.rt.with_queries(|q| {
        killmove::pick(
            &tree,
            killmove::HUMAN_BEHAVIOR,
            &ask(false),
            (Swing::Right, false),
            q,
            &mut rng,
        )
        .is_some()
    });
    assert!(!none, "a blow that does not kill is a blow");
}

/// One frame as the session runs it: the AI's tick (the swing's hit), the
/// press, then the player's graphs.
fn player_frame(
    f: &mut Fight,
    drawn: sky_game::player_graph::Hands,
    press: Option<(sky_game::combat::Swing, bool)>,
) -> (
    Vec<sky_game::combat::Blow>,
    Option<sky_game::combat::swing::Press>,
) {
    use sky_game::player_graph::PlayerFrame;
    let (me, bandit) = (f.rt.player(), f.bandit.reference);
    f.tick();
    let blows = f
        .driver
        .combat
        .take_blows()
        .into_iter()
        .filter(|b| b.attacker == me)
        .collect();
    // It lasts the whole test.
    f.rt.restore_actor_value(bandit, "Health", 1000.0);
    f.rt.restore_actor_value(me, "Health", 1000.0);
    let at = f.driver.ai.actor(bandit).expect("bandit").feet();
    let yaw = {
        let to = at - f.player;
        to.y.atan2(to.x)
    };
    f.driver.combat.player.yaw = yaw;
    let pressed = press.map(|(swing, power)| {
        f.driver
            .player_press(&mut f.rt, (f.player, yaw), swing, power, None)
    });
    let frame = PlayerFrame {
        feet: f.player,
        yaw,
        grounded: true,
        drawn: Some(drawn),
        ..PlayerFrame::default()
    };
    f.driver.animate_player(&frame, DT, me);
    (blows, pressed)
}

/// Seconds from the start of the bandit's swing with `gear` to its
/// `HitFrame`, the player standing before it.
fn npc_hit_time(data: &Path, gear: sky_game::combat::Gear) -> f32 {
    let mut f = fight(data);
    f.driver.remove_actor(f.guard.reference);
    let bandit = f.bandit.reference;
    let at = f.driver.ai.actor(bandit).expect("bandit").feet();
    f.player = at - Vec3::X * 70.0;
    f.driver.combat.set_gear(bandit, gear);
    let me = f.rt.player();
    let mut since = None;
    for _ in 0..(60.0 / DT) as usize {
        f.tick();
        f.rt.restore_actor_value(me, "Health", 1000.0);
        let phase = f.driver.combat.fighter(bandit).map(|x| x.phase);
        let swinging = matches!(phase, Some(Phase::Attacking { power: false, .. }));
        match &mut since {
            None if swinging => since = Some(0.0),
            Some(t) if swinging => {
                *t += DT;
                if f.driver.animator(bandit).expect("graph").raised("HitFrame") {
                    return *t;
                }
            }
            _ => since = None,
        }
    }
    panic!("the bandit never hit");
}

/// The bandit is restrained: it takes blows and deals none.
fn hold_back(f: &mut Fight) {
    let bandit = f.bandit.reference;
    f.rt.edit_controls(|c| {
        c.restrained.insert(bandit);
    });
}

/// Every melee weapon type, hammered: from hit to hit it takes what UESP
/// says, 13/15 s over its speed with one hand ("Skyrim:One-handed") and
/// 34/45 s with two ("Skyrim:Two-handed"). The hit is timed by the body's
/// graph in both views (the arms' is told the same attacks).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_melee_weapon_type_swings_at_its_speed() {
    use sky_game::combat::Swing;
    use sky_game::player_graph::{Hands, PlayerGraph};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    f.driver.remove_actor(f.guard.reference);
    let source = sky_game::animation::vfs_projects(Arc::clone(&f.setup.vfs));
    let third = source("meshes/actors/character/defaultmale.hkx").expect("body");
    let first = source(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("arms");
    f.driver.set_player_graph(Some(PlayerGraph::new(third)));
    f.driver
        .set_view_graph(Some(PlayerGraph::first_person(first)));
    // It only stands there: a blow of its own would stagger the player
    // out of a swing and cut a period short.
    hold_back(&mut f);
    let me = f.rt.player();
    let mut wrong = Vec::new();
    for (item, right, one_attack) in [
        ("IronDagger", 2, 13.0 / 15.0),
        ("IronSword", 1, 13.0 / 15.0),
        ("IronWarAxe", 3, 13.0 / 15.0),
        ("IronMace", 4, 13.0 / 15.0),
        ("IronGreatsword", 5, 34.0 / 45.0),
        ("IronBattleaxe", 6, 34.0 / 45.0),
        ("IronWarhammer", 6, 34.0 / 45.0),
    ] {
        outfit(&mut f, &[(item, 1)]);
        let speed = f.driver.combat.gear(me).expect("gear").weapon.as_ref();
        let speed = speed.expect("the weapon").info.speed;
        let drawn = Hands { right, left: 0 };
        for _ in 0..(3.0 / DT) as usize {
            player_frame(&mut f, drawn, None);
        }
        let at = f.driver.ai.actor(f.bandit.reference).expect("bandit");
        f.player = at.feet() - Vec3::X * 70.0;
        let mut hits = Vec::new();
        for frame in 0..(12.0 / DT) as usize {
            let (blows, _) = player_frame(&mut f, drawn, Some((Swing::Right, false)));
            hits.extend(blows.iter().map(|_| frame as f32 * DT));
            if hits.len() == 5 {
                break;
            }
        }
        // The NPC with the same weapon takes as long to its hit: it plays
        // the same clip, at the same speed.
        let click = hits.first().copied().unwrap_or(0.0);
        let gear = f.driver.combat.gear(me).expect("gear").clone();
        let npc = npc_hit_time(&data, gear);
        let periods: Vec<f32> = hits.windows(2).map(|w| w[1] - w[0]).collect();
        let want = one_attack / speed;
        eprintln!(
            "{item} ({speed}): hit to hit {periods:.3?}, want {want:.3}; \
             to the hit: player {click:.3}, NPC {npc:.3}"
        );
        let slow = periods.iter().any(|p| (p - want).abs() > 0.05);
        if periods.len() < 4 || slow || (npc - click).abs() > 0.05 {
            wrong.push((item, periods, want, click, npc));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The blows of one swing, with when they came (seconds from the press),
/// and how long it lasted. `again` presses the same keys `again` seconds
/// in; `every` presses them every frame of the first 0.2 s (before the
/// swing is heard).
fn swung(
    f: &mut Fight,
    drawn: sky_game::player_graph::Hands,
    keys: (sky_game::combat::Swing, bool),
    again: Option<f32>,
    every: bool,
) -> (Vec<(f32, sky_game::combat::Blow)>, f32) {
    use sky_game::combat::swing::Press;
    // The last swing's graph states end.
    for _ in 0..(1.5 / DT) as usize {
        f.rt.damage_actor_value(f.bandit.reference, "Stamina", 1000.0);
        player_frame(f, drawn, None);
    }
    let at = f
        .driver
        .ai
        .actor(f.bandit.reference)
        .expect("bandit")
        .feet();
    f.player = at - Vec3::X * 70.0;
    let me = f.rt.player();
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    let (_, pressed) = player_frame(f, drawn, Some(keys));
    assert_eq!(pressed, Some(Press::Started), "{keys:?} {drawn:?}");
    let mut hits = Vec::new();
    let mut t = 0.0;
    let mut again = again;
    while f.driver.combat.player_swinging().is_some() && t < 8.0 {
        t += DT;
        let due = again.is_some_and(|a| t >= a);
        let press = (due || (every && t < 0.2)).then_some(keys);
        // Without stamina the bandit has no power attack or bash, which
        // would stagger the player out of its swing.
        f.rt.damage_actor_value(f.bandit.reference, "Stamina", 1000.0);
        if due {
            again = None;
        }
        let (blows, _) = player_frame(f, drawn, press);
        hits.extend(blows.into_iter().map(|b| (t, b)));
    }
    assert!(t < 8.0, "{keys:?} {drawn:?} never ended");
    (hits, t)
}

/// The player's swing on its own graphs (#290): the hit comes with the
/// attack clip's `HitFrame`, not with the press; a press while it lasts
/// does not restart it; one in the combo window goes on to the next; and
/// every weapon's attacks are taken by the graph.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_swing_lasts_as_its_clip_does() {
    use sky_game::combat::Swing;
    use sky_game::player_graph::{Hands, PlayerGraph};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    f.driver.remove_actor(f.guard.reference);
    let source = sky_game::animation::vfs_projects(Arc::clone(&f.setup.vfs));
    let third = source("meshes/actors/character/defaultmale.hkx").expect("body");
    let first = source(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("arms");
    f.driver.set_player_graph(Some(PlayerGraph::new(third)));
    f.driver
        .set_view_graph(Some(PlayerGraph::first_person(first)));
    let hands = |right, left| Hands { right, left };
    let me = f.rt.player();
    let mut sword_hit = 0.0;
    for (what, items, drawn) in [
        ("fists", &[][..], hands(0, 0)),
        ("sword", &[("IronSword", 1)], hands(1, 0)),
        ("greatsword", &[("IronGreatsword", 1)], hands(5, 0)),
        ("warhammer", &[("IronWarhammer", 1)], hands(6, 0)),
    ] {
        if !items.is_empty() {
            outfit(&mut f, items);
        }
        for power in [false, true] {
            let keys = (Swing::Right, power);
            let (hits, lasted) = swung(&mut f, drawn, keys, None, false);
            eprintln!(
                "{what} power {power}: hit at {:?}, over at {lasted:.2}",
                hits.iter().map(|h| h.0).collect::<Vec<_>>()
            );
            assert_eq!(hits.len(), 1, "{what} {power}");
            // The clip's hit frame, not the press nor the fall back.
            assert!((0.25..1.5).contains(&hits[0].0), "{what}: {}", hits[0].0);
            if what == "sword" && !power {
                sword_hit = hits[0].0;
            }
            // A key hammered as it starts changes nothing.
            let (again, same) = swung(&mut f, drawn, keys, None, true);
            assert_eq!(again.len(), 1, "{what} {power} hammered");
            assert!((again[0].0 - hits[0].0).abs() < 0.05, "{what} {power}");
            assert!((same - lasted).abs() < 0.3 || !power, "{what} {power}");
        }
        // In the window: the next swing, with its own hit.
        let (one, short) = swung(&mut f, drawn, (Swing::Right, false), None, false);
        let after = Some(one[0].0 + 0.1);
        let (two, long) = swung(&mut f, drawn, (Swing::Right, false), after, false);
        eprintln!(
            "{what} combo: {:?}, over at {long:.2}",
            two.iter().map(|h| h.0).collect::<Vec<_>>()
        );
        assert_eq!((one.len(), two.len()), (1, 2), "{what}");
        assert!(long > short + 0.3, "{what}: {short} {long}");
    }
    // A sword in each hand.
    outfit(&mut f, &[("IronSword", 2)]);
    let sword = sky_game::player::find_item(&f.setup.world, "IronSword").expect("sword");
    sky_game::inventory::equip_left(&*f.setup.world, &mut f.rt, me, sword).expect("left");
    f.tick();
    assert!(f.driver.combat.gear(me).expect("gear").dual());
    for (keys, blows) in [
        ((Swing::Right, false), 1),
        ((Swing::Left, false), 1),
        ((Swing::Dual, false), 2),
        ((Swing::Dual, true), 3),
        ((Swing::Left, true), 1),
    ] {
        let (hits, lasted) = swung(&mut f, hands(1, 1), keys, None, false);
        eprintln!("dual {keys:?}: {} blows, over at {lasted:.2}", hits.len());
        assert_eq!(hits.len(), blows, "{keys:?}");
        assert!(hits[0].0 >= 0.25, "{keys:?}: {}", hits[0].0);
    }
    // Sword and shield: the bash lasts too, and costs stamina at once.
    outfit(&mut f, &[("ArmorIronShield", 1)]);
    assert!(f.driver.combat.player_block(&f.rt, true));
    f.driver
        .player_act(sky_game::player_graph::PlayerAct::Block(true));
    let (hits, lasted) = swung(&mut f, hands(1, 10), (Swing::Right, false), None, true);
    eprintln!("bash: hit at {:.2}, over at {lasted:.2}", hits[0].0);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1.kind, sky_game::combat::BlowKind::Bash);
    assert!(sword_hit > 0.0);
    // A slow weapon's bash is no slower: its clip's `HitFrame`, before
    // `bashStop`.
    outfit(&mut f, &[("IronWarhammer", 1)]);
    let (hits, _) = swung(&mut f, hands(6, 0), (Swing::Right, false), None, false);
    assert_eq!(hits.len(), 1, "two handed bash");
    assert_eq!(hits[0].1.kind, sky_game::combat::BlowKind::Bash);
    assert!((0.15..0.3).contains(&hits[0].0), "{}", hits[0].0);
}

/// The dual power attack is three blows, left, right, left, each with its
/// clip's `HitFrame`, at the left weapon's speed; an NPC's too.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dual_power_attack_is_three_blows() {
    use sky_game::combat::Swing;
    use sky_game::player_graph::{Hands, PlayerGraph};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    f.driver.remove_actor(f.guard.reference);
    let source = sky_game::animation::vfs_projects(Arc::clone(&f.setup.vfs));
    let third = source("meshes/actors/character/defaultmale.hkx").expect("body");
    f.driver.set_player_graph(Some(PlayerGraph::new(third)));
    // It only stands there: a blow of its own would stagger the player
    // out of a swing and cut a period short.
    hold_back(&mut f);
    let me = f.rt.player();
    // A sword in the right (7 damage), a dagger in the left (4, faster).
    let ids = outfit(&mut f, &[("IronSword", 1), ("IronDagger", 1)]);
    sky_game::inventory::equip(&*f.setup.world, &mut f.rt, me, ids[0]).expect("right");
    sky_game::inventory::equip_left(&*f.setup.world, &mut f.rt, me, ids[1]).expect("left");
    f.tick();
    let one_handed = f.rt.actor_value(me, "OneHanded").unwrap();
    let stamina = f.rt.actor_value(me, "Stamina").unwrap();
    let keys = (Swing::Dual, true);
    let (hits, lasted) = swung(&mut f, Hands { right: 1, left: 2 }, keys, None, false);
    let raw: Vec<f32> = hits.iter().map(|h| h.1.raw).collect();
    let times: Vec<f32> = hits.iter().map(|h| h.0).collect();
    eprintln!("dual power: {raw:?} at {times:?}, over at {lasted:.2}");
    let of = |damage: f32| damage * (1.0 + one_handed / 200.0) * 1.5;
    let want = [of(4.0), of(7.0), of(4.0)];
    assert_eq!(raw.len(), 3);
    assert!(raw.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3));
    // The clip's frames, 0.35 and 0.45 s apart, at the dagger's 1.3.
    assert!((times[1] - times[0] - 0.35 / 1.3).abs() < 0.05, "{times:?}");
    assert!((times[2] - times[1] - 0.45 / 1.3).abs() < 0.05, "{times:?}");
    // Three power attacks' stamina at half each (`swung` fills it up).
    let cost = stamina - f.rt.actor_value(me, "Stamina").unwrap();
    eprintln!("stamina {cost}");
    // Weapon weights 9 and 2: (22 + 29 + 22), less what came back.
    assert!((68.0..73.1).contains(&cost), "{cost}");
    // The NPC with the same two.
    let gear = f.driver.combat.gear(me).expect("gear").clone();
    let mut f = fight(&data);
    f.driver.remove_actor(f.guard.reference);
    let bandit = f.bandit.reference;
    f.player = f.driver.ai.actor(bandit).expect("bandit").feet() - Vec3::X * 70.0;
    f.driver.combat.set_gear(bandit, gear);
    let me = f.rt.player();
    let (mut of_swing, mut counted) = (0, Vec::new());
    for _ in 0..(120.0 / DT) as usize {
        f.tick();
        f.rt.restore_actor_value(me, "Health", 1000.0);
        f.rt.restore_actor_value(bandit, "Stamina", 1000.0);
        let phase = f.driver.combat.fighter(bandit).map(|x| x.phase);
        let blows = f.driver.combat.take_blows();
        if let Some(Phase::Attacking {
            power: true,
            swing: Swing::Dual,
            ..
        }) = phase
        {
            of_swing += blows.iter().filter(|b| b.attacker == bandit).count();
        } else if of_swing > 0 {
            counted.push(std::mem::take(&mut of_swing));
        }
    }
    eprintln!("the bandit's dual power attacks: {counted:?}");
    assert!(counted.contains(&3), "{counted:?}");
    assert!(counted.iter().all(|&n| n <= 3), "{counted:?}");
}

/// Frames until the player's swing is over, `at` seconds in doing `what`:
/// its blows and how long it lasted.
fn interrupted(
    f: &mut Fight,
    drawn: sky_game::player_graph::Hands,
    power: bool,
    at: f32,
    what: impl Fn(&mut Fight),
) -> (usize, f32) {
    use sky_game::combat::swing::Press;
    for _ in 0..(3.0 / DT) as usize {
        player_frame(f, drawn, None);
    }
    let foe = f.driver.ai.actor(f.bandit.reference).expect("bandit");
    f.player = foe.feet() - Vec3::X * 70.0;
    let me = f.rt.player();
    f.rt.restore_actor_value(me, "Stamina", 1000.0);
    let keys = (sky_game::combat::Swing::Right, power);
    let (_, pressed) = player_frame(f, drawn, Some(keys));
    assert_eq!(pressed, Some(Press::Started));
    let (mut blows, mut t, mut done) = (0, 0.0, false);
    while f.driver.combat.player_swinging().is_some() && t < 8.0 {
        t += DT;
        if !done && t >= at {
            done = true;
            what(f);
        }
        // The weapon's, not the shout's own.
        let frame = player_frame(f, drawn, None).0;
        blows += frame
            .iter()
            .filter(|b| b.kind == sky_game::combat::BlowKind::Melee)
            .count();
    }
    assert!(done, "over before {at}: {t}");
    (blows, t)
}

/// The block raised, or a shout, in the middle of a swing: the graph
/// leaves the attack, so the swing ends with it (no late hit, and the
/// next press is heard).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_block_or_a_shout_ends_the_player_s_swing() {
    use sky_game::combat::Swing;
    use sky_game::combat::swing::Press;
    use sky_game::player_graph::{Hands, PlayerAct, PlayerGraph};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    f.driver.remove_actor(f.guard.reference);
    let source = sky_game::animation::vfs_projects(Arc::clone(&f.setup.vfs));
    let third = source("meshes/actors/character/defaultmale.hkx").expect("body");
    f.driver.set_player_graph(Some(PlayerGraph::new(third)));
    let me = f.rt.player();
    let block = |f: &mut Fight| {
        assert!(f.driver.combat.player_block(&f.rt, true));
        f.driver.player_act(PlayerAct::Block(true));
    };
    for (item, right) in [("IronSword", 1), ("IronWarhammer", 6)] {
        outfit(&mut f, &[(item, 1)]);
        let drawn = Hands { right, left: 0 };
        for power in [false, true] {
            // In the wind up, and past the sword's hit frame.
            for at in [0.1, 0.6] {
                let (blows, lasted) = interrupted(&mut f, drawn, power, at, block);
                eprintln!("{item} power {power} block at {at}: {blows}, over at {lasted:.2}");
                let landed = right == 1 && at > 0.5;
                assert_eq!(blows, usize::from(landed), "{item} {power} {at}");
                assert!(lasted < at + 0.1, "{item} {power} {at}: {lasted}");
                // The block is up: the next press bashes.
                f.rt.restore_actor_value(me, "Stamina", 1000.0);
                let (_, pressed) = player_frame(&mut f, drawn, Some((Swing::Right, false)));
                assert_eq!(pressed, Some(Press::Started), "{item} {power} {at}");
                assert!(f.driver.combat.player_swinging().is_some_and(|s| s.bash));
                f.driver.combat.player_block(&f.rt, false);
                f.driver.player_act(PlayerAct::Block(false));
            }
        }
    }
    let shout = f.rt.find_shout("UnrelentingForceShout").expect("SHOU");
    assert!(f.rt.unlock_word(shout.words[0].word.expect("a word")));
    assert!(
        f.rt.actor_shouts(me).contains(&shout.id),
        "had with the word"
    );
    assert!(f.rt.equip_shout(me, shout.id));
    let drawn = Hands { right: 6, left: 0 };
    let (blows, lasted) = interrupted(&mut f, drawn, false, 0.1, |f| {
        assert!(f.driver.combat.player_shout(&f.rt).is_ok());
    });
    eprintln!("shout: {blows}, over at {lasted:.2}");
    assert_eq!(blows, 0);
    assert!(lasted < 0.25, "{lasted}");
}

/// The blow that drives a bandit off makes it bark first (`HIT_`): it
/// still cries out as it runs. Blows go through `Combat`, and the lines are
/// taken before each tick and voiced for a second, as the game does.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_the_player_drives_off_cries_out() {
    let Some(data) = data_dir() else { return };
    // This one's voice has `FLEE` lines.
    let mut f = fight_with(&data, Some(0xB6FEC));
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let mut said = Vec::new();
    for _ in 0..30 {
        // Whole and fearless again, the last bark's pause run out.
        f.rt.set_actor_value(bandit, "Confidence", 4.0);
        f.tick();
        f.rt.ambient_update(10.0, &[]);
        f.rt.restore_actor_value(bandit, "Health", 10_000.0);
        let full = f.rt.actor_value(bandit, "Health").expect("bandit");
        // A coward's mettle and health a punch short of half.
        f.rt.set_actor_value(bandit, "Confidence", 1.0);
        f.rt.damage_actor_value(bandit, "Health", full * 0.49);
        for s in f.rt.take_say_requests() {
            f.rt.say_finished(s.id);
        }
        let feet = f.driver.ai.actor(bandit).expect("bandit").feet() - Vec3::X * 60.0;
        f.player = feet;
        f.driver
            .player_attack(&mut f.rt, feet, 0.0, false)
            .expect("in reach");
        assert!(f.rt.actor_value_percentage(bandit, "Health") < Some(0.5));
        let mut voiced = Vec::new();
        let mut heard = Vec::new();
        for frame in 0..(3.0 / DT) as usize {
            for s in f.rt.take_say_requests() {
                for l in s.lines.iter().filter(|l| l.speaker == bandit) {
                    let subtype = f
                        .setup
                        .world
                        .with_record(l.topic, |_, body| {
                            sky_records::Dial::decode(body, false).map(|d| d.subtype())
                        })
                        .and_then(Result::ok)
                        .and_then(Result::ok)
                        .expect("a topic");
                    heard.push(String::from_utf8_lossy(&subtype).into_owned());
                }
                voiced.push((frame + (1.0 / DT) as usize, s.id));
            }
            for &(end, id) in &voiced {
                if end == frame {
                    f.rt.say_finished(id);
                }
            }
            f.rt.ambient_update(DT, &[]);
            f.tick();
        }
        for (_, id) in voiced {
            f.rt.say_finished(id);
        }
        said.push(heard);
    }
    let cries = said
        .iter()
        .filter(|h| h.iter().any(|s| s == "FLEE"))
        .count();
    eprintln!("{cries} of {} flights cried out: {said:?}", said.len());
    // `FLEE` responses are drawn by chance: most flights, not all.
    assert!(cries > said.len() / 2, "{said:?}");
}

/// Frames of the player with `drawn` in hand in both graphs, and the file
/// names of the clips each view played.
fn power_frames(
    f: &mut Fight,
    drawn: Option<sky_game::player_graph::Hands>,
    seconds: f32,
) -> [Vec<String>; 2] {
    let mut played = [Vec::new(), Vec::new()];
    let me = f.rt.player();
    for _ in 0..(seconds / DT) as usize {
        let frame = sky_game::player_graph::PlayerFrame {
            grounded: true,
            feet: f.player,
            drawn,
            ..Default::default()
        };
        f.driver.animate_player(&frame, DT, me);
        f.tick();
        let graphs = [f.driver.player_graph(), f.driver.view_graph()];
        for (g, seen) in graphs.into_iter().flatten().zip(&mut played) {
            for c in g.clips() {
                let path = g.project().animation_path(c.animation).unwrap_or_default();
                let name = path.rsplit('/').next().unwrap_or_default();
                seen.push(name.to_ascii_lowercase());
            }
        }
    }
    played
}

/// Each kind of power from the records, cast with the game's graphs in
/// both views, weapons away and out: nothing on the key, its effects once
/// on the clip's mark, the exhale played and then over; broken off by a
/// push, nothing happens and a greater power is not used up.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_powers_are_cast_on_their_clip_s_mark() {
    use sky_game::player_graph::{Hands, PlayerGraph};
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let source = sky_game::animation::vfs_projects(Arc::clone(&f.setup.vfs));
    let third = source("meshes/actors/character/defaultmale.hkx").expect("body");
    let first = source(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("arms");
    let me = f.rt.player();
    for (edid, greater) in [
        ("PowerNordBattleCry", true),
        ("PowerKhajiitNightEye", false),
        ("PowerBretonAbsorbSpell", true),
        ("PowerDarkElfFlameCloak", true),
        ("DLC2ConjureDremoraButler", false),
    ] {
        let item = f.rt.find_magic_item(edid).expect(edid);
        assert!(f.rt.add_spell(me, item.id) || f.rt.actor_spells(me).contains(&item.id));
        assert!(f.rt.equip_voice_power(me, item.id), "{edid}");
        for drawn in [None, Some(Hands { right: 1, left: 0 })] {
            f.driver
                .set_player_graph(Some(PlayerGraph::new(Arc::clone(&third))));
            f.driver
                .set_view_graph(Some(PlayerGraph::first_person(Arc::clone(&first))));
            // A day on: a greater power is ready again.
            f.rt.advance_time(Duration::ZERO, false, 25.0);
            f.rt.dispel_spell(me, item.id);
            power_frames(&mut f, drawn, 2.0);
            let count = |f: &Fight| {
                let on = f.rt.active_effects(me);
                on.iter().filter(|e| e.source == item.id).count()
            };
            let was = count(&f);
            // Pressed twice, as a hammered key.
            for _ in 0..2 {
                let _ = f.driver.combat.player_shout(&f.rt);
                let _ = f
                    .driver
                    .player_shout_release(&mut f.rt, None, f.player, f.player, Vec3::X);
            }
            assert_eq!(count(&f), was, "{edid}: not on the key");
            assert!(f.rt.power_ready(item.id), "{edid}");
            let played = power_frames(&mut f, drawn, 0.6);
            let after = count(&f);
            eprintln!("{edid} drawn {}: {was} -> {after}", drawn.is_some());
            // Battle Cry is all area: its caster gets none of it.
            let on_self = item.effects.iter().any(|e| !e.spares_the_caster());
            assert_eq!(after != was, on_self, "{edid}");
            assert!(after <= item.effects.len(), "{edid}: {after}");
            assert_eq!(f.rt.power_ready(item.id), !greater, "{edid}");
            for view in &played {
                assert!(view.iter().any(|c| c.contains("shout_exhale")), "{view:?}");
            }
            power_frames(&mut f, drawn, 3.0);
            assert_eq!(count(&f), after, "{edid}: once");
            let played = power_frames(&mut f, drawn, 0.2);
            for view in &played {
                assert!(!view.iter().any(|c| c.contains("shout_")), "{view:?}");
            }
        }
    }

    // The weapons drawn before the mark: the graph leaves the exhale, so
    // the power goes then, and the voice is free.
    let item = f.rt.find_magic_item("PowerNordBattleCry").expect("SPEL");
    assert!(f.rt.equip_voice_power(me, item.id));
    f.rt.advance_time(Duration::ZERO, false, 25.0);
    power_frames(&mut f, None, 3.0);
    f.driver.combat.player_shout(&f.rt).expect("ready");
    power_frames(&mut f, None, 0.05);
    assert!(f.rt.power_ready(item.id), "before the mark");
    power_frames(&mut f, Some(Hands { right: 1, left: 0 }), 0.05);
    let after = f.driver.combat.player_shout(&f.rt);
    assert_eq!(after, Err(sky_runtime::shouts::NoShout::PowerUsed));

    // A push before the mark: nothing, and the power is kept.
    let item =
        f.rt.find_magic_item("PowerBretonAbsorbSpell")
            .expect("SPEL");
    assert!(f.rt.equip_voice_power(me, item.id));
    f.rt.advance_time(Duration::ZERO, false, 25.0);
    f.rt.dispel_spell(me, item.id);
    power_frames(&mut f, None, 3.0);
    let count = |f: &Fight| {
        let on = f.rt.active_effects(me);
        on.iter().filter(|e| e.source == item.id).count()
    };
    assert_eq!(count(&f), 0);
    f.driver.combat.player_shout(&f.rt).expect("ready");
    let _ = f
        .driver
        .player_shout_release(&mut f.rt, None, f.player, f.player, Vec3::X);
    f.rt.vm_mut().call_method(
        ObjRef::new(form_handle(bandit), "Actor"),
        "PushActorAway",
        vec![
            Value::Object(ObjRef::new(form_handle(me), "Actor")),
            Value::Float(1.0),
        ],
    );
    f.rt.run_ops(100_000);
    power_frames(&mut f, None, 5.0);
    assert!(f.driver.combat.take_player_knock().is_some(), "pushed");
    assert_eq!(count(&f), 0);
    assert!(f.rt.power_ready(item.id));
}
