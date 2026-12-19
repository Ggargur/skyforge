//! Blood on the screen: when a blow bloodies the player, splats of blood
//! land on the view and fade away.
//!
//! # Model (the game settings `fBloodSplatter*`, `iBloodSplatterMaxCount`)
//!
//! The masters' settings name what a splat is made of: a size between
//! `fBloodSplatterMinSize` and `fBloodSplatterMaxSize`, an opacity between
//! `fBloodSplatterMinOpacity` and `fBloodSplatterMaxOpacity` (or, with the
//! chance `fBloodSplatterOpacityChance`, the dimmer range of the `2`
//! settings), a life of `fBloodSplatterDuration` seconds that starts to
//! fade at `fBloodSplatterFadeStart` of it, and at most
//! `iBloodSplatterMaxCount` on the screen at once. The pictures are the
//! atlas `Textures\Blood\ScreenBloodColor01OPT.dds` (the red) and
//! `ScreenBloodAlpha01OPT.dds` (its alpha channel the shape), four splats
//! in a 2 by 2 grid. A blow that bloodies the player (its impact has a
//! blood decal, it is not blocked and the player bleeds) leaves one.
//!
//! TODO(unverified): none of the settings' meanings is documented on a
//! public page read here; the above is how their names read. So are the
//! splat's place (anywhere on the screen, a margin in from its edges), its
//! turn (random), that one blow leaves one splat, and that the size is a
//! share of the screen's width (the pictures'
//! soft edges leave a core a quarter of it). The flare (`fBloodSplatterFlare*`,
//! `FXBloodFlare.dds`) is not drawn. The texture paths are the masters'
//! (`sBloodSplatterColor01OPTFilename` and `...Alpha01OPTFilename`; they
//! are string settings, read with the string tables, which are not in
//! when the pictures are read).

use sky_render::{ScreenBloodFrame, ScreenSplat};
use sky_world::World;

/// The colour atlas of the splats.
pub const COLOR_TEXTURE: &str = "textures\\blood\\screenbloodcolor01opt.dds";
/// The atlas whose alpha channel cuts them out.
pub const ALPHA_TEXTURE: &str = "textures\\blood\\screenbloodalpha01opt.dds";
/// How far in from the screen's edges a splat is centred.
const MARGIN: f32 = 0.1;
/// Most splats the game keeps whatever the setting says.
const MAX_SPLATS: usize = sky_render::MAX_SCREEN_SPLATS;

/// The settings that shape a splat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenBloodSettings {
    pub duration: f32,
    pub fade_start: f32,
    pub min_size: f32,
    pub max_size: f32,
    pub min_opacity: f32,
    pub max_opacity: f32,
    pub min_opacity2: f32,
    pub max_opacity2: f32,
    pub opacity_chance: f32,
    pub max_count: usize,
}

impl Default for ScreenBloodSettings {
    /// The masters' values.
    fn default() -> Self {
        ScreenBloodSettings {
            duration: 20.0,
            fade_start: 0.4,
            min_size: 0.12,
            max_size: 0.18,
            min_opacity: 0.5,
            max_opacity: 1.0,
            min_opacity2: 0.3,
            max_opacity2: 0.6,
            opacity_chance: 0.3,
            max_count: 25,
        }
    }
}

