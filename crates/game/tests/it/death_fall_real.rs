//! The dead player's fall over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it death_fall_real:: -- --ignored --nocapture`

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::physics::RESIDENT_RADIUS;
use sky_game::player::Act;
use sky_game::player_body::{PLAYER_KEY, PLAYER_REF, VIEW_MODEL_KEY};
use sky_game::session::Input;
use sky_game::sink::SceneSink;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// How high the corpse's pelvis (its ragdoll's first body) lies over the
/// floor under it.
fn hips(r: &Headless) -> f32 {
    let collision = r.session.collision();
    let places = collision.ragdoll_places(u64::from(PLAYER_REF));
    let at = places.expect("the dead player has a ragdoll")[0];
    let floor = collision.fixed_ground_below(at + Vec3::Z * 8.0, 512.0);
    at.z - floor.expect("a floor under the body")
}

fn fallen(r: &Headless) -> bool {
    let bones = r.session.collision().ragdoll(u64::from(PLAYER_REF));
    bones.is_some()
}

/// Kills the player (`console`), and sees the body come down and the view
/// go behind it; then loads the quicksave made before, and plays on.
fn die_and_load(third_person: bool) {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |c| {
        c.third_person = third_person;
    }) else {
        return;
    };
    r.console("player.additem 00012eb7 1");
    r.console("player.equipitem 00012eb7");
    r.wait(90);
    r.quicksave();
    assert!(!fallen(&r));

    let said = r.console("player.kill");
    let view = {
        r.wait(240);
        r.step(&Input::default())
    };
    assert!(r.session.is_dead(), "{said}");
    let height = hips(&r);
    let from_eye = view.camera.position.distance(r.session.camera().position);
    eprintln!("third {third_person}: hips {height}, the view {from_eye} from the eye");
    assert!(
        (0.0..30.0).contains(&height),
        "the hips are {height} over the floor"
    );
    assert!(from_eye > 50.0, "the view stays in the head: {from_eye}");
    assert!(r.scene.has_actor(PLAYER_KEY));
    assert!(!r.scene.has_actor(VIEW_MODEL_KEY), "the arms stay");
    assert_eq!(view.prompt, None);

    r.quickload();
    r.wait(60);
    assert!(!r.session.is_dead());
    assert!(!fallen(&r), "the ragdoll stays");
    let view = r.step(&Input::default());
    let eye = r.session.camera().position;
    assert_eq!(view.camera.position.distance(eye) > 50.0, third_person);
    assert_eq!(r.scene.has_actor(VIEW_MODEL_KEY), !third_person);
    assert!((eye.z - r.feet().z - EYE_HEIGHT).abs() < 10.0);
    let before = r.feet();
    r.hold(KeyCode::KeyW, 60);
    assert!(r.feet().distance(before) > 50.0, "cannot walk");
    r.step(&Input::act(Act::Attack));
    r.wait(90);
    let body = if third_person {
        PLAYER_KEY
    } else {
        VIEW_MODEL_KEY
    };
    assert!(r.scene.weapons_drawn.contains_key(body), "cannot draw");

    // And it dies and falls again.
    r.console("player.kill");
    r.wait(240);
    assert!((0.0..30.0).contains(&hips(&r)), "{}", hips(&r));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dead_player_falls_in_third_person_and_a_load_stands_it_up() {
    die_and_load(true);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dead_player_falls_in_first_person_and_the_view_goes_out() {
    die_and_load(false);
}

/// With no save to load it stays dead, on the floor, with nothing of the
/// living on the screen.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn with_no_save_the_body_stays_and_the_arms_and_the_prompt_go() {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |_| {}) else {
        return;
    };
    r.console("player.kill");
    r.wait(600);
    let view = r.step(&Input::default());
    assert!(r.session.is_dead());
    assert!((0.0..30.0).contains(&hips(&r)), "{}", hips(&r));
    assert!(!r.scene.has_actor(VIEW_MODEL_KEY));
    assert_eq!(view.prompt, None);
}

/// The bandit beside the player in Embershard Mine.
const BANDIT: &str = "000b6dbb";

/// The player beside the bandit, in third person.
fn beside_the_bandit() -> Option<Headless> {
    let mut r = start(Place::Cell("EmbershardMine01"), |c| c.third_person = true)?;
    r.wait(30);
    r.step(&Input::act(Act::Meet));
    r.wait(60);
    Some(r)
}

