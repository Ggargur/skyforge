//! The camera of the player's melee killing blows on the real data.

use glam::{Mat4, Quat, Vec3};
use sky_game::killcam::{CamPath, TORSO_TARGET};
use sky_game::player::Act;
use sky_game::player_body::{CAMERA_NODE, PLAYER_KEY, VIEW_MODEL_KEY};
use sky_game::session::Input;
use sky_game::sink::SceneSink;
use sky_loadorder::GlobalFormId;
use sky_runtime::player_controls::NO_SAVING;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The bandit nearest the start, whom `meet` picks.
const BANDIT: &str = "000b6dbb";

/// The player with an iron sword beside the bandit.
fn armed(third_person: bool) -> Option<Headless> {
    let mut r = start(Place::Cell("EmbershardMine01"), |c| {
        c.third_person = third_person;
    })?;
    for line in [
        "tgm",
        "player.additem 00012eb7 1",
        "player.equipitem 00012eb7",
    ] {
        r.console(line);
    }
    r.wait(30);
    r.step(&Input::act(Act::Meet));
    r.wait(60);
    Some(r)
}

/// [`armed`], swinging at the bandit about to fall until the blow is a
/// killmove the camera films.
fn killmove(third_person: bool) -> Option<Headless> {
    let mut r = armed(third_person)?;
    strike_down(&mut r);
    Some(r)
}

fn strike_down(r: &mut Headless) {
    r.console(&format!("prid {BANDIT}"));
    r.console("setav health 1");
    for _ in 0..40 {
        r.step(&Input::act(Act::Face));
        r.step(&Input::act(Act::Attack));
        for _ in 0..90 {
            r.step(&Input::default());
            if r.session.killcam_shot().is_some() {
                return;
            }
        }
        eprintln!("{}", r.console(&format!("ai {BANDIT}")));
    }
    panic!("no killmove");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_killmove_is_filmed_and_the_view_given_back() {
    let Some(mut r) = killmove(true) else { return };
    let mut shots = vec![r.session.killcam_shot().expect("a shot").to_owned()];
    let began = r.feet();
    for frame in 0..900 {
        let view = r.step(&Input::default());
        match r.session.killcam_shot() {
            Some(s) => {
                if shots.last().is_none_or(|l| l != s) {
                    shots.push(s.to_owned());
                }
                if frame % 20 == 0 {
                    let at = view.camera.position;
                    eprintln!("{s} {frame}: camera {at} from {}", at.distance(began));
                    assert!(at.distance(r.session.camera().position) > 20.0);
                }
                assert!(r.feet().distance(began) < 2.0, "the killer moved");
            }
            None => {
                eprintln!("shots {shots:?}, given back after {frame}");
                let eye: Vec3 = r.session.camera().position;
                assert!(view.camera.position.distance(eye) < 400.0);
                // And the player walks again, soon.
                r.hold(winit::keyboard::KeyCode::KeyW, 240);
                let gone = r.feet().distance(began);
                assert!(gone > 50.0, "walked {gone}");
                return;
            }
        }
    }
    panic!("never given back: {shots:?}");
}

/// A shot's model without keys holds the camera where its node is, behind
/// the killer and to its left; one with keys starts at the first.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_camera_model_without_keys_still_films() {
    let Some(r) = start(Place::Cell("EmbershardMine01"), |_| {}) else {
        return;
    };
    let at = |name: &str| {
        let bytes = r.session.vfs().read(&format!("meshes/cameras/{name}.nif"));
        let nif = sky_nif::Nif::parse(&bytes.expect("the model")).expect("a nif");
        CamPath::from_nif(&nif).expect("a path").at(1.0)
    };
    let still = at("killcam_frontsidefara");
    assert!(still.x < -100.0 && still.y < -100.0, "{still}");
    let moved = at("rsidecam01");
    assert!(moved.x > 100.0, "{moved}");
}

/// In first person the tree asks the graph whether the move has a first
/// person clip.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn in_first_person_the_tree_takes_a_first_person_shot_or_films_it() {
    let Some(mut r) = killmove(false) else { return };
    let shot = r.session.killcam_shot().expect("a shot").to_owned();
    let view = r.step(&Input::default());
    let eye = r.session.camera().position;
    eprintln!(
        "first person: {shot}, {}",
        view.camera.position.distance(eye)
    );
    assert_eq!(shot == "1stPCam", view.camera.position.distance(eye) < 20.0);
}

