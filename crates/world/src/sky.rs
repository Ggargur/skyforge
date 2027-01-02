//! The pure time-of-day model: climate timing and the game hour in, colours,
//! fog, ambient and sun direction out. No IO and no clocks, so every piece is
//! unit-tested.
//!
//! What is documented (UESP `CLMT`/`WTHR`, Creation Kit "Climate" page):
//! the `TNAM` begin/end times in 10-minute units and that every weather
//! colour is authored for sunrise, day, sunset and night. What is not:
//! how the engine blends between them. The model below is this project's
//! reconstruction and its unverified parts are marked UNVERIFIED:
//!
//! * Weights: the sunrise window `[sunrise_begin, sunrise_end]` fades night
//!   to sunrise over its first half and sunrise to day over its second half;
//!   the sunset window does the same day to sunset to night. Outside the
//!   windows the weight is 1 for day or night. UNVERIFIED (shape and the
//!   half-way peak; the window edges follow the field names).
//! * Fog distances and power blend by `1 - night weight` (day) and
//!   `night weight`. UNVERIFIED.
//! * The sun climbs from `sunrise_begin` to its zenith at the middle of
//!   `[sunrise_begin, sunset_end]` and sets at `sunset_end`; at night the
//!   same arc is traced by the moon over `[sunset_end, sunrise_begin]`. It
//!   rises in the east (+X) and sets in the west, culminating `SUN_TILT`
//!   radians toward the south. UNVERIFIED (the real arc and tilt).
//! * Stars: the authored `Stars` colour scaled by the night weight (several
//!   vanilla weathers author white stars at every time of day, so something
//!   else must hide them by day; the original's rule is not documented).
//!   UNVERIFIED.
//! * Cloud speed bytes: `(byte - 127) / 127 * CLOUD_SPEED_UV_PER_SECOND` UV
//!   units per game-time second is a visual estimate. UNVERIFIED.

use sky_records::weather::{ClimateTiming, Rgba, TimeOfDay, TodColors, WeatherColor};

use crate::image_space::Grading;
use crate::weather::Weather;

/// Hours in a game day.
pub const DAY_HOURS: f32 = 24.0;

/// How far the sun's arc leans toward the south at noon, radians.
pub const SUN_TILT: f32 = 0.35;

/// Cloud UV scroll for a speed byte of 127 + 127, per second of game time
/// (at the default 20x timescale: one UV repeat in about 8 real minutes).
/// UNVERIFIED visual estimate.
pub const CLOUD_SPEED_UV_PER_SECOND: f32 = 0.0001;

/// A linear RGB colour, 0..1 per channel but not clamped.
pub type Rgb = [f32; 3];

/// Converts a stored colour byte triple to 0..1.
pub fn rgb(c: Rgba) -> Rgb {
    [
        f32::from(c[0]) / 255.0,
        f32::from(c[1]) / 255.0,
        f32::from(c[2]) / 255.0,
    ]
}

/// Climate timing in hours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    pub sunrise_begin: f32,
    pub sunrise_end: f32,
    pub sunset_begin: f32,
    pub sunset_end: f32,
}

impl Timing {
    pub fn from_climate(t: &ClimateTiming) -> Timing {
        Timing {
            sunrise_begin: ClimateTiming::hours(t.sunrise_begin),
            sunrise_end: ClimateTiming::hours(t.sunrise_end),
            sunset_begin: ClimateTiming::hours(t.sunset_begin),
            sunset_end: ClimateTiming::hours(t.sunset_end),
        }
    }
}

impl Default for Timing {
    /// Tamriel's `TNAM` (05:30, 10:00, 16:00, 20:30).
    fn default() -> Timing {
        Timing {
            sunrise_begin: 5.5,
            sunrise_end: 10.0,
            sunset_begin: 16.0,
            sunset_end: 20.5,
        }
    }
}

