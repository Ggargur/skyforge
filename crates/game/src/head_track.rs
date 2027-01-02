//! Heads that turn: who each person near the player looks at, and how fast
//! the head gets there. What speech directs (the player's conversation, a
//! scene's line) comes first; else a person looks at the player when near
//! and in front of it, else at someone near who speaks. The pose itself is
//! [`sky_render::Scene::set_actor_look`]'s.
//!
//! Nothing here is saved: a look is a pose, built again from where everyone
//! stands. A load [clears](HeadTracking::clear) it, and an actor that leaves
//! the world's actors is let go the next frame.
//!
//! # Sources
//!
//! * The distances, the hold and the turn speeds: the CK wiki's
//!   "Category:Settings" (`fAIBestHeadTrackDistance` 500, "Distance from
//!   which NPCs will turn their heads towards the player";
//!   `fAIMaxHeadTrackDistance` 400; `fAIInteriorHeadTrackMult` 0.5;
//!   `fAIMaxHeadTrackDistanceFromPC` 2000; `fAIHoldDefaultHeadTrackTimer`
//!   5). The speeds (`fHeadTrackSpeedMin` 60, `Max` 200) and their angles
//!   (5 and 10) are also game settings in `Skyrim.esm`. A load order's
//!   values win.
//! * TODO(unverified): the wiki says no more than that. Chosen here: the
//!   "best" distance is the player's and the "max" one that of anyone else
//!   looked at; the interior multiplier applies to both; speeds are degrees
//!   a second, the slow one at [`Settings::angle_min`] degrees left to turn
//!   or less, the fast one from [`Settings::angle_max`] on; the hold keeps
//!   the last target for that long after it goes out of reach; a target
//!   behind the body (more than [`GIVE_UP_ANGLE`] off its heading) is not
//!   looked at.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_render::HeadLook;
use sky_world::World;

use crate::adapt::actor_key;
use crate::physics::game_setting_f32;
use crate::sink::SceneSink;
use crate::speech_face::{angle_between, head_look, heading};

/// How far off the body's heading (radians) a target may be before nobody
/// looks at it: in front. TODO(unverified): the original's angle.
pub const GIVE_UP_ANGLE: f32 = std::f32::consts::FRAC_PI_2;

/// The game settings of head tracking (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// How near the player is looked at.
    pub player: f32,
    /// How near anyone else is.
    pub other: f32,
    /// What both are multiplied by indoors.
    pub interior: f32,
    /// Past this from the player nobody looks about.
    pub from_player: f32,
    /// Seconds a target is held once out of reach.
    pub hold: f32,
    /// Degrees a second near the target and far from it.
    pub speed_min: f32,
    pub speed_max: f32,
    /// Degrees left to turn at which each speed applies.
    pub angle_min: f32,
    pub angle_max: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            player: 500.0,
            other: 400.0,
            interior: 0.5,
            from_player: 2000.0,
            hold: 5.0,
            speed_min: 60.0,
            speed_max: 200.0,
            angle_min: 5.0,
            angle_max: 10.0,
        }
    }
}

impl Settings {
    /// The load order's values, the documented ones where it has none or
    /// one that is no distance, time or speed.
    pub fn read(world: &World<'_>) -> Settings {
        Settings::from(|name| game_setting_f32(world, name))
    }

    fn from(get: impl Fn(&str) -> Option<f32>) -> Settings {
        let d = Settings::default();
        let v = |name: &str, default: f32| {
            get(name)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(default)
        };
        // A head that never turns would hold its look for ever.
        let speed = |name: &str, default: f32| Some(v(name, default)).filter(|v| *v > 0.0);
        Settings {
            player: v("fAIBestHeadTrackDistance", d.player),
            other: v("fAIMaxHeadTrackDistance", d.other),
            interior: v("fAIInteriorHeadTrackMult", d.interior),
            from_player: v("fAIMaxHeadTrackDistanceFromPC", d.from_player),
            hold: v("fAIHoldDefaultHeadTrackTimer", d.hold),
            speed_min: speed("fHeadTrackSpeedMin", d.speed_min).unwrap_or(d.speed_min),
            speed_max: speed("fHeadTrackSpeedMax", d.speed_max).unwrap_or(d.speed_max),
            angle_min: v("fHeadTrackSpeedMinAngle", d.angle_min),
            angle_max: v("fHeadTrackSpeedMaxAngle", d.angle_max),
        }
    }