/// The killing blow throws the player's body away from who struck it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_killing_blow_throws_the_players_body() {
    let Some(mut r) = beside_the_bandit() else {
        return;
    };
    let feet = r.feet();
    let id = GlobalFormId::new(0, 0x000B_6DBB);
    let bandit = r.session.ai().and_then(|a| a.driver.ai.actor(id));
    let bandit = bandit.expect("the bandit").feet();
    let away = (feet - bandit).truncate().normalize_or_zero();
    let said = r.console(&format!("{BANDIT}.strike player 00012eb7"));
    r.until("the fall", 180, |s, _| {
        s.collision().ragdoll(u64::from(PLAYER_REF)).is_some()
    });
    let pelvis = |r: &Headless| {
        let places = r.session.collision().ragdoll_places(u64::from(PLAYER_REF));
        places.expect("a ragdoll")[0]
    };
    let from = pelvis(&r);
    r.wait(10);
    let thrown = (pelvis(&r) - from).truncate().dot(away);
    eprintln!("{said}: thrown {thrown} in 10 frames");
    assert!(thrown > 3.0, "no push: {thrown}");
}

/// A spell's death falls the same way.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spell_that_kills_leaves_the_body_on_the_floor() {
    let Some(mut r) = beside_the_bandit() else {
        return;
    };
    // Firebolt.
    let said = r.console(&format!("{BANDIT}.strike player 0001c789"));
    r.wait(600);
    assert!(r.session.is_dead(), "{said}");
    // Thrown back against the rocks, it rests with them higher; a
    // standing Nord's are near 70 units up.
    assert!((0.0..45.0).contains(&hips(&r)), "{}", hips(&r));
}

/// The killmove's victim stands while the pair holds it, then falls.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn after_a_killmove_on_the_player_the_body_falls() {
    let Some(mut r) = beside_the_bandit() else {
        return;
    };
    let said = r.console(&format!("{BANDIT}.killmove player pa_KillMove1HMDecap"));
    r.wait(10);
    let me = GlobalFormId::new(0, PLAYER_REF);
    let paired = |r: &Headless| {
        let ai = r.session.ai().expect("the ai");
        ai.driver.combat.in_pair(me)
    };
    assert!(paired(&r), "{said}");
    let mut feet = r.feet();
    for _ in 0..900 {
        if !paired(&r) {
            break;
        }
        assert!(!fallen(&r), "it falls in the pair");
        feet = r.feet();
        r.step(&Input::default());
    }
    r.wait(240);
    assert!(r.session.is_dead(), "{said}");
    assert!((0.0..30.0).contains(&hips(&r)), "{}", hips(&r));
    let places = r.session.collision().ragdoll_places(u64::from(PLAYER_REF));
    let lies = places.expect("a ragdoll")[0];
    assert!(
        (lies - feet).truncate().length() < 150.0,
        "{lies} from {feet}"
    );
}

/// A fall's damage kills as a blow does: the body lies on the floor.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fall_that_kills_leaves_the_body_on_the_floor() {
    let Some(mut r) = beside_the_bandit() else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.fall(me, 5000.0, 1.0);
    r.wait(300);
    assert!(r.session.is_dead());
    assert!((0.0..30.0).contains(&hips(&r)), "{}", hips(&r));
}

/// Dead on its way through a door, the body falls where the door leads,
/// not where it was drawn before.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_body_taken_through_a_door_falls_where_it_arrives() {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |c| c.third_person = true) else {
        return;
    };
    r.wait(90);
    r.console("player.kill");
    r.until("the fall", 180, |s, _| {
        s.collision().ragdoll(u64::from(PLAYER_REF)).is_some()
    });
    // As the scene tells the pose the body is drawn in.
    let me = u64::from(PLAYER_REF);
    let (names, bones) = r.session.collision().ragdoll_bones(me).expect("its bones");
    let drawn = r.scene.motions[PLAYER_KEY].0.inverse();
    for (name, bone) in names.iter().zip(bones) {
        let node = (PLAYER_KEY.to_owned(), name.clone());
        r.scene.model_nodes.insert(node, drawn * bone);
    }
    let (space, before) = (r.session.space(), r.feet());
    r.session.use_nearest_door();
    r.until("the arrival", 1200, |s, _| s.space() != space);
    assert!(r.session.is_dead(), "the load came first");
    assert!(r.feet().distance(before) > 500.0);
    r.until("the second fall", 1200, |s, _| {
        s.collision().ragdoll(u64::from(PLAYER_REF)).is_some()
    });
    let collision = r.session.collision();
    assert!(
        collision.resident_around(r.feet(), RESIDENT_RADIUS),
        "it falls before the floor is in"
    );
    let places = collision.ragdoll_places(u64::from(PLAYER_REF));
    let off = places.expect("a ragdoll")[0] - r.feet();
    assert!(off.length() < 150.0, "it falls {off} from the feet");
    r.wait(240);
    assert!((-5.0..45.0).contains(&hips(&r)), "{}", hips(&r));
}
