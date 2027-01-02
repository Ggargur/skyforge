//! Image space modifiers running (`ImageSpaceModifier`): which `IMAD`
//! records, how strong and how far along, and what their curves make of the
//! screen now ([`sky_records::imad`]).
//!
//! Sources: the shipped `ImageSpaceModifier.psc` (the five functions;
//! "afStrength (which is not clamped)"; what `PopTo` and the cross-fade
//! chain are for), Creation Kit wiki pages of them (Skyrim's and Fallout
//! 4's, web search excerpts only) and the records themselves.
//!
//! * An animatable modifier plays its curves once over its duration and
//!   then ends. TODO(unverified): that it does not hold its last values;
//!   the shipped scripts `PopTo` a "hold" modifier before a fade to black
//!   ends, which reads so.
//! * One that is not animatable shows its first keys until removed. Most
//!   of the game's have nothing else but keys at time 1; some have curves
//!   that change (`FXTimeTravelImodStatic`, `NMCoffinBlackIS`,
//!   `TG05BlackFrame`, whose first fade key covers nothing).
//!   TODO(unverified): that the original does not play those.
//! * TODO(unverified): the strength scales each value's difference from
//!   neutral, and the tint's and the fade's alpha; a value is the base
//!   times every running multiplier plus every addend; a colour's alpha is
//!   its share of the screen; applying one that runs starts it again.
//!
//! Blur, radial blur, double vision, depth of field, motion blur and the
//! HDR values are read but not evaluated: nothing draws them yet.

use std::collections::HashMap;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_records::imad::{BRIGHTNESS, CONTRAST, ColorKey, Imad, Key, SATURATION};
use sky_records::{RecordBody, RecordView};

use crate::Runtime;
use crate::natives::{Native, float, form_arg, lock, this_form};
use crate::state::State;

/// Modifiers running at once at most; the oldest goes.
pub const MAX_MODIFIERS: usize = 64;
/// Strengths are kept within plus and minus this.
pub const MAX_STRENGTH: f32 = 100.0;
/// The longest a cross-fade takes, and the shortest that is not at once.
const FADE_SECONDS: (f32, f32) = (0.001, 3600.0);
/// Keys of a curve that are looked at.
const MAX_KEYS: usize = 1024;
/// A key's numbers are kept within plus and minus this.
const MAX_VALUE: f32 = 1e6;

/// A running modifier, as kept and as saved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Modifier {
    pub form: GlobalFormId,
    pub strength: f32,
    /// Seconds of an animatable one played.
    pub time: f32,
    /// How far a cross-fade has brought it in, 0 to 1.
    pub weight: f32,
    /// What the weight changes by each second.
    pub rate: f32,
    /// The one on the cross-fade chain.
    pub chain: bool,
}

impl Modifier {
    fn new(form: GlobalFormId, strength: f32) -> Modifier {
        Modifier {
            form,
            strength: if strength.is_finite() {
                strength.clamp(-MAX_STRENGTH, MAX_STRENGTH)
            } else {
                1.0
            },
            time: 0.0,
            weight: 1.0,
            rate: 0.0,
            chain: false,
        }
    }

    /// Whether a save may hold it.
    pub fn check(&self) -> Result<(), String> {
        let ok = self.strength.abs() <= MAX_STRENGTH
            && (0.0..=f32::MAX).contains(&self.time)
            && (0.0..=1.0).contains(&self.weight)
            && self.rate.abs() <= 1.0 / FADE_SECONDS.0;
        ok.then_some(())
            .ok_or_else(|| "a modifier's numbers".into())
    }
}

/// What the running modifiers make of the screen: `[multiplier, addend]`
/// for the three cinematic values, and two colours with their alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub saturation: [f32; 2],
    pub brightness: [f32; 2],
    pub contrast: [f32; 2],
    pub tint: [f32; 4],
    pub fade: [f32; 4],
}

