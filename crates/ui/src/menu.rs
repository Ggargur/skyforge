//! One running menu movie: a Ruffle player with the bridge, the VFS and
//! the font library wired in.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::executor::{LocalPool, LocalSpawner};
use futures::task::LocalSpawnExt;
use ruffle_core::backend::log::LogBackend;
use ruffle_core::backend::navigator::{
    ErrorResponse, NavigationMethod, NavigatorBackend, OwnedFuture, Request, SuccessResponse,
};
use ruffle_core::config::Letterbox;
use ruffle_core::context::UpdateContext;
use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, MouseButton, NamedKey, PhysicalKey,
};
use ruffle_core::external::{ExternalInterfaceProvider, FsCommandProvider};
use ruffle_core::indexmap::IndexMap;
use ruffle_core::loader::Error as LoadError;
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{FloatDuration, Player, PlayerBuilder, PlayerEvent, ViewportDimensions};
use ruffle_render::backend::RenderBackend;
use ruffle_render::quality::StageQuality;

pub use ruffle_core::external::Value;

use crate::assets::UiAssets;
use crate::patch::SwfFile;
use crate::{UiError, bridge};

/// Where movies are served from: `file:///interface/<name>.swf`.
const BASE_URL: &str = "file:///interface/";

/// The safe-zone inset from the screen edges, in stage units (the x and
/// y of Scaleform's `Stage.safeRect`). The original reads its own from
/// settings; this keeps the HUD off the very edge.
const SAFE_INSET: (f64, f64) = (24.0, 18.0);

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
    Move { x: f64, y: f64 },
    Down { x: f64, y: f64 },
    Up { x: f64, y: f64 },
}

type Shared<T> = Rc<RefCell<T>>;

struct Calls(Shared<Vec<UiCall>>);

