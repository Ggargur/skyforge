//! Climates and weathers resolved from the load order: the data the
//! time-of-day model in [`crate::sky`] works on.

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::sound::REGION_WEATHER;
use sky_records::weather::{ClimateTiming, DirectionalAmbient, TodColors, WeatherData, WeatherFog};
use sky_records::weather::{
    ParticleData, WEATHER_CLOUDY, WEATHER_PLEASANT, WEATHER_RAINY, WEATHER_SNOW,
};
use sky_records::{Cell, Clmt, RecordBody, RecordView, Regn, Spgd, Wrld, Wthr};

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

/// `WTHR` `SNAM` sound types (xEdit).
pub const WEATHER_SOUND_DEFAULT: u32 = 0;
pub const WEATHER_SOUND_PRECIPITATION: u32 = 1;
pub const WEATHER_SOUND_WIND: u32 = 2;
pub const WEATHER_SOUND_THUNDER: u32 = 3;

/// A resolved `SPGD`: the particles of a weather's precipitation.
#[derive(Debug, Clone, PartialEq)]
pub struct Precipitation {
    pub id: GlobalFormId,
    pub edid: String,
    /// Normalised `textures/...` path.
    pub texture: String,
    pub data: ParticleData,
}

/// A resolved `WTHR`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weather {
    /// Set by [`World::weather`].
    pub id: Option<GlobalFormId>,
    /// `MNAM`, resolved (set by [`World::weather`]).
    pub precipitation: Option<GlobalFormId>,
    /// `SNAM`: sound descriptors with their type (set by
    /// [`World::weather`]).
    pub sounds: Vec<(GlobalFormId, u32)>,
    pub edid: String,
    /// `NAM0` colours indexed by `WeatherColor`.
    pub colors: Vec<TodColors>,
    pub fog: Option<WeatherFog>,
    pub data: Option<WeatherData>,
    pub directional_ambient: Vec<DirectionalAmbient>,
    /// Layers that have a texture and are not disabled (`NAM1`),
    /// ascending.
    pub clouds: Vec<CloudLayer>,
    /// Normalised `MODL`, if the weather has its own sky model.
    pub model: Option<String>,
    /// `IMSP`: the grade at sunrise, by day, at sunset and by night.
    pub image_spaces: [crate::Grading; 4],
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

/// Whether `NAM1` (`disabled`) turns cloud layer `layer` off. Without
/// `NAM1` every layer is on.
pub fn cloud_layer_disabled(disabled: Option<u32>, layer: u8) -> bool {
    disabled.is_some_and(|bits| layer < 32 && bits >> layer & 1 != 0)
}

impl Weather {
    /// Builds a [`Weather`] from its record.
    pub fn from_record(w: &Wthr<'_>) -> Weather {
        let mut clouds: Vec<CloudLayer> = w
            .cloud_textures
            .iter()
            .filter(|(_, t)| !t.is_empty())
            // `NAM1` bit n set: layer n is disabled (UESP WTHR, xEdit
            // "Disabled Cloud Layers"); the game does not draw it, so its
            // texture is never needed (vanilla names never-shipped files
            // there, #175).
            .filter(|(layer, _)| !cloud_layer_disabled(w.disabled_cloud_layers, *layer))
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
            id: None,
            precipitation: None,
            sounds: Vec::new(),
            edid: w.edid.to_string(),
            colors: w.colors.clone(),
            fog: w.fog,
            data: w.data,
            directional_ambient: w.directional_ambient.clone(),
            clouds,
            model: w.model.as_deref().map(normalize_sky_model_path),
            // Resolved by `World::weather`.
            image_spaces: Default::default(),
        }
    }
}

