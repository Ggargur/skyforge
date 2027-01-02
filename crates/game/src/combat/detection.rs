//! Detection and sneaking: whether one actor notices another, the
//! stealth meter, and what a sneak attack multiplies.
//!
//! The Creation Kit wiki's "Category:Detection" describes the rule as a
//! sum that detects above zero: `fSneakBaseValue`, the detector's
//! perception against the target's Sneak (`fSneakSkillMult` a point; the
//! target's counts only while it sneaks), and what the target shows and
//! sounds like, both fading with distance as
//! `((max − distance) / max) ^ fSneakDistanceAttenuationExponent` up to
//! `fSneakMaxDistance` (times `fSneakExteriorDistanceMult` outdoors):
//!
//! - seen, only with a line of sight inside the detector's view cone
//!   (`fDetectionViewCone` degrees): `(fDetectionSneakLightMod + light) ×
//!   fSneakLightMult`, more when moving (`fSneakLightMoveMult`) or
//!   running (`fSneakLightRunMult`), times `fSneakLightExteriorMult`
//!   outdoors;
//! - heard, when it moves: `fSneakEquippedWeightBase +
//!   fSneakEquippedWeightMult × the weight it wears`, times
//!   `fSneakRunningMult` running and `fSneakSoundsMult`, and times
//!   `fSneakSoundLosMult` without a line of sight. Sneaking or not makes
//!   no difference to it.
//!
//! The masters do not set `fSneakDistanceAttenuationExponent` (2),
//! `fDetectionViewCone` (190), `fSneakEquippedWeightBase` (12),
//! `fSneakEquippedWeightMult` (0.5), `fSneakLightMoveMult` (0.01) and
//! `fSneakLightRunMult` (0.2): the defaults are those of the CK wiki's
//! "Category:Settings" (the two weights also UESP "Skyrim:Sneak").
//!
//! Not done: the sum of both pages has the detector's skill a second
//! time, fading with distance like what is seen and heard; here it is
//! there once (#493). Sounds of actions (a swing, a bow loosed, a spell:
//! `fSneakActionMult`) are not heard.
//!
//! TODO(unverified): the rule that one who does not sneak is noticed
//! whenever it is seen or within [`POINT_BLANK`], and the light level the
//! host gives ([`DEFAULT_LIGHT`]; the original measures the light on the
//! actor), are this build's reading.
//!
//! The player's Sneak counts as `fPlayerDetectionSneakBase +
//! fPlayerDetectionSneakMult × Sneak` (Skyrim.esm: 10 and 0.4, the CK
//! wiki's "Category:Settings" the same), so 50 at Sneak 100. Others
//! detect with `fSneakPerceptionSkillMin`..`fSneakPerceptionSkillMax`
//! over their Sneak (CK "Category:Detection").
//! TODO(unverified): no page says how the two player settings are used;
//! base plus multiplier is read from their names. Nor the order: here
//! the actor value (Fortify effects in it) goes through them, and the
//! perks ("Mod Detection Sneak Skill") come after. The order matters:
//! the masters' Stealth perks add points (20 to 40) here rather than
//! multiply.
//!
//! Sneak attacks: a hit by a sneaking player on someone who has not
//! detected it is multiplied (UESP "Sneak": one-handed 3, two-handed 2,
//! bows 2, fists 2; `fCombatSneak*Mult`), then by the attacker's perks
//! ("Mod Sneak Attack Mult": Backstab, Deadly Aim, Assassin's Blade).

use sky_runtime::ambient::Mood;
use sky_world::World;
use sky_world::actors::{ANIM_BOW, ANIM_CROSSBOW, WeaponInfo};

/// `WEAP` animation types of the two-handed weapons.
const ANIM_TWO_HAND_SWORD: u8 = 5;
const ANIM_TWO_HAND_AXE: u8 = 6;

/// The light on someone when the host does not say: a lit room.
pub const DEFAULT_LIGHT: f32 = 50.0;

