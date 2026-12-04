//! `skyforge-viewer`: streams vanilla meshes through the VFS and shows them
//! with a fly camera.
//!
//! ```text
//! skyforge-viewer --data <Skyrim Data dir> --mesh meshes/clutter/barrel01.nif
//! skyforge-viewer --data <Data> --instances placed.txt
//! skyforge-viewer --data <Data> --cell WhiterunBanneredMare [--plugins plugins.txt]
//! skyforge-viewer --data <Data> --worldspace Tamriel --at 4 -3
//! ```
//!
//! With `--cell` or `--worldspace`, Papyrus scripts run in the game loop
//! (`--no-scripts` turns them off, `--papyrus-log <file>` writes the VM
//! log); a summary of errors and unbound natives is printed on exit.
//!
//! Controls: WASD move, Space/C up/down, Shift fast, hold a mouse button
//! to look, E activates the reference under the crosshair (sends
//! `OnActivate`), L toggles a torch light at the camera, Esc quits.
//!
//! Shading matches the original (gamma space) unless `--linear-lighting`
//! opts into the non-default linear pipeline.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Parser;
use glam::{Mat4, Vec3};
use sky_game::adapt::Spawn;
use sky_game::boot::{Booted, GameLog, spawn_boot};
use sky_game::exterior::{ExteriorSetup, ExteriorStream, open_worldspace};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::CellSetup;
use sky_game::sky::{DEFAULT_TIME_SCALE, Sky, SkyClock, open_sky};
use sky_game::stream::StreamConfig;
use sky_render::{
    FlyCamera, Gpu, Instance, LightSelector, Lighting, ModelOptions, MoveInput, PointLight,
    Renderer, Scene, ShadingSpace, parse_instances, plan_frame,
};
use sky_vfs::Vfs;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

#[derive(Parser, Debug)]
#[command(about = "Skyforge mesh viewer")]
struct Args {
    /// Skyrim `Data` directory; every `Skyrim - *.bsa` in it is mounted.
    #[arg(long)]
    data: PathBuf,
    /// Mesh to show at the origin (repeatable), e.g. `meshes/clutter/barrel01.nif`.
    #[arg(long)]
    mesh: Vec<String>,
    /// Interior cell EditorID to render (e.g. `WhiterunBanneredMare`): loads
    /// the five masters plus `--plugins`, their archives and loose files.
    #[arg(long)]
    cell: Option<String>,
    /// Exterior worldspace EditorID (e.g. `Tamriel`): streams the cells
    /// around the camera, starting above the cell given by `--at`.
    #[arg(long)]
    worldspace: Option<String>,
    /// Start cell grid coordinates for `--worldspace`, e.g. `--at 4 -3`.
    #[arg(long, num_args = 2, value_names = ["X", "Y"], allow_negative_numbers = true)]
    at: Option<Vec<i32>>,
    /// Cells loaded around the camera per side, as the original's
    /// `uGridsToLoad` (odd; 5 loads a 5×5 grid).
    #[arg(long, default_value_t = 5)]
    grids_to_load: u32,
    /// `plugins.txt` listing extra plugins for `--cell`/`--worldspace` (`*Name` is active).
    #[arg(long)]
    plugins: Option<PathBuf>,
    /// `Skyrim.ini` (or SkyrimPrefs) whose `sResourceArchiveList`/`2` give the
    /// vanilla archive order; defaults to the SSE order.
    #[arg(long)]
    ini: Option<PathBuf>,
    /// Instance list: `model-path` + 16 column-major floats per line.
    #[arg(long)]
    instances: Option<PathBuf>,
    /// Non-default enhancement: shade in linear space with sRGB texture
    /// decoding instead of the original's gamma-space shading.
    #[arg(long)]
    linear_lighting: bool,
    /// Debug: draw effect shapes (BSEffectShaderProperty, water/sky shaders,
    /// particle systems) as static geometry. Off by default: without the
    /// effect shader path they show as white or pink geometry.
    #[arg(long)]
    draw_effects: bool,
    /// Draw a water plane in interiors with the has-water flag, at the
    /// cell's XCLW height. Off by default: the rule is unverified (#36).
    #[arg(long)]
    interior_water_planes: bool,
    /// Draw BSWaterShaderProperty meshes (streams, pools, falls) with the
    /// default water shading. Off by default: unverified (#36).
    #[arg(long)]
    draw_nif_water: bool,
    /// Loader threads per asset kind.
    #[arg(long, default_value_t = 4)]
    threads: usize,
    /// Game hour (0-24) the exterior starts at. The original's `GameHour`
    /// global starts at 8.
    #[arg(long, default_value_t = 8.0)]
    hour: f32,
    /// Weather EditorID for `--worldspace` (e.g. `SkyrimClear`); default: the
    /// first weather of the worldspace's climate by chance.
    #[arg(long)]
    weather: Option<String>,
    /// Game seconds per real second (the original's `TimeScale`, 20); 0
    /// freezes the clock.
    #[arg(long, default_value_t = DEFAULT_TIME_SCALE)]
    time_scale: f32,
    /// Do not run Papyrus scripts (they run by default with `--cell` and
    /// `--worldspace`): references show by their record flags only.
    #[arg(long)]
    no_scripts: bool,
    /// Write the Papyrus VM log (errors, warnings) to this file.
    #[arg(long)]
    papyrus_log: Option<PathBuf>,
    /// Exit after this many presented frames (for timing runs).
    #[arg(long)]
    max_frames: Option<u64>,
}

