//! Climates and weathers resolved from the load order: the data the
//! time-of-day model in [`crate::sky`] works on.

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::weather::{ClimateTiming, DirectionalAmbient, TodColors, WeatherData, WeatherFog};
use sky_records::{Clmt, RecordBody, RecordView, Wrld, Wthr};

use crate::error::{Error, Result};
use crate::exterior::normalize_texture_path;
use crate::index::World;

/// `WRLD` `PNAM` bit: the climate comes from the parent worldspace.
pub use crate::exterior::PARENT_USE_CLIMATE;

/// One weather a climate can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClimateWeather {
    pub weather: GlobalFormId,
    pub chance: i32,
    pub global: GlobalFormId,
}

/// A resolved `CLMT`.
#[derive(Debug, Clone, PartialEq)]
pub struct Climate {
    pub id: GlobalFormId,
    pub edid: String,
    pub weathers: Vec<ClimateWeather>,
    /// Normalised (`textures/...`, lowercase) sun and glare textures.
    pub sun_texture: Option<String>,
    pub glare_texture: Option<String>,
    /// Sky model (`Sky\Stars.nif`) normalised to a `meshes/` path.
    pub model: Option<String>,
    pub timing: Option<ClimateTiming>,
}

/// One cloud layer of a weather: its texture plus per-layer parameters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CloudLayer {
    /// Layer index (`00TX` is 0); also the cloud mesh index.
    pub layer: u8,
    /// Normalised texture path.
    pub texture: String,
    pub colors: TodColors,
    pub alphas: [f32; 4],
    /// Raw speed bytes `[x, y]` (127 is still).
    pub speed: [u8; 2],
}

/// A resolved `WTHR`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weather {
    pub edid: String,
    /// `NAM0` colours indexed by `WeatherColor`.
    pub colors: Vec<TodColors>,
    pub fog: Option<WeatherFog>,
    pub data: Option<WeatherData>,
    pub directional_ambient: Vec<DirectionalAmbient>,
    /// Layers that have a texture, ascending.
    pub clouds: Vec<CloudLayer>,
    /// Normalised `MODL`, if the weather has its own sky model.
    pub model: Option<String>,
}