/// Units within which one who does not sneak is noticed whichever way
/// the detector faces: a little past a melee swing.
/// TODO(unverified): UESP and the CK wiki give no such distance. The sum
/// alone puts a player standing still right behind an actor at
/// `fSneakBaseValue` + half its perception (below zero for most), where
/// the original has an upright player at melee range noticed.
pub const POINT_BLANK: f32 = 150.0;

/// Units a second above which an actor is moving, and running.
pub const MOVING_SPEED: f32 = 8.0;
pub const RUNNING_SPEED: f32 = 250.0;

/// The game settings of detection (the vanilla values by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectionSettings {
    /// `fSneakBaseValue`.
    pub base: f32,
    /// `fSneakSkillMult`.
    pub skill_mult: f32,
    /// `fSneakLightMult`.
    pub light_mult: f32,
    /// `fDetectionSneakLightMod`.
    pub light_mod: f32,
    /// `fSneakLightExteriorMult`.
    pub light_exterior_mult: f32,
    /// `fSneakLightMoveMult`, `fSneakLightRunMult`.
    pub light_move_mult: f32,
    pub light_run_mult: f32,
    /// `fSneakMaxDistance`, `fSneakExteriorDistanceMult`.
    pub max_distance: f32,
    pub exterior_distance_mult: f32,
    /// `fSneakDistanceAttenuationExponent`.
    pub exponent: f32,
    /// `fSneakSoundsMult`, `fSneakSoundLosMult`, `fSneakRunningMult`.
    pub sounds_mult: f32,
    pub sound_los_mult: f32,
    pub running_mult: f32,
    /// `fSneakEquippedWeightBase`, `fSneakEquippedWeightMult`.
    pub weight_base: f32,
    pub weight_mult: f32,
    /// `fSneakAlertMod`: added for a detector already in a fight.
    pub alert_mod: f32,
    /// `fSneakPerceptionSkillMin`, `fSneakPerceptionSkillMax`.
    pub perception: (f32, f32),
    /// `fPlayerDetectionSneakBase`, `fPlayerDetectionSneakMult`.
    pub player_sneak: (f32, f32),
    /// `fDetectionViewCone`, in radians (the whole cone).
    pub view_cone: f32,
    /// `fCombatSneak1HSwordMult` (and dagger, axe, mace: one value in
    /// the masters), `fCombatSneak2HSwordMult` (and axe),
    /// `fCombatSneakBowMult`, `fCombatSneakCrossbowMult`,
    /// `fCombatSneakHandMult`.
    pub one_hand: f32,
    pub two_hand: f32,
    pub bow: f32,
    pub crossbow: f32,
    pub hand: f32,
}

impl Default for DetectionSettings {
    fn default() -> Self {
        DetectionSettings {
            base: -15.0,
            skill_mult: 0.5,
            light_mult: 0.33,
            light_mod: 15.0,
            light_exterior_mult: 0.5,
            light_move_mult: 0.01,
            light_run_mult: 0.2,
            max_distance: 2500.0,
            exterior_distance_mult: 2.1,
            exponent: 2.0,
            sounds_mult: 1.0,
            sound_los_mult: 0.3,
            running_mult: 2.0,
            weight_base: 12.0,
            weight_mult: 0.5,
            alert_mod: 0.0,
            perception: (0.0, 100.0),
            player_sneak: (10.0, 0.4),
            view_cone: 190f32.to_radians(),
            one_hand: 3.0,
            two_hand: 2.0,
            bow: 2.0,
            crossbow: 2.0,
            hand: 2.0,
        }
    }
}

