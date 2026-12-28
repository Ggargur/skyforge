//! The skills menu's 3D sky: the constellations the game draws behind the
//! `statsmenu.swf` movie, with the camera that turns between them and the
//! perk tree's stars and lines.
//!
//! # What the data holds
//!
//! `Interface\INTPerkSkydome.nif` is the whole sky of the menu: nested
//! star and nebula domes around the origin (`StarsBackground` out to
//! 4000 units, `Panarama` at 3000, down to `StarsNear06` at 86), and the
//! eighteen constellation images (`cImage00` to `cImage17`, quads of
//! `INTConstellationImages.dds` standing on a ring of radius 92). The
//! file also holds eighteen `Point00` to `Point17` nodes: the ring's
//! slots, 99.34 units from the centre, 20 degrees apart, clockwise from
//! +Y (`TODO(unverified)`: the node names are the data; that the game
//! points its camera from the centre at them is not).
//! `Interface\INTPerkStars01.nif` is one perk star (a billboard of a
//! flare and two glows) and `Interface\INTPerkLine01.nif` the beam drawn
//! between two stars (a ribbon 56.2 units long, 11 wide, with a
//! `BeamEnd` node at its tip). The game has the tree's stars at the
//! perks' places; the `AVIF` gives their grid cells and offsets
//! ([`sky_records::avif`]).
//!
//! # What this draws
//!
//! The viewer draws the sky in a scene of its own with the world left out
//! ([`sky_render::Renderer::set_world_hidden`]). All eighteen trees stand
//! in it at once, as in UESP's picture of the menu
//! (File:SR-menu-Skills_Menu.jpg), each beyond its skill's `Point` of the
//! ring; only the faced skill's constellation picture is drawn. The camera
//! stands at the ring's centre and looks at the faced `Point`; turning to
//! another skill swings it by the shorter way round, easing out. In a tree
//! it stands before the chosen star.
//!
//! # Where the numbers come from
//!
//! The game settings `fStatsStar{X,Y,Z}Increment` (5, 15, -9),
//! `fStatsStarZInitialOffset` (5), `fStatsStarScale` (0.15),
//! `fStatsLineScale` (0.1175), `fStatsSkillsLookAtZ` (5),
//! `fStatsStarCameraOffsetY` (-8) and `fStatsStarLookAtZ` (1): Creation Kit
//! wiki, "Category:Settings" (<https://ck.uesp.net/wiki/Category:Settings>).
//! How they combine was fitted to 41 stars of UESP's picture: X grows to
//! the left and height grows with Y, whatever the sign of the Z setting,
//! and the field of view is 52.3 degrees high where `fStatsCameraFOV` says
//! 50. `TODO(unverified)`: the view inside a tree (the settings alone, no
//! picture of it was measured), the easing, and which of the star's and the
//! beam's named sequences the game plays for which state.

use glam::{Mat4, Quat, Vec2, Vec3};
use sky_render::FlyCamera;
use sky_render::scene::MAX_EFFECTS;

/// The sky, one perk star and one beam between two stars.
pub const SKY_MODEL: &str = "meshes/interface/intperkskydome.nif";
pub const STAR_MODEL: &str = "meshes/interface/intperkstars01.nif";
pub const LINE_MODEL: &str = "meshes/interface/intperkline01.nif";
/// The models, to load ahead of the first time the menu opens.
pub const MODELS: [&str; 3] = [SKY_MODEL, STAR_MODEL, LINE_MODEL];

