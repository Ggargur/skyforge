//! How an NPC's combat style (`CSTY`) weighs what it does in a fight.
//!
//! The fields are documented (the CK wiki "Combat Style", UESP "CSTY"),
//! and the wiki says which way most of them push; by how much is not
//! said. Here each one scales
//! the brain's own rhythm ([`super::ATTACK_PAUSE`], [`super::BLOCK_CHANCE`],
//! [`super::POWER_CHANCE`], [`super::BASH_CHANCE`]) so that the default
//! style (offensive and defensive 0.5, every melee multiplier 1) fights
//! exactly as an NPC without one:
//!
//! - Offensive: the pause between attacks, by 0.5 / offensive; while an
//!   ally fights the same foe the group offensive multiplier takes its
//!   place (CK wiki "Combat Style": it overrides the offensive one).
//! - Defensive: the chance to block a swing, by defensive / 0.5.
//! - Melee: the power attack chance by the power attack multiplier for a
//!   staggered or a blocking foe; a staggered foe also cuts the pause
//!   short (attack staggered); the bash chance by the bash multiplier,
//!   and by bash attack or bash power attack for the swing it answers.
//! - Close range: between attacks it circles its foe (circle chance),
//!   falls back from it (fallback chance), or, flanking (`DATA` flag) with
//!   an ally on the same foe, comes at it from the side (flank distance:
//!   how far round, a share of a half turn); it stalks out of reach for
//!   stalk time seconds before it first closes in. Dueling (flag) circles
//!   twice as often and never flanks.
//! - Equipment: the melee and ranged weights move the distances it
//!   changes weapon at (none for a weight of 0: never that weapon when it
//!   has the other); the magic weight is the spell module's,
//!   which weighs a spell's damage by it against the weapon's.
//! - Avoid threat chance: the chance it sidesteps a foe that draws a bow
//!   or charges a spell at it.
//!
//! - Flight (dragons): the fields the dragon's brain weighs
//!   ([`sky_ai::dragon`]); `flying attack chance` is how often it
//!   breathes or shouts at a foe it faces from the air.
//!
//! There is no flee field: an NPC flees by its `Confidence`
//! ([`super::flee_below`]).
//!
//! TODO(unverified): every number of the mappings above, and avoid threat
//! chance (the CK wiki knows no use of it). Not done, though that page has
//! them: the offensive multiplier on power attacks, the defensive one on
//! how long a block is held and on bashes, and bash recoiled.

use sky_records::magic::{CombatStyle, CombatStyleFlight};

use super::{ATTACK_PAUSE, BASH_CHANCE, BLOCK_CHANCE, MELEE_SWITCH, POWER_CHANCE, RANGED_SWITCH};

/// What a style makes of the brain's rhythm (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tactics {
    /// Seconds between attacks.
    pub attack_pause: (f32, f32),
    /// Seconds between attacks while an ally fights the same foe.
    pub group_pause: (f32, f32),
    pub block_chance: f32,
    pub power_chance: f32,
    pub power_staggered: f32,
    pub power_blocking: f32,
    /// How fast the pause runs out while the foe is staggered.
    pub attack_staggered: f32,
    /// Of the times it would block, how often it bashes, by what the foe
    /// does.
    pub bash_attack: f32,
    pub bash_power_attack: f32,
    pub circle: f32,
    pub fallback: f32,
    /// How far round it flanks, radians (none without the flag).
    pub flank: Option<f32>,
    pub stalk_time: f32,
    pub avoid_threat: f32,
    /// It moves about its foe between attacks (circles, falls back,
    /// flanks, stalks, sidesteps): only with a style record; without
    /// one it stands and waits, as the brain always did.
    pub moves: bool,
    /// Distances it takes its melee weapon at and its bow again; `None`:
    /// never the bow while it has a melee weapon; 0: never the blade.
    pub melee_switch: Option<f32>,
    pub ranged_switch: Option<f32>,
    /// The equipment score multipliers: a weapon's damage by them is
    /// weighed against a spell's (CK wiki "Combat Style").
    pub weight_melee: f32,
    pub weight_ranged: f32,
    pub weight_unarmed: f32,
    /// The "Flight" tab: what a dragon does ([`sky_ai::dragon::Brain`]).
    pub flight: CombatStyleFlight,
}

impl Default for Tactics {
    fn default() -> Self {
        Tactics::of(None)
    }
}

