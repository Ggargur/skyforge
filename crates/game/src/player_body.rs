//! The player's body: its look (the player's `NPC_` record, `Player`
//! 0x7, with the weapons it carries and the armor it wears) in third
//! person and as the first person view model, and the graph's hand types
//! for what it holds.
//!
//! The body is the player's race's skeleton and behavior project, played
//! by [`crate::player_graph`]; the host draws it under [`PLAYER_KEY`]
//! where the player's feet are, facing where the camera faces. The view
//! model ([`first_person_appearance`]) is the `_1stperson` skeleton with
//! the first-person models of the skin's and the worn armor's addons
//! (the arms and hands, gauntlets, the sleeves of a cuirass), played by
//! the first person project; the host draws it under [`VIEW_MODEL_KEY`]
//! at the eye. The camera is [`crate::view`]'s.
//!
//! Unverified: the worn armor is the player's equipped `ARMO`s as they
//! are, without the NPCs' best-per-slot pick.

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::ActorRecipe;
use sky_runtime::character::Look;
use sky_world::World;
use sky_world::actors::{Appearance, AppearanceOptions, EquippedAmmo, Features};

use crate::combat::Gear;
use crate::player_graph::{HAND_MAGIC, HAND_SHIELD, Hands};

/// The scene key of the player's body.
pub const PLAYER_KEY: &str = "actors/player";
/// The player's actor base and reference (`Player`, `PlayerRef`).
pub const PLAYER_BASE: u32 = 0x7;
pub const PLAYER_REF: u32 = 0x14;
/// The scene key of the first person view model.
pub const VIEW_MODEL_KEY: &str = "actors/player_1stperson";
/// The first person skeleton's camera node (lowercase): the view model is
/// placed with it on the eye.
pub const CAMERA_NODE: &str = "camera1st [cam1]";

/// Where the view model is drawn: its skeleton turned to the eye's yaw
/// and pitched with it about its camera node, which sits `camera` (the
/// node's position, model space) on the eye.
///
/// This is the first person graph's own pitch: its
/// `LookNodeRotateModifierFixed` (a `hkbTwistModifier` on the
/// `NPC LookNode [Look]` bone, about model X, additive, fed by the
/// `PitchOffset` variable the game sets) turns everything under the look
/// node, and the vanilla skeleton puts the look node on `Camera1st [Cam1]`
/// (both at (0, 0, 120.5) at rest and standing). Turning the whole
/// skeleton about the camera node is that twist: the arms keep their
/// place on the screen at any pitch, where the clips put them. The clips
/// that move the node (the crouched ones hold it at 86.4) move the eye
/// with it ([`eye_drop`]).
///
/// Unverified: that the game sets `PitchOffset` to the camera's pitch,
/// all of it (no graph expression sets it).
pub fn view_model_matrix(eye: Vec3, yaw: f32, pitch: f32, camera: Vec3) -> Mat4 {
    crate::ai::actor_matrix(eye, yaw, 1.0)
        * Mat4::from_rotation_x(pitch)
        * Mat4::from_translation(-camera)
}

/// No paired clip carries the camera node further from its rest.
const NODE_REACH: f32 = 200.0;

/// The view and the view model of a killmove seen from the eyes: the model
/// stands where it would at rest with its eye at `eye`, and the eye goes
/// and turns as the posed camera node does from its rest (`rest`,
/// `rest_turn`), so the clip's own travel, pitch and roll are seen. The
/// model's matrix, then the eye, the way ahead and up; `None` for a node
/// that is no place.
///
/// TODO(unverified): that the original's camera takes the node's whole
/// turn during a pair; no public source says so.
pub fn pair_view(
    eye: Vec3,
    (yaw, pitch): (f32, f32),
    (rest, rest_turn): (Vec3, Quat),
    node: Mat4,
) -> Option<(Mat4, [Vec3; 3])> {
    let (_, turn, at) = node.to_scale_rotation_translation();
    if !(at.is_finite() && turn.is_finite() && at.distance(rest) <= NODE_REACH) {
        return None;
    }
    let place = view_model_matrix(eye, yaw, pitch, rest);
    let (ahead, up) = crate::player_furniture::head_view(turn.normalize(), rest_turn);
    let seen = [
        place.transform_point3(at),
        place.transform_vector3(ahead),
        place.transform_vector3(up),
    ];
    Some((place, seen))
}