/// `Sky\Stars.nif` to `meshes/sky/stars.nif`.
pub fn normalize_sky_model_path(raw: &str) -> String {
    let mut p: String = raw
        .chars()
        .map(|c| match c {
            '\\' => '/',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    while p.starts_with('/') {
        p.remove(0);
    }
    if !p.starts_with("meshes/") {
        p.insert_str(0, "meshes/");
    }
    p
}

impl Weather {
    /// Builds a [`Weather`] from its record.
    pub fn from_record(w: &Wthr<'_>) -> Weather {
        let mut clouds: Vec<CloudLayer> = w
            .cloud_textures
            .iter()
            .filter(|(_, t)| !t.is_empty())
            .map(|(layer, tex)| {
                let i = usize::from(*layer);
                CloudLayer {
                    layer: *layer,
                    texture: normalize_texture_path(tex),
                    colors: w.cloud_colors.get(i).copied().unwrap_or_default(),
                    alphas: w.cloud_alphas.get(i).copied().unwrap_or([1.0; 4]),
                    speed: [
                        w.cloud_speed_x.get(i).copied().unwrap_or(127),
                        w.cloud_speed_y.get(i).copied().unwrap_or(127),
                    ],
                }
            })
            .collect();
        clouds.sort_by_key(|c| c.layer);
        Weather {
            edid: w.edid.to_string(),
            colors: w.colors.clone(),
            fog: w.fog,
            data: w.data,
            directional_ambient: w.directional_ambient.clone(),
            clouds,
            model: w.model.as_deref().map(normalize_sky_model_path),
        }
    }
}

impl World<'_> {
    fn decoded<T>(
        &self,
        id: GlobalFormId,
        sig: &[u8; 4],
        what: &str,
        f: impl FnOnce(&RecordBody<'_>, u32) -> Result<T>,
    ) -> Result<T> {
        let missing = || Error::RecordNotFound(format!("{what} {id:?}"));
        let loc = *self.records.get(&id).ok_or_else(missing)?;
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*sig) {
            return Err(missing());
        }
        let body = RecordBody::new(&rec)?;
        f(&body, loc.plugin)
    }

    /// The climate of `world`: its `CNAM`, or the parent's when `PNAM` says
    /// the climate is inherited. `Ok(None)` when there is none.
    pub fn worldspace_climate(&self, world: GlobalFormId) -> Result<Option<GlobalFormId>> {
        let mut id = world;
        for _ in 0..8 {
            let (climate, parent, inherit) =
                self.decoded(id, b"WRLD", "worldspace", |body, plugin| {
                    let w = Wrld::decode(body, false)?;
                    let resolve =
                        |f: sky_records::FormRef| self.order.resolve(plugin as usize, f.raw()).ok();
                    Ok((
                        w.climate.filter(|c| !c.is_null()).and_then(resolve),
                        w.parent.and_then(resolve),
                        w.parent_flags.unwrap_or(0) & PARENT_USE_CLIMATE != 0,
                    ))
                })?;
            match (climate, parent, inherit) {
                (Some(c), _, false) => return Ok(Some(c)),
                (_, Some(p), true) => id = p,
                (c, _, _) => return Ok(c),
            }
        }
        Ok(None)
    }

    /// Decodes the winning `CLMT` of `id`.
    pub fn climate(&self, id: GlobalFormId) -> Result<Climate> {
        self.decoded(id, b"CLMT", "climate", |body, plugin| {
            let c = Clmt::decode(body, false)?;
            let resolve = |f: sky_records::FormRef| {
                self.order
                    .resolve(plugin as usize, f.raw())
                    .unwrap_or(GlobalFormId::NULL)
            };
            Ok(Climate {
                id,
                edid: c.edid.to_string(),
                weathers: c
                    .weathers
                    .iter()
                    .map(|w| ClimateWeather {
                        weather: resolve(w.weather),
                        chance: w.chance,
                        global: resolve(w.global),
                    })
                    .collect(),
                sun_texture: c
                    .sun_texture
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map(normalize_texture_path),
                glare_texture: c
                    .glare_texture
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map(normalize_texture_path),
                model: c
                    .model
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map(normalize_sky_model_path),
                timing: c.timing,
            })
        })
    }

    /// Decodes the winning `WTHR` of `id`.
    pub fn weather(&self, id: GlobalFormId) -> Result<Weather> {
        self.decoded(id, b"WTHR", "weather", |body, _| {
            Ok(Weather::from_record(&Wthr::decode(body, false)?))
        })
    }

    /// The weather with this EditorID (case-insensitive).
    pub fn weather_id(&self, edid: &str) -> Option<GlobalFormId> {
        self.weathers
            .get(&edid.to_ascii_lowercase())
            .map(|(id, _)| *id)
    }

    /// EditorIDs (as written) of every weather.
    pub fn weather_edids(&self) -> impl Iterator<Item = &str> {
        self.weathers.values().map(|(_, e)| e.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_model_paths_are_normalised() {
        assert_eq!(
            normalize_sky_model_path("Sky\\Stars.nif"),
            "meshes/sky/stars.nif"
        );
        assert_eq!(
            normalize_sky_model_path("meshes\\Sky\\Stars.NIF"),
            "meshes/sky/stars.nif"
        );
    }

    #[test]
    fn weather_joins_cloud_parameters_by_layer() {
        let w = Wthr {
            edid: "T".into(),
            cloud_textures: vec![
                (3, "Sky\\B.dds".into()),
                (0, "Sky\\A.dds".into()),
                (5, "".into()),
            ],
            cloud_speed_x: vec![130; 32],
            cloud_colors: vec![[[1, 2, 3, 0]; 4]; 4],
            cloud_alphas: vec![[0.5; 4]; 2],
            ..Wthr::default()
        };
        let t = Weather::from_record(&w);
        assert_eq!(t.clouds.len(), 2);
        assert_eq!(
            (t.clouds[0].layer, t.clouds[0].texture.as_str()),
            (0, "textures/sky/a.dds")
        );
        assert_eq!(t.clouds[0].alphas, [0.5; 4]);
        assert_eq!(t.clouds[0].speed, [130, 127]);
        assert_eq!(t.clouds[1].layer, 3);
        assert_eq!(t.clouds[1].alphas, [1.0; 4]); // past JNAM: opaque
        assert_eq!(t.clouds[1].colors[0], [1, 2, 3, 0]);
    }
}
