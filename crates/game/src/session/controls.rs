//! What the scripts take from the player ([`PlayerControls`]) as the
//! session applies it: which actions a taken control stops, the fade's
//! clock and the limited view from a seat.
//!
//! The view's limit is the `SittingAngleLimit` global (the default object
//! `SALT`, `Skyrim.esm` `0x07F8F0`, UESP "Skyrim Mod:Mod File
//! Format/DOBJ"), in radians by the opening's own script ("150 degrees"
//! beside 2.618); 0 lifts it. TODO(unverified): that it holds whenever the
//! global is set, that it is to each side of the way the seated rider faces
//! now (on a vehicle) or faced when first seen (elsewhere), that the pitch
//! is free, and that the view keeps its turn against the seat when a ride
//! begins.

use sky_render::GradeChange;

use crate::sink::RenderSink;
use std::f32::consts::{PI, TAU};

use sky_loadorder::GlobalFormId;
use sky_runtime::player_controls::PlayerControls;

use super::Session;
use crate::audio::AudioOut;
use crate::keys::KeyAction;
use crate::settings::BRIGHTNESS;

/// `SittingAngleLimit` in `Skyrim.esm`.
pub const SITTING_ANGLE_LIMIT: GlobalFormId = GlobalFormId(0x0007_F8F0);

/// The game setting said when a taken control is tried.
const DISABLED_SETTING: &str = "sCharGenControlsDisabled";

impl<A: AudioOut> Session<A> {
    /// What the player may do now (everything without scripts).
    pub fn player_controls(&self) -> PlayerControls {
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        rt.map_or_else(Default::default, |rt| rt.player_controls())
    }

    /// Whether a taken control stops `action`; says so where character
    /// generation asks for it. Letting a button go always passes.
    pub(super) fn stopped(&mut self, action: KeyAction) -> bool {
        // The dead open no menu that would hold off the reload.
        use KeyAction as K;
        if self.turn.is_dead()
            && matches!(
                action,
                K::Inventory | K::Magic | K::Favorites | K::Hotkey(_) | K::Skills | K::Tween
            )
        {
            return true;
        }
        let c = self.player_controls();
        let allowed = allows(&c, action);
        if !allowed && c.say_disabled {
            self.say_disabled();
        }
        !allowed
    }

    pub(super) fn say_disabled(&mut self) {
        let text = self
            .names
            .as_ref()
            .and_then(|n| n.setting_texts(&self.world, &[DISABLED_SETTING]).pop())
            .flatten()
            .unwrap_or_else(|| "Your controls are disabled.".to_owned());
        self.notify(&text);
    }

    /// The black a script's fade, or a new game not started yet, asks for.
    pub(super) fn script_fade(&self) -> f32 {
        if self.play.opening_wanted {
            return 1.0;
        }
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        rt.map_or(0.0, |rt| rt.fade_level())
    }

    /// Shows the running image space modifiers: every frame, so that none
    /// is left of a game that is gone.
    pub(super) fn update_screen_look(&self, render: &mut dyn RenderSink) {
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let change = rt.and_then(|rt| rt.screen_look()).map(|l| GradeChange {
            saturation: l.saturation,
            brightness: l.brightness,
            contrast: l.contrast,
            tint: l.tint,
            fade: l.fade,
        });
        render.set_grade_change(brightened(change, self.settings.get(BRIGHTNESS)));
    }

    /// The frame's part: what was just taken is let go, the fade goes on
    /// and the view stays within the seat's limit.
    pub(super) fn update_player_controls(&mut self, dt: f32) {
        let now = self.player_controls();
        let had = std::mem::replace(&mut self.had_controls, now);
        if had.fighting && !now.fighting {
            self.let_go();
        }
        if !now.movement || now.ai_driven {
            self.play.auto_move = false;
        }
        if !now.sneaking && self.sneaking {
            self.sneaking = false;
            if let Some(ai) = self.ai.as_mut() {
                ai.driver.combat.player.sneaking = false;
            }
        }
        // A destination loading: its fade and its heading come after.
        if self.travel.is_waiting() || self.play.teleport.is_some() {
            return;
        }
        self.take_forced_view();
        let first_person = !self.view.third_person;
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        rt.advance_fade(dt);
        rt.advance_modifiers(dt);
        rt.advance_script_effects(dt);
        let limit = rt
            .global(SITTING_ANGLE_LIMIT)
            .filter(|l| l.is_finite() && *l > 0.0);
        let riding = rt.vehicle_of(rt.player()).is_some();
        if limit.is_none() && !riding && !rt.sitting_turn_waits() {
            rt.set_seat_heading(None);
            return;
        }
        // A rider's seat turns with its vehicle; elsewhere the seat keeps
        // the heading it was first seen with.
        let seat = self
            .ride_heading
            .map(|r| r.0)
            .or_else(|| rt.seat_heading())
            .unwrap_or(self.camera.yaw);
        rt.set_seat_heading((limit.is_some() || riding).then_some(seat));
        // In third person the camera does not turn (the wiki). Degrees
        // to the right: -90 looks left (the wiki's example).
        if let Some(degrees) = rt.take_sitting_turn()
            && first_person
        {
            self.camera.yaw = seat - degrees.to_radians();
        }
        if let Some(limit) = limit
            && first_person
        {
            self.camera.yaw = within(self.camera.yaw, seat, limit);
        }
    }
}

