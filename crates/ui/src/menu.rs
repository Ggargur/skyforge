//! One running menu movie: a Ruffle player with the bridge, the VFS and
//! the font library wired in.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures::executor::{LocalPool, LocalSpawner};
use futures::task::LocalSpawnExt;
use ruffle_core::backend::log::LogBackend;
use ruffle_core::backend::navigator::{
    ErrorResponse, NavigationMethod, NavigatorBackend, OwnedFuture, Request, SuccessResponse,
};
use ruffle_core::config::Letterbox;
use ruffle_core::context::UpdateContext;
use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, MouseButton, MouseWheelDelta, NamedKey, PhysicalKey,
    TextControlCode,
};
use ruffle_core::external::{ExternalInterfaceProvider, FsCommandProvider};
use ruffle_core::indexmap::IndexMap;
use ruffle_core::loader::Error as LoadError;
use ruffle_core::loader::LoadBehavior;
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{FloatDuration, Player, PlayerBuilder, PlayerEvent, ViewportDimensions};
use ruffle_render::backend::RenderBackend;
use ruffle_render::quality::StageQuality;

pub use ruffle_core::external::Value;

use crate::assets::UiAssets;
use crate::patch::SwfFile;
use crate::translations::Translations;
use crate::unchanged::Unchanged;
use crate::{UiError, bridge, heap};

/// Frames a movie may take to read itself and its imports at load (each
/// frame reads up to 10000 tags; the inventory menu takes a dozen).
const MAX_LOAD_FRAMES: usize = 240;

/// Where movies are served from: `file:///interface/<name>.swf`.
const BASE_URL: &str = "file:///interface/";

/// The safe-zone inset from the screen edges, in stage units (the x and
/// y of Scaleform's `Stage.safeRect`). The original reads its own from
/// settings; this keeps the HUD off the very edge.
const SAFE_INSET: (f64, f64) = (24.0, 18.0);

/// The smallest font size [`Menu::fit_text`] shrinks a field to, so a
/// very long line stays readable (and is cut off) rather than vanishing.
const MIN_FIT_SIZE: f64 = 8.0;

/// The longest one call into a menu may run scripts before they are
/// stopped, the base game's and a mod's alike. What holds a runaway is the
/// [`ScriptBudget`], which counts work and so does not depend on how fast
/// or how busy the machine is. This wall-clock limit is only for actions
/// that are each slow (a native call on a huge array, say), so it is far
/// past what an honest call takes on a loaded machine.
pub(crate) const SCRIPT_TIME: Duration = Duration::from_secs(5);

/// The clock is read every this many actions.
const ACTIONS_PER_CLOCK_READ: u64 = 1024;

/// What one call into a menu (an update, an invoke, a key) may spend
/// before its scripts are stopped. Actions and heap are checked before
/// every script action, so a runaway script is stopped within one action
/// of the limit, whatever the machine's speed or load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptBudget {
    /// Script actions (AVM1 actions, AVM2 instructions) per call.
    pub actions: u64,
    /// Bytes the scripts may grow the heap by in one call (net, garbage
    /// included: the player collects only between calls). Needs
    /// [`heap::CountingAlloc`]; without it only `actions` holds.
    pub heap: u64,
    /// The wall-clock backstop, for actions that are each slow. The clock
    /// is read every 1024 actions and when the call
    /// returns.
    pub time: Duration,
}

impl ScriptBudget {
    /// The budget of a mod's menu: far above what the base game's menus
    /// take in one call, but for the longest favourites list, which takes
    /// half (see docs/ui.md#script-limits for the measures).
    pub const MOD: ScriptBudget = ScriptBudget {
        actions: 10_000_000,
        heap: 256 << 20,
        time: SCRIPT_TIME,
    };

    /// The budget of the base game's own movies, which there is nothing
    /// to fall back to from: about ten times the most they take, the
    /// favourites menu on 1024 entries. A runaway in one still ends, in a
    /// few seconds' hitch.
    pub const GAME: ScriptBudget = ScriptBudget {
        actions: 50_000_000,
        heap: 1 << 30,
        time: SCRIPT_TIME,
    };
}

/// Why a menu's scripts were stopped (the movie is not run again).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptStop {
    /// One call ran past [`ScriptBudget::actions`].
    Actions(u64),
    /// One call grew the heap past [`ScriptBudget::heap`] (bytes).
    Heap(i64),
    /// One call ran past the wall-clock limit.
    Time(Duration),
}

impl std::fmt::Display for ScriptStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptStop::Actions(n) => write!(f, "ran past its budget of {n} script actions"),
            ScriptStop::Heap(b) => write!(
                f,
                "grew the heap by {} MiB in one call, past its cap",
                b >> 20
            ),
            ScriptStop::Time(d) => write!(f, "ran for {d:.1?} in one call"),
        }
    }
}

/// The most one call into a menu took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptPeaks {
    pub actions: u64,
    /// Bytes, as seen at script actions.
    pub heap: i64,
}

/// The [`ScriptBudget`] check the player runs before every action
/// (`Player::set_script_guard`, our Ruffle patch).
struct Guard {
    budget: ScriptBudget,
    actions: Cell<u64>,
    /// [`heap::thread_net`] when the current call began.
    heap_start: Cell<Option<i64>>,
    /// When the current call began.
    started: Cell<Instant>,
    /// Latched: once tripped, every later action is refused too.
    stop: Cell<Option<ScriptStop>>,
    peaks: Cell<ScriptPeaks>,
}

impl Guard {
    fn new(budget: ScriptBudget) -> Guard {
        Guard {
            budget,
            actions: Cell::new(0),
            heap_start: Cell::new(None),
            started: Cell::new(Instant::now()),
            stop: Cell::new(None),
            peaks: Cell::new(ScriptPeaks::default()),
        }
    }

    /// A call into the player begins: its budget is whole again.
    fn begin(&self) {
        self.actions.set(0);
        self.heap_start.set(heap::thread_net());
        self.started.set(Instant::now());
    }

    /// A call into the player returned. One that ran scripts for too long
    /// is stopped here, however few its actions were: the next such call
    /// would take as long again.
    fn end(&self) {
        let elapsed = self.started.get().elapsed();
        if self.stop.get().is_none() && self.actions.get() > 0 && elapsed >= self.budget.time {
            self.stop.set(Some(ScriptStop::Time(elapsed)));
        }
    }

    /// Whether the action about to run must not (the script is stopped).
    fn refuse(&self) -> bool {
        if self.stop.get().is_some() {
            return true;
        }
        let n = self.actions.get() + 1;
        self.actions.set(n);
        let mut peaks = self.peaks.get();
        peaks.actions = peaks.actions.max(n);
        let grown = match (self.heap_start.get(), heap::thread_net()) {
            (Some(start), Some(now)) => now - start,
            _ => 0,
        };
        peaks.heap = peaks.heap.max(grown);
        self.peaks.set(peaks);
        let stop = if n > self.budget.actions {
            ScriptStop::Actions(self.budget.actions)
        } else if grown > i64::try_from(self.budget.heap).unwrap_or(i64::MAX) {
            ScriptStop::Heap(grown)
        } else if n.is_multiple_of(ACTIONS_PER_CLOCK_READ)
            && self.started.get().elapsed() >= self.budget.time
        {
            ScriptStop::Time(self.started.get().elapsed())
        } else {
            return false;
        };
        self.stop.set(Some(stop));
        true
    }
}

