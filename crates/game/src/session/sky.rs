//! The sky and the weather in the frame: the skies read on workers per
//! worldspace, the weather state that follows the place the camera is in
//! and the runtime's, external emittance, and the frame's lighting.

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_render::FlyCamera;
use sky_vfs::Vfs;

use super::{FrameView, Session};
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::doors::faded;
use crate::physics::{Mode, PLAYER_BODY};
use crate::sink::{RenderSink, SceneSink};
use crate::sky::{Sky, SkyAssets, SkyData, open_sky, read_sky_assets};
use crate::travel::SpaceKey;

/// A worldspace's climate and weather with its dome models and textures.
pub(super) type ReadSky = Arc<(SkyData, SkyAssets)>;

/// A worldspace's sky: its records and assets read on a worker, kept for
/// every later visit.
pub(super) enum SkySlot {
    Loading(Receiver<Result<Option<ReadSky>, String>>),
    /// `None`: the worldspace has no climate.
    Ready(Option<ReadSky>),
    Failed,
}

/// The viewer's side of the weather: the state when no runtime keeps it,
/// and what the place the camera is in allows.
#[derive(Default)]
pub(super) struct WeatherView {
    /// The weather state without a runtime (`--no-scripts`).
    pub(super) state: sky_world::weather_state::WeatherState,
    /// Worldspace and cell the weather lists below are of.
    pub(super) place: Option<(GlobalFormId, i32, i32)>,
    pub(super) choices: Vec<sky_world::weather::ClimateWeather>,
    /// Entered a worldspace: a weather it does not allow goes at once.
    pub(super) settle: bool,
    /// The weather list changed since the last roll.
    pub(super) arrived: bool,
    /// `--weather`, forced when the first sky shows.
    pub(super) forced: Option<String>,
    /// The weather asked for ([`Session::set_weather`]), taken at the
    /// next sky update.
    pub(super) requested: Option<String>,
    /// `--weather-fast`.
    pub(super) fast: bool,
    /// `fWeatherTransAccel`, read once.
    pub(super) accel: Option<f32>,
}

/// Starts reading the sky of `ws` on a worker.
pub(super) fn spawn_sky(
    world: Arc<sky_world::World<'static>>,
    vfs: Arc<Vfs>,
    ws: GlobalFormId,
    weather: Option<String>,
) -> SkySlot {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = open_sky(&world, ws, weather.as_deref())
            .map(|d| {
                d.map(|d| {
                    let assets = read_sky_assets(&d, &vfs);
                    Arc::new((d, assets))
                })
            })
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(r);
    });
    SkySlot::Loading(rx)
}

