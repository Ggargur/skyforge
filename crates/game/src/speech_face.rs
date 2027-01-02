//! The face of an actor that speaks: the lip sync of its voice file, the
//! emotion of the line, and the angles of a head that looks at a point
//! (which [`crate::head_track`] turns toward). Pure maths between the lip data ([`sky_audio::Lip`]) and the
//! renderer's face and look ([`sky_render::FaceExpression`],
//! [`sky_render::HeadLook`]).
//!
//! # Sources
//!
//! * The lip slots and the morph names they drive are the head files'
//!   own (`Aah`, `BMP`, `BlinkLeft`, ...; see [`sky_audio::lip`]).
//! * The emotion of a response (`TRDT` of the `INFO`): UESP, "Skyrim
//!   Mod:Mod File Format/INFO": 0 neutral, 1 anger, 2 disgust, 3 fear, 4
//!   sad, 5 happy, 6 surprise, 7 puzzled, and a value of 0 to 100. The head
//!   files carry a `Dialogue<Emotion>` morph for each (`DialogueAnger`,
//!   `DialogueDisgusted`, `DialogueFear`, `DialogueSad`, `DialogueHappy`,
//!   `DialogueSurprise`, `DialoguePuzzled`).
//! * TODO(unverified): that the emotion morph is weighted by the value over
//!   100, the head limits ([`HEAD_YAW_LIMIT`], [`HEAD_PITCH_LIMIT`]) and the
//!   signs of the lip file's head angles.

use glam::Vec3;
use sky_audio::LipFrame;
use sky_render::{FaceExpression, HeadLook};

/// How far (radians) a speaker's head turns from its body's heading to
/// look at the player: past it the head stops and the body has to turn.
pub const HEAD_YAW_LIMIT: f32 = 1.1;
/// How far the head looks up or down.
pub const HEAD_PITCH_LIMIT: f32 = 0.6;

/// The head's morph for a response's emotion (`None`: neutral or unknown).
pub fn emotion_morph(kind: u32) -> Option<&'static str> {
    Some(match kind {
        1 => "DialogueAnger",
        2 => "DialogueDisgusted",
        3 => "DialogueFear",
        4 => "DialogueSad",
        5 => "DialogueHappy",
        6 => "DialogueSurprise",
        7 => "DialoguePuzzled",
        _ => return None,
    })
}

/// The face for one moment of a line: the lip frame's phonemes and
/// modifiers, and the emotion at `value / 100`. `None` when nothing moves
/// (no lip data and a neutral line): the face rests.
pub fn expression(lip: Option<&LipFrame>, emotion: Option<(u32, u32)>) -> Option<FaceExpression> {
    let mut morphs: Vec<(String, f32)> = lip
        .map(|f| {
            f.morphs()
                .into_iter()
                .map(|(n, w)| (n.to_owned(), w.clamp(0.0, 1.0)))
                .collect()
        })
        .unwrap_or_default();
    if let Some((kind, value)) = emotion
        && let Some(name) = emotion_morph(kind)
    {
        let w = (value as f32 / 100.0).clamp(0.0, 1.0);
        if w > 0.0 {
            morphs.push((name.to_owned(), w));
        }
    }
    (!morphs.is_empty()).then_some(FaceExpression { morphs })
}

/// The heading (`atan2(y, x)`, radians) from `from` to `to`.
pub fn heading(from: Vec3, to: Vec3) -> f32 {
    let d = to - from;
    d.y.atan2(d.x)
}