/// Slots on the ring (`Point00` to `Point17`).
pub const SLOTS: usize = 18;
/// What a step of the ring turns, degrees (the movie's `SKILL_ANGLE` too).
pub const SLOT_DEGREES: f32 = 20.0;
/// How far the slots are from the centre (the `Point` nodes').
pub const RING_RADIUS: f32 = 99.342_49;
/// The `Point` nodes' height.
const POINT_HEIGHT: f32 = -0.07;
/// The field of view, degrees high (fitted to the picture).
pub const FOV_DEGREES: f32 = 52.3;
/// `fStatsSkillsLookAtZ`: the height over the faced `Point` the camera looks
/// at.
const RING_LOOK: f32 = 5.0;
/// The tree's grid: a column to the side, a row outward and a row up
/// (`fStatsStarXIncrement`, `Y`, `Z`), and how high the first row stands
/// (`fStatsStarZInitialOffset`).
const COLUMN: f32 = 5.0;
const ROW_OUT: f32 = 15.0;
const ROW_UP: f32 = 9.0;
const FIRST_ROW_UP: f32 = 5.0;
/// `fStatsStarCameraOffsetY` and `fStatsStarLookAtZ`: in a tree the camera
/// stands this far before the chosen star and looks this far above it.
const STAR_CAMERA: f32 = 8.0;
const STAR_LOOK: f32 = 1.0;
/// `fStatsStarScale`, `fStatsLineScale` (here the beam's width).
const STAR_SCALE: f32 = 0.15;
const LINE_SCALE: f32 = 0.1175;
/// The beam's length in its model (the `BeamEnd` node's y).
pub const LINE_LENGTH: f32 = 56.201_03;
/// How fast the camera turns and approaches, per second (each frame it
/// covers `1 - exp(-rate * dt)` of what is left).
const TURN_RATE: f32 = 9.0;
const APPROACH_RATE: f32 = 6.0;
/// A grid coordinate is kept within this: a hostile record stays near.
const GRID_LIMIT: f32 = 64.0;

/// The direction a slot is seen in from the centre: the yaw, radians
/// (0 looks along +X; slot 0 is +Y, and the slots go clockwise).
pub fn slot_yaw(slot: usize) -> f32 {
    (90.0 - SLOT_DEGREES * (slot % SLOTS) as f32).to_radians()
}

/// The yaw to turn to for `skill`, its place in
/// [`sky_ui::stats_menu::RING`], which is the slot its constellation
/// stands on.
pub fn skill_yaw(skill: usize) -> f32 {
    slot_yaw(skill.min(SLOTS - 1))
}

/// `to` as a yaw reached from `from` by the shorter way round.
fn shortest(from: f32, to: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    from + (to - from + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// One star of a tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Star {
    /// The `AVIF` node's grid cell plus offset: x to the left as seen from
    /// the ring, y up the tree.
    pub grid: (f32, f32),
    /// Ranks taken and ranks there are.
    pub ranks: (u8, u8),
    /// The next rank may be taken now.
    pub open: bool,
    /// The stars (indices) that lead to this one.
    pub parents: Vec<usize>,
}

/// One skill's tree; the sky takes them in [`sky_ui::stats_menu::RING`]'s
/// order, which is the ring's slots'.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tree {
    /// The greatest grid cell to the side: the tree is centred on half.
    pub columns: u32,
    pub stars: Vec<Star>,
}

/// The tree that is open in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub skill: usize,
    /// The star the camera stands before.
    pub focus: usize,
    /// The star marked.
    pub selected: usize,
}

/// One model the sky draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The effect's id in the sky's scene.
    pub id: u64,
    pub model: &'static str,
    pub transform: Mat4,
    /// The model's sequence played.
    pub sequence: Option<&'static str>,
    /// Shapes of the model not drawn, by name.
    pub hidden: Vec<String>,
}

/// What a frame of the sky draws: the camera, the dome and the trees'
/// stars and beams. The two are drawn from scenes of their own, the trees
/// over the dome: the blended domes would sort nearer than the stars.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub camera: FlyCamera,
    pub dome: Vec<Placed>,
    pub tree: Vec<Placed>,
}

/// The sky's effect ids: the dome, then the stars, then the beams.
pub const SKY_ID: u64 = 0xC5 << 56;
const STAR_ID: u64 = SKY_ID | 1 << 32;
const LINE_ID: u64 = SKY_ID | 2 << 32;
/// Stars drawn of one tree at most, as many as the menu names.
pub const MAX_TREE_STARS: usize = 64;
/// Beams into one star drawn at most.
const MAX_BEAMS: usize = 8;

/// The camera of the skills menu, turning between the skills.
#[derive(Debug, Clone, PartialEq)]
pub struct Constellation {
    yaw: f32,
    yaw_to: f32,
    pitch: f32,
    pitch_to: f32,
    position: Vec3,
    position_to: Vec3,
}

impl Default for Constellation {
    fn default() -> Constellation {
        Constellation::new()
    }
}

/// How far up the camera looks from the centre of the ring.
fn ring_pitch() -> f32 {
    RING_LOOK.atan2(RING_RADIUS)
}

impl Constellation {
    pub fn new() -> Constellation {
        let yaw = skill_yaw(0);
        Constellation {
            yaw,
            yaw_to: yaw,
            pitch: ring_pitch(),
            pitch_to: ring_pitch(),
            position: Vec3::ZERO,
            position_to: Vec3::ZERO,
        }
    }