/// A call from the movie to the game: `ExternalInterface.call(name, …)`
/// (which `gfx.io.GameDelegate.call` uses) or `fscommand(name, args)`.
#[derive(Debug, Clone, PartialEq)]
pub struct UiCall {
    pub name: String,
    pub args: Vec<Value>,
}

/// A key the menus understand, as Flash key codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiKey {
    Enter,
    Escape,
    Tab,
    Space,
    Up,
    Down,
    Left,
    Right,
    /// Edits the text field in focus (naming an item); nothing else uses
    /// them.
    Backspace,
    Delete,
    /// The console scrolls its history with them.
    PageUp,
    PageDown,
    /// A letter key, `'a'..='z'`.
    Letter(char),
}

impl UiKey {
    fn descriptor(self) -> KeyDescriptor {
        let (physical, logical) = match self {
            UiKey::Enter => (PhysicalKey::Enter, LogicalKey::Named(NamedKey::Enter)),
            UiKey::Escape => (PhysicalKey::Escape, LogicalKey::Named(NamedKey::Escape)),
            UiKey::Tab => (PhysicalKey::Tab, LogicalKey::Named(NamedKey::Tab)),
            UiKey::Space => (PhysicalKey::Space, LogicalKey::Character(' ')),
            UiKey::Up => (PhysicalKey::ArrowUp, LogicalKey::Named(NamedKey::ArrowUp)),
            UiKey::Down => (
                PhysicalKey::ArrowDown,
                LogicalKey::Named(NamedKey::ArrowDown),
            ),
            UiKey::Left => (
                PhysicalKey::ArrowLeft,
                LogicalKey::Named(NamedKey::ArrowLeft),
            ),
            UiKey::Right => (
                PhysicalKey::ArrowRight,
                LogicalKey::Named(NamedKey::ArrowRight),
            ),
            UiKey::Backspace => (
                PhysicalKey::Backspace,
                LogicalKey::Named(NamedKey::Backspace),
            ),
            UiKey::Delete => (PhysicalKey::Delete, LogicalKey::Named(NamedKey::Delete)),
            UiKey::PageUp => (PhysicalKey::PageUp, LogicalKey::Named(NamedKey::PageUp)),
            UiKey::PageDown => (
                PhysicalKey::PageDown,
                LogicalKey::Named(NamedKey::PageDown),
            ),
            UiKey::Letter(c) => (letter_key(c), LogicalKey::Character(c)),
        };
        KeyDescriptor {
            physical_key: physical,
            logical_key: logical,
            key_location: KeyLocation::Standard,
        }
    }
}

fn letter_key(c: char) -> PhysicalKey {
    use PhysicalKey::*;
    const KEYS: [PhysicalKey; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    let c = c.to_ascii_lowercase();
    if c.is_ascii_lowercase() {
        KEYS[(c as u8 - b'a') as usize]
    } else {
        Unknown
    }
}

/// Mouse input in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiMouse {
    Move {
        x: f64,
        y: f64,
    },
    Down {
        x: f64,
        y: f64,
    },
    Up {
        x: f64,
        y: f64,
    },
    /// The wheel turned by `lines` (positive away from the player), over
    /// where the pointer was last.
    Wheel {
        lines: f64,
    },
}

type Shared<T> = Rc<RefCell<T>>;

/// Every text the game hands a movie, with each CR LF (the data files'
/// line ends) as one LF: a Flash player breaks a line at each of the two.
/// The one place for it: [`Menu::invoke`], [`Menu::set`] and
/// [`Menu::delegate`] all pass here. TODO(unverified): that Scaleform
/// breaks once.
fn one_newline(value: &mut Value) {
    match value {
        Value::String(s) => {
            if s.contains("\r\n") {
                *s = s.replace("\r\n", "\n");
            }
        }
        Value::List(list) => list.iter_mut().for_each(one_newline),
        Value::Object(object) => object.values_mut().for_each(one_newline),
        _ => {}
    }
}

/// The movie's calls to the game; [`bridge::TRANSLATE`] and
/// [`bridge::IMAGE_SPACES`] are answered
/// here from the `$` string tables.
struct Calls(Shared<Vec<UiCall>>, Arc<Translations>);

impl ExternalInterfaceProvider for Calls {
    fn call_method(&self, _: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        if name == bridge::IMAGE_SPACES {
            return match args.first() {
                Some(Value::String(s)) => Value::String(bridge::without_image_spaces(s)),
                Some(v) => v.clone(),
                None => Value::Undefined,
            };
        }
        if name == bridge::TRANSLATE {
            return match args.first() {
                Some(Value::String(s)) => Value::String(self.1.text(s)),
                Some(v) => v.clone(),
                None => Value::Undefined,
            };
        }
        self.0.borrow_mut().push(UiCall {
            name: name.to_string(),
            args: args.to_vec(),
        });
        Value::Undefined
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

impl FsCommandProvider for Calls {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        self.0.borrow_mut().push(UiCall {
            name: command.to_string(),
            args: vec![Value::String(args.to_string())],
        });
        true
    }
}

/// AS2 `trace` output and player warnings, newest last.
struct Log(Shared<Vec<String>>);

impl LogBackend for Log {
    fn avm_trace(&self, message: &str) {
        self.0.borrow_mut().push(message.to_string());
    }

    fn avm_warning(&self, message: &str) {
        self.0.borrow_mut().push(format!("warning: {message}"));
    }
}

/// Gives the player the fonts of `aliases` under those names, for every
/// movie (see [`crate::FontLibrary::not_imported`]): a text run in
/// a face its movie does not have falls back to them by name.
fn register_alias_fonts(player: &mut Player, lib: &crate::FontLibrary, aliases: &[String]) {
    for alias in aliases {
        let Some(tag) = lib.font_tag(alias) else {
            continue;
        };
        let mut reader = swf::read::Reader::new(tag, 10);
        let Ok(swf::Tag::DefineFont2(font)) = reader.read_tag() else {
            continue;
        };
        let mut font = *font;
        font.name = swf::SwfStr::from_bytes(alias.as_bytes());
        player.register_device_font(ruffle_core::backend::ui::FontDefinition::SwfTag(
            font,
            swf::UTF_8,
        ));
    }
}

/// Serves `interface/…` from the game's files; `gfxfontlib.swf` is the
/// [`crate::FontLibrary`] built from `fontconfig.txt`.
struct Navigator {
    assets: Arc<UiAssets>,
    spawner: LocalSpawner,
    /// What the movie imports from `gfxfontlib.swf`.
    fonts: Vec<String>,
    screenshot: Screenshot,
}

/// The address the save lists' movies load a save's picture from, as
/// [`url_to_path`] gives it.
const SCREENSHOT_PATH: &str = "bgssaveloadheader_screenshot";

/// The PNG that address answers with, when there is one.
type Screenshot = Arc<Mutex<Option<Vec<u8>>>>;

impl Navigator {
    /// Another movie than the font library (one the menu imports or
    /// loads), as the player is to get it: its fonts are defined in it
    /// in place of its `gfxfontlib.swf` imports, and its other imports go
    /// last ([`SwfFile::imports_last`]).
    ///
    /// Ruffle lets the importing menu run as soon as the imported movie
    /// is read, before that movie's own imports load: text fields placed
    /// then would have no font, and the exports after an import would
    /// never be read. Scaleform loads everything first.
    fn serve_movie(&self, bytes: Vec<u8>) -> Vec<u8> {
        let Ok(mut swf) = SwfFile::parse(&bytes) else {
            return bytes;
        };
        let Ok(imports) = swf.import_tags() else {
            return bytes;
        };
        let fonts: Vec<_> = imports
            .into_iter()
            .filter(|i| i.url.to_ascii_lowercase().ends_with("gfxfontlib.swf"))
            .collect();
        let changed = !fonts.is_empty();
        if changed {
            let lib = self.assets.font_library();
            // From the last, so the earlier spans stay valid.
            for i in fonts.iter().rev() {
                swf.replace_tag(i.tag, &lib.inline(&i.assets));
            }
        }
        let translated = swf
            .translate_texts(&self.assets.translations())
            .unwrap_or(0);
        let marked = swf.unselectable_texts().unwrap_or(0);
        match swf.imports_last() {
            Ok(moved) if moved || changed || translated + marked > 0 => swf.to_bytes(),
            _ => bytes,
        }
    }
}

struct Response {
    url: String,
    body: Vec<u8>,
}

impl SuccessResponse for Response {
    fn url(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.url)
    }

