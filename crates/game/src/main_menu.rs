//! The main menu's screen: the game's `startmenu.swf`
//! ([`sky_ui::main_menu`]), the main theme, and the saves of the save
//! directory. No session runs behind it: it says what was chosen, and the
//! viewer makes the session.
//!
//! An entry chosen before the world's data is read waits, the menu going
//! on. A save is read and decoded on a worker before the menu is left; one
//! that cannot be says so in a message box and the menu stays.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use anyhow::{Context, Result};
use sky_audio::mixer::PlayParams;
use sky_render::{Aabb, FlyCamera};
use sky_ui::{HudState, MainMenuEvent, UiLayer, UiMouse};
use sky_vfs::Vfs;
use sky_world::World;

use crate::audio::AudioOut;
use crate::console;
use crate::controls::ControlMap;
use crate::journal::{self, SaveEntry};
use crate::load::Sources;
use crate::session::console_screen::console_key;
use crate::session::ui::ui_assets;
use crate::session::{AudioStart, Input, Pointer, PointerButton, UiConfig};
use crate::sink::UiTarget;
use crate::ui::{KeyRouter, MenuKeys, menu_key};

/// The main theme (`Skyrim - Sounds.bsa`). TODO(unverified): its volume.
pub const THEME: &str = "music/special/mus_maintheme.xwm";
/// The logo behind the menu (`Skyrim - Meshes0.bsa`). TODO(unverified):
/// where the original puts its camera and lights, and whether it adds mist.
pub const LOGO: &str = "meshes/interface/logo/logo.nif";

/// The camera that faces the logo of `bounds` head on, filling about two
/// thirds of the height.
pub fn logo_camera(bounds: &Aabb) -> FlyCamera {
    let mut camera = FlyCamera {
        yaw: std::f32::consts::FRAC_PI_2,
        pitch: 0.0,
        fov_y: sky_render::COMPOSED_FOV_Y,
        ..FlyCamera::default()
    };
    let distance = bounds.radius().max(1.0) / (camera.fov_y * 0.5).sin() * 1.5;
    camera.position = bounds.center() - camera.forward() * distance;
    camera
}

/// A file larger than this is not read.
const MAX_SAVE_BYTES: u64 = 64 << 20;

/// What the player chose in the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    New,
    /// Load this save, which was read and decoded.
    Load(PathBuf),
    Quit,
}

/// An entry chosen that still needs the world.
enum Wanted {
    New,
    Load(PathBuf),
}

/// The game's files, mounted for the menu (on a worker: it takes long
/// enough to stop the picture), and the plugins' names.
pub type Mounted = (Arc<Vfs>, Vec<String>);

/// Mounts `sources`' archives.
pub fn mount(sources: &Sources) -> Result<Mounted> {
    Ok((Arc::new(sources.build_vfs()?), sources.plugins.clone()))
}

/// Makes the screen over the mounted files: all that stands between the
/// start and the menu. The world is read apart.
pub fn open<A: AudioOut>(
    (vfs, plugins): Mounted,
    config: &UiConfig,
    dir: PathBuf,
    target: Option<UiTarget>,
    audio: Option<AudioStart<A>>,
) -> Result<MainMenuScreen<A>> {
    let assets = ui_assets(&vfs, config, &plugins);
    let (gpu, size) = match target {
        Some(t) => (Some((t.gpu, t.format)), t.size),
        None => (None, (1280, 720)),
    };
    let ui = UiLayer::main_menu_layer(assets, gpu, size, config.options)
        .context("the main menu's movie did not load")?;
    let controls = Arc::new(ControlMap::load(&vfs));
    let audio = audio.map(|start| start(&vfs));
    Ok(MainMenuScreen::new(ui, vfs, dir, controls, audio))
}

pub struct MainMenuScreen<A: AudioOut> {
    ui: UiLayer,
    vfs: Arc<Vfs>,
    audio: Option<A>,
    controls: Arc<ControlMap>,
    saves: Vec<SaveEntry>,
    /// The save directory being read on a worker, at the start.
    listing: Option<Receiver<Vec<SaveEntry>>>,
    /// The picture of the row last asked for being read on a worker.
    picture: Option<Receiver<Option<Vec<u8>>>>,
    wanted: Option<Wanted>,
    /// A save being decoded on a worker.
    checking: Option<Receiver<Result<PathBuf, String>>>,
    cursor: (f64, f64),
    /// The keys the console took.
    console_keys: KeyRouter,
}

