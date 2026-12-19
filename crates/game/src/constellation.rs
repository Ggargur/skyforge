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
//! ([`sky_render::Renderer::set_world_hidden`]). The camera stands in the
//! middle of the ring and looks out at the faced skill's slot; turning to
//! another skill swings it by the shorter way round, easing out. In a tree
//! the camera moves a little toward the constellation, and the tree's
//! stars hang in front of it, at the places the menu's perk names are put
//! (so the movie's names sit on their stars). `TODO(unverified)`: the
//! camera's height, field of view, approach and easing, the stars' size
//! and depth and how a taken or open perk differs from a locked one
//! (here: the star's size, as the model has no colour to set) are this
//! implementation's, not read from the game.

use glam::{Mat4, Quat, Vec3};
use sky_render::FlyCamera;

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
/// The height of the eye, in the middle of the constellation images'
/// 2 to 30 units above the ring's plane.
const EYE_HEIGHT: f32 = 15.0;
/// How far the camera goes toward the constellation in a tree.
const APPROACH: f32 = 30.0;
/// The field of view, degrees.
const FOV_DEGREES: f32 = 50.0;
/// How far in front of the camera the tree's stars hang.
const STAR_DEPTH: f32 = 40.0;
/// A star's size in the model's units at scale 1 (the flare is 11.5
/// wide, its glow 23).
const STAR_SCALE: f32 = 0.2;
/// The beam's length in its model (the `BeamEnd` node's y), and its width
/// (its quad's 11) as a factor of the scale a beam is drawn at.
pub const LINE_LENGTH: f32 = 56.201_03;
const LINE_SCALE: f32 = 0.2;
/// How fast the camera turns and approaches, per second (each frame it
/// covers `1 - exp(-rate * dt)` of what is left).
const TURN_RATE: f32 = 9.0;
const APPROACH_RATE: f32 = 6.0;

/// The ring slot each skill's constellation image stands on, by the
/// skill's place in [`sky_ui::stats_menu::RING`]. `TODO(unverified)`: read
/// off the images (`cImage01`'s axe is Two-Handed, `cImage03`'s round
/// shield Block, `cImage06`'s bow Archery, `cImage10`'s hand Pickpocket,
/// `cImage11`'s two faces Speech, `cImage15`'s flames Destruction), which
/// stand in the three schools' runs of six (warriors from slot 1, thieves
/// from 7, mages from 13): the rest follow from the schools.
pub const SLOT_OF: [usize; 18] = [
    17, // alteration
    14, // conjuration
    15, // destruction
    13, // illusion
    16, // restoration
    0,  // enchanting
    7,  // light armor
    10, // pickpocket
    9,  // lockpicking
    8,  // sneak
    12, // alchemy
    11, // speechcraft
    4,  // one-handed
    1,  // two-handed
    6,  // archery
    3,  // block
    5,  // smithing
    2,  // heavy armor
];

/// The direction a slot is seen in from the centre: the yaw, radians
/// (0 looks along +X; slot 0 is +Y, and the slots go clockwise).
pub fn slot_yaw(slot: usize) -> f32 {
    (90.0 - SLOT_DEGREES * (slot % SLOTS) as f32).to_radians()
}

/// The yaw to turn to for `skill` (its place in the ring).
pub fn skill_yaw(skill: usize) -> f32 {
    slot_yaw(SLOT_OF[skill.min(SLOT_OF.len() - 1)])
}

/// `to` as a yaw reached from `from` by the shorter way round.
fn shortest(from: f32, to: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    from + (to - from + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// One star of the tree shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Star {
    /// Where the menu puts the perk's name: across the window, 0 to 1,
    /// y down.
    pub at: (f32, f32),
    /// Ranks taken and ranks there are.
    pub ranks: (u8, u8),
    /// The next rank may be taken now.
    pub open: bool,
    pub selected: bool,
    /// The stars (indices) that lead to this one.
    pub parents: Vec<usize>,
}

/// One model the sky draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The effect's id in the sky's scene.
    pub id: u64,
    pub model: &'static str,
    pub transform: Mat4,
}