impl Tactics {
    /// The tactics of `style` (none: the default style's).
    pub fn of(style: Option<&CombatStyle>) -> Tactics {
        let s = style.copied().unwrap_or_default();
        let g = &s.general;
        let m = &s.melee;
        let pause = |offensive: f32| {
            let by = (0.5 / offensive.max(0.05)).clamp(0.25, 4.0);
            (ATTACK_PAUSE.0 * by, ATTACK_PAUSE.1 * by)
        };
        let ratio = |melee: f32, ranged: f32| (melee / ranged).clamp(0.5, 2.0);
        let (melee_switch, ranged_switch) = match (g.melee > 0.0, g.ranged > 0.0) {
            (_, false) => (None, None),
            (false, true) => (Some(0.0), Some(0.0)),
            (true, true) => {
                let r = ratio(g.melee, g.ranged);
                (Some(MELEE_SWITCH * r), Some(RANGED_SWITCH * r))
            }
        };
        let dueling = s.dueling();
        Tactics {
            attack_pause: pause(g.offensive_mult),
            group_pause: pause(g.group_offensive_mult),
            block_chance: (BLOCK_CHANCE * g.defensive_mult / 0.5).clamp(0.0, 0.9),
            power_chance: POWER_CHANCE,
            power_staggered: (POWER_CHANCE * m.power_attack_staggered).clamp(0.0, 1.0),
            power_blocking: (POWER_CHANCE * m.power_attack_blocking).clamp(0.0, 1.0),
            attack_staggered: m.attack_staggered.max(0.0),
            bash_attack: (BASH_CHANCE * m.bash * m.bash_attack).clamp(0.0, 1.0),
            bash_power_attack: (BASH_CHANCE * m.bash * m.bash_power_attack).clamp(0.0, 1.0),
            circle: (s.close.circle * if dueling { 2.0 } else { 1.0 }).clamp(0.0, 1.0),
            fallback: s.close.fallback.clamp(0.0, 1.0),
            flank: (s.flanking() && !dueling)
                .then(|| std::f32::consts::PI * s.close.flank_distance.clamp(0.0, 1.0)),
            stalk_time: s.close.stalk_time.max(0.0),
            avoid_threat: g.avoid_threat_chance.clamp(0.0, 1.0),
            moves: style.is_some(),
            melee_switch,
            ranged_switch,
            weight_melee: g.melee.max(0.0),
            weight_ranged: g.ranged.max(0.0),
            weight_unarmed: g.unarmed.max(0.0),
            flight: s.flight,
        }
    }

    /// Seconds between attacks: with an `ally` on the same foe the group
    /// multiplier's.
    pub fn pause(&self, ally: bool) -> (f32, f32) {
        if ally {
            self.group_pause
        } else {
            self.attack_pause
        }
    }

    /// How often a dragon in the air breathes or shouts at a foe it faces:
    /// the style's `flying attack chance`.
    pub fn flying_attack(&self) -> f32 {
        let c = self.flight.flying_attack_chance;
        if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The power attack chance against a foe that is staggered or blocks.
    pub fn power_chance(&self, foe_staggered: bool, foe_blocking: bool) -> f32 {
        if foe_staggered {
            self.power_staggered
        } else if foe_blocking {
            self.power_blocking
        } else {
            self.power_chance
        }
    }

    /// Whether to shoot rather than take the blade (see
    /// [`super::shoots_at`]).
    pub fn shoots(
        &self,
        can_shoot: bool,
        has_melee: bool,
        in_hand: Option<bool>,
        dist: f32,
    ) -> bool {
        if !can_shoot {
            return false;
        }
        if !has_melee {
            return true;
        }
        let switch = match in_hand {
            Some(false) => self.ranged_switch,
            _ => self.melee_switch,
        };
        switch.is_some_and(|s| dist > s)
    }
}

/// Where `mv` takes a fighter at `me` about its foe at `foe`.
pub fn move_goal(mv: Move, me: glam::Vec3, foe: glam::Vec3) -> glam::Vec3 {
    use glam::Vec2;
    let off = (me - foe).truncate();
    let dir = off.normalize_or(Vec2::X);
    let at = match mv {
        Move::Circle(a) | Move::Sidestep(a) => Vec2::from_angle(a).rotate(off),
        Move::Fallback(d) | Move::Stalk(d) => dir * d,
        Move::Flank(a) => Vec2::from_angle(a).rotate(dir) * off.length().min(128.0),
    };
    foe + at.extend(me.z - foe.z)
}

/// What a fighter does between attacks, about its foe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    /// Round the foe, by this many radians (sign: which way).
    Circle(f32),
    /// Back off to this distance.
    Fallback(f32),
    /// Come at it from this angle off the line from the foe.
    Flank(f32),
    /// Keep out of reach, at this distance.
    Stalk(f32),
    /// Step aside, by this many radians round the foe.
    Sidestep(f32),
}