impl Weather {
    /// Papyrus `Weather.GetClassification`: 0 pleasant, 1 cloudy, 2 rainy,
    /// 3 snow, `None` (-1) without a class flag.
    pub fn classification(&self) -> Option<u8> {
        let f = self.data?.flags;
        [
            WEATHER_PLEASANT,
            WEATHER_CLOUDY,
            WEATHER_RAINY,
            WEATHER_SNOW,
        ]
        .iter()
        .position(|bit| f & bit != 0)
        .map(|i| i as u8)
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
        self.decoded(id, b"WTHR", "weather", |body, plugin| {
            let w = Wthr::decode(body, false)?;
            let resolve = |f: sky_records::FormRef| {
                (!f.is_null())
                    .then(|| self.order.resolve(plugin as usize, f.raw()).ok())
                    .flatten()
            };
            Ok(Weather {
                id: Some(id),
                precipitation: w.precipitation.and_then(resolve),
                sounds: w
                    .sounds
                    .iter()
                    .filter_map(|&(s, kind)| Some((resolve(s)?, kind)))
                    .collect(),
                image_spaces: w.image_spaces.map_or_else(Default::default, |four| {
                    four.map(|f| resolve(f).and_then(|i| self.grading(i)).unwrap_or_default())
                }),
                ..Weather::from_record(&w)
            })
        })
    }

    /// Decodes the winning `SPGD` of `id`; an error without `DATA` or a
    /// texture (nothing to draw).
    pub fn precipitation(&self, id: GlobalFormId) -> Result<Precipitation> {
        self.decoded(id, b"SPGD", "precipitation", |body, _| {
            let p = Spgd::decode(body, false)?;
            let missing = || Error::RecordNotFound(format!("precipitation data of {id:?}"));
            Ok(Precipitation {
                id,
                edid: p.edid.to_string(),
                texture: p
                    .texture
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map(normalize_texture_path)
                    .ok_or_else(missing)?,
                data: p.data.ok_or_else(missing)?,
            })
        })
    }

    /// The regions `cell` is in (`XCLR`); none for what is no cell.
    pub fn cell_regions(&self, cell: GlobalFormId) -> Vec<GlobalFormId> {
        self.with_record(cell, |info, body| {
            if info.signature.0 != *b"CELL" {
                return Vec::new();
            }
            let Ok(c) = Cell::decode(body, info.localized) else {
                return Vec::new();
            };
            c.regions
                .iter()
                .filter(|r| !r.is_null())
                .filter_map(|r| self.order.resolve(info.plugin, r.raw()).ok())
                .collect()
        })
        .and_then(Result::ok)
        .unwrap_or_default()
    }

    /// The weather list of the regions `cell` is in (`XCLR`): the list of
    /// its highest priority region that has one (`RDAT` type 3 with
    /// `RDWT`). `None` when no region of the cell sets the weather, so
    /// the climate's list applies. UNVERIFIED: that the priority alone
    /// picks the region (the override flag is set on all but the vanilla
    /// effect regions).
    pub fn cell_weathers(&self, cell: GlobalFormId) -> Option<Vec<ClimateWeather>> {
        let mut best: Option<(u8, Vec<ClimateWeather>)> = None;
        for region in self.cell_regions(cell) {
            if let Some((priority, list)) = self.region_weathers(region)
                && best.as_ref().is_none_or(|(p, _)| priority > *p)
            {
                best = Some((priority, list));
            }
        }
        best.map(|(_, list)| list)
    }

    /// The weather entry (`RDAT` type 3 with `RDWT`) of region `region`:
    /// its priority and weather list. `None` when `region` is not a
    /// `REGN` or sets no weather. An entry whose weather does not resolve
    /// (a missing master) is left out: it could not be shown.
    pub fn region_weathers(&self, region: GlobalFormId) -> Option<(u8, Vec<ClimateWeather>)> {
        self.with_record(region, |info, body| {
            if info.signature.0 != *b"REGN" {
                return None;
            }
            let r = Regn::decode(body, info.localized).ok()?;
            let e = r
                .entries
                .iter()
                .find(|e| e.kind == REGION_WEATHER && !e.weathers.is_empty())?;
            let resolve = |f: sky_records::FormRef| {
                self.order
                    .resolve(info.plugin, f.raw())
                    .ok()
                    .filter(|id| *id != GlobalFormId::NULL)
            };
            let list = e
                .weathers
                .iter()
                .filter_map(|w| {
                    Some(ClimateWeather {
                        weather: resolve(w.weather)?,
                        chance: w.chance,
                        global: resolve(w.global).unwrap_or(GlobalFormId::NULL),
                    })
                })
                .collect();
            Some((e.priority, list))
        })?
        .ok()?
    }