/// The script runtime's side of the viewer.
struct ScriptState {
    host: ScriptHost,
    log: GameLog,
    /// The runtime starting on a worker thread.
    boot: Option<Receiver<Result<Booted, String>>>,
    started: Instant,
}

impl ScriptState {
    fn start(&mut self, world: Arc<sky_world::World<'static>>, vfs: Arc<Vfs>) {
        self.boot = Some(spawn_boot(world, vfs, self.log.clone()));
    }

    /// Takes the started runtime from the worker, if it is ready.
    fn poll_boot(&mut self) {
        let Some(rx) = &self.boot else { return };
        match rx.try_recv() {
            Ok(Ok(b)) => {
                eprintln!(
                    "scripts: new game started in {:.2?} ({:.2?} after launch): {:?}",
                    b.elapsed,
                    self.started.elapsed(),
                    b.report
                );
                self.host.set_runtime(b.runtime);
            }
            Ok(Err(e)) => eprintln!("scripts disabled: {e}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => eprintln!("scripts disabled: the startup thread died"),
        }
        self.boot = None;
    }
}

/// Texture bytes uploaded per frame at most (keeps frames smooth while streaming).
const UPLOAD_BUDGET: usize = 64 << 20;
/// Black, as behind the original's interior shells; cells with fog clear to
/// the far fog colour instead (see [`clear_color`]).
const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};
/// Behind exteriors until the sky is drawn.
const EXTERIOR_CLEAR: wgpu::Color = wgpu::Color {
    r: 0.55,
    g: 0.65,
    b: 0.8,
    a: 1.0,
};

/// The original clears to the far fog colour; black without fog.
fn clear_color(l: &Lighting, space: ShadingSpace) -> wgpu::Color {
    match &l.fog {
        Some(f) => {
            let c = space.color(f.clear_color());
            wgpu::Color {
                r: f64::from(c.x),
                g: f64::from(c.y),
                b: f64::from(c.z),
                a: 1.0,
            }
        }
        None => CLEAR,
    }
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    view_format: wgpu::TextureFormat,
    gpu: Gpu,
    renderer: Renderer,
}

struct App {
    vfs: Option<Arc<Vfs>>,
    threads: usize,
    model_options: ModelOptions,
    space: ShadingSpace,
    instances: Vec<Instance>,
    /// Water to hand to the scene when it is created: the interior's plane
    /// and the style of NIF water meshes.
    water_plane: Option<sky_render::WaterPlane>,
    mesh_water: Option<Arc<sky_render::WaterStyle>>,
    draw_nif_water: bool,
    /// Cell being assembled on a worker thread; the window opens first.
    pending: Option<Receiver<Result<CellSetup>>>,
    lighting: Lighting,
    /// Stable choice of the 16 evaluated point lights.
    selector: LightSelector,
    /// Set when `--cell` supplies a spawn point.
    spawn: Option<Spawn>,
    started: Instant,
    scripts: Option<ScriptState>,
    /// The game clock in cells without a sky.
    clock: SkyClock,
    /// The activate key was pressed since the last frame.
    activate: bool,
    total_frames: u64,
    max_frames: Option<u64>,
    first_frame: bool,
    all_resident: bool,
    cell: Option<String>,
    /// Worldspace being opened on a worker thread.
    pending_exterior: Option<Receiver<Result<ExteriorSetup>>>,
    exterior: Option<ExteriorStream>,
    exterior_setup: Option<ExteriorSetup>,
    stream_config: StreamConfig,
    /// `--hour`, `--weather`, `--time-scale` for the exterior's sky.
    sky_args: (f32, Option<String>, f32),
    /// The exterior's climate and weather; its textures load on first draw.
    sky: Option<Sky>,
    sky_loaded: bool,
    grid_logged: bool,
    clear: wgpu::Color,
    gfx: Option<Gfx>,
    scene: Option<Scene>,
    placeholder: Scene,
    camera: FlyCamera,
    framed: bool,
    input: MoveInput,
    looking: bool,
    torch: bool,
    last: Instant,
    title_at: Instant,
    frames: u32,
    failures_logged: usize,
    failures_logged_cells: usize,
    error: Option<anyhow::Error>,
}

