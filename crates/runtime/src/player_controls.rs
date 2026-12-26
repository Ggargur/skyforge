//! What scripts take from the player and give back: the controls,
//! character generation's locks, restraint, the first person arms, the
//! HUD's cart mode, the screen fade and the view from a seat.
//!
//! There is one set of flags, not one per script: the functions take no
//! owner, so any `EnablePlayerControls` gives a control back whoever held
//! it off. Only the point of view is held per system (`aiDisablePOVType`,
//! "what system is disabling POV": script or werewolf). A `true` argument
//! names a control to take or give back; `false` leaves it as it is (the
//! opening's own scripts rely on it). TODO(unverified): that no hold is
//! counted per caller; the public pages describe none.
//!
//! Sources: the Creation Kit wiki's pages for each function
//! (`DisablePlayerControls`, `EnablePlayerControls`, `SetInChargen`,
//! `SetRestrained`, `SetHudCartMode`, `FadeOutGame`,
//! `SetSittingRotation`), the shipped script sources. `ForceFirstPerson`
//! and `ForceThirdPerson` (`Game.psc`: "make the player go to" that camera
//! mode) ask the game once; the player's own switch goes on as before.
//! `SetPlayerAIDriven`
//! (`abAIDriven`, true by default) flags the player as run by the AI, so
//! that packages can run on it (the wiki's page, read as a web search's
//! excerpt).

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::image_space::MAX_MODIFIERS;
use crate::natives::{Native, boolean, float, int, lock, this_form};
use crate::runtime::Runtime;
use crate::state::State;

/// The bits of [`ControlsState::disabled`], in the order of the
/// parameters of `DisablePlayerControls` (camera switching is apart, in
/// [`ControlsState::pov_off`]).
pub const MOVEMENT: u8 = 1;
pub const FIGHTING: u8 = 1 << 1;
pub const LOOKING: u8 = 1 << 2;
pub const SNEAKING: u8 = 1 << 3;
pub const MENU: u8 = 1 << 4;
pub const ACTIVATE: u8 = 1 << 5;
pub const JOURNAL_TABS: u8 = 1 << 6;
/// The POV systems there are: script (0) and werewolf (1).
pub const POV_TYPES: u8 = 2;
/// The bits of [`ControlsState::chargen`].
pub const NO_SAVING: u8 = 1;
pub const NO_WAITING: u8 = 1 << 1;
pub const SHOW_DISABLED: u8 = 1 << 2;
/// Actors kept restrained at most.
pub const MAX_RESTRAINED: usize = 1024;
/// The longest a fade waits or takes, seconds.
pub const MAX_FADE_SECONDS: f32 = 3600.0;
/// The HUD movie's modes.
pub const CART_MODE: &str = "CartMode";
pub const MOVEMENT_DISABLED_MODE: &str = "MovementDisabled";

/// A `FadeOutGame` under way, or a black screen it left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    /// To the colour (else back from it).
    pub out: bool,
    pub white: bool,
    /// Seconds before it starts, and its length.
    pub before: f32,
    pub duration: f32,
    pub elapsed: f32,
}

impl Fade {
    /// How much of the screen the colour covers, 0 to 1.
    pub fn level(&self) -> f32 {
        let t = self.elapsed - self.before;
        let done = if t < 0.0 {
            0.0
        } else if t >= self.duration {
            1.0
        } else {
            t / self.duration
        };
        if self.out { done } else { 1.0 - done }
    }
}

/// Everything here, as kept and as saved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlsState {
    /// The controls taken ([`MOVEMENT`] and the rest).
    pub disabled: u8,
    /// Camera switching taken, one bit per POV type.
    pub pov_off: u8,
    pub chargen: u8,
    pub restrained: BTreeSet<GlobalFormId>,
    pub hide_arms: bool,
    pub hud_cart: bool,
    /// Movement was taken while the HUD was in cart mode: cart mode is
    /// lost until movement is back (the wiki's note).
    pub cart_lost: bool,
    pub fade: Option<Fade>,
    /// The heading (the camera's yaw, radians) the seat faces, as the
    /// game first saw it.
    pub seat: Option<f32>,
    /// `SetPlayerAIDriven`: the player is run by its packages.
    pub ai_driven: bool,
    /// `SetSittingRotation` degrees the game has not turned the view by.
    /// Not saved: taken on the frame it is asked.
    pub turn: Option<f32>,
    /// `ForceThirdPerson` (true) or `ForceFirstPerson` (false) the game
    /// has not taken. Not saved, as `turn`.
    pub view: Option<bool>,
    /// The image space modifiers running ([`crate::image_space`]), oldest
    /// first.
    pub modifiers: Vec<crate::image_space::Modifier>,
}

