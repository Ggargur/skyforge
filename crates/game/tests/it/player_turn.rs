//! The player's turn ([`sky_game::combat::player_turn`]): what the viewer
//! asks of the fight each frame, and what comes back for it to show. A
//! synthetic world ([`sky_world::perk_fixture`]); no game data, no GPU,
//! no scene.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::{ActorSpec, AiConfig, GameTime};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::ai::{AiDriver, AiFrame};
use sky_game::boot::GameLog;
use sky_game::combat::player_turn::{
    CombatFrame, Landed, PlayerTurn, PlayerTurnOutcome, player_turn,
};
use sky_game::combat::{BlowKind, Gear, SWING_HIT};
use sky_game::crime::Notice;
use sky_game::player::{Act, DEATH_RELOAD_TIME};
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_world::World;
use sky_world::perk_fixture as px;
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const DT: f32 = 1.0 / 60.0;
const PI: f32 = std::f32::consts::PI;

/// A form of `Perks.esp`, the second plugin.
fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

struct Arena {
    world: Arc<World<'static>>,
    rt: Runtime,
    driver: AiDriver,
    turn: PlayerTurn,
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
        ("UnarmedDamage", 30.0),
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
        turn: PlayerTurn::default(),
        collision: None,
        player: Vec3::ZERO,
        npc,
        hour: 12.0,
    }
}

impl Arena {
    /// The AI's frame, then the player's turn on it, as the viewer runs
    /// them.
    fn frame(&mut self, acts: Vec<Act>) -> PlayerTurnOutcome {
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
        self.turn_only(acts)
    }

    /// Frames until the player's swing is over: the player's blows, and
    /// the last frame's outcome with every notice gathered.
    fn swing_out(&mut self) -> (Vec<Landed>, PlayerTurnOutcome) {
        let me = self.rt.player();
        let mut hits = Vec::new();
        let mut all = PlayerTurnOutcome::default();
        for _ in 0..240 {
            let o = self.frame(Vec::new());
            hits.extend(o.landed.iter().filter(|l| l.blow.attacker == me).copied());
            all.notices.extend(o.notices);
            all.talk = all.talk.or(o.talk);
            all.jail = all.jail.or(o.jail);
            if self.driver.combat.player_swinging().is_none() {
                break;
            }
        }
        (hits, all)
    }

    /// The player's turn alone.
    fn turn_only(&mut self, acts: Vec<Act>) -> PlayerTurnOutcome {
        let corpses = |_: GlobalFormId| None;
        player_turn(
            acts,
            &mut CombatFrame {
                turn: &mut self.turn,
                driver: &mut self.driver,
                rt: &mut self.rt,
                world: &self.world,
                collision: self.collision.as_ref(),
                corpse_at: &corpses,
                dt: DT,
                feet: self.player,
                eye: self.player + Vec3::Z * EYE_HEIGHT,
                forward: Vec3::X,
                cell: None,
                asleep: false,
                meet_ref: None,
                meet_distance: 200.0,
            },
        )
    }

    fn town(yaw: f32) -> (Arena, GlobalFormId) {
        let mut a = arena(Vec3::new(70.0, 0.0, 0.0), yaw);
        let faction = id(px::CRIME_FACTION);
        a.rt.set_crime_faction(a.npc, Some(faction));
        for _ in 0..90 {
            a.frame(Vec::new());
        }
        (a, faction)
    }
}

/// Flat ground around the origin.
fn ground() -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: not found")));
    let mut w = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    w.add_terrain(
        1,
        glam::Vec2::new(-1024.0, -2048.0),
        vec![0.0f32; 33 * 33],
        [false; 4],
    );
    assert!(w.settle(std::time::Duration::from_secs(5)));
    w
}