impl<A: AudioOut> Session<A> {
    /// Takes finished skies from their workers; the current worldspace's
    /// becomes the sky once ready.
    pub(super) fn poll_skies(&mut self) {
        for (ws, slot) in &mut self.skies {
            let SkySlot::Loading(rx) = slot else { continue };
            *slot = match rx.try_recv() {
                Ok(Ok(r)) => SkySlot::Ready(r),
                Ok(Err(e)) => {
                    eprintln!("sky of {ws:?}: {e}");
                    SkySlot::Failed
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => continue,
                Err(_) => SkySlot::Failed,
            };
        }
        if self.sky.is_none()
            && let SpaceKey::Exterior(ws) = self.travel.current()
        {
            self.enter_sky(ws);
        }
    }

    /// Starts reading the sky of `ws` unless known.
    pub(super) fn want_sky(&mut self, ws: GlobalFormId, weather: Option<String>) {
        if self.skies.contains_key(&ws) {
            return;
        }
        let slot = spawn_sky(Arc::clone(&self.world), Arc::clone(&self.vfs), ws, weather);
        self.skies.insert(ws, slot);
    }

    /// Makes the sky of worldspace `ws` current when it is read; the clock
    /// carries over.
    pub(super) fn enter_sky(&mut self, ws: GlobalFormId) {
        self.want_sky(ws, None);
        let Some(SkySlot::Ready(Some(read))) = self.skies.get(&ws) else {
            return;
        };
        let data = &read.0;
        eprintln!(
            "sky: climate {}, weather {}, hour {:.2}",
            data.climate.edid, data.weather.edid, self.clock.hour
        );
        // The sky left on going in is taken up again, with the weathers
        // it has read: a new one shows the climate's default until the
        // weather of the day is read.
        self.sky = Some(match self.sky_left.take() {
            Some((left, mut sky)) if left == ws => {
                sky.resume(self.clock);
                sky
            }
            _ => Sky::new(data.clone(), self.clock),
        });
        self.sky_assets = Some(Arc::clone(read));
        self.sky_loaded = false;
        self.sky_ws = Some(ws);
        self.weather_view.settle = true;
    }

    /// Leaves the current sky; the clock goes on without it.
    pub(super) fn leave_sky(&mut self) {
        if let Some(sky) = self.sky.take() {
            self.clock = sky.clock;
            self.sky_left = self.sky_ws.map(|ws| (ws, sky));
        }
        self.sky_assets = None;
        self.sky_ws = None;
    }

    /// The sky and the weather for the frame: the sky's assets reach the
    /// renderer, the weather state moves on and is told to the runtime,
    /// the sky's clock runs, and the lighting follows it.
    pub(super) fn update_sky(&mut self, dt: f32, fade: f32, render: &mut dyn RenderSink) {
        let mut runtime = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
        match self.sky.as_mut() {
            Some(sky) => {
                if !self.sky_loaded {
                    self.sky_loaded = true;
                    if let Some(assets) = &self.sky_assets {
                        sky.install(render, &assets.1);
                    }
                }
                if let Some(ws) = self.sky_ws {
                    let (world, vfs) = (&self.world, &self.vfs);
                    let view = &mut self.weather_view;
                    // A runtime without a weather (just booted, or a save
                    // from before weathers were saved) takes the one shown.
                    let mut state = runtime
                        .as_ref()
                        .map(|rt| rt.weather_state())
                        .filter(|s| s.current.is_some())
                        .unwrap_or(view.state);
                    let cell = |v: f32| (v / crate::stream::CELL_SIZE).floor() as i32;
                    let place = (
                        ws,
                        cell(self.camera.position.x),
                        cell(self.camera.position.y),
                    );
                    if view.place != Some(place) {
                        view.place = Some(place);
                        let choices = world.weather_choices(place.0, place.1, place.2);
                        // Only a place with another list may replace a
                        // weather a script set.
                        view.arrived |= choices != view.choices;
                        view.choices = choices;
                        if let Some(rt) = runtime.as_mut() {
                            let ids: Vec<GlobalFormId> = view
                                .choices
                                .iter()
                                .filter(|c| c.chance > 0)
                                .map(|c| c.weather)
                                .collect();
                            rt.set_sky_place(sky_runtime::SKY_MODE_FULL, &ids);
                        }
                    }
                    if std::mem::take(&mut view.settle) {
                        match view.forced.take().and_then(|e| world.weather_id(&e)) {
                            Some(id) => state.force_active(id, true),
                            None => state.settle(&view.choices),
                        }
                    }
                    if let Some(edid) = view.requested.take() {
                        match world.weather_id(&edid) {
                            Some(id) => state.set_active(id, true, view.fast),
                            None => eprintln!("--weather-to: no weather {edid}"),
                        }
                    }
                    let accel = *view.accel.get_or_insert_with(|| {
                        sky_world::settings::float_settings(world, &["fWeatherTransAccel"])[0]
                            .unwrap_or(sky_world::weather_state::DEFAULT_TRANS_ACCEL)
                    });
                    // A weather still being read holds its transition.
                    if sky.follow(render, world, vfs, &state) {
                        state.advance_transition(dt, sky.trans_delta(), accel);
                    }
                    let hours = dt * sky.clock.time_scale / 3600.0;
                    let arrived = view.arrived;
                    if !state.overridden && !state.in_transition() {
                        view.arrived = false;
                    }
                    state.advance_change(hours, &view.choices, arrived);
                    view.state = state;
                    if let Some(rt) = runtime.as_mut() {
                        rt.set_weather_state(state);
                    }
                }
                let points = std::mem::take(&mut self.lighting.points);
                self.lighting = sky.update(render, dt, points);
                // One game clock: indoors it runs on without the sky.
                self.clock = sky.clock;
            }
            None => {
                render.set_sky(None);
                render.set_precipitation(Vec::new());
                self.weather_view.place = None;
                // Also when the run or a loaded save starts inside.
                let inside = matches!(self.travel.current(), SpaceKey::Interior(_));
                if let Some(rt) = runtime.as_mut() {
                    let mode = if inside {
                        sky_runtime::SKY_MODE_INTERIOR
                    } else {
                        sky_runtime::SKY_MODE_NONE
                    };
                    rt.set_sky_place(mode, &[]);
                }
            }
        }
        if fade >= 1.0 {
            render.set_sky(None);
            render.set_precipitation(Vec::new());
        }
    }

    /// `hours` of game time passed at once: a change of weather under way
    /// is over, and the next one counts them.
    pub(super) fn pass_weather(&mut self, hours: f32) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let mut state = rt.weather_state();
        if state.current.is_none() {
            return;
        }
        let accel = self
            .weather_view
            .accel
            .unwrap_or(sky_world::weather_state::DEFAULT_TRANS_ACCEL);
        if let Some(sky) = self.sky.as_ref() {
            state.advance_transition(1e6, sky.trans_delta(), accel);
        }
        state.advance_change(hours, &self.weather_view.choices, false);
        self.weather_view.state = state;
        rt.set_weather_state(state);
    }

