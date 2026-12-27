//! Helgen's keep on the real data: from the yard through a front door after
//! Hadvar or Ralof, the hands cut free, the gear in the first room, the
//! first fight of each side, the store room after both and, after Ralof,
//! the torture room, with no stage set. The test here plays both sides with the
//! menus from a save made at the choice, and loads at the stages on the
//! way; the walk from a new game goes on into the keep in
//! `opening_unbroken_real.rs`.

use glam::Vec3;
use sky_game::session::Input;
use sky_game::session::new_game::OPENING_QUEST;
use sky_loadorder::GlobalFormId;
use sky_runtime::player_controls::PlayerControls;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};
use crate::opening_unbroken_real::{
    Follower, alias, done, new_game, position, save_as, step, to_the_choice,
};

/// `HelgenKeep01`.
const KEEP: GlobalFormId = GlobalFormId(0x0005_DE24);
/// The front doors seen from inside.
const FRONT_DOORS: [GlobalFormId; 2] = [GlobalFormId(0x0009_09D2), GlobalFormId(0x0005_DF95)];
/// `PrisonerCuffsPlayer`.
const CUFFS: GlobalFormId = GlobalFormId(0x0010_E039);
/// `MQ101KeepDoorKey`.
const KEY: GlobalFormId = GlobalFormId(0x000B_5178);
/// The enemies stage 250 brings in on each side (aliases of `MQ101`): the
/// trophy room's prisoners on Hadvar's, the captain and her soldier on
/// Ralof's.
const ENEMIES: [[u32; 2]; 2] = [[152, 170], [173, 174]];
/// `MQ101KeepDoor01Ref`, the way on from the first room on Ralof's side.
const WAY_ON: GlobalFormId = GlobalFormId(0x0009_B0A5);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Side {
    Hadvar,
    Ralof,
}

impl Side {
    fn guide(self) -> u32 {
        match self {
            Side::Hadvar => 1,
            Side::Ralof => 12,
        }
    }

    /// The stage of the trigger inside its door.
    fn stage(self) -> u16 {
        match self {
            Side::Hadvar => 210,
            Side::Ralof => 220,
        }
    }

    /// From the yard into the automatic door on this side.
    fn way_in(self) -> Vec<Vec3> {
        match self {
            Side::Hadvar => vec![
                Vec3::new(16300.0, -78750.0, 8200.0),
                Vec3::new(15300.0, -79000.0, 8200.0),
                Vec3::new(14682.0, -78892.0, 8200.0),
                Vec3::new(14550.0, -78550.0, 8200.0),
            ],
            Side::Ralof => vec![
                Vec3::new(15890.0, -78351.0, 8189.0),
                Vec3::new(15691.0, -77589.0, 8187.0),
                Vec3::new(15590.0, -77290.0, 8187.0),
            ],
        }
    }

    /// The warden's chest, or Gunjar's body.
    fn gear(self) -> GlobalFormId {
        GlobalFormId(match self {
            Side::Hadvar => 0x000B_622E,
            Side::Ralof => 0x000B_1694,
        })
    }

    /// The iron sword of the chest, or the iron war axe of the body.
    fn weapon(self) -> GlobalFormId {
        GlobalFormId(match self {
            Side::Hadvar => 0x0001_2EB7,
            Side::Ralof => 0x0001_3790,
        })
    }
}

fn player(r: &Headless) -> GlobalFormId {
    r.session.runtime().expect("scripts").player()
}

fn in_keep(r: &Headless, id: GlobalFormId) -> bool {
    r.session.runtime().expect("scripts").parent_cell(id) == Some(KEEP)
}

/// Walks up to within `near` of `to`, and lets go of the keys.
fn walk_up(r: &mut Headless, follower: &mut Follower, to: Vec3, near: f32) {
    let me = player(r);
    for _ in 0..600 {
        if position(r, me).truncate().distance(to.truncate()) < near {
            break;
        }
        follower.head(r, to, false);
    }
    follower.stop(r);
    let at = position(r, me);
    assert!(
        at.truncate().distance(to.truncate()) < near,
        "{at} short of {to}"
    );
}