impl ScreenBloodSettings {
    /// The load order's settings, the masters' values where it sets
    /// none. Reads the settings: call once.
    pub fn read(world: &World<'_>) -> ScreenBloodSettings {
        let d = ScreenBloodSettings::default();
        let f = sky_world::settings::float_settings(
            world,
            &[
                "fBloodSplatterDuration",
                "fBloodSplatterFadeStart",
                "fBloodSplatterMinSize",
                "fBloodSplatterMaxSize",
                "fBloodSplatterMinOpacity",
                "fBloodSplatterMaxOpacity",
                "fBloodSplatterMinOpacity2",
                "fBloodSplatterMaxOpacity2",
                "fBloodSplatterOpacityChance",
            ],
        );
        let raw = sky_world::settings::raw_settings(world, &["iBloodSplatterMaxCount"]);
        let pick = |i: usize, x: f32| f[i].filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(x);
        let min_max = |lo: usize, hi: usize, dl: f32, dh: f32| {
            let (a, b) = (pick(lo, dl), pick(hi, dh));
            (a.min(b), a.max(b))
        };
        let (min_size, max_size) = min_max(2, 3, d.min_size, d.max_size);
        let (min_opacity, max_opacity) = min_max(4, 5, d.min_opacity, d.max_opacity);
        let (min_opacity2, max_opacity2) = min_max(6, 7, d.min_opacity2, d.max_opacity2);
        ScreenBloodSettings {
            duration: pick(0, d.duration).max(0.01),
            fade_start: pick(1, d.fade_start).min(1.0),
            min_size,
            max_size,
            min_opacity: min_opacity.min(1.0),
            max_opacity: max_opacity.min(1.0),
            min_opacity2: min_opacity2.min(1.0),
            max_opacity2: max_opacity2.min(1.0),
            opacity_chance: pick(8, d.opacity_chance).min(1.0),
            max_count: raw[0]
                .map(i32::from_le_bytes)
                .and_then(|v| usize::try_from(v).ok())
                .map_or(d.max_count, |v| v.min(MAX_SPLATS)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Splat {
    at: [f32; 2],
    size: f32,
    turn: f32,
    opacity: f32,
    cell: u8,
    age: f32,
}

/// The blood on the player's screen.
#[derive(Debug)]
pub struct ScreenBlood {
    settings: ScreenBloodSettings,
    splats: Vec<Splat>,
    rng: u64,
}

impl Default for ScreenBlood {
    fn default() -> Self {
        ScreenBlood::new(ScreenBloodSettings::default())
    }
}

impl ScreenBlood {
    pub fn new(settings: ScreenBloodSettings) -> ScreenBlood {
        ScreenBlood {
            settings,
            splats: Vec::new(),
            rng: 0x2545_F491_4F6C_DD1D,
        }
    }

    /// Uses the load order's settings (a splat already there keeps its own
    /// look).
    pub fn set_settings(&mut self, settings: ScreenBloodSettings) {
        self.settings = settings;
        self.splats.truncate(settings.max_count);
    }

    fn unit(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    /// A blow bloodied the player: a splat lands. The oldest goes when
    /// the screen holds as many as the setting says.
    pub fn hit(&mut self) {
        let s = self.settings;
        if s.max_count == 0 {
            return;
        }
        while self.splats.len() >= s.max_count {
            self.splats.remove(0);
        }
        let dim = self.unit() < s.opacity_chance;
        let opacity = if dim {
            self.between(s.min_opacity2, s.max_opacity2)
        } else {
            self.between(s.min_opacity, s.max_opacity)
        };
        let splat = Splat {
            at: [
                self.between(MARGIN, 1.0 - MARGIN),
                self.between(MARGIN, 1.0 - MARGIN),
            ],
            size: self.between(s.min_size, s.max_size),
            turn: self.between(0.0, std::f32::consts::TAU),
            opacity,
            cell: (self.unit() * 4.0) as u8 % 4,
            age: 0.0,
        };
        self.splats.push(splat);
    }

    /// Ages the splats `dt` seconds; those past their duration go.
    pub fn update(&mut self, dt: f32) {
        let life = self.settings.duration;
        self.splats.retain_mut(|s| {
            s.age += dt.max(0.0);
            s.age < life
        });
    }

    /// Takes every splat off (a load, the player's death and reload).
    pub fn clear(&mut self) {
        self.splats.clear();
    }

    pub fn count(&self) -> usize {
        self.splats.len()
    }

    /// How much of its opacity a splat of age `age` has: all until the
    /// fade starts, then less to nothing at the end of its life.
    pub fn visible(&self, age: f32) -> f32 {
        let s = &self.settings;
        let start = s.fade_start * s.duration;
        if age <= start {
            1.0
        } else {
            ((s.duration - age) / (s.duration - start).max(1e-3)).clamp(0.0, 1.0)
        }
    }

    /// What the renderer draws; none with no splat.
    pub fn frame(&self) -> Option<ScreenBloodFrame> {
        if self.splats.is_empty() {
            return None;
        }
        Some(ScreenBloodFrame {
            color: COLOR_TEXTURE.into(),
            alpha: ALPHA_TEXTURE.into(),
            splats: self
                .splats
                .iter()
                .map(|s| ScreenSplat {
                    center: s.at,
                    size: s.size,
                    turn: s.turn,
                    opacity: s.opacity * self.visible(s.age),
                    cell: s.cell,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_leaves_a_splat_within_the_settings_ranges() {
        let s = ScreenBloodSettings::default();
        let mut b = ScreenBlood::new(s);
        assert!(b.frame().is_none());
        for _ in 0..20 {
            b.hit();
        }
        let frame = b.frame().expect("splats");
        assert_eq!(frame.splats.len(), 20);
        for p in &frame.splats {
            assert!((s.min_size..=s.max_size).contains(&p.size), "{p:?}");
            assert!(
                (s.min_opacity2..=s.max_opacity).contains(&p.opacity),
                "{p:?}"
            );
            assert!(p.cell < 4);
            assert!(p.center.iter().all(|c| (MARGIN..=1.0 - MARGIN).contains(c)));
        }
        // Both opacity ranges are used over a few dozen blows.
        let mut b = ScreenBlood::new(s);
        for _ in 0..24 {
            b.hit();
            b.update(0.0);
        }
        let ops: Vec<f32> = b
            .frame()
            .unwrap()
            .splats
            .iter()
            .map(|p| p.opacity)
            .collect();
        assert!(ops.iter().any(|&o| o < s.min_opacity), "{ops:?}");
        assert!(ops.iter().any(|&o| o > s.max_opacity2), "{ops:?}");
    }

    #[test]
    fn splats_hold_then_fade_and_go_at_the_end_of_their_duration() {
        let mut b = ScreenBlood::default();
        b.hit();
        let full = b.frame().unwrap().splats[0].opacity;
        // 20 s, fading from 40 % of it: 8 s.
        b.update(7.9);
        assert_eq!(b.frame().unwrap().splats[0].opacity, full);
        b.update(6.1);
        let half = b.frame().unwrap().splats[0].opacity;
        assert!((half - full * 0.5).abs() < 1e-3, "{half} of {full}");
        b.update(5.9);
        assert_eq!(b.count(), 1);
        b.update(0.2);
        assert_eq!(b.count(), 0);
        assert!(b.frame().is_none());
    }

    #[test]
    fn no_more_splats_than_the_setting_and_clearing_takes_them_all() {
        let mut b = ScreenBlood::new(ScreenBloodSettings {
            max_count: 3,
            ..ScreenBloodSettings::default()
        });
        for _ in 0..10 {
            b.hit();
        }
        assert_eq!(b.count(), 3);
        b.clear();
        assert_eq!(b.count(), 0);
        // None allowed, none drawn; a hostile setting does not overflow
        // the renderer's list.
        let mut none = ScreenBlood::new(ScreenBloodSettings {
            max_count: 0,
            ..ScreenBloodSettings::default()
        });
        none.hit();
        assert_eq!(none.count(), 0);
    }
}