impl App {
    fn init(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("skyforge-viewer")
                    .with_inner_size(winit::dpi::LogicalSize::new(1280, 720)),
            )?,
        );
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(el.owned_display_handle()),
            ));
        let surface = instance.create_surface(Arc::clone(&window))?;
        let gpu = pollster::block_on(Gpu::new(instance, Some(&surface)))?;
        eprintln!("adapter: {}", gpu.adapter_name());
        let size = window.inner_size();
        let caps = surface.get_capabilities(&gpu.adapter);
        // Gamma shading (default) renders to a UNORM view, linear shading
        // to an sRGB one; prefer a surface format that already matches.
        let first = caps
            .formats
            .first()
            .copied()
            .context("surface has no formats")?;
        let view_format = self.space.target_format(first);
        let format = if caps.formats.contains(&view_format) {
            view_format
        } else {
            first
        };
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("surface unsupported by adapter")?;
        config.format = format;
        if view_format != format {
            config.view_formats.push(view_format);
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let renderer = Renderer::new(&gpu, view_format, self.space);
        if !renderer.bc_supported {
            eprintln!("warning: adapter lacks BC textures; meshes will be untextured");
        }
        self.gfx = Some(Gfx {
            window,
            surface,
            config,
            view_format,
            gpu,
            renderer,
        });
        Ok(())
    }

    /// Takes a finished cell from the worker, if any, and starts streaming.
    fn poll_setup(&mut self) {
        let Some(rx) = &self.pending else { return };
        let setup = match rx.try_recv() {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                self.error = Some(e);
                self.pending = None;
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.error = Some(anyhow::anyhow!("cell loader thread died"));
                self.pending = None;
                return;
            }
        };
        self.pending = None;
        eprintln!(
            "cell {}: {} instances, {} point lights, {} problem refs, assembled in {:.2?}",
            setup.edid,
            setup.instances.len(),
            setup.lighting.points.len(),
            setup.problems,
            setup.elapsed
        );
        self.lighting = setup.lighting;
        self.camera.position = setup.spawn.position;
        self.camera.yaw = setup.spawn.yaw;
        self.camera.speed = 400.0;
        self.spawn = Some(setup.spawn);
        match self.scripts.as_mut() {
            Some(sc) => {
                // The host shows the references and the lights.
                self.lighting.points.clear();
                sc.start(Arc::clone(&setup.world), Arc::clone(&setup.vfs));
                sc.host.cell_loaded(CellKey::Interior, setup.refs);
            }
            None => self.instances = setup.instances,
        }
        self.vfs = Some(setup.vfs);
        self.water_plane = setup.water;
        self.mesh_water = setup.mesh_water.filter(|_| self.draw_nif_water);
    }

    /// Takes the opened worldspace from the worker, if any.
    fn poll_exterior(&mut self) {
        let Some(rx) = &self.pending_exterior else {
            return;
        };
        let setup = match rx.try_recv() {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                self.error = Some(e);
                self.pending_exterior = None;
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.error = Some(anyhow::anyhow!("worldspace loader thread died"));
                self.pending_exterior = None;
                return;
            }
        };
        self.pending_exterior = None;
        eprintln!(
            "worldspace {}: opened in {:.2?}, camera at {:?}",
            setup.edid, setup.elapsed, setup.spawn.position
        );
        self.camera.position = setup.spawn.position;
        self.camera.yaw = setup.spawn.yaw;
        self.camera.speed = 800.0;
        self.spawn = Some(setup.spawn);
        self.lighting = ExteriorStream::default_lighting();
        self.clear = EXTERIOR_CLEAR;
        let (hour, weather, time_scale) = self.sky_args.clone();
        match open_sky(&setup.world, setup.worldspace, weather.as_deref()) {
            Ok(Some(data)) => {
                eprintln!(
                    "sky: climate {}, weather {}, hour {hour:.2}, time scale {time_scale}",
                    data.climate.edid, data.weather.edid
                );
                self.sky = Some(Sky::new(data, SkyClock::new(hour, time_scale)));
            }
            Ok(None) => eprintln!("sky: worldspace has no climate; using the default lighting"),
            Err(e) => {
                self.error = Some(e);
                return;
            }
        }
        self.mesh_water = setup.mesh_water.clone().filter(|_| self.draw_nif_water);
        self.vfs = Some(Arc::clone(&setup.vfs));
        let scripted = self.scripts.is_some();
        if let Some(sc) = self.scripts.as_mut() {
            sc.start(Arc::clone(&setup.world), Arc::clone(&setup.vfs));
        }
        self.exterior = Some(ExteriorStream::with_refs(
            Arc::clone(&setup.world),
            setup.worldspace,
            self.stream_config,
            self.threads,
            scripted,
        ));
        self.exterior_setup = Some(setup);
    }

    /// Streams exterior cells around the camera and logs when the grid
    /// around the start point is fully resident.
    fn update_exterior(&mut self, dt: f32) {
        let (Some(ext), Some(scene)) = (self.exterior.as_mut(), self.scene.as_mut()) else {
            return;
        };
        match self.scripts.as_mut() {
            Some(sc) => ext.update_scripted(scene, &mut sc.host, self.camera.position, dt),
            None => ext.update(scene, self.camera.position, dt),
        };
        for (g, e) in ext.failures().iter().skip(self.failures_logged_cells) {
            eprintln!("failed to load cell {g:?}: {e}");
        }
        self.failures_logged_cells = ext.failures().len();
        if let Some(points) = ext.take_lights() {
            self.lighting.points = points;
        }
        let s = scene.stats();
        if !self.grid_logged
            && ext.grid_resident(self.camera.position)
            && scene.terrain_pending() == 0
            && s.models_pending == 0
            && s.textures_pending == 0
        {
            self.grid_logged = true;
            let k = self.stream_config.radius * 2 + 1;
            eprintln!(
                "time to {k}x{k} grid resident: {:.2?} ({} cells, {} models, {} textures, {} failed)",
                self.started.elapsed(),
                ext.cells_loaded(),
                s.models_resident,
                s.textures_resident,
                s.models_failed + s.textures_failed
            );
        }
    }

    /// One frame of scripts, within its budget: game clock, cell work, the
    /// VM, what scripts changed in the scene, and the activate key.
    fn update_scripts(&mut self, dt: f32) {
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        sc.poll_boot();
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let clock = match &self.sky {
            Some(sky) => sky.clock,
            None => {
                self.clock.advance(dt);
                self.clock
            }
        };
        let input = FrameInput {
            dt: Duration::from_secs_f32(dt),
            clock,
            player: self.camera.position,
            yaw: self.camera.yaw,
        };
        sc.host.frame(scene, &input);
        if let Some(points) = sc.host.take_lights() {
            self.lighting.points = points;
        }
        if std::mem::take(&mut self.activate) {
            match sc
                .host
                .activate(self.camera.position, self.camera.forward(), scene)
            {
                Some(a) => eprintln!(
                    "activate {:08x}: {:.0} units away, {} OnActivate handlers",
                    a.target.local_id(),
                    a.distance,
                    a.handlers
                ),
                None => eprintln!("activate: nothing in reach"),
            }
        }
    }

    fn redraw(&mut self) {
        self.poll_setup();
        self.poll_exterior();
        if self.scene.is_none()
            && let Some(vfs) = &self.vfs
        {
            let mut scene = Scene::with_options(Arc::clone(vfs), self.threads, self.model_options);
            scene.add_instances(std::mem::take(&mut self.instances));
            if let Some(p) = self.water_plane.take() {
                scene.add_water(u64::MAX, p);
            }
            if let Some(s) = self.mesh_water.take() {
                scene.set_water_mesh_style(s);
            }
            self.scene = Some(scene);
        }
        if self.gfx.is_none() {
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.camera.update(&self.input, dt);
        self.update_exterior(dt);
        self.update_scripts(dt);
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        if let Some(sky) = self.sky.as_mut()
            && let Some(vfs) = &self.vfs
        {
            if !self.sky_loaded {
                self.sky_loaded = true;
                sky.load(&mut gfx.renderer, vfs);
            }
            let points = std::mem::take(&mut self.lighting.points);
            self.lighting = sky.update(&mut gfx.renderer, dt, points);
        }
        // Until the cell arrives, an empty scene keeps the frame loop going.
        let scene = match self.scene.as_mut() {
            Some(s) => s,
            None => &mut self.placeholder,
        };

        gfx.renderer
            .set_water_time(self.started.elapsed().as_secs_f32());
        // Never blocks: uploads whatever finished loading since last frame.
        scene.update(&mut gfx.renderer, UPLOAD_BUDGET);
        for (path, err) in scene.failures().iter().skip(self.failures_logged) {
            eprintln!("failed to load {path}: {err}");
        }
        self.failures_logged = scene.failures().len();
        if !self.framed
            && self.spawn.is_none()
            && let Some(b) = scene.bounds()
        {
            self.camera.frame(&b);
            self.framed = true;
        }

        let mut lighting = self.lighting.clone();
        lighting.points = self
            .selector
            .select(&self.lighting.points, self.camera.position);
        if self.torch {
            lighting.points.push(PointLight {
                position: self.camera.position,
                color: Vec3::new(1.0, 0.8, 0.55),
                radius: 600.0,
                falloff: 1.0,
            });
        }
        let plan = plan_frame(&scene.draw_items(), self.camera.position);

        let frame = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(gfx.view_format),
            ..wgpu::TextureViewDescriptor::default()
        });
        gfx.renderer.render(
            &view,
            (gfx.config.width, gfx.config.height),
            &self.camera,
            &lighting,
            &plan,
            if lighting.fog.is_some() {
                clear_color(&lighting, self.space)
            } else {
                self.clear
            },
        );
        gfx.window.pre_present_notify();
        gfx.gpu.queue.present(frame);
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("time to first frame: {:.2?}", self.started.elapsed());
        }
        let s = scene.stats();
        if self.cell.is_some()
            && !self.all_resident
            && self.pending.is_none()
            && s.models_pending == 0
            && s.textures_pending == 0
            && s.models_resident > 0
        {
            self.all_resident = true;
            eprintln!(
                "time to all resident: {:.2?} ({} models, {} textures, {} failed)",
                self.started.elapsed(),
                s.models_resident,
                s.textures_resident,
                s.models_failed + s.textures_failed
            );
        }

        self.frames += 1;
        self.total_frames += 1;
        let since = now - self.title_at;
        if since.as_secs_f32() >= 0.5 {
            let s = scene.stats();
            gfx.window.set_title(&format!(
                "skyforge-viewer | {:.0} fps | {} draws | models {}/{} (+{} failed) | textures {} (+{} pending)",
                self.frames as f32 / since.as_secs_f32(),
                plan.draw_count(),
                s.models_resident,
                s.models_resident + s.models_pending,
                s.models_failed,
                s.textures_resident,
                s.textures_pending,
            ));
            self.frames = 0;
            self.title_at = now;
        }
    }

    fn key(&mut self, code: KeyCode, pressed: bool, el: &ActiveEventLoop) {
        let i = &mut self.input;
        match code {
            KeyCode::KeyW => i.forward = pressed,
            KeyCode::KeyS => i.back = pressed,
            KeyCode::KeyA => i.left = pressed,
            KeyCode::KeyD => i.right = pressed,
            KeyCode::Space => i.up = pressed,
            KeyCode::KeyC | KeyCode::ControlLeft => i.down = pressed,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => i.fast = pressed,
            KeyCode::KeyL if pressed => self.torch = !self.torch,
            KeyCode::KeyE if pressed => self.activate = true,
            KeyCode::Escape if pressed => el.exit(),
            _ => {}
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none()
            && let Err(e) = self.init(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = self.gfx.as_mut()
                    && size.width > 0
                    && size.height > 0
                {
                    g.config.width = size.width;
                    g.config.height = size.height;
                    g.surface.configure(&g.gpu.device, &g.config);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed, el);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if matches!(button, MouseButton::Left | MouseButton::Right) {
                    self.looking = state == ElementState::Pressed;
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if self.max_frames.is_some_and(|n| self.total_frames >= n) {
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.looking
        {
            self.camera.rotate(delta.0 as f32, delta.1 as f32, 0.003);
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let started = Instant::now();

    let mut instances: Vec<Instance> = args
        .mesh
        .iter()
        .map(|m| Instance {
            model: m.clone(),
            transform: Mat4::IDENTITY,
        })
        .collect();
    if let Some(path) = &args.instances {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        instances.extend(parse_instances(&text)?);
    }
    let stream_config = StreamConfig::from_grids_to_load(args.grids_to_load);
    let mut pending_exterior = None;
    let (vfs, pending) = if let Some(ws) = args.worldspace.clone() {
        let at = match args.at.as_deref() {
            Some(&[x, y]) => (x, y),
            Some(_) => bail!("--at takes two numbers"),
            None => (0, 0),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (data, plugins, ini) = (args.data.clone(), args.plugins.clone(), args.ini.clone());
        std::thread::spawn(move || {
            let _ = tx.send(open_worldspace(
                &data,
                plugins.as_deref(),
                ini.as_deref(),
                &ws,
                at,
            ));
        });
        pending_exterior = Some(rx);
        (None, None)
    } else if let Some(cell) = args.cell.clone() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (data, plugins, ini) = (args.data.clone(), args.plugins.clone(), args.ini.clone());
        std::thread::spawn(move || {
            let opts = sky_game::water::WaterOptions {
                interior_planes: args.interior_water_planes,
                nif_meshes: args.draw_nif_water,
            };
            let _ = tx.send(sky_game::setup::load_cell_with(
                &data,
                plugins.as_deref(),
                ini.as_deref(),
                &cell,
                opts,
            ));
        });
        (None, Some(rx))
    } else {
        if instances.is_empty() {
            bail!("nothing to show: pass --worldspace, --cell, --mesh or --instances");
        }
        let ini_text = args
            .ini
            .as_ref()
            .map(std::fs::read_to_string)
            .transpose()
            .context("reading --ini")?;
        let archives = sky_game::load::archive_paths(&args.data, &[], ini_text.as_deref())?;
        eprintln!("mounting {} archives", archives.len());
        let vfs = Arc::new(Vfs::builder().archives(archives).build()?);
        for i in &instances {
            if !vfs.exists(&i.model) {
                eprintln!("warning: {} not found in the archives", i.model);
            }
        }
        (Some(vfs), None)
    };

    let event_loop = EventLoop::new()?;
    let now = Instant::now();
    let scripts_on = !args.no_scripts && (args.cell.is_some() || args.worldspace.is_some());
    let log = GameLog::new(args.papyrus_log.as_deref()).context("opening --papyrus-log")?;
    let mut app = App {
        vfs,
        threads: args.threads,
        model_options: ModelOptions {
            draw_effects: args.draw_effects,
            ..ModelOptions::default()
        },
        space: if args.linear_lighting {
            ShadingSpace::Linear
        } else {
            ShadingSpace::Gamma
        },
        instances,
        water_plane: None,
        mesh_water: None,
        draw_nif_water: args.draw_nif_water,
        pending,
        lighting: Lighting::default(),
        selector: LightSelector::new(64.0),
        spawn: None,
        started,
        scripts: scripts_on.then(|| ScriptState {
            host: ScriptHost::new(HostConfig::default()),
            log,
            boot: None,
            started,
        }),
        clock: SkyClock::new(args.hour, args.time_scale),
        activate: false,
        total_frames: 0,
        max_frames: args.max_frames,
        first_frame: false,
        all_resident: false,
        cell: args.cell,
        pending_exterior,
        exterior: None,
        exterior_setup: None,
        stream_config,
        sky_args: (args.hour, args.weather, args.time_scale),
        sky: None,
        sky_loaded: false,
        grid_logged: false,
        clear: CLEAR,
        gfx: None,
        scene: None,
        placeholder: Scene::new(Arc::new(Vfs::builder().build()?), 1),
        camera: FlyCamera::default(),
        framed: false,
        input: MoveInput::default(),
        looking: false,
        torch: false,
        last: now,
        title_at: now,
        frames: 0,
        failures_logged: 0,
        failures_logged_cells: 0,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(sc) = &app.scripts {
        eprintln!("{}", sky_game::boot::report(&sc.host, &sc.log));
        if let Some(e) = sc.log.flush() {
            eprintln!("papyrus log: write failed: {e}");
        }
    }
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
