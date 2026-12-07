//! Sky and weather for exteriors: picks the climate and weather, advances the
//! game clock, and turns the pure model of [`sky_world::sky`] into the
//! renderer's [`Lighting`], [`Fog`] and [`SkyFrame`].
//!
//! TODO (#31): the original blends between weathers over time (`DATA`
//! transition delta); the public documentation does not specify the curve
//! and the weather never changes in the viewer, so a run keeps one weather.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use glam::Vec3;
use sky_dds::Dds;
use sky_loadorder::GlobalFormId;
use sky_render::{
    CloudFrame, Fog, Lighting, Model, ModelOptions, PointLight, Renderer, SkyFrame, SunFrame,
    TextureUpload,
};
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::sky::{FogState, Pick, SkyState, Timing, pick_weather, sky_state};
use sky_world::weather::{Climate, Weather};

/// Atmosphere dome and cloud layers; the climate supplies the stars model.
pub const ATMOSPHERE_MODEL: &str = "meshes/sky/atmosphere.nif";
pub const CLOUDS_MODEL: &str = "meshes/sky/clouds.nif";

/// Fallbacks when a climate names no sun or glare texture.
pub const DEFAULT_SUN_TEXTURE: &str = "textures/sky/sun.dds";
pub const DEFAULT_GLARE_TEXTURE: &str = "textures/sky/sunglare.dds";

/// The original's `timescale` global: game seconds per real second.
pub const DEFAULT_TIME_SCALE: f32 = 20.0;

/// The weather roll used at startup: always the first entry of the
/// climate's list that has a chance, so a run is reproducible.
pub const STARTUP_ROLL: u32 = 0;

/// A worldspace's climate with the chosen weather.
#[derive(Debug, Clone)]
pub struct SkyData {
    pub climate: Climate,
    pub weather: Weather,
    pub timing: Timing,
}

/// Resolves the climate of `worldspace` and the weather to show: `weather`
/// (an EditorID) when given, else the climate's first by chance. `Ok(None)`
/// when the worldspace has no climate.
pub fn open_sky(
    world: &World<'_>,
    worldspace: GlobalFormId,
    weather: Option<&str>,
) -> Result<Option<SkyData>> {
    let Some(cid) = world.worldspace_climate(worldspace)? else {
        return Ok(None);
    };
    let climate = world.climate(cid)?;
    let wid = match weather {
        Some(edid) => world
            .weather_id(edid)
            .ok_or_else(|| anyhow!("no weather {edid}"))?,
        None => {
            let picks: Vec<Pick> = climate
                .weathers
                .iter()
                .map(|w| Pick { chance: w.chance })
                .collect();
            let i = pick_weather(&picks, STARTUP_ROLL)
                .ok_or_else(|| anyhow!("climate {} lists no weather", climate.edid))?;
            climate.weathers[i].weather
        }
    };
    let weather = world.weather(wid)?;
    let timing = climate
        .timing
        .as_ref()
        .map_or_else(Timing::default, Timing::from_climate);
    Ok(Some(SkyData {
        climate,
        weather,
        timing,
    }))
}

/// The game clock: an hour of the day that advances `time_scale` game
/// seconds per real second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyClock {
    pub hour: f32,
    pub time_scale: f32,
    /// Game seconds since the clock started (drives cloud scrolling).
    pub game_seconds: f64,
}

impl SkyClock {
    pub fn new(hour: f32, time_scale: f32) -> SkyClock {
        SkyClock {
            hour: sky_world::sky::wrap_hour(hour),
            time_scale,
            game_seconds: 0.0,
        }
    }

    pub fn advance(&mut self, real_seconds: f32) {
        let game = f64::from(real_seconds) * f64::from(self.time_scale);
        self.game_seconds += game;
        self.hour = sky_world::sky::wrap_hour(self.hour + (game / 3600.0) as f32);
    }
}

fn vec3(c: [f32; 3]) -> Vec3 {
    Vec3::from_array(c)
}