impl DetectionSettings {
    /// Reads the settings once (never in a frame).
    pub fn from_world(world: &World<'_>) -> DetectionSettings {
        let d = DetectionSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fSneakBaseValue",
                "fSneakSkillMult",
                "fSneakLightMult",
                "fDetectionSneakLightMod",
                "fSneakLightExteriorMult",
                "fSneakLightMoveMult",
                "fSneakLightRunMult",
                "fSneakMaxDistance",
                "fSneakExteriorDistanceMult",
                "fSneakDistanceAttenuationExponent",
                "fSneakSoundsMult",
                "fSneakSoundLosMult",
                "fSneakRunningMult",
                "fSneakEquippedWeightBase",
                "fSneakEquippedWeightMult",
                "fSneakAlertMod",
                "fSneakPerceptionSkillMin",
                "fSneakPerceptionSkillMax",
                "fDetectionViewCone",
                "fCombatSneak1HSwordMult",
                "fCombatSneak2HSwordMult",
                "fCombatSneakBowMult",
                "fCombatSneakCrossbowMult",
                "fCombatSneakHandMult",
                "fPlayerDetectionSneakBase",
                "fPlayerDetectionSneakMult",
            ],
        );
        let v: Vec<Option<f32>> = raw
            .iter()
            .map(|b| b.map(f32::from_le_bytes).filter(|x| x.is_finite()))
            .collect();
        let any = |i: usize, x: f32| v[i].unwrap_or(x);
        let pos = |i: usize, x: f32| v[i].filter(|v| *v >= 0.0).unwrap_or(x);
        DetectionSettings {
            base: any(0, d.base),
            skill_mult: pos(1, d.skill_mult),
            light_mult: pos(2, d.light_mult),
            light_mod: any(3, d.light_mod),
            light_exterior_mult: pos(4, d.light_exterior_mult),
            light_move_mult: pos(5, d.light_move_mult),
            light_run_mult: pos(6, d.light_run_mult),
            max_distance: v[7].filter(|x| *x > 0.0).unwrap_or(d.max_distance),
            exterior_distance_mult: v[8]
                .filter(|x| *x > 0.0)
                .unwrap_or(d.exterior_distance_mult),
            exponent: pos(9, d.exponent).min(16.0),
            sounds_mult: pos(10, d.sounds_mult),
            sound_los_mult: pos(11, d.sound_los_mult),
            running_mult: pos(12, d.running_mult),
            weight_base: pos(13, d.weight_base),
            weight_mult: pos(14, d.weight_mult),
            alert_mod: any(15, d.alert_mod),
            perception: (any(16, d.perception.0), any(17, d.perception.1)),
            view_cone: pos(18, d.view_cone.to_degrees()).min(360.0).to_radians(),
            one_hand: pos(19, d.one_hand),
            two_hand: pos(20, d.two_hand),
            bow: pos(21, d.bow),
            crossbow: pos(22, d.crossbow),
            hand: pos(23, d.hand),
            player_sneak: (any(24, d.player_sneak.0), pos(25, d.player_sneak.1)),
        }
    }

    /// What the player's Sneak `skill` counts as in detection, before
    /// its perks (see the module docs).
    pub fn player_skill(&self, skill: f32) -> f32 {
        let (base, mult) = self.player_sneak;
        let counts = base + mult * skill;
        if counts.is_nan() {
            return 0.0;
        }
        counts.clamp(0.0, 1e6)
    }

    /// How far anything is noticed.
    pub fn reach(&self, exterior: bool) -> f32 {
        if exterior {
            self.max_distance * self.exterior_distance_mult
        } else {
            self.max_distance
        }
    }

    /// What a sneak attack with `weapon` (fists without one) multiplies
    /// before perks.
    pub fn sneak_attack(&self, weapon: Option<&WeaponInfo>) -> f32 {
        match weapon.map(|w| w.animation_type) {
            None => self.hand,
            Some(ANIM_BOW) => self.bow,
            Some(ANIM_CROSSBOW) => self.crossbow,
            Some(ANIM_TWO_HAND_SWORD | ANIM_TWO_HAND_AXE) => self.two_hand,
            Some(_) => self.one_hand,
        }
    }
}

/// The one who may be noticed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sneaker {
    pub sneaking: bool,
    pub moving: bool,
    pub running: bool,
    /// The light on it, 0 (dark) to 100 and above (daylight), after its
    /// perks.
    pub light: f32,
    /// Its Sneak as detection counts it
    /// ([`DetectionSettings::player_skill`]), after its perks.
    pub skill: f32,
    /// The weight of what it wears.
    pub weight: f32,
    /// What its perks make of the noise of its movement (1: nothing).
    pub noise_mult: f32,
    /// It cannot be seen; it is still heard (UESP "Skyrim:Invisibility
    /// (effect)").
    pub invisible: bool,
}

