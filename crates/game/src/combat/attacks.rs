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
//! Unverified: how often an NPC picks each hand (the combat style has no
//! field for it): see [`pick_swing`].

use sky_world::actors::RaceAttack;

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
}

/// What the race's attack data says of an attack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackInfo {
    pub damage_mult: f32,
    pub stamina_mult: f32,
    pub attack_type: Option<sky_loadorder::GlobalFormId>,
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
        },
        None => AttackInfo {
            damage_mult: if power { 2.0 } else { 1.0 },
            stamina_mult: 1.0,
            attack_type: None,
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
    fn each_swing_has_its_event_and_hands() {
        assert_eq!(Swing::Right.event(false), "attackStart");
        assert_eq!(Swing::Left.event(false), "attackStartLeftHand");
        assert_eq!(Swing::Dual.event(true), "attackPowerStartDualWield");
        assert_eq!(Swing::Dual.hands(), &[1, 0]);
        assert_eq!(Swing::Left.hands(), &[0]);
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
