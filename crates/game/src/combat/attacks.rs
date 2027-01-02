//! Which hand an attack swings, and what the race's attack data
//! (`ATKD`/`ATKE`) says of it.
//!
//! A one-handed weapon in each hand (dual wielding) attacks with the
//! right, the left or both; with a shield, a bow or a weapon held in both
//! hands, only the right swings. Each attack is a graph event the race
//! names in an `ATKE` (the human races: `attackStart`,
//! `attackStartLeftHand`, `attackStartDualWield`, the power attacks
//! `attackPowerStartInPlace`, `attackPowerStartInPlaceLeftHand`,
//! `attackPowerStartDualWield`), and its `ATKD` gives the damage
//! multiplier (power attacks 2, the dual power attack 1.5 for each
//! weapon), the stamina multiplier and the attack type keyword that
//! `IsAttackType` tests (the Dual Savagery perk asks for the dual power
//! attack's).
//!
//! An attack the race does not list hits for 1 (2 for a power attack).
//!
//! A creature's graph has none of the human attack events: it attacks
//! with one of its race's attacks whose event its graph has
//! ([`creature_attack`]: the wolf's `attackStart_Bite`, the mudcrab's
//! `AttackStart_RightChop`...), a power attack (`ATKD` flag 4) when it
//! power attacks and has one, picked at random by the attacks' `ATKD`
//! chances. Bashes are left out.
//!
//! An attack goes where its `ATKD` attack angle says and hits within its
//! strike angle of that (CK wiki "Race", <https://ck.uesp.net/wiki/Race>:
//! an attack behind has angle 180; a strike angle of 35 hits within 35
//! degrees either side). Positive angles are to the right: the vanilla
//! `AttackRight1`s have +90, and their clips turn the root left for -90
//! and right for +90. A creature picks only among the attacks that cover
//! its foe ([`AttackArc::covers`]), and starts a swing off its front only
//! when a normal attack covers the foe there ([`Cover`]).
//!
//! An attack that goes aside or behind (the Rotating Attack flag, or an
//! angle of at least its strike angle, so that facing the foe would take
//! it out of the arc) is swung without turning to the foe, is judged from
//! where the attacker faced as it began, and its body takes the turn of
//! its clips' root motion ([`AttackArc::turns`]).
//! TODO(unverified): that the original holds the heading, and that an
//! attack without the flag takes the turn (the giant's back attack lacks
//! it; chosen because its clip turns the pose back as the root turns, so
//! that without the root's turn the body swings round and back).
//!
//! Unverified: how often an NPC picks each hand (the combat style has no
//! field for it): see [`pick_swing`]; picking among a creature's attacks
//! that cover the foe by the `ATKD` chances alone (the original may weigh
//! the combat style too).

use glam::Vec2;
use sky_world::actors::RaceAttack;

use super::HIT_CONE;

/// `b - a` wrapped into `-π..=π`.
pub(super) fn angle_between(a: f32, b: f32) -> f32 {
    let d = (b - a).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d - std::f32::consts::TAU
    } else {
        d
    }
}

/// Where a race's attack goes and hits, off the attacker's front.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackArc {
    /// Its direction (radians, counter-clockwise, 0 ahead).
    pub toward: f32,
    /// How far to either side of that it hits (radians).
    pub half: f32,
    /// Whether the body keeps its heading and takes its clips' turn.
    pub turns: bool,
}

impl AttackArc {
    /// The arc of `a`. A strike angle that is not above 0 counts as
    /// [`HIT_CONE`], an attack angle that is no number as 0.
    pub fn of(a: &RaceAttack) -> AttackArc {
        use sky_records::actors::attack_flags::ROTATING;
        let angle = if a.attack_angle.is_finite() {
            a.attack_angle
        } else {
            0.0
        };
        let half = if a.strike_angle > 0.0 {
            a.strike_angle.min(180.0).to_radians()
        } else {
            HIT_CONE
        };
        AttackArc {
            toward: angle_between(0.0, -angle.to_radians()),
            half,
            turns: angle.to_radians().abs() >= half || a.flags & ROTATING != 0,
        }
    }

    /// Whether a foe `bearing` off the front (radians, counter-clockwise)
    /// is within the arc.
    pub fn covers(self, bearing: f32) -> bool {
        // The rounding of a full circle leaves no gap behind.
        angle_between(self.toward, bearing).abs() <= self.half + 1e-4
    }
}

