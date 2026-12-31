//! The webs that close the way through Bleak Falls Barrow and Ustengrav,
//! broken with an iron sword's blows. `SKYRIM_DATA=... cargo test -p
//! sky-game --test it destruction_real:: -- --ignored --nocapture`.

use glam::{Vec2, Vec3};
use sky_game::adapt::model_matrix;
use sky_game::combat::Difficulty;
use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_world::Transform;

use crate::common::real::{self, Place};
use crate::live_real::data_dir;
use crate::traps_real::Walker;

/// How far before a web the player starts.
const BACK: f32 = 110.0;
const IRON_SWORD: GlobalFormId = GlobalFormId(0x0001_2eb7);
const LONG_BOW: GlobalFormId = GlobalFormId(0x0003_b562);
const IRON_ARROW: GlobalFormId = GlobalFormId(0x0001_397d);
/// "Bleak Falls Barrow", where Arvel's web sets stages 15 and 35.
const MS13: GlobalFormId = GlobalFormId(0x0003_9645);
/// The web that holds Arvel, and Arvel.
const ARVEL_WEB: u32 = 0x0001_fc43;
const ARVEL: GlobalFormId = GlobalFormId(0x0003_9655);
/// Hod, at Riverwood's sawmill, and a draugr of Soljund's Sinkhole.
const HOD: GlobalFormId = GlobalFormId(0x0001_348a);
const DRAUGR: GlobalFormId = GlobalFormId(0x0003_35f3);

/// The player before the reference `web`, its sword drawn, facing it.
struct Before {
    w: Walker,
    web: GlobalFormId,
    /// The middle of the web on the ground plane, and the way through.
    middle: Vec3,
    way: Vec2,
}

/// Stands the player [`BACK`] units before the middle of `web`, on the
/// side `side` (±1) of its thin axis and `aside` units to the side.
fn before(cell: &str, web: u32, side: f32, aside: f32) -> Option<Before> {
    let data = data_dir()?;
    let web = GlobalFormId(u64::from(web));
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("the cell");
    let draw = setup.refs.iter().find(|r| r.id == web);
    let draw = draw.and_then(|r| r.draw.clone()).expect("the web placed");
    let t: Transform = draw.transform;
    // The model is wide along X and thin along Y, from -13 to 48.
    let xf = model_matrix(&t);
    let middle = xf.transform_point3(Vec3::new(20.0, 17.0, 0.0));
    let across = xf.transform_vector3(Vec3::Y).truncate().normalize() * side;
    let way = -across;
    let start = (middle.truncate() + across * BACK + across.perp() * aside).extend(middle.z + 40.0);
    // The session takes its look in degrees.
    let yaw = way.y.atan2(way.x).to_degrees();
    let mut w = Walker::cell(cell, start, yaw, 60, Difficulty::Adept)?;
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_item(me, IRON_SWORD, 1);
    assert!(rt.set_equipped(me, IRON_SWORD, true));
    w.run(1.0);
    w.r.step(&Input::act(Act::Attack));
    w.run(2.0);
    let b = Before {
        w,
        web,
        middle,
        way,
    };
    Some(b)
}

impl Before {
    fn stage(&self) -> i32 {
        let rt = self.w.r.session.runtime().expect("scripts");
        rt.destruction_stage(self.web)
    }

    /// How far past the web the player is.
    fn past(&self) -> f32 {
        let at = self.w.r.session.camera().position - self.middle;
        at.truncate().dot(self.way)
    }

    /// Swings until the web is broken; returns the swings it took.
    fn cut(&mut self) -> usize {
        for blow in 1..=8 {
            self.w.r.step(&Input::act(Act::Attack));
            self.w.run(1.5);
            eprintln!("blow {blow}: stage {}", self.stage());
            if self.stage() == 2 {
                self.w.run(1.0);
                return blow;
            }
        }
        panic!("the web stands after eight blows");
    }
}