/// From the yard through the side's door, until the guide is inside too and
/// stage 250 has shut the front doors.
pub(crate) fn into_the_keep(r: &mut Headless, side: Side, turns: f32) {
    let me = player(r);
    let mut follower = Follower::turning(turns);
    let (way, mut next, mut frames) = (side.way_in(), 0, 0);
    while !in_keep(r, me) {
        assert!(frames < 1500, "not in: {}", position(r, me));
        let here = position(r, me).truncate();
        if here.distance(way[next].truncate()) < 80.0 && next + 1 < way.len() {
            next += 1;
        }
        follower.head(r, way[next], frames % 40 > 30);
        frames += 1;
    }
    follower.stop(r);
    let guide = alias(r, side.guide());
    let mut frames = 0;
    while !(done(&r.session, side.stage()) && done(&r.session, 250) && in_keep(r, guide)) {
        assert!(frames < 1800, "no guide: {}", position(r, guide));
        step(r, &Input::default());
        frames += 1;
    }
    let rt = r.session.runtime().expect("scripts");
    for door in FRONT_DOORS {
        let info = rt.reference_info(door).expect("a door");
        assert!(info.activation_blocked, "{:08x}", door.0);
    }
}

/// To the guide, until the scene has cut the player's hands free (240) and
/// pointed to the gear (255).
pub(crate) fn to_the_gear(r: &mut Headless, side: Side, turns: f32) {
    let me = player(r);
    let guide = alias(r, side.guide());
    let mut follower = Follower::turning(turns);
    let mut frames = 0;
    while !done(&r.session, 255) {
        assert!(
            frames < 9000,
            "no 255: me {} guide {}",
            position(r, me),
            position(r, guide)
        );
        // He waits for the player to come to him.
        let to = position(r, guide);
        let far = position(r, me).distance(to) > 90.0;
        if far && r.session.player_controls().movement {
            follower.head(r, to, false);
        } else {
            follower.stop(r);
        }
        frames += 1;
    }
    follower.stop(r);
    assert!(done(&r.session, 240), "no 240");
    free(r);
}

/// The controls are the player's, and the cuffs are off.
fn free(r: &Headless) {
    let controls = r.session.player_controls();
    assert!(controls.movement && controls.activate && controls.fighting);
    let rt = r.session.runtime().expect("scripts");
    assert_eq!(rt.item_count(rt.player(), CUFFS), 0);
}

/// Up to the chest or the body, and opens it: stage 257.
pub(crate) fn open_the_gear(r: &mut Headless, side: Side, turns: f32) {
    let gear = side.gear();
    let at = position(r, gear);
    let mut follower = Follower::turning(turns);
    // Gunjar lies where the player already stands, by Ralof; the chest is
    // across the room.
    if side == Side::Hadvar {
        walk_up(r, &mut follower, at + Vec3::new(90.0, 90.0, 0.0), 50.0);
        walk_up(r, &mut follower, at, 110.0);
    }
    for _ in 0..30 {
        step(r, &Input::default());
    }
    // The guide may stand in the way of one side of the body: aim at
    // others, then from another spot.
    'spots: for spot in [
        None,
        Some((-80.0, 0.0)),
        Some((0.0, -80.0)),
        Some((80.0, 0.0)),
    ] {
        if let Some((x, y)) = spot {
            walk_up(r, &mut follower, at + Vec3::new(x, y, 0.0), 45.0);
        }
        for off in [Vec3::Z * 10.0, Vec3::new(-30.0, -30.0, -10.0)] {
            r.face(at + off);
            r.tap(KeyCode::KeyE);
            r.wait(60);
            if done(&r.session, 257) {
                break 'spots;
            }
        }
    }
    assert!(done(&r.session, 257), "not opened: {side:?}");
}