    /// The weathers that can be picked at grid cell `(x, y)` of `world`:
    /// its regions' list, else the climate's. Empty without either.
    pub fn weather_choices(&self, world: GlobalFormId, x: i32, y: i32) -> Vec<ClimateWeather> {
        if let Some(list) = self
            .exterior_id(world, x, y)
            .and_then(|cell| self.cell_weathers(cell))
        {
            return list;
        }
        self.worldspace_climate(world)
            .ok()
            .flatten()
            .and_then(|c| self.climate(c).ok())
            .map(|c| c.weathers)
            .unwrap_or_default()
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
    use sky_esp::testutil::{group, record, sub, tes4, zstr};

    use super::*;
    use crate::testutil::{gid, world_of};

    fn wthr(id: u32, name: &str, flags: u8, extra: &[u8]) -> Vec<u8> {
        let mut data = [0u8; 19];
        data[11] = flags;
        let mut body = sub(b"EDID", &zstr(name));
        body.extend(sub(b"DATA", &data));
        body.extend_from_slice(extra);
        record(b"WTHR", 0, id, &body)
    }

    fn wlst(entries: &[(u32, i32)]) -> Vec<u8> {
        entries
            .iter()
            .flat_map(|&(w, c)| {
                let mut v = w.to_le_bytes().to_vec();
                v.extend(c.to_le_bytes());
                v.extend(0u32.to_le_bytes());
                v
            })
            .collect()
    }

    fn regn(id: u32, priority: u8, weathers: &[(u32, i32)]) -> Vec<u8> {
        let mut body = sub(b"EDID", &zstr("R"));
        // A sound entry first: only the weather entry counts.
        body.extend(sub(b"RDAT", &[7, 0, 0, 0, 1, 90, 0, 0]));
        if !weathers.is_empty() {
            body.extend(sub(b"RDAT", &[3, 0, 0, 0, 1, priority, 0, 0]));
            body.extend(sub(b"RDWT", &wlst(weathers)));
        }
        record(b"REGN", 0, id, &body)
    }

    /// Weathers 0x800 (pleasant, rain sound and particles), 0x801 (snow)
    /// and 0x802 (no class); the particles 0x810; regions 0x820 (priority
    /// 50), 0x821 (priority 60) and 0x822 (no weather).
    fn plugin() -> Vec<u8> {
        let mut extra = sub(b"MNAM", &0x810u32.to_le_bytes());
        let mut snam = 0x900u32.to_le_bytes().to_vec();
        snam.extend(1u32.to_le_bytes());
        extra.extend(sub(b"SNAM", &snam));
        let mut weathers = wthr(0x800, "Rain", 0x04, &extra);
        weathers.extend(wthr(0x801, "Snow", 0x08, &[]));
        weathers.extend(wthr(0x802, "Odd", 0, &[]));
        let mut spgd_data: Vec<u8> = [675.0f32, 0.0, 0.35, 2.0, 0.0, 0.0, 0.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        for v in [4u32, 2, 0, 1300] {
            spgd_data.extend(v.to_le_bytes());
        }
        spgd_data.extend(1.0f32.to_le_bytes());
        let mut spgd = sub(b"EDID", &zstr("RainParticles"));
        spgd.extend(sub(b"DATA", &spgd_data));
        spgd.extend(sub(b"ICON", &zstr("Effects\\Rain.dds")));
        let mut regions = regn(0x820, 50, &[(0x800, 100)]);
        regions.extend(regn(0x821, 60, &[(0x801, 70), (0x802, 30)]));
        regions.extend(regn(0x822, 99, &[]));
        let cell = |id: u32, regions: &[u32]| {
            let mut body = sub(b"DATA", &[0, 0]);
            if !regions.is_empty() {
                let d: Vec<u8> = regions.iter().flat_map(|r| r.to_le_bytes()).collect();
                body.extend(sub(b"XCLR", &d));
            }
            record(b"CELL", 0, id, &body)
        };
        let mut cells = cell(0x830, &[0x820, 0x821, 0x822]);
        cells.extend(cell(0x831, &[0x822]));
        cells.extend(cell(0x832, &[]));
        let mut f = tes4(1, 9, &[], None);
        f.extend(group(*b"WTHR", 0, &weathers));
        f.extend(group(*b"SPGD", 0, &record(b"SPGD", 0, 0x810, &spgd)));
        f.extend(group(*b"REGN", 0, &regions));
        // Interior cells are enough: only XCLR is read.
        f.extend(group(
            *b"CELL",
            0,
            &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)),
        ));
        f
    }