/// Which hands an attack swings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Swing {
    #[default]
    Right,
    Left,
    /// Both weapons.
    Dual,
}

impl Swing {
    /// The human graph's event that starts it (seen in the races'
    /// `ATKE`s and the attack idles).
    pub fn event(self, power: bool) -> &'static str {
        match (self, power) {
            (Swing::Right, false) => "attackStart",
            (Swing::Right, true) => "attackPowerStartInPlace",
            (Swing::Left, false) => "attackStartLeftHand",
            (Swing::Left, true) => "attackPowerStartInPlaceLeftHand",
            (Swing::Dual, false) => "attackStartDualWield",
            (Swing::Dual, true) => "attackPowerStartDualWield",
        }
    }

    /// The hands that hit, right first (`sky_runtime::magic::HAND_*`).
    pub fn hands(self) -> &'static [usize] {
        use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
        match self {
            Swing::Right => &[HAND_RIGHT],
            Swing::Left => &[HAND_LEFT],
            Swing::Dual => &[HAND_RIGHT, HAND_LEFT],
        }
    }

    /// The hands of the swing's blows, in order: the dual power attack is
    /// three, two by the left hand and one by the right (UESP
    /// "Skyrim:Combat"; "Skyrim:Weapons" counts their damage so). Its
    /// clips raise `weaponLeftSwing`, `weaponSwing`, `weaponSwing`, a
    /// `HitFrame` after each. TODO(unverified): that the third is the
    /// left's, as the count needs, whatever its sound says.
    pub(super) fn blows(self, power: bool) -> &'static [usize] {
        use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
        match self {
            Swing::Dual if power => &[HAND_LEFT, HAND_RIGHT, HAND_LEFT],
            _ => self.hands(),
        }
    }

    /// Whose speed the swing is: 0 the right weapon's, 1 the left's. A
    /// dual attack is the left's (UESP "Skyrim:Combat").
    pub(super) fn speed_of(self) -> usize {
        usize::from(self != Swing::Right)
    }
}

/// The blows of a swing as its graph raises `HitFrame`: the dual power
/// attack's land one at a time, any other swing's all at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Blows {
    landed: u8,
    /// The last look saw a `HitFrame`: a graph not updated since still
    /// shows it.
    raised: bool,
}

impl Blows {
    /// The hands that strike now, `frame` being a `HitFrame` raised and
    /// `due` the swing's first hit (by it, or by time).
    pub(super) fn step(
        &mut self,
        swing: Swing,
        power: bool,
        frame: bool,
        due: bool,
    ) -> Option<&'static [usize]> {
        let seen = std::mem::replace(&mut self.raised, frame);
        let new = frame && !seen;
        let all = swing.blows(power);
        let many = swing == Swing::Dual && power;
        let next = usize::from(self.landed);
        let now = if next == 0 {
            due
        } else {
            many && new && next < all.len()
        };
        if !now {
            return None;
        }
        self.landed += 1;
        Some(if many { &all[next..=next] } else { all })
    }

    /// The hands whose blows have not landed, all of them now.
    pub(super) fn rest(&mut self, swing: Swing, power: bool) -> &'static [usize] {
        let all = swing.blows(power);
        let many = swing == Swing::Dual && power;
        let done = if many {
            usize::from(self.landed).min(all.len())
        } else if self.landed > 0 {
            all.len()
        } else {
            0
        };
        self.landed = all.len() as u8;
        &all[done..]
    }
}

/// What the race's attack data says of an attack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackInfo {
    pub damage_mult: f32,
    pub stamina_mult: f32,
    pub attack_type: Option<sky_loadorder::GlobalFormId>,
    /// The spell it puts on whoever it hits (a disease, a poison).
    pub spell: Option<sky_loadorder::GlobalFormId>,
}

/// The data of the attack that `event` starts, among a race's
/// `attacks` (see the module docs).
pub fn attack_info(attacks: &[RaceAttack], event: &str, power: bool) -> AttackInfo {
    match attacks.iter().find(|a| a.event.eq_ignore_ascii_case(event)) {
        Some(a) => AttackInfo {
            damage_mult: a.damage_mult,
            stamina_mult: if a.stamina_mult > 0.0 {
                a.stamina_mult
            } else {
                1.0
            },
            attack_type: a.attack_type,
            spell: a.spell,
        },
        None => AttackInfo {
            damage_mult: if power { 2.0 } else { 1.0 },
            stamina_mult: 1.0,
            attack_type: None,
            spell: None,
        },
    }
}