/// Take All in the container menu, then the weapon from the inventory menu.
fn take_and_wield(r: &mut Headless, side: Side) {
    r.tap(KeyCode::KeyR);
    r.wait(60);
    let me = player(r);
    let rt = r.session.runtime().expect("scripts");
    assert_eq!(rt.item_count(me, side.weapon()), 1, "not taken");
    // Hadvar's chest has the key too.
    assert_eq!(done(&r.session, 260), side == Side::Hadvar);
    assert_eq!(rt.item_count(me, KEY), u32::from(side == Side::Hadvar));
    r.tap(KeyCode::KeyI);
    r.wait(60);
    r.tap(KeyCode::ArrowRight);
    r.wait(10);
    let weapon = side.weapon();
    let wielded = |r: &Headless| {
        let rt = r.session.runtime().expect("scripts");
        rt.inventory(player(r)).equipped.contains(&weapon)
    };
    for _ in 0..8 {
        r.tap(KeyCode::Enter);
        r.wait(10);
        if wielded(r) {
            break;
        }
        r.tap(KeyCode::ArrowDown);
        r.wait(10);
    }
    assert!(wielded(r), "not wielded");
    r.tap(KeyCode::Tab);
    r.wait(60);
    assert!(done(&r.session, 258), "no 258");
}

/// What a load must bring back.
struct Before {
    controls: PlayerControls,
    guide: Vec3,
    scene: Option<u32>,
    enemies: [bool; 2],
}

/// The scene that leads the side: `MQ101KeepIntroSceneA` or B up to the
/// first fight, `MQ101KeepScene2A` or B from stage 300.
fn scene(r: &Headless, side: Side) -> GlobalFormId {
    let on = done(&r.session, 300);
    GlobalFormId(match (side, on) {
        (Side::Hadvar, false) => 0x0002_0167,
        (Side::Ralof, false) => 0x0004_E1E2,
        (Side::Hadvar, true) => 0x0002_6358,
        (Side::Ralof, true) => 0x000B_622C,
    })
}

fn look(r: &Headless, side: Side) -> Before {
    let rt = r.session.runtime().expect("scripts");
    let guide = alias(r, side.guide());
    assert!(in_keep(r, guide) && in_keep(r, player(r)));
    Before {
        controls: r.session.player_controls(),
        guide: position(r, guide),
        scene: rt.scene_phase(scene(r, side)),
        enemies: ENEMIES[side as usize].map(|a| {
            let e = alias(r, a);
            let actor = rt.actor_value(e, "Health").is_some();
            assert!(actor, "alias {a} is no actor");
            !rt.is_disabled(e) && !rt.is_dead(e)
        }),
    }
}

/// Steps until the guide has stood still for two seconds (or a minute).
fn let_him_stand(r: &mut Headless, side: Side) {
    let guide = alias(r, side.guide());
    let (mut was, mut still, mut frames) = (position(r, guide), 0, 0);
    while still < 30 && frames < 900 {
        step(r, &Input::default());
        let at = position(r, guide);
        still = if at.distance(was) < 2.0 { still + 1 } else { 0 };
        (was, frames) = (at, frames + 1);
    }
}

/// Saves at the stage just reached, once the guide stands, plays on a
/// little and loads: the controls, the guide, the scene and the enemies
/// are as they were.
fn load_here(r: &mut Headless, side: Side, name: &str, enemies: bool) {
    let_him_stand(r, side);
    let was = look(r, side);
    assert!(was.scene.is_some(), "{name}: no scene");
    save_as(r, name);
    for _ in 0..150 {
        step(r, &Input::default());
    }
    std::fs::copy(r.dir.path().join(name), r.save_path()).expect("copied");
    r.quickload();
    for _ in 0..30 {
        step(r, &Input::default());
    }
    let now = look(r, side);
    assert_eq!(now.controls, was.controls, "{name}");
    assert!(
        now.guide.distance(was.guide) < 200.0,
        "{name}: {}",
        now.guide
    );
    assert!(now.scene >= was.scene, "{name}: {:?}", now.scene);
    assert_eq!(now.enemies, was.enemies, "{name}");
    assert_eq!(now.enemies, [enemies; 2], "{name}");
}

fn way_on_locked(r: &Headless) -> bool {
    let rt = r.session.runtime().expect("scripts");
    rt.reference_info(WAY_ON).expect("the door").locked
}

