//! External emittance of placed references (#178): each frame, the colour
//! of every emittance source the scene's instances name (their `XEMI`),
//! from [`sky_world::emittance`] at the game clock's hour. Whiterun's
//! windows name a region whose colour is black by day and amber at night;
//! without it the windows glow the NIF's white all day.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_render::PointLight;
use sky_world::emittance::Emittance;
use sky_world::sky::{Rgb, TodWeights};

/// Resolved emittance sources, kept for the run (a handful of lights and
/// regions).
#[derive(Debug, Default)]
pub struct Emitters {
    known: HashMap<u64, Option<Emittance>>,
}

impl Emitters {
    /// Gives every light that names a source that source's colour under
    /// `weights`, at the light's strength. A light whose source does not
    /// resolve keeps its own.
    pub fn light(
        &mut self,
        lights: &mut [PointLight],
        resolve: impl Fn(GlobalFormId) -> Option<Emittance>,
        weights: &TodWeights,
    ) {
        for l in lights {
            let Some((source, strength)) = l.emittance else {
                continue;
            };
            let e = self
                .known
                .entry(source)
                .or_insert_with(|| resolve(GlobalFormId(source)));
            if let Some(e) = e {
                l.color = glam::Vec3::from(e.color(weights)) * strength;
            }
        }
    }

    /// The colour of each of `sources` (raw [`GlobalFormId`]s, as the
    /// scene lists them) under `weights`; `None` for a source that does
    /// not resolve (its shapes keep the NIF's colour). `resolve` runs once
    /// per source.
    pub fn colors(
        &mut self,
        sources: &[u64],
        resolve: impl Fn(GlobalFormId) -> Option<Emittance>,
        weights: &TodWeights,
    ) -> Vec<(u64, Option<Rgb>)> {
        sources
            .iter()
            .map(|&s| {
                let e = self
                    .known
                    .entry(s)
                    .or_insert_with(|| resolve(GlobalFormId(s)));
                (s, e.map(|e| e.color(weights)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn sources_resolve_once_and_follow_the_time_of_day() {
        let calls = Cell::new(0);
        let resolve = |id: GlobalFormId| {
            calls.set(calls.get() + 1);
            (id.0 == 1).then_some(Emittance::Region([
                [124, 70, 16, 0],
                [0, 0, 0, 0],
                [243, 118, 54, 0],
                [242, 176, 55, 0],
            ]))
        };
        let day = TodWeights {
            day: 1.0,
            ..TodWeights::default()
        };
        let night = TodWeights {
            night: 1.0,
            ..TodWeights::default()
        };
        let mut e = Emitters::default();
        assert_eq!(
            e.colors(&[1, 2], resolve, &day),
            [(1, Some([0.0; 3])), (2, None)]
        );
        let lit = e.colors(&[1], resolve, &night);
        assert_eq!(lit[0].1.map(|c| (c[0] * 255.0).round()), Some(242.0));
        assert_eq!(calls.get(), 2, "each source resolves once");

        let light = |emittance| PointLight {
            position: glam::Vec3::ZERO,
            color: glam::Vec3::ONE,
            radius: 1.0,
            falloff: 1.0,
            flicker: None,
            emittance,
        };
        let mut lights = [light(Some((1, 2.0))), light(Some((2, 2.0))), light(None)];
        e.light(&mut lights, resolve, &day);
        assert_eq!(lights[0].color, glam::Vec3::ZERO);
        e.light(&mut lights, resolve, &night);
        assert_eq!((lights[0].color.x * 255.0).round(), 484.0);
        assert_eq!(lights[1].color, glam::Vec3::ONE, "no such source");
        assert_eq!(lights[2].color, glam::Vec3::ONE);
    }
}