impl<A: AudioOut> Session<A> {
    /// `Game.ForceFirstPerson` and `ForceThirdPerson`. No third person while
    /// the view is someone else's: a ride, a killmove, the player down or
    /// dead. TODO(unverified): what the original does then.
    fn take_forced_view(&mut self) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let Some(third) = rt.take_forced_view() else {
            return;
        };
        let me = rt.player();
        let killmove = self.ai.as_ref().is_some_and(|ai| {
            let mut moves = ai.driver.combat.killmoves().iter();
            moves.any(|k| k.attacker == me || k.victim == me)
        });
        let taken = rt.vehicle_of(me).is_some() || rt.is_bleeding_out(me) || rt.is_dead(me);
        if third && (taken || killmove) {
            return;
        }
        if self.view.third_person != third {
            self.view.third_person = third;
            self.log_view();
        }
    }
}

/// Whether the controls let `action` through.
fn allows(c: &PlayerControls, action: KeyAction) -> bool {
    use KeyAction as K;
    match action {
        K::Jump | K::ToggleWalk | K::AutoMove | K::Steer => c.movement && !c.ai_driven,
        K::Button { down: true, .. }
        | K::PowerAttack
        | K::DualAttack { .. }
        | K::NextWeapon
        | K::NextSpell
        | K::Shout(true)
        | K::Ready => c.fighting,
        K::Sneak => c.sneaking,
        K::Activate => c.activate,
        // The pause key is left: the system page stays in reach.
        // TODO(unverified): the wiki names it with the menus.
        K::Inventory
        | K::Magic
        | K::Favorites
        | K::Wait
        | K::Hotkey(_)
        | K::Skills
        | K::Tween
        | K::Map
        | K::Journal => c.menu,
        K::TogglePov => c.cam_switch,
        _ => true,
    }
}

/// `yaw` kept within `limit` radians of `seat`.
fn within(yaw: f32, seat: f32, limit: f32) -> f32 {
    let off = (yaw - seat + PI).rem_euclid(TAU) - PI;
    if off.abs() <= limit {
        yaw
    } else {
        seat + off.clamp(-limit, limit)
    }
}

/// The modifiers' change with the player's brightness on it: the middle of
/// the slider leaves the picture as it is.
fn brightened(change: Option<GradeChange>, slider: f32) -> Option<GradeChange> {
    let factor = 0.5 + slider;
    if factor == 1.0 {
        return change;
    }
    let mut change = change.unwrap_or(GradeChange {
        saturation: [1.0, 0.0],
        brightness: [1.0, 0.0],
        contrast: [1.0, 0.0],
        tint: [0.0; 4],
        fade: [0.0; 4],
    });
    change.brightness = change.brightness.map(|v| v * factor);
    Some(change)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_multiplies_the_modifiers_and_the_middle_changes_nothing() {
        assert_eq!(brightened(None, 0.5), None);
        let change = brightened(None, 1.0).expect("a change");
        assert_eq!(change.brightness, [1.5, 0.0]);
        let under = GradeChange {
            brightness: [2.0, 0.5],
            ..change
        };
        let dim = brightened(Some(under), 0.0).expect("a change");
        assert_eq!(dim.brightness, [1.0, 0.25]);
    }

    #[test]
    fn each_control_stops_its_keys_and_leaves_the_rest() {
        use KeyAction as K;
        let all = PlayerControls::default();
        let keys = [
            K::Jump,
            K::Ready,
            K::TogglePov,
            K::Sneak,
            K::Inventory,
            K::Activate,
        ];
        let without = [
            PlayerControls {
                movement: false,
                ..all
            },
            PlayerControls {
                fighting: false,
                ..all
            },
            PlayerControls {
                cam_switch: false,
                ..all
            },
            PlayerControls {
                sneaking: false,
                ..all
            },
            PlayerControls { menu: false, ..all },
            PlayerControls {
                activate: false,
                ..all
            },
        ];
        for (i, c) in without.iter().enumerate() {
            for (j, &key) in keys.iter().enumerate() {
                assert_eq!(allows(c, key), i != j, "control {i}, key {key:?}");
            }
            let up = K::Button {
                left: false,
                down: false,
            };
            for free in [up, K::Shout(false), K::Pause, K::QuickLoad] {
                assert!(allows(c, free), "control {i}, {free:?}");
            }
        }
    }

    #[test]
    fn the_view_stops_at_the_limit_either_way_and_across_the_wrap() {
        assert_eq!(within(0.5, 0.0, 1.0), 0.5);
        assert_eq!(within(2.0, 0.0, 1.0), 1.0);
        assert_eq!(within(-2.0, 0.0, 1.0), -1.0);
        assert_eq!(within(-3.0, 3.0, 1.0), -3.0);
        assert!((within(0.0, 3.0, 1.0) - 2.0).abs() < 1e-6);
    }
}
