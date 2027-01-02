//! A room reverb on the mixer's send bus, driven by I3DL2-style
//! parameters (the game's `REVB` records).
//!
//! The structure is the classic Schroeder–Moorer one, laid out like the
//! public-domain Freeverb: early reflections from a tapped delay line,
//! then eight damped feedback combs per side in parallel and four
//! allpasses in series (true allpasses, flat in gain, where Freeverb's
//! are not). How the parameters map onto it:
//!
//! - `decay` is the time the late tail takes to fall 60 dB: each comb's
//!   feedback is `10^(-3 * delay / decay)`.
//! - `hf_ratio` scales the decay at `hf_reference`: a one-pole low-pass in
//!   each comb's loop is set so a pass loses what that shorter (or longer,
//!   up to the plain loop) decay asks for.
//! - `room` and `room_hf` filter what goes in (gain, and a high shelf at
//!   `hf_reference`); `reflections` and `reverb` are the gains of the
//!   early and late parts, each after its own delay.
//! - `diffusion` sets the allpass gain, `density` the comb lengths.
//!
//! These are a reading of the I3DL2 parameter meanings, not a copy of
//! the original's reverb; the original's sound is not matched.
//! Buffers are sized once (at the mixer's rate), so changing the
//! parameters on the output thread never allocates.

use std::f32::consts::PI;

/// Reverb parameters. Gains are linear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbParams {
    /// Seconds for the late tail to fall 60 dB.
    pub decay: f32,
    /// Decay time at `hf_reference` over `decay`.
    pub hf_ratio: f32,
    /// Hz.
    pub hf_reference: f32,
    /// Gain of everything going in.
    pub room: f32,
    /// Gain at high frequencies of what goes in.
    pub room_hf: f32,
    pub reflections: f32,
    /// Seconds from the sound to the first reflection.
    pub reflections_delay: f32,
    pub reverb: f32,
    /// Seconds from the first reflection to the late tail.
    pub reverb_delay: f32,
    /// 0 to 1.
    pub diffusion: f32,
    /// 0 to 1.
    pub density: f32,
}

impl Default for ReverbParams {
    /// A medium room.
    fn default() -> Self {
        ReverbParams {
            decay: 1.5,
            hf_ratio: 0.8,
            hf_reference: 5000.0,
            room: 1.0,
            room_hf: 1.0,
            reflections: 0.5,
            reflections_delay: 0.01,
            reverb: 0.5,
            reverb_delay: 0.02,
            diffusion: 1.0,
            density: 1.0,
        }
    }
}

/// Comb and allpass lengths (samples at 44.1 kHz), Freeverb's.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
/// Extra length of the right side's lines.
const SPREAD: usize = 23;
/// Early reflection taps: (fraction of the reflection delay window,
/// gain, side).
const TAPS: [(f32, f32, usize); 6] = [
    (0.0, 1.0, 0),
    (0.21, -0.8, 1),
    (0.37, 0.7, 0),
    (0.55, -0.6, 1),
    (0.74, 0.5, 0),
    (1.0, -0.4, 1),
];
/// The longest delays the parameters can ask for, seconds.
const MAX_REFLECTIONS_DELAY: f32 = 0.3;
const MAX_REVERB_DELAY: f32 = 0.1;
/// Input scale into the combs (Freeverb's fixed gain).
const INPUT_GAIN: f32 = 0.015;
/// Out-level ramp time, seconds (fading a reverb out, or back in).
const RAMP: f32 = 0.25;

struct Comb {
    buf: Vec<f32>,
    len: usize,
    at: usize,
    feedback: f32,
    /// Low-pass coefficient in the loop.
    damp: f32,
    store: f32,
}

impl Comb {
    fn new(max: usize) -> Comb {
        Comb {
            buf: vec![0.0; max.max(1)],
            len: max.max(1),
            at: 0,
            feedback: 0.0,
            damp: 0.0,
            store: 0.0,
        }
    }

    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.buf[self.at];
        self.store = y * (1.0 - self.damp) + self.store * self.damp;
        self.buf[self.at] = x + self.store * self.feedback;
        self.at += 1;
        if self.at >= self.len {
            self.at = 0;
        }
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    len: usize,
    at: usize,
    gain: f32,
}

