//! Sky and weather for exteriors: picks the climate and weather, advances the
//! game clock, and turns the pure model of [`sky_world::sky`] into the
//! renderer's [`Lighting`], [`Fog`] and [`SkyFrame`].
//!
//! The weather shown follows a [`WeatherState`] (see
//! [`sky_world::weather_state`]): [`Sky::follow`] reads the records and
//! cloud textures of the current and outgoing weathers on workers and
//! [`Sky::state`] blends the two by the transition.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use anyhow::{Result, anyhow};
use glam::Vec3;
use sky_dds::Dds;
use sky_loadorder::GlobalFormId;
use sky_records::weather::PRECIPITATION_SNOW;
use sky_render::precipitation::{
    DEFAULT_BOX_SIZE, PARTICLE_SIZE_SCALE, RAIN_STREAK_SECONDS, fade_in, fade_out, particle_count,
};
use sky_render::{
    CloudFrame, Fog, Lighting, Model, ModelOptions, PointLight, PrecipitationFrame, Renderer,
    SkyFrame, SunFrame, TextureUpload,
};
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::sky::{FogState, Pick, SkyState, Timing, blend_sky, pick_weather, sky_state};
use sky_world::weather::{Climate, Precipitation, Weather};
use sky_world::weather_state::WeatherState;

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
    /// The weather's rain or snow.
    pub precipitation: Option<Precipitation>,
    pub timing: Timing,
}

/// The particles of `weather`'s precipitation; none when it has none or
/// the record cannot be read (the weather then shows dry).
pub fn weather_precipitation(world: &World<'_>, weather: &Weather) -> Option<Precipitation> {
    let id = weather.precipitation?;
    match world.precipitation(id) {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("precipitation of {}: {e}", weather.edid);
            None
        }
    }
}