/// Wraps an hour into `[0, 24)`.
pub fn wrap_hour(h: f32) -> f32 {
    let h = h.rem_euclid(DAY_HOURS);
    if h >= DAY_HOURS { 0.0 } else { h }
}

/// How much of each authored time of day applies. Sums to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TodWeights {
    pub sunrise: f32,
    pub day: f32,
    pub sunset: f32,
    pub night: f32,
}

impl TodWeights {
    pub fn as_array(&self) -> [f32; 4] {
        [self.sunrise, self.day, self.sunset, self.night]
    }

    pub fn get(&self, t: TimeOfDay) -> f32 {
        self.as_array()[t as usize]
    }

    /// Weighted sum of one value per time of day.
    pub fn mix(&self, v: [f32; 4]) -> f32 {
        self.as_array().iter().zip(v).map(|(w, x)| w * x).sum()
    }

    /// Weighted sum of one colour per time of day.
    pub fn mix_rgb(&self, v: [Rgb; 4]) -> Rgb {
        let mut out = [0.0; 3];
        for (w, c) in self.as_array().iter().zip(v) {
            for i in 0..3 {
                out[i] += w * c[i];
            }
        }
        out
    }

    /// Weighted sum of the stored colours of a [`TodColors`].
    pub fn mix_colors(&self, c: &TodColors) -> Rgb {
        self.mix_rgb([rgb(c[0]), rgb(c[1]), rgb(c[2]), rgb(c[3])])
    }
}

impl Timing {
    /// The four weights at `hour` (any real; wrapped into the day).
    pub fn weights(&self, hour: f32) -> TodWeights {
        let h = wrap_hour(hour);
        let mut w = TodWeights::default();
        let rising = h >= self.sunrise_begin && h < self.sunrise_end;
        let setting = h >= self.sunset_begin && h < self.sunset_end;
        if rising {
            let u = (h - self.sunrise_begin) / (self.sunrise_end - self.sunrise_begin);
            if u < 0.5 {
                w.night = 1.0 - 2.0 * u;
                w.sunrise = 2.0 * u;
            } else {
                w.sunrise = 2.0 - 2.0 * u;
                w.day = 2.0 * u - 1.0;
            }
        } else if setting {
            let u = (h - self.sunset_begin) / (self.sunset_end - self.sunset_begin);
            if u < 0.5 {
                w.day = 1.0 - 2.0 * u;
                w.sunset = 2.0 * u;
            } else {
                w.sunset = 2.0 - 2.0 * u;
                w.night = 2.0 * u - 1.0;
            }
        } else if h >= self.sunrise_end && h < self.sunset_begin {
            w.day = 1.0;
        } else {
            w.night = 1.0;
        }
        w
    }

    /// Where the sun (by day) or moon (by night) stands at `hour`.
    pub fn sun(&self, hour: f32) -> SunState {
        let h = wrap_hour(hour);
        let (rise, set) = (self.sunrise_begin, self.sunset_end);
        let up = h >= rise && h < set;
        let frac = if up {
            (h - rise) / (set - rise)
        } else {
            // The moon crosses during the night span, which wraps midnight.
            let since = (h - set).rem_euclid(DAY_HOURS);
            since / (DAY_HOURS - (set - rise))
        };
        let theta = std::f32::consts::PI * frac.clamp(0.0, 1.0);
        let v = [theta.cos(), -SUN_TILT.sin() * theta.sin(), theta.sin()];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        SunState {
            to_sun: [v[0] / len, v[1] / len, v[2] / len],
            up,
        }
    }
}

/// Direction to the sun or moon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunState {
    /// Unit vector from the scene toward the sun (east is +X, north +Y, up
    /// +Z). Never below the horizon: by night this is the moon.
    pub to_sun: [f32; 3],
    /// Daytime: the body is the sun, not the moon.
    pub up: bool,
}

/// Distance fog resolved for one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogState {
    pub near: f32,
    pub far: f32,
    pub power: f32,
    pub max: f32,
    pub near_color: Rgb,
    pub far_color: Rgb,
}