/// The swing of an NPC holding a weapon in each hand (`dual`), from a
/// roll in `[0, 1)`: a power attack is the dual power attack; otherwise
/// the right, the left and both in turn.
/// TODO(unverified): the shares (the engine's are not documented).
pub fn pick_swing(dual: bool, power: bool, roll: f32) -> Swing {
    if !dual {
        return Swing::Right;
    }
    if power {
        return Swing::Dual;
    }
    match roll {
        r if r < 0.4 => Swing::Right,
        r if r < 0.8 => Swing::Left,
        _ => Swing::Dual,
    }
}

/// What a creature has against a foe at some bearing, by kind (normal at
/// index 0, power at 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cover {
    /// An attack of the kind that its graph has.
    has: [bool; 2],
    /// One of those covers the foe.
    covers: [bool; 2],
}

impl Cover {
    /// Over the race's `attacks` whose event the graph has (`has`), bashes
    /// left out.
    pub fn of(attacks: &[RaceAttack], has: impl Fn(&str) -> bool, bearing: f32) -> Cover {
        use sky_records::actors::attack_flags::{BASH, POWER};
        let mut cover = Cover::default();
        for a in attacks {
            if a.flags & BASH == 0 && !a.event.is_empty() && has(&a.event) {
                let kind = usize::from(a.flags & POWER != 0);
                cover.has[kind] = true;
                cover.covers[kind] |= AttackArc::of(a).covers(bearing);
            }
        }
        cover
    }

    /// The cover for a swing that can pay for a power attack or not
    /// (`affords`, a point of stamina): without, one with normal attacks
    /// swings no power attack, not even at what only that covers.
    pub fn affording(mut self, affords: bool) -> Cover {
        if !affords && self.has[0] {
            (self.has[1], self.covers[1]) = (false, false);
        }
        self
    }

    /// Whether it has no attack at all.
    pub fn none(self) -> bool {
        !self.has[0] && !self.has[1]
    }

    /// Whether a swing may start: with the foe `ahead`, when any attack
    /// covers it; else a normal one has to, or the giant would stomp (all
    /// round, a power attack) each time its foe is off its side. One with
    /// power attacks only swings those.
    pub fn starts(self, ahead: bool) -> bool {
        self.covers[0] || (self.covers[1] && (ahead || !self.has[0]))
    }

    /// The kind to swing when `power` was rolled: the other, when it has
    /// attacks of this kind and none covers the foe (a bear's side swipe
    /// is no power attack and costs no stamina).
    pub fn kind(self, power: bool) -> bool {
        let want = usize::from(power);
        if self.has[want] && !self.covers[want] {
            !power
        } else {
            power
        }
    }
}

/// The worn weight that slows the most, and by how much of the speed.
const WEIGHT_MAX: f32 = 115.0;
const WEIGHT_SLOW: f32 = 0.15;

/// The share of its movement type's speed one moves at with the
/// `SpeedMult` actor value `speed_mult` (percent) and `weight` of weapons
/// and gear equipped: 3/23 % slower a unit, 15 % at 115 and above (UESP
/// "Skyrim:Transport", which speaks of the player). TODO(unverified):
/// that the two multiply.
pub fn move_mult(speed_mult: f32, weight: f32) -> f32 {
    let speed = if speed_mult.is_finite() {
        (speed_mult / 100.0).max(0.0)
    } else {
        1.0
    };
    let weight = if weight.is_nan() {
        0.0
    } else {
        weight.clamp(0.0, WEIGHT_MAX)
    };
    speed * (1.0 - WEIGHT_SLOW * weight / WEIGHT_MAX)
}

/// How much of an attack's `push` (the root motion of one update) is
/// made with the foe `to_foe` away: up to where the two come within
/// `contact`, and nothing toward a foe already that close. Without this
/// the character controller slides round the foe and the attacker ends
/// behind it.
/// TODO(unverified): what stops a lunge in the original.
pub fn stop_at(push: Vec2, to_foe: Vec2, contact: f32) -> Vec2 {
    let a = push.length_squared();
    let ahead = push.dot(to_foe);
    // Away from it, or not moving.
    if ahead <= 0.0 || a <= 0.0 {
        return push;
    }
    let c = to_foe.length_squared() - contact * contact;
    if c <= 0.0 {
        return Vec2::ZERO;
    }
    // The first of the two points where the way crosses the circle.
    let disc = ahead * ahead - a * c;
    if disc <= 0.0 {
        return push;
    }
    let t = (ahead - disc.sqrt()) / a;
    if t < 1.0 { push * t.max(0.0) } else { push }
}

