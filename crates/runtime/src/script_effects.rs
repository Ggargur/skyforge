//! The effect shaders and visual effects scripts play on references:
//! `EffectShader.Play`/`Stop` and `VisualEffect.Play`/`Stop`, as the
//! shipped `EffectShader.psc` and `VisualEffect.psc` say (a time in
//! seconds, negative for without end; a visual effect may face another
//! object). The runtime keeps what plays and how long it has; the game
//! draws it.
//!
//! An entry ends when its time is up, on `Stop`, when its target's cell
//! resets and when its target goes for good (a summoned creature sent
//! away: the frost atronach's own script plays a shader without end on
//! it). TODO(unverified): that death, disabling and leaving the
//! cell end none in the original (they are not drawn while the target is
//! not shown), and that `Play` of what already plays starts it again
//! rather than adding a second.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::natives::{Native, float, form_arg, lock, this_form};
use crate::state::State;

/// Effects kept at once; past it the oldest goes.
pub const MAX_SCRIPT_EFFECTS: usize = 256;

/// One effect a script plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScriptEffect {
    pub target: GlobalFormId,
    /// The `EFSH` or `RFCT`.
    pub form: GlobalFormId,
    /// What a visual effect faces.
    pub facing: Option<GlobalFormId>,
    /// Seconds it has played.
    pub elapsed: f32,
    /// Seconds it lasts; `None` without end.
    pub duration: Option<f32>,
}

/// Whether a save may hold `list`.
pub fn check(list: &[ScriptEffect]) -> Result<(), String> {
    let seconds = |x: f32| x.is_finite() && x >= 0.0;
    let mut seen = std::collections::BTreeSet::new();
    if list.len() > MAX_SCRIPT_EFFECTS {
        return Err("too many script effects".into());
    }
    for e in list {
        if !seconds(e.elapsed) || !e.duration.is_none_or(seconds) {
            return Err("a script effect's seconds".into());
        }
        if !seen.insert((e.target, e.form)) {
            return Err("a script effect twice".into());
        }
    }
    Ok(())
}

/// Drops the effects on references that are `gone`, and faces none of them.
pub(crate) fn leave_out(list: &mut Vec<ScriptEffect>, gone: impl Fn(&GlobalFormId) -> bool) {
    list.retain_mut(|e| {
        e.facing = e.facing.filter(|f| !gone(f));
        !gone(&e.target)
    });
}

impl State {
    fn stop_effect(&mut self, target: GlobalFormId, form: GlobalFormId) {
        self.script_effects
            .retain(|e| (e.target, e.form) != (target, form));
    }

    fn play_effect(&mut self, effect: ScriptEffect) {
        self.stop_effect(effect.target, effect.form);
        if self.script_effects.len() >= MAX_SCRIPT_EFFECTS {
            self.script_effects.remove(0);
        }
        self.script_effects.push(effect);
    }
}

/// The reference argument 0, when it is one.
fn target(st: &mut State, c: &NativeCall<'_>) -> Option<GlobalFormId> {
    form_arg(c, 0).filter(|&t| st.reference(t).is_some())
}

/// `Play`: a shader's and a visual effect's differ only in the facing.
fn play(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let form = this_form(c)?;
    let seconds = float(c, 1, -1.0);
    if let Some(target) = target(st, c)
        && !seconds.is_nan()
    {
        st.play_effect(ScriptEffect {
            target,
            form,
            facing: form_arg(c, 2),
            elapsed: 0.0,
            duration: (seconds.is_finite() && seconds >= 0.0).then_some(seconds),
        });
    }
    Ok(Value::None)
}

fn stop(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let form = this_form(c)?;
    if let Some(target) = form_arg(c, 0) {
        st.stop_effect(target, form);
    }
    Ok(Value::None)
}

pub(crate) const NATIVES: [(&str, &str); 4] = [
    ("EffectShader", "Play"),
    ("EffectShader", "Stop"),
    ("VisualEffect", "Play"),
    ("VisualEffect", "Stop"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("EffectShader" | "VisualEffect", "Play") => play,
        ("EffectShader" | "VisualEffect", "Stop") => stop,
        _ => return None,
    })
}

impl Runtime {
    /// The effects scripts play, the oldest first.
    pub fn script_effects(&self) -> Vec<ScriptEffect> {
        lock(&self.shared).script_effects.clone()
    }

    /// Their clock: those whose time is up are dropped. Fades and camera
    /// shakes run on it too ([`crate::actor_bodies`]).
    pub fn advance_script_effects(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let mut st = lock(&self.shared);
        st.advance_bodies(dt);
        st.script_effects.retain_mut(|e| {
            e.elapsed = (e.elapsed + dt).min(f32::MAX);
            e.duration.is_none_or(|d| e.elapsed < d)
        });
    }
}