/// A save and a menu give the view back with the pair still playing; a
/// load, the player's death, the victim leaving and a trip end it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_a_load_and_the_console_end_the_filming() {
    for how in ["menu", "save", "load", "death", "gone", "moved"] {
        let Some(mut r) = killmove(true) else { return };
        match how {
            "menu" => r.session.pause_world(true),
            "save" => r.quicksave(),
            "moved" => {
                r.console(&format!("player.moveto {BANDIT} 200 0 20"));
                r.wait(10);
            }
            "death" => {
                r.console("player.kill");
            }
            "gone" => {
                let id = GlobalFormId::new(0, u32::from_str_radix(BANDIT, 16).expect("hex"));
                let rt = r.session.runtime_mut().expect("runtime");
                assert!(rt.set_disabled(id, true));
            }
            _ => {
                r.quicksave();
                r.quickload();
            }
        }
        r.wait(30);
        assert_eq!(r.session.killcam_shot(), None, "{how}");
    }
}

/// `killmove` starts one on a named bandit, whole and among foes; a
/// named camera path films it, and what it refuses changes nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_console_starts_a_killmove_and_names_its_path() {
    let Some(mut r) = armed(true) else { return };
    let ask = |r: &mut Headless, line: &str| r.session.console_checked(line);
    for refused in [
        format!("killmove {BANDIT} NoSuchPath"),
        "killmove player".to_owned(),
        format!("killmove {BANDIT} pa_NoSuchKillMove"),
    ] {
        ask(&mut r, &refused).expect_err(&refused);
    }
    // Nor does it turn the player, who looks elsewhere.
    r.console("player.setangle z 123");
    let yaw = r.session.camera().yaw;
    ask(&mut r, &format!("killmove {BANDIT} pa_NoSuchKillMove")).expect_err("no clip");
    assert_eq!(r.session.camera().yaw, yaw);
    r.wait(10);
    assert_eq!(r.session.killcam_shot(), None);
    let said = r.console(&format!(
        "killmove {BANDIT} pa_KillMove1HMDecap KillCamSlowFrontSideFarA"
    ));
    assert!(said.contains("pa_KillMove1HMDecap"), "{said}");
    r.step(&Input::default());
    let shot = r.session.killcam_shot().expect("a shot").to_owned();
    let ai = r.console(&format!("ai {BANDIT}"));
    assert!(ai.contains("alive"), "{ai}");
    r.wait(600);
    let ai = r.console(&format!("ai {BANDIT}"));
    assert!(ai.contains("dead"), "{shot}: {ai}");
    ask(&mut r, &format!("killmove {BANDIT}")).expect_err("dead already");
}

/// The tree picks the pair when the line names none.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_consoles_killmove_is_picked_by_the_idle_tree() {
    let Some(mut r) = armed(false) else { return };
    let said = r.console(&format!("player.killmove {BANDIT}"));
    assert!(said.starts_with("killmove pa_"), "{said}");
    r.step(&Input::default());
    assert!(r.session.killcam_shot().is_some());
}

/// In first person, as a player plays: every frame filmed from outside
/// shows his body and no arms, every other the arms and no body. While the
/// body's models are still coming the view stays at his eye.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_first_and_last_filmed_frames_show_the_body() {
    let Some(mut r) = armed(false) else { return };
    r.console(&format!(
        "killmove {BANDIT} pa_KillMove1HMDecap KillCamSlowFrontSideFarA"
    ));
    r.scene.actors_loading = true;
    let (mut filmed, mut after) = (0, 0);
    for frame in 0..900 {
        r.scene.actors_loading = frame < 5;
        let view = r.step(&Input::default());
        let eye = r.session.camera().position;
        let outside = view.camera.position.distance(eye) > 20.0;
        let body = r.scene.has_actor(PLAYER_KEY);
        let arms = r.scene.has_actor(VIEW_MODEL_KEY);
        assert_eq!(body, outside, "frame {frame}");
        assert_eq!(arms, !outside, "frame {frame}");
        assert_eq!(
            outside,
            frame >= 5 && r.session.killcam_shot().is_some(),
            "{frame}"
        );
        filmed += usize::from(outside);
        after += usize::from(filmed > 0 && !outside);
        if after > 5 {
            return;
        }
    }
    panic!("filmed {filmed} frames, never given back");
}

/// A save that is refused keeps the view; a script's short move of the
/// player, inside what its own walking is held against, lets it go all
/// the same.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_refused_save_keeps_the_view_and_a_short_move_is_not_undone() {
    let Some(mut r) = armed(true) else { return };
    let line = format!("killmove {BANDIT} pa_KillMove1HMDecap KillCamSlowFrontSideFarA");
    r.console(&line);
    r.wait(5);
    let shot = r.session.killcam_shot().map(str::to_owned);
    assert!(shot.is_some());
    let rt = r.session.runtime_mut().expect("runtime");
    rt.edit_controls(|c| c.chargen = NO_SAVING);
    r.tap(winit::keyboard::KeyCode::F5);
    r.wait(2);
    assert_eq!(r.session.killcam_shot().map(str::to_owned), shot);
    let from = r.feet();
    let mut to = [0.0f32; 3];
    for (axis, at) in ["x", "y", "z"].into_iter().zip(&mut to) {
        let said = r.console(&format!("{BANDIT}.getpos {axis}"));
        *at = said
            .rsplit(' ')
            .next()
            .and_then(|w| w.parse().ok())
            .expect("number");
    }
    let off = from + Vec3::X * 30.0 - Vec3::from(to);
    r.console(&format!(
        "player.moveto {BANDIT} {} {} {}",
        off.x, off.y, off.z
    ));
    r.wait(30);
    assert_eq!(r.session.killcam_shot(), None);
    let gone = r.feet().distance(from);
    assert!((15.0..64.0).contains(&gone), "moved {gone}");
}

