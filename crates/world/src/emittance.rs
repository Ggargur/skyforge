//! External emittance: the colour a reference's `XEMI` gives the shapes of
//! its model that have the `External_Emittance` shader flag (Whiterun's
//! windows, glow fills).
//!
//! From the Creation Kit wiki: "Reference" (the Emittance tab: an Interior
//! Light keeps one colour, an Exterior Light, a region, "will change in
//! accordance with the daylight of the region chosen") and "Weather"
//! (Effect Lighting is "the color used for object reference External
//! Emittance which is determined by the active weather in a Region").
//! Vanilla's emittance regions (`FXLightRegion*`) lie in
//! `FXLightWorldSpace` with one weather each: the region's own weather
//! gives the colour, not the weather shown where the reference stands.
//! With several, the most likely one is taken. UNVERIFIED: no vanilla
//! region has more than one.

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::items::Ligh;
use sky_records::weather::{Rgba, TodColors, WeatherColor};

use crate::World;
use crate::sky::{Rgb, TodWeights, rgb};

/// Where a reference's emittance colour comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emittance {
    /// A light (`LIGH`): its colour, always.
    Light(Rgba),
    /// A region (`REGN`): its weather's Effect Lighting colour, which
    /// changes with the time of day.
    Region(TodColors),
}

impl Emittance {
    /// The colour under the time-of-day `weights` (0..1 per channel).
    pub fn color(&self, weights: &TodWeights) -> Rgb {
        match self {
            Emittance::Light(c) => rgb(*c),
            Emittance::Region(c) => weights.mix_colors(c),
        }
    }
}

impl World<'_> {
    /// The emittance source `id` (a reference's `XEMI`), resolved; `None`
    /// when it is neither a light with data nor a region with a weather
    /// that has an Effect Lighting colour.
    pub fn emittance(&self, id: GlobalFormId) -> Option<Emittance> {
        let sig = self.with_record(id, |info, _| info.signature.0)?.ok()?;
        match &sig {
            b"LIGH" => self
                .with_record(id, |_, body| Ligh::decode(body, false).ok()?.data)?
                .ok()?
                .map(|d| Emittance::Light(d.color.to_le_bytes())),
            b"REGN" => {
                let (_, list) = self.region_weathers(id)?;
                // The most likely weather; the first of equals.
                let best = list
                    .iter()
                    .rev()
                    .max_by_key(|w| w.chance)
                    .map(|w| w.weather)?;
                let weather = self.weather(best).ok()?;
                let c = weather.colors.get(WeatherColor::EffectLighting as usize)?;
                Some(Emittance::Region(*c))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use sky_esp::testutil::{group, record, sub, tes4, zstr};

    use super::*;
    use crate::testutil::{gid, world_of};

    /// Effect Lighting of `FXWthrInvertWindowsWhiterun` (0008277A):
    /// sunrise, day, sunset, night.
    const WINDOWS: TodColors = [
        [124, 70, 16, 0],
        [0, 0, 0, 0],
        [243, 118, 54, 0],
        [242, 176, 55, 0],
    ];

    fn wthr(id: u32, effect: TodColors) -> Vec<u8> {
        let mut nam0 = Vec::new();
        for slot in 0..17 {
            let colors = if slot == WeatherColor::EffectLighting as usize {
                effect
            } else {
                [[9, 9, 9, 0]; 4]
            };
            nam0.extend(colors.as_flattened());
        }
        let mut body = sub(b"EDID", &zstr("FX"));
        body.extend(sub(b"NAM0", &nam0));
        record(b"WTHR", 0, id, &body)
    }

    fn regn(id: u32, weathers: &[(u32, i32)]) -> Vec<u8> {
        let mut body = sub(b"EDID", &zstr("FXLightRegion"));
        body.extend(sub(b"RDAT", &[3, 0, 0, 0, 0, 100, 0, 0]));
        let list: Vec<u8> = weathers
            .iter()
            .flat_map(|&(w, c)| {
                let mut v = w.to_le_bytes().to_vec();
                v.extend(c.to_le_bytes());
                v.extend(0u32.to_le_bytes());
                v
            })
            .collect();
        body.extend(sub(b"RDWT", &list));
        record(b"REGN", 0, id, &body)
    }

    fn ligh(id: u32, color: [u8; 4]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(0i32.to_le_bytes()); // time
        data.extend(256u32.to_le_bytes()); // radius
        data.extend(color);
        data.extend(0u32.to_le_bytes()); // flags
        for f in [1.0f32, 90.0, 0.0, 0.0, 0.0, 0.0] {
            data.extend(f.to_le_bytes());
        }
        data.extend(0u32.to_le_bytes()); // value
        data.extend(0.0f32.to_le_bytes()); // weight
        let mut body = sub(b"EDID", &zstr("Candle"));
        body.extend(sub(b"DATA", &data));
        record(b"LIGH", 0, id, &body)
    }

    /// Weathers 0x800 (the windows' colours) and 0x801 (another);
    /// regions 0x820 (0x800 only) and 0x821 (0x801 at 30, 0x800 at 70);
    /// the light 0x830.
    fn plugin() -> Vec<u8> {
        let mut weathers = wthr(0x800, WINDOWS);
        weathers.extend(wthr(0x801, [[1, 2, 3, 0]; 4]));
        let mut regions = regn(0x820, &[(0x800, 100)]);
        regions.extend(regn(0x821, &[(0x801, 30), (0x800, 70)]));
        let mut f = tes4(1, 9, &[], None);
        f.extend(group(*b"WTHR", 0, &weathers));
        f.extend(group(*b"REGN", 0, &regions));
        f.extend(group(*b"LIGH", 0, &ligh(0x830, [255, 128, 0, 0])));
        f
    }

    #[test]
    fn a_region_gives_its_weathers_effect_lighting_by_time_of_day() {
        let world = world_of(vec![("Test.esm", plugin())]).expect("world");
        let e = world.emittance(gid(0x820)).expect("region");
        assert_eq!(e, Emittance::Region(WINDOWS));
        let day = TodWeights {
            day: 1.0,
            ..TodWeights::default()
        };
        let night = TodWeights {
            night: 1.0,
            ..TodWeights::default()
        };
        // Whiterun's windows: dark by day, amber at night.
        assert_eq!(e.color(&day), [0.0; 3]);
        assert_eq!(e.color(&night), rgb([242, 176, 55, 0]));
        // The most likely weather of the region.
        assert_eq!(
            world.emittance(gid(0x821)),
            Some(Emittance::Region(WINDOWS))
        );
    }

    #[test]
    fn a_light_gives_its_colour_and_other_records_none() {
        let world = world_of(vec![("Test.esm", plugin())]).expect("world");
        let e = world.emittance(gid(0x830)).expect("light");
        assert_eq!(e, Emittance::Light([255, 128, 0, 0]));
        assert_eq!(e.color(&TodWeights::default()), rgb([255, 128, 0, 0]));
        assert_eq!(world.emittance(gid(0x800)), None, "a weather");
        assert_eq!(world.emittance(gid(0x999)), None, "nothing");
    }
}