    /// Radians a second with `left` radians still to turn.
    fn speed(&self, left: f32) -> f32 {
        let span = self.angle_max - self.angle_min;
        let t = if span > 0.0 {
            ((left.to_degrees() - self.angle_min) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (self.speed_min + (self.speed_max - self.speed_min) * t).to_radians()
    }

    /// `now` (yaw, pitch) moved toward `wanted` for `dt` seconds.
    fn turn(&self, now: (f32, f32), wanted: (f32, f32), dt: f32) -> (f32, f32) {
        let d = (wanted.0 - now.0, wanted.1 - now.1);
        let left = d.0.hypot(d.1);
        let step = self.speed(left) * dt.max(0.0);
        if left <= step {
            return wanted;
        }
        let k = step / left;
        (now.0 + d.0 * k, now.1 + d.1 * k)
    }
}

/// Someone whose head may turn: where it stands and where its head is.
#[derive(Debug, Clone, Copy)]
pub struct Watcher {
    pub id: GlobalFormId,
    pub feet: Vec3,
    /// The body's heading, `atan2(y, x)`.
    pub yaw: f32,
    pub head: Vec3,
}

/// What a watcher's state lets it do.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Awareness {
    /// Asleep, down, dead or in a killmove: its head is its animation's.
    pub down: bool,
    /// A person free to look about: at who speaks near it.
    pub looks_about: bool,
    /// And at the player (a sneaking one it has not detected goes unseen).
    pub sees_player: bool,
}

/// The player as a target: feet and eye.
#[derive(Debug, Clone, Copy)]
pub struct PlayerAt {
    pub feet: Vec3,
    pub eye: Vec3,
}

#[derive(Debug, Clone, Copy)]
enum Target {
    Player,
    Spot(Vec3),
}

/// A head turned or turning back.
#[derive(Debug, Clone, Copy, Default)]
struct Head {
    yaw: f32,
    pitch: f32,
    at: Option<Target>,
    /// Seconds `at` is still held once out of reach.
    held: f32,
    seen: bool,
}

/// The heads of the world, frame to frame.
#[derive(Debug, Default)]
pub struct HeadTracking {
    pub settings: Settings,
    /// Turned heads, one per watcher at most.
    heads: HashMap<GlobalFormId, Head>,
    /// This frame's: what speech directs (the eye looked at and the lip
    /// file's head angles), and who is speaking.
    directed: HashMap<GlobalFormId, (Vec3, Option<[f32; 3]>)>,
    speaking: HashSet<GlobalFormId>,
}

impl HeadTracking {
    pub fn new(settings: Settings) -> HeadTracking {
        HeadTracking {
            settings,
            ..HeadTracking::default()
        }
    }

    /// Starts a frame's lines: nothing directed, nobody speaking.
    pub fn begin(&mut self) {
        self.directed.clear();
        self.speaking.clear();
    }

    /// `id` is saying a line.
    pub fn speaks(&mut self, id: GlobalFormId) {
        self.speaking.insert(id);
    }

    /// `id`'s line has it look at `eye`, with the lip file's head angles
    /// (pitch, roll, yaw) on top.
    pub fn direct(&mut self, id: GlobalFormId, eye: Vec3, lip: Option<[f32; 3]>) {
        self.directed.insert(id, (eye, lip));
    }

    /// Whether a line has `id` look somewhere this frame.
    pub fn is_directed(&self, id: GlobalFormId) -> bool {
        self.directed.contains_key(&id)
    }