impl Default for Look {
    fn default() -> Self {
        Look {
            saturation: [1.0, 0.0],
            brightness: [1.0, 0.0],
            contrast: [1.0, 0.0],
            tint: [0.0; 4],
            fade: [0.0; 4],
        }
    }
}

/// The parts of an `IMAD` that are drawn.
#[derive(Debug, Default)]
pub(crate) struct Curves {
    /// Seconds an animatable one lasts; `None` when it stays.
    duration: Option<f32>,
    /// Multiplier and addend of saturation, brightness and contrast.
    cinematic: [[Vec<Key>; 2]; 3],
    tint: Vec<ColorKey>,
    fade: Vec<ColorKey>,
}

/// The decoded records, by form: no more than the load order has.
pub(crate) type Loaded = HashMap<GlobalFormId, Arc<Curves>>;

/// Says once that some of what a modifier asks for is not on the screen.
fn warn_not_drawn(i: &Imad<'_>) {
    static SAID: std::sync::Once = std::sync::Once::new();
    let asks = |keys: &[Key]| keys.iter().any(|k| k[1] != 0.0);
    let not_drawn = [&i.blur, &i.double_vision, &i.motion_blur]
        .into_iter()
        .chain([&i.radial_blur[0], &i.depth_of_field[0]])
        .any(|k| asks(k));
    if not_drawn {
        SAID.call_once(|| {
            eprintln!(
                "image space modifier {}: blur, double vision and depth of field are not drawn",
                i.edid
            );
        });
    }
}

/// The finite keys of a curve, their numbers kept small enough that no
/// sum or difference of them overflows.
fn clean<const N: usize>(keys: &[[f32; N]]) -> Vec<[f32; N]> {
    keys.iter()
        .take(MAX_KEYS)
        .filter(|k| k.iter().all(|v| v.is_finite()))
        .map(|k| k.map(|v| v.clamp(-MAX_VALUE, MAX_VALUE)))
        .collect()
}

/// The curve at `t`, between its two keys; the first or last outside them.
fn sample<const N: usize>(keys: &[[f32; N]], t: f32, empty: f32) -> [f32; N] {
    let next = keys.iter().position(|k| k[0] > t).unwrap_or(keys.len());
    match (next.checked_sub(1).map(|i| keys[i]), keys.get(next)) {
        (Some(a), Some(b)) => {
            let f = ((t - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0);
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
        }
        (Some(k), None) => k,
        (None, Some(&k)) => k,
        (None, None) => [empty; N],
    }
}

/// `over` on top of `under` (colour and alpha).
pub fn composite(under: [f32; 4], over: [f32; 4]) -> [f32; 4] {
    let a = over[3].clamp(0.0, 1.0);
    let below = under[3] * (1.0 - a);
    let alpha = a + below;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let mut out = [0.0, 0.0, 0.0, alpha];
    for i in 0..3 {
        out[i] = (over[i].clamp(0.0, 1.0) * a + under[i] * below) / alpha;
    }
    out
}

impl State {
    /// The curves of `IMAD` `id`; `None` when it is not one that reads.
    fn modifier_curves(&mut self, id: GlobalFormId) -> Option<Arc<Curves>> {
        if let Some(c) = self.imads.get(&id) {
            return Some(Arc::clone(c));
        }
        let curves = self.world.with_record(id, |info, body: &RecordBody<'_>| {
            if info.signature.0 != *b"IMAD" {
                return None;
            }
            let i = Imad::decode(body, false).ok()?;
            warn_not_drawn(&i);
            let length = i.duration.is_finite().then_some(i.duration.max(0.0));
            Some(Curves {
                duration: i.animatable.then_some(length.unwrap_or(0.0)),
                cinematic: [SATURATION, BRIGHTNESS, CONTRAST]
                    .map(|v| [clean(&i.values[v].mult), clean(&i.values[v].add)]),
                tint: clean(&i.tint),
                fade: clean(&i.fade),
            })
        });
        let curves = Arc::new(curves?.ok()??);
        self.imads.insert(id, Arc::clone(&curves));
        Some(curves)
    }

    /// Puts `new` in the place of any modifier of its form.
    fn run_modifier(&mut self, new: Modifier) {
        let all = &mut self.controls.modifiers;
        all.retain(|m| m.form != new.form);
        if all.len() >= MAX_MODIFIERS {
            all.remove(0);
        }
        all.push(new);
    }

    /// Fades out what is on the cross-fade chain over `seconds`.
    fn leave_chain(&mut self, seconds: f32) {
        let all = &mut self.controls.modifiers;
        all.retain_mut(|m| {
            if !m.chain {
                return true;
            }
            m.chain = false;
            m.rate = -1.0 / seconds;
            seconds >= FADE_SECONDS.0
        });
    }

    /// The id and curves of the modifier a native was called on or given.
    fn known(&mut self, id: GlobalFormId) -> Result<GlobalFormId, String> {
        match self.modifier_curves(id) {
            Some(_) => Ok(id),
            None => Err(format!("{id:?} is not an image space modifier")),
        }
    }
}