/// A killmove on the player is filmed too: its body is seen, it is not
/// held as a killer is, and the shots go on past its death.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_killmove_on_the_player_is_filmed_through_its_death() {
    let Some(mut r) = armed(false) else { return };
    r.console("tgm");
    let line = "killmove player pa_KillMove1HMDecap KillCamSlowFrontSideFarA";
    r.console(&format!("{BANDIT}.{line}"));
    let (mut filmed, mut dead) = (0, 0);
    for frame in 0..200 {
        let view = r.step(&Input::default());
        let outside = view.camera.position.distance(r.session.camera().position) > 20.0;
        if outside {
            assert!(r.scene.has_actor(PLAYER_KEY), "frame {frame}");
            filmed += 1;
            dead += usize::from(r.session.is_dead());
        }
    }
    assert!(
        filmed > 60 && dead > 0,
        "filmed {filmed}, {dead} of them dead"
    );
}

/// A load ends the filming of the player's death.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_ends_the_filming_of_the_players_death() {
    let Some(mut r) = armed(true) else { return };
    r.quicksave();
    r.console("tgm");
    r.console(&format!("{BANDIT}.killmove player pa_KillMove1HMDecap"));
    r.wait(60);
    assert!(r.session.killcam_shot().is_some());
    r.quickload();
    r.wait(10);
    assert_eq!(r.session.killcam_shot(), None);
    assert!(!r.session.is_dead());
}

/// A path named for a pair the camera does not film is refused, and a
/// refused line leaves an earlier one's path as it was.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_named_path_is_for_the_players_pair_alone() {
    let Some(mut r) = armed(true) else { return };
    let path = "KillCamSlowFrontSideFarA";
    let other = format!("000b6fdb.killmove {BANDIT} pa_KillMove1HMDecap {path}");
    r.session
        .console_checked(&other)
        .expect_err("no player in it");
    r.console(&format!(
        "player.killmove {BANDIT} pa_KillMove1HMDecap {path}"
    ));
    r.session
        .console_checked(&format!("player.killmove {BANDIT}"))
        .expect_err("one is playing");
    r.wait(1);
    let shot = r.session.killcam_shot();
    assert_eq!(shot, Some("KillCam_FrontSideFarA"));
}

/// The victim's own falling body does not stop the camera, which would
/// jump into it, or over it, as the blow lands.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_camera_does_not_jump_as_the_victim_falls() {
    let Some(mut r) = armed(true) else { return };
    r.console(&format!(
        "killmove {BANDIT} pa_KillMove1HMDecap KillCamSlowFrontSideFarA"
    ));
    let (mut last, mut fallen) = (None::<(String, Vec3)>, 0);
    for frame in 0..200 {
        let at = r.step(&Input::default()).camera.position;
        let Some(shot) = r.session.killcam_shot().map(str::to_owned) else {
            break;
        };
        if let Some((_, was)) = last.filter(|(s, _)| *s == shot) {
            assert!(at.distance(was) < 10.0, "{shot} {frame}: {was} to {at}");
        }
        let id = GlobalFormId::new(0, u32::from_str_radix(BANDIT, 16).expect("hex"));
        fallen += usize::from(r.session.runtime().is_some_and(|rt| rt.is_dead(id)));
        last = Some((shot, at));
    }
    assert!(fallen > 30, "filmed {fallen} frames past the blow");
}

/// A path named for a pair that breaks at once films no later one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_named_path_goes_with_a_pair_broken_at_once() {
    let Some(mut r) = armed(true) else { return };
    // One the tree never picks for a sword.
    r.console(&format!("killmove {BANDIT} pa_KillMove1HMDecap T1"));
    r.console(&format!("{BANDIT}.kill"));
    r.wait(5);
    assert_eq!(r.session.killcam_shot(), None);
    r.console(&format!("{BANDIT}.resurrect"));
    r.wait(60);
    strike_down(&mut r);
    assert_ne!(r.session.killcam_shot(), Some("F10aHeadOnCamR01"));
}