/// One cloud layer resolved for one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudState {
    /// Layer index; also the index of its mesh in the cloud NIF.
    pub layer: u8,
    pub texture: String,
    pub color: Rgb,
    pub alpha: f32,
    /// UV units per second of game time.
    pub speed: [f32; 2],
}

/// Everything the renderer needs from the weather at one hour.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyState {
    pub weights: TodWeights,
    pub sun: SunState,
    pub sky_upper: Rgb,
    pub sky_lower: Rgb,
    pub horizon: Rgb,
    pub sun_color: Rgb,
    /// Colour of the sun disc.
    pub sun_disc: Rgb,
    pub sun_glare: Rgb,
    pub stars: Rgb,
    /// Directional light colour (sunlight by day, moonlight by night).
    pub sunlight: Rgb,
    /// Ambient cube: +X, -X, +Y, -Y, +Z, -Z, each named for the way its light
    /// travels.
    pub ambient_cube: [Rgb; 6],
    /// Water multiplier (`NAM0` slot 14): multiplies the water's colours.
    /// White when the weather has no such slot (files older than the
    /// slot write fewer colours).
    pub water_multiplier: Rgb,
    pub fog: Option<FogState>,
    pub clouds: Vec<CloudState>,
    /// The weather's image spaces for the time of day (`IMSP`), blended
    /// with the weights of the colours.
    pub grading: Grading,
}

impl SkyState {
    /// Mean of the ambient cube: a single ambient colour.
    pub fn ambient(&self) -> Rgb {
        let mut out = [0.0; 3];
        for c in &self.ambient_cube {
            for i in 0..3 {
                out[i] += c[i] / 6.0;
            }
        }
        out
    }
}

