//! Swings and arrows that meet the world: the impact of the material met
//! and the shove a loose thing gets. `SKYRIM_DATA=... cargo test -p
//! sky-game --test it world_blows_real:: -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::combat::Difficulty;
use sky_game::exterior::open_worldspace;
use sky_game::player::Act;
use sky_game::session::{Input, Session, SessionConfig};
use sky_loadorder::GlobalFormId;

use crate::live_real::data_dir;
use crate::traps_real::Walker;

const IRON_SWORD: GlobalFormId = GlobalFormId(0x0001_2eb7);
const LONG_BOW: GlobalFormId = GlobalFormId(0x0003_b562);
const IRON_ARROW: GlobalFormId = GlobalFormId(0x0001_397d);
/// `WPNBlade1HandVsOtherImpact` (stone and much else), `...VsWood...`,
/// `...VsDirt...`; `WPNArrowVsWoodImpact`, `WPNArrowVsDirtImpact`.
const BLADE_STONE: GlobalFormId = GlobalFormId(0x0001_3ea6);
const BLADE_WOOD: GlobalFormId = GlobalFormId(0x0001_3ea5);
const BLADE_DIRT: GlobalFormId = GlobalFormId(0x0001_3cba);
const ARROW_DIRT: GlobalFormId = GlobalFormId(0x0001_93b1);
const ARROW_WOOD: GlobalFormId = GlobalFormId(0x0001_93b6);
/// A barrel of the Bannered Mare, and the bucket on the floor of the
/// Drunken Huntsman.
const BARREL: u64 = 0x0006_034f;
const BUCKET: u64 = 0x0005_d204;
const MARE: &str = "WhiterunBanneredMare";
const HUNTSMAN: &str = "WhiterunDrunkenHuntsman";

fn give(w: &mut Walker, items: &[(GlobalFormId, u32)]) {
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    for &(item, n) in items {
        rt.add_item(me, item, n);
        assert!(rt.set_equipped(me, item, true));
    }
    w.run(1.0);
    // The first press takes the weapons out.
    w.r.step(&Input::act(Act::Attack));
    w.run(2.0);
}

/// Turns the view from where the eye is onto the collision of `target`.
fn face(w: &mut Walker, target: u64) {
    let eye = w.r.session.camera().position;
    let near = w.r.session.collision().nearest_point(target, eye);
    face_point(w, near.expect("the target's collision"));
}

fn face_point(w: &mut Walker, at: Vec3) {
    let to = at - w.r.session.camera().position;
    let yaw = to.y.atan2(to.x);
    w.r.session.look(yaw, to.z.atan2(to.truncate().length()));
}

/// One swing; the impact it met the world with.
fn swing(w: &mut Walker) -> Option<GlobalFormId> {
    w.r.step(&Input::act(Act::Attack));
    w.run(1.5);
    w.r.session.last_world_impact()
}

/// The player in Riverwood, looking down at `pitch` degrees.
fn outdoors(pitch: f32) -> Option<Walker> {
    let data = data_dir()?;
    let setup = open_worldspace(&data, None, None, "Tamriel", (4, -11)).expect("Riverwood");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    // North of the sawmill, clear of what breaks.
    config.start_pos = Some(Vec3::new(19815.0, -42800.0, 600.0));
    config.look = Some((45.0, pitch));
    Some(Walker::of(Session::exterior(setup, config), dir, 60))
}