#[test]
fn the_players_death_runs_its_course_and_asks_for_the_reload_once() {
    let mut a = arena(Vec3::new(70.0, 0.0, 0.0), PI);
    let player = a.rt.player();
    a.rt.set_actor_value(player, "Health", 20.0);
    a.driver.combat.start(a.npc, player);
    let mut died_at = None;
    let mut killing = Vec::new();
    let mut pushes = Vec::new();
    for i in 0..(30.0 / DT) as usize {
        let o = a.frame(Vec::new());
        killing.extend(
            o.landed
                .iter()
                .filter(|l| l.blow.outcome == HitOutcome::Killed)
                .map(|l| l.blow),
        );
        pushes.extend(o.kill_pushes.iter().copied());
        if o.died {
            assert!(died_at.replace(i).is_none(), "it dies once");
            assert!(o.halts_input(), "a body does not walk");
            assert!(a.turn.is_dead());
            break;
        }
    }
    let died_at = died_at.expect("the player died");
    // The blow that killed it, and the push it gave the corpse.
    assert_eq!(killing.len(), 1, "{killing:?}");
    assert_eq!((killing[0].target, killing[0].attacker), (player, a.npc));
    assert_eq!(killing[0].kind, BlowKind::Melee);
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].0, player);
    assert!(pushes[0].1.truncate().length() > 0.0, "{:?}", pushes[0]);
    // A weapon's lands somewhere: at the height its attacker swings.
    let at = pushes[0].2.expect("a place");
    let from = a.driver.ai.actor(a.npc).unwrap().feet();
    assert!(at.z - from.z > 50.0, "{at} from {from}");

    // Dead: no act reaches the fight or the viewer, and nothing lands.
    let o = a.frame(vec![Act::Attack, Act::Walk, Act::Forward]);
    assert!(!o.died);
    assert!(o.landed.is_empty());
    assert!(a.driver.combat.player_swinging().is_none());
    assert!(o.viewer_acts.is_empty(), "{:?}", o.viewer_acts);
    // The reload is asked for once, after fPlayerDeathReloadTime (the
    // default: this world has no such setting).
    let mut reloads = Vec::new();
    for i in died_at + 1..died_at + 1 + (2.0 * DEATH_RELOAD_TIME / DT) as usize {
        if a.frame(Vec::new()).reload_after_death {
            reloads.push(i - died_at);
        }
    }
    assert_eq!(reloads.len(), 1, "{reloads:?}");
    let seconds = reloads[0] as f32 * DT;
    assert!(
        (seconds - DEATH_RELOAD_TIME).abs() < 3.0 * DT,
        "{seconds} s"
    );
    // A load starts it over.
    a.turn.save_loading();
    assert!(!a.turn.is_dead());
}

#[test]
fn hitting_a_citizen_who_sees_it_comes_back_as_a_swing_and_a_notice() {
    let (mut a, faction) = Arena::town(PI);
    a.turn_only(vec![Act::Ready]);
    let o = a.turn_only(vec![Act::Attack]);
    assert!(o.landed.is_empty(), "nothing lands on the press");
    // The swing: one blow, with where it came from and went.
    let (hits, o) = a.swing_out();
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!(hit.blow.attacker, a.rt.player());
    assert_eq!(hit.blow.target, a.npc);
    assert!(matches!(hit.blow.outcome, HitOutcome::Damaged(_)));
    assert_eq!(hit.from, Some(a.player));
    assert_eq!(hit.to, Some(Vec3::new(70.0, 0.0, 0.0)));
    // The crime: seen, so the bounty and its notice; no arrest asked.
    assert_eq!(o.notices, vec![Notice::BountyAdded { faction, gold: 40 }]);
    assert_eq!(a.rt.crime_gold(faction).violent, 40);
    assert_eq!(o.talk, None);
    assert_eq!(o.jail, None);
}

#[test]
fn with_the_weapons_away_the_attack_key_only_draws_them() {
    let (mut a, _) = Arena::town(PI);
    a.turn_only(vec![Act::Attack]);
    assert!(a.turn.drawn());
    assert!(a.driver.combat.player_swinging().is_none());
}

/// The town's citizen before a player with its weapons out.
fn armed() -> Arena {
    let (mut a, _) = Arena::town(PI);
    a.turn_only(vec![Act::Ready]);
    a
}

#[test]
fn a_press_during_a_swing_neither_restarts_it_nor_adds_a_hit() {
    let mut a = armed();
    a.turn_only(vec![Act::Attack]);
    let mut hits = Vec::new();
    // A key pressed every frame, for as long as one swing lasts.
    let mut frames = 0;
    while hits.is_empty() {
        let o = a.frame(vec![Act::Attack]);
        hits.extend(o.landed);
        frames += 1;
        assert!(frames < 120, "the swing never hit");
    }
    // Without a graph the hit is at SWING_HIT, not on the press.
    let seconds = frames as f32 * DT;
    assert!((seconds - SWING_HIT).abs() < 2.0 * DT, "{seconds} s");
    assert_eq!(hits.len(), 1);
}

#[test]
fn keys_pressed_fast_hit_no_more_often_than_swings_last() {
    let mut a = armed();
    let mut hits = 0;
    let seconds = 4.0;
    for _ in 0..(seconds / DT) as usize {
        hits += a
            .frame(vec![Act::Attack])
            .landed
            .iter()
            .filter(|l| l.blow.attacker == a.rt.player())
            .count();
    }
    // Chained in the window, at most one hit each SWING_HIT.
    assert!(
        hits >= 2 && hits <= (seconds / SWING_HIT) as usize + 1,
        "{hits}"
    );
}