impl Allpass {
    fn new(max: usize) -> Allpass {
        Allpass {
            buf: vec![0.0; max.max(1)],
            len: max.max(1),
            at: 0,
            gain: 0.5,
        }
    }

    /// A Schroeder allpass (flat gain): `v = x + g v'`, `y = v' - g v`.
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.at];
        let v = x + b * self.gain;
        let y = b - v * self.gain;
        self.buf[self.at] = v;
        self.at += 1;
        if self.at >= self.len {
            self.at = 0;
        }
        y
    }
}

/// A delay line read at a variable distance.
struct Delay {
    buf: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(max: usize) -> Delay {
        Delay {
            buf: vec![0.0; max.max(1) + 1],
            at: 0,
        }
    }

    fn push(&mut self, x: f32) {
        self.buf[self.at] = x;
        self.at = (self.at + 1) % self.buf.len();
    }

    /// The sample pushed `d` pushes ago (0: the last one).
    fn get(&self, d: usize) -> f32 {
        let n = self.buf.len();
        let d = d.min(n - 1);
        self.buf[(self.at + n - 1 - d) % n]
    }
}

/// The reverb of the send bus.
pub struct Reverb {
    rate: f32,
    params: Option<ReverbParams>,
    /// What is heard: ramps toward 1, or to 0 when fading out.
    level: f32,
    fading_out: bool,
    /// Input shelf state and coefficient.
    shelf: f32,
    shelf_a: f32,
    input: Delay,
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    /// Samples: the first reflection, the reflection window, and the late
    /// part's delay after the input.
    reflections_at: usize,
    reflections_span: usize,
    late_at: usize,
}