    #[test]
    fn weather_resolves_its_class_precipitation_and_sounds() {
        let world = world_of(vec![("Test.esm", plugin())]).expect("world");
        let rain = world.weather(gid(0x800)).expect("rain");
        assert_eq!(rain.id, Some(gid(0x800)));
        assert_eq!(rain.classification(), Some(2));
        assert_eq!(rain.precipitation, Some(gid(0x810)));
        assert_eq!(rain.sounds, vec![(gid(0x900), WEATHER_SOUND_PRECIPITATION)]);
        let snow = world.weather(gid(0x801)).expect("snow");
        assert_eq!((snow.classification(), snow.precipitation), (Some(3), None));
        assert_eq!(
            world.weather(gid(0x802)).expect("odd").classification(),
            None
        );
        let p = world.precipitation(gid(0x810)).expect("particles");
        assert_eq!(p.texture, "textures/effects/rain.dds");
        assert_eq!(p.data.box_size, Some(1300));
        assert!(world.precipitation(gid(0x800)).is_err());
    }

    #[test]
    fn the_highest_priority_region_with_weather_sets_the_list() {
        let world = world_of(vec![("Test.esm", plugin())]).expect("world");
        let list = world.cell_weathers(gid(0x830)).expect("list");
        assert_eq!(
            list.iter()
                .map(|w| (w.weather, w.chance))
                .collect::<Vec<_>>(),
            vec![(gid(0x801), 70), (gid(0x802), 30)]
        );
        assert!(
            world.cell_weathers(gid(0x831)).is_none(),
            "no weather entry"
        );
        assert!(world.cell_weathers(gid(0x832)).is_none(), "no regions");
        assert!(world.cell_weathers(gid(0x800)).is_none(), "not a cell");
    }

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

    /// `NAM1` bit n disables layer n: vanilla `SkyrimCloudy` names
    /// never-shipped textures in its disabled layers 0, 1 and 3 (#175).
    #[test]
    fn disabled_cloud_layers_are_dropped() {
        let w = Wthr {
            edid: "SkyrimCloudy".into(),
            cloud_textures: vec![
                (0, "Sky\\OblivionCloudCloudyUpper01.dds".into()),
                (1, "Sky\\WastelandCloudHorizon01.dds".into()),
                (3, "Sky\\SkyrimClouds04.dds".into()),
                (8, "Sky\\SkyrimCloudsLower01.dds".into()),
                (28, "Sky\\SkyrimCloudsFill.dds".into()),
            ],
            disabled_cloud_layers: Some(0xef9e_f0ff),
            ..Wthr::default()
        };
        let layers: Vec<u8> = Weather::from_record(&w)
            .clouds
            .iter()
            .map(|c| c.layer)
            .collect();
        assert_eq!(layers, [8, 28]);
        // Without NAM1 every layer with a texture is on.
        let all = Wthr {
            disabled_cloud_layers: None,
            ..w
        };
        assert_eq!(Weather::from_record(&all).clouds.len(), 5);
    }

    /// `IMSP` resolves to the four records' grades; a slot naming no image
    /// space is the identity.
    #[test]
    fn a_weather_carries_its_image_spaces() {
        let cnam: Vec<u8> = [1.5f32, 1.1, 1.4]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let mut imgs = sub(b"EDID", &zstr("Day"));
        imgs.extend(sub(b"CNAM", &cnam));
        let imsp: Vec<u8> = [0u32, 0x700, 0x999, 0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let mut file = tes4(0, 0, &[], None);
        file.extend(group(*b"IMGS", 0, &record(b"IMGS", 0, 0x700, &imgs)));
        let clear = wthr(0x800, "Clear", 0, &sub(b"IMSP", &imsp));
        file.extend(group(*b"WTHR", 0, &clear));
        let w = world_of(vec![("Test.esm", file)]).expect("world");
        let got = w.weather(gid(0x800)).expect("clear").image_spaces;
        assert_eq!((got[1].saturation, got[1].contrast), (1.5, 1.4));
        for i in [0, 2, 3] {
            assert_eq!(got[i], crate::Grading::default(), "slot {i}");
        }
    }
}