/// How far the first person eye is off where it stands: what the posed
/// camera node's height `posed` is off its height at rest `rest` (model
/// space, game units). The sneaking clips hold the node at 86.4 to the
/// rest's 120.5, and UESP "Skyrim:Sneak" says the first person view "will
/// be lower as if sneaking". Never more than an eye's height either way,
/// and nothing when either is no height.
///
/// TODO(unverified): that the original's camera follows the node one to
/// one, the small moves of swings and landings included; no public source
/// says so.
pub fn eye_drop(posed: f32, rest: f32) -> f32 {
    let most = crate::adapt::EYE_HEIGHT;
    if posed.is_finite() && rest.is_finite() && rest > 0.0 {
        (posed - rest).clamp(-most, most)
    } else {
        0.0
    }
}

/// Where the crouched clips of the first person project hold the camera
/// node (model space).
const CROUCHED_NODE: f32 = 86.4;

/// How fast a sneaker's eye comes down when its pose does not take it
/// there, game units a second. TODO(unverified): chosen to take about the
/// quarter second of a blend.
const CROUCH_RATE: f32 = 120.0;

/// [`eye_drop`] while sneaking, `before` being last frame's: down to the
/// crouched clips' height at least, whatever plays. The vanilla graph
/// poses the standing camera (120.5) under a raised guard and near it
/// (107) in a punch of a crouched player, which would lift the eye over
/// its sneaking height.
///
/// TODO(unverified): that the original's view stays down then; UESP
/// "Skyrim:Sneak" only says the first person view is lower sneaking.
pub fn sneaking_eye_drop(posed: f32, before: f32, rest: f32, dt: f32) -> f32 {
    let held = (before - CROUCH_RATE * dt).max(eye_drop(CROUCHED_NODE, rest));
    eye_drop(posed, rest).min(held)
}

/// [`eye_drop`] out of sneaking, `before` being last frame's. While
/// `rising` (the eye was held down by the crouch) it comes up no faster
/// than it went down: a raised guard poses the standing node already, so
/// standing up with it would otherwise move the view in one frame.
/// `rising` ends once the pose is reached.
pub fn standing_eye_drop(posed: f32, before: f32, rising: &mut bool, rest: f32, dt: f32) -> f32 {
    let posed = eye_drop(posed, rest);
    if !*rising {
        return posed;
    }
    let eased = posed.min(before + CROUCH_RATE * dt);
    *rising = eased < posed;
    eased
}

/// The graph's hand type (`iRightHandType`, `iLeftHandType`) of a `WEAP`
/// animation type. The two lists number the one-handed weapons
/// differently (the graph: 1 dagger, 2 sword; the record: 1 sword,
/// 2 dagger) and the graph's 9 is a spell, its crossbow 12 (as the
/// community's behavior documentation lists them).
pub fn graph_hand_type(animation_type: u8) -> u8 {
    match animation_type {
        1 => 2,
        2 => 1,
        9 => 12,
        t => t,
    }
}

/// Whether a hand type of the graph is a weapon that takes both hands:
/// greatsword, battleaxe or warhammer, bow, crossbow.
pub fn takes_both_hands(right: u8) -> bool {
    matches!(right, 5 | 6 | 7 | 12)
}