    /// External emittance follows the clock under the climate's timing
    /// (Tamriel's indoors and without a sky).
    pub(super) fn update_emittance(&mut self, scene: &mut dyn SceneSink) {
        let timing = self
            .sky
            .as_ref()
            .map_or_else(Default::default, |s| s.data().timing);
        let weights = timing.weights(self.clock.hour);
        let sources = scene.emittance_sources();
        let world = &self.world;
        self.emitters.light(
            &mut self.lighting.points,
            |id| world.emittance(id),
            &weights,
        );
        for (source, color) in self
            .emitters
            .colors(&sources, |id| world.emittance(id), &weights)
        {
            scene.set_emittance(source, color);
        }
    }

    /// What the frame draws (see [`FrameView`]).
    pub(super) fn frame_view(&mut self, dt: f32, fade: f32) -> FrameView {
        let mut lighting = self.lighting.clone();
        // Others' torches stand with the placed lights, the nearest first.
        lighting.points.extend(self.play.bearers.lights());
        lighting.points = self.selector.select(&lighting.points, self.camera.position);
        // First, so the renderer's limit of lights cannot drop it.
        if let Some(light) = &self.play.torch.flame.light {
            lighting.points.insert(0, *light);
        }
        self.light_time += f64::from(dt);
        for p in &mut lighting.points {
            if let Some(f) = p.flicker {
                p.color *= f.factor(self.light_time);
            }
        }
        lighting.points.extend(self.spell_lights.iter().cloned());
        if self.reading.is_some() {
            lighting
                .points
                .push(crate::books::reading_light(self.drawn_eye()));
        }
        if self.torch {
            lighting
                .points
                .push(super::torch_light(self.camera.position));
        }
        // A destination still loading: the frame fades to black, and at
        // full black nothing is drawn.
        let lighting = if fade > 0.0 {
            faded(&lighting, fade)
        } else {
            lighting
        };
        // The map is seen from above, in plain daylight.
        let map = self.map.view.as_ref().map(|v| v.camera.camera());
        let lighting = match map {
            Some(_) => sky_render::Lighting::default(),
            None => lighting,
        };
        let local_map = self.map_shot();
        FrameView {
            dt,
            local_map,
            fade,
            map_view: map.is_some(),
            camera: map.unwrap_or_else(|| {
                let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
                let shake = rt.and_then(|rt| rt.camera_shake());
                // The free camera is not shaken.
                self.free_camera().unwrap_or_else(|| {
                    let seen = self.killcam_view().unwrap_or_else(|| self.view_camera());
                    crate::view::shaken(seen, shake)
                })
            }),
            eye: self
                .free_camera()
                .map_or(self.camera.position, |c| c.position),
            anim_time: self.anim_clock,
            menu_time: self.menu_clock,
            lighting,
            clear: self.clear,
            prompt: self.prompt.clone(),
            grass_wind: self.sky.as_ref().map_or(1.0, Sky::grass_wind),
            quit: self.quit,
            main_menu: self.leaving_for_the_menu(),
            view_model_fov: crate::view::vertical_fov(self.camera_settings.view_model_fov),
            constellation: self.sky_menu.clone(),
            shutters: Vec::new(),
            report_picture: None,
        }
    }

