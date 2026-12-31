//! What the killmove camera's shots frame, on the real data: every melee
//! shot over the melee attacks' paired clips, the two bodies posed as the
//! clip has them.
//!
//! The camera is asked without walls, and the blow is taken to land three
//! quarters into the clip (the graph's `2_KillActor` time is not in the
//! file).

use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_2;

use glam::{Mat4, Quat, Vec3};
use sky_game::killcam::{CameraTree, Playback, Stand};
use sky_hkx::paired::{support_offset, track_bones};
use sky_hkx::{AnimationContainer, QsTransform, Skeleton};
use sky_vfs::Vfs;

use crate::common::real::{Place, start};

const CLIPS: &str = "meshes/actors/character/animations";

/// The melee attacks' paired clips of the vanilla project (`patch_1.5/`
/// named); the bleed-out and sneak kills are left out.
const PAIRS: [&str; 36] = [
    "paired_1hmkillmove",
    "paired_1hmkillmove_short_a",
    "paired_1hmkillmoveb",
    "paired_1hmkillmovec",
    "paired_1hmkillmovebackstab",
    "paired_1hmkillmoved",
    "paired_1hmkillmovedecapslash",
    "paired_1hmkillmovee",
    "paired_1hmkillmovef",
    "paired_1hmkillmoveg",
    "paired_1hmkillmovei",
    "paired_1hmkillmovej",
    "paired_1hmkillmoveshortb",
    "paired_1hmkillmovedualwielda",
    "patch_1.5/paired_1hmkillmoverepeatstabdown",
    "patch_1.5/paired_1hmkillmovestabupface",
    "patch_1.5/paired_1hmkillmovestabdownchest",
    "patch_1.5/paired_1hmkillmovegrapplestab",
    "paired_2hmkillmovedecapslash",
    "paired_2hmkillmovestaba",
    "patch_1.5/paired_2hmkillmove3slash",
    "patch_1.5/paired_2hmkillmoveslash",
    "patch_1.5/paired_2hmkillmoveunderswingleg",
    "paired_2hwkillmovea",
    "paired_2hwkillmoveb",
    "patch_1.5/paired_2hwkillmovechopkick",
    "patch_1.5/paired_2hwkillmoveheadbutt",
    "paired_h2hkillmovecomboa",
    "paired_h2hkillmoveslama",
    "patch_1.5/paired_h2hkillmovebodyslam",
    "patch_1.5/paired_h2hkillmovekneethrow",
    "patch_1.5/paired_h2hkillmovesuplex",
    "patch_1.5/paired_dwkillmovedualslash",
    "patch_1.5/paired_dwkillmovexslash",
    "patch_1.5/paired_shieldkillmovebashslash",
    "patch_1.5/paired_2hwkillmovehackfrombehind",
];

/// The camera paths a melee killing blow can take.
const PATHS: [&str; 15] = [
    "KillCamSlowRightSideFarA",
    "KillCamSlowLeftSideFarA",
    "KillCamSlowFrontSideFarA",
    "KillCamSlowRightSideCloseUpA",
    "KillCamSlowLeftSideCloseUpA",
    "KillCamSlowFrontSideCloseUpA",
    "PlayerActionShot01R",
    "PlayerActionShot01L",
    "PlayerActionShot02R",
    "PlayerActionShot02L",
    "PlayerFaceBackR",
    "PlayerFaceBackL",
    "S07BackRightStart01",
    "S08BackLeftStart01",
    "FailSafeCamera",
];

/// One actor's places of a moment, in the world.
#[derive(Clone, Copy)]
struct Body {
    feet: Vec3,
    yaw: f32,
    hips: Vec3,
    torso: Vec3,
    head: Vec3,
    shoulders: [Vec3; 2],
}

impl Body {
    /// The volumes that hide what is behind them.
    fn volumes(&self) -> [(Vec3, Vec3, f32); 4] {
        let neck = self.torso.lerp(self.head, 0.5);
        let ground = Vec3::new(self.hips.x, self.hips.y, self.feet.z);
        [
            (self.hips, neck, 16.0),
            (self.shoulders[0], self.shoulders[1], 9.0),
            (self.hips, ground, 11.0),
            (self.head, self.head + Vec3::Z * 6.0, 11.0),
        ]
    }
}