/// The low-pass coefficient `a` of `y = (1 - a) x + a y'` whose gain at
/// `w` (radians per sample) is `g` (0 < g <= 1).
fn one_pole_for_gain(g: f32, w: f32) -> f32 {
    if !(g > 0.0 && g < 0.999) {
        return 0.0;
    }
    let gain = |a: f32| (1.0 - a) / (1.0 - 2.0 * a * w.cos() + a * a).sqrt();
    // The gain falls as `a` grows: bisect.
    let (mut lo, mut hi) = (0.0f32, 0.999f32);
    for _ in 0..30 {
        let mid = 0.5 * (lo + hi);
        if gain(mid) > g {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

impl Reverb {
    /// A reverb for output at `rate` Hz, off until [`Reverb::set`].
    pub fn new(rate: u32) -> Reverb {
        let rate = rate.max(1) as f32;
        let scale = rate / 44_100.0;
        let len = |n: usize| ((n as f32 * scale).ceil() as usize).max(1);
        let combs = [0, SPREAD].map(|s| COMBS.iter().map(|n| Comb::new(len(n + s))).collect());
        let allpasses =
            [0, SPREAD].map(|s| ALLPASSES.iter().map(|n| Allpass::new(len(n + s))).collect());
        let max_delay = ((MAX_REFLECTIONS_DELAY * 2.0 + MAX_REVERB_DELAY) * rate) as usize;
        Reverb {
            rate,
            params: None,
            level: 0.0,
            fading_out: false,
            shelf: 0.0,
            shelf_a: 0.0,
            input: Delay::new(max_delay),
            combs,
            allpasses,
            reflections_at: 0,
            reflections_span: 0,
            late_at: 0,
        }
    }

    /// The parameters to use; `None` fades the reverb out.
    pub fn set(&mut self, params: Option<ReverbParams>) {
        let Some(p) = params else {
            // The old parameters stay while the tail fades.
            self.fading_out = true;
            return;
        };
        self.fading_out = false;
        if self.params.is_none() {
            // Empty lines: nothing to click, so full level at once.
            self.level = 1.0;
        }
        let p = sanitize(p);
        let w = 2.0 * PI * (p.hf_reference / self.rate).min(0.49);
        // Comb lengths by density: half to full length.
        let density = 0.5 + 0.5 * p.density;
        for side in &mut self.combs {
            for c in side.iter_mut() {
                let max = c.buf.len();
                c.len = ((max as f32 * density) as usize).clamp(1, max);
                c.at %= c.len;
                let delay = c.len as f32 / self.rate;
                c.feedback = 10f32.powf(-3.0 * delay / p.decay).min(0.98);
                // At the reference frequency a pass should lose what the
                // shorter decay asks for.
                let hf = 10f32.powf(-3.0 * delay / (p.decay * p.hf_ratio.min(1.0)));
                c.damp = one_pole_for_gain(hf / c.feedback.max(1e-6), w);
            }
        }
        // Freeverb's 0.5 at full diffusion: more smears the tail's onset.
        let gain = 0.1 + 0.4 * p.diffusion;
        for side in &mut self.allpasses {
            for a in side.iter_mut() {
                a.gain = gain;
            }
        }
        self.shelf_a = (-w).exp();
        self.reflections_at = (p.reflections_delay * self.rate) as usize;
        self.reflections_span = (p.reflections_delay.max(0.005) * self.rate) as usize;
        self.late_at = ((p.reflections_delay + p.reverb_delay) * self.rate) as usize;
        self.params = Some(p);
    }

    /// Empties the lines (no tail of an old room in the next one).
    fn clear(&mut self) {
        self.input.buf.fill(0.0);
        self.shelf = 0.0;
        for c in self.combs.iter_mut().flatten() {
            c.buf.fill(0.0);
            c.store = 0.0;
        }
        for a in self.allpasses.iter_mut().flatten() {
            a.buf.fill(0.0);
        }
    }

    /// What was last set, unless it is fading out.
    #[cfg(feature = "device")]
    pub(crate) fn params(&self) -> Option<ReverbParams> {
        self.params.filter(|_| !self.fading_out)
    }

    /// Whether anything can be heard (parameters set, or a tail fading).
    pub fn is_active(&self) -> bool {
        self.params.is_some()
    }

    /// Mixes the reverb of `input` (mono, one sample per frame) into
    /// `out` (interleaved stereo).
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let Some(p) = self.params else {
            return;
        };
        let target = if self.fading_out { 0.0 } else { 1.0 };
        let step = 1.0 / (RAMP * self.rate);
        for (f, x) in input.iter().enumerate() {
            // Room gain with a high shelf at the reference.
            self.shelf = (1.0 - self.shelf_a) * x + self.shelf_a * self.shelf;
            let x = p.room * (self.shelf + p.room_hf * (x - self.shelf));
            self.input.push(x);
            let mut early = [0.0f32; 2];
            for (at, g, side) in TAPS {
                let d = self.reflections_at + (at * self.reflections_span as f32) as usize;
                early[side] += self.input.get(d) * g;
            }
            let late_in = self.input.get(self.late_at) * INPUT_GAIN;
            let mut late = [0.0f32; 2];
            for (side, l) in late.iter_mut().enumerate() {
                let mut s = 0.0;
                for c in self.combs[side].iter_mut() {
                    s += c.run(late_in);
                }
                for a in self.allpasses[side].iter_mut() {
                    s = a.run(s);
                }
                *l = s;
            }
            self.level += (target - self.level).clamp(-step, step);
            for k in 0..2 {
                out[2 * f + k] +=
                    self.level * (p.reflections * early[k] * 0.5 + p.reverb * late[k]);
            }
        }
        if self.fading_out && self.level <= 0.0 {
            self.params = None;
            self.clear();
        }
    }
}

/// Parameters in range: no zero decay, gains not negative.
fn sanitize(p: ReverbParams) -> ReverbParams {
    let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
    ReverbParams {
        decay: f(p.decay, 0.1, 20.0, 1.0),
        hf_ratio: f(p.hf_ratio, 0.1, 2.0, 1.0),
        hf_reference: f(p.hf_reference, 20.0, 20_000.0, 5000.0),
        room: f(p.room, 0.0, 4.0, 1.0),
        room_hf: f(p.room_hf, 0.0, 4.0, 1.0),
        reflections: f(p.reflections, 0.0, 4.0, 0.0),
        reflections_delay: f(p.reflections_delay, 0.0, MAX_REFLECTIONS_DELAY, 0.0),
        reverb: f(p.reverb, 0.0, 4.0, 0.0),
        reverb_delay: f(p.reverb_delay, 0.0, MAX_REVERB_DELAY, 0.0),
        diffusion: f(p.diffusion, 0.0, 1.0, 1.0),
        density: f(p.density, 0.0, 1.0, 1.0),
    }
}