/// `b - a` wrapped to `-pi..=pi`.
pub fn angle_between(a: f32, b: f32) -> f32 {
    (b - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Where a head at `head` of a body heading `body_yaw` looks to meet
/// `eye`, with the lip file's own head angles (`lip`: pitch, roll, yaw)
/// on top. The look is in the actor's frame: yaw turns left of the body's
/// heading.
pub fn head_look(head: Vec3, body_yaw: f32, eye: Vec3, lip: Option<[f32; 3]>) -> HeadLook {
    let d = eye - head;
    let yaw = angle_between(body_yaw, d.y.atan2(d.x)).clamp(-HEAD_YAW_LIMIT, HEAD_YAW_LIMIT);
    let flat = d.truncate().length();
    let pitch = d.z.atan2(flat).clamp(-HEAD_PITCH_LIMIT, HEAD_PITCH_LIMIT);
    let [lp, lr, ly] = lip.unwrap_or_default();
    HeadLook {
        yaw: yaw + ly,
        pitch: pitch + lp,
        roll: lr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn emotions_name_the_dialogue_morphs() {
        assert_eq!(emotion_morph(0), None);
        assert_eq!(emotion_morph(1), Some("DialogueAnger"));
        assert_eq!(emotion_morph(5), Some("DialogueHappy"));
        assert_eq!(emotion_morph(7), Some("DialoguePuzzled"));
        assert_eq!(emotion_morph(8), None);
    }

    #[test]
    fn an_expression_has_the_phonemes_and_the_emotion_by_value() {
        let mut lip = LipFrame::default();
        lip.phonemes[0] = 0.8; // Aah
        lip.modifiers[0] = 1.5; // BlinkLeft, past 1
        let e = expression(Some(&lip), Some((5, 50))).expect("moves");
        assert_eq!(
            e.morphs,
            [
                ("Aah".to_owned(), 0.8),
                ("BlinkLeft".to_owned(), 1.0),
                ("DialogueHappy".to_owned(), 0.5)
            ]
        );
        // Emotion alone moves the face; neutral or empty does not.
        let e = expression(None, Some((1, 100))).expect("moves");
        assert_eq!(e.morphs, [("DialogueAnger".to_owned(), 1.0)]);
        assert!(expression(None, Some((0, 100))).is_none());
        assert!(expression(None, Some((4, 0))).is_none());
        assert!(expression(Some(&LipFrame::default()), None).is_none());
    }

    #[test]
    fn the_head_turns_to_the_player_within_its_limits() {
        let head = Vec3::new(0.0, 0.0, 120.0);
        // Body heading +x; the player ahead and level: no turn.
        let l = head_look(head, 0.0, Vec3::new(200.0, 0.0, 120.0), None);
        assert!(l.yaw.abs() < 1e-5 && l.pitch.abs() < 1e-5);
        // The player to the left (+y): a positive yaw of a quarter turn
        // is past the limit.
        let l = head_look(head, 0.0, Vec3::new(0.0, 200.0, 120.0), None);
        assert!((l.yaw - HEAD_YAW_LIMIT).abs() < 1e-5, "{}", l.yaw);
        // Half a quarter to the right.
        let l = head_look(head, 0.0, Vec3::new(200.0, -200.0, 120.0), None);
        assert!((l.yaw + FRAC_PI_2 / 2.0).abs() < 1e-4, "{}", l.yaw);
        // Headings wrap: a body at pi, the player at -pi + 0.2.
        let l = head_look(
            head,
            std::f32::consts::PI,
            Vec3::new(-200.0 * 0.2f32.cos(), -200.0 * 0.2f32.sin(), 120.0),
            None,
        );
        assert!((l.yaw - 0.2).abs() < 1e-4, "{}", l.yaw);
        // Above: looks up, to its limit at most.
        let l = head_look(head, 0.0, Vec3::new(100.0, 0.0, 170.0), None);
        assert!((l.pitch - 0.5f32.atan()).abs() < 1e-4, "{}", l.pitch);
        let l = head_look(head, 0.0, Vec3::new(1.0, 0.0, 1000.0), None);
        assert!((l.pitch - HEAD_PITCH_LIMIT).abs() < 1e-5);
        // The lip file's angles add on top.
        let l = head_look(
            head,
            0.0,
            Vec3::new(200.0, 0.0, 120.0),
            Some([0.1, 0.2, -0.05]),
        );
        assert_eq!((l.pitch, l.roll), (0.1, 0.2));
        assert!((l.yaw + 0.05).abs() < 1e-6);
    }

    #[test]
    fn headings_and_angle_differences() {
        assert!((heading(Vec3::ZERO, Vec3::new(0.0, 5.0, 0.0)) - FRAC_PI_2).abs() < 1e-6);
        assert!((angle_between(3.0, -3.0) - (std::f32::consts::TAU - 6.0)).abs() < 1e-5);
        assert!((angle_between(0.0, 0.5) - 0.5).abs() < 1e-6);
    }
}