fn from_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn posed(skeleton: &Skeleton, locals: &[QsTransform], name: &str) -> Vec3 {
    let index = skeleton.bones.iter().position(|b| b.name == name);
    let mut bone = index.expect("bone");
    let mut m = Mat4::IDENTITY;
    loop {
        let q = &locals[bone];
        let local = Mat4::from_scale_rotation_translation(
            q.scale.into(),
            Quat::from_array(q.rotation).normalize(),
            q.translation.into(),
        );
        m = local * m;
        match skeleton.bones[bone].parent {
            Some(p) => bone = p,
            None => return m.w_axis.truncate(),
        }
    }
}

/// The two bodies every tenth of a second of `name`, the killer at the
/// origin facing +y.
fn pair(vfs: &Vfs, skeleton: &Skeleton, name: &str) -> Vec<[Body; 2]> {
    let bytes = vfs.read(&format!("{CLIPS}/{name}.hkx")).expect(name);
    let file = AnimationContainer::parse(&bytes).expect("a paired file");
    let anim = &file.animations[0];
    let sides = [false, true].map(|s| track_bones(anim, skeleton, s));
    let (mut tracks, mut locals) = (Vec::new(), Vec::new());
    (0..=(anim.duration * 10.0) as usize)
        .map(|frame| {
            let t = frame as f32 / 10.0;
            let offset = support_offset(anim, t).expect("paired");
            [0, 1].map(|side| {
                let (feet, turn) = match side {
                    0 => (Vec3::ZERO, 0.0),
                    _ => (Vec3::from(offset.translation), offset.yaw),
                };
                let bone = |track: usize| sides[side][track];
                skeleton.pose_with(anim, &bone, t, &mut tracks, &mut locals);
                let at = |n: &str| feet + Quat::from_rotation_z(turn) * posed(skeleton, &locals, n);
                Body {
                    feet,
                    yaw: FRAC_PI_2 + turn,
                    hips: at("NPC COM [COM ]"),
                    torso: at("NPC Spine2 [Spn2]"),
                    head: at("NPC Head [Head]"),
                    shoulders: [at("NPC L UpperArm [LUar]"), at("NPC R UpperArm [RUar]")],
                }
            })
        })
        .collect()
}

#[derive(Default, Clone, Copy)]
struct Seen {
    frames: u32,
    /// The named actor's head in the picture and not behind the other.
    head: u32,
    /// The named actor's torso, the same way.
    torso: u32,
    /// The other's hips or torso in the picture.
    other: u32,
    /// The camera outside both bodies.
    outside: u32,
    /// The actor the shot looks at is the attacker.
    attacker: bool,
}

impl Seen {
    fn share(&self, n: u32) -> u32 {
        n * 100 / self.frames.max(1)
    }
}

/// Each melee shot's frames over every pair.
fn film(tree: &CameraTree, pairs: &[Vec<[Body; 2]>]) -> BTreeMap<String, Seen> {
    let mut shots = BTreeMap::<String, Seen>::new();
    for clip in pairs {
        let duration = clip.len() as f32 / 10.0;
        for path in PATHS {
            let mut play = Playback::new(tree.path(path).expect(path)).expect("shots");
            let mut t = 0.0;
            while t < duration {
                let bodies = clip[((t * 10.0) as usize).min(clip.len() - 1)];
                let stand = bodies.map(|b| Stand {
                    feet: b.feet,
                    yaw: b.yaw,
                    torso: Some(b.torso),
                });
                let none = |_: Vec3, _: Vec3, _: f32| None;
                let (at, look) = play.view(stand[0], stand[1], &none).expect("a view");
                let ahead = (look - at).normalize();
                let right = ahead.cross(Vec3::Z).normalize();
                let up = right.cross(ahead);
                let half = (play.fov_y().unwrap_or(65f32.to_radians()) / 2.0).tan();
                let in_picture = |p: Vec3| {
                    let d = p - at;
                    let z = d.dot(ahead);
                    z > 5.0
                        && (d.dot(right) / z).abs() <= half * 16.0 / 9.0
                        && (d.dot(up) / z).abs() <= half
                };
                let shot = play.shot();
                let named = usize::from(shot.target != 0);
                let (named, other) = (bodies[named], bodies[1 - named]);
                let seen_past_other = |point: Vec3| {
                    let hidden = (1..20).any(|i| {
                        let p = at.lerp(point, i as f32 / 20.0);
                        let inside = |(a, b, r)| from_segment(p, a, b) < r;
                        other.volumes().into_iter().any(inside)
                    });
                    in_picture(point) && !hidden
                };
                let clear = bodies.iter().all(|b| {
                    let away = |(a, b, r)| from_segment(at, a, b) > r + 5.0;
                    b.volumes().into_iter().all(away)
                });
                let seen = shots.entry(shot.name.clone()).or_default();
                seen.attacker = shot.target == 0;
                seen.frames += 1;
                seen.head += u32::from(seen_past_other(named.head));
                seen.torso += u32::from(seen_past_other(named.torso));
                seen.other += u32::from(in_picture(other.hips) || in_picture(other.torso));
                seen.outside += u32::from(clear);
                let rate = play.rate();
                play.advance(0.1, t >= 0.75 * duration);
                t += 0.1 * rate;
            }
        }
    }
    shots
}