/// Resolves `weather` under `timing` at `hour`.
pub fn sky_state(weather: &Weather, timing: &Timing, hour: f32) -> SkyState {
    let w = timing.weights(hour);
    let color = |slot: WeatherColor| -> Rgb {
        weather
            .colors
            .get(slot as usize)
            .map_or([0.0; 3], |c| w.mix_colors(c))
    };
    let ambient_cube = if weather.directional_ambient.is_empty() {
        [color(WeatherColor::Ambient); 6]
    } else {
        let mut cube = [[0.0; 3]; 6];
        for (i, face) in cube.iter_mut().enumerate() {
            let per_tod = |t: usize| {
                weather
                    .directional_ambient
                    .get(t)
                    .map_or([0.0; 3], |d| rgb(d.cube[i]))
            };
            *face = w.mix_rgb([per_tod(0), per_tod(1), per_tod(2), per_tod(3)]);
        }
        cube
    };
    let fog = weather.fog.as_ref().map(|f| {
        let day = 1.0 - w.night;
        let mix = |d: f32, n: f32| d * day + n * w.night;
        FogState {
            near: mix(f.day_near, f.night_near),
            far: mix(f.day_far, f.night_far),
            power: mix(f.day_power, f.night_power),
            max: mix(f.day_max, f.night_max),
            near_color: color(WeatherColor::FogNear),
            far_color: color(WeatherColor::FogFar),
        }
    });
    let clouds = weather
        .clouds
        .iter()
        .map(|l| CloudState {
            layer: l.layer,
            texture: l.texture.clone(),
            color: w.mix_colors(&l.colors),
            alpha: w.mix(l.alphas),
            speed: [cloud_speed(l.speed[0]), cloud_speed(l.speed[1])],
        })
        .collect();
    SkyState {
        weights: w,
        sun: timing.sun(hour),
        sky_upper: color(WeatherColor::SkyUpper),
        sky_lower: color(WeatherColor::SkyLower),
        horizon: color(WeatherColor::Horizon),
        sun_color: color(WeatherColor::Sun),
        sun_disc: color(WeatherColor::Sun),
        sun_glare: color(WeatherColor::SunGlare),
        stars: color(WeatherColor::Stars).map(|c| c * w.night),
        sunlight: color(WeatherColor::Sunlight),
        ambient_cube,
        water_multiplier: weather
            .colors
            .get(WeatherColor::WaterMultiplier as usize)
            .map_or([1.0; 3], |c| w.mix_colors(c)),
        fog,
        clouds,
        grading: Grading::mix(&[
            (weather.image_spaces[0], w.sunrise),
            (weather.image_spaces[1], w.day),
            (weather.image_spaces[2], w.sunset),
            (weather.image_spaces[3], w.night),
        ]),
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

/// The sky `t` of the way (0..=1) through a transition from weather
/// `from` to weather `to`, both resolved for the same hour: colours,
/// light, ambient and fog blend linearly; a cloud layer both weathers
/// draw with the same texture blends too, any other layer fades out of
/// `from` or into `to` by its alpha (so a layer index can hold two
/// textures mid-transition). The sun's place and the time-of-day weights
/// are `to`'s. UNVERIFIED (the original's blend is not documented).
pub fn blend_sky(from: &SkyState, to: &SkyState, t: f32) -> SkyState {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return to.clone();
    }
    let rgb = |a: Rgb, b: Rgb| lerp_rgb(a, b, t);
    let fog = match (&from.fog, &to.fog) {
        (Some(a), Some(b)) => Some(FogState {
            near: lerp(a.near, b.near, t),
            far: lerp(a.far, b.far, t),
            power: lerp(a.power, b.power, t),
            max: lerp(a.max, b.max, t),
            near_color: rgb(a.near_color, b.near_color),
            far_color: rgb(a.far_color, b.far_color),
        }),
        // Fog appearing or going: its amount (`max`) fades.
        (Some(a), None) => Some(FogState {
            max: a.max * (1.0 - t),
            ..*a
        }),
        (None, Some(b)) => Some(FogState {
            max: b.max * t,
            ..*b
        }),
        (None, None) => None,
    };
    let mut clouds: Vec<CloudState> = Vec::new();
    for a in &from.clouds {
        match to
            .clouds
            .iter()
            .find(|b| b.layer == a.layer && b.texture == a.texture)
        {
            Some(b) => clouds.push(CloudState {
                layer: a.layer,
                texture: a.texture.clone(),
                color: rgb(a.color, b.color),
                alpha: lerp(a.alpha, b.alpha, t),
                speed: [
                    lerp(a.speed[0], b.speed[0], t),
                    lerp(a.speed[1], b.speed[1], t),
                ],
            }),
            None => clouds.push(CloudState {
                alpha: a.alpha * (1.0 - t),
                ..a.clone()
            }),
        }
    }
    for b in &to.clouds {
        if !from
            .clouds
            .iter()
            .any(|a| a.layer == b.layer && a.texture == b.texture)
        {
            clouds.push(CloudState {
                alpha: b.alpha * t,
                ..b.clone()
            });
        }
    }
    let mut ambient_cube = [[0.0; 3]; 6];
    for (i, face) in ambient_cube.iter_mut().enumerate() {
        *face = rgb(from.ambient_cube[i], to.ambient_cube[i]);
    }
    SkyState {
        weights: to.weights,
        sun: to.sun,
        grading: Grading::mix(&[(from.grading, 1.0 - t), (to.grading, t)]),
        sky_upper: rgb(from.sky_upper, to.sky_upper),
        sky_lower: rgb(from.sky_lower, to.sky_lower),
        horizon: rgb(from.horizon, to.horizon),
        sun_color: rgb(from.sun_color, to.sun_color),
        sun_disc: rgb(from.sun_disc, to.sun_disc),
        sun_glare: rgb(from.sun_glare, to.sun_glare),
        stars: rgb(from.stars, to.stars),
        sunlight: rgb(from.sunlight, to.sunlight),
        ambient_cube,
        water_multiplier: rgb(from.water_multiplier, to.water_multiplier),
        fog,
        clouds,
    }
}

/// Cloud speed byte to UV units per second (127 is still).
pub fn cloud_speed(byte: u8) -> f32 {
    (f32::from(byte) - 127.0) / 127.0 * CLOUD_SPEED_UV_PER_SECOND
}

/// One `WLST` entry for [`pick_weather`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub chance: i32,
}