/// The move a fighter makes once its swing or block is over, from rolls
/// in `[0, 1)`: circle, fall back, or (with an ally on the same foe)
/// flank; none to stand and wait.
pub fn pick_move(t: &Tactics, rolls: [f32; 3], ally: bool, reach: f32) -> Option<Move> {
    if !t.moves {
        return None;
    }
    let side = if rolls[2] < 0.5 { 1.0 } else { -1.0 };
    if ally && let Some(f) = t.flank {
        return Some(Move::Flank(f * side));
    }
    if rolls[0] < t.circle {
        return Some(Move::Circle(0.6 * side));
    }
    if rolls[1] < t.fallback {
        return Some(Move::Fallback(reach * 1.6));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_records::magic::style_flags;

    #[test]
    fn the_default_style_fights_as_the_brain_does() {
        let t = Tactics::of(None);
        assert_eq!(t.attack_pause, ATTACK_PAUSE);
        assert_eq!(t.block_chance, BLOCK_CHANCE);
        assert_eq!(t.power_chance(false, false), POWER_CHANCE);
        assert_eq!(t.power_chance(true, false), POWER_CHANCE);
        assert_eq!(t.bash_attack, BASH_CHANCE);
        assert_eq!(t.flank, None);
        assert_eq!(t.melee_switch, Some(MELEE_SWITCH));
        assert!(t.shoots(true, true, None, MELEE_SWITCH + 1.0));
    }

    #[test]
    fn the_flight_tab_is_kept_and_its_attack_chance_is_a_chance() {
        // csDragon's: the default style's values for a record without it.
        assert_eq!(Tactics::of(None).flight, CombatStyleFlight::default());
        assert_eq!(Tactics::of(None).flying_attack(), 0.75);
        let mut s = CombatStyle::default();
        s.flight.flying_attack_chance = 0.4;
        s.flight.ground_attack_chance = 0.85;
        let t = Tactics::of(Some(&s));
        assert_eq!(t.flying_attack(), 0.4);
        assert_eq!(t.flight.ground_attack_chance, 0.85);
        // A record's nonsense is a chance all the same.
        s.flight.flying_attack_chance = f32::NAN;
        assert_eq!(Tactics::of(Some(&s)).flying_attack(), 0.0);
        s.flight.flying_attack_chance = 7.0;
        assert_eq!(Tactics::of(Some(&s)).flying_attack(), 1.0);
    }

    #[test]
    fn the_fields_scale_what_it_does() {
        let mut s = CombatStyle::default();
        // csHumanMeleeLvl1's general and melee numbers.
        s.general.offensive_mult = 0.32;
        s.general.defensive_mult = 0.11;
        s.melee.power_attack_staggered = 0.76;
        s.melee.power_attack_blocking = 2.0;
        s.general.ranged = 0.0;
        s.flags = style_flags::FLANKING;
        s.close.flank_distance = 0.5;
        let t = Tactics::of(Some(&s));
        // Less offensive: a longer pause; less defensive: fewer blocks.
        assert!(t.attack_pause.0 > ATTACK_PAUSE.0);
        assert!((t.block_chance - BLOCK_CHANCE * 0.22).abs() < 1e-6);
        assert!((t.power_chance(true, false) - 0.19).abs() < 1e-6);
        assert_eq!(t.power_chance(false, true), 0.5);
        // No liking for the bow: the blade whenever it has one.
        assert!(!t.shoots(true, true, None, 10_000.0));
        assert!(t.shoots(true, false, None, 10.0));
        // Flanking with an ally: from the side.
        let side = pick_move(&t, [0.9, 0.9, 0.1], true, 100.0);
        assert_eq!(side, Some(Move::Flank(std::f32::consts::FRAC_PI_2)));
        // Dueling: no flanking, circles more.
        s.flags |= style_flags::DUELING;
        let d = Tactics::of(Some(&s));
        assert_eq!(d.flank, None);
        assert_eq!(d.circle, 0.4);
        assert_eq!(
            pick_move(&d, [0.3, 0.9, 0.9], true, 100.0),
            Some(Move::Circle(-0.6))
        );
        assert_eq!(
            pick_move(&d, [0.9, 0.1, 0.9], false, 100.0),
            Some(Move::Fallback(160.0))
        );
        assert_eq!(pick_move(&d, [0.9, 0.9, 0.9], false, 100.0), None);
        // No style record: it stands and waits.
        assert_eq!(pick_move(&Tactics::of(None), [0.0; 3], true, 100.0), None);
    }

    /// With an ally on the foe the group multiplier takes the offensive
    /// one's place: `csGiant`'s 0.62 and 0.2 are 2 to 5 seconds, not 3.2
    /// to 8.1.
    #[test]
    fn the_group_multiplier_overrides_the_offensive_one() {
        let mut s = CombatStyle::default();
        s.general.offensive_mult = 0.62;
        s.general.group_offensive_mult = 0.2;
        let t = Tactics::of(Some(&s));
        assert_eq!(t.pause(true), (2.0, 5.0));
        let alone = t.pause(false);
        assert!((alone.0 - 0.645).abs() < 0.01 && (alone.1 - 1.613).abs() < 0.01);
    }

    #[test]
    fn moves_go_round_or_away_from_the_foe() {
        use glam::Vec3;
        let foe = Vec3::ZERO;
        let me = Vec3::new(100.0, 0.0, 0.0);
        let round = move_goal(Move::Circle(std::f32::consts::FRAC_PI_2), me, foe);
        assert!((round - Vec3::new(0.0, 100.0, 0.0)).length() < 1e-3);
        let back = move_goal(Move::Fallback(250.0), me, foe);
        assert!((back - Vec3::new(250.0, 0.0, 0.0)).length() < 1e-3);
    }
}