/// What a frame of the sky draws: the camera, the dome and the tree's
/// stars and beams. The two are drawn from scenes of their own, the tree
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
/// Stars (and beams) drawn at most; the trees have up to a few dozen.
pub const MAX_STARS: usize = 128;

/// The camera of the skills menu, turning between the skills.
#[derive(Debug, Clone, PartialEq)]
pub struct Constellation {
    yaw: f32,
    target: f32,
    /// 0 in the ring's overview, 1 in a tree.
    approach: f32,
    approach_to: f32,
}

impl Default for Constellation {
    fn default() -> Constellation {
        Constellation::new()
    }
}

impl Constellation {
    pub fn new() -> Constellation {
        let yaw = skill_yaw(0);
        Constellation {
            yaw,
            target: yaw,
            approach: 0.0,
            approach_to: 0.0,
        }
    }

    /// The menu opens on `skill`: the camera is there at once.
    pub fn open(&mut self, skill: usize) {
        self.yaw = skill_yaw(skill);
        self.target = self.yaw;
        self.approach = 0.0;
        self.approach_to = 0.0;
    }

    /// Turns to `skill`.
    pub fn face(&mut self, skill: usize) {
        self.target = shortest(self.yaw, skill_yaw(skill));
    }

    /// Goes toward the constellation (a tree is shown) or back.
    pub fn set_in_tree(&mut self, in_tree: bool) {
        self.approach_to = if in_tree { 1.0 } else { 0.0 };
    }

    /// Whether the camera still moves.
    pub fn moving(&self) -> bool {
        self.yaw != self.target || self.approach != self.approach_to
    }

    /// Moves the camera for `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let ease = |cur: f32, to: f32, rate: f32| {
            let next = cur + (to - cur) * (1.0 - (-rate * dt).exp());
            if (to - next).abs() < 1e-4 { to } else { next }
        };
        self.yaw = ease(self.yaw, self.target, TURN_RATE);
        self.approach = ease(self.approach, self.approach_to, APPROACH_RATE);
    }

    /// The camera now.
    pub fn camera(&self) -> FlyCamera {
        let (sin, cos) = self.yaw.sin_cos();
        let ahead = Vec3::new(cos, sin, 0.0);
        FlyCamera {
            position: Vec3::new(0.0, 0.0, EYE_HEIGHT) + ahead * APPROACH * self.approach,
            yaw: self.yaw,
            pitch: 0.0,
            speed: 0.0,
            fov_y: FOV_DEGREES.to_radians(),
            near: 1.0,
        }
    }

    /// What the sky draws now: the dome and, with a tree, its stars and
    /// the beams between them. `aspect` is the window's.
    pub fn frame(&self, aspect: f32, tree: Option<&[Star]>) -> Frame {
        let camera = self.camera();
        let dome = vec![Placed {
            id: SKY_ID,
            model: SKY_MODEL,
            transform: Mat4::IDENTITY,
        }];
        let mut models = Vec::new();
        if let Some(stars) = tree {
            let stars = &stars[..stars.len().min(MAX_STARS)];
            let at: Vec<Vec3> = stars
                .iter()
                .map(|s| star_position(&camera, aspect, s.at))
                .collect();
            for (i, s) in stars.iter().enumerate() {
                // At most 8 beams come into a star: one id each.
                for (k, &parent) in s.parents.iter().take(8).enumerate() {
                    let Some(from) = at.get(parent) else {
                        continue;
                    };
                    let lit = stars[parent].ranks.0 > 0;
                    models.push(Placed {
                        id: LINE_ID + (i * 8 + k) as u64,
                        model: LINE_MODEL,
                        transform: beam(*from, at[i], lit),
                    });
                }
                models.push(Placed {
                    id: STAR_ID + i as u64,
                    model: STAR_MODEL,
                    transform: Mat4::from_translation(at[i])
                        * Mat4::from_scale(Vec3::splat(STAR_SCALE * star_size(s))),
                });
            }
        }
        Frame {
            camera,
            dome,
            tree: models,
        }
    }
}