fn fade_seconds(c: &NativeCall<'_>) -> f32 {
    let s = float(c, 0, 1.0);
    if s.is_finite() && s >= FADE_SECONDS.0 {
        s.min(FADE_SECONDS.1)
    } else {
        0.0
    }
}

type Res = Result<Value, String>;

fn apply(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = st.known(this_form(c)?)?;
    st.run_modifier(Modifier::new(id, float(c, 0, 1.0)));
    Ok(Value::None)
}

fn apply_cross_fade(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = st.known(this_form(c)?)?;
    let seconds = fade_seconds(c);
    let was = st.controls.modifiers.iter().find(|m| m.form == id).copied();
    st.leave_chain(seconds);
    let mut new = Modifier {
        chain: true,
        ..Modifier::new(id, 1.0)
    };
    if seconds > 0.0 {
        // One that was on its way out comes back from where it is.
        new.weight = was.map_or(0.0, |m| m.weight);
        new.rate = 1.0 / seconds;
    }
    st.run_modifier(new);
    Ok(Value::None)
}

fn pop_to(st: &mut State, c: &NativeCall<'_>) -> Res {
    let old = this_form(c)?;
    let next = form_arg(c, 0).map(|n| st.known(n)).transpose()?;
    // The new one takes the place on the chain, or keeps its own.
    let chain = st
        .controls
        .modifiers
        .iter()
        .any(|m| m.chain && (m.form == old || Some(m.form) == next));
    st.controls.modifiers.retain(|m| m.form != old);
    if let Some(next) = next {
        st.run_modifier(Modifier {
            chain,
            ..Modifier::new(next, float(c, 1, 1.0))
        });
    }
    Ok(Value::None)
}

fn remove(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_form(c)?;
    st.controls.modifiers.retain(|m| m.form != id);
    Ok(Value::None)
}

fn remove_cross_fade(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.leave_chain(fade_seconds(c));
    Ok(Value::None)
}

pub(crate) const NATIVES: [(&str, &str); 5] = [
    ("ImageSpaceModifier", "Apply"),
    ("ImageSpaceModifier", "ApplyCrossFade"),
    ("ImageSpaceModifier", "PopTo"),
    ("ImageSpaceModifier", "Remove"),
    ("ImageSpaceModifier", "RemoveCrossFade"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("ImageSpaceModifier", "Apply") => apply,
        ("ImageSpaceModifier", "ApplyCrossFade") => apply_cross_fade,
        ("ImageSpaceModifier", "PopTo") => pop_to,
        ("ImageSpaceModifier", "Remove") => remove,
        ("ImageSpaceModifier", "RemoveCrossFade") => remove_cross_fade,
        _ => return None,
    })
}