#[test]
fn a_power_attacks_stamina_is_paid_as_it_starts_and_once() {
    let mut a = armed();
    let me = a.rt.player();
    let stamina = |a: &Arena| a.rt.actor_value(me, "stamina").unwrap_or(0.0);
    let before = stamina(&a);
    a.turn_only(vec![Act::Power]);
    let paid = before - stamina(&a);
    assert!(paid > 0.0, "{before}");
    // Another press while it lasts costs nothing, and the hit no more.
    a.turn_only(vec![Act::Power]);
    assert_eq!(before - stamina(&a), paid);
    let (hits, _) = a.swing_out();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].blow.power);
}

#[test]
fn the_target_is_the_one_there_at_the_hit_not_at_the_press() {
    let mut a = armed();
    // Out of reach as the key is pressed, in reach by the hit.
    a.player = Vec3::new(-600.0, 0.0, 0.0);
    a.turn_only(vec![Act::Attack]);
    a.player = Vec3::ZERO;
    let (hits, _) = a.swing_out();
    assert_eq!(hits.len(), 1, "{hits:?}");
    // And the other way round: stepped away, it misses.
    a.turn_only(vec![Act::Attack]);
    a.player = Vec3::new(-600.0, 0.0, 0.0);
    let (hits, _) = a.swing_out();
    assert!(hits.is_empty(), "{hits:?}");
}

/// Something that happens to a player in the middle of a swing.
type Interrupt = fn(&mut Arena);

#[test]
fn what_ends_a_swing_early_leaves_no_hit_to_come() {
    let ends: [(&str, Interrupt); 3] = [
        ("weapons put away", |a| {
            a.turn_only(vec![Act::Ready]);
        }),
        ("a load", |a| a.driver.combat.loaded()),
        ("another weapon", |a| {
            let me = a.rt.player();
            use sky_world::actors::ActorRecords;
            let sword = a.world.form(id(px::BOW));
            let Some(sky_world::actors::Form::Weapon(info)) = sword else {
                panic!("{sword:?}")
            };
            let gear = Gear {
                weapon: Some(sky_world::actors::EquippedWeapon {
                    form: id(px::BOW),
                    info,
                }),
                ..Gear::default()
            };
            a.driver.combat.set_gear(me, gear);
        }),
    ];
    for (what, end) in &ends {
        let mut a = armed();
        a.turn_only(vec![Act::Attack]);
        assert!(a.driver.combat.player_swinging().is_some(), "{what}");
        end(&mut a);
        let (hits, _) = a.swing_out();
        assert!(hits.is_empty(), "{what}: {hits:?}");
    }
}

#[test]
fn a_guard_asks_for_the_arrest_through_the_turn_and_it_is_given_up() {
    let mut a = arena(Vec3::new(450.0, 0.0, 0.0), PI);
    a.collision = Some(ground());
    let faction = id(px::CRIME_FACTION);
    a.rt.set_crime_faction(a.npc, Some(faction));
    assert!(a.rt.add_to_faction(a.npc, id(px::GUARD_FACTION)));
    assert!(a.rt.mod_crime_gold(faction, 40, true));
    let mut asked = None;
    for i in 0..(8.0 / DT) as usize {
        let o = a.frame(Vec::new());
        if o.talk.is_some() {
            asked = Some((i, o.talk));
            break;
        }
    }
    let (_, guard) = asked.expect("the guard asks");
    assert_eq!(guard, Some(a.npc));
    assert_eq!(a.turn.law.arresting(), Some(a.npc));
    assert_eq!(a.rt.arresting(), Some(a.npc));
    // Nobody starts the dialogue: the arrest is given up, asked again
    // later; the request is not repeated meanwhile.
    for _ in 0..((sky_game::crime::ARREST_WAIT + 0.1) / DT) as usize {
        assert_eq!(a.frame(Vec::new()).talk, None);
    }
    assert_eq!(a.turn.law.arresting(), None);
}