/// A shot looks at its target's torso where the scene has it posed, with
/// the angle of its model's camera.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_shot_looks_at_the_posed_torso_with_its_models_angle() {
    let Some(mut r) = armed(true) else { return };
    let eye_fov = r.session.camera().fov_y;
    let off = |camera: &sky_render::FlyCamera, at: Vec3| {
        let ahead = (at - camera.position).normalize();
        camera.forward().angle_between(ahead).to_degrees()
    };
    // The face camera looks at the killer, the player.
    let torso = r.feet() + Vec3::new(40.0, 30.0, 150.0);
    let node = (PLAYER_KEY.to_owned(), TORSO_TARGET.to_owned());
    r.scene.nodes.insert(node, Mat4::from_translation(torso));
    r.console(&format!(
        "killmove {BANDIT} pa_KillMove1HMDecap PlayerFaceBackL"
    ));
    let view = r.step(&Input::default());
    assert_eq!(r.session.killcam_shot(), Some("S04aPlayerFaceCamL"));
    assert!((view.camera.fov_y.to_degrees() - 20.4).abs() < 0.2);
    // The first frame, before the pair is drawn: over where it stands, as
    // high as the torso was.
    let first = off(&view.camera, r.feet() + Vec3::Z * 150.0);
    assert!(first < 1.0, "first looks {first} degrees off");
    let view = r.step(&Input::default());
    let next = off(&view.camera, torso);
    assert!(next < 1.0, "looks {next} degrees off the torso");
    // And the view's own angle comes back with the view.
    r.quicksave();
    let after = r.step(&Input::default());
    assert_eq!(after.camera.fov_y, eye_fov);
}

/// In first person a pair's view goes and turns as the view model's camera
/// node does, and is the eye's again after.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn in_first_person_the_view_follows_the_camera_bone_in_a_pair() {
    let Some(mut r) = armed(false) else { return };
    let skeleton = r
        .session
        .vfs()
        .read(sky_world::actors::FIRST_PERSON_SKELETON);
    let skeleton = sky_render::skin::Skeleton::from_nif_bytes(&skeleton.expect("skeleton"));
    let rest = skeleton.expect("a skeleton").bones[CAMERA_NODE];
    // Down 0.3, rolled 0.1, forward 40.
    let (_, turn, at) = rest.to_scale_rotation_translation();
    let moved = Mat4::from_rotation_translation(
        Quat::from_rotation_x(-0.3) * Quat::from_rotation_y(0.1) * turn,
        at + Vec3::new(0.0, 40.0, -10.0),
    );
    let node = (VIEW_MODEL_KEY.to_owned(), CAMERA_NODE.to_owned());
    r.scene.model_nodes.insert(node.clone(), moved);
    r.console("player.setangle x 0");
    r.wait(1);
    r.console(&format!(
        "player.killmove {BANDIT} pa_KillMove1HMDecap 1stPFailsafeCam"
    ));
    r.step(&Input::default());
    let view = r.step(&Input::default());
    assert!(r.session.killcam_shot().is_some());
    let seen = view.camera;
    let gone = seen.position - r.session.camera().position;
    assert!((35.0..45.0).contains(&gone.truncate().length()), "{gone}");
    assert!(seen.pitch < -0.25, "pitch {}", seen.pitch);
    assert!(seen.roll.abs() > 0.05, "roll {}", seen.roll);
    // The mine's roof is nearer than the clip would take the eye.
    let up = Mat4::from_rotation_translation(turn, at + Vec3::Z * 190.0);
    r.scene.model_nodes.insert(node, up);
    let raised = r.step(&Input::default()).camera.position.z;
    let raised = raised - r.session.camera().position.z;
    assert!((1.0..180.0).contains(&raised), "raised {raised}");
    // A load over the pair gives the view back at once (the node at rest
    // again, so nothing is left of the eye's own drop).
    r.quicksave();
    r.scene.model_nodes.clear();
    r.quickload();
    let loaded = r.step(&Input::default()).camera;
    assert_eq!(
        (loaded.roll, loaded.position),
        (0.0, r.session.camera().position)
    );
}

/// What the crosshair is on is not offered during a pair: here a bandit
/// that has not seen the player yet.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_pair_takes_the_crosshairs_prompt_away() {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |c| c.third_person = true) else {
        return;
    };
    r.step(&Input::act(Act::Meet));
    for _ in 0..60 {
        if r.session.crosshair_prompt().is_some() {
            break;
        }
        r.step(&Input::default());
    }
    assert_eq!(r.session.crosshair_prompt(), Some("Talk Bandit"));
    r.console(&format!(
        "player.killmove {BANDIT} pa_KillMove1HMDecap 1stPFailsafeCam"
    ));
    r.step(&Input::default());
    for _ in 0..20 {
        r.step(&Input::default());
        assert_eq!(r.session.killcam_shot(), Some("1stPCam"));
        assert_eq!(r.session.crosshair_prompt(), None);
    }
}