impl Runtime {
    /// `id.Apply()` for the game itself; nothing when `id` is no `IMAD`.
    pub fn apply_modifier(&mut self, id: GlobalFormId) {
        let mut st = lock(&self.shared);
        if let Ok(id) = st.known(id) {
            st.run_modifier(Modifier::new(id, 1.0));
        }
    }

    /// The modifiers running.
    pub fn modifiers(&self) -> Vec<Modifier> {
        lock(&self.shared).controls.modifiers.clone()
    }

    /// The modifiers' clock: cross-fades move on, animatable ones play and
    /// those done are dropped.
    pub fn advance_modifiers(&mut self, dt: f32) {
        let mut st = lock(&self.shared);
        if st.controls.modifiers.is_empty() {
            return;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let mut all = std::mem::take(&mut st.controls.modifiers);
        all.retain_mut(|m| {
            let Some(curves) = st.modifier_curves(m.form) else {
                return false;
            };
            m.weight = (m.weight + m.rate * dt).clamp(0.0, 1.0);
            if m.rate < 0.0 && m.weight <= 0.0 {
                return false;
            }
            if m.weight >= 1.0 {
                m.rate = 0.0;
            }
            match curves.duration {
                Some(d) => {
                    m.time = (m.time + dt).min(f32::MAX);
                    m.time < d
                }
                None => true,
            }
        });
        st.controls.modifiers = all;
    }

    /// What the running modifiers make of the screen; `None` when none
    /// runs.
    pub fn screen_look(&self) -> Option<Look> {
        let mut st = lock(&self.shared);
        if st.controls.modifiers.is_empty() {
            return None;
        }
        let mut look = Look::default();
        for i in 0..st.controls.modifiers.len() {
            let m = st.controls.modifiers[i];
            let Some(curves) = st.modifier_curves(m.form) else {
                continue;
            };
            let t = match curves.duration {
                Some(d) if d > 0.0 => m.time / d,
                _ => 0.0,
            };
            let w = m.strength * m.weight;
            let values = [
                &mut look.saturation,
                &mut look.brightness,
                &mut look.contrast,
            ];
            for (value, [mult, add]) in values.into_iter().zip(&curves.cinematic) {
                value[0] *= 1.0 + (sample(mult, t, 1.0)[1] - 1.0) * w;
                value[1] += sample(add, t, 0.0)[1] * w;
            }
            for (under, keys) in [
                (&mut look.tint, &curves.tint),
                (&mut look.fade, &curves.fade),
            ] {
                let k = sample(keys, t, 0.0);
                *under = composite(*under, [k[1], k[2], k[3], k[4] * w]);
            }
        }
        Some(look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_is_read_between_its_keys_and_held_outside_them() {
        let k = [[0.25, 2.0], [0.75, 4.0]];
        assert_eq!(sample(&k, 0.0, 1.0)[1], 2.0);
        assert_eq!(sample(&k, 0.5, 1.0)[1], 3.0);
        assert_eq!(sample(&k, 1.0, 1.0)[1], 4.0);
        assert_eq!(sample::<2>(&[], 0.5, 1.0)[1], 1.0);
        // Two keys at one time: no division by zero.
        assert_eq!(sample(&[[0.5, 1.0], [0.5, 3.0]], 0.5, 0.0)[1], 3.0);
        assert!(clean(&[[0.0, f32::NAN], [1.0, f32::INFINITY]]).is_empty());
        assert_eq!(
            clean(&[[0.0, 3e38], [1.0, -3e38]]),
            [[0.0, 1e6], [1.0, -1e6]]
        );
    }

    #[test]
    fn one_colour_goes_over_another() {
        let red = [1.0, 0.0, 0.0, 0.5];
        let blue = [0.0, 0.0, 1.0, 0.5];
        let out = composite(red, blue);
        assert_eq!(out[3], 0.75);
        assert!((out[0] - 1.0 / 3.0).abs() < 1e-6 && (out[2] - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(composite([0.0; 4], [1.0, 1.0, 1.0, 0.0]), [0.0; 4]);
    }
}