#[test]
fn the_viewers_own_acts_go_back_in_order_and_ready_and_sneak_are_the_turns() {
    let (mut a, _) = Arena::town(PI);
    // Bare hands: a block is a block, Torch, Walk and the keys are the
    // viewer's, in the order they came.
    let o = a.turn_only(vec![
        Act::Torch,
        Act::Walk,
        Act::Jump,
        Act::Forward,
        Act::Stop,
    ]);
    assert_eq!(
        o.viewer_acts,
        vec![Act::Torch, Act::Walk, Act::Jump, Act::Forward, Act::Stop]
    );
    assert!(!a.turn.drawn());
    // Ready is the player's own: it toggles the weapons out and away.
    let o = a.turn_only(vec![Act::Ready]);
    assert!(o.viewer_acts.is_empty());
    assert!(a.turn.drawn());
    a.turn_only(vec![Act::Ready]);
    assert!(!a.turn.drawn());
    // Sneaking is the fight's; the outcome says whether it is on.
    let o = a.turn_only(vec![Act::Sneak]);
    assert!(o.sneaking);
    let o = a.turn_only(vec![Act::Sneak]);
    assert!(!o.sneaking);
}

#[test]
fn with_a_bow_in_hand_the_attack_key_draws_in_the_same_frame() {
    use sky_world::actors::{ActorRecords, AmmoInfo, EquippedAmmo, EquippedWeapon, Form};
    let (mut a, _) = Arena::town(PI);
    let me = a.rt.player();
    let bow = match a.world.form(id(px::BOW)) {
        Some(Form::Weapon(info)) => EquippedWeapon {
            form: id(px::BOW),
            info,
        },
        other => panic!("{other:?}"),
    };
    let arrow = id(0x1BF0);
    let gear = Gear {
        ranged: Some(bow),
        ammo: Some(EquippedAmmo {
            form: arrow,
            info: AmmoInfo {
                damage: 8.0,
                ..AmmoInfo::default()
            },
            projectile: None,
        }),
        ..Gear::default()
    };
    a.driver.combat.set_gear(me, gear.clone());
    a.rt.add_item(me, arrow, 3);
    // A tap: the key goes down and up within the frame. It draws; it
    // does not swing at the citizen two steps away.
    let o = a.turn_only(vec![Act::Attack]);
    assert!(o.landed.is_empty() && a.driver.combat.player_swinging().is_none());
    assert_eq!(a.driver.combat.player.draw, Some(0.0));
    assert!(a.turn.drawn());
    // Let go at once it shoots nothing, and the graph leaves the draw.
    a.driver.told = Some(Vec::new());
    a.turn_only(vec![Act::Loose]);
    assert_eq!(a.driver.combat.player.draw, None);
    assert_eq!(a.driver.told.take(), Some(vec!["BowCancel".to_owned()]));
    // A push breaks a draw off, and a load forgets one: the graph is told.
    // The frame before reads the inventory, which has no bow.
    a.frame(Vec::new());
    a.driver.combat.set_gear(me, gear);
    a.turn_only(vec![Act::Attack]);
    assert!(a.driver.combat.player.draw.is_some());
    a.driver.told = Some(Vec::new());
    a.rt.push_actor_away(a.npc, me, 10.0);
    a.frame(Vec::new());
    assert_eq!(a.driver.combat.player.draw, None);
    let told = a.driver.told.take().expect("told");
    assert!(told.iter().any(|t| t == "attackStop"), "{told:?}");
    // The push staggers: nothing is drawn until that is over.
    a.turn_only(vec![Act::Attack]);
    assert_eq!(a.driver.combat.player.draw, None);
    for _ in 0..90 {
        a.frame(Vec::new());
    }
    a.turn_only(vec![Act::Attack]);
    a.driver.told = Some(Vec::new());
    a.driver.forget_fights();
    let told = a.driver.told.take().expect("told");
    assert!(told.iter().any(|t| t == "BowCancel"), "{told:?}");
}

const RIGHT_DOWN: Act = Act::Button {
    left: false,
    down: true,
};
const RIGHT_UP: Act = Act::Button {
    left: false,
    down: false,
};

#[test]
fn a_tap_of_the_attack_button_swings_and_holding_it_is_a_power_attack() {
    let (mut a, _) = Arena::town(PI);
    let me = a.rt.player();
    a.rt.set_actor_value(me, "Stamina", 100.0);
    let stamina = |a: &Arena| a.rt.actor_value(me, "Stamina").expect("stamina");
    let swings = |a: &Arena| a.driver.combat.player_swinging().is_some();
    // With the weapons away the button only draws them.
    a.turn_only(vec![RIGHT_DOWN, RIGHT_UP]);
    assert!(a.turn.drawn());
    assert!(!swings(&a));
    // A tap: the swing on letting go, no stamina.
    a.turn_only(vec![RIGHT_DOWN]);
    assert!(!swings(&a));
    a.turn_only(vec![RIGHT_UP]);
    assert!(swings(&a));
    let (hits, _) = a.swing_out();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(!hits[0].blow.power);
    assert_eq!(stamina(&a), 100.0);
    // Held: the power attack by itself, once, and nothing on letting go.
    let mut hits = Vec::new();
    a.frame(vec![RIGHT_DOWN]);
    for _ in 0..240 {
        hits.extend(a.frame(Vec::new()).landed);
    }
    hits.retain(|l| l.blow.attacker == me);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].blow.power);
    assert!(stamina(&a) < 100.0, "a power attack costs stamina");
    a.turn_only(vec![RIGHT_UP]);
    assert!(!swings(&a));
}

