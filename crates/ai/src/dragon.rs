//! A dragon's fight: what it does in the air and on the ground against
//! its foe, by its combat style's "Flight" tab (`CSTY` `CSFL`).
//!
//! The brain gives the flight order the dragon flies ([`Brain::think`]),
//! or none while it should fight on foot (the game's combat then has it:
//! it walks up to its foe and bites). It cycles through
//!
//! | Mode | Order | Ends |
//! |---|---|---|
//! | circling | [`Order::Circle`] around the foe, [`CIRCLE_HEIGHT`] above it | after [`CIRCLE_TIME`] seconds, when it picks the next |
//! | hovering | [`Order::Hover`] [`HOVER_STANDOFF`] from the foe | `hover time` seconds after it hangs still |
//! | diving | [`Order::FlyTo`] the foe | within [`DIVE_END`] of it |
//! | landing | [`Order::Land`] [`GROUND_STANDOFF`] from the foe | it is down |
//! | on foot | none | `ground attack time` seconds after it landed, or the foe is out of reach |
//!
//! Which comes next, when circling, is picked among the three the style
//! weighs: `hover chance`, `dive bomb chance` and `ground attack chance`
//! (a style whose three are 0 circles for good). A dragon that starts the
//! fight on the ground stays on foot for its ground attack time with the
//! chance `ground attack chance`, else takes off at once.
//!
//! The fields' names and what they are about are the CK wiki's
//! ("CombatStyle", the "Flight" tab); everything below is
//! TODO(unverified): that the three chances are weights of one pick, the
//! times (the records hold 0 to 1, taken here as a share of
//! [`HOVER_TIME`] and [`GROUND_TIME`]), the distances, and that
//! `flying attack chance` (how often it breathes or shouts from the air:
//! the game's combat) and the perch fields (`perch attack chance` and
//! `time`: landing on a perch to fight; no perch is looked for yet) are
//! all that is left of the tab.

use glam::{Vec2, Vec3};
use sky_records::magic::CombatStyleFlight;

use crate::flight::Order;
use crate::rng::Rng;

/// Height of the circle above the foe, units. TODO(unverified).
pub const CIRCLE_HEIGHT: f32 = 1100.0;
/// Radius of the circle, units (a dragon cannot turn tighter than about
/// 1270 at its cruise). TODO(unverified).
pub const CIRCLE_RADIUS: f32 = 2200.0;
/// Seconds of circling between one pick and the next. TODO(unverified).
pub const CIRCLE_TIME: (f32, f32) = (5.0, 10.0);
/// How far from the foe it hovers (plan view), and how high above it.
/// TODO(unverified).
pub const HOVER_STANDOFF: f32 = 1500.0;
pub const HOVER_HEIGHT: f32 = 700.0;
/// Seconds a hover lasts for a `hover time` of 0 and of 1.
pub const HOVER_TIME: (f32, f32) = (2.0, 12.0);
/// The longest it takes to get to a hover place or the foe before it
/// gives it up and circles again, seconds.
pub const MOVE_TIMEOUT: f32 = 15.0;
/// A dive is over this near the foe (plan view), units. TODO(unverified).
pub const DIVE_END: f32 = 700.0;
/// How high above the foe's feet a dive aims, units.
pub const DIVE_AIM: f32 = 120.0;
/// How far from the foe it lands (plan view), units. TODO(unverified).
pub const GROUND_STANDOFF: f32 = 1200.0;
/// Seconds it fights on the ground for a `ground attack time` of 0 and 1.
pub const GROUND_TIME: (f32, f32) = (8.0, 40.0);
/// A foe this far (plan view) from a dragon on the ground is out of its
/// reach: it takes off after it. TODO(unverified).
pub const GROUND_GIVE_UP: f32 = 3500.0;
/// A landing place this far (plan view) from where the foe stands is
/// chosen again.
const RELAND: f32 = 1500.0;

/// What the dragon does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// Circling the foe, for `left` seconds more.
    Circle { left: f32 },
    /// Going to its hover place, then hanging there `left` seconds
    /// (`timer`: the seconds of the trip, then of the hover).
    Hover { hovered: bool, timer: f32 },
    /// Flying at the foe.
    Dive { timer: f32 },
    /// Coming down near the foe.
    Landing { at: Vec3 },
    /// On foot, for `left` seconds more.
    OnFoot { left: f32 },
}