/// The captain and her soldier open the gate and come in (275), Ralof
/// turns on them (270), and with both dead (280) he takes the key and
/// opens the way on (285, 300). The player only stands there, made hard to
/// kill: the fight is Ralof's.
fn first_fight(r: &mut Headless) {
    assert!(way_on_locked(r));
    let me = player(r);
    let rt = r.session.runtime_mut().expect("scripts");
    rt.set_actor_value(me, "Health", 100_000.0);
    let mut frames = 0;
    while !done(&r.session, 300) {
        assert!(
            frames < 20_000,
            "no 300: {:?}",
            r.session
                .runtime()
                .and_then(|rt| rt.quest(OPENING_QUEST))
                .map(|q| q.stages_done)
        );
        step(r, &Input::default());
        frames += 1;
    }
    // The stage's fragment unlocks the door; it may run a few frames on.
    for _ in 0..30 {
        step(r, &Input::default());
    }
    for stage in [270, 275, 280, 285] {
        assert!(done(&r.session, stage), "no {stage}");
    }
    assert!(!way_on_locked(r), "the way on is locked");
}

/// After Hadvar through the first gate (265) and the second (267, 268) to
/// the prisoners, who turn on them (270). From there the player only
/// stands, made hard to kill: the fight is Hadvar's (280), and so is the
/// way on (300).
fn hadvars_first_fight(r: &mut Headless, turns: f32) {
    let me = player(r);
    let rt = r.session.runtime_mut().expect("scripts");
    rt.set_actor_value(me, "Health", 100_000.0);
    let mut follower = Follower::turning(turns);
    follower.other = Some(Side::Hadvar.guide());
    let follow = |r: &mut Headless, follower: &mut Follower, stage| {
        let mut frames = 0;
        while !done(&r.session, stage) {
            assert!(
                frames < 9000,
                "no {stage}: me {} Hadvar {}",
                position(r, me),
                position(r, alias(r, Side::Hadvar.guide()))
            );
            follower.frame(r);
            frames += 1;
        }
    };
    follow(r, &mut follower, 268);
    follower.stop(r);
    // His package to pull the second gate's lever is still the scene's:
    // after the load he must not leave for his alias's patrol outside.
    load_here(r, Side::Hadvar, "second gate", true);
    follow(r, &mut follower, 270);
    follower.stop(r);
    let mut frames = 0;
    while !done(&r.session, 300) {
        assert!(
            frames < 9000,
            "no 300: Hadvar {}",
            position(r, alias(r, Side::Hadvar.guide()))
        );
        step(r, &Input::default());
        frames += 1;
    }
    for stage in [265, 267, 268, 270, 280] {
        assert!(done(&r.session, stage), "no {stage}");
    }
    for enemy in ENEMIES[Side::Hadvar as usize] {
        let rt = r.session.runtime().expect("scripts");
        assert!(rt.is_dead(alias(r, enemy)), "alias {enemy} alive");
    }
}

/// The door from the foot of the stairs into the store room. Whoever goes
/// through shuts it behind him.
const STORE_ROOM_DOOR: GlobalFormId = GlobalFormId(0x0009_38F2);
/// The middle of its leaf.
const STORE_ROOM_LEAF: Vec3 = Vec3::new(1152.0, 4176.0, -70.0);

/// The player who comes to the store room's door after his guide has shut
/// it opens it, with the use key. Returns the frames that took.
fn open_the_store_room(r: &mut Headless, follower: &mut Follower) -> usize {
    let here = position(r, player(r));
    let rt = r.session.runtime().expect("scripts");
    // `GetOpenState`: 3 is closed.
    let shut = rt
        .reference_info(STORE_ROOM_DOOR)
        .expect("the door")
        .open_state
        == 3;
    let before_it = here.x < STORE_ROOM_LEAF.x && here.distance(STORE_ROOM_LEAF) < 120.0;
    if shut && before_it {
        follower.stop(r);
        // It may have jumped at the door: it lands first.
        follower.stand(r, 15);
        r.face(STORE_ROOM_LEAF);
        r.tap(KeyCode::KeyE);
        follower.stand(r, 15);
        // Stopping, standing twice and the key down and up.
        return 33;
    }
    0
}