/// Shots whose camera looks at the killer's own face: the data means them
/// to leave the victim out.
fn face_shot(name: &str, seen: &Seen) -> bool {
    seen.attacker && name.starts_with('S')
}

/// Shots that do not hold the named head in most frames, each with why.
const POOR: [(&str, u32, &str); 2] = [
    (
        "S04aPlayerFaceCamL",
        20,
        "a face camera of 20 degrees aimed at the torso: the head is at its top edge or over it",
    ),
    ("S04aSPlayerFaceCamL", 15, "the same camera in slow motion"),
];

/// Shots that leave the killer out of most frames: side cameras on the
/// victim, 42 degrees wide from about 130 units, which hold some 50 units
/// around it, while the killer stands up to 120 away.
const LONE: [&str; 2] = ["S01bRSideCam01", "S02bLSideCam01"];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_melee_shot_frames_the_pair() {
    let Some(r) = start(Place::Cell("EmbershardMine01"), |_| {}) else {
        return;
    };
    let (world, vfs) = (r.session.world(), r.session.vfs());
    let tree = CameraTree::read(world, vfs);
    let bytes = vfs.read("meshes/actors/character/character assets/skeleton.hkx");
    let file = AnimationContainer::parse(&bytes.expect("the skeleton")).expect("a skeleton");
    let skeleton = file
        .skeletons
        .iter()
        .max_by_key(|s| s.bones.len())
        .expect("one");
    let pairs: Vec<_> = PAIRS.iter().map(|p| pair(vfs, skeleton, p)).collect();
    let shots = film(&tree, &pairs);
    eprintln!("{:36} frames head torso other outside", "shot");
    let mut bad = Vec::new();
    for (name, s) in &shots {
        let (head, other) = (s.share(s.head), s.share(s.other));
        let outside = s.share(s.outside);
        let torso = s.share(s.torso);
        eprintln!(
            "{name:36} {:6} {head:4} {torso:5} {other:5} {outside:7}",
            s.frames
        );
        let floor = POOR.iter().find(|p| p.0 == name).map_or(HEAD, |p| p.1);
        if head < floor
            || (!face_shot(name, s) && !LONE.contains(&name.as_str()) && other < OTHER)
            || outside < 99
        {
            bad.push(format!(
                "{name}: head {head} other {other} outside {outside}"
            ));
        }
    }
    // The playtest's: the victim of the two-handed chop kick, close up.
    let chop = PAIRS.iter().position(|p| p.ends_with("chopkick"));
    let one = film(&tree, &pairs[chop.expect("listed")..][..1]);
    let close = &one["KillCam_FrontSideCloseUpA"];
    let (head, other) = (close.share(close.head), close.share(close.other));
    // The killer's own head is in the way of the victim's for the first
    // part, from the origin taken: the torso is asked.
    let torso = close.share(close.torso);
    eprintln!("chop kick, close up: victim's head {head}, torso {torso}, killer {other}");
    assert!(torso >= 90 && other >= 90, "torso {torso}, killer {other}");
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The least share of a shot's frames with the named head, and with the
/// other actor.
const HEAD: u32 = 60;
const OTHER: u32 = 55;