/// How the renderer draws precipitation `p` at `opacity` under a wind of
/// `wind_speed` (the weather's `DATA` byte). The size scale, the streak
/// of rain, the drift of snow and the lean in the wind are UNVERIFIED.
pub fn precipitation_frame(
    p: &Precipitation,
    wind_speed: u8,
    opacity: f32,
    time: f32,
) -> PrecipitationFrame {
    let d = &p.data;
    let snow = d.kind == PRECIPITATION_SNOW;
    let mut size = [
        d.particle_size[0] * PARTICLE_SIZE_SCALE,
        d.particle_size[1] * PARTICLE_SIZE_SCALE,
    ];
    if !snow {
        size[1] += d.gravity_velocity.abs() * RAIN_STREAK_SECONDS;
    }
    let wind = f32::from(wind_speed) / 255.0;
    PrecipitationFrame {
        texture: p.texture.clone(),
        snow,
        box_size: d.box_size.map_or(DEFAULT_BOX_SIZE, |b| b as f32),
        particles: particle_count(d.particle_density.unwrap_or(1.0)),
        size,
        fall_speed: d.gravity_velocity,
        spin: d.rotation_velocity.to_radians(),
        subtextures: d.subtextures,
        drift: if snow { d.center_offset_min * 0.2 } else { 0.0 },
        lean: wind * if snow { 1.5 } else { 0.3 },
        opacity,
        time,
    }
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
    let precipitation = weather_precipitation(world, &weather);
    let timing = climate
        .timing
        .as_ref()
        .map_or_else(Timing::default, Timing::from_climate);
    Ok(Some(SkyData {
        climate,
        weather,
        precipitation,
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
    textures.extend(data.precipitation.iter().map(|p| p.texture.clone()));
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

/// A weather's record and cloud textures, read and decoded on a worker.
pub struct WeatherAssets {
    pub weather: Weather,
    pub precipitation: Option<Precipitation>,
    pub textures: Vec<(String, TextureUpload)>,
    pub problems: Vec<String>,
}

/// Reads weather `id` and decodes its cloud textures. No GPU work.
pub fn read_weather_assets(
    world: &World<'_>,
    vfs: &Vfs,
    id: GlobalFormId,
) -> Result<WeatherAssets> {
    let weather = world.weather(id)?;
    let precipitation = weather_precipitation(world, &weather);
    let mut paths: Vec<&str> = weather.clouds.iter().map(|c| c.texture.as_str()).collect();
    paths.extend(precipitation.iter().map(|p| p.texture.as_str()));
    paths.sort_unstable();
    paths.dedup();
    let mut textures = Vec::new();
    let mut problems = Vec::new();
    for path in paths {
        let up = vfs.read(path).map_err(|e| e.to_string()).and_then(|b| {
            let dds = Dds::parse(&b).map_err(|e| e.to_string())?;
            TextureUpload::from_dds(&dds).map_err(|e| e.to_string())
        });
        match up {
            Ok(up) => textures.push((path.to_owned(), up)),
            Err(e) => problems.push(format!("sky texture {path}: {e}")),
        }
    }
    Ok(WeatherAssets {
        weather,
        precipitation,
        textures,
        problems,
    })
}

/// The precipitation clock wraps at this many seconds.
pub const PRECIPITATION_TIME_WRAP: f32 = 4096.0;

/// The weathers on screen: `outgoing` fades into `current` as
/// `transition` goes from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Shown {
    current: Option<GlobalFormId>,
    outgoing: Option<GlobalFormId>,
    transition: f32,
}

/// The sky of one worldspace, ready to drive a renderer every frame.
pub struct Sky {
    data: SkyData,
    pub clock: SkyClock,
    /// Weathers ready to show: read, cloud textures uploaded.
    weathers: HashMap<GlobalFormId, Weather>,
    /// Their rain or snow, by weather.
    precipitations: HashMap<GlobalFormId, Precipitation>,
    /// Real seconds this sky has been shown (drives the particles).
    seconds: f32,
    loading: HashMap<GlobalFormId, Receiver<Result<WeatherAssets, String>>>,
    /// Weathers that could not be read: shown as the weather before them.
    failed: HashSet<GlobalFormId>,
    shown: Shown,
    /// The blend on screen when the weather changed mid-fade: the new
    /// fade starts from it, so the sky does not jump.
    frozen: Option<SkyState>,
}

impl Sky {
    /// A sky showing `data`'s weather until [`follow`](Self::follow) or
    /// [`show`](Self::show) says otherwise.
    pub fn new(data: SkyData, clock: SkyClock) -> Sky {
        let mut weathers = HashMap::new();
        let mut precipitations = HashMap::new();
        if let Some(id) = data.weather.id {
            weathers.insert(id, data.weather.clone());
            if let Some(p) = &data.precipitation {
                precipitations.insert(id, p.clone());
            }
        }
        Sky {
            precipitations,
            seconds: 0.0,
            shown: Shown {
                current: data.weather.id,
                outgoing: None,
                transition: 1.0,
            },
            data,
            clock,
            weathers,
            loading: HashMap::new(),
            failed: HashSet::new(),
            frozen: None,
        }
    }

    /// Makes `weather` (its textures resident) available to show.
    pub fn add_weather(&mut self, weather: Weather, precipitation: Option<Precipitation>) {
        if let Some(id) = weather.id {
            self.weathers.insert(id, weather);
            if let Some(p) = precipitation {
                self.precipitations.insert(id, p);
            }
        }
    }

    /// The rain or snow to draw: the current weather's, fading in during
    /// a transition from the weather's precipitation begin, and the
    /// outgoing weather's, gone by its precipitation end.
    pub fn precipitation(&self) -> Vec<PrecipitationFrame> {
        let frame = |w: &Weather, opacity: f32| {
            let p = self.precipitations.get(&w.id?)?;
            let wind = w.data.map_or(0, |d| d.wind_speed);
            (opacity > 0.0).then(|| precipitation_frame(p, wind, opacity, self.seconds))
        };
        let cur = self.current_weather();
        let mut out = Vec::new();
        match self.outgoing_weather() {
            Some((old, t)) => {
                let end = old.data.map_or(0, |d| d.precip_end_fade_out);
                let begin = cur.data.map_or(0, |d| d.precip_begin_fade_in);
                out.extend(frame(old, fade_out(t, end)));
                out.extend(frame(cur, fade_in(t, begin)));
            }
            None => out.extend(frame(cur, 1.0)),
        }
        out
    }

    /// Whether weather `id` needs no more loading (it is ready or failed).
    pub fn has_weather(&self, id: GlobalFormId) -> bool {
        self.weathers.contains_key(&id) || self.failed.contains(&id)
    }

    /// Shows what `state` says. Returns false, and keeps what was shown,
    /// while one of its weathers is not loaded: the caller holds the
    /// transition until then.
    pub fn show(&mut self, state: &WeatherState) -> bool {
        let ready = [state.current, state.outgoing]
            .into_iter()
            .flatten()
            .all(|id| self.has_weather(id));
        if !ready {
            return false;
        }
        let next = Shown {
            current: state.current.or(self.data.weather.id),
            outgoing: state.outgoing,
            transition: state.transition,
        };
        if next.current != self.shown.current {
            self.frozen = (next.outgoing.is_some() && self.outgoing_weather().is_some())
                .then(|| self.state());
            eprintln!(
                "weather: {} -> {}",
                self.edid(self.shown.current),
                self.edid(next.current)
            );
        }
        if next.outgoing.is_none() {
            self.frozen = None;
        }
        self.shown = next;
        true
    }

    fn edid(&self, id: Option<GlobalFormId>) -> &str {
        id.and_then(|id| self.weathers.get(&id))
            .map_or("(none)", |w| w.edid.as_str())
    }

    /// [`show`](Self::show), after starting to read the weathers of
    /// `state` that are not loaded (on workers) and uploading the cloud
    /// textures of those that finished.
    pub fn follow(
        &mut self,
        renderer: &mut Renderer,
        world: &Arc<World<'static>>,
        vfs: &Arc<Vfs>,
        state: &WeatherState,
    ) -> bool {
        let mut done = Vec::new();
        for (id, rx) in &self.loading {
            match rx.try_recv() {
                Ok(r) => done.push((*id, r)),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    done.push((*id, Err("the reader died".to_owned())));
                }
            }
        }
        for (id, r) in done {
            self.loading.remove(&id);
            match r {
                Ok(assets) => {
                    for p in &assets.problems {
                        eprintln!("{p}");
                    }
                    for (path, up) in &assets.textures {
                        if renderer.has_texture(path) {
                            continue;
                        }
                        if let Err(e) = renderer.upload_texture(path, up) {
                            eprintln!("sky texture {path}: {e}");
                        }
                    }
                    self.weathers.insert(id, assets.weather);
                    if let Some(p) = assets.precipitation {
                        self.precipitations.insert(id, p);
                    }
                }
                Err(e) => {
                    eprintln!("weather {id:?}: {e}");
                    self.failed.insert(id);
                }
            }
        }
        for id in [state.current, state.outgoing].into_iter().flatten() {
            if self.has_weather(id) || self.loading.contains_key(&id) {
                continue;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let (world, vfs) = (Arc::clone(world), Arc::clone(vfs));
            std::thread::spawn(move || {
                let t = std::time::Instant::now();
                let r = read_weather_assets(&world, &vfs, id).map_err(|e| format!("{e:#}"));
                if let Ok(a) = &r {
                    eprintln!(
                        "weather: read {} and {} cloud textures in {:.2?}",
                        a.weather.edid,
                        a.textures.len(),
                        t.elapsed()
                    );
                }
                let _ = tx.send(r);
            });
            self.loading.insert(id, rx);
        }
        self.show(state)
    }

    /// The weather fading in (or the only one).
    pub fn current_weather(&self) -> &Weather {
        self.shown
            .current
            .and_then(|id| self.weathers.get(&id))
            .unwrap_or(&self.data.weather)
    }

    /// The weather fading out and how far the fade is, mid-transition.
    pub fn outgoing_weather(&self) -> Option<(&Weather, f32)> {
        let w = self.weathers.get(&self.shown.outgoing?)?;
        (self.shown.transition < 1.0).then_some((w, self.shown.transition))
    }

    /// The `DATA` transition delta of the weather fading in.
    pub fn trans_delta(&self) -> u8 {
        self.current_weather().data.map_or(0, |d| d.trans_delta)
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
        let wind = |w: &Weather| f32::from(w.data.map_or(25, |d| d.wind_speed));
        let mut speed = wind(self.current_weather());
        if let Some((out, t)) = self.outgoing_weather() {
            speed = wind(out) + (speed - wind(out)) * t;
        }
        (0.4 + speed / 25.0 * 0.6).min(4.0)
    }

    /// The resolved sky at the current hour: the current weather, blended
    /// from the outgoing one during a transition.
    pub fn state(&self) -> SkyState {
        let hour = self.clock.hour;
        let to = sky_state(self.current_weather(), &self.data.timing, hour);
        match (self.outgoing_weather(), &self.frozen) {
            (Some((_, t)), Some(from)) => blend_sky(from, &to, t),
            (Some((out, t)), None) => blend_sky(&sky_state(out, &self.data.timing, hour), &to, t),
            (None, _) => to,
        }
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
        // Wrapped so the particles keep their precision over a long run
        // (they jump once an hour or so, all together).
        self.seconds = (self.seconds + dt) % PRECIPITATION_TIME_WRAP;
        self.apply(renderer, points)
    }

    /// [`update`](Self::update) without advancing the clock.
    pub fn apply(&self, renderer: &mut Renderer, points: Vec<PointLight>) -> Lighting {
        let s = self.state();
        renderer.set_precipitation(self.precipitation());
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
    fn the_sky_follows_the_weather_state_once_its_weathers_are_loaded() {
        let id = |n| GlobalFormId::new(0, n);
        let mut a = weather();
        a.id = Some(id(1));
        let mut b = weather();
        b.id = Some(id(2));
        b.edid = "B".into();
        b.colors[WeatherColor::SkyUpper as usize] = [[110, 120, 130, 0]; 4];
        b.clouds.clear();
        let data = SkyData {
            climate: climate(),
            weather: a.clone(),
            precipitation: None,
            timing: Timing::default(),
        };
        let mut sky = Sky::new(data, SkyClock::new(12.0, 0.0));
        assert_eq!(
            sky.state().sky_upper,
            [10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]
        );

        let mut state = WeatherState::default();
        state.force_active(id(1), false);
        state.set_active(id(2), false, false);
        state.transition = 0.5;
        // B is not loaded: the sky holds A.
        assert!(!sky.show(&state));
        assert_eq!(sky.current_weather().edid, "T");
        assert!(sky.outgoing_weather().is_none());

        let rain = Precipitation {
            id: id(9),
            edid: "Rain".into(),
            texture: "textures/effects/fxraindrops.dds".into(),
            data: sky_records::weather::ParticleData {
                gravity_velocity: 675.0,
                particle_size: [0.35, 2.0],
                subtextures: [4, 2],
                kind: 0,
                box_size: Some(1300),
                particle_density: Some(2.0),
                ..Default::default()
            },
        };
        b.data = Some(sky_records::weather::WeatherData {
            trans_delta: 125,
            precip_begin_fade_in: 0,
            precip_end_fade_out: 255,
            wind_speed: 255,
            ..Default::default()
        });
        assert!(sky.precipitation().is_empty());
        sky.add_weather(b, Some(rain));
        assert!(sky.show(&state));
        // B's rain fades in with the transition.
        let p = sky.precipitation();
        assert_eq!(p.len(), 1);
        assert!(!p[0].snow);
        assert_eq!(
            (p[0].opacity, p[0].particles, p[0].box_size),
            (0.5, 5000, 1300.0)
        );
        assert_eq!(p[0].size, [0.35 * 3.0, 2.0 * 3.0 + 675.0 * 0.04]);
        assert!((p[0].lean - 0.3).abs() < 1e-6);
        assert_eq!(sky.current_weather().edid, "B");
        assert_eq!(
            sky.outgoing_weather().map(|(w, t)| (w.edid.as_str(), t)),
            Some(("T", 0.5))
        );
        let s = sky.state();
        assert!((s.sky_upper[0] - 60.0 / 255.0).abs() < 1e-5);
        // A's cloud layer fades out.
        assert_eq!(s.clouds.len(), 1);
        assert!((s.clouds[0].alpha - 0.5).abs() < 1e-5);

        state.advance_transition(1000.0, 125, 16.0);
        assert!(sky.show(&state));
        assert!(sky.outgoing_weather().is_none());
        assert_eq!(
            sky.state().sky_upper,
            [110.0 / 255.0, 120.0 / 255.0, 130.0 / 255.0]
        );
        assert!(sky.state().clouds.is_empty());
        assert_eq!(sky.precipitation()[0].opacity, 1.0);

        // A change mid-fade starts from the blend on screen.
        let mut state = WeatherState::default();
        state.force_active(id(1), false);
        state.set_active(id(2), false, false);
        state.transition = 0.25;
        assert!(sky.show(&state));
        let before = sky.state();
        state.set_active(id(1), false, false);
        assert_eq!((state.outgoing, state.transition), (Some(id(1)), 0.0));
        state.outgoing = Some(id(2));
        assert!(sky.show(&state));
        assert_eq!(sky.state().sky_upper, before.sky_upper);
        state.advance_transition(1000.0, 125, 16.0);
        assert!(sky.show(&state));
        assert_eq!(
            sky.state().sky_upper,
            [10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]
        );

        // No weather in the state: the sky's own stays.
        assert!(sky.show(&WeatherState::default()));
        assert_eq!(sky.current_weather().edid, "T");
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