/// What the brain sees of the dragon and its foe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Where the dragon is (its feet), and whether it is off the
    /// ground (taking off, flying, hovering, landing).
    pub me: Vec3,
    pub airborne: bool,
    /// It hangs in the air (the flier's hover).
    pub hovering: bool,
    /// Where the foe stands.
    pub foe: Vec3,
}

/// A dragon's fight.
#[derive(Debug, Clone, PartialEq)]
pub struct Brain {
    style: CombatStyleFlight,
    mode: Mode,
    /// The way it circles, for the whole fight.
    clockwise: bool,
    rng: Rng,
}

fn share(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn lerp((a, b): (f32, f32), t: f32) -> f32 {
    a + (b - a) * share(t)
}

impl Brain {
    /// A dragon that has just met its foe: in the air it circles; on the
    /// ground it fights on foot with the chance of `ground attack
    /// chance`, else takes off.
    pub fn new(style: CombatStyleFlight, seed: u64, airborne: bool) -> Brain {
        let mut rng = Rng::new(seed ^ 0x00d7_a60b);
        let clockwise = rng.unit() < 0.5;
        let mode = if !airborne && rng.unit() < share(style.ground_attack_chance) {
            Mode::OnFoot {
                left: lerp(GROUND_TIME, style.ground_attack_time),
            }
        } else {
            Mode::Circle {
                left: rng.range(CIRCLE_TIME.0, CIRCLE_TIME.1),
            }
        };
        Brain {
            style,
            mode,
            clockwise,
            rng,
        }
    }

    /// Whether it was made for `style`: one that changed (another
    /// package's) starts the fight over.
    pub fn fights_by(&self, style: &CombatStyleFlight) -> bool {
        // By bits: a record may hold no number, which equals nothing, and
        // the fight would start over every frame.
        let bits = |s: &CombatStyleFlight| {
            [
                s.hover_chance,
                s.dive_bomb_chance,
                s.ground_attack_chance,
                s.hover_time,
                s.ground_attack_time,
                s.perch_attack_chance,
                s.perch_attack_time,
                s.flying_attack_chance,
            ]
            .map(f32::to_bits)
        };
        bits(&self.style) == bits(style)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether it is meant to be on the ground (landing or on foot).
    pub fn grounded(&self) -> bool {
        matches!(self.mode, Mode::Landing { .. } | Mode::OnFoot { .. })
    }

    fn circle(&mut self) {
        self.mode = Mode::Circle {
            left: self.rng.range(CIRCLE_TIME.0, CIRCLE_TIME.1),
        };
    }

    /// The next thing it does, picked among what the style weighs.
    fn pick(&mut self, v: &View) {
        let w = [
            share(self.style.hover_chance),
            share(self.style.dive_bomb_chance),
            share(self.style.ground_attack_chance),
        ];
        let total: f32 = w.iter().sum();
        if total <= 0.0 {
            return self.circle();
        }
        let mut roll = self.rng.unit() * total;
        let mut which = 0;
        for (i, x) in w.iter().enumerate() {
            if roll < *x {
                which = i;
                break;
            }
            roll -= x;
            which = i;
        }
        self.mode = match which {
            0 => Mode::Hover {
                hovered: false,
                timer: 0.0,
            },
            1 => Mode::Dive { timer: 0.0 },
            _ => Mode::Landing {
                at: landing_place(v),
            },
        };
    }

    /// Advances the fight `dt` seconds and gives the order it flies; none
    /// when the dragon is to fight on foot (or is down and waiting to
    /// take off: it flies the order of its next `think` once it is up).
    pub fn think(&mut self, dt: f32, v: &View) -> Option<Order> {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.5)
        } else {
            0.0
        };
        let to_foe = v.foe.truncate() - v.me.truncate();
        let dist = to_foe.length();
        match &mut self.mode {
            Mode::Circle { left } => {
                *left -= dt;
                if *left <= 0.0 {
                    let v = *v;
                    self.pick(&v);
                    return self.think(0.0, &v);
                }
            }
            Mode::Hover { hovered, timer } => {
                // The clock of the hover starts when it hangs still.
                if v.hovering && !*hovered {
                    *hovered = true;
                    *timer = 0.0;
                }
                *timer += dt;
                let limit = if *hovered {
                    lerp(HOVER_TIME, self.style.hover_time)
                } else {
                    MOVE_TIMEOUT
                };
                if *timer >= limit {
                    self.circle();
                    return self.think(0.0, v);
                }
            }
            Mode::Dive { timer } => {
                *timer += dt;
                if dist < DIVE_END || *timer >= MOVE_TIMEOUT {
                    self.circle();
                    return self.think(0.0, v);
                }
            }
            Mode::Landing { at } => {
                if !v.airborne {
                    self.mode = Mode::OnFoot {
                        left: lerp(GROUND_TIME, self.style.ground_attack_time),
                    };
                    return None;
                }
                // The foe moved on: land by it.
                if at.truncate().distance(v.foe.truncate()) > GROUND_STANDOFF + RELAND {
                    *at = landing_place(v);
                }
            }
            Mode::OnFoot { left } => {
                if v.airborne {
                    // Taking off (or still in the air from before).
                    *left = left.min(0.0);
                } else {
                    *left -= dt;
                }
                if *left <= 0.0 || dist > GROUND_GIVE_UP {
                    self.circle();
                    return self.think(0.0, v);
                }
                return None;
            }
        }
        Some(self.order(v))
    }

    /// The order of the mode it is in.
    fn order(&self, v: &View) -> Order {
        let foe = v.foe;
        match self.mode {
            Mode::Circle { .. } | Mode::OnFoot { .. } => Order::Circle {
                centre: foe + Vec3::Z * CIRCLE_HEIGHT,
                radius: CIRCLE_RADIUS,
                clockwise: self.clockwise,
            },
            Mode::Hover { .. } => {
                let away = (v.me.truncate() - foe.truncate()).normalize_or(Vec2::X);
                Order::Hover {
                    at: (foe.truncate() + away * HOVER_STANDOFF).extend(foe.z + HOVER_HEIGHT),
                }
            }
            Mode::Dive { .. } => Order::FlyTo {
                goal: foe + Vec3::Z * DIVE_AIM,
            },
            Mode::Landing { at } => {
                let to = foe.truncate() - at.truncate();
                Order::Land {
                    at,
                    heading: to.y.atan2(to.x),
                }
            }
        }
    }
}