/// The attack a creature starts (see the module docs): among the race's
/// `attacks` whose event its graph has (`has`), a power attack when
/// `power` and it has one, else a normal one (any, when it has only
/// power attacks), picked by `roll` in `[0, 1)` weighted by chance (all
/// alike when none has one), among those that cover the foe `bearing` off
/// the front ([`AttackArc::covers`]). None when its graph has none that does.
pub fn creature_attack(
    attacks: &[RaceAttack],
    has: impl Fn(&str) -> bool,
    power: bool,
    roll: f32,
    bearing: f32,
) -> Option<&RaceAttack> {
    use sky_records::actors::attack_flags::{BASH, POWER};
    let usable: Vec<&RaceAttack> = attacks
        .iter()
        .filter(|a| a.flags & BASH == 0 && !a.event.is_empty() && has(&a.event))
        .filter(|a| AttackArc::of(a).covers(bearing))
        .collect();
    let of = |want: bool| -> Vec<&RaceAttack> {
        usable
            .iter()
            .copied()
            .filter(|a| (a.flags & POWER != 0) == want)
            .collect()
    };
    let mut pool = of(power);
    if pool.is_empty() {
        pool = usable;
    }
    let total: f32 = pool.iter().map(|a| a.chance.max(0.0)).sum();
    let weight = |a: &RaceAttack| {
        if total > 0.0 {
            a.chance.max(0.0) / total
        } else {
            1.0 / pool.len() as f32
        }
    };
    let mut left = roll;
    for a in &pool {
        left -= weight(a);
        if left < 0.0 {
            return Some(a);
        }
    }
    pool.last().copied()
}