/// Resolved fog as the renderer's [`Fog`]; none without a usable range.
pub fn fog(f: &FogState) -> Option<Fog> {
    (f.far > f.near).then(|| Fog {
        near: f.near,
        far: f.far,
        near_color: vec3(f.near_color),
        far_color: vec3(f.far_color),
        power: f.power,
        max: f.max,
    })
}

/// Sun, ambient (the weather's directional cube) and fog for objects and
/// terrain. The local point lights are kept.
pub fn lighting(s: &SkyState, points: Vec<PointLight>) -> Lighting {
    Lighting {
        fog: s.fog.as_ref().and_then(fog),
        sun_direction: -vec3(s.sun.to_sun),
        sun_color: vec3(s.sunlight),
        ambient: vec3(s.ambient()),
        ambient_cube: Some(s.ambient_cube.map(vec3)),
        points,
    }
}

/// The sky pass parameters. Cloud layers scroll by their speed over the
/// game time passed.
pub fn sky_frame(s: &SkyState, climate: &Climate, game_seconds: f64) -> SkyFrame {
    SkyFrame {
        upper: vec3(s.sky_upper),
        lower: vec3(s.sky_lower),
        horizon: vec3(s.horizon),
        stars: vec3(s.stars),
        clouds: s
            .clouds
            .iter()
            .map(|c| CloudFrame {
                layer: usize::from(c.layer),
                texture: c.texture.clone(),
                color: vec3(c.color),
                alpha: c.alpha,
                uv_offset: [
                    (f64::from(c.speed[0]) * game_seconds).rem_euclid(1.0) as f32,
                    (f64::from(c.speed[1]) * game_seconds).rem_euclid(1.0) as f32,
                ],
            })
            .collect(),
        sun: s.sun.up.then(|| SunFrame {
            to_sun: vec3(s.sun.to_sun),
            disc_color: vec3(s.sun_disc),
            glare_color: vec3(s.sun_glare),
            texture: climate
                .sun_texture
                .clone()
                .unwrap_or_else(|| DEFAULT_SUN_TEXTURE.to_owned()),
            glare_texture: climate
                .glare_texture
                .clone()
                .unwrap_or_else(|| DEFAULT_GLARE_TEXTURE.to_owned()),
        }),
    }
}

/// A sky's dome models and textures, read and decoded (on any thread) and
/// ready for [`Sky::install`].
#[derive(Default)]
pub struct SkyAssets {
    pub models: Vec<Model>,
    pub textures: Vec<(String, TextureUpload)>,
    /// Models and textures that failed to load: a missing cloud texture
    /// only hides that layer.
    pub problems: Vec<String>,
}

/// Texture paths a sky with `data` and dome `models` binds: the dome
/// parts' own (stars, galaxy), the weather's clouds, the sun and glare.
pub fn sky_textures(data: &SkyData, models: &[Model]) -> Vec<String> {
    let mut textures: Vec<String> = models
        .iter()
        .flat_map(|m| &m.shapes)
        .filter_map(|s| s.sky.as_ref()?.texture.clone())
        .collect();
    textures.extend(data.weather.clouds.iter().map(|c| c.texture.clone()));
    textures.push(
        data.climate
            .sun_texture
            .clone()
            .unwrap_or_else(|| DEFAULT_SUN_TEXTURE.to_owned()),
    );
    textures.push(
        data.climate
            .glare_texture
            .clone()
            .unwrap_or_else(|| DEFAULT_GLARE_TEXTURE.to_owned()),
    );
    textures.sort_unstable();
    textures.dedup();
    textures
}