impl ControlsState {
    /// Whether a save may hold this: what a decoder refuses (duplicates of
    /// a restrained actor are refused as it reads them).
    pub fn check(&self) -> Result<(), String> {
        if self.disabled >= 1 << 7 || self.pov_off >= 1 << POV_TYPES || self.chargen >= 1 << 3 {
            return Err("unknown control flags".into());
        }
        if self.restrained.len() > MAX_RESTRAINED {
            return Err(format!("{} actors restrained", self.restrained.len()));
        }
        let time = |t: f32| (0.0..=MAX_FADE_SECONDS * 2.0).contains(&t);
        if self
            .fade
            .is_some_and(|f| !time(f.before) || !time(f.duration) || !time(f.elapsed))
        {
            return Err("a fade's times".into());
        }
        if self.seat.is_some_and(|s| !s.is_finite()) {
            return Err("a seat's heading".into());
        }
        let m = &self.modifiers;
        if m.len() > MAX_MODIFIERS {
            return Err(format!("{} modifiers", m.len()));
        }
        let forms: BTreeSet<_> = m.iter().map(|m| m.form).collect();
        if forms.len() != m.len() || m.iter().filter(|m| m.chain).count() > 1 {
            return Err("a modifier twice".into());
        }
        m.iter().try_for_each(crate::image_space::Modifier::check)?;
        Ok(())
    }
}

/// What the player may do now (`true`: allowed) and what the screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerControls {
    pub movement: bool,
    pub fighting: bool,
    pub cam_switch: bool,
    pub looking: bool,
    pub sneaking: bool,
    pub menu: bool,
    pub activate: bool,
    pub journal_tabs: bool,
    pub saving: bool,
    pub waiting: bool,
    /// Say so when a control taken is tried.
    pub say_disabled: bool,
    pub arms: bool,
    /// The AI walks the player; its movement keys do nothing.
    pub ai_driven: bool,
    pub hud_mode: Option<&'static str>,
}

impl Default for PlayerControls {
    fn default() -> Self {
        ControlsState::default().view(false)
    }
}

impl ControlsState {
    /// `restrained`: the player is.
    fn view(&self, restrained: bool) -> PlayerControls {
        let on = |bit| self.disabled & bit == 0;
        // Taking movement takes sneaking and activating with it.
        let movement = on(MOVEMENT);
        let hud_mode = if self.hud_cart && !self.cart_lost {
            Some(CART_MODE)
        } else {
            (!movement).then_some(MOVEMENT_DISABLED_MODE)
        };
        PlayerControls {
            movement: movement && !restrained,
            fighting: on(FIGHTING),
            cam_switch: self.pov_off == 0 && !restrained,
            looking: on(LOOKING) && !restrained,
            sneaking: on(SNEAKING) && movement,
            menu: on(MENU),
            activate: on(ACTIVATE) && movement,
            journal_tabs: on(JOURNAL_TABS),
            saving: self.chargen & NO_SAVING == 0,
            waiting: self.chargen & NO_WAITING == 0,
            say_disabled: self.chargen & SHOW_DISABLED != 0,
            arms: !self.hide_arms,
            ai_driven: self.ai_driven,
            hud_mode,
        }
    }
}

impl Runtime {
    /// What the player may do now.
    pub fn player_controls(&self) -> PlayerControls {
        let st = lock(&self.shared);
        st.controls
            .view(st.controls.restrained.contains(&st.player))
    }