/// How big a star is drawn, against the rest: a taken perk is full, an
/// open one smaller, a locked one smaller still, and the selected one is
/// half again.
pub fn star_size(s: &Star) -> f32 {
    let base = if s.ranks.0 > 0 {
        1.0
    } else if s.open {
        0.8
    } else {
        0.55
    };
    if s.selected { base * 1.5 } else { base }
}

/// The point `STAR_DEPTH` in front of `camera` that shows at `at` (0 to
/// 1 across the window, y down).
pub fn star_position(camera: &FlyCamera, aspect: f32, at: (f32, f32)) -> Vec3 {
    let half_height = STAR_DEPTH * (camera.fov_y / 2.0).tan();
    let (x, y) = (at.0 * 2.0 - 1.0, 1.0 - at.1 * 2.0);
    let forward = camera.forward();
    let right = camera.right();
    let up = right.cross(forward);
    camera.position
        + forward * STAR_DEPTH
        + right * (x * half_height * aspect.max(1e-3))
        + up * (y * half_height)
}

/// The beam from `a` to `b`: its model's origin on `a` and its `BeamEnd`
/// (0, [`LINE_LENGTH`], 0) on `b`. A lit beam (one leaving a perk that is
/// taken) is wider.
pub fn beam(a: Vec3, b: Vec3, lit: bool) -> Mat4 {
    let along = b - a;
    let length = along.length().max(1e-4);
    let turn = Quat::from_rotation_arc(Vec3::Y, along / length);
    let width = LINE_SCALE * if lit { 1.0 } else { 0.5 };
    Mat4::from_scale_rotation_translation(Vec3::new(width, length / LINE_LENGTH, width), turn, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn star(at: (f32, f32), parents: Vec<usize>) -> Star {
        Star {
            at,
            ranks: (0, 1),
            open: false,
            selected: false,
            parents,
        }
    }

    #[test]
    fn every_skill_has_its_own_slot() {
        let mut slots = SLOT_OF.to_vec();
        slots.sort_unstable();
        assert_eq!(slots, (0..SLOTS).collect::<Vec<_>>());
        assert_eq!(SLOT_OF.len(), sky_ui::stats_menu::RING.len());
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
        c.open(SLOT_OF.iter().position(|&s| s == 17).unwrap());
        c.face(SLOT_OF.iter().position(|&s| s == 0).unwrap());
        let turn = (c.target - c.yaw).to_degrees();
        assert!((turn + 20.0).abs() < 1e-3, "{turn}");
        // And the long way never exceeds half a circle.
        for from in 0..18 {
            for to in 0..18 {
                let mut c = Constellation::new();
                c.open(from);
                c.face(to);
                assert!((c.target - c.yaw).abs() <= std::f32::consts::PI + 1e-4);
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
        assert!(c.yaw != first && c.yaw != c.target, "moves, not at once");
        for _ in 0..120 {
            c.update(1.0 / 60.0);
        }
        assert!(!c.moving());
        assert_eq!(c.yaw, c.target);
        let off = (c.yaw - skill_yaw(1)).rem_euclid(std::f32::consts::TAU);
        assert!(off < 1e-4 || std::f32::consts::TAU - off < 1e-4, "{off}");
        // A hostile frame time changes nothing.
        let at = c.yaw;
        c.update(f32::NAN);
        c.update(-5.0);
        assert_eq!(c.yaw, at);
    }

    #[test]
    fn a_tree_brings_the_camera_toward_the_constellation() {
        let mut c = Constellation::new();
        c.open(3);
        let home = c.camera().position;
        c.set_in_tree(true);
        for _ in 0..120 {
            c.update(1.0 / 60.0);
        }
        let near = c.camera().position;
        let ahead = c.camera().forward();
        assert!(((near - home).length() - APPROACH).abs() < 1e-2);
        assert!((near - home).normalize().dot(ahead) > 0.999);
        c.set_in_tree(false);
        for _ in 0..120 {
            c.update(1.0 / 60.0);
        }
        assert!((c.camera().position - home).length() < 1e-2);
    }

    #[test]
    fn a_star_shows_where_the_menu_puts_its_name() {
        let mut c = Constellation::new();
        c.open(5);
        let camera = c.camera();
        for aspect in [16.0 / 9.0, 4.0 / 3.0, 21.0 / 9.0] {
            for at in [(0.5, 0.5), (0.0, 0.0), (1.0, 1.0), (0.3, 0.62), (0.7, 0.12)] {
                let p = star_position(&camera, aspect, at);
                let clip = camera.view_projection(aspect) * p.extend(1.0);
                let ndc = (clip.x / clip.w, clip.y / clip.w);
                let want = (at.0 * 2.0 - 1.0, 1.0 - at.1 * 2.0);
                assert!(
                    (ndc.0 - want.0).abs() < 1e-4 && (ndc.1 - want.1).abs() < 1e-4,
                    "{at:?} at {aspect}: {ndc:?} wanted {want:?}"
                );
            }
        }
    }

    #[test]
    fn a_beam_runs_from_one_star_to_the_other() {
        let (a, b) = (Vec3::new(3.0, 50.0, 12.0), Vec3::new(-8.0, 44.0, 20.0));
        for lit in [true, false] {
            let m = beam(a, b, lit);
            assert!((m.transform_point3(Vec3::ZERO) - a).length() < 1e-3);
            let end = m.transform_point3(Vec3::new(0.0, LINE_LENGTH, 0.0));
            assert!((end - b).length() < 1e-3, "{end}");
        }
        // Lit is wider than unlit.
        let wide = beam(a, b, true).transform_vector3(Vec3::X).length();
        let thin = beam(a, b, false).transform_vector3(Vec3::X).length();
        assert!(wide > thin);
        // Two stars on one spot do not break the matrix.
        assert!(beam(a, a, false).is_finite());
    }

    #[test]
    fn the_frame_has_the_dome_and_a_star_and_beam_per_perk_and_edge() {
        let c = Constellation::new();
        let sky = c.frame(16.0 / 9.0, None);
        assert_eq!(sky.dome.len(), 1);
        assert_eq!(sky.dome[0].model, SKY_MODEL);
        assert!(sky.tree.is_empty());
        let tree = [
            star((0.5, 0.6), vec![]),
            star((0.4, 0.4), vec![0]),
            star((0.6, 0.4), vec![0, 1]),
        ];
        let f = c.frame(16.0 / 9.0, Some(&tree));
        let count = |m: &str| f.tree.iter().filter(|p| p.model == m).count();
        assert_eq!((count(STAR_MODEL), count(LINE_MODEL)), (3, 3));
        // Every effect has its own id.
        let mut ids: Vec<_> = f.dome.iter().chain(&f.tree).map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), f.dome.len() + f.tree.len());
    }

    #[test]
    fn a_hostile_tree_is_bounded_and_its_edges_stay_inside() {
        let c = Constellation::new();
        // Parents out of range are skipped; too many stars are cut.
        let tree = vec![star((0.5, 0.5), vec![999, 0, 7]); MAX_STARS + 50];
        let f = c.frame(16.0 / 9.0, Some(&tree));
        let stars = f.tree.iter().filter(|p| p.model == STAR_MODEL).count();
        assert_eq!(stars, MAX_STARS);
        // Each star names parents 999 (missing), 0 and 7 (both there):
        // the models are bounded by the cap times its edges.
        assert!(f.tree.len() <= MAX_STARS * 3);
        assert!(f.tree.iter().all(|p| p.transform.is_finite()));
        // A window of no width does not divide by zero.
        let f = c.frame(0.0, Some(&tree[..2]));
        assert!(f.tree.iter().all(|p| p.transform.is_finite()));
    }

    #[test]
    fn the_selected_taken_and_open_stars_are_drawn_bigger() {
        let mut s = star((0.5, 0.5), vec![]);
        let locked = star_size(&s);
        s.open = true;
        let open = star_size(&s);
        s.ranks.0 = 1;
        let taken = star_size(&s);
        assert!(locked < open && open < taken);
        s.selected = true;
        assert!(star_size(&s) > taken);
    }
}