/// `WeaponSpeedMult` (or `LeftWeaponSpeedMult`) as the graph's speed
/// multiplier: 0, the base value, is 1 (the CK wiki "Actor Value List").
pub fn speed_mult(value: f32) -> f32 {
    if value > 0.0 { value } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_loadorder::GlobalFormId;

    #[test]
    fn the_dual_power_attacks_blows_come_one_a_hit_frame() {
        let mut b = Blows::default();
        let dual = |b: &mut Blows, frame, due| b.step(Swing::Dual, true, frame, due);
        assert_eq!(dual(&mut b, false, false), None);
        assert_eq!(dual(&mut b, true, true), Some(&[0][..]));
        // The same frame still shown by a graph not updated since.
        assert_eq!(dual(&mut b, true, false), None);
        assert_eq!(dual(&mut b, false, false), None);
        assert_eq!(dual(&mut b, true, false), Some(&[1][..]));
        // Cut short, the third is what is left.
        assert_eq!(b.rest(Swing::Dual, true), &[0]);
        assert_eq!(b.rest(Swing::Dual, true), &[0usize; 0]);
        // Any other swing lands at once.
        let mut b = Blows::default();
        assert_eq!(b.step(Swing::Dual, false, true, true), Some(&[1, 0][..]));
        assert_eq!(b.step(Swing::Dual, false, false, false), None);
        assert_eq!(b.step(Swing::Dual, false, true, false), None);
        assert_eq!(b.rest(Swing::Dual, false), &[0usize; 0]);
    }

    #[test]
    fn each_swing_has_its_event_and_hands() {
        assert_eq!(Swing::Right.event(false), "attackStart");
        assert_eq!(Swing::Left.event(false), "attackStartLeftHand");
        assert_eq!(Swing::Dual.event(true), "attackPowerStartDualWield");
        assert_eq!(Swing::Dual.hands(), &[1, 0]);
        assert_eq!(Swing::Left.hands(), &[0]);
    }

    #[test]
    fn a_creature_attacks_with_what_its_race_and_graph_have() {
        let attack = |event: &str, flags: u32, chance: f32| RaceAttack {
            event: event.into(),
            flags,
            chance,
            ..RaceAttack::default()
        };
        let wolf = [
            attack("attackStart_Bite", 0, 0.75),
            attack("attackStart_Claw", 0, 0.25),
            attack("attackStart_PowerLeap", 4, 1.0),
            attack("bashStart", 2, 1.0),
            attack("attackStart_NotInGraph", 0, 1.0),
        ];
        let graph = |e: &str| e != "attackStart_NotInGraph";
        let pick =
            |power, roll| creature_attack(&wolf, graph, power, roll, 0.0).map(|a| a.event.as_str());
        assert_eq!(pick(false, 0.1), Some("attackStart_Bite"));
        assert_eq!(pick(false, 0.9), Some("attackStart_Claw"));
        assert_eq!(pick(true, 0.5), Some("attackStart_PowerLeap"));
        // Only normal attacks: a power attack is a normal one.
        let mudcrab = [attack("AttackStart_RightChop", 0, 0.0)];
        assert_eq!(
            creature_attack(&mudcrab, |_| true, true, 0.3, 0.0).map(|a| a.event.as_str()),
            Some("AttackStart_RightChop")
        );
        // None its graph has.
        assert!(creature_attack(&wolf, |_| false, false, 0.5, 0.0).is_none());
    }

    #[test]
    fn a_creature_picks_only_among_the_attacks_that_cover_its_foe() {
        let attack = |event: &str, flags: u32, attack_angle: f32, strike_angle: f32| RaceAttack {
            event: event.into(),
            flags,
            chance: 1.0,
            attack_angle,
            strike_angle,
            ..RaceAttack::default()
        };
        let beast = [
            attack("Ahead", 0, 0.0, 65.0),
            attack("Right", 16, 90.0, 45.0),
            attack("Left", 16, -90.0, 45.0),
            attack("Back", 0, 180.0, 65.0),
        ];
        // Degrees off the front, counter-clockwise: the right is negative.
        let picks = |bearing: f32| -> Vec<&str> {
            (0..20)
                .filter_map(|i| {
                    let roll = i as f32 / 20.0;
                    creature_attack(&beast, |_| true, false, roll, bearing.to_radians())
                })
                .map(|a| a.event.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        assert_eq!(picks(0.0), ["Ahead"]);
        assert_eq!(picks(-90.0), ["Right"]);
        assert_eq!(picks(90.0), ["Left"]);
        assert_eq!(picks(180.0), ["Back"]);
        assert_eq!(picks(-179.0), ["Back"]);
        assert_eq!(picks(55.0), ["Ahead", "Left"]);
        assert!(picks(-140.0).contains(&"Back") || picks(-140.0).is_empty());
        assert!(AttackArc::of(&beast[3]).turns && AttackArc::of(&beast[1]).turns);
        assert!(!AttackArc::of(&beast[0]).turns);
        // Off centre but over the front still: it faces its foe.
        assert!(!AttackArc::of(&attack("Chop", 0, 45.0, 60.0)).turns);
        assert!(AttackArc::of(&attack("Bite", 0, -25.0, 25.0)).turns);
        // All round, and hostile angles.
        assert!(AttackArc::of(&attack("Stomp", 4, 0.0, 180.0)).covers(std::f32::consts::PI));
        for bad in [0.0, -1.0, f32::NAN] {
            let a = AttackArc::of(&attack("Odd", 0, bad, bad));
            assert!(a.covers(0.0) && !a.covers(2.0), "{bad}");
        }
        for huge in [f32::INFINITY, 1e30, -1e30] {
            let a = AttackArc::of(&attack("Huge", 0, huge, 35.0));
            assert!(a.toward.is_finite(), "{huge}");
        }
    }

    #[test]
    fn a_power_attack_alone_starts_no_swing_off_the_front() {
        let attack = |event: &str, flags: u32, attack_angle: f32, strike_angle: f32| RaceAttack {
            event: event.into(),
            flags,
            attack_angle,
            strike_angle,
            ..RaceAttack::default()
        };
        let giant = [
            attack("Club", 0, 0.0, 65.0),
            attack("Back", 0, 180.0, 65.0),
            attack("Lunge", 4, 0.0, 65.0),
            attack("Stomp", 4, 0.0, 180.0),
        ];
        let at = |bearing: f32| Cover::of(&giant, |_| true, bearing.to_radians());
        assert!(at(0.0).starts(true) && at(180.0).starts(false));
        assert!(!at(100.0).starts(false));
        // Behind, the stomp stays one of the two kinds to roll.
        assert!(at(180.0).kind(true) && !at(180.0).kind(false));
        // A side swipe is normal whatever was rolled.
        let bear = [
            attack("Side", 16, 90.0, 45.0),
            attack("Lunge", 4, 0.0, 35.0),
        ];
        let side = Cover::of(&bear, |_| true, -90f32.to_radians());
        assert!(side.starts(false) && !side.kind(true));
        // Only one kind: it is swung, and a roll for the other stands.
        let normal = Cover::of(&giant[..2], |_| true, 0.0);
        assert!(normal.kind(true) && !normal.kind(false));
        let power = Cover::of(&giant[2..], |_| true, 2.0);
        assert!(power.starts(false) && !power.none());
        assert!(Cover::of(&giant, |_| false, 0.0).none());
        // Without stamina a power attack is no way out: not at what only
        // it covers, unless there is nothing else.
        let off = Cover::of(&giant, |_| true, 100f32.to_radians());
        assert!(off.starts(true) && !off.affording(false).starts(true));
        let ahead = Cover::of(&giant[..2], |_| true, 0.0).affording(false);
        assert!(ahead.starts(true) && !ahead.kind(false));
        let only = Cover::of(&giant[2..], |_| true, 2.0);
        assert_eq!(only.affording(false), only);
    }

    #[test]
    fn worn_weight_and_speed_mult_slow() {
        assert_eq!(move_mult(100.0, 0.0), 1.0);
        assert!((move_mult(100.0, 46.0) - (1.0 - 46.0 * 3.0 / 23.0 / 100.0)).abs() < 1e-6);
        assert!((move_mult(100.0, 115.0) - 0.85).abs() < 1e-6);
        assert_eq!(move_mult(100.0, f32::INFINITY), move_mult(100.0, 115.0));
        assert!((move_mult(50.0, 115.0) - 0.425).abs() < 1e-6);
        for odd in [f32::NAN, -10.0] {
            assert_eq!(move_mult(100.0, odd), 1.0);
        }
        assert_eq!(move_mult(f32::NAN, 0.0), 1.0);
        assert_eq!(move_mult(-50.0, 0.0), 0.0);
    }

    #[test]
    fn a_push_stops_at_the_foe() {
        let foe = Vec2::new(0.0, 100.0);
        let ahead = |y| stop_at(Vec2::new(0.0, y), foe, 40.0).y;
        assert_eq!(ahead(30.0), 30.0);
        assert!((ahead(300.0) - 60.0).abs() < 1e-3);
        // At it: no closer, but away again.
        assert_eq!(
            stop_at(Vec2::new(3.0, 5.0), Vec2::new(0.0, 30.0), 40.0),
            Vec2::ZERO
        );
        assert_eq!(ahead(-50.0), -50.0);
        let back = Vec2::new(0.0, -5.0);
        assert_eq!(stop_at(back, Vec2::new(0.0, 30.0), 40.0), back);
        // Past one side of it.
        let by = Vec2::new(90.0, 100.0);
        assert_eq!(stop_at(by, foe, 40.0), by);
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            let cut = stop_at(Vec2::new(0.0, 10.0), Vec2::new(0.0, bad), 40.0);
            assert!(cut.is_finite(), "{bad}: {cut}");
            assert!(stop_at(Vec2::new(0.0, 10.0), foe, bad).is_finite(), "{bad}");
        }
    }

    #[test]
    fn the_race_says_what_an_attack_does() {
        let kind = GlobalFormId::new(0, 0x914e5);
        let attacks = [RaceAttack {
            event: "attackPowerStartDualWield".into(),
            damage_mult: 1.5,
            flags: 4,
            stamina_mult: 0.5,
            attack_type: Some(kind),
            ..RaceAttack::default()
        }];
        let dual = attack_info(&attacks, "attackPowerStartDualWield", true);
        assert_eq!((dual.damage_mult, dual.stamina_mult), (1.5, 0.5));
        assert_eq!(dual.attack_type, Some(kind));
        // Not listed: the usual multipliers.
        assert_eq!(attack_info(&attacks, "attackStart", false).damage_mult, 1.0);
        assert_eq!(
            attack_info(&attacks, "attackPowerStartInPlace", true).damage_mult,
            2.0
        );
    }

    #[test]
    fn a_dual_wielder_swings_either_hand_or_both() {
        assert_eq!(pick_swing(false, true, 0.9), Swing::Right);
        assert_eq!(pick_swing(true, true, 0.1), Swing::Dual);
        assert_eq!(pick_swing(true, false, 0.1), Swing::Right);
        assert_eq!(pick_swing(true, false, 0.5), Swing::Left);
        assert_eq!(pick_swing(true, false, 0.9), Swing::Dual);
        assert_eq!(speed_mult(0.0), 1.0);
        assert_eq!(speed_mult(1.35), 1.35);
    }
}