    fn set_url(&mut self, url: String) {
        self.url = url;
    }

    fn body(self: Box<Self>) -> OwnedFuture<Vec<u8>, LoadError> {
        Box::pin(async move { Ok(self.body) })
    }

    fn text_encoding(&self) -> Option<&'static encoding_rs::Encoding> {
        None
    }

    fn status(&self) -> u16 {
        200
    }

    fn redirected(&self) -> bool {
        false
    }

    fn next_chunk(&mut self) -> OwnedFuture<Option<Vec<u8>>, LoadError> {
        let body = std::mem::take(&mut self.body);
        Box::pin(async move { Ok((!body.is_empty()).then_some(body)) })
    }

    fn expected_length(&self) -> Result<Option<u64>, LoadError> {
        Ok(Some(self.body.len() as u64))
    }
}

/// `file:///interface/x.swf` (any case, `\` or `/`) → `interface/x.swf`;
/// a relative URL (`skyhud\x.swf`) is under `interface/`, where the
/// movies are.
pub fn url_to_path(url: &str) -> String {
    let (path, absolute) = match url.strip_prefix("file://") {
        Some(p) => (p, true),
        None => (url, url.starts_with(['/', '\\'])),
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(path)
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    if absolute || decoded.starts_with("interface/") {
        decoded
    } else {
        format!("interface/{decoded}")
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let Some(&[h, l]) = b.get(i + 1..i + 3)
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            let v = (h * 16 + l) as u8;
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl NavigatorBackend for Navigator {
    fn navigate_to_url(
        &self,
        _url: &str,
        _target: &str,
        _vars: Option<(NavigationMethod, IndexMap<String, String>)>,
    ) {
    }

    fn fetch(&self, request: Request) -> OwnedFuture<Box<dyn SuccessResponse>, ErrorResponse> {
        let url = request.url().to_string();
        let path = url_to_path(&url);
        let body = if path.trim_end_matches('/').ends_with(SCREENSHOT_PATH) {
            self.screenshot.lock().ok().and_then(|p| p.clone())
        } else if path.rsplit('/').next() == Some("gfxfontlib.swf") {
            Some(self.assets.font_library().subset(&self.fonts))
        } else if path.ends_with(".swf") {
            self.assets.read(&path).map(|b| self.serve_movie(b))
        } else {
            self.assets.read(&path)
        };
        Box::pin(async move {
            match body {
                Some(body) => Ok(Box::new(Response { url, body }) as Box<dyn SuccessResponse>),
                None => Err(ErrorResponse {
                    error: LoadError::FetchError(format!("{path}: not found")),
                    url,
                }),
            }
        })
    }

    fn resolve_url(&self, url: &str) -> Result<url::Url, url::ParseError> {
        url::Url::parse(BASE_URL)?.join(&url.replace('\\', "/"))
    }

    fn spawn_future(&mut self, future: OwnedFuture<(), LoadError>) {
        let _ = self.spawner.spawn_local(async move {
            if let Err(e) = future.await {
                eprintln!("ui: load failed: {e}");
            }
        });
    }

    fn pre_process_url(&self, url: url::Url) -> url::Url {
        url
    }

    fn connect_socket(
        &mut self,
        _host: String,
        _port: u16,
        _timeout: Duration,
        handle: SocketHandle,
        _receiver: async_channel::Receiver<Vec<u8>>,
        sender: async_channel::Sender<SocketAction>,
    ) {
        let _ = sender.try_send(SocketAction::Connect(handle, ConnectionState::Failed));
    }
}

/// A menu movie (`interface/hudmenu.swf`, …) running in its own player.
pub struct Menu {
    name: String,
    player: Arc<Mutex<Player>>,
    pool: LocalPool,
    calls: Shared<Vec<UiCall>>,
    log: Shared<Vec<String>>,
    size: (u32, u32),
    /// `Stage.visibleRect`: the stage area the window shows.
    visible: (f64, f64, f64, f64),
    /// The budget's check.
    guard: Rc<Guard>,
    /// The movie was given a press and not yet its release.
    held: bool,
    /// The fields [`Menu::fit_text`] left shrunk, by path.
    fitted: std::collections::HashMap<String, Fitted>,
    screenshot: Screenshot,
}

/// A field [`Menu::fit_text`] shrank: for which text, from which size.
struct Fitted {
    text: Value,
    own: f64,
    size: f64,
}

impl Menu {
    /// Loads `path` (e.g. `interface/hudmenu.swf`) with the bridge added,
    /// drawing through `renderer` into a `size` viewport.
    pub fn load(
        assets: Arc<UiAssets>,
        path: &str,
        renderer: Box<dyn RenderBackend>,
        size: (u32, u32),
    ) -> Result<Menu, UiError> {
        let bytes = assets
            .read(path)
            .ok_or_else(|| UiError::NotFound(path.to_string()))?;
        Menu::from_bytes(assets, path, &bytes, renderer, size)
    }

    /// What a load of `img://BGSSaveLoadHeader_Screenshot` gets from now
    /// on: a PNG, or nothing.
    pub(crate) fn set_screenshot(&mut self, png: Option<Vec<u8>>) {
        if let Ok(mut p) = self.screenshot.lock() {
            *p = png;
        }
    }

    /// [`Menu::load`] with the movie's bytes given (`path` still names it
    /// and resolves what it loads).
    pub fn from_bytes(
        assets: Arc<UiAssets>,
        path: &str,
        bytes: &[u8],
        renderer: Box<dyn RenderBackend>,
        size: (u32, u32),
    ) -> Result<Menu, UiError> {
        Menu::with_budget(assets, path, bytes, renderer, size, ScriptBudget::GAME)
    }

    /// [`Menu::from_bytes`], with the scripts run under `budget`. A script
    /// that runs past it is stopped at once and the movie runs no more
    /// scripts ([`Menu::stopped`]), loading included.
    pub fn with_budget(
        assets: Arc<UiAssets>,
        path: &str,
        bytes: &[u8],
        renderer: Box<dyn RenderBackend>,
        size: (u32, u32),
        budget: ScriptBudget,
    ) -> Result<Menu, UiError> {
        let mut swf = SwfFile::parse(bytes)?;
        let fonts: Vec<String> = swf
            .imports()?
            .into_iter()
            .filter(|(url, _)| url.to_ascii_lowercase().ends_with("gfxfontlib.swf"))
            .flat_map(|(_, names)| names)
            .collect();
        let translations = assets.translations();
        swf.translate_texts(&translations)?;
        swf.unselectable_texts()?;
        let safe = (SAFE_INSET.0 as i32, SAFE_INSET.1 as i32);
        swf.insert_at_start(&bridge::init_action_tag(swf.stage_size()?, safe))?;
        let file = path.rsplit('/').next().unwrap_or(path);
        let guard = Rc::new(Guard::new(budget));
        let movie_bytes = swf.to_bytes();
        let unimported = assets.font_library().not_imported(&fonts);
        let movie = SwfMovieData::from_data(&movie_bytes, format!("{BASE_URL}{file}"), None, None)
            .map_err(|e| UiError::Swf(e.to_string()))?;
        let pool = LocalPool::new();
        let calls: Shared<Vec<UiCall>> = Rc::default();
        let log: Shared<Vec<String>> = Rc::default();
        let navigator = Navigator {
            assets: Arc::clone(&assets),
            spawner: pool.spawner(),
            fonts,
            screenshot: Screenshot::default(),
        };
        let screenshot = Arc::clone(&navigator.screenshot);
        let player = PlayerBuilder::new()
            .with_boxed_renderer(renderer)
            .with_navigator(navigator)
            .with_log(Log(Rc::clone(&log)))
            .with_external_interface(Box::new(Calls(
                Rc::clone(&calls),
                Arc::clone(&translations),
            )))
            .with_fs_commands(Box::new(Calls(
                Rc::clone(&calls),
                Arc::clone(&translations),
            )))
            .with_letterbox(Letterbox::Off)
            .with_quality(StageQuality::High)
            .with_viewport_dimensions(size.0, size.1, 1.0)
            .with_autoplay(true)
            // Scaleform loads a movie's imports (the inventory menus import
            // their lists and bottom bar from `Inventory components/`) before
            // it runs; streaming, frame 1 would place them before they exist.
            .with_load_behavior(LoadBehavior::Delayed)
            // The player's own clock never stops a script: the guard
            // below does, so that a stop is always one it saw.
            .with_max_execution_duration(Duration::MAX)
            .with_movie(movie)
            .build();
        lock(&player).set_window_mode("transparent");
        let g = Rc::clone(&guard);
        lock(&player).set_script_guard(Some(Box::new(move || g.refuse())));
        register_alias_fonts(&mut lock(&player), &assets.font_library(), &unimported);
        let mut menu = Menu {
            screenshot,
            name: file.trim_end_matches(".swf").to_string(),
            player,
            pool,
            calls,
            log,
            size,
            visible: (0.0, 0.0, f64::from(size.0), f64::from(size.1)),
            guard,
            held: false,
            fitted: Default::default(),
        };
        // Frame 1 (with the bridge) runs and imports start loading.
        let frame = Duration::from_secs_f64(1.0 / menu.player().frame_rate().max(1.0));
        for _ in 0..8 {
            menu.advance(frame);
            if menu.bridge_ready() {
                break;
            }
        }
        if !menu.bridge_ready() {
            return Err(UiError::Swf(format!("{path}: the bridge did not start")));
        }
        // The movie waits for its imports (the whole file is read
        // first): frame 1 runs once they are in.
        for _ in 0..MAX_LOAD_FRAMES {
            if matches!(menu.get("_root._currentframe"), Value::Number(n) if n >= 1.0) {
                break;
            }
            menu.advance(frame);
        }
        // Imported fonts land a frame or two after their load finishes;
        // text measured before that (message box sizes) would be wrong.
        for _ in 0..3 {
            menu.advance(frame);
        }
        menu.update_stage_rects();
        Ok(menu)
    }

    /// Scaleform's `Stage.visibleRect` (the window's area in stage
    /// coordinates) and `Stage.safeRect` (the safe-zone insets): menus
    /// pin their parts to the screen edges with them.
    pub fn update_stage_rects(&mut self) {
        let (w, h) = {
            let mut p = self.player();
            (f64::from(p.movie_width()), f64::from(p.movie_height()))
        };
        let mode = match self.get("Stage.scaleMode") {
            Value::String(s) => s,
            _ => String::new(),
        };
        let (x, y, vw, vh) = visible_rect(&mode, (w, h), self.size);
        self.visible = (x, y, vw, vh);
        let rect = |x: f64, y: f64, width: f64, height: f64| {
            Value::Object(
                // And the edges, as Scaleform's `Rectangle` names them
                // (the map places its markers by them).
                [
                    ("x", x),
                    ("y", y),
                    ("width", width),
                    ("height", height),
                    ("left", x),
                    ("top", y),
                    ("right", x + width),
                    ("bottom", y + height),
                ]
                .map(|(k, v)| (k.to_string(), Value::Number(v)))
                .into_iter()
                .collect(),
            )
        };
        self.set("Stage.visibleRect", rect(x, y, vw, vh));
        self.set("Stage.safeRect", rect(SAFE_INSET.0, SAFE_INSET.1, 0.0, 0.0));
    }

    /// Where the stage point is, in shares of the window from the top left.
    pub fn stage_share(&self, x: f64, y: f64) -> [f32; 2] {
        let (vx, vy, vw, vh) = self.visible;
        [((x - vx) / vw) as f32, ((y - vy) / vh) as f32]
    }

    /// Window position of the centre of the clip at `path` (its bounds
    /// in `_root` space, mapped through the visible rectangle).
    pub fn clip_center(&mut self, path: &str) -> Option<(f64, f64)> {
        let (x0, y0, x1, y1) = self.clip_rect(path)?;
        Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
    }

    /// Window rectangle (left, top, right, bottom) of the clip at `path`.
    pub fn clip_rect(&mut self, path: &str) -> Option<(f64, f64, f64, f64)> {
        let Value::Object(b) = self
            .run(|p| p.call_internal_interface(bridge::BOUNDS, [Value::String(path.to_string())]))
        else {
            return None;
        };
        let get = |k: &str| match b.get(k) {
            Some(Value::Number(n)) if n.is_finite() => Some(*n),
            _ => None,
        };
        let (vx, vy, vw, vh) = self.visible;
        let (sx, sy) = (f64::from(self.size.0) / vw, f64::from(self.size.1) / vh);
        Some((
            (get("xMin")? - vx) * sx,
            (get("yMin")? - vy) * sy,
            (get("xMax")? - vx) * sx,
            (get("yMax")? - vy) * sy,
        ))
    }

    /// Clicks the clip at `path` (as the mouse would).
    pub fn click(&mut self, path: &str) -> bool {
        let Some((x, y)) = self.clip_center(path) else {
            return false;
        };
        self.mouse(UiMouse::Move { x, y });
        self.mouse(UiMouse::Down { x, y });
        self.mouse(UiMouse::Up { x, y });
        true
    }

    /// Whether the movie's first frame registered the bridge.
    fn bridge_ready(&mut self) -> bool {
        matches!(self.get("Stage.width"), Value::Number(_))
    }

    /// The movie's frame rate (frames per second).
    pub fn frame_rate(&self) -> f64 {
        self.player().frame_rate()
    }

    /// `hudmenu`, `messagebox`, …
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The window's area in stage coordinates: x, y, width, height.
    pub fn visible(&self) -> (f64, f64, f64, f64) {
        self.visible
    }

    fn player(&self) -> MutexGuard<'_, Player> {
        lock(&self.player)
    }

    /// Runs `f` (which may run the movie's scripts) on the player as one
    /// call: the budget starts whole, and a script it stops is noted (the
    /// player stopped it mid-way, so the movie cannot be trusted from then
    /// on).
    fn run<R>(&mut self, f: impl FnOnce(&mut Player) -> R) -> R {
        self.call(|m| f(&mut m.player()))
    }

    /// [`Menu::run`] for `f` on the whole menu (which locks the player
    /// itself, as the loads' futures do).
    fn call<R>(&mut self, f: impl FnOnce(&mut Menu) -> R) -> R {
        self.guard.begin();
        let result = f(self);
        self.guard.end();
        result
    }

    /// Whether the movie's scripts were stopped ([`Menu::stopped`]): the
    /// movie may be broken from then on.
    pub fn overran(&self) -> bool {
        self.stopped().is_some()
    }

    /// Why the movie's scripts were stopped, if they were.
    pub fn stopped(&self) -> Option<ScriptStop> {
        self.guard.stop.get()
    }

    /// The most one call took so far.
    pub fn script_peaks(&self) -> ScriptPeaks {
        self.guard.peaks.get()
    }

    /// Runs the movie for `dt` and finishes pending loads (font imports).
    pub fn advance(&mut self, dt: Duration) {
        self.run_loads();
        self.run(|p| p.tick(FloatDuration::from_std(dt)));
        self.run_loads();
    }

    /// Finishes pending loads, which run their scripts as they finish
    /// (`MovieClipLoader.onLoadInit`, `LoadVars.onData`, `XML.onLoad`).
    /// The game did not call them, so they are a call of their own: the
    /// budget is whole and the heap is measured from its start.
    fn run_loads(&mut self) {
        self.call(|m| m.pool.run_until_stalled());
    }

    /// Draws the current frame through the renderer, when anything
    /// changed since the last draw (the texture keeps the last one).
    pub fn render(&mut self) {
        let mut p = self.player();
        if p.needs_render() {
            p.render();
        }
    }

    /// Draws the current frame through the renderer now, changed or not
    /// (a frame drawn into a texture the game reads back).
    pub fn render_now(&mut self) {
        let mut p = self.player();
        if let Some(u) = unchanged(&mut p) {
            u.forget();
        }
        p.render();
    }

    /// The pictures a [`crate::skipping_unchanged`] renderer drew; `None`
    /// with another renderer.
    pub fn pictures_drawn(&mut self) -> Option<u64> {
        unchanged(&mut self.player()).map(|u| u.drawn())
    }

    /// Takes the mouse off the movie, for one the game never gives it to:
    /// else each step looks for what is under where it last was.
    pub fn mouse_leaves(&mut self) {
        self.player().set_mouse_in_stage(false);
    }

    /// Whether the movie looks for what is under the mouse.
    pub fn mouse_in_stage(&mut self) -> bool {
        self.player().mouse_in_stage()
    }

    /// Resizes the viewport (window pixels).
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        // A movie in `noScale` hears `Stage.onResize` here.
        self.call(|m| {
            m.player().set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor: 1.0,
            })
        });
        self.update_stage_rects();
    }

    /// Calls the AS2 function at `path` (`_root.A.B.Method`) with `args`,
    /// as Scaleform's `Invoke` does. `Value::Undefined` when it is missing.
    pub fn invoke(&mut self, path: &str, args: &[Value]) -> Value {
        let (object, method) = path.rsplit_once('.').unwrap_or(("_root", path));
        let mut args = Value::List(args.to_vec());
        one_newline(&mut args);
        self.run(|p| {
            p.call_internal_interface(
                bridge::INVOKE,
                [
                    Value::String(object.to_string()),
                    Value::String(method.to_string()),
                    args,
                ],
            )
        })
    }

    /// The value at `path` (`_root.A.b`).
    pub fn get(&mut self, path: &str) -> Value {
        self.run(|p| p.call_internal_interface(bridge::GET, [Value::String(path.to_string())]))
    }

    /// Sets the variable at `path` (`_root.A.b`).
    pub fn set(&mut self, path: &str, mut value: Value) {
        one_newline(&mut value);
        let (object, member) = path.rsplit_once('.').unwrap_or(("_root", path));
        self.run(|p| {
            p.call_internal_interface(
                bridge::SET,
                [
                    Value::String(object.to_string()),
                    Value::String(member.to_string()),
                    value,
                ],
            )
        });
    }

    /// Scaleform's `textAutoSize = "shrink"` for the text field at `path`,
    /// once its text is set: the font gets smaller until the text fits
    /// the field's width. A Flash player keeps the property as a plain
    /// member and does nothing with it, so the host calls this after
    /// filling such a field. Fields without the property, or whose text
    /// has more than one font size, are left as they are. Only the size
    /// changes (colours on parts of the text stay). A movie's next text
    /// keeps the shrunk size, so the field's own size is put back before a
    /// new text is measured. Returns the new size when it shrank.
    pub fn fit_text(&mut self, path: &str) -> Option<f64> {
        if !matches!(self.get(&format!("{path}.textAutoSize")), Value::String(s) if s == "shrink") {
            return None;
        }
        let number = |v: Value| match v {
            Value::Number(n) if n.is_finite() => Some(n),
            _ => None,
        };
        let size = |m: &mut Menu| {
            number(m.run(|p| {
                p.call_internal_interface(bridge::FONT_SIZE, [Value::String(path.to_string())])
            }))
        };
        let set_size = |m: &mut Menu, size: f64| {
            m.run(|p| {
                p.call_internal_interface(
                    bridge::SET_FONT_SIZE,
                    [Value::String(path.to_string()), Value::Number(size)],
                )
            });
        };
        let text = self.get(&format!("{path}.text"));
        if self.fitted.get(path).is_some_and(|f| f.text != text)
            && let Some(f) = self.fitted.remove(path)
            // Another size than the one left there is the movie's own.
            && size(self) == Some(f.size)
        {
            set_size(self, f.own);
        }
        // textWidth is in the field's own space, _width in its parent's.
        let scale = number(self.get(&format!("{path}._xscale")))
            .filter(|s| *s > 0.0)
            .unwrap_or(100.0)
            / 100.0;
        // The text sits inside a 2-pixel gutter on each side.
        let room = number(self.get(&format!("{path}._width")))? / scale - 4.0;
        let text_width = |m: &mut Menu| number(m.get(&format!("{path}.textWidth")));
        let mut width = text_width(self)?;
        if width <= room || room <= 0.0 {
            return None;
        }
        let mut font = size(self)?;
        let original = font;
        while width > room && font > MIN_FIT_SIZE {
            // Text width goes about with the size; glyph hinting can
            // leave it a little over, hence the steps after the first.
            let next = (font * room / width)
                .floor()
                .min(font - 1.0)
                .max(MIN_FIT_SIZE);
            set_size(self, next);
            font = next;
            width = text_width(self)?;
        }
        if font == original {
            return None;
        }
        let own = self
            .fitted
            .get(path)
            .filter(|f| f.size == original)
            .map_or(original, |f| f.own);
        let fit = Fitted {
            text,
            own,
            size: font,
        };
        self.fitted.insert(path.to_string(), fit);
        Some(font)
    }

    /// Calls a function the movie registered with `GameDelegate.addCallBack`
    /// (`gfx.io.GameDelegate` routes the game's `call` to it).
    pub fn delegate(&mut self, name: &str, args: &[Value]) -> Value {
        let mut all = vec![Value::String(name.to_string())];
        all.extend_from_slice(args);
        all.iter_mut().for_each(one_newline);
        self.run(|p| p.call_internal_interface("call", all))
    }

    /// The movie's calls to the game since the last take.
    pub fn take_calls(&mut self) -> Vec<UiCall> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }

    /// `trace` output and warnings since the last take.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    pub fn key(&mut self, key: UiKey, down: bool) {
        // The keys that move or cut in a text field in focus go to it as
        // text controls, as a desktop player sends them (none is in focus
        // outside a text entry: they do nothing).
        let control = match key {
            UiKey::Backspace => Some(TextControlCode::Backspace),
            UiKey::Delete => Some(TextControlCode::Delete),
            UiKey::Left => Some(TextControlCode::MoveLeft),
            UiKey::Right => Some(TextControlCode::MoveRight),
            _ => None,
        };
        let key = key.descriptor();
        let event = if down {
            PlayerEvent::KeyDown { key }
        } else {
            PlayerEvent::KeyUp { key }
        };
        self.run(|p| p.handle_event(event));
        if let (true, Some(code)) = (down, control) {
            self.run(|p| p.handle_event(PlayerEvent::TextControl { code }));
        }
    }

    /// A typed character, for the text field in focus (a key's letter as
    /// the keyboard layout gives it, not [`UiKey`]).
    pub fn text_input(&mut self, c: char) {
        if !c.is_control() {
            self.run(|p| p.handle_event(PlayerEvent::TextInput { codepoint: c }));
        }
    }

    /// Whether the movie still holds the mouse button down.
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    pub fn mouse(&mut self, m: UiMouse) {
        match m {
            UiMouse::Down { .. } => self.held = true,
            UiMouse::Up { .. } => self.held = false,
            UiMouse::Move { .. } | UiMouse::Wheel { .. } => {}
        }
        let event = match m {
            UiMouse::Move { x, y } => PlayerEvent::MouseMove { x, y },
            UiMouse::Down { x, y } => PlayerEvent::MouseDown {
                x,
                y,
                button: MouseButton::Left,
                index: None,
            },
            UiMouse::Up { x, y } => PlayerEvent::MouseUp {
                x,
                y,
                button: MouseButton::Left,
            },
            UiMouse::Wheel { lines } => PlayerEvent::MouseWheel {
                delta: MouseWheelDelta::Lines(lines),
            },
        };
        self.run(|p| p.handle_event(event));
    }
}