/// Walking into the web stops the player; cut, it does not.
fn cut_through(cell: &str, web: u32, side: f32) {
    let Some(mut b) = before(cell, web, side, 0.0) else {
        return;
    };
    b.w.walk(2.0);
    let stopped = b.past();
    assert!(stopped < 0.0, "the whole web lets the player by: {stopped}");
    let blows = b.cut();
    b.w.walk(2.0);
    let past = b.past();
    eprintln!("{web:08X}: {blows} blows, stopped at {stopped:.0}, then {past:.0}");
    // A sword's 7 and the skill: the first stage is capped at 9.9 of 10.
    assert!((2..=3).contains(&blows), "{blows}");
    // Beyond the web and the player's own width.
    assert!(past > 45.0, "the cut web stops the player: {past}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_first_web_of_the_barrows_passage_is_cut() {
    cut_through("BleakFallsBarrow01", 0x0008_00d5, 1.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_web_before_the_spiders_room_is_cut() {
    cut_through("BleakFallsBarrow01", 0x000a_a83f, 1.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_webs_of_ustengrav_are_cut() {
    let Some(mut b) = before("Ustengrav02", 0x0003_8457, -1.0, 40.0) else {
        return;
    };
    // The spider behind the webs walks its default packages and can stand
    // in the player's way: it is not what is tested.
    let rt = b.w.r.session.runtime_mut().expect("scripts");
    rt.set_disabled(GlobalFormId(0x0003_9638), true);
    b.w.walk(2.0);
    assert!(b.past() < 0.0, "the webs let the player by: {}", b.past());
    let first = b.cut();
    b.w.walk(2.0);
    let between = b.past();
    // The second web hangs behind the first. Its broken model keeps a
    // fixed piece at each end: straight on, the player can catch on one,
    // so the walk here keeps 40 units aside.
    b.web = GlobalFormId(0x0003_8458);
    let second = b.cut();
    b.w.walk(2.0);
    let past = b.past();
    eprintln!("Ustengrav: {first} + {second} blows, at {between:.0}, then {past:.0}");
    assert!(
        past > 250.0,
        "the cut webs stop the player: {between} {past}"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn cutting_arvels_web_frees_him_and_the_quest_goes_on() {
    let Some(mut b) = before("BleakFallsBarrow01", ARVEL_WEB, 1.0, 0.0) else {
        return;
    };
    let blows = b.cut();
    let value = |b: &Before| {
        let rt = b.w.r.session.runtime().expect("scripts");
        rt.actor_value(ARVEL, "Variable03")
    };
    // Read now: the trigger before the web sets it to 1 or 2 again, for its
    // idles, a few seconds on (`SpiderWebAnimationsSCRIPT`).
    let freed = value(&b);
    b.w.run(5.0);
    let rt = b.w.r.session.runtime().expect("scripts");
    let stage = rt.quest(MS13).map(|q| q.stage);
    eprintln!("{blows} blows, MS13 {stage:?}, Arvel {freed:?}");
    assert_eq!(freed, Some(5.0), "the script frees him");
    assert!(stage.is_some_and(|s| s >= 35), "{stage:?}");
}

/// A load over the running game puts the whole web back, and the broken
/// one, each with its collision.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_puts_the_web_back_as_it_was_saved() {
    let Some(mut b) = before("BleakFallsBarrow01", 0x000a_a83f, 1.0, 0.0) else {
        return;
    };
    b.w.save();
    b.cut();
    b.w.load();
    assert_eq!(b.stage(), -1);
    b.w.walk(2.0);
    assert!(
        b.past() < 0.0,
        "the whole web lets the player by: {}",
        b.past()
    );
    // Cut again and saved over.
    b.cut();
    b.w.save();
    b.w.run(2.0);
    b.w.load();
    assert_eq!(b.stage(), 2);
    b.w.walk(2.0);
    assert!(
        b.past() > 45.0,
        "the broken web stops the player: {}",
        b.past()
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn arrows_cut_a_web() {
    let Some(mut b) = before("BleakFallsBarrow01", 0x000a_a83f, 1.0, 0.0) else {
        return;
    };
    let rt = b.w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.remove_item(me, IRON_SWORD, 1);
    rt.add_item(me, LONG_BOW, 1);
    rt.add_item(me, IRON_ARROW, 10);
    assert!(rt.set_equipped(me, LONG_BOW, true));
    assert!(rt.set_equipped(me, IRON_ARROW, true));
    b.w.walk_back(0.5);
    b.w.run(2.0);
    let mut shots = 0;
    while b.stage() != 2 && shots < 6 {
        shots += 1;
        b.w.r.step(&Input::act(Act::Draw));
        b.w.run(2.0);
        b.w.r.step(&Input::act(Act::Loose));
        b.w.run(2.0);
        let rt = b.w.r.session.runtime().expect("scripts");
        let left = rt.item_count(rt.player(), IRON_ARROW);
        eprintln!("arrow {shots}: stage {} left {left}", b.stage());
    }
    assert_eq!((b.stage(), shots), (2, 2), "stage and arrows");
}

/// An iron sword in hand, drawn.
fn armed(w: &mut Walker) {
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_item(me, IRON_SWORD, 1);
    assert!(rt.set_equipped(me, IRON_SWORD, true));
    w.run(1.0);
    w.r.step(&Input::act(Act::Attack));
    w.run(2.0);
}

/// Puts `foe` 80 units before the player, who looks `yaw` degrees.
fn move_before(w: &mut Walker, foe: GlobalFormId, yaw: f32) {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    let at = vec![
        Value::Object(me),
        Value::Float(cos * 80.0),
        Value::Float(sin * 80.0),
        Value::Float(0.0),
        Value::Bool(false),
    ];
    let it = ObjRef::new(form_handle(foe), "Actor");
    rt.vm_mut().call_method(it, "MoveTo", at);
    rt.set_actor_value(foe, "HealRate", 0.0);
}

/// Puts `foe` 80 units before the player, who looks `yaw` degrees, for
/// each of four swings; returns how many take its health.
fn lands(w: &mut Walker, foe: GlobalFormId, yaw: f32) -> usize {
    (0..4).filter(|_| swing_lands(w, foe, yaw)).count()
}

/// One swing at `foe`: whether it takes its health. The foe fights back,
/// and a swing its stagger cuts short says nothing of the box: it is made
/// again.
fn swing_lands(w: &mut Walker, foe: GlobalFormId, yaw: f32) -> bool {
    for _ in 0..20 {
        move_before(w, foe, yaw);
        w.run(0.3);
        // The graph takes no attack in the frame after its stagger's end.
        loop {
            let free = !w.r.session.player_staggered();
            w.r.wait(2);
            if free && !w.r.session.player_staggered() {
                break;
            }
        }
        move_before(w, foe, yaw);
        let rt = w.r.session.runtime().expect("scripts");
        let before = rt.actor_value(foe, "Health").expect("health");
        w.r.step(&Input::act(Act::Attack));
        let mut cut = w.r.session.player_staggered();
        // Held there for the swing: his package walks him off, round
        // whatever he stands in.
        for _ in 0..90 {
            move_before(w, foe, yaw);
            w.run(1.0 / 60.0);
            cut |= w.r.session.player_staggered();
        }
        let rt = w.r.session.runtime().expect("scripts");
        let after = rt.actor_value(foe, "Health").expect("health");
        eprintln!("{:08X}: {before} then {after}, cut short: {cut}", foe.0);
        if after < before || !cut {
            return after < before;
        }
    }
    panic!("no swing was left to finish");
}

/// The player stands inside the box of Riverwood's sawmill (`00071DFC`),
/// whose collision is not between it and Hod.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_inside_the_sawmills_box_lands_on_hod() {
    let at = Vec3::new(19815.0, -44029.0, 95.0);
    let look = Some((45.0, 0.0));
    let Some(r) = real::start(Place::Spot("Tamriel", at), |c| c.look = look) else {
        return;
    };
    let mut w = Walker::of(r, 60);
    // He is called over from wherever his day has him.
    move_before(&mut w, HOD, 45.0);
    w.r.until("Hod", 180, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.actor(HOD).is_some() && ai.pending() == 0)
    });
    armed(&mut w);
    assert_eq!(lands(&mut w, HOD, 45.0), 4);
}

/// The player stands inside the box of an ore vein of Soljund's Sinkhole
/// (`000ECAE0`), with the vein behind the draugr's side of it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_inside_an_ore_veins_box_lands_on_a_draugr() {
    let at = Vec3::new(-1757.0, 1834.0, 678.0);
    let cell = "SoljundsSinkhole01";
    let Some(mut w) = Walker::cell(cell, at, 180.0, 60, Difficulty::Adept) else {
        return;
    };
    armed(&mut w);
    assert_eq!(lands(&mut w, DRAUGR, 180.0), 4);
}

/// The explosive gas of Knifepoint Ridge (`000A6606`) has no solid
/// collision: neither a sword nor an arrow meets it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn neither_a_sword_nor_an_arrow_meets_the_gas() {
    let at = Vec3::new(1185.0, 6946.0, 6600.0);
    let gas = GlobalFormId(0x000a_6606);
    let cell = "KnifepointRidge01";
    let Some(mut w) = Walker::cell(cell, at, 0.0, 60, Difficulty::Adept) else {
        return;
    };
    let stage = |w: &Walker| {
        let rt = w.r.session.runtime().expect("scripts");
        rt.destruction_stage(gas)
    };
    armed(&mut w);
    w.r.step(&Input::act(Act::Attack));
    w.run(3.0);
    assert_eq!(stage(&w), -1, "after a swing");
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.remove_item(me, IRON_SWORD, 1);
    rt.add_item(me, LONG_BOW, 1);
    rt.add_item(me, IRON_ARROW, 10);
    assert!(rt.set_equipped(me, LONG_BOW, true));
    assert!(rt.set_equipped(me, IRON_ARROW, true));
    w.run(2.0);
    w.r.step(&Input::act(Act::Draw));
    w.run(2.0);
    w.r.step(&Input::act(Act::Loose));
    w.run(2.0);
    let rt = w.r.session.runtime().expect("scripts");
    assert_eq!(rt.item_count(rt.player(), IRON_ARROW), 9, "it was shot");
    assert_eq!(stage(&w), -1, "after an arrow");
}