    /// Whether a script restrains `actor` (`Actor.SetRestrained`).
    pub fn is_restrained(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).controls.restrained.contains(&actor)
    }

    /// Tells `told` all who are restrained, without a copy for the host
    /// to keep.
    pub fn with_restrained(&self, told: impl FnOnce(&BTreeSet<GlobalFormId>)) {
        told(&lock(&self.shared).controls.restrained);
    }

    /// Changes what is kept, as the natives do (for tools and tests).
    pub fn edit_controls(&mut self, edit: impl FnOnce(&mut ControlsState)) {
        edit(&mut lock(&self.shared).controls);
    }

    /// How much of the screen a script's fade covers. TODO(unverified):
    /// a fade to white is kept as one but drawn black.
    pub fn fade_level(&self) -> f32 {
        let fade = lock(&self.shared).controls.fade;
        fade.map_or(0.0, |f| f.level())
    }

    /// The screen black until a script fades it: a new game.
    pub fn hold_black(&mut self) {
        lock(&self.shared).controls.fade = Some(Fade {
            out: true,
            white: false,
            before: 0.0,
            duration: 0.0,
            elapsed: 0.0,
        });
    }

    /// The fade's clock. A fade back that ended is dropped; a fade out
    /// stays until a script calls another. TODO(unverified): how long the
    /// original holds a screen faded out.
    pub fn advance_fade(&mut self, dt: f32) {
        let mut st = lock(&self.shared);
        let Some(f) = &mut st.controls.fade else {
            return;
        };
        f.elapsed = (f.elapsed + dt.max(0.0)).min(f.before + f.duration);
        if !f.out && f.elapsed >= f.before + f.duration {
            st.controls.fade = None;
        }
    }

    /// The heading of the seat the view is limited about.
    pub fn seat_heading(&self) -> Option<f32> {
        lock(&self.shared).controls.seat
    }

    pub fn set_seat_heading(&mut self, yaw: Option<f32>) {
        lock(&self.shared).controls.seat = yaw.filter(|y| y.is_finite());
    }

    /// Whether a `SetSittingRotation` waits.
    pub fn sitting_turn_waits(&self) -> bool {
        lock(&self.shared).controls.turn.is_some()
    }

    /// Third (true) or first person, as scripts asked, once.
    pub fn take_forced_view(&mut self) -> Option<bool> {
        lock(&self.shared).controls.view.take()
    }

    /// The degrees `SetSittingRotation` asked for, once.
    pub fn take_sitting_turn(&mut self) -> Option<f32> {
        lock(&self.shared).controls.turn.take()
    }
}

// ---------------------------------------------------------------- Natives

type Res = Result<Value, String>;

/// The eight `ab...` flags of the two calls, as (argument, bit); argument
/// 2 is camera switching.
const FLAGS: [(usize, u8); 7] = [
    (0, MOVEMENT),
    (1, FIGHTING),
    (3, LOOKING),
    (4, SNEAKING),
    (5, MENU),
    (6, ACTIVATE),
    (7, JOURNAL_TABS),
];

fn pov_bit(c: &NativeCall<'_>) -> u8 {
    let kind = int(c, 8, 0).clamp(0, i32::from(POV_TYPES) - 1);
    1 << kind
}

fn disable(st: &mut State, c: &NativeCall<'_>) -> Res {
    // The wiki's defaults, in parameter order.
    let defaults = [true, true, false, false, false, true, true, false];
    let arg = |i: usize| boolean(c, i, defaults[i]);
    let data = &mut st.controls;
    for (i, bit) in FLAGS {
        if arg(i) {
            data.disabled |= bit;
        }
    }
    if arg(2) {
        data.pov_off |= pov_bit(c);
    }
    if arg(0) && data.hud_cart {
        data.cart_lost = true;
    }
    Ok(Value::None)
}

fn enable(st: &mut State, c: &NativeCall<'_>) -> Res {
    let arg = |i: usize| boolean(c, i, true);
    let data = &mut st.controls;
    for (i, bit) in FLAGS {
        if arg(i) {
            data.disabled &= !bit;
        }
    }
    if arg(2) {
        data.pov_off &= !pov_bit(c);
    }
    if arg(0) {
        data.cart_lost = false;
    }
    Ok(Value::None)
}

fn set_in_chargen(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.controls.chargen = [NO_SAVING, NO_WAITING, SHOW_DISABLED]
        .iter()
        .enumerate()
        .filter(|&(i, _)| boolean(c, i, false))
        .fold(0, |all, (_, bit)| all | bit);
    Ok(Value::None)
}

fn set_player_ai_driven(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.controls.ai_driven = boolean(c, 0, true);
    Ok(Value::None)
}

fn show_arms(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.controls.hide_arms = !boolean(c, 0, true);
    Ok(Value::None)
}

fn set_sitting_rotation(st: &mut State, c: &NativeCall<'_>) -> Res {
    let degrees = float(c, 0, 0.0);
    st.controls.turn = degrees.is_finite().then_some(degrees.clamp(-360.0, 360.0));
    Ok(Value::None)
}

fn force_first_person(st: &mut State, _: &NativeCall<'_>) -> Res {
    st.controls.view = Some(false);
    Ok(Value::None)
}

