//! Helgen's keep on the real data: from the yard through a front door after
//! Hadvar or Ralof, the hands cut free, the gear in the first room, the
//! first fight of each side, then down through the store room to the torture
//! room and, after Hadvar, over the bridge and through the cave with the
//! spiders and the bear to the way out, where `MQ102` starts, with no stage
//! set, and on to Riverwood (`opening_road_real.rs`, and after Ralof
//! `opening_gerdur_real.rs`). The tests here
//! play each side with the menus from a save made at the choice, and load
//! at the stages on the way; the walk from a new game goes on into the keep
//! in `opening_unbroken_real.rs`.

use std::sync::OnceLock;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, SessionConfig};
use sky_loadorder::GlobalFormId;
use sky_runtime::player_controls::PlayerControls;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};
use crate::opening_gerdur_real;
use crate::opening_road_real;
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
/// first fight, `MQ101KeepScene2A` or B from stage 300, 4A or B from 400
/// and 5A or B from 500.
fn scene(r: &Headless, side: Side) -> GlobalFormId {
    let scenes = [
        (500, [0x000B_F48C, 0x0005_B3F0]),
        (400, [0x000B_9670, 0x0005_B2CD]),
        (300, [0x0002_6358, 0x000B_622C]),
        (0, [0x0002_0167, 0x0004_E1E2]),
    ];
    let of = scenes
        .iter()
        .find(|(from, _)| *from == 0 || done(&r.session, *from));
    GlobalFormId(of.expect("a scene").1[side as usize])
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
    // Where the load put him: he may walk on at once.
    let put = position(r, alias(r, side.guide()));
    for _ in 0..30 {
        step(r, &Input::default());
    }
    let now = look(r, side);
    assert_eq!(now.controls, was.controls, "{name}");
    assert!(put.distance(was.guide) < 200.0, "{name}: {put}");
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
    // The leaf stands aslant: a little past its middle is still before it.
    let before_it = here.x < STORE_ROOM_LEAF.x + 60.0 && here.distance(STORE_ROOM_LEAF) < 150.0;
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

/// The triggers of the way that wait for the player, by the stage each
/// sets. The guide stops short of them or goes through alone.
const WAITS: [(u16, u64); 12] = [
    (360, 0x0005_CEE3),
    (400, 0x000B_A032),
    (450, 0x000B_A031),
    (460, 0x000F_5BC5),
    (480, 0x000B_F48B),
    (485, 0x000F_DA33),
    (500, 0x000B_A02E),
    (550, 0x0001_C044),
    (560, 0x000F_8A5A),
    (700, 0x0001_C0A8),
    (760, 0x000F_DA34),
    (800, 0x0010_41EE),
];

/// Frames of one `follow_to` after which a fight of the guide's is taken not
/// to end: those seen to end took up to about 14,500.
const LONG_FIGHT: usize = 18_000;

/// The player of this test does not fight, and without him the guide may lose
/// to the archers by the water, get up and lose again without end (#288).
/// Past [`LONG_FIGHT`] the one he fights dies by the console.
fn end_a_long_fight(r: &mut Headless, guide: GlobalFormId, frames: usize) {
    if frames < LONG_FIGHT {
        return;
    }
    let rt = r.session.runtime().expect("scripts");
    if let Some(foe) = rt.combat_target(guide).filter(|f| !rt.is_dead(*f)) {
        opening_gerdur_real::kill(r, foe);
    }
}

/// Follows the guide until `stage` is done. When he has stood for a while,
/// the player walks on into the nearest trigger still to be set, as one who
/// waits to be led on would. The fights are the others'.
fn follow_to(r: &mut Headless, side: Side, follower: &mut Follower, stage: u16) {
    let guide = alias(r, side.guide());
    let (mut was, mut stood, mut frames) = (position(r, guide), 0, 0);
    // The trigger it is walking to while he stands, and the stage it sets.
    let mut bound = None;
    while !done(&r.session, stage) {
        let (here, lead) = (position(r, player(r)), position(r, guide));
        assert!(
            frames < 30_000,
            "no {stage}: {side:?} {lead} me {here} stages {:?}",
            r.session
                .runtime()
                .and_then(|rt| rt.quest(OPENING_QUEST))
                .map(|q| q.stages_done)
        );
        if frames % 15 == 0 {
            stood = if lead.distance(was) < 20.0 {
                stood + 1
            } else {
                0
            };
            was = lead;
        }
        end_a_long_fight(r, guide, frames);
        frames += open_the_store_room(r, follower);
        // The way to a trigger may lead round, farther from him and from it:
        // once begun it is walked for as long as he stands.
        bound = bound.filter(|(sets, _)| stood > 3 && !done(&r.session, *sets));
        // A trigger passed by need not be done: the nearest, not the first.
        let off = |p: Vec3| p.truncate().distance(here.truncate());
        let trigger = WAITS
            .iter()
            .filter(|(sets, _)| *sets <= stage && !done(&r.session, *sets))
            .map(|(sets, id)| (*sets, position(r, GlobalFormId(*id))))
            .filter(|(_, p)| off(*p) < 1800.0)
            .min_by(|a, b| off(a.1).total_cmp(&off(b.1)));
        if bound.is_none() && stood > 3 && here.distance(lead) < 900.0 {
            bound = trigger;
        }
        match bound {
            // At the guide's height: a trigger's own is the middle of its
            // box, which may be nearer to the floor above.
            Some((_, p)) => follower.go_to(r, p.truncate().extend(lead.z)),
            None => follower.frame(r),
        }
        frames += 1;
    }
    follower.stop(r);
}

/// On after Hadvar from the first room: down the stairs (305) and through
/// the store room's fight (310, 320, 340), all of it his and the others'.
/// He stood at the foot of the stairs while he took an enemy through a wall.
fn hadvars_way_down(r: &mut Headless, turns: f32) -> Follower {
    let mut follower = Follower::turning(turns);
    follower.other = Some(Side::Hadvar.guide());
    follow_to(r, Side::Hadvar, &mut follower, 340);
    for stage in [305, 310, 320] {
        assert!(done(&r.session, stage), "no {stage}");
    }
    load_here(r, Side::Hadvar, "store room", false);
    follower.moved();
    follower
}

/// On after Ralof down the stairs and through the store room (310 to 340).
fn ralofs_way_down(r: &mut Headless, turns: f32) -> Follower {
    let mut follower = Follower::turning(turns);
    follower.other = Some(Side::Ralof.guide());
    follow_to(r, Side::Ralof, &mut follower, 310);
    load_here(r, Side::Ralof, "store room", false);
    follower.moved();
    follower
}

/// The automatic load door out of the cave.
const WAY_OUT: GlobalFormId = GlobalFormId(0x0009_1608);
/// `MQ102A` and `MQ102B`, the way on after Hadvar and after Ralof.
const NEXT_QUEST: [GlobalFormId; 2] = [GlobalFormId(0x0002_BF9C), GlobalFormId(0x0002_610A)];

/// From the store room on: the torture room, where the torturer dies (380),
/// the levers and the bridge by the water (400 to 500), the spiders' nest,
/// the bear and the way out (700, 800), where `MQ102` starts. After Ralof
/// the player is set down beside him past the torture room: the test's
/// walker is now and then caught on its furniture (#288).
fn way_out(r: &mut Headless, side: Side, mut follower: Follower) {
    follow_to(r, side, &mut follower, 380);
    load_here(r, side, "torture room", false);
    follower.moved();
    if side == Side::Ralof {
        // Ralof's side kills him; Hadvar's finds him alive.
        let torturer = alias(r, 71);
        let rt = r.session.runtime().expect("scripts");
        assert!(rt.is_dead(torturer), "the torturer lives");
        // He goes ahead and waits; the console sets the player beside him.
        follower.stand(r, 900);
        let guide = alias(r, side.guide());
        r.console(&format!("player.moveto {:08x}", guide.0));
        follower.stand(r, 60);
        follower.moved();
    }
    for (stage, name) in [(500, "bridge"), (700, "cave")] {
        follow_to(r, side, &mut follower, stage);
        load_here(r, side, name, false);
        follower.moved();
    }
    follow_to(r, side, &mut follower, 800);
    // Out after him by the automatic door. Once he is through it, his trail
    // goes on outside: the player walks at the door itself.
    let guide = alias(r, side.guide());
    let mut frames = 0;
    while in_keep(r, player(r)) || in_keep(r, guide) {
        assert!(
            frames < 3000,
            "not out: me {} {side:?} {} (in the keep: {})",
            position(r, player(r)),
            position(r, guide),
            in_keep(r, guide)
        );
        if in_keep(r, guide) {
            follower.frame(r);
        } else {
            let door = position(r, WAY_OUT);
            follower.go_to(r, door);
        }
        frames += 1;
    }
    follower.stop(r);
    for stage in [
        340, 350, 360, 368, 370, 390, 400, 450, 480, 490, 650, 720, 760,
    ] {
        assert!(done(&r.session, stage), "{side:?}: no {stage}");
    }
    let out = |r: &Headless| {
        let at = position(r, player(r));
        assert!(!in_keep(r, player(r)), "the player in the keep at {at}");
        // Stage 10's force greet waits in the keep, and no scene package
        // yet: he stays outside all the same.
        let at = position(r, guide);
        assert!(!in_keep(r, guide), "{side:?} back in the keep at {at}");
        let rt = r.session.runtime().expect("scripts");
        let next = rt.quest(NEXT_QUEST[side as usize]).expect("MQ102A or B");
        assert!(next.stages_done.contains(&5), "no MQ102");
    };
    for _ in 0..300 {
        step(r, &Input::default());
    }
    out(r);
    // Out in the wild the game asks about Survival Mode, in a box that
    // stops the world.
    for _ in 0..3 {
        if r.session.ui_mut().is_some_and(|u| u.message_open()) {
            r.wait(30);
            r.tap(KeyCode::Enter);
            r.wait(30);
        }
    }
    assert!(!r.session.world_paused(), "a box stays");
    r.quicksave();
    r.quickload();
    out(r);
}

/// The save at the choice and the turning of the walk that made it: one
/// walk from a new game serves both sides.
fn at_the_choice() -> Option<&'static (Vec<u8>, f32)> {
    static SAVE: OnceLock<Option<(Vec<u8>, f32)>> = OnceLock::new();
    let walk = || {
        let mut walk = new_game()?;
        let turns = to_the_choice(&mut walk);
        save_as(&mut walk, "choice");
        let save = std::fs::read(walk.dir.path().join("choice"));
        Some((save.expect("the save"), turns))
    };
    SAVE.get_or_init(walk).as_ref()
}