impl Default for Sneaker {
    fn default() -> Self {
        Sneaker {
            sneaking: false,
            moving: false,
            running: false,
            light: DEFAULT_LIGHT,
            skill: 15.0,
            weight: 0.0,
            noise_mult: 1.0,
            invisible: false,
        }
    }
}

/// How the detector stands to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sight {
    pub distance: f32,
    /// Nothing solid between the detector's eyes and it.
    pub line: bool,
    /// It is inside the detector's view cone.
    pub in_cone: bool,
    pub exterior: bool,
    /// The detector's Sneak skill (what it perceives with).
    pub detector_skill: f32,
    /// The detector fights already.
    pub alert: bool,
}

/// How much `s` notices of `t`: detected above zero. See the module
/// docs.
pub fn detection_level(set: &DetectionSettings, t: &Sneaker, s: &Sight) -> f32 {
    let reach = set.reach(s.exterior);
    if !(s.distance.is_finite() && s.distance < reach) {
        return f32::NEG_INFINITY;
    }
    // Unseen and making no noise, there is nothing to notice.
    // TODO(unverified): that arm's length still gives one away.
    if t.invisible && !t.moving && s.distance > POINT_BLANK {
        return f32::NEG_INFINITY;
    }
    let seen = s.line && s.in_cone && !t.invisible;
    // Upright in plain view, or upright at arm's length whichever way
    // the detector faces: noticed.
    if !t.sneaking && (seen || s.distance <= POINT_BLANK) {
        return f32::INFINITY;
    }
    let fade = ((reach - s.distance.max(0.0)) / reach).powf(set.exponent);
    let mut level = rest_level(set, t, s);
    if seen {
        let mut light = (set.light_mod + t.light.max(0.0)) * set.light_mult;
        let moving = if t.moving { set.light_move_mult } else { 0.0 };
        let running = if t.running { set.light_run_mult } else { 0.0 };
        light *= 1.0 + moving + running;
        if s.exterior {
            light *= set.light_exterior_mult;
        }
        level += light * fade;
    }
    if t.moving {
        let mut noise = set.weight_base + set.weight_mult * t.weight.max(0.0);
        if t.running {
            noise *= set.running_mult;
        }
        noise *= set.sounds_mult * t.noise_mult.max(0.0);
        if !s.line {
            noise *= set.sound_los_mult;
        }
        level += noise * fade;
    }
    level
}

/// The part of [`detection_level`] that is there with nothing to notice:
/// `fSneakBaseValue` and the two skills.
pub fn rest_level(set: &DetectionSettings, t: &Sneaker, s: &Sight) -> f32 {
    let (lo, hi) = set.perception;
    let perception = lo + (hi - lo) * (s.detector_skill / 100.0).clamp(0.0, 1.0);
    let stealth = if t.sneaking { t.skill.max(0.0) } else { 0.0 };
    let mut level = set.base + (perception - stealth) * set.skill_mult;
    if s.alert {
        level += set.alert_mod;
    }
    level
}

/// The share of the way from the rest level to detection that light,
/// noise and sight have to cover for one to have noticed something.
/// TODO(unverified): the CK wiki "Category:Detection" puts the alert
/// state at a detection above 0 that its stealth points still absorb;
/// there are no stealth points here, and half of the way stands in.
pub const ALERT_SHARE: f32 = 0.5;

/// Whether what `t` shows and sounds like lifts the detector's `level`
/// far enough over its rest level ([`rest_level`]) to be alert. Never for
/// one that gives it nothing to notice, whatever the skills.
pub fn noticing(set: &DetectionSettings, t: &Sneaker, s: &Sight, level: f32) -> bool {
    let rest = rest_level(set, t, s);
    level > rest && level >= rest * (1.0 - ALERT_SHARE)
}

/// What the ambient lines ([`sky_runtime::ambient`]) need to know of how
/// an actor stands to the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stance {
    /// The actor fights the player.
    pub fights_player: bool,
    /// It fights someone else.
    pub fights_other: bool,
    /// It has detected the player.
    pub detects: bool,
    /// It fights the player and has not sensed it for a while.
    pub lost: bool,
    /// Light, noise or sight give it something to notice ([`noticing`]).
    pub noticing: bool,
}

