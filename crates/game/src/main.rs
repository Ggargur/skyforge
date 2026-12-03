//! `skyforge-viewer`: streams vanilla meshes through the VFS and shows them
//! with a fly camera.
//!
//! ```text
//! skyforge-viewer --data <Skyrim Data dir> --mesh meshes/clutter/barrel01.nif
//! skyforge-viewer --data <Data> --instances placed.txt
//! skyforge-viewer --data <Data> --cell WhiterunBanneredMare [--plugins plugins.txt]
//! ```
//!
//! Controls: WASD move, Space/C up/down, Shift fast, hold a mouse button
//! to look, L toggles a torch light at the camera, Esc quits.
//!
//! Shading matches the original (gamma space) unless `--linear-lighting`
//! opts into the non-default linear pipeline.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::Parser;
use glam::{Mat4, Vec3};
use sky_game::adapt::Spawn;
use sky_game::setup::{CellSetup, load_cell};
use sky_render::{
    FlyCamera, Gpu, Instance, LightSelector, Lighting, MoveInput, PointLight, Renderer, Scene,
    ShadingSpace, parse_instances, plan_frame,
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
    /// `plugins.txt` listing extra plugins for `--cell` (`*Name` is active).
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
    /// Loader threads per asset kind.
    #[arg(long, default_value_t = 4)]
    threads: usize,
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
    space: ShadingSpace,
    instances: Vec<Instance>,
    /// Cell being assembled on a worker thread; the window opens first.
    pending: Option<Receiver<Result<CellSetup>>>,
    lighting: Lighting,
    /// Stable choice of the 16 evaluated point lights.
    selector: LightSelector,
    /// Set when `--cell` supplies a spawn point.
    spawn: Option<Spawn>,
    started: Instant,
    first_frame: bool,
    all_resident: bool,
    cell: Option<String>,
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
        self.vfs = Some(setup.vfs);
        self.instances = setup.instances;
    }

    fn redraw(&mut self) {
        self.poll_setup();
        if self.scene.is_none()
            && let Some(vfs) = &self.vfs
        {
            let mut scene = Scene::new(Arc::clone(vfs), self.threads);
            scene.add_instances(std::mem::take(&mut self.instances));
            self.scene = Some(scene);
        }
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        // Until the cell arrives, an empty scene keeps the frame loop going.
        let scene = match self.scene.as_mut() {
            Some(s) => s,
            None => &mut self.placeholder,
        };
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.camera.update(&self.input, dt);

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
            clear_color(&lighting, self.space),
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
            WindowEvent::RedrawRequested => self.redraw(),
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
    let (vfs, pending) = if let Some(cell) = args.cell.clone() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (data, plugins, ini) = (args.data.clone(), args.plugins.clone(), args.ini.clone());
        std::thread::spawn(move || {
            let _ = tx.send(load_cell(&data, plugins.as_deref(), ini.as_deref(), &cell));
        });
        (None, Some(rx))
    } else {
        if instances.is_empty() {
            bail!("nothing to show: pass --cell, --mesh or --instances");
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
    let mut app = App {
        vfs,
        threads: args.threads,
        space: if args.linear_lighting {
            ShadingSpace::Linear
        } else {
            ShadingSpace::Gamma
        },
        instances,
        pending,
        lighting: Lighting::default(),
        selector: LightSelector::new(64.0),
        spawn: None,
        started,
        first_frame: false,
        all_resident: false,
        cell: args.cell,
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
        error: None,
    };
    event_loop.run_app(&mut app)?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