    /// The camera bone's view, while the player walks on furniture that
    /// has one ([`Session::aim_bone_view`]).
    pub(super) fn bone_view(&self) -> Option<(Vec3, f32, f32)> {
        (self.furniture.bone_view)
            .filter(|_| self.furniture.busy() && self.rig.mode() == Mode::Walk)
    }

    /// Whether furniture has the view, a camera of its own or the
    /// player's head: the view key and the wheel wait.
    pub(super) fn view_taken(&self) -> bool {
        self.bone_view().is_some() || self.head_camera().is_some() || self.killcam.takes_view()
    }

    /// The first person view from the pose, while the player is on furniture
    /// that keeps it in first person.
    fn head_camera(&self) -> Option<FlyCamera> {
        let (position, ahead, up, _) = self.furniture.head_view?;
        let walking = self.furniture.busy() && self.rig.mode() == Mode::Walk;
        walking.then(|| {
            let mut camera = FlyCamera {
                position,
                ..self.camera
            };
            camera.aim(ahead, up);
            camera
        })
    }

    /// Third person: the view from behind the body, stopped by walls; the
    /// player's eye (what it aims, hears and activates from) stays where
    /// it is. On furniture the view is third person whatever the key, and
    /// where the graph moves the camera (the crafting benches) it is the
    /// actor's camera bone, which walls do not stop (UESP,
    /// Skyrim:Frostmere Crypt: a grindstone's camera leaves the cell).
    pub(super) fn view_camera(&self) -> FlyCamera {
        if let Some(camera) = self.race_menu_camera() {
            camera
        } else if let Some((position, yaw, pitch)) = self.bone_view() {
            FlyCamera {
                position,
                yaw,
                pitch,
                ..self.camera
            }
        } else if let Some(camera) = self.head_camera() {
            camera
        } else if let Some([position, ahead, up]) =
            (self.player_body.pair_view).filter(|_| self.killcam.in_pair())
        {
            let mut camera = FlyCamera {
                position,
                ..self.camera
            };
            camera.aim(ahead, up);
            camera
        } else if (self.view.third_person || self.furniture.busy() || self.death_view())
            && self.rig.mode() == Mode::Walk
        {
            let rig = &self.rig;
            let wall = |from: Vec3, dir: Vec3, max: f32| rig.world.camera_ray(from, dir, max);
            // The dead: about the body, where it lies, the pivot half the
            // living one's height over its hips so that it is seen from
            // above. TODO(unverified): no public source gives the framing.
            let lies = (self.rig.fallen())
                .and_then(|_| self.rig.corpse_at(GlobalFormId(PLAYER_BODY)))
                .map(|hips| hips - Vec3::Z * (crate::view::PIVOT_HEIGHT / 2.0));
            crate::view::third_person_camera(
                &self.camera,
                lies.unwrap_or(self.camera.position - Vec3::Z * EYE_HEIGHT),
                &self.camera_settings,
                self.view.zoom,
                self.turn.drawn(),
                &wall,
            )
        } else {
            let position = self.ride_eye.unwrap_or_else(|| self.drawn_eye());
            FlyCamera {
                position,
                ..self.camera
            }
        }
    }
}