/// Where it lands: [`GROUND_STANDOFF`] from the foe, on the side the
/// dragon comes from, on the foe's level (the flier finds the ground).
fn landing_place(v: &View) -> Vec3 {
    let away = (v.me.truncate() - v.foe.truncate()).normalize_or(Vec2::X);
    (v.foe.truncate() + away * GROUND_STANDOFF).extend(v.foe.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.1;

    fn style(hover: f32, dive: f32, ground: f32) -> CombatStyleFlight {
        CombatStyleFlight {
            hover_chance: hover,
            dive_bomb_chance: dive,
            ground_attack_chance: ground,
            hover_time: 0.0,
            ground_attack_time: 0.0,
            ..CombatStyleFlight::default()
        }
    }

    fn view(me: Vec3, airborne: bool) -> View {
        View {
            me,
            airborne,
            hovering: false,
            foe: Vec3::new(0.0, 0.0, 10.0),
        }
    }

    fn up() -> View {
        view(Vec3::new(3000.0, 0.0, 1500.0), true)
    }

    /// Circles until the brain picks something else.
    fn next_pick(b: &mut Brain) -> Mode {
        for _ in 0..1000 {
            b.think(DT, &up());
            if !matches!(b.mode(), Mode::Circle { .. }) {
                return b.mode();
            }
        }
        b.mode()
    }

    #[test]
    fn a_dragon_in_the_air_circles_its_foe_above_it() {
        let odd = style(f32::NAN, f32::INFINITY, 0.0);
        let made = Brain::new(odd, 1, true);
        assert!(made.fights_by(&odd), "a style with no number is still it");
        assert!(!made.fights_by(&CombatStyleFlight::default()));
        let mut b = Brain::new(CombatStyleFlight::default(), 1, true);
        match b.think(DT, &up()) {
            Some(Order::Circle { centre, radius, .. }) => {
                assert_eq!(centre, Vec3::new(0.0, 0.0, 10.0 + CIRCLE_HEIGHT));
                assert_eq!(radius, CIRCLE_RADIUS);
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn the_style_weighs_what_comes_next() {
        for seed in 0..20 {
            let only = |h, d, g| {
                let mut b = Brain::new(style(h, d, g), seed, true);
                next_pick(&mut b)
            };
            assert!(matches!(only(1.0, 0.0, 0.0), Mode::Hover { .. }));
            assert!(matches!(only(0.0, 0.3, 0.0), Mode::Dive { .. }));
            assert!(matches!(only(0.0, 0.0, 0.5), Mode::Landing { .. }));
        }
        // A style that wants none circles for good.
        let mut b = Brain::new(style(0.0, 0.0, 0.0), 3, true);
        for _ in 0..5000 {
            assert!(b.think(DT, &up()).is_some());
        }
        assert!(matches!(b.mode(), Mode::Circle { .. }));
        // Mixed weights pick all three over time.
        let mut seen = [false; 3];
        for seed in 0..200 {
            let mut b = Brain::new(style(0.5, 0.5, 0.5), seed, true);
            match next_pick(&mut b) {
                Mode::Hover { .. } => seen[0] = true,
                Mode::Dive { .. } => seen[1] = true,
                Mode::Landing { .. } => seen[2] = true,
                m => panic!("{m:?}"),
            }
        }
        assert_eq!(seen, [true; 3]);
    }

    #[test]
    fn a_hover_lasts_the_hover_time_from_when_it_hangs_still() {
        let mut b = Brain::new(style(1.0, 0.0, 0.0), 4, true);
        next_pick(&mut b);
        let mut v = up();
        // On its way: the clock does not run for the hover yet.
        let o = b.think(DT, &v);
        assert!(matches!(o, Some(Order::Hover { .. })), "{o:?}");
        if let Some(Order::Hover { at }) = o {
            assert_eq!(at.truncate().length().round(), HOVER_STANDOFF);
            assert_eq!(at.z, 10.0 + HOVER_HEIGHT);
        }
        for _ in 0..(MOVE_TIMEOUT / DT) as usize - 5 {
            b.think(DT, &v);
        }
        assert!(matches!(b.mode(), Mode::Hover { .. }), "{:?}", b.mode());
        // Hanging: the time of `hover time` 0 and then it circles again.
        v.hovering = true;
        b.think(DT, &v);
        let mut t = 0.0;
        while matches!(b.mode(), Mode::Hover { .. }) && t < 30.0 {
            b.think(DT, &v);
            t += DT;
        }
        assert!((HOVER_TIME.0 - 1.0..HOVER_TIME.0 + 1.0).contains(&t), "{t}");
        assert!(matches!(b.mode(), Mode::Circle { .. }));
        // A longer hover time hovers longer.
        let mut long = style(1.0, 0.0, 0.0);
        long.hover_time = 1.0;
        let mut b = Brain::new(long, 4, true);
        next_pick(&mut b);
        v.hovering = true;
        let mut t = 0.0;
        while matches!(b.mode(), Mode::Hover { .. }) && t < 60.0 {
            b.think(DT, &v);
            t += DT;
        }
        assert!(t > HOVER_TIME.1 - 1.0, "{t}");
    }

    #[test]
    fn a_dive_ends_near_the_foe() {
        let mut b = Brain::new(style(0.0, 1.0, 0.0), 5, true);
        next_pick(&mut b);
        let mut v = up();
        assert!(matches!(b.think(DT, &v), Some(Order::FlyTo { .. })));
        v.me = Vec3::new(DIVE_END - 1.0, 0.0, 200.0);
        let o = b.think(DT, &v);
        assert!(matches!(o, Some(Order::Circle { .. })), "{o:?}");
        // One that never gets there gives up.
        let mut b = Brain::new(style(0.0, 1.0, 0.0), 5, true);
        next_pick(&mut b);
        for _ in 0..(MOVE_TIMEOUT / DT) as usize + 2 {
            b.think(DT, &up());
        }
        assert!(matches!(b.mode(), Mode::Circle { .. }));
    }

    #[test]
    fn a_ground_attack_lands_near_the_foe_fights_on_foot_and_takes_off() {
        let mut b = Brain::new(style(0.0, 0.0, 1.0), 6, true);
        next_pick(&mut b);
        let mut v = up();
        let Some(Order::Land { at, heading }) = b.think(DT, &v) else {
            panic!("{:?}", b.mode());
        };
        assert!((at.truncate().length() - GROUND_STANDOFF).abs() < 1.0);
        // It lands facing the foe.
        let to = (-at.truncate()).normalize();
        assert!((heading.cos() - to.x).abs() < 0.01 && (heading.sin() - to.y).abs() < 0.01);
        // Down: it is on foot, for the ground time of 0.
        v.airborne = false;
        v.me = at;
        assert_eq!(b.think(DT, &v), None);
        assert!(matches!(b.mode(), Mode::OnFoot { .. }));
        let mut t = 0.0;
        while b.think(DT, &v).is_none() && t < 100.0 {
            t += DT;
        }
        assert!(
            (GROUND_TIME.0 - 1.0..GROUND_TIME.0 + 1.0).contains(&t),
            "{t}"
        );
        // It takes off: circling again.
        assert!(matches!(b.mode(), Mode::Circle { .. }));
    }

    #[test]
    fn on_foot_it_takes_off_after_a_foe_that_runs_off() {
        let mut long = style(0.0, 0.0, 1.0);
        long.ground_attack_time = 1.0;
        let mut b = Brain::new(long, 7, false);
        let mut v = view(Vec3::new(500.0, 0.0, 10.0), false);
        assert_eq!(b.think(DT, &v), None, "{:?}", b.mode());
        v.foe = Vec3::new(-GROUND_GIVE_UP - 100.0, 0.0, 10.0);
        assert!(matches!(b.think(DT, &v), Some(Order::Circle { .. })));
    }

    #[test]
    fn a_dragon_that_meets_its_foe_on_the_ground_by_the_chance_fights_there() {
        let on_foot = |chance: f32| {
            (0..100)
                .filter(|&seed| {
                    let b = Brain::new(style(0.3, 0.3, chance), seed, false);
                    matches!(b.mode(), Mode::OnFoot { .. })
                })
                .count()
        };
        assert_eq!(on_foot(0.0), 0);
        assert_eq!(on_foot(1.0), 100);
        let half = on_foot(0.5);
        assert!((30..70).contains(&half), "{half}");
        // In the air it never starts on foot.
        let b = Brain::new(style(0.0, 0.0, 1.0), 1, true);
        assert!(matches!(b.mode(), Mode::Circle { .. }));
    }

    #[test]
    fn a_landing_follows_a_foe_that_moves_on() {
        let mut b = Brain::new(style(0.0, 0.0, 1.0), 8, true);
        next_pick(&mut b);
        let mut v = up();
        let Some(Order::Land { at: first, .. }) = b.think(DT, &v) else {
            panic!()
        };
        v.foe = Vec3::new(9000.0, 0.0, 10.0);
        let Some(Order::Land { at: second, .. }) = b.think(DT, &v) else {
            panic!()
        };
        assert!(second.truncate().distance(first.truncate()) > 5000.0);
        assert!(second.truncate().distance(v.foe.truncate()) < GROUND_STANDOFF + 1.0);
    }

    #[test]
    fn a_hostile_style_and_view_do_not_panic() {
        let nan = f32::NAN;
        let s = CombatStyleFlight {
            hover_chance: nan,
            dive_bomb_chance: f32::INFINITY,
            ground_attack_chance: -3.0,
            hover_time: nan,
            ground_attack_time: 1e30,
            ..CombatStyleFlight::default()
        };
        let mut b = Brain::new(s, 9, true);
        let v = View {
            me: Vec3::new(nan, 0.0, 0.0),
            airborne: true,
            hovering: true,
            foe: Vec3::new(0.0, nan, 0.0),
        };
        for _ in 0..2000 {
            b.think(nan, &v);
            b.think(1e9, &v);
        }
    }
}