    /// The menu opens on `skill`: the camera is there at once.
    pub fn open(&mut self, skill: usize) {
        *self = Constellation::new();
        self.yaw = skill_yaw(skill);
        self.yaw_to = self.yaw;
    }

    /// Turns to `skill`.
    pub fn face(&mut self, skill: usize) {
        self.yaw_to = shortest(self.yaw, skill_yaw(skill));
    }

    /// Goes before `star` (a tree is shown, this one chosen) or, with
    /// `None`, back to the ring's centre.
    pub fn aim(&mut self, star: Option<Vec3>) {
        let out = Vec3::new(self.yaw_to.cos(), self.yaw_to.sin(), 0.0);
        (self.position_to, self.pitch_to) = match star {
            Some(s) if s.is_finite() => (s - out * STAR_CAMERA, STAR_LOOK.atan2(STAR_CAMERA)),
            _ => (Vec3::ZERO, ring_pitch()),
        };
    }

    /// Whether the camera still moves.
    pub fn moving(&self) -> bool {
        self.yaw != self.yaw_to || self.pitch != self.pitch_to || self.position != self.position_to
    }

    /// Moves the camera for `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let part = |rate: f32| 1.0 - (-rate * dt).exp();
        let ease = |cur: f32, to: f32, rate: f32| {
            let next = cur + (to - cur) * part(rate);
            if (to - next).abs() < 1e-4 { to } else { next }
        };
        self.yaw = ease(self.yaw, self.yaw_to, TURN_RATE);
        self.pitch = ease(self.pitch, self.pitch_to, APPROACH_RATE);
        let next = self.position.lerp(self.position_to, part(APPROACH_RATE));
        self.position = if next.distance(self.position_to) < 1e-3 {
            self.position_to
        } else {
            next
        };
    }

    /// The camera now.
    pub fn camera(&self) -> FlyCamera {
        FlyCamera {
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
            roll: 0.0,
            speed: 0.0,
            fov_y: FOV_DEGREES.to_radians(),
            near: 1.0,
        }
    }

    /// Where each star of `trees` shows in a window `aspect` wide: a share
    /// of its width and height, `None` for one out of it.
    pub fn places(&self, aspect: f32, trees: &[Tree]) -> Vec<Vec<Option<(f32, f32)>>> {
        let view = self.camera().view_projection(aspect.max(1e-3));
        let place = |p: Vec3| {
            let c = view * p.extend(1.0);
            let at = Vec2::new(0.5 + c.x / c.w / 2.0, 0.5 - c.y / c.w / 2.0);
            (c.w > 1.0 && (0.0..=1.0).contains(&at.x) && (0.0..=1.0).contains(&at.y))
                .then_some((at.x, at.y))
        };
        trees
            .iter()
            .take(SLOTS)
            .enumerate()
            .map(|(slot, t)| {
                let stars = t.stars.iter().take(MAX_TREE_STARS);
                stars
                    .map(|s| place(star_position(slot, t.columns, s.grid)))
                    .collect()
            })
            .collect()
    }

    /// What the sky draws now: the dome with the faced skill's picture,
    /// and every tree's stars and the beams between them. A scene plays
    /// [`MAX_EFFECTS`] at most; the game's trees need 352, but a mod's may
    /// need more: then the trees farthest round the ring are left out.
    pub fn frame(&self, skill: usize, trees: &[Tree], shown: Option<Shown>) -> Frame {
        let dome = vec![Placed {
            id: SKY_ID,
            model: SKY_MODEL,
            transform: Mat4::IDENTITY,
            sequence: None,
            hidden: (0..SLOTS)
                .filter(|&n| n != skill)
                .map(|n| format!("cImage{n:02}"))
                .collect(),
        }];
        let mut models = Vec::new();
        let mut near_first: Vec<_> = trees.iter().take(SLOTS).enumerate().collect();
        near_first.sort_by_key(|&(slot, _)| {
            let steps = slot.abs_diff(skill % SLOTS);
            steps.min(SLOTS - steps)
        });
        for (slot, tree) in near_first {
            let stars = &tree.stars[..tree.stars.len().min(MAX_TREE_STARS)];
            let at: Vec<Vec3> = stars
                .iter()
                .map(|s| star_position(slot, tree.columns, s.grid))
                .collect();
            let base = (slot * MAX_TREE_STARS) as u64;
            // The stars first: too many models cost beams before stars.
            for (i, s) in stars.iter().enumerate() {
                let chosen = shown.is_some_and(|v| v.skill == slot && v.selected == i);
                models.push(Placed {
                    id: STAR_ID + base + i as u64,
                    model: STAR_MODEL,
                    transform: Mat4::from_translation(at[i])
                        * Mat4::from_scale(Vec3::splat(STAR_SCALE)),
                    sequence: Some(star_sequence(s, chosen)),
                    hidden: Vec::new(),
                });
            }
            for (i, s) in stars.iter().enumerate() {
                for (k, &parent) in s.parents.iter().take(MAX_BEAMS).enumerate() {
                    let Some(&from) = at.get(parent) else {
                        continue;
                    };
                    // Bright between two taken perks, as in the picture.
                    let lit = s.ranks.0 > 0 && stars[parent].ranks.0 > 0;
                    models.push(Placed {
                        id: LINE_ID + (base + i as u64) * MAX_BEAMS as u64 + k as u64,
                        model: LINE_MODEL,
                        transform: beam(from, at[i]),
                        sequence: Some(if lit { "Unlocked" } else { "Locked" }),
                        hidden: Vec::new(),
                    });
                }
            }
        }
        models.truncate(MAX_EFFECTS);
        Frame {
            camera: self.camera(),
            dome,
            tree: models,
        }
    }
}

