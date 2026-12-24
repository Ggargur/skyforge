//! What scripts do to a body and to the view: `Actor.SetAlpha`,
//! `AttachAshPile`, `SetCriticalStage` and `Game.ShakeCamera`, as
//! `Actor.psc` and `Game.psc` in the game's `Scripts.zip` describe them.
//!
//! What is kept for an actor ([`Body`]) is saved; a camera shake is not (it
//! is over in seconds). Coming back to life (by a script, or as its cell
//! resets: [`crate::cell_resets`]), the actor going for good and `Delete` of
//! it take it all away, the pile with it.
//!
//! - **Alpha** is clamped to 0..1; `abFade` eases to it. TODO(unverified):
//!   how long a fade takes (here [`FADE_SECONDS`] from 0 to 1).
//! - **Critical stage** (`Actor.psc`: 2 is "goo end", 4 "disintegrate
//!   end"): at 2 and 4 the object is removed from the world (the Papyrus
//!   Index page of the function), so the body is not shown; it stays in
//!   the runtime, with what it carries. The player is never removed.
//! - **Ash pile**: placed where the actor is; activating it activates the
//!   actor (Papyrus Index, `AttachAshPile`). `None` is the default pile,
//!   taken to be `DefaultAshPile1` of Skyrim.esm (TODO(unverified): the
//!   master also has `DefaultAshPile2`, of the same model). A leveled list
//!   as the base is not resolved.
//! - **Shake**: strength 0..1; no source is the player; a duration of 0 is
//!   the game setting `fCameraShakeTime`. Skyrim.esm sets none of the
//!   settings, so a positive `GMST` of a plugin is taken, else the CK wiki's values
//!   ("Category:Settings"), read from a search excerpt. The falloff is
//!   this module's own reading of two of their names, TODO(unverified):
//!   full up to `fCameraShakeDistFadeStart`, then down in a line to
//!   nothing over `fCameraShakeDistFadeDelta`. `fCameraShakeDistMin` and
//!   `fCameraShakeMultMin` (0) are not used. TODO(unverified): a new shake
//!   takes the place of the one under way, and one asked for longer than
//!   [`MAX_SHAKE_SECONDS`] ends there.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_world::CellSpace;

use crate::Runtime;
use crate::natives::{Native, boolean, float, form_arg, int, lock, this_ref};
use crate::natives_items::ref_value;
use crate::state::State;

/// Actors kept at once; past it nothing is done to another one.
pub const MAX_BODIES: usize = 1024;
/// Seconds of a fade over the whole range.
pub const FADE_SECONDS: f32 = 1.0;
/// `DefaultAshPile1`, the local id of the form in Skyrim.esm.
pub const DEFAULT_ASH_PILE: u32 = 0x1B;

/// The longest a camera shake lasts.
pub const MAX_SHAKE_SECONDS: f32 = 60.0;
const SHAKE_SETTINGS: [(&str, f32); 3] = [
    ("fCameraShakeTime", 1.25),
    ("fCameraShakeDistFadeStart", 2000.0),
    ("fCameraShakeDistFadeDelta", 2500.0),
];

/// What scripts did to one actor's body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub actor: GlobalFormId,
    /// How opaque it is drawn now, and what it eases to.
    pub alpha: f32,
    pub target: f32,
    /// `Actor.SetCriticalStage`: 0 to 4.
    pub stage: u8,
    pub pile: Option<GlobalFormId>,
}

impl Body {
    fn new(actor: GlobalFormId) -> Body {
        Body {
            actor,
            alpha: 1.0,
            target: 1.0,
            stage: 0,
            pile: None,
        }
    }

    fn untouched(&self) -> bool {
        *self == Body::new(self.actor)
    }

    /// Whether its stage removed it from the world.
    pub fn gone(&self) -> bool {
        matches!(self.stage, 2 | 4)
    }
}

/// A camera shake under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraShake {
    pub strength: f32,
    /// Seconds left.
    pub left: f32,
    /// Seconds the view has been shaking, over one shake and those that
    /// took its place: the phase of the motion.
    pub elapsed: f32,
}