/// The player in `cell`, `back` units from the placed `target`
/// toward `from` degrees, looking at `up` units over its origin.
fn inside(cell: &str, target: u64, from: f32, back: f32, up: f32) -> Option<Walker> {
    let data = data_dir()?;
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("the cell");
    let placed = setup.refs.iter().find(|r| r.id == GlobalFormId(target));
    let at = placed.and_then(|r| r.draw.as_ref()).expect("placed");
    let at = Vec3::from(at.transform.position);
    let (sin, cos) = from.to_radians().sin_cos();
    let feet = at + Vec3::new(cos, sin, 0.0) * back + Vec3::Z * 4.0;
    let aim = at + Vec3::Z * up - (feet + Vec3::Z * EYE_HEIGHT);
    let look = (
        aim.y.atan2(aim.x).to_degrees(),
        aim.z.atan2(aim.truncate().length()).to_degrees(),
    );
    let mut w = Walker::cell(&data, cell, feet, look.0, 60, Difficulty::Adept);
    w.r.session.look(look.0.to_radians(), look.1.to_radians());
    Some(w)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sword_meets_the_ground() {
    let Some(mut w) = outdoors(-70.0) else { return };
    give(&mut w, &[(IRON_SWORD, 1)]);
    let got = swing(&mut w);
    eprintln!("ground: {got:?}");
    assert!(matches!(got, Some(BLADE_DIRT | BLADE_STONE)), "{got:?}");
}

/// Stands the player by `target` from whichever side its swing meets
/// `want`.
fn swing_at(target: u64, up: f32, want: GlobalFormId) -> Option<(Walker, GlobalFormId)> {
    let mut met = Vec::new();
    for from in [0.0, 90.0, 180.0, 270.0] {
        let mut w = inside(MARE, target, from, 75.0, up)?;
        give(&mut w, &[(IRON_SWORD, 1)]);
        face(&mut w, target);
        let before = w.r.session.collision().nearest_point(target, Vec3::ZERO);
        let got = swing(&mut w);
        eprintln!(
            "{target:08X} from {from}: {got:?} {before:?} {:?}",
            w.r.session.camera().position
        );
        if got == Some(want) {
            return Some((w, want));
        }
        met.push(got);
    }
    panic!("{target:08X} met as {met:?}, not {want:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sword_meets_a_barrel() {
    swing_at(BARREL, 45.0, BLADE_WOOD);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sword_shoves_a_loose_bucket_which_comes_to_rest() {
    let Some(mut w) = inside(HUNTSMAN, BUCKET, 0.0, 70.0, 12.0) else {
        return;
    };
    give(&mut w, &[(IRON_SWORD, 1)]);
    face(&mut w, BUCKET);
    let at = |w: &Walker| {
        let near = w.r.session.collision().nearest_point(BUCKET, Vec3::ZERO);
        near.expect("the bucket's collision")
    };
    let before = at(&w);
    assert_eq!(swing(&mut w), Some(BLADE_WOOD));
    w.run(4.0);
    let after = at(&w);
    eprintln!("bucket: {before} -> {after}");
    assert!(before.distance(after) > 5.0, "{before} -> {after}");
    assert!(w.r.session.collision().is_asleep(BUCKET), "still awake");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_is_heard_in_the_ground_and_in_wood() {
    let Some(w) = outdoors(-35.0) else { return };
    let ground = shoot(w, None);
    assert!(
        matches!(ground.0, Some(ARROW_DIRT) | Some(ARROW_WOOD)),
        "{ground:?}"
    );
    assert!(ground.1 > 0, "nothing played");
    let Some(w) = inside(MARE, BARREL, 0.0, 110.0, 45.0) else {
        return;
    };
    let wood = shoot(w, Some(BARREL));
    assert_eq!(wood.0, Some(ARROW_WOOD));
}

/// Looses one iron arrow; the impact met and how many sounds began.
fn shoot(mut w: Walker, at: Option<u64>) -> (Option<GlobalFormId>, usize) {
    give(&mut w, &[(LONG_BOW, 1), (IRON_ARROW, 10)]);
    if let Some(at) = at {
        // The arrow leaves below the eye: aim over the middle of it.
        let near = w.r.session.collision().nearest_point(at, w.r.session.camera().position);
        face_point(&mut w, near.expect("collision") + Vec3::Z * 25.0);
    }
    w.r.step(&Input::act(Act::Draw));
    w.run(2.0);
    let played = |w: &Walker| w.r.session.audio().map_or(0, |a| a.out.played.len());
    let before = played(&w);
    w.r.step(&Input::act(Act::Loose));
    w.run(2.0);
    (w.r.session.last_world_impact(), played(&w) - before)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sword_meets_stone_in_the_barrow() {
    let Some(data) = data_dir() else { return };
    // Beside the pressure plate of Bleak Falls Barrow's trap hall,
    // where the floor is dirt and what stands behind is stone.
    let start = Vec3::new(8469.0, -5338.0, -2040.0);
    let mut w = Walker::cell(&data, "BleakFallsBarrow01", start, 0.0, 60, Difficulty::Adept);
    give(&mut w, &[(IRON_SWORD, 1)]);
    w.r.session.look(std::f32::consts::PI, (-35f32).to_radians());
    assert_eq!(swing(&mut w), Some(BLADE_STONE));
}