impl<A: AudioOut> MainMenuScreen<A> {
    /// The screen over `ui` ([`UiLayer::main_menu_layer`]), with the saves
    /// of `dir`; the theme starts at once.
    fn new(
        ui: UiLayer,
        vfs: Arc<Vfs>,
        dir: PathBuf,
        controls: Arc<ControlMap>,
        mut audio: Option<A>,
    ) -> MainMenuScreen<A> {
        if let Some(a) = audio.as_mut() {
            let looped = PlayParams {
                looping: true,
                ..PlayParams::default()
            };
            a.play(THEME, looped);
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(journal::list_saves(&dir));
        });
        MainMenuScreen {
            ui,
            vfs,
            audio,
            controls,
            saves: Vec::new(),
            listing: Some(rx),
            picture: None,
            wanted: None,
            checking: None,
            cursor: (0.0, 0.0),
            console_keys: KeyRouter::default(),
        }
    }

    /// The menus, to render and to resize.
    pub fn ui_mut(&mut self) -> &mut UiLayer {
        &mut self.ui
    }

    /// The files the menu's picture reads.
    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.vfs
    }

    /// Whether the list of entries is up (the saves have been listed).
    pub fn listed(&self) -> bool {
        self.listing.is_none()
    }

    /// An entry was chosen and waits for the world or its save.
    pub fn waiting(&self) -> bool {
        self.wanted.is_some() || self.checking.is_some()
    }

    /// One frame. `world` is the loaded data, once it is read.
    pub fn step(
        &mut self,
        dt: f32,
        input: &Input,
        world: Option<&Arc<World<'static>>>,
    ) -> Option<Choice> {
        if let Some(a) = self.audio.as_mut() {
            a.update();
        }
        if let Some(rx) = &self.listing
            && let Ok(saves) = rx.try_recv()
        {
            self.listing = None;
            self.saves = saves;
            let any = !self.saves.is_empty();
            if let Some(m) = self.ui.main_menu() {
                m.show(any);
            }
        }
        if let Some(rx) = &self.picture {
            let png = match rx.try_recv() {
                Ok(png) => Some(png),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(None),
            };
            if let Some(png) = png {
                self.picture = None;
                if let Some(m) = self.ui.main_menu() {
                    m.show_screenshot(png);
                }
            }
        }
        // While a choice is under way the menu only draws; the console
        // still has its keys.
        self.input(input);
        self.ui
            .update(Duration::from_secs_f32(dt), &HudState::default());
        self.ui.take_answers();
        self.update_console();
        let events = self
            .ui
            .main_menu()
            .map(|m| m.take_events())
            .unwrap_or_default();
        for event in events {
            match event {
                MainMenuEvent::Quit => return Some(Choice::Quit),
                MainMenuEvent::New => self.wanted = Some(Wanted::New),
                MainMenuEvent::Continue => {
                    self.wanted = self.saves.first().map(|e| Wanted::Load(e.path.clone()));
                }
                MainMenuEvent::Load(i) => {
                    self.wanted = self.saves.get(i).map(|e| Wanted::Load(e.path.clone()));
                }
                MainMenuEvent::ListSaves => {
                    let rows: Vec<_> = self.saves.iter().map(|e| e.row.clone()).collect();
                    if let Some(m) = self.ui.main_menu() {
                        m.set_saves(&rows);
                    }
                }
                MainMenuEvent::Delete(i) => self.delete(i),
                // A row chosen since takes the place of one being read.
                MainMenuEvent::Screenshot(i) => {
                    let path = self.saves.get(i).map(|e| e.path.clone());
                    self.picture = Some(journal::read_picture(path.unwrap_or_default()));
                }
            }
        }
        let world = world?;
        match self.wanted.take() {
            Some(Wanted::New) => return Some(Choice::New),
            Some(Wanted::Load(path)) => self.check(path, Arc::clone(world)),
            None => {}
        }
        match self.checking.as_ref()?.try_recv() {
            Ok(Ok(path)) => {
                self.checking = None;
                Some(Choice::Load(path))
            }
            Ok(Err(why)) => {
                self.refuse(&why);
                None
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.refuse("the thread reading it died");
                None
            }
        }
    }

    /// No game runs behind the main menu: of the commands only `help` has
    /// an answer.
    fn update_console(&mut self) {
        let Some(console) = self.ui.console() else {
            return;
        };
        for line in console.take_lines() {
            match console::parse(&line) {
                Some(l) if l.command == "help" => console.print(&console::help()),
                Some(_) => console.print("no game is running"),
                None => console.print(""),
            }
        }
    }

    fn input(&mut self, input: &Input) {
        // A key still held from the game, or from the last question, does
        // not answer the next one ([`crate::ui::KeyRouter`]).
        for k in &input.keys {
            if console_key(&mut self.ui, &self.controls, &mut self.console_keys, *k)
                || k.repeat
                || self.waiting()
            {
                continue;
            }
            if let Some(key) = menu_key(&self.controls, MenuKeys::Plain, k.code) {
                self.ui.key(key, k.pressed);
            }
        }
        if self.waiting() || self.ui.console_open() {
            return;
        }
        for p in &input.pointer {
            match *p {
                Pointer::Cursor { x, y } => {
                    self.cursor = (x, y);
                    self.ui.mouse(UiMouse::Move { x, y });
                }
                Pointer::Button {
                    button: PointerButton::Left,
                    pressed,
                } => {
                    let (x, y) = self.cursor;
                    self.ui.mouse(if pressed {
                        UiMouse::Down { x, y }
                    } else {
                        UiMouse::Up { x, y }
                    });
                }
                Pointer::Wheel { notches } => self.ui.wheel(notches),
                _ => {}
            }
        }
    }

    fn check(&mut self, path: PathBuf, world: Arc<World<'static>>) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
                if len > MAX_SAVE_BYTES {
                    return Err("the file is too large".to_owned());
                }
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                sky_save::read(&bytes, world.load_order()).map_err(|e| e.to_string())?;
                Ok(path)
            }))
            .unwrap_or_else(|_| Err("reading it failed".to_owned()));
            let _ = tx.send(r);
        });
        self.checking = Some(rx);
    }

    /// The save cannot be loaded: said, and the menu comes back.
    fn refuse(&mut self, why: &str) {
        eprintln!("main menu: the save cannot be loaded: {why}");
        self.checking = None;
        self.ui
            .message(&format!("The game could not be loaded: {why}"), &["Ok"]);
        if let Some(m) = self.ui.main_menu() {
            m.fade_in();
        }
    }

    fn delete(&mut self, i: usize) {
        if i < self.saves.len() {
            let path = self.saves.remove(i).path;
            if let Err(e) = std::fs::remove_file(&path) {
                self.ui
                    .message(&format!("The save could not be deleted: {e}"), &["Ok"]);
            }
        }
    }
}