/// The part of a `movie`-sized stage a `view`-sized window shows, as
/// `(x, y, width, height)` in stage units, for a Flash `Stage.scaleMode`
/// (centered, as the menus align).
pub fn visible_rect(mode: &str, movie: (f64, f64), view: (u32, u32)) -> (f64, f64, f64, f64) {
    let (w, h) = movie;
    let (vw, vh) = (f64::from(view.0.max(1)), f64::from(view.1.max(1)));
    let scale = match mode.to_ascii_lowercase().as_str() {
        "exactfit" => return (0.0, 0.0, w, h),
        "noborder" => (vw / w).max(vh / h),
        "noscale" => 1.0,
        _ => (vw / w).min(vh / h), // showAll, the default
    };
    let (sw, sh) = (vw / scale, vh / scale);
    ((w - sw) / 2.0, (h - sh) / 2.0, sw, sh)
}

fn unchanged(p: &mut Player) -> Option<&mut Unchanged> {
    let renderer: &mut dyn std::any::Any = p.renderer_mut();
    renderer.downcast_mut()
}

fn lock(p: &Arc<Mutex<Player>>) -> MutexGuard<'_, Player> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Asm, GET_MEMBER, SET_MEMBER};
    use crate::patch::{TAG_DO_ACTION, build_movie, tag};

    #[test]
    fn a_line_end_reaches_a_movie_as_one_break() {
        let mut m = synthetic(&Asm::default());
        m.set("_root.x", Value::String("a\r\n\r\nb\nc\r".into()));
        assert_eq!(m.get("_root.x"), Value::String("a\n\nb\nc\r".into()));
        // Inside the lists and objects of a call too.
        let entry = [("text".to_owned(), Value::String("d\r\ne".into()))];
        m.set(
            "_root.list",
            Value::List(vec![Value::Object(entry.into_iter().collect())]),
        );
        assert_eq!(m.get("_root.list.0.text"), Value::String("d\ne".into()));
    }

    /// A 640×480 movie whose frame 1 runs `code` (AVM1, end flag added),
    /// loaded headless as `interface/test.swf`.
    fn synthetic(code: &Asm) -> Menu {
        let mut action = code.0.clone();
        action.push(0);
        let movie = build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &action)]);
        let assets = UiAssets::new(move |p| (p == "interface/test.swf").then(|| movie.clone()));
        let renderer = ruffle_render::backend::null::NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        Menu::load(assets, "interface/test.swf", Box::new(renderer), (640, 480)).expect("load")
    }

    #[test]
    fn the_bridge_runs_in_a_synthetic_movie() {
        let mut m = synthetic(&Asm::default());
        m.set("_root.probe", Value::Number(42.0));
        assert_eq!(m.get("_root.probe"), Value::Number(42.0));
        assert_eq!(
            m.invoke("Math.max", &[Value::Number(3.0), Value::Number(7.0)]),
            Value::Number(7.0)
        );
        assert_eq!(m.get("_root.nothing"), Value::Undefined);
        assert!(!m.overran());
    }

    #[test]
    fn frame_one_already_sees_the_scaleform_globals() {
        // _root.sawGfx = _global.gfxExtensions;
        // _root.sawWidth = Stage.visibleRect.width;
        let mut code = Asm::default();
        code.var("_root")
            .push_str("sawGfx")
            .var("_global")
            .push_str("gfxExtensions")
            .op(GET_MEMBER)
            .op(SET_MEMBER);
        code.var("_root")
            .push_str("sawWidth")
            .var("Stage")
            .push_str("visibleRect")
            .op(GET_MEMBER)
            .push_str("width")
            .op(GET_MEMBER)
            .op(SET_MEMBER);
        let mut m = synthetic(&code);
        assert_eq!(m.get("_root.sawGfx"), Value::Bool(true));
        assert_eq!(m.get("_root.sawWidth"), Value::Number(640.0));
    }

    #[test]
    fn text_a_script_sets_is_translated_unless_the_field_says_not() {
        // _root.createTextField("t", 1, 0, 0, 200, 20); and "u" at depth 2.
        let mut code = Asm::default();
        for (name, depth) in [("t", 1), ("u", 2)] {
            code.push_int(20)
                .push_int(200)
                .push_int(0)
                .push_int(0)
                .push_int(depth)
                .push_str(name)
                .push_int(6)
                .var("_root")
                .push_str("createTextField")
                .op(0x52)
                .op(0x17);
        }
        // _root.u.noTranslate = true;
        code.var("_root")
            .push_str("u")
            .op(GET_MEMBER)
            .push_str("noTranslate")
            .push_bool(true)
            .op(SET_MEMBER);
        let movie = {
            let mut action = code.0.clone();
            action.push(0);
            build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &action)])
        };
        let assets = UiAssets::new(move |p| (p == "interface/test.swf").then(|| movie.clone()));
        let mut t = Translations::default();
        t.insert("$Gold", "Septims");
        t.insert("$Pay{}", "Pay {} gold");
        assert!(assets.set_translations(t));
        let renderer = ruffle_render::backend::null::NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        let mut m =
            Menu::load(assets, "interface/test.swf", Box::new(renderer), (640, 480)).expect("load");
        m.set("_root.t.text", Value::String("$Gold".into()));
        assert_eq!(m.get("_root.t.text"), Value::String("Septims".into()));
        m.set("_root.t.text", Value::String("$Pay{12}".into()));
        assert_eq!(m.get("_root.t.text"), Value::String("Pay 12 gold".into()));
        m.set("_root.t.text", Value::String("$Unknown".into()));
        assert_eq!(m.get("_root.t.text"), Value::String("$Unknown".into()));
        m.set("_root.t.text", Value::Number(5.0));
        assert_eq!(m.get("_root.t.text"), Value::String("5".into()));
        m.set("_root.t.htmlText", Value::String("$Gold".into()));
        assert_eq!(m.get("_root.t.text"), Value::String("Septims".into()));
        m.set("_root.u.text", Value::String("$Gold".into()));
        assert_eq!(m.get("_root.u.text"), Value::String("$Gold".into()));
        // The field keeps its own prototype.
        assert_eq!(m.get("_root.t.__proto__"), m.get("TextField.prototype"));
        // The translation is answered, not passed to the game.
        assert!(m.take_calls().is_empty());
        assert!(!m.overran());
    }

    /// `movie` loaded headless as a mod's menu, under `budget`.
    fn budgeted(movie: Vec<u8>, budget: ScriptBudget) -> Result<Menu, UiError> {
        budgeted_with(movie, budget, None)
    }

    /// [`budgeted`], with `file` (path, bytes) in the menu's assets.
    fn budgeted_with(
        movie: Vec<u8>,
        budget: ScriptBudget,
        file: Option<(&'static str, Vec<u8>)>,
    ) -> Result<Menu, UiError> {
        let assets = UiAssets::new(move |p| match &file {
            Some((path, bytes)) if p == *path => Some(bytes.clone()),
            _ => None,
        });
        let renderer = ruffle_render::backend::null::NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        Menu::with_budget(
            assets,
            "interface/test.swf",
            &movie,
            Box::new(renderer),
            (640, 480),
            budget,
        )
    }

    const BUDGET: ScriptBudget = ScriptBudget {
        actions: 100_000,
        heap: 32 << 20,
        time: SCRIPT_TIME,
    };

    /// Runs `script` from `_root.InitExtensions` (as a menu's set-up),
    /// then a few frames; why it stopped, the heap's peak growth over
    /// that and the time it took.
    fn run_away(script: &Asm) -> (Option<ScriptStop>, i64, Duration) {
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "InitExtensions", script);
        let mut m = budgeted(crate::runaway::movie(&code), BUDGET).expect("load");
        assert_eq!(m.stopped(), None, "an idle movie is not stopped");
        let t = cpu_time::ThreadTime::now();
        heap::reset_peak();
        let base = heap::thread_net().expect("CountingAlloc in tests");
        m.invoke("_root.InitExtensions", &[]);
        for _ in 0..3 {
            m.advance(Duration::from_millis(16));
        }
        let peak = heap::thread_peak().unwrap() - base;
        (m.stopped(), peak, t.elapsed())
    }

    #[test]
    fn a_script_that_never_ends_is_stopped_by_its_action_budget() {
        let (stop, _, took) = run_away(&crate::runaway::spin());
        eprintln!("{} actions in {took:?}", BUDGET.actions);
        assert_eq!(stop, Some(ScriptStop::Actions(BUDGET.actions)));
        assert!(took < Duration::from_secs(20), "{took:?}");
    }

    #[test]
    fn a_script_that_hoards_memory_is_stopped_at_its_heap_cap() {
        let (stop, peak, took) = run_away(&crate::runaway::hoard());
        assert!(matches!(stop, Some(ScriptStop::Heap(_))), "{stop:?}");
        // Stopped within an action of the cap (30 KB an iteration).
        let cap = BUDGET.heap as i64;
        assert!(peak < cap + (4 << 20), "peak {} MiB", peak >> 20);
        assert!(took < Duration::from_secs(20), "{took:?}");
    }

    #[test]
    fn a_script_that_doubles_a_string_is_stopped_near_its_heap_cap() {
        let (stop, peak, _) = run_away(&crate::runaway::double());
        let Some(ScriptStop::Heap(grown)) = stop else {
            panic!("{stop:?}");
        };
        // The action that crossed the cap at most doubled what was there.
        let cap = BUDGET.heap as i64;
        assert!(grown > cap && grown < 3 * cap, "{} MiB", grown >> 20);
        assert!(peak < 3 * cap + (4 << 20), "peak {} MiB", peak >> 20);
    }

    #[test]
    fn a_stopped_movie_runs_no_more_scripts() {
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "InitExtensions", &crate::runaway::spin());
        let mut m = budgeted(crate::runaway::movie(&code), BUDGET).expect("load");
        m.invoke("_root.InitExtensions", &[]);
        assert!(m.overran());
        // Even the bridge's own calls are refused from then on.
        m.set("_root.probe", Value::Number(1.0));
        assert_ne!(m.get("_root.probe"), Value::Number(1.0));
    }

    #[test]
    fn honest_work_within_the_budget_is_not_stopped_however_long_it_runs() {
        // 2 000 strings a frame, collected between frames.
        let mut m = budgeted(
            crate::runaway::interval_movie(&crate::runaway::honest(2_000)),
            BUDGET,
        )
        .expect("load");
        for _ in 0..200 {
            m.advance(Duration::from_millis(16));
        }
        assert_eq!(m.stopped(), None);
        let peaks = m.script_peaks();
        assert!(
            peaks.actions > 10_000 && peaks.actions < BUDGET.actions,
            "{peaks:?}"
        );
        assert!(peaks.heap < (8 << 20), "{peaks:?}");
    }

    const CALL_METHOD: u8 = 0x52;
    const NEW_OBJECT: u8 = 0x40;

    /// A mod's menu with `_root.startLoad = function () { … }`, which
    /// loads `interface/data.txt` through a `LoadVars` whose `onData`
    /// runs `on_data` (the text in `s`): the callback runs when the load
    /// finishes, in [`Menu::advance`], outside any call of the game's.
    fn loading_menu(on_data: &Asm) -> Menu {
        // _root.lv = new LoadVars();
        let mut code = Asm::default();
        code.var("_root")
            .push_str("lv")
            .push_int(0)
            .push_str("LoadVars")
            .op(NEW_OBJECT)
            .op(SET_MEMBER);
        // _root.lv.onData = function (s) { on_data };
        code.var("_root")
            .push_str("lv")
            .op(GET_MEMBER)
            .push_str("onData")
            .function(&["s"], &on_data.0)
            .op(SET_MEMBER);
        // _root.startLoad = function () { _root.lv.load("data.txt"); };
        let mut start = Asm::default();
        start
            .push_str("data.txt")
            .push_int(1)
            .var("_root")
            .push_str("lv")
            .op(GET_MEMBER)
            .push_str("load")
            .op(CALL_METHOD)
            .op(crate::runaway::POP);
        crate::runaway::define(&mut code, "startLoad", &start);
        budgeted_with(
            crate::runaway::movie(&code),
            BUDGET,
            Some(("interface/data.txt", b"a=1".to_vec())),
        )
        .expect("load")
    }

    /// Holds `bytes` on the test's thread, as the game's main thread holds
    /// what it loads between two calls into a menu.
    fn hold(bytes: usize) -> Vec<u8> {
        std::hint::black_box(vec![1u8; bytes])
    }

    #[test]
    fn a_load_callback_is_not_charged_for_what_the_game_allocated_since_the_last_call() {
        // _root.got = s;
        let mut on_data = Asm::default();
        on_data.var("_root").push_str("got").var("s").op(SET_MEMBER);
        let mut m = loading_menu(&on_data);
        m.invoke("_root.startLoad", &[]);
        let held = hold(2 * BUDGET.heap as usize);
        for _ in 0..3 {
            m.advance(Duration::from_millis(16));
        }
        drop(held);
        assert_eq!(m.stopped(), None);
        assert_eq!(m.get("_root.got"), Value::String("a=1".into()));
    }

    #[test]
    fn a_load_callback_gets_no_headroom_from_what_the_game_freed_since_the_last_call() {
        let held = hold(2 * BUDGET.heap as usize);
        let mut m = loading_menu(&crate::runaway::hoard());
        m.invoke("_root.startLoad", &[]);
        drop(held);
        heap::reset_peak();
        let base = heap::thread_net().expect("CountingAlloc in tests");
        for _ in 0..3 {
            m.advance(Duration::from_millis(16));
        }
        assert!(
            matches!(m.stopped(), Some(ScriptStop::Heap(_))),
            "{:?}",
            m.stopped()
        );
        let peak = heap::thread_peak().unwrap() - base;
        let cap = BUDGET.heap as i64;
        assert!(peak < cap + (4 << 20), "peak {} MiB", peak >> 20);
    }

    #[test]
    fn stage_on_resize_is_not_charged_for_what_the_game_allocated_since_the_last_call() {
        // Stage.scaleMode = "noScale"; (only then does the stage resize)
        // Stage.addListener({onResize: function () { _root.resized = true; }});
        let mut on_resize = Asm::default();
        on_resize
            .var("_root")
            .push_str("resized")
            .push_bool(true)
            .op(SET_MEMBER);
        let mut code = Asm::default();
        code.var("Stage")
            .push_str("scaleMode")
            .push_str("noScale")
            .op(SET_MEMBER);
        code.push_str("onResize")
            .function(&[], &on_resize.0)
            .push_int(1)
            .op(crate::runaway::INIT_OBJECT)
            .push_int(1)
            .var("Stage")
            .push_str("addListener")
            .op(CALL_METHOD)
            .op(crate::runaway::POP);
        let mut m = budgeted(crate::runaway::movie(&code), BUDGET).expect("load");
        m.invoke("Math.max", &[]);
        let held = hold(2 * BUDGET.heap as usize);
        m.resize(800, 600);
        drop(held);
        assert_eq!(m.stopped(), None);
        assert_eq!(m.get("_root.resized"), Value::Bool(true));
    }

    #[test]
    fn a_menu_loaded_plain_runs_under_the_base_games_budget() {
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "InitExtensions", &crate::runaway::spin());
        let mut m = synthetic(&code);
        let t = Instant::now();
        m.invoke("_root.InitExtensions", &[]);
        eprintln!(
            "{} actions in {:?}",
            ScriptBudget::GAME.actions,
            t.elapsed()
        );
        assert_eq!(
            m.stopped(),
            Some(ScriptStop::Actions(ScriptBudget::GAME.actions))
        );
    }

    #[test]
    fn a_call_is_not_stopped_for_the_time_it_takes_only_past_the_backstop() {
        let guard = Guard::new(BUDGET);
        guard.begin();
        // A slow or busy machine: well past the old 50 ms.
        guard.started.set(Instant::now() - SCRIPT_TIME / 2);
        for _ in 0..4 * ACTIONS_PER_CLOCK_READ {
            assert!(!guard.refuse());
        }
        guard.started.set(Instant::now() - SCRIPT_TIME);
        assert!((0..ACTIONS_PER_CLOCK_READ).any(|_| guard.refuse()));
        assert!(matches!(guard.stop.get(), Some(ScriptStop::Time(_))));
    }

    #[test]
    fn a_call_of_few_slow_actions_is_stopped_when_it_returns() {
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "Build", &crate::runaway::long_string());
        crate::runaway::define(&mut code, "Scan", &crate::runaway::scan(50));
        let budget = ScriptBudget {
            time: Duration::from_millis(100),
            ..BUDGET
        };
        let mut m = budgeted(crate::runaway::movie(&code), budget).expect("load");
        m.invoke("_root.Build", &[]);
        assert_eq!(m.stopped(), None);
        m.invoke("_root.Scan", &[]);
        assert!(
            matches!(m.stopped(), Some(ScriptStop::Time(_))),
            "{:?}",
            m.stopped()
        );
        assert!(m.script_peaks().actions < ACTIONS_PER_CLOCK_READ);
    }

    #[test]
    fn visible_rect_follows_the_scale_mode() {
        let movie = (1280.0, 720.0);
        assert_eq!(
            visible_rect("showAll", movie, (1280, 720)),
            (0.0, 0.0, 1280.0, 720.0)
        );
        // A wider window shows more stage left and right.
        let (x, y, w, h) = visible_rect("showAll", movie, (2560, 1080));
        assert!((x + 213.333).abs() < 1e-3 && (w - 1706.667).abs() < 1e-3);
        assert_eq!((y, h), (0.0, 720.0));
        // No border crops top and bottom instead.
        let (x, y, w, h) = visible_rect("noBorder", movie, (2560, 1080));
        assert_eq!((x, w), (0.0, 1280.0));
        assert!(y > 0.0 && (h - 540.0).abs() < 1e-9);
        assert_eq!(
            visible_rect("exactFit", movie, (100, 100)),
            (0.0, 0.0, 1280.0, 720.0)
        );
    }

    #[test]
    fn percent_escapes_decode_without_slicing_into_characters() {
        assert_eq!(percent_decode("a%20b%41"), "a bA");
        assert_eq!(percent_decode("caf%C3%A9"), "café");
        assert_eq!(percent_decode("%é%"), "%é%");
        assert_eq!(percent_decode("%4"), "%4");
    }

    #[test]
    fn urls_map_to_vfs_paths() {
        assert_eq!(
            url_to_path("file:///interface/GFXFontLib.swf"),
            "interface/gfxfontlib.swf"
        );
        assert_eq!(
            url_to_path("file:///interface/inventory%20components/itemcard.swf?x=1"),
            "interface/inventory components/itemcard.swf"
        );
        // Relative, as a movie's loadMovie gives it (mods use `\`).
        assert_eq!(
            url_to_path("skyhud\\CompassMarkerArt.swf"),
            "interface/skyhud/compassmarkerart.swf"
        );
        assert_eq!(url_to_path("/interface/a.swf"), "interface/a.swf");
        assert_eq!(url_to_path("Interface\\a.swf"), "interface/a.swf");
    }
}