/// On after Hadvar from the first room: down the stairs (305) and through
/// the store room's fight (310, 320, 340), all of it his and the others'.
/// He stood at the foot of the stairs while he took an enemy through a wall.
fn hadvars_way_down(r: &mut Headless, turns: f32) {
    let mut follower = Follower::turning(turns);
    follower.other = Some(Side::Hadvar.guide());
    let mut frames = 0;
    while !done(&r.session, 340) {
        assert!(
            frames < 12_000,
            "no 340: Hadvar {} me {}",
            position(r, alias(r, Side::Hadvar.guide())),
            position(r, player(r))
        );
        frames += open_the_store_room(r, &mut follower);
        follower.frame(r);
        frames += 1;
    }
    follower.stop(r);
    for stage in [305, 310, 320] {
        assert!(done(&r.session, stage), "no {stage}");
    }
    load_here(r, Side::Hadvar, "store room", false);
}

/// The middle of the trigger that sets stage 360 (REFR `0005CEE3`), at
/// floor height.
const AROUND_THE_CORNER: Vec3 = Vec3::new(1290.0, 2698.0, -116.0);

/// On after Ralof down the stairs, through the store room (310 to 340) to
/// the torture room (368), where the torturer dies (380). The player
/// only follows him: the fights are his and the others'.
fn ralofs_way_down(r: &mut Headless, turns: f32) {
    let mut follower = Follower::turning(turns);
    follower.other = Some(Side::Ralof.guide());
    for (stage, name) in [(310, "store room"), (380, "torture room")] {
        let mut frames = 0;
        while !done(&r.session, stage) {
            assert!(
                frames < 12_000,
                "no {stage}: Ralof {} me {} stages {:?}",
                position(r, alias(r, Side::Ralof.guide())),
                position(r, player(r)),
                r.session
                    .runtime()
                    .and_then(|rt| rt.quest(OPENING_QUEST))
                    .map(|q| q.stages_done)
            );
            frames += open_the_store_room(r, &mut follower);
            // Ralof waits round the corner for the player to come up to
            // him (stage 360, the trigger's box): once at his heels, on
            // into the box.
            let lead = position(r, alias(r, Side::Ralof.guide()));
            let near = position(r, player(r)).distance(lead) < 300.0;
            if near && done(&r.session, 340) && !done(&r.session, 360) {
                follower.head(r, AROUND_THE_CORNER, false);
            } else {
                follower.frame(r);
            }
            frames += 1;
        }
        follower.stop(r);
        load_here(r, Side::Ralof, name, false);
    }
    for stage in [305, 310, 320, 340, 368] {
        assert!(done(&r.session, stage), "no {stage}");
    }
    let torturer = alias(r, 71);
    let rt = r.session.runtime().expect("scripts");
    assert!(rt.is_dead(torturer), "the torturer lives");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn both_sides_reach_the_gear_in_the_keep_from_a_save_at_the_choice() {
    let Some(mut walk) = new_game() else {
        return;
    };
    let turns = to_the_choice(&mut walk);
    save_as(&mut walk, "choice");
    let grid = Place::Grid("Tamriel", (0, 0));
    let Some(mut r) = real::start(grid, |c| c.ui.on = true) else {
        return;
    };
    std::fs::copy(walk.dir.path().join("choice"), r.dir.path().join("choice")).expect("copied");
    drop(walk);

    for side in [Side::Hadvar, Side::Ralof] {
        std::fs::copy(r.dir.path().join("choice"), r.save_path()).expect("copied");
        r.quickload();
        assert!(!done(&r.session, side.stage()), "not at the choice");
        into_the_keep(&mut r, side, turns);
        load_here(&mut r, side, "inside", true);
        to_the_gear(&mut r, side, turns);
        load_here(&mut r, side, "freed", true);
        open_the_gear(&mut r, side, turns);
        take_and_wield(&mut r, side);
        load_here(&mut r, side, "armed", true);
        assert!(done(&r.session, 258) && done(&r.session, 200));
        let quest = r.session.runtime().and_then(|rt| rt.quest(OPENING_QUEST));
        let stages = quest.expect("the quest").stages_done;
        assert_eq!(stages.contains(&210), side == Side::Hadvar, "{stages:?}");
        match side {
            Side::Hadvar => hadvars_first_fight(&mut r, turns),
            Side::Ralof => first_fight(&mut r),
        }
        load_here(&mut r, side, "won", false);
        match side {
            Side::Hadvar => hadvars_way_down(&mut r, turns),
            Side::Ralof => {
                assert!(!way_on_locked(&r), "locked again");
                ralofs_way_down(&mut r, turns);
            }
        }
    }
}