impl ExternalInterfaceProvider for Calls {
    fn call_method(&self, _: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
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

/// Serves `interface/…` from the game's files; `gfxfontlib.swf` is the
/// [`crate::FontLibrary`] built from `fontconfig.txt`.
struct Navigator {
    assets: Arc<UiAssets>,
    spawner: LocalSpawner,
    /// What the movie imports from `gfxfontlib.swf`.
    fonts: Vec<String>,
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

/// `file:///interface/x.swf` (any case, `\` or `/`) → `interface/x.swf`.
pub fn url_to_path(url: &str) -> String {
    let path = url.strip_prefix("file://").unwrap_or(url);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(path);
    decoded
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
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
        let body = if path.rsplit('/').next() == Some("gfxfontlib.swf") {
            Some(self.assets.font_library().subset(&self.fonts))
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
        let mut swf = SwfFile::parse(&bytes)?;
        let fonts: Vec<String> = swf
            .imports()?
            .into_iter()
            .filter(|(url, _)| url.to_ascii_lowercase().ends_with("gfxfontlib.swf"))
            .flat_map(|(_, names)| names)
            .collect();
        swf.insert_in_first_frame(&bridge::do_action_tag())?;
        let file = path.rsplit('/').next().unwrap_or(path);
        let movie =
            SwfMovieData::from_data(&swf.to_bytes(), format!("{BASE_URL}{file}"), None, None)
                .map_err(|e| UiError::Swf(e.to_string()))?;
        let pool = LocalPool::new();
        let calls: Shared<Vec<UiCall>> = Rc::default();
        let log: Shared<Vec<String>> = Rc::default();
        let navigator = Navigator {
            assets: Arc::clone(&assets),
            spawner: pool.spawner(),
            fonts,
        };
        let player = PlayerBuilder::new()
            .with_boxed_renderer(renderer)
            .with_navigator(navigator)
            .with_log(Log(Rc::clone(&log)))
            .with_external_interface(Box::new(Calls(Rc::clone(&calls))))
            .with_fs_commands(Box::new(Calls(Rc::clone(&calls))))
            .with_letterbox(Letterbox::Off)
            .with_quality(StageQuality::High)
            .with_viewport_dimensions(size.0, size.1, 1.0)
            .with_autoplay(true)
            .with_max_execution_duration(Duration::from_secs(5))
            .with_movie(movie)
            .build();
        lock(&player).set_window_mode("transparent");
        let mut menu = Menu {
            name: file.trim_end_matches(".swf").to_string(),
            player,
            pool,
            calls,
            log,
            size,
            visible: (0.0, 0.0, f64::from(size.0), f64::from(size.1)),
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
        // Imported fonts land a frame or two after their load finishes;
        // text measured before that (message box sizes) would be wrong.
        for _ in 0..3 {
            menu.advance(frame);
        }
        menu.set("_global.gfxExtensions", Value::Bool(true));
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
                [
                    ("x".to_string(), Value::Number(x)),
                    ("y".to_string(), Value::Number(y)),
                    ("width".to_string(), Value::Number(width)),
                    ("height".to_string(), Value::Number(height)),
                ]
                .into_iter()
                .collect(),
            )
        };
        self.set("Stage.visibleRect", rect(x, y, vw, vh));
        self.set("Stage.safeRect", rect(SAFE_INSET.0, SAFE_INSET.1, 0.0, 0.0));
    }

    /// Window position of the centre of the clip at `path` (its bounds
    /// in `_root` space, mapped through the visible rectangle).
    pub fn clip_center(&mut self, path: &str) -> Option<(f64, f64)> {
        let Value::Object(b) = self
            .player()
            .call_internal_interface(bridge::BOUNDS, [Value::String(path.to_string())])
        else {
            return None;
        };
        let get = |k: &str| match b.get(k) {
            Some(Value::Number(n)) if n.is_finite() => Some(*n),
            _ => None,
        };
        let x = (get("xMin")? + get("xMax")?) / 2.0;
        let y = (get("yMin")? + get("yMax")?) / 2.0;
        let (vx, vy, vw, vh) = self.visible;
        Some((
            (x - vx) * f64::from(self.size.0) / vw,
            (y - vy) * f64::from(self.size.1) / vh,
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

    /// `hudmenu`, `messagebox`, …
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    fn player(&self) -> MutexGuard<'_, Player> {
        lock(&self.player)
    }

    /// Runs the movie for `dt` and finishes pending loads (font imports).
    pub fn advance(&mut self, dt: Duration) {
        self.pool.run_until_stalled();
        self.player().tick(FloatDuration::from_std(dt));
        self.pool.run_until_stalled();
    }

    /// Draws the current frame through the renderer, when anything
    /// changed since the last draw (the texture keeps the last one).
    pub fn render(&mut self) {
        let mut p = self.player();
        if p.needs_render() {
            p.render();
        }
    }

    /// Resizes the viewport (window pixels).
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        self.player().set_viewport_dimensions(ViewportDimensions {
            width,
            height,
            scale_factor: 1.0,
        });
        self.update_stage_rects();
    }

    /// Calls the AS2 function at `path` (`_root.A.B.Method`) with `args`,
    /// as Scaleform's `Invoke` does. `Value::Undefined` when it is missing.
    pub fn invoke(&mut self, path: &str, args: &[Value]) -> Value {
        let (object, method) = path.rsplit_once('.').unwrap_or(("_root", path));
        self.player().call_internal_interface(
            bridge::INVOKE,
            [
                Value::String(object.to_string()),
                Value::String(method.to_string()),
                Value::List(args.to_vec()),
            ],
        )
    }

    /// The value at `path` (`_root.A.b`).
    pub fn get(&mut self, path: &str) -> Value {
        self.player()
            .call_internal_interface(bridge::GET, [Value::String(path.to_string())])
    }

    /// Sets the variable at `path` (`_root.A.b`).
    pub fn set(&mut self, path: &str, value: Value) {
        let (object, member) = path.rsplit_once('.').unwrap_or(("_root", path));
        self.player().call_internal_interface(
            bridge::SET,
            [
                Value::String(object.to_string()),
                Value::String(member.to_string()),
                value,
            ],
        );
    }

    /// Calls a function the movie registered with `GameDelegate.addCallBack`
    /// (`gfx.io.GameDelegate` routes the game's `call` to it).
    pub fn delegate(&mut self, name: &str, args: &[Value]) -> Value {
        let mut all = vec![Value::String(name.to_string())];
        all.extend_from_slice(args);
        self.player().call_internal_interface("call", all)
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
        let key = key.descriptor();
        let event = if down {
            PlayerEvent::KeyDown { key }
        } else {
            PlayerEvent::KeyUp { key }
        };
        self.player().handle_event(event);
    }

    pub fn mouse(&mut self, m: UiMouse) {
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
        };
        self.player().handle_event(event);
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

fn lock(p: &Arc<Mutex<Player>>) -> MutexGuard<'_, Player> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn urls_map_to_vfs_paths() {
        assert_eq!(
            url_to_path("file:///interface/GFXFontLib.swf"),
            "interface/gfxfontlib.swf"
        );
        assert_eq!(
            url_to_path("file:///interface/inventory%20components/itemcard.swf?x=1"),
            "interface/inventory components/itemcard.swf"
        );
    }
}