/// Whether a save may hold `list`.
pub fn check(list: &[Body]) -> Result<(), String> {
    if list.len() > MAX_BODIES {
        return Err("too many bodies".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let unit = |x: f32| (0.0..=1.0).contains(&x);
    for b in list {
        if !unit(b.alpha) || !unit(b.target) || b.stage > 4 {
            return Err("a body's alpha or stage".into());
        }
        if !seen.insert(b.actor) {
            return Err("a body twice".into());
        }
    }
    Ok(())
}

impl State {
    fn edit_body(&mut self, actor: GlobalFormId, edit: impl FnOnce(&mut Body)) {
        if !self.bodies.contains_key(&actor) && self.bodies.len() >= MAX_BODIES {
            return;
        }
        let b = self.bodies.entry(actor).or_insert_with(|| Body::new(actor));
        edit(b);
        if b.untouched() {
            self.bodies.remove(&actor);
        }
    }

    fn take_pile(&mut self, pile: GlobalFormId) {
        if let Some(r) = self.reference(pile) {
            r.disabled = true;
            self.note_enable_flip(pile);
        }
    }

    /// Makes `actor`'s body whole again: opaque, in the world, its pile
    /// taken away.
    pub(crate) fn forget_body(&mut self, actor: GlobalFormId) {
        if let Some(b) = self.bodies.remove(&actor) {
            self.note_changed(actor);
            if let Some(pile) = b.pile {
                self.take_pile(pile);
            }
        }
    }

    /// The reference `id` goes for good: its body with it, and a pile that
    /// is gone is nobody's.
    pub(crate) fn forget_body_reference(&mut self, id: GlobalFormId) {
        self.forget_body(id);
        for b in self.bodies.values_mut() {
            b.pile = b.pile.filter(|&p| p != id);
        }
        self.bodies.retain(|_, b| !b.untouched());
    }

    /// Whether the two stand in one interior or one worldspace.
    fn same_space(&mut self, a: GlobalFormId, b: GlobalFormId) -> bool {
        let (a, b) = (self.parent_cell(a), self.parent_cell(b));
        let space = |c: Option<GlobalFormId>| match c.and_then(|c| self.world.cell_space(c)) {
            Some(CellSpace::Exterior { world, .. }) => Some(world),
            _ => c,
        };
        space(a) == space(b)
    }

    fn shake(&mut self, source: Option<GlobalFormId>, strength: f32, seconds: f32) {
        if !strength.is_finite() || !seconds.is_finite() {
            return;
        }
        let names = SHAKE_SETTINGS.map(|s| s.0);
        let set = sky_world::settings::float_settings(&self.world, &names);
        let setting = |i: usize| {
            let v = set.get(i).copied().flatten();
            let v = v.filter(|v| v.is_finite() && *v > 0.0);
            v.unwrap_or(SHAKE_SETTINGS[i].1)
        };
        let mut strength = strength.clamp(0.0, 1.0);
        if let Some(source) = source {
            let me = self.player;
            if !self.same_space(source, me) {
                return;
            }
            let (Some(a), Some(b)) = (
                self.reference(source).map(|r| r.position),
                self.reference(me).map(|r| r.position),
            )
            else {
                return;
            };
            let far = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
            strength *= (1.0 - (far - setting(1)) / setting(2)).clamp(0.0, 1.0);
        }
        // Not a number (a modded position) shakes nothing.
        if strength > 0.0 {
            let seconds = if seconds > 0.0 { seconds } else { setting(0) };
            self.shake = Some(CameraShake {
                strength,
                left: seconds.min(MAX_SHAKE_SECONDS),
                elapsed: self.shake.map_or(0.0, |s| s.elapsed),
            });
        }
    }

    /// The clock of fades and shakes.
    pub(crate) fn advance_bodies(&mut self, dt: f32) {
        let step = dt / FADE_SECONDS;
        self.bodies.retain(|_, b| {
            b.alpha += (b.target - b.alpha).clamp(-step, step);
            !b.untouched()
        });
        if let Some(s) = &mut self.shake {
            s.elapsed += dt;
            s.left -= dt;
            if s.left <= 0.0 {
                self.shake = None;
            }
        }
    }
}

fn this_actor(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_ref(st, c)?;
    if st.is_actor(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

/// `SetAlpha(afTargetAlpha, abFade = false)`.
fn set_alpha(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_actor(st, c)?;
    let alpha = float(c, 0, 1.0);
    if alpha.is_nan() {
        return Ok(Value::None);
    }
    let alpha = alpha.clamp(0.0, 1.0);
    let fade = boolean(c, 1, false);
    st.edit_body(actor, |b| {
        b.target = alpha;
        if !fade {
            b.alpha = alpha;
        }
    });
    Ok(Value::None)
}

/// `SetCriticalStage(aiStage)`.
fn set_critical_stage(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_actor(st, c)?;
    let Ok(stage @ 0..=4) = u8::try_from(int(c, 0, 0)) else {
        return Ok(Value::None);
    };
    if actor != st.player {
        st.edit_body(actor, |b| b.stage = stage);
        st.note_changed(actor);
    }
    Ok(Value::None)
}

/// `AttachAshPile(akAshPileBase = None)`: one pile to an actor.
fn attach_ash_pile(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_actor(st, c)?;
    let has = st.bodies.get(&actor).is_some_and(|b| b.pile.is_some());
    let full = !st.bodies.contains_key(&actor) && st.bodies.len() >= MAX_BODIES;
    if actor == st.player || has || full {
        return Ok(Value::None);
    }
    // Skyrim.esm is the first of every load order.
    let base = form_arg(c, 0).unwrap_or_else(|| GlobalFormId::new(0, DEFAULT_ASH_PILE));
    let pile = st.place_at(base, actor, 1, false);
    if pile.is_some() {
        st.edit_body(actor, |b| b.pile = pile);
    }
    Ok(ref_value(st, pile))
}

/// `Game.ShakeCamera(akSource = None, afStrength = 0.5, afDuration = 0)`.
fn shake_camera(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let source = form_arg(c, 0);
    st.shake(source, float(c, 1, 0.5), float(c, 2, 0.0));
    Ok(Value::None)
}

pub(crate) const NATIVES: [(&str, &str); 4] = [
    ("Actor", "AttachAshPile"),
    ("Actor", "SetAlpha"),
    ("Actor", "SetCriticalStage"),
    ("Game", "ShakeCamera"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Actor", "AttachAshPile") => attach_ash_pile,
        ("Actor", "SetAlpha") => set_alpha,
        ("Actor", "SetCriticalStage") => set_critical_stage,
        ("Game", "ShakeCamera") => shake_camera,
        _ => return None,
    })
}

impl Runtime {
    /// What scripts did to actors' bodies, by actor.
    pub fn bodies(&self) -> Vec<Body> {
        lock(&self.shared).bodies.values().copied().collect()
    }

    /// Whether `id` is to be shown: enabled, and not an actor its critical
    /// stage removed from the world.
    pub fn is_shown(&self, id: GlobalFormId) -> bool {
        !self.is_disabled(id) && !lock(&self.shared).bodies.get(&id).is_some_and(Body::gone)
    }

    /// What activating `id` activates: the actor of an ash pile, else
    /// `id` itself.
    pub fn behind_pile(&self, id: GlobalFormId) -> GlobalFormId {
        let st = lock(&self.shared);
        let mut bodies = st.bodies.values();
        bodies.find(|b| b.pile == Some(id)).map_or(id, |b| b.actor)
    }

    /// The camera shake under way.
    pub fn camera_shake(&self) -> Option<CameraShake> {
        lock(&self.shared).shake
    }

    /// `Game.ShakeCamera` from the player (for tools and tests).
    pub fn shake_camera(&mut self, strength: f32, seconds: f32) {
        lock(&self.shared).shake(None, strength, seconds);
    }

    /// Ends it: the player is put somewhere else.
    pub fn end_camera_shake(&mut self) {
        lock(&self.shared).shake = None;
    }
}

/// Bodies of a save without the references `gone`.
pub(crate) fn leave_out(
    list: &mut Vec<Body>,
    gone: impl Fn(&GlobalFormId) -> bool,
) -> BTreeMap<GlobalFormId, GlobalFormId> {
    let mut piles = BTreeMap::new();
    list.retain_mut(|b| {
        if gone(&b.actor) {
            piles.extend(b.pile.map(|p| (p, b.actor)));
            return false;
        }
        b.pile = b.pile.filter(|p| !gone(p));
        !b.untouched()
    });
    piles
}