/// The hands the graph is told of for the player's gear: the bow when it
/// shoots, else its melee weapon (fists: 0) and in the left hand its
/// second weapon or its shield; a spell in a hand (`spells`: right,
/// left) replaces an empty one. A weapon that takes both hands
/// ([`takes_both_hands`]) is the left type too: the human graphs pick the
/// block, bash and readied clips by the left type, whose entries 5, 6, 7
/// (and 12 of the bashes) are those weapons' own, and they test
/// `iLeftHandType != 7 && != 12` for a crossbow or bow
/// (`blockbehavior.hkx`, `bashbehavior.hkx`, `1hm_behavior.hkx`).
pub fn hands(gear: Option<&Gear>, ranged: bool, spells: [bool; 2]) -> Hands {
    let ty = |w: Option<&sky_world::actors::EquippedWeapon>| {
        w.map(|w| graph_hand_type(w.info.animation_type))
    };
    let Some(g) = gear else {
        return Hands {
            right: if spells[0] { HAND_MAGIC } else { 0 },
            left: if spells[1] { HAND_MAGIC } else { 0 },
        };
    };
    if ranged && let Some(bow) = ty(g.ranged.as_ref()) {
        return Hands {
            right: bow,
            left: bow,
        };
    }
    let right = ty(g.weapon.as_ref()).unwrap_or(if spells[0] { HAND_MAGIC } else { 0 });
    let left = if takes_both_hands(right) {
        right
    } else if let Some(l) = ty(g.left.as_ref()) {
        l
    } else if g.shield().is_some() {
        HAND_SHIELD
    } else if spells[1] {
        HAND_MAGIC
    } else {
        0
    };
    Hands { right, left }
}

/// The options the player's look is resolved with: the armor of `gear`
/// worn (the record's outfit without gear), and the view.
pub fn appearance_options(gear: Option<&Gear>, first_person: bool) -> AppearanceOptions {
    AppearanceOptions {
        look: None,
        worn: gear.map(|g| g.armor.iter().filter_map(|a| a.form).collect()),
        first_person,
        features: Features::default(),
        paint_face: true,
    }
}

/// The player's look: its record's ([`World::actor_appearance`] of
/// `Player` placed as `PlayerRef`) with the weapons of `gear` in place of
/// the record's, and the armor it wears.
pub fn player_appearance(
    world: &World<'_>,
    gear: Option<&Gear>,
    chosen: Option<Look>,
    features: &Features,
) -> Option<Appearance> {
    look(world, gear, chosen, features, false)
}

/// The first person view model of the player (see the module docs).
pub fn first_person_appearance(
    world: &World<'_>,
    gear: Option<&Gear>,
    chosen: Option<Look>,
    features: &Features,
) -> Option<Appearance> {
    look(world, gear, chosen, features, true)
}

fn look(
    world: &World<'_>,
    gear: Option<&Gear>,
    chosen: Option<Look>,
    features: &Features,
    first_person: bool,
) -> Option<Appearance> {
    let mut a = world
        .actor_appearance_with(
            GlobalFormId::new(0, PLAYER_BASE),
            GlobalFormId::new(0, PLAYER_REF),
            &AppearanceOptions {
                look: chosen.map(|l| (l.race, l.female)),
                features: features.clone(),
                ..appearance_options(gear, first_person)
            },
        )
        .ok()?;
    if let Some(g) = gear {
        a.weapon = g.weapon.clone();
        a.left = g.left.clone();
        a.ranged = match (&g.ranged, &g.ammo) {
            (Some(w), Some(ammo)) => Some((w.clone(), ammo.clone())),
            (Some(w), None) => Some((w.clone(), no_ammo())),
            _ => None,
        };
    }
    Some(a)
}

/// The recipe of the player's body or view model: `a`, and the
/// ammunition of `gear` that is on without a bow.
pub(crate) fn player_recipe(a: &Appearance, gear: Option<&Gear>) -> ActorRecipe {
    let mut recipe = crate::adapt::actor_recipe(a);
    if let Some(g) = gear {
        add_bowless_ammo(&mut recipe, g);
    }
    recipe
}

/// Adds the ammunition of `gear` when it has no bow: with one it is in
/// the appearance's recipe already.
pub(crate) fn add_bowless_ammo(recipe: &mut ActorRecipe, gear: &Gear) {
    if gear.ranged.is_none() {
        let ammo = gear.ammo.as_ref();
        (recipe.parts).extend(ammo.and_then(|a| crate::adapt::ammo_part(a, None)));
    }
}