/// The star model's sequence for a star.
fn star_sequence(s: &Star, selected: bool) -> &'static str {
    if selected {
        "Selected"
    } else if s.ranks.0 > 0 {
        "Owned"
    } else if s.open {
        "Unlocked"
    } else {
        "Locked"
    }
}

/// Where the star of grid place `grid` stands in the tree of the ring's
/// `slot`, `columns` wide: beyond the slot's `Point`, a column to the
/// viewer's left per step of x, a row farther and higher per step of y.
pub fn star_position(slot: usize, columns: u32, grid: (f32, f32)) -> Vec3 {
    let finite = |v: f32| {
        if v.is_finite() {
            v.clamp(-GRID_LIMIT, GRID_LIMIT)
        } else {
            0.0
        }
    };
    let (x, y) = (finite(grid.0), finite(grid.1));
    let half = (columns as f32).min(GRID_LIMIT) / 2.0;
    let yaw = slot_yaw(slot);
    let out = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let right = out.cross(Vec3::Z);
    out * (RING_RADIUS + ROW_OUT * y) - right * (COLUMN * (x - half))
        + Vec3::Z * (POINT_HEIGHT + FIRST_ROW_UP + ROW_UP * y)
}

/// The beam from `a` to `b`: its model's origin on `a` and its `BeamEnd`
/// (0, [`LINE_LENGTH`], 0) on `b`.
pub fn beam(a: Vec3, b: Vec3) -> Mat4 {
    let along = b - a;
    let length = along.length().max(1e-4);
    let turn = Quat::from_rotation_arc(Vec3::Y, along.try_normalize().unwrap_or(Vec3::Y));
    let scale = Vec3::new(LINE_SCALE, length / LINE_LENGTH, LINE_SCALE);
    Mat4::from_scale_rotation_translation(scale, turn, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn star(grid: (f32, f32), parents: Vec<usize>) -> Star {
        Star {
            grid,
            ranks: (0, 1),
            open: false,
            parents,
        }
    }

    fn tree(stars: Vec<Star>) -> Vec<Tree> {
        vec![Tree { columns: 4, stars }; SLOTS]
    }

    #[test]
    fn every_step_right_turns_the_camera_one_slot_and_left_undoes_it() {
        assert_eq!(sky_ui::stats_menu::RING.len(), SLOTS);
        let step = SLOT_DEGREES.to_radians();
        let turned = |from: usize, to: usize| {
            let mut c = Constellation::new();
            c.open(from);
            let before = c.camera();
            c.face(to);
            c.update(10.0);
            let after = c.camera();
            // To the right of where it looked, when the yaw falls.
            let right = after.forward().dot(before.right()) > 0.0;
            (after.yaw - before.yaw, right)
        };
        for skill in 0..SLOTS {
            let next = (skill + 1) % SLOTS;
            let (turn, right) = turned(skill, next);
            assert!((turn + step).abs() < 1e-3 && right, "{skill}: {turn}");
            let (turn, right) = turned(next, skill);
            assert!((turn - step).abs() < 1e-3 && !right, "{next}: {turn}");
        }
    }

    #[test]
    fn the_slots_go_clockwise_from_north_in_twenty_degree_steps() {
        let dir = |slot| Vec3::new(slot_yaw(slot).cos(), slot_yaw(slot).sin(), 0.0);
        assert!((dir(0) - Vec3::Y).length() < 1e-5);
        // Slot 1 is `Point01` (33.98, 93.35) of the sky model: 70 degrees.
        let p = dir(1) * RING_RADIUS;
        assert!(
            (p.x - 33.977).abs() < 0.01 && (p.y - 93.351).abs() < 0.01,
            "{p}"
        );
        // Slot 5 is `Point05` (97.83, -17.25).
        let p = dir(5) * RING_RADIUS;
        assert!(
            (p.x - 97.833).abs() < 0.01 && (p.y + 17.251).abs() < 0.01,
            "{p}"
        );
        assert!((dir(18 % SLOTS) - dir(0)).length() < 1e-5);
    }

    #[test]
    fn the_camera_turns_the_shorter_way_round() {
        // Slot 17 is 340 degrees clockwise of slot 0: 20 the other way.
        let mut c = Constellation::new();
        c.open(17);
        c.face(0);
        let turn = (c.yaw_to - c.yaw).to_degrees();
        assert!((turn + 20.0).abs() < 1e-3, "{turn}");
        // And the long way never exceeds half a circle.
        for from in 0..18 {
            for to in 0..18 {
                let mut c = Constellation::new();
                c.open(from);
                c.face(to);
                assert!((c.yaw_to - c.yaw).abs() <= std::f32::consts::PI + 1e-4);
            }
        }
    }

    #[test]
    fn the_camera_eases_to_its_skill_and_stops_there() {
        let mut c = Constellation::new();
        c.open(0);
        c.face(1);
        assert!(c.moving());
        let first = c.yaw;
        c.update(1.0 / 60.0);
        assert!(c.yaw != first && c.yaw != c.yaw_to, "moves, not at once");
        for _ in 0..120 {
            c.update(1.0 / 60.0);
        }
        assert!(!c.moving());
        assert_eq!(c.yaw, c.yaw_to);
        let off = (c.yaw - skill_yaw(1)).rem_euclid(std::f32::consts::TAU);
        assert!(off < 1e-4 || std::f32::consts::TAU - off < 1e-4, "{off}");
        // A hostile frame time changes nothing.
        let at = c.yaw;
        c.update(f32::NAN);
        c.update(-5.0);
        assert_eq!(c.yaw, at);
    }

    #[test]
    fn in_a_tree_the_camera_stands_before_the_chosen_star() {
        let mut c = Constellation::new();
        c.open(3);
        let at = star_position(3, 4, (1.0, 2.0));
        c.aim(Some(at));
        for _ in 0..240 {
            c.update(1.0 / 60.0);
        }
        assert!(!c.moving());
        let camera = c.camera();
        let out = Vec3::new(skill_yaw(3).cos(), skill_yaw(3).sin(), 0.0);
        assert!((camera.position - (at - out * STAR_CAMERA)).length() < 1e-2);
        let look = (at + Vec3::Z * STAR_LOOK - camera.position).normalize();
        assert!(camera.forward().dot(look) > 0.999_99);
        c.aim(None);
        for _ in 0..240 {
            c.update(1.0 / 60.0);
        }
        assert!(c.camera().position.length() < 1e-2);
        // No star to stand before is the ring's centre.
        c.aim(Some(Vec3::NAN));
        assert!(!c.moving());
    }

    #[test]
    fn a_tree_grows_up_and_away_with_its_x_to_the_left() {
        let mut c = Constellation::new();
        c.open(0);
        let places = c.places(
            16.0 / 9.0,
            &tree(vec![
                star((2.0, 0.0), vec![]),
                star((3.0, 0.0), vec![0]),
                star((2.0, 3.0), vec![0]),
            ]),
        );
        let [a, b, up] = [0, 1, 2].map(|i| places[0][i].unwrap());
        assert!((a.0 - 0.5).abs() < 1e-4, "half of 4 columns is the middle");
        assert!(b.0 < a.0 && up.1 < a.1, "{a:?} {b:?} {up:?}");
        // The tree behind the camera shows nowhere.
        assert!(places[9].iter().all(Option::is_none));
    }

    #[test]
    fn a_beam_runs_from_one_star_to_the_other() {
        let (a, b) = (Vec3::new(3.0, 50.0, 12.0), Vec3::new(-8.0, 44.0, 20.0));
        let m = beam(a, b);
        assert!((m.transform_point3(Vec3::ZERO) - a).length() < 1e-3);
        let end = m.transform_point3(Vec3::new(0.0, LINE_LENGTH, 0.0));
        assert!((end - b).length() < 1e-3, "{end}");
        // Two stars on one spot do not break the matrix.
        assert!(beam(a, a).is_finite());
    }

    #[test]
    fn every_tree_is_drawn_and_only_the_faced_picture() {
        let c = Constellation::new();
        let mut taken = star((2.0, 0.0), vec![]);
        taken.ranks.0 = 1;
        let mut open = star((1.0, 1.0), vec![0]);
        open.open = true;
        let mut far = star((3.0, 1.0), vec![0]);
        far.ranks.0 = 1;
        let trees = tree(vec![taken, open, far]);
        let f = c.frame(5, &trees, None);
        assert_eq!(f.dome.len(), 1);
        assert_eq!(f.dome[0].hidden.len(), SLOTS - 1);
        assert!(!f.dome[0].hidden.contains(&"cImage05".to_string()));
        let of = |m: &str| -> Vec<_> {
            let placed = f.tree.iter().filter(|p| p.model == m);
            placed.map(|p| p.sequence.unwrap()).collect()
        };
        assert_eq!(of(STAR_MODEL).len(), 3 * SLOTS);
        assert_eq!(&of(STAR_MODEL)[..3], ["Owned", "Unlocked", "Owned"]);
        assert_eq!(&of(LINE_MODEL)[..2], ["Locked", "Unlocked"]);
        // The chosen star of the open tree alone plays its own sequence.
        let shown = Shown {
            skill: 1,
            focus: 0,
            selected: 1,
        };
        let f = c.frame(1, &trees, Some(shown));
        let marked: Vec<_> = f
            .tree
            .iter()
            .filter(|p| p.sequence == Some("Selected"))
            .map(|p| p.id)
            .collect();
        assert_eq!(marked, [STAR_ID + MAX_TREE_STARS as u64 + 1]);
        // Every effect has its own id.
        let mut ids: Vec<_> = f.dome.iter().chain(&f.tree).map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), f.dome.len() + f.tree.len());
    }

    #[test]
    fn a_modded_skys_far_trees_give_way_to_the_faced_one() {
        let c = Constellation::new();
        // Thirty perks a skill, each with a beam or two: more than a scene
        // draws. The faced tree is whole wherever it is on the ring.
        let one: Vec<Star> = (0..30)
            .map(|i| star((i as f32, 1.0), vec![i / 2, i / 3]))
            .collect();
        for skill in 0..SLOTS {
            let f = c.frame(skill, &tree(one.clone()), None);
            assert!(f.tree.len() <= MAX_EFFECTS, "{}", f.tree.len());
            let stars = |slot: usize| {
                let first = STAR_ID + (slot * MAX_TREE_STARS) as u64;
                let ids = first..first + MAX_TREE_STARS as u64;
                f.tree.iter().filter(|p| ids.contains(&p.id)).count()
            };
            for near in [skill, (skill + 1) % SLOTS, (skill + SLOTS - 1) % SLOTS] {
                assert_eq!(stars(near), 30, "slot {near} from {skill}");
            }
        }
        // One tree with too many beams keeps every star.
        let full = vec![star((1.0, 1.0), (0..MAX_BEAMS).collect()); MAX_TREE_STARS];
        let f = c.frame(17, &tree(full), None);
        let stars = f.tree.iter().filter(|p| p.model == STAR_MODEL).count();
        assert_eq!((stars, f.tree.len()), (MAX_TREE_STARS, MAX_EFFECTS));
    }

    #[test]
    fn a_hostile_tree_is_bounded() {
        let c = Constellation::new();
        let bad = star((f32::NAN, 1.0e30), vec![999, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        let trees = vec![
            Tree {
                columns: u32::MAX,
                stars: vec![bad; MAX_TREE_STARS + 50],
            };
            SLOTS + 3
        ];
        let f = c.frame(99, &trees, None);
        assert_eq!(f.tree.len(), MAX_EFFECTS);
        assert!(f.tree.iter().all(|p| p.transform.is_finite()));
        let mut ids: Vec<_> = f.tree.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), f.tree.len());
        assert_eq!(c.places(0.0, &trees).len(), SLOTS);
    }
}