/// Chooses an entry by chance. `roll` selects a point in the cumulative
/// distribution of the positive chances (`roll % total`), so a fixed roll
/// always gives the same weather; roll 0 is the first entry with a positive
/// chance. `None` when no entry has a positive chance.
pub fn pick_weather(entries: &[Pick], roll: u32) -> Option<usize> {
    let total: u64 = entries.iter().map(|e| e.chance.max(0) as u64).sum();
    if total == 0 {
        return None;
    }
    let mut point = u64::from(roll) % total;
    for (i, e) in entries.iter().enumerate() {
        let c = e.chance.max(0) as u64;
        if point < c {
            return Some(i);
        }
        point -= c;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::{CloudLayer, Weather};
    use sky_records::weather::{DirectionalAmbient, WeatherFog};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    fn cloud(layer: u8, texture: &str, alpha: f32) -> CloudState {
        CloudState {
            layer,
            texture: texture.into(),
            color: [1.0; 3],
            alpha,
            speed: [0.0; 2],
        }
    }

    fn flat_sky(v: f32, fog: Option<FogState>, clouds: Vec<CloudState>) -> SkyState {
        let t = Timing::default();
        SkyState {
            weights: t.weights(12.0),
            sun: t.sun(12.0),
            sky_upper: [v; 3],
            sky_lower: [v; 3],
            horizon: [v; 3],
            sun_color: [v; 3],
            sun_disc: [v; 3],
            sun_glare: [v; 3],
            stars: [v; 3],
            sunlight: [v, 0.0, 1.0],
            ambient_cube: [[v; 3]; 6],
            water_multiplier: [v; 3],
            fog,
            clouds,
            grading: Grading::default(),
        }
    }

    /// `IMSP` follows the colours' weights over the hours and a weather
    /// change.
    #[test]
    fn the_image_spaces_blend_with_the_hours_and_the_weathers() {
        let mut w = weather();
        for (i, g) in w.image_spaces.iter_mut().enumerate() {
            g.saturation = i as f32 + 1.0;
        }
        let t = Timing::default();
        let at = |hour| sky_state(&w, &t, hour).grading.saturation;
        assert_eq!((at(12.0), at(0.0)), (2.0, 4.0));
        assert_eq!(at(t.sunrise_begin), 4.0);
        assert_eq!(at((t.sunrise_begin + t.sunrise_end) / 2.0), 1.0);
        let day = sky_state(&w, &t, 12.0);
        let night = sky_state(&w, &t, 0.0);
        assert_eq!(blend_sky(&day, &night, 0.25).grading.saturation, 2.5);
    }

    #[test]
    fn a_transition_blends_colours_light_and_fog() {
        let fog = |near: f32, far: f32, max: f32| FogState {
            near,
            far,
            power: 1.0,
            max,
            near_color: [0.0; 3],
            far_color: [1.0; 3],
        };
        let a = flat_sky(0.0, Some(fog(0.0, 1000.0, 1.0)), Vec::new());
        let b = flat_sky(1.0, Some(fog(100.0, 3000.0, 0.5)), Vec::new());
        assert_eq!(blend_sky(&a, &b, 0.0).sky_upper, [0.0; 3]);
        assert_eq!(blend_sky(&a, &b, 1.0), b);
        assert_eq!(blend_sky(&a, &b, 7.0), b, "clamped");
        let m = blend_sky(&a, &b, 0.25);
        assert_eq!(m.sky_upper, [0.25; 3]);
        assert_eq!(m.sunlight, [0.25, 0.0, 1.0]);
        assert_eq!(m.ambient(), [0.25; 3]);
        let f = m.fog.expect("fog");
        assert!(close(f.near, 25.0) && close(f.far, 1500.0) && close(f.max, 0.875));
        // Fog on one side only fades by its amount.
        let none = flat_sky(1.0, None, Vec::new());
        let f = blend_sky(&a, &none, 0.25).fog.expect("fading out");
        assert!(close(f.max, 0.75) && f.far == 1000.0);
        let f = blend_sky(&none, &b, 0.5).fog.expect("fading in");
        assert!(close(f.max, 0.25) && f.far == 3000.0);
        assert!(blend_sky(&none, &none, 0.5).fog.is_none());
    }

    #[test]
    fn a_transition_cross_fades_the_cloud_layers() {
        let a = flat_sky(
            0.0,
            None,
            vec![
                cloud(0, "same", 1.0),
                cloud(1, "old", 0.8),
                cloud(2, "gone", 1.0),
            ],
        );
        let b = flat_sky(1.0, None, vec![cloud(0, "same", 0.5), cloud(1, "new", 1.0)]);
        let m = blend_sky(&a, &b, 0.25);
        let alpha = |layer: u8, tex: &str| {
            m.clouds
                .iter()
                .find(|c| c.layer == layer && c.texture == tex)
                .map(|c| c.alpha)
        };
        assert_eq!(m.clouds.len(), 4);
        assert!(close(alpha(0, "same").expect("shared"), 0.875));
        assert!(close(alpha(1, "old").expect("old"), 0.6));
        assert!(close(alpha(1, "new").expect("new"), 0.25));
        assert!(close(alpha(2, "gone").expect("gone"), 0.75));
        // The outgoing texture of a layer comes first: it is drawn under.
        let order: Vec<&str> = m
            .clouds
            .iter()
            .filter(|c| c.layer == 1)
            .map(|c| c.texture.as_str())
            .collect();
        assert_eq!(order, ["old", "new"]);
    }

    fn sum(w: &TodWeights) -> f32 {
        w.sunrise + w.day + w.sunset + w.night
    }

    #[test]
    fn weights_are_pure_in_the_four_plateaus() {
        let t = Timing::default();
        let w = t.weights(12.0);
        assert_eq!((w.day, sum(&w)), (1.0, 1.0));
        let w = t.weights(23.0);
        assert_eq!(w.night, 1.0);
        let w = t.weights(2.0);
        assert_eq!(w.night, 1.0);
        let w = t.weights(5.5);
        assert_eq!(w.night, 1.0);
        let w = t.weights(20.5);
        assert_eq!(w.night, 1.0);
    }

    #[test]
    fn sunrise_and_sunset_peak_at_the_window_middle() {
        let t = Timing::default();
        let mid = (5.5 + 10.0) / 2.0;
        let w = t.weights(mid);
        assert!(close(w.sunrise, 1.0) && close(sum(&w), 1.0));
        let mid = (16.0 + 20.5) / 2.0;
        let w = t.weights(mid);
        assert!(close(w.sunset, 1.0) && close(sum(&w), 1.0));
    }

    #[test]
    fn weights_are_continuous_and_normalised_everywhere() {
        let t = Timing::default();
        let mut prev = t.weights(0.0).as_array();
        let mut h = 0.0;
        while h < 24.0 {
            h += 0.01;
            let w = t.weights(h);
            assert!(close(sum(&w), 1.0), "sum at {h}");
            for x in w.as_array() {
                assert!((0.0..=1.0 + 1e-6).contains(&x), "range at {h}");
            }
            let cur = w.as_array();
            for i in 0..4 {
                assert!((cur[i] - prev[i]).abs() < 0.05, "jump at {h}");
            }
            prev = cur;
        }
    }

    #[test]
    fn hours_wrap_around_the_day() {
        let t = Timing::default();
        assert_eq!(t.weights(36.0), t.weights(12.0));
        assert_eq!(t.weights(-1.0), t.weights(23.0));
        assert_eq!(t.weights(24.0), t.weights(0.0));
    }

    #[test]
    fn climate_timing_converts_ten_minute_units() {
        let c = ClimateTiming {
            sunrise_begin: 33,
            sunrise_end: 60,
            sunset_begin: 96,
            sunset_end: 123,
            ..Default::default()
        };
        assert_eq!(Timing::from_climate(&c), Timing::default());
    }

    #[test]
    fn sun_rises_in_the_east_peaks_at_noon_and_sets_in_the_west() {
        let t = Timing::default();
        let rise = t.sun(5.5);
        assert!(rise.up && rise.to_sun[0] > 0.99 && rise.to_sun[2].abs() < 1e-5);
        let noon = t.sun((5.5 + 20.5) / 2.0);
        assert!(noon.to_sun[2] > 0.9 && noon.to_sun[1] < 0.0);
        let set = t.sun(20.4);
        assert!(set.to_sun[0] < -0.99);
        for h in 0..240 {
            let s = t.sun(h as f32 / 10.0);
            let n = s.to_sun.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!(close(n, 1.0));
            assert!(s.to_sun[2] >= -1e-5, "never below the horizon at {h}");
        }
    }

    #[test]
    fn moon_takes_over_at_night_and_is_continuous_across_midnight() {
        let t = Timing::default();
        assert!(!t.sun(23.0).up && !t.sun(1.0).up);
        let a = t.sun(23.999);
        let b = t.sun(0.001);
        for i in 0..3 {
            assert!((a.to_sun[i] - b.to_sun[i]).abs() < 1e-2);
        }
        // Moonrise right after sunset is in the east again.
        assert!(t.sun(20.5).to_sun[0] > 0.99);
    }

    fn layer(i: u8) -> CloudLayer {
        CloudLayer {
            layer: i,
            texture: format!("textures/sky/c{i}.dds"),
            colors: [
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 0, 255, 0],
                [10, 10, 10, 0],
            ],
            alphas: [0.0, 1.0, 0.5, 0.25],
            speed: [127 + 127, 127],
        }
    }

    fn weather() -> Weather {
        let mut colors = vec![[[0u8; 4]; 4]; 17];
        colors[WeatherColor::SkyUpper as usize] =
            [[255, 0, 0, 0], [0, 255, 0, 0], [0, 0, 255, 0], [0, 0, 0, 0]];
        colors[WeatherColor::FogNear as usize] = [[51; 4]; 4];
        let cube = |v: u8| DirectionalAmbient {
            cube: [[v, v, v, 0]; 6],
            ..Default::default()
        };
        Weather {
            edid: "Test".into(),
            colors,
            fog: Some(WeatherFog {
                day_near: 100.0,
                day_far: 1000.0,
                night_near: 300.0,
                night_far: 500.0,
                day_power: 1.0,
                night_power: 2.0,
                day_max: 1.0,
                night_max: 0.5,
            }),
            directional_ambient: vec![cube(0), cube(255), cube(0), cube(102)],
            clouds: vec![layer(0)],
            ..Weather::default()
        }
    }

    #[test]
    fn colours_blend_by_weight() {
        let w = weather();
        let t = Timing::default();
        let day = sky_state(&w, &t, 12.0);
        assert_eq!(day.sky_upper, [0.0, 1.0, 0.0]);
        let mid = sky_state(&w, &t, 7.75);
        assert!(close(mid.sky_upper[0], 1.0) && close(mid.sky_upper[1], 0.0));
        let between = sky_state(&w, &t, (5.5 + 7.75) / 2.0);
        assert!(close(between.sky_upper[0], 0.5));
        let night = sky_state(&w, &t, 0.0);
        assert_eq!(night.sky_upper, [0.0; 3]);
        assert!(close(day.stars[0], 0.0));
    }

    #[test]
    fn the_water_multiplier_follows_the_hour_and_defaults_to_white() {
        let mut w = weather();
        // SkyrimClear: sunrise, day, sunset, night.
        w.colors[WeatherColor::WaterMultiplier as usize] = [
            [137, 171, 165, 0],
            [175, 237, 214, 0],
            [78, 105, 114, 0],
            [31, 63, 75, 0],
        ];
        let t = Timing::default();
        let day = sky_state(&w, &t, 12.0).water_multiplier;
        assert!(close(day[0], 175.0 / 255.0) && close(day[2], 214.0 / 255.0));
        let night = sky_state(&w, &t, 0.0).water_multiplier;
        assert!(close(night[1], 63.0 / 255.0));
        let from = sky_state(&w, &t, 12.0);
        let to = sky_state(&w, &t, 0.0);
        let half = blend_sky(&from, &to, 0.5).water_multiplier;
        assert!(close(half[0], (175.0 + 31.0) / 2.0 / 255.0));
        // A weather written before the slot existed leaves the water as
        // authored.
        w.colors.truncate(WeatherColor::WaterMultiplier as usize);
        assert_eq!(sky_state(&w, &t, 12.0).water_multiplier, [1.0; 3]);
    }

    #[test]
    fn fog_blends_day_to_night_and_keeps_colours() {
        let w = weather();
        let t = Timing::default();
        let d = sky_state(&w, &t, 12.0).fog.unwrap();
        assert_eq!((d.near, d.far, d.power, d.max), (100.0, 1000.0, 1.0, 1.0));
        assert!(close(d.near_color[0], 0.2));
        let n = sky_state(&w, &t, 0.0).fog.unwrap();
        assert_eq!((n.near, n.far, n.power, n.max), (300.0, 500.0, 2.0, 0.5));
        let mid = sky_state(&w, &t, 19.0).fog.unwrap();
        assert!(mid.near > 100.0 && mid.near < 300.0);
        let mut none = w.clone();
        none.fog = None;
        assert!(sky_state(&none, &t, 12.0).fog.is_none());
    }

    #[test]
    fn ambient_cube_uses_dalc_per_time_of_day_or_the_ambient_colour() {
        let w = weather();
        let t = Timing::default();
        assert_eq!(sky_state(&w, &t, 12.0).ambient_cube[3], [1.0; 3]);
        assert!(close(sky_state(&w, &t, 0.0).ambient()[1], 0.4));
        let mut plain = w.clone();
        plain.directional_ambient.clear();
        plain.colors[WeatherColor::Ambient as usize] = [[51; 4]; 4];
        let s = sky_state(&plain, &t, 12.0);
        assert!(close(s.ambient_cube[5][0], 0.2));
    }

    #[test]
    fn clouds_blend_colour_alpha_and_scroll() {
        let w = weather();
        let t = Timing::default();
        let c = &sky_state(&w, &t, 12.0).clouds[0];
        assert_eq!((c.layer, c.color, c.alpha), (0, [0.0, 1.0, 0.0], 1.0));
        assert!(close(
            c.speed[0],
            CLOUD_SPEED_UV_PER_SECOND * 127.0 / 127.0 * 1.0
        ));
        assert_eq!(c.speed[1], 0.0);
        let n = &sky_state(&w, &t, 0.0).clouds[0];
        assert!(close(n.alpha, 0.25));
        assert_eq!(cloud_speed(127), 0.0);
        assert!(cloud_speed(0) < 0.0);
    }

    #[test]
    fn weather_pick_is_deterministic_by_chance() {
        let e = [Pick { chance: 0 }, Pick { chance: 70 }, Pick { chance: 30 }];
        assert_eq!(pick_weather(&e, 0), Some(1));
        assert_eq!(pick_weather(&e, 69), Some(1));
        assert_eq!(pick_weather(&e, 70), Some(2));
        assert_eq!(pick_weather(&e, 100), Some(1));
        assert_eq!(pick_weather(&[], 0), None);
        assert_eq!(pick_weather(&[Pick { chance: -4 }], 0), None);
    }
}