/// Ammunition for a bow carried without any (only its model is drawn).
fn no_ammo() -> EquippedAmmo {
    EquippedAmmo {
        form: GlobalFormId::new(0, 0),
        info: Default::default(),
        projectile: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node at rest leaves the view as it is; one that goes and turns
    /// takes the eye along; no place is made of a hostile one.
    #[test]
    fn the_pairs_view_is_the_camera_nodes_own_move() {
        let rest = (Vec3::new(0.0, 0.0, 120.0), Quat::IDENTITY);
        let eye = Vec3::new(5.0, 6.0, 7.0);
        let seen = |node: Mat4| pair_view(eye, (0.0, 0.0), rest, node).map(|v| v.1);
        let [at, ahead, up] = seen(Mat4::from_translation(rest.0)).expect("a view");
        assert!(at.distance(eye) < 1e-3, "{at}");
        assert!(up.angle_between(Vec3::Z) < 1e-3, "{up}");
        let turned = Quat::from_rotation_x(-0.5);
        let moved = Mat4::from_rotation_translation(turned, rest.0 + Vec3::Y * 40.0);
        let [to, down, _] = seen(moved).expect("a view");
        // Ahead of a view at yaw 0 is the world's +x.
        assert!(to.distance(eye + ahead * 40.0) < 1e-3, "{to}");
        assert!(down.z < -0.4, "{down}");
        for bad in [f32::NAN, f32::INFINITY, 1e30, 500.0] {
            let node = Mat4::from_translation(rest.0 + Vec3::X * bad);
            assert_eq!(seen(node), None, "{bad}");
        }
    }
    use sky_render::FlyCamera;
    use sky_world::actors::{EquippedWeapon, WeaponInfo, WornArmor};

    fn weapon(animation_type: u8) -> EquippedWeapon {
        EquippedWeapon {
            form: GlobalFormId::new(0, 0x100 + u32::from(animation_type)),
            info: WeaponInfo {
                animation_type,
                ..Default::default()
            },
        }
    }

    /// The appearance's recipe has a bow's ammunition; without a bow it
    /// is added.
    #[test]
    fn ammunition_is_drawn_without_a_bow_too() {
        let mut ammo = no_ammo();
        ammo.info.model = Some("meshes/arrow.nif".into());
        let mut gear = Gear {
            ammo: Some(ammo),
            ..Gear::default()
        };
        let added = |gear: &Gear| {
            let mut recipe = ActorRecipe::default();
            add_bowless_ammo(&mut recipe, gear);
            recipe.parts.len()
        };
        assert_eq!(added(&gear), 1);
        gear.ranged = Some(weapon(7));
        assert_eq!(added(&gear), 0);
    }

    /// A crossbow leaves the arrows that are on where they are when no
    /// bolt is carried, and its graph has something on it when equipped.
    #[test]
    fn an_arrow_is_nocked_on_a_bow_only() {
        use sky_render::Ammunition::{Arrows, QuiverOnly};
        let drawn = |kind: u8, bolt: bool| {
            let mut ammo = no_ammo();
            ammo.info.model = Some("meshes/arrow.nif".into());
            ammo.info.bolt = bolt;
            crate::adapt::ammo_part(&ammo, Some(&weapon(kind))).and_then(|p| p.ammo)
        };
        assert_eq!(drawn(7, false), Some(Arrows));
        for (kind, bolt) in [(9, false), (9, true), (7, true)] {
            assert_eq!(drawn(kind, bolt), Some(QuiverOnly), "{kind} {bolt}");
        }
    }

    #[test]
    fn the_eye_goes_by_what_the_camera_node_leaves_its_rest() {
        let most = crate::adapt::EYE_HEIGHT;
        assert_eq!(eye_drop(120.5, 120.5), 0.0);
        assert!((eye_drop(86.4, 120.5) + 34.1).abs() < 1e-4);
        assert!((eye_drop(124.0, 120.5) - 3.5).abs() < 1e-4);
        // A skeleton's or a clip's nonsense.
        for (posed, rest) in [(f32::NAN, 120.5), (86.4, f32::INFINITY), (86.4, 0.0)] {
            assert_eq!(eye_drop(posed, rest), 0.0, "{posed} {rest}");
        }
        assert_eq!(eye_drop(-1e30, 120.5), -most);
        assert_eq!(eye_drop(1e30, 120.5), most);
    }

    #[test]
    fn a_sneaker_s_eye_comes_down_and_stays_down() {
        let (rest, low) = (120.5, eye_drop(CROUCHED_NODE, 120.5));
        // Crouching by the clips, then a guard that poses the standing node.
        assert_eq!(sneaking_eye_drop(86.4, low, rest, 0.1), low);
        assert_eq!(sneaking_eye_drop(120.5, low, rest, 0.1), low);
        // A crouch under that guard comes down over some frames, no lower.
        let step = sneaking_eye_drop(120.5, 0.0, rest, 0.1);
        assert!((step + 12.0).abs() < 1e-4, "{step}");
        assert_eq!(sneaking_eye_drop(120.5, step, rest, 10.0), low);
        // A clip lower than the crouch has its way, and lets back.
        let dip = sneaking_eye_drop(72.0, low, rest, 0.1);
        assert!((dip + 48.5).abs() < 1e-4, "{dip}");
        assert_eq!(sneaking_eye_drop(86.4, dip, rest, 0.1), low);
        // No height at rest: the eye stays.
        assert_eq!(sneaking_eye_drop(86.4, 0.0, 0.0, 0.1), 0.0);
    }

    #[test]
    fn standing_up_brings_the_eye_up_at_the_rate_it_went_down() {
        let (rest, low) = (120.5, eye_drop(CROUCHED_NODE, 120.5));
        let mut rising = true;
        // The standing node at once (a raised guard): a step at a time.
        let step = standing_eye_drop(120.5, low, &mut rising, rest, 0.1);
        assert!(rising && (step - (low + CROUCH_RATE * 0.1)).abs() < 1e-4);
        assert_eq!(standing_eye_drop(120.5, step, &mut rising, rest, 10.0), 0.0);
        // Up: the clips are followed again, both ways, at once.
        assert!(!rising);
        assert_eq!(standing_eye_drop(72.0, 0.0, &mut rising, rest, 0.01), -48.5);
        assert_eq!(
            standing_eye_drop(120.5, -48.5, &mut rising, rest, 0.01),
            0.0
        );
    }

    #[test]
    fn the_view_model_s_camera_node_sits_on_the_eye_and_pitches_with_it() {
        let eye = Vec3::new(100.0, 50.0, 120.0);
        let cam = Vec3::new(0.0, 5.0, 115.0);
        for (yaw, pitch) in [(0.0, 0.0), (1.0, 0.4), (-2.0, -0.9)] {
            let m = view_model_matrix(eye, yaw, pitch, cam);
            assert!(m.transform_point3(cam).distance(eye) < 1e-3);
            // The model's forward (+y) is the eye's.
            let f = m.transform_vector3(Vec3::Y).normalize();
            let want = FlyCamera {
                yaw,
                pitch,
                ..FlyCamera::default()
            }
            .forward();
            assert!(f.distance(want) < 1e-4, "{yaw} {pitch}: {f} {want}");
        }
    }

    /// Where the vanilla first person clips hold the hands at their first
    /// frame (`_1stperson/skeletonfirst.hkx` model space; the camera node
    /// at (0, 0, 120.5)): `h2h_idle` (fists), `mlh_idle` (a spell in the
    /// left hand), `mrh_idle` (in the right), as `first_person_real`
    /// measures them.
    const VANILLA_HANDS: [(&str, Vec3); 6] = [
        ("h2h_idle right", Vec3::new(19.1, 29.6, 108.6)),
        ("h2h_idle left", Vec3::new(-18.1, 29.8, 112.9)),
        ("mlh_idle left", Vec3::new(-20.0, 31.7, 104.4)),
        ("mlh_idle right", Vec3::new(17.9, 30.4, 104.6)),
        ("mrh_idle right", Vec3::new(18.0, 30.4, 104.1)),
        ("mrh_idle left", Vec3::new(-20.0, 31.7, 104.4)),
    ];

    /// Where `p` (view model space) lands on a 16:9 screen in normalized
    /// device coordinates, the view model drawn as the renderer draws it
    /// (its own field of view, [`crate::view::DEFAULT_VIEW_MODEL_FOV`]).
    fn on_screen(eye: Vec3, yaw: f32, pitch: f32, camera: Vec3, p: Vec3) -> Vec3 {
        let cam = FlyCamera {
            position: eye,
            yaw,
            pitch,
            fov_y: crate::view::vertical_fov(crate::view::DEFAULT_VIEW_MODEL_FOV),
            ..FlyCamera::default()
        };
        let world = view_model_matrix(eye, yaw, pitch, camera).transform_point3(p);
        cam.view_projection(16.0 / 9.0).project_point3(world)
    }

    #[test]
    fn the_hands_are_in_the_view_model_s_frustum_at_any_pitch() {
        let camera = Vec3::new(0.0, 0.0, 120.5);
        let eye = Vec3::new(-300.0, 800.0, 64.0);
        for (yaw, pitch) in [(0.0, 0.0), (1.3, 0.0), (0.4, 1.2), (-2.5, -1.2)] {
            for (what, hand) in VANILLA_HANDS {
                let ndc = on_screen(eye, yaw, pitch, camera, hand);
                assert!(
                    ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0 && ndc.z > 0.0,
                    "{what} at yaw {yaw} pitch {pitch}: {ndc}"
                );
                // In the lower half, on its own side.
                assert!(ndc.y < -0.2, "{what}: {ndc}");
                assert_eq!(ndc.x > 0.0, hand.x > 0.0, "{what}: {ndc}");
                // Pitch carries the arms with the view: the same spot on
                // the screen whichever way the player looks.
                let level = on_screen(eye, yaw, 0.0, camera, hand);
                assert!(ndc.truncate().distance(level.truncate()) < 1e-3, "{what}");
            }
        }
        // The one-handed idle holds the grip (the `weapon` node) at the
        // bottom edge, the blade rising into the frame.
        let grip = on_screen(eye, 0.0, 0.0, camera, Vec3::new(15.5, 27.6, 101.7));
        assert!((-1.2..-0.9).contains(&grip.y), "{grip}");
    }

    #[test]
    fn the_player_wears_its_gear_s_armor() {
        let gear = Gear {
            armor: vec![
                WornArmor {
                    form: Some(GlobalFormId(0x12E49)),
                    ..Default::default()
                },
                WornArmor::default(),
            ],
            ..Default::default()
        };
        let o = appearance_options(Some(&gear), true);
        assert_eq!(o.worn, Some(vec![GlobalFormId(0x12E49)]));
        assert!(o.first_person);
        assert_eq!(
            appearance_options(None, false).worn,
            None,
            "the record's outfit"
        );
    }

    #[test]
    fn hand_types_follow_the_graph_s_numbering() {
        assert_eq!(graph_hand_type(1), 2, "sword");
        assert_eq!(graph_hand_type(2), 1, "dagger");
        assert_eq!(graph_hand_type(6), 6);
        assert_eq!(graph_hand_type(7), 7, "bow");
        assert_eq!(graph_hand_type(9), 12, "crossbow");
    }

    #[test]
    fn hands_of_the_gear() {
        assert_eq!(hands(None, false, [false; 2]), Hands::default());
        assert_eq!(
            hands(None, false, [true, true]),
            Hands {
                right: HAND_MAGIC,
                left: HAND_MAGIC
            }
        );
        let sword_and_shield = Gear {
            weapon: Some(weapon(1)),
            ranged: Some(weapon(7)),
            armor: vec![WornArmor {
                slots: sky_world::actors::SHIELD_SLOT,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            hands(Some(&sword_and_shield), false, [false; 2]),
            Hands {
                right: 2,
                left: HAND_SHIELD
            }
        );
        assert_eq!(
            hands(Some(&sword_and_shield), true, [false; 2]),
            Hands { right: 7, left: 7 }
        );
        let dual = Gear {
            weapon: Some(weapon(3)),
            left: Some(weapon(2)),
            ..Default::default()
        };
        assert_eq!(
            hands(Some(&dual), false, [false, true]),
            Hands { right: 3, left: 1 }
        );
        let fists_and_spell = Gear::default();
        assert_eq!(
            hands(Some(&fists_and_spell), false, [false, true]),
            Hands {
                right: 0,
                left: HAND_MAGIC
            }
        );
    }
}