/// The mood of an actor that stands as `s`; `would_fight` says whether it
/// would fight the player on sight (its aggression and how it regards it,
/// and nothing holding it back), asked only when it matters.
///
/// - fighting the player: combat; not having sensed it for a while: lost;
/// - fighting someone else: calm (as far as the player goes);
/// - one that would fight the player and has detected it, before it has
///   taken it as its target (a moment): combat already, so that no line of
///   giving up or of mere noticing comes in between;
/// - one that would fight it, has not detected it and is [`noticing`]
///   something: alert; anything else: calm.
pub fn mood(s: &Stance, would_fight: impl FnOnce() -> bool) -> Mood {
    if s.fights_player {
        return if !s.detects && s.lost {
            Mood::Lost
        } else {
            Mood::Combat
        };
    }
    if s.fights_other || !(s.detects || s.noticing) || !would_fight() {
        return Mood::Calm;
    }
    if s.detects { Mood::Combat } else { Mood::Alert }
}

/// The stealth meter of a detector at `level` whose rest level
/// ([`rest_level`]) is `rest`: 0 while there is nothing to notice, 1 once
/// detected, and the share of the way between. One whose rest level is
/// detection already has no way between.
///
/// TODO(unverified): that the original's meter rises evenly from the rest
/// level.
pub fn meter(rest: f32, level: f32) -> f32 {
    if level > 0.0 {
        return 1.0;
    }
    if !(rest < 0.0 && rest.is_finite() && level.is_finite()) {
        return 0.0;
    }
    ((level - rest) / -rest).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stance() -> Stance {
        Stance {
            fights_player: false,
            fights_other: false,
            detects: false,
            lost: false,
            noticing: false,
        }
    }

    #[test]
    fn an_enemy_that_has_noticed_the_player_and_does_not_fight_is_alert() {
        let enemy = || true;
        assert_eq!(mood(&stance(), enemy), Mood::Calm);
        let half = Stance {
            noticing: true,
            ..stance()
        };
        assert_eq!(mood(&half, enemy), Mood::Alert);
        // Not an enemy, or busy with someone else.
        assert_eq!(mood(&half, || false), Mood::Calm);
        let busy = Stance {
            fights_other: true,
            ..half
        };
        assert_eq!(mood(&busy, enemy), Mood::Calm);
        // Once detected it is about to fight: no line of calming down
        // comes between the notice and the fight.
        let seen = Stance {
            detects: true,
            noticing: true,
            ..stance()
        };
        assert_eq!(mood(&seen, enemy), Mood::Combat);
        assert_eq!(mood(&seen, || false), Mood::Calm);
    }

    #[test]
    fn the_enemy_check_is_not_made_for_the_calm_and_the_fighting() {
        let never = || -> bool { panic!("asked") };
        assert_eq!(mood(&stance(), never), Mood::Calm);
        let fight = Stance {
            fights_player: true,
            detects: true,
            ..stance()
        };
        assert_eq!(mood(&fight, never), Mood::Combat);
    }

    #[test]
    fn a_fight_the_player_slipped_out_of_is_lost_until_it_is_sensed_again() {
        let lost = Stance {
            fights_player: true,
            lost: true,
            ..stance()
        };
        assert_eq!(mood(&lost, || true), Mood::Lost);
        // Not sensing it for a moment is still a fight.
        let far = Stance {
            lost: false,
            ..lost
        };
        assert_eq!(mood(&far, || true), Mood::Combat);
        let found = Stance {
            detects: true,
            ..lost
        };
        assert_eq!(mood(&found, || true), Mood::Combat);
    }

    fn sight(distance: f32) -> Sight {
        Sight {
            distance,
            line: true,
            in_cone: true,
            exterior: false,
            detector_skill: 15.0,
            alert: false,
        }
    }

    fn sneaker() -> Sneaker {
        Sneaker {
            sneaking: true,
            ..Sneaker::default()
        }
    }

    #[test]
    fn nothing_is_noticed_of_a_hidden_motionless_player_whatever_the_skills() {
        let set = DetectionSettings::default();
        let behind = Sight {
            in_cone: false,
            ..sight(1400.0)
        };
        for t in [Sneaker::default(), sneaker()] {
            for skill in [0.0, 15.0, 100.0] {
                let s = Sight {
                    detector_skill: skill,
                    ..behind
                };
                let level = detection_level(&set, &t, &s);
                assert!(!noticing(&set, &t, &s, level), "{skill} {level}");
            }
        }
        // Steps far off are too little, close ones are noticed.
        let steps = Sneaker {
            moving: true,
            ..Sneaker::default()
        };
        let level = detection_level(&set, &steps, &behind);
        assert!(!noticing(&set, &steps, &behind, level), "{level}");
        let run = Sneaker {
            running: true,
            ..steps
        };
        let near = Sight {
            line: true,
            ..Sight {
                distance: 500.0,
                ..behind
            }
        };
        let level = detection_level(&set, &run, &near);
        assert!(noticing(&set, &run, &near, level), "{level}");
        assert!(!noticing(&set, &run, &near, f32::NEG_INFINITY));
    }

    #[test]
    fn footsteps_are_the_settings_weight_terms_sneaking_or_not() {
        let set = DetectionSettings::default();
        let behind = Sight {
            in_cone: false,
            ..sight(500.0)
        };
        for sneaking in [true, false] {
            let walk = Sneaker {
                sneaking,
                moving: true,
                weight: 20.0,
                skill: 15.0,
                ..Sneaker::default()
            };
            // -15 + (15 - stealth) x 0.5 + (12 + 0.5 x 20) x 0.64.
            let skill = if sneaking { 0.0 } else { 7.5 };
            let level = detection_level(&set, &walk, &behind);
            assert!(
                (level - (-15.0 + skill + 22.0 * 0.64)).abs() < 1e-3,
                "{sneaking} {level}"
            );
        }
        // Running adds its light on top of moving's.
        let run = Sneaker {
            moving: true,
            running: true,
            ..sneaker()
        };
        let level = detection_level(&set, &run, &sight(500.0));
        let light = 65.0 * 0.33 * (1.0 + 0.01 + 0.2);
        assert!(
            (level - (-15.0 + (light + 24.0) * 0.64)).abs() < 1e-3,
            "{level}"
        );
    }

    #[test]
    fn upright_in_view_is_noticed_as_far_as_anything_is() {
        let set = DetectionSettings::default();
        let t = Sneaker::default();
        assert!(detection_level(&set, &t, &sight(2400.0)) > 0.0);
        assert!(detection_level(&set, &t, &sight(2600.0)) < 0.0);
        // Outdoors the reach is 2.1 times as far.
        let far = Sight {
            exterior: true,
            ..sight(5000.0)
        };
        assert!(detection_level(&set, &t, &far) > 0.0);
        // Behind a wall, standing still: nothing to notice.
        let hidden = Sight {
            line: false,
            ..sight(300.0)
        };
        assert!(detection_level(&set, &t, &hidden) < 0.0);
        // Running behind its back, close: heard.
        let behind = Sight {
            in_cone: false,
            ..sight(200.0)
        };
        let running = Sneaker {
            moving: true,
            running: true,
            ..t
        };
        assert!(detection_level(&set, &running, &behind) > 0.0);
        // Far away the same steps fade out.
        assert!(
            detection_level(
                &set,
                &running,
                &Sight {
                    in_cone: false,
                    ..sight(2000.0)
                }
            ) < 0.0
        );
    }

    #[test]
    fn sneaking_hides_by_light_distance_and_skill() {
        let set = DetectionSettings::default();
        let lit = Sneaker {
            light: 80.0,
            ..sneaker()
        };
        let dark = Sneaker {
            light: 5.0,
            ..sneaker()
        };
        // In the light, in front of it: seen up close, not from afar.
        assert!(detection_level(&set, &lit, &sight(200.0)) > 0.0);
        assert!(detection_level(&set, &lit, &sight(1800.0)) < 0.0);
        // In the dark it comes close unseen.
        assert!(detection_level(&set, &dark, &sight(200.0)) < 0.0);
        // Behind its back the light does not matter.
        let behind = Sight {
            in_cone: false,
            ..sight(100.0)
        };
        assert!(detection_level(&set, &lit, &behind) < 0.0);
        // The level by hand: -15 + (15 - 15) x 0.5 + (15 + 80) x 0.33 x
        // ((2500 - 500) / 2500)^2.
        let level = detection_level(&set, &lit, &sight(500.0));
        assert!(
            (level - (-15.0 + 95.0 * 0.33 * 0.64)).abs() < 1e-3,
            "{level}"
        );
        // Skill: 100 against 15 takes 42.5 off.
        let master = Sneaker {
            skill: 100.0,
            ..lit
        };
        let l2 = detection_level(&set, &master, &sight(500.0));
        assert!((level - l2 - 42.5).abs() < 1e-3);
        // A sharper detector notices more.
        let sharp = Sight {
            detector_skill: 100.0,
            ..sight(500.0)
        };
        assert!(detection_level(&set, &lit, &sharp) > level);
        // Running while sneaking: seen better and heard, more in armor.
        let run = Sneaker {
            moving: true,
            running: true,
            ..dark
        };
        let still = detection_level(&set, &dark, &sight(300.0));
        let moving = detection_level(&set, &run, &sight(300.0));
        assert!(moving > still);
        let heavy = Sneaker {
            weight: 60.0,
            ..run
        };
        assert!(detection_level(&set, &heavy, &sight(300.0)) > moving);
        // Muffled, the armor is silent.
        let muffled = Sneaker {
            noise_mult: 0.0,
            ..heavy
        };
        assert!(detection_level(&set, &muffled, &sight(300.0)) < moving);
    }

    #[test]
    fn the_meter_opens_from_the_rest_level_to_detection() {
        assert_eq!(meter(-15.0, 3.0), 1.0);
        assert_eq!(meter(-15.0, f32::INFINITY), 1.0);
        assert_eq!(meter(-15.0, f32::NEG_INFINITY), 0.0);
        assert_eq!(meter(-15.0, -30.0), 0.0);
        assert_eq!(meter(-15.0, -15.0), 0.0);
        assert!((meter(-20.0, -5.0) - 0.75).abs() < 1e-6);
        // Detecting at rest: hidden or detected, nothing between.
        for rest in [0.0, 5.0] {
            assert_eq!(meter(rest, -1.0), 0.0);
            assert_eq!(meter(rest, 0.0), 0.0);
            assert_eq!(meter(rest, rest + 1.0), 1.0);
        }
        for bad in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            assert_eq!(meter(bad, -1.0), 0.0, "{bad}");
        }
        assert_eq!(meter(-15.0, f32::NAN), 0.0);
    }

    #[test]
    fn the_players_sneak_counts_as_a_base_and_a_share() {
        let set = DetectionSettings::default();
        assert_eq!(set.player_skill(0.0), 10.0);
        assert_eq!(set.player_skill(15.0), 16.0);
        assert_eq!(set.player_skill(100.0), 50.0);
        assert_eq!(set.player_skill(-100.0), 0.0);
        assert_eq!(set.player_skill(f32::NAN), 0.0);
        let odd = DetectionSettings {
            player_sneak: (0.0, 1e38),
            ..set
        };
        assert_eq!(odd.player_skill(1e30), 1e6);
    }

    #[test]
    fn sneak_attack_multipliers_by_weapon() {
        let set = DetectionSettings::default();
        let w = |animation_type| WeaponInfo {
            animation_type,
            ..WeaponInfo::default()
        };
        assert_eq!(set.sneak_attack(None), 2.0);
        assert_eq!(set.sneak_attack(Some(&w(1))), 3.0);
        assert_eq!(set.sneak_attack(Some(&w(2))), 3.0);
        assert_eq!(set.sneak_attack(Some(&w(ANIM_TWO_HAND_SWORD))), 2.0);
        assert_eq!(set.sneak_attack(Some(&w(ANIM_BOW))), 2.0);
        assert_eq!(set.sneak_attack(Some(&w(ANIM_CROSSBOW))), 2.0);
    }
}