/// Reads and decodes the sky NIFs and every texture the weather and
/// climate use. No GPU work: run it on a worker.
pub fn read_sky_assets(data: &SkyData, vfs: &Vfs) -> SkyAssets {
    let opts = ModelOptions {
        sky_dome: true,
        ..ModelOptions::default()
    };
    let mut out = SkyAssets::default();
    let stars = data.climate.model.as_deref();
    for path in [Some(ATMOSPHERE_MODEL), Some(CLOUDS_MODEL), stars]
        .into_iter()
        .flatten()
    {
        match vfs
            .read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| Model::from_nif_bytes_with(&b, opts).map_err(|e| e.to_string()))
        {
            Ok(model) => out.models.push(model),
            Err(e) => out.problems.push(format!("sky model {path}: {e}")),
        }
    }
    for path in sky_textures(data, &out.models) {
        let up = vfs.read(&path).map_err(|e| e.to_string()).and_then(|b| {
            let dds = Dds::parse(&b).map_err(|e| e.to_string())?;
            TextureUpload::from_dds(&dds).map_err(|e| e.to_string())
        });
        match up {
            Ok(up) => out.textures.push((path, up)),
            Err(e) => out.problems.push(format!("sky texture {path}: {e}")),
        }
    }
    out
}

/// The sky of one worldspace, ready to drive a renderer every frame.
pub struct Sky {
    data: SkyData,
    pub clock: SkyClock,
}

impl Sky {
    pub fn new(data: SkyData, clock: SkyClock) -> Sky {
        Sky { data, clock }
    }

    pub fn data(&self) -> &SkyData {
        &self.data
    }

    /// Loads the sky NIFs and every texture the weather and climate use
    /// (reads on the calling thread; see [`read_sky_assets`] to read on a
    /// worker and [`Sky::install`] to upload).
    pub fn load(&self, renderer: &mut Renderer, vfs: &Arc<Vfs>) {
        let assets = read_sky_assets(&self.data, vfs);
        for p in &assets.problems {
            eprintln!("{p}");
        }
        self.install(renderer, &assets);
    }

    /// Replaces the renderer's sky models with `assets`' and uploads the
    /// textures not resident yet. Only GPU uploads: cheap enough for the
    /// frame that enters a worldspace.
    pub fn install(&self, renderer: &mut Renderer, assets: &SkyAssets) {
        renderer.clear_sky_models();
        for m in &assets.models {
            renderer.add_sky_model(m);
        }
        for (path, up) in &assets.textures {
            if renderer.has_texture(path) {
                continue;
            }
            if let Err(e) = renderer.upload_texture(path, up) {
                eprintln!("sky texture {path}: {e}");
            }
        }
    }

    /// Sway amplitude of the grass under this weather (1 at the wind speed
    /// of the clear weathers, 25). UNVERIFIED mapping.
    pub fn grass_wind(&self) -> f32 {
        let wind = self.data.weather.data.map_or(25, |d| d.wind_speed);
        (0.4 + f32::from(wind) / 25.0 * 0.6).min(4.0)
    }

    /// The resolved sky at the current hour.
    pub fn state(&self) -> SkyState {
        sky_state(&self.data.weather, &self.data.timing, self.clock.hour)
    }

    /// Advances the clock by `dt` real seconds, pushes the sky frame to the
    /// renderer and returns the lighting for the new time.
    pub fn update(
        &mut self,
        renderer: &mut Renderer,
        dt: f32,
        points: Vec<PointLight>,
    ) -> Lighting {
        self.clock.advance(dt);
        self.apply(renderer, points)
    }