    /// Lets every head go at once (a load: they were the game left
    /// behind's).
    pub fn clear(&mut self, scene: &mut dyn SceneSink) {
        for id in std::mem::take(&mut self.heads).into_keys() {
            scene.set_actor_look(&actor_key(id), None);
        }
        self.begin();
    }

    /// One frame: every watcher's head picks what it looks at and turns
    /// toward it; those no longer among `watchers` are let go.
    pub fn update(
        &mut self,
        dt: f32,
        interior: bool,
        player: Option<PlayerAt>,
        watchers: &[Watcher],
        mut aware: impl FnMut(GlobalFormId) -> Awareness,
        scene: &mut dyn SceneSink,
    ) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let s = self.settings;
        let mult = if interior { s.interior } else { 1.0 };
        let (near_player, near_other) = (s.player * mult, s.other * mult);
        let speakers: Vec<Watcher> = (watchers.iter())
            .filter(|w| self.speaking.contains(&w.id))
            .copied()
            .collect();
        for h in self.heads.values_mut() {
            h.seen = false;
        }
        for w in watchers {
            let directed = self.directed.get(&w.id).copied();
            let in_front =
                |at: Vec3| angle_between(w.yaw, heading(w.feet, at)).abs() <= GIVE_UP_ANGLE;
            let around = player.is_none_or(|p| w.feet.distance(p.feet) <= s.from_player);
            let player_near = player
                .filter(|p| around && w.feet.distance(p.feet) <= near_player && in_front(p.feet));
            let speaker_near = (speakers.iter())
                .filter(|o| {
                    around
                        && o.id != w.id
                        && w.feet.distance(o.feet) <= near_other
                        && in_front(o.feet)
                })
                .min_by(|a, b| {
                    (w.feet.distance_squared(a.feet)).total_cmp(&w.feet.distance_squared(b.feet))
                });
            let old = self.heads.get(&w.id).copied();
            // Nothing to look at and nothing turned: no need to ask.
            if old.is_none()
                && directed.is_none()
                && player_near.is_none()
                && speaker_near.is_none()
            {
                continue;
            }
            let can = aware(w.id);
            if can.down {
                continue;
            }
            let mut h = Head {
                seen: true,
                ..old.unwrap_or_default()
            };
            let found = if let Some((eye, _)) = directed {
                Some(Target::Spot(eye))
            } else if player_near.is_some() && can.looks_about && can.sees_player {
                Some(Target::Player)
            } else {
                speaker_near
                    .filter(|_| can.looks_about)
                    .map(|o| Target::Spot(o.head))
            };
            let eye_of = |t: Target| match t {
                Target::Player => player.map(|p| p.eye),
                Target::Spot(at) => Some(at),
            };
            if found.is_some() {
                h.at = found;
                h.held = s.hold;
            } else {
                h.held -= dt;
                let still = (h.at.and_then(eye_of)).is_some_and(in_front);
                let may =
                    can.looks_about && (can.sees_player || !matches!(h.at, Some(Target::Player)));
                if h.held <= 0.0 || !still || !may {
                    h.at = None;
                }
            }
            let wanted = (h.at.and_then(eye_of))
                .map(|eye| head_look(w.head, w.yaw, eye, None))
                .map(|l| (l.yaw, l.pitch))
                .filter(|(y, p)| y.is_finite() && p.is_finite())
                .unwrap_or_default();
            (h.yaw, h.pitch) = s.turn((h.yaw, h.pitch), wanted, dt);
            let [lp, lr, ly] = directed.and_then(|d| d.1).unwrap_or_default();
            if h.at.is_none() && h.yaw == 0.0 && h.pitch == 0.0 {
                // Turned back: the sweep below lets it go.
                continue;
            }
            let look = HeadLook {
                yaw: h.yaw + ly,
                pitch: h.pitch + lp,
                roll: lr,
            };
            scene.set_actor_look(&actor_key(w.id), Some(look));
            self.heads.insert(w.id, h);
        }
        self.heads.retain(|id, h| {
            if !h.seen {
                scene.set_actor_look(&actor_key(*id), None);
            }
            h.seen
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::RecordingScene;

    const DT: f32 = 1.0 / 30.0;
    const ME: GlobalFormId = GlobalFormId::NULL;

    fn person() -> Awareness {
        Awareness {
            down: false,
            looks_about: true,
            sees_player: true,
        }
    }

    /// A person at the origin heading +x.
    fn watcher(id: GlobalFormId, feet: Vec3) -> Watcher {
        Watcher {
            id,
            feet,
            yaw: 0.0,
            head: feet + Vec3::Z * 120.0,
        }
    }

    fn player(x: f32, y: f32) -> Option<PlayerAt> {
        let feet = Vec3::new(x, y, 0.0);
        Some(PlayerAt {
            feet,
            eye: feet + Vec3::Z * 120.0,
        })
    }

    /// `frames` of one person with the player at `p`; the look left.
    fn run(
        heads: &mut HeadTracking,
        scene: &mut RecordingScene,
        p: Option<PlayerAt>,
        can: Awareness,
        frames: usize,
    ) -> Option<HeadLook> {
        let w = [watcher(ME, Vec3::ZERO)];
        for _ in 0..frames {
            heads.begin();
            heads.update(DT, false, p, &w, |_| can, scene);
        }
        scene.looks.get(&actor_key(ME)).copied()
    }

    #[test]
    fn a_person_looks_at_a_near_player_in_front_and_at_no_other() {
        for (p, looks) in [
            (player(200.0, 100.0), true),
            (player(900.0, 0.0), false),
            (player(-200.0, 0.0), false),
        ] {
            let (mut heads, mut scene) = (HeadTracking::default(), RecordingScene::default());
            let look = run(&mut heads, &mut scene, p, person(), 60);
            assert_eq!(look.is_some(), looks, "{p:?}");
            if let Some(l) = look {
                assert!((l.yaw - 0.5f32.atan()).abs() < 1e-3, "{}", l.yaw);
            }
        }
        // Indoors the distance is halved.
        let (mut heads, mut scene) = (HeadTracking::default(), RecordingScene::default());
        let w = [watcher(ME, Vec3::ZERO)];
        heads.update(DT, true, player(300.0, 0.0), &w, |_| person(), &mut scene);
        assert!(scene.looks.is_empty());
    }

    #[test]
    fn a_head_turns_at_its_speed_and_back_again() {
        let (mut heads, mut scene) = (HeadTracking::default(), RecordingScene::default());
        let p = player(100.0, 150.0);
        let mut last = 0.0;
        for _ in 0..60 {
            let l = run(&mut heads, &mut scene, p, person(), 1).expect("turning");
            assert!(l.yaw > last - 1e-6 && l.yaw - last <= 200.0f32.to_radians() * DT + 1e-5);
            last = l.yaw;
        }
        assert!((last - 1.5f32.atan()).abs() < 1e-3, "{last}");
        // Out of reach: held five seconds, then turned back and let go.
        let far = player(600.0, 900.0);
        let l = run(&mut heads, &mut scene, far, person(), 140).expect("held");
        assert!(l.yaw > 0.9, "{}", l.yaw);
        let l = run(&mut heads, &mut scene, far, person(), 12).expect("turning back");
        assert!(l.yaw < last && l.yaw > 0.0, "{}", l.yaw);
        assert_eq!(run(&mut heads, &mut scene, far, person(), 60), None);
    }

    #[test]
    fn asleep_or_gone_lets_go_at_once_and_behind_is_not_held() {
        let (mut heads, mut scene) = (HeadTracking::default(), RecordingScene::default());
        let p = player(200.0, 0.0);
        assert!(run(&mut heads, &mut scene, p, person(), 30).is_some());
        let down = Awareness {
            down: true,
            ..person()
        };
        assert_eq!(run(&mut heads, &mut scene, p, down, 1), None);
        // Gone from the actors: let go.
        assert!(run(&mut heads, &mut scene, player(100.0, 100.0), person(), 30).is_some());
        heads.update(DT, false, p, &[], |_| person(), &mut scene);
        assert!(scene.looks.is_empty());
        // Behind: no hold, only the turn back.
        run(&mut heads, &mut scene, player(100.0, 100.0), person(), 30);
        assert_eq!(
            run(&mut heads, &mut scene, player(-100.0, 100.0), person(), 30),
            None
        );
        // A load drops them all at once.
        run(&mut heads, &mut scene, p, person(), 30);
        heads.clear(&mut scene);
        assert!(scene.looks.is_empty() && heads.heads.is_empty());
    }

    #[test]
    fn speech_comes_first_then_the_player_then_who_speaks() {
        let other = GlobalFormId::new(0, 0x200);
        // The other stands to the left, the player ahead.
        let w = [
            watcher(ME, Vec3::ZERO),
            watcher(other, Vec3::new(100.0, 100.0, 0.0)),
        ];
        let yaw = |scene: &RecordingScene| scene.looks.get(&actor_key(ME)).map(|l| l.yaw);
        let step = |heads: &mut HeadTracking, p, can: Awareness, directed: Option<Vec3>| {
            let mut scene = RecordingScene::default();
            for _ in 0..60 {
                heads.begin();
                heads.speaks(other);
                if let Some(eye) = directed {
                    heads.direct(ME, eye, Some([0.0, 0.0, 0.1]));
                }
                heads.update(DT, false, p, &w, |_| can, &mut scene);
            }
            yaw(&scene)
        };
        let right = Vec3::new(100.0, -100.0, 120.0);
        let mut heads = HeadTracking::default();
        let ahead = player(200.0, 0.0);
        let l = step(&mut heads, ahead, person(), Some(right)).expect("line");
        assert!(
            (l - (0.1 - std::f32::consts::FRAC_PI_4)).abs() < 1e-3,
            "{l}"
        );
        let l = step(&mut heads, ahead, person(), None).expect("player");
        assert!(l.abs() < 1e-3, "{l}");
        let l = step(&mut heads, None, person(), None).expect("speaker");
        assert!((l - std::f32::consts::FRAC_PI_4).abs() < 1e-3, "{l}");
        // A sneaking player it has not detected is not looked at.
        let blind = Awareness {
            sees_player: false,
            ..person()
        };
        let l = step(&mut heads, ahead, blind, None).expect("speaker");
        assert!(l > 0.7, "{l}");
        // A creature only looks where its own line has it.
        let beast = Awareness::default();
        let mut heads = HeadTracking::default();
        assert_eq!(step(&mut heads, ahead, beast, None), None);
        assert!(step(&mut heads, ahead, beast, Some(right)).is_some());
    }

    #[test]
    fn hostile_settings_and_places_break_nothing() {
        for bad in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e30] {
            let s = Settings::from(|_| Some(bad));
            assert!(
                s.speed_min > 0.0 && s.speed_max > 0.0 && s.hold >= 0.0,
                "{s:?}"
            );
            let mut heads = HeadTracking::new(s);
            let mut scene = RecordingScene::default();
            let w = [
                watcher(ME, Vec3::ZERO),
                Watcher {
                    head: Vec3::splat(bad),
                    ..watcher(GlobalFormId::new(0, 2), Vec3::splat(bad))
                },
            ];
            for dt in [DT, f32::NAN, -1.0, 1e30] {
                heads.update(dt, true, player(1.0, 1.0), &w, |_| person(), &mut scene);
                heads.update(dt, false, player(bad, bad), &w, |_| person(), &mut scene);
            }
            assert!(
                scene
                    .looks
                    .values()
                    .all(|l| l.yaw.is_finite() && l.pitch.is_finite()),
                "{bad}"
            );
        }
    }
}