#[test]
fn a_menu_or_a_load_drops_the_button_held() {
    let (mut a, _) = Arena::town(PI);
    a.turn_only(vec![Act::Ready]);
    for drop in [false, true] {
        a.turn_only(vec![RIGHT_DOWN]);
        if drop {
            a.turn.save_loaded(&mut a.rt);
        } else {
            a.turn_only(vec![Act::LetGo]);
        }
        a.turn_only(vec![RIGHT_UP]);
        let mut swings = 0;
        for _ in 0..60 {
            a.turn_only(Vec::new());
            swings += usize::from(a.driver.combat.player_swinging().is_some());
        }
        assert_eq!(swings, 0, "load: {drop}");
    }
}

#[test]
fn a_weapon_only_in_the_left_hand_is_swung_by_the_left_button() {
    use sky_game::combat::Swing;
    use sky_world::actors::{ActorRecords, EquippedWeapon, Form};
    let (mut a, _) = Arena::town(PI);
    let me = a.rt.player();
    let Some(Form::Weapon(info)) = a.world.form(id(px::BOW)) else {
        panic!("a weapon record");
    };
    // Its record stands in for a one-handed weapon: only the hand counts.
    let left = EquippedWeapon {
        form: id(px::BOW),
        info,
    };
    a.driver.combat.set_gear(
        me,
        Gear {
            left: Some(left),
            ..Gear::default()
        },
    );
    a.turn_only(vec![Act::Ready]);
    let swung = |a: &mut Arena, left| {
        let down = |down| Act::Button { left, down };
        a.turn_only(vec![down(true)]);
        a.turn_only(vec![down(false)]);
        let swing = a.driver.combat.player_swinging().map(|s| s.swing);
        a.driver.combat.player_end_swing();
        swing
    };
    assert_eq!(swung(&mut a, true), Some(Swing::Left));
    // The right button swings the empty right hand.
    assert_eq!(swung(&mut a, false), Some(Swing::Right));
    // The block key has no block to give: it swings the left too.
    a.turn_only(vec![Act::Block]);
    let swing = a.driver.combat.player_swinging().map(|s| s.swing);
    assert_eq!(swing, Some(Swing::Left));
}

#[test]
fn a_weapon_put_in_the_left_hand_leaves_the_block_to_come_down() {
    use sky_world::actors::{ActorRecords, EquippedWeapon, Form};
    let (mut a, _) = Arena::town(PI);
    let me = a.rt.player();
    let Some(Form::Weapon(info)) = a.world.form(id(px::BOW)) else {
        panic!("a weapon record");
    };
    let held = EquippedWeapon {
        form: id(px::BOW),
        info,
    };
    let mut gear = Gear {
        weapon: Some(held),
        ..Gear::default()
    };
    a.driver.combat.set_gear(me, gear.clone());
    a.turn_only(vec![Act::Ready]);
    a.turn_only(vec![Act::Block]);
    // A script fills the left hand while the key is held.
    gear.left = gear.weapon.clone();
    a.driver.combat.set_gear(me, gear);
    a.turn_only(vec![Act::Unblock]);
    assert!(!a.driver.combat.player_drop().0, "the block stayed up");
}

/// A swimmer's weapons go away, and the keys that would draw them, fight
/// or sneak do nothing until it is on land again.
#[test]
fn a_swimmer_neither_fights_nor_sneaks() {
    let mut a = armed();
    a.turn.set_swimming(true);
    assert!(!a.turn.drawn());
    let o = a.turn_only(vec![
        Act::Ready,
        Act::Attack,
        Act::Sneak,
        Act::Button {
            left: false,
            down: true,
        },
        Act::Torch,
    ]);
    assert!(!a.turn.drawn() && !o.sneaking);
    assert!(a.driver.combat.player_swinging().is_none());
    assert_eq!(o.viewer_acts, vec![Act::Torch]);
    a.turn.set_swimming(false);
    assert!(!a.turn.drawn(), "they stay away");
    a.turn_only(vec![Act::Ready]);
    assert!(a.turn.drawn());
}