/// One side from the choice on, from a save made at the choice.
/// A test each, so that the two run at the same time.
fn from_the_choice_out(side: Side) {
    let Some((save, turns)) = at_the_choice() else {
        return;
    };
    let turns = *turns;
    let grid = Place::Grid("Tamriel", (0, 0));
    // Lines as long as their files: an untimed one ends only at the 60 s
    // give-up, and the scenes of the keep wait for theirs.
    let talking = |c: &mut SessionConfig<FakeAudio>| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = real::start(grid, talking) else {
        return;
    };
    std::fs::write(r.save_path(), save).expect("written");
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
    let follower = match side {
        Side::Hadvar => hadvars_way_down(&mut r, turns),
        Side::Ralof => {
            assert!(!way_on_locked(&r), "locked again");
            ralofs_way_down(&mut r, turns)
        }
    };
    way_out(&mut r, side, follower);
    // And on down the road with him.
    match side {
        Side::Hadvar => opening_road_real::to_riverwood(&mut r),
        Side::Ralof => opening_gerdur_real::to_gerdur(&mut r),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn hadvars_side_comes_out_of_the_keep_from_a_save_at_the_choice() {
    from_the_choice_out(Side::Hadvar);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn ralofs_side_comes_out_of_the_keep_from_a_save_at_the_choice() {
    from_the_choice_out(Side::Ralof);
}