    /// [`update`](Self::update) without advancing the clock.
    pub fn apply(&self, renderer: &mut Renderer, points: Vec<PointLight>) -> Lighting {
        let s = self.state();
        renderer.set_sky(Some(sky_frame(
            &s,
            &self.data.climate,
            self.clock.game_seconds,
        )));
        lighting(&s, points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_records::weather::WeatherColor;
    use sky_world::weather::CloudLayer;

    fn weather() -> Weather {
        let mut colors = vec![[[0u8; 4]; 4]; 17];
        colors[WeatherColor::SkyUpper as usize] = [[10, 20, 30, 0]; 4];
        colors[WeatherColor::Sunlight as usize] = [[255, 128, 0, 0]; 4];
        colors[WeatherColor::SunGlare as usize] = [[255, 255, 255, 0]; 4];
        Weather {
            edid: "T".into(),
            colors,
            fog: Some(sky_records::weather::WeatherFog {
                day_near: 10.0,
                day_far: 100.0,
                night_near: 10.0,
                night_far: 100.0,
                day_power: 1.0,
                night_power: 1.0,
                day_max: 1.0,
                night_max: 1.0,
            }),
            directional_ambient: vec![
                sky_records::weather::DirectionalAmbient {
                    cube: [[255, 0, 0, 0]; 6],
                    ..Default::default()
                };
                4
            ],
            clouds: vec![CloudLayer {
                layer: 2,
                texture: "textures/sky/c.dds".into(),
                colors: [[255; 4]; 4],
                alphas: [1.0; 4],
                speed: [254, 127],
            }],
            ..Weather::default()
        }
    }

    fn climate() -> Climate {
        Climate {
            id: GlobalFormId::NULL,
            edid: "C".into(),
            weathers: Vec::new(),
            sun_texture: None,
            glare_texture: Some("textures/sky/g.dds".into()),
            model: None,
            timing: None,
        }
    }

    #[test]
    fn clock_advances_at_the_time_scale() {
        let mut c = SkyClock::new(12.0, DEFAULT_TIME_SCALE);
        c.advance(180.0);
        // 180 real s at 20x = 3600 game s = one hour.
        assert!((c.hour - 13.0).abs() < 1e-4);
        assert_eq!(c.game_seconds, 3600.0);
        let mut c = SkyClock::new(23.5, 3600.0);
        c.advance(1.0);
        assert!((c.hour - 0.5).abs() < 1e-4);
        assert_eq!(SkyClock::new(30.0, 1.0).hour, 6.0);
        let mut still = SkyClock::new(9.0, 0.0);
        still.advance(100.0);
        assert_eq!(still.hour, 9.0);
    }

    #[test]
    fn lighting_carries_sun_ambient_cube_and_fog() {
        let w = weather();
        let t = Timing::default();
        let s = sky_state(&w, &t, 12.0);
        let l = lighting(&s, vec![]);
        assert!((l.sun_color - Vec3::new(1.0, 128.0 / 255.0, 0.0)).length() < 1e-5);
        // Travel direction points down when the sun is up.
        assert!(l.sun_direction.z < 0.0);
        assert!((l.sun_direction.length() - 1.0).abs() < 1e-5);
        assert_eq!(l.ambient_cube.unwrap()[3], Vec3::X);
        assert!((l.ambient - Vec3::X).length() < 1e-5);
        let f = l.fog.unwrap();
        assert_eq!((f.near, f.far), (10.0, 100.0));
    }

    #[test]
    fn fog_needs_a_range() {
        let f = FogState {
            near: 5.0,
            far: 5.0,
            power: 1.0,
            max: 1.0,
            near_color: [0.0; 3],
            far_color: [0.0; 3],
        };
        assert!(fog(&f).is_none());
        assert!(fog(&FogState { far: 6.0, ..f }).is_some());
    }

    #[test]
    fn sky_frame_scrolls_clouds_and_hides_the_sun_at_night() {
        let w = weather();
        let t = Timing::default();
        let c = climate();
        let day = sky_frame(&sky_state(&w, &t, 12.0), &c, 1000.0);
        assert_eq!(day.upper, Vec3::new(10.0, 20.0, 30.0) / 255.0);
        assert_eq!(day.clouds.len(), 1);
        assert_eq!(day.clouds[0].layer, 2);
        assert!(day.clouds[0].uv_offset[0] > 0.0);
        assert_eq!(day.clouds[0].uv_offset[1], 0.0);
        let sun = day.sun.expect("sun by day");
        assert_eq!(sun.texture, DEFAULT_SUN_TEXTURE);
        assert_eq!(sun.glare_texture, "textures/sky/g.dds");
        let night = sky_frame(&sky_state(&w, &t, 0.0), &c, 0.0);
        assert!(night.sun.is_none());
        // Scrolling wraps into 0..1 so it never loses f32 precision.
        let late = sky_frame(&sky_state(&w, &t, 12.0), &c, 1.0e9);
        assert!((0.0..1.0).contains(&late.clouds[0].uv_offset[0]));
    }
}