fn force_third_person(st: &mut State, _: &NativeCall<'_>) -> Res {
    st.controls.view = Some(true);
    Ok(Value::None)
}

fn set_hud_cart_mode(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.controls.hud_cart = boolean(c, 0, true);
    st.controls.cart_lost = false;
    Ok(Value::None)
}

fn fade_out_game(st: &mut State, c: &NativeCall<'_>) -> Res {
    let seconds = |i| {
        let v = float(c, i, 0.0);
        if v.is_finite() {
            v.clamp(0.0, MAX_FADE_SECONDS)
        } else {
            0.0
        }
    };
    st.controls.fade = Some(Fade {
        out: boolean(c, 0, true),
        white: !boolean(c, 1, true),
        before: seconds(2),
        duration: seconds(3),
        elapsed: 0.0,
    });
    Ok(Value::None)
}

/// A restrained actor does not move, but goes on thinking and talking (CK
/// wiki "SetRestrained - Actor"): the player's controls read the set
/// ([`PlayerControls`]), the host's AI holds the others. Not done: the
/// page's "unflags it as unconscious" (`SetUnconscious` is not bound).
fn set_restrained(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_form(c)?;
    let set = &mut st.controls.restrained;
    if !boolean(c, 0, true) {
        set.remove(&id);
    } else if set.len() < MAX_RESTRAINED {
        set.insert(id);
    }
    Ok(Value::None)
}

macro_rules! is_enabled {
    ($name:ident, $field:ident) => {
        fn $name(st: &mut State, _: &NativeCall<'_>) -> Res {
            // Restraint is not a control taken. TODO(unverified).
            Ok(Value::Bool(st.controls.view(false).$field))
        }
    };
}
is_enabled!(movement_enabled, movement);
is_enabled!(fighting_enabled, fighting);
is_enabled!(cam_switch_enabled, cam_switch);
is_enabled!(looking_enabled, looking);
is_enabled!(sneaking_enabled, sneaking);
is_enabled!(menu_enabled, menu);
is_enabled!(activate_enabled, activate);
is_enabled!(journal_enabled, journal_tabs);

pub(crate) const NATIVES: [(&str, &str); 19] = [
    ("Game", "DisablePlayerControls"),
    ("Game", "EnablePlayerControls"),
    ("Game", "IsMovementControlsEnabled"),
    ("Game", "IsFightingControlsEnabled"),
    ("Game", "IsCamSwitchControlsEnabled"),
    ("Game", "IsLookingControlsEnabled"),
    ("Game", "IsSneakingControlsEnabled"),
    ("Game", "IsMenuControlsEnabled"),
    ("Game", "IsActivateControlsEnabled"),
    ("Game", "IsJournalControlsEnabled"),
    ("Game", "SetInChargen"),
    ("Game", "ShowFirstPersonGeometry"),
    ("Game", "SetSittingRotation"),
    ("Game", "SetHudCartMode"),
    ("Game", "FadeOutGame"),
    ("Actor", "SetRestrained"),
    ("Game", "SetPlayerAIDriven"),
    ("Game", "ForceFirstPerson"),
    ("Game", "ForceThirdPerson"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Game", "DisablePlayerControls") => disable,
        ("Game", "EnablePlayerControls") => enable,
        ("Game", "IsMovementControlsEnabled") => movement_enabled,
        ("Game", "IsFightingControlsEnabled") => fighting_enabled,
        ("Game", "IsCamSwitchControlsEnabled") => cam_switch_enabled,
        ("Game", "IsLookingControlsEnabled") => looking_enabled,
        ("Game", "IsSneakingControlsEnabled") => sneaking_enabled,
        ("Game", "IsMenuControlsEnabled") => menu_enabled,
        ("Game", "IsActivateControlsEnabled") => activate_enabled,
        ("Game", "IsJournalControlsEnabled") => journal_enabled,
        ("Game", "SetInChargen") => set_in_chargen,
        ("Game", "ShowFirstPersonGeometry") => show_arms,
        ("Game", "SetSittingRotation") => set_sitting_rotation,
        ("Game", "SetHudCartMode") => set_hud_cart_mode,
        ("Game", "FadeOutGame") => fade_out_game,
        ("Actor", "SetRestrained") => set_restrained,
        ("Game", "SetPlayerAIDriven") => set_player_ai_driven,
        ("Game", "ForceFirstPerson") => force_first_person,
        ("Game", "ForceThirdPerson") => force_third_person,
        _ => return None,
    })
}
