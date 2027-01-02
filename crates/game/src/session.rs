//! The running game, without the window or the GPU.
//!
//! A [`Session`] owns the frame order and every game-state system: the
//! runtime and its scripts, the world, physics, live AI, audio, the menus,
//! travel, doors, the sky and weather state, and saves. It exists from the
//! moment a world, a VFS and a script host are ready (a new game or a
//! loaded save, see [`Session::interior`] and [`Session::exterior`]).
//! Systems that arrive later or that a flag turns off (the scripts, the
//! AI, audio, the menus, the names, the sky) are optional inside it.
//!
//! The viewer binary keeps the window, the GPU, the `Scene` and drawing.
//! It lends the scene to the session each frame as a [`SceneSink`], with
//! the renderer as a [`RenderSink`], and draws what [`Session::step`]
//! returns as a [`FrameView`]. A test drives the same step with a
//! [`RecordingScene`](crate::sink::RecordingScene) and the audio fake
//! ([`crate::audio::fake::FakeAudio`]).
//!
//! # Frame order
//!
//! [`Session::step`] runs, in this order: the input; the workers' finished
//! results (names, skies); the player moves; travel; LOD; scripts; the
//! scripts' messages; dialogue; items; progression; lockpicking; crafting;
//! books; the AI and the player's turn; the player's body; the reload
//! after a death; audio; the load door asked for; saves; then the menus,
//! the sky and weather, and the frame's [`FrameView`]. What one system
//! asks of another for the next frame (the AI's `talk` request, read by
//! dialogue the frame after) keeps that delay.
//!
//! Nothing here waits on IO: every read, decode and write goes to a worker
//! and its result is taken on a later frame.

mod ai;
mod audio;
mod bodies;
mod books;
mod carts;
mod console;
mod console_acts;
mod console_ai;
mod console_camera;
mod console_player;
mod console_report;
pub(crate) mod console_screen;
mod controls;
mod crafting;
mod disarm;
mod fast_travel;
mod favor;
mod furniture;
mod greeting;
mod heads;
mod in_play;
mod input;
mod items;
mod jail;
mod journal;
mod killcam;
mod loading;
mod local_map;
mod markers;
pub mod new_game;
mod questions;
mod race_menu;
mod recording;
mod replaying;
mod rides;
mod saving;
mod scene_host;
mod screen_blood;
mod scripting;
mod settings;
mod setup;
mod sky;
mod sleeping;
mod talk;
mod torch;
mod traps;
pub use talk::TALK_RANGE;
mod travelling;
pub(crate) mod ui;
mod water;
mod world_blows;
mod world_map;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_render::{FlyCamera, LightSelector, Lighting, MoveInput, PointLight};
use sky_runtime::Runtime;
use sky_ui::{UiLayer, UiOptions};
use sky_vfs::Vfs;
use sky_world::World;

use crate::adapt::EYE_HEIGHT;
use crate::audio::{AudioOut, GameAudio};
use crate::boot::GameLog;
use crate::combat::Difficulty;
use crate::combat::player_turn::PlayerTurn;
use crate::controls::{ControlMap, ControlSettings};
use crate::exterior::{ExteriorSetup, ExteriorStream};
use crate::frame_parts::{self, Part};
use crate::keys::Binds;
use crate::live::LiveAi;
use crate::names::Names;
use crate::physics::{Mode, PhysicsData, PhysicsSink, Rig, vfs_source};
use crate::saves::Flow;
use crate::saves::Shutter;
use crate::scripts::{CellKey, HostConfig, ScriptHost};
use crate::setup::CellSetup;
use crate::sink::{LoadStats, RenderSink, SceneSink};
use crate::sky::{Sky, SkyClock};
use crate::stream::StreamConfig;
use crate::travel::{SpaceKey, Travel, TravelConfig};
use crate::ui::KeyRouter;
use crate::water::WaterOptions;

pub use input::{Input, Key, Pointer, PointerButton};
pub use setup::Gifts;

use ai::{AiPerf, PlayerBodyView};
use in_play::GameInPlay;
use sky::{SkySlot, WeatherView};
use talk::Talk;
use travelling::LodView;

/// Black, as behind the original's interior shells; cells with fog clear to
/// the far fog colour instead.
pub const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};
/// Behind exteriors until the sky is drawn.
pub const EXTERIOR_CLEAR: wgpu::Color = wgpu::Color {
    r: 0.55,
    g: 0.65,
    b: 0.8,
    a: 1.0,
};

/// The light of the player's torch (F2) at `position`.
pub fn torch_light(position: Vec3) -> PointLight {
    PointLight {
        position,
        color: Vec3::new(1.0, 0.8, 0.55),
        radius: 600.0,
        falloff: 1.0,
        flicker: None,
        emittance: None,
    }
}

/// Frames whose game-side time is kept for the exit report.
const TICK_TIMES: usize = 8192;

/// Starts the sound output once the VFS is known: the viewer's opens the
/// engine, a test's is a fake.
pub type AudioStart<A> = Box<dyn FnOnce(&Arc<Vfs>) -> A>;

/// How the weather starts and how a debug run sends it elsewhere.
#[derive(Debug, Clone, Default)]
pub struct WeatherConfig {
    /// `--weather`, forced when the first sky shows.
    pub start: Option<String>,
    /// `--weather-fast`: a weather asked for later ([`Session::set_weather`])
    /// fades in accelerated.
    pub fast: bool,
}

/// The menus' settings.
#[derive(Debug, Clone)]
pub struct UiConfig {
    /// Whether the menus run (`--no-ui`: they are logged instead).
    pub on: bool,
    pub options: UiOptions,
    /// The game's `Data` directory (the base game's menus are read from
    /// its `Skyrim - Interface.bsa`).
    pub data_dir: PathBuf,
    /// The game's language (`sLanguage` of `--ini`): its strings and
    /// interface translations are used.
    pub language: String,
}

impl Default for UiConfig {
    fn default() -> UiConfig {
        UiConfig {
            on: true,
            options: UiOptions::default(),
            data_dir: PathBuf::new(),
            language: sky_ui::translations::DEFAULT_LANGUAGE.to_string(),
        }
    }
}

/// Where saves go and whether going through a door saves.
#[derive(Debug, Clone)]
pub struct SavesConfig {
    pub dir: PathBuf,
    pub autosave: bool,
}

/// Everything a session starts with besides the world it runs over.
pub struct SessionConfig<A: AudioOut> {
    /// Loader threads per asset kind.
    pub threads: usize,
    pub stream: StreamConfig,
    pub water: WaterOptions,
    /// Prefetch the destinations of nearby load doors.
    pub prefetch: bool,
    /// Whether NIF water meshes get their water styles (`--no-nif-water`).
    pub nif_water: bool,
    /// The script runtime's log; `None` runs without scripts (and so
    /// without the AI).
    pub scripts: Option<GameLog>,
    /// Whether the actors' AI runs (with scripts).
    pub ai: bool,
    pub difficulty: Difficulty,
    /// What the journal's settings show and keep. The difficulty, the
    /// controls and the autosave above are taken as they are.
    pub settings: crate::settings::Settings,
    /// The game clock's start.
    pub clock: SkyClock,
    pub weather: WeatherConfig,
    /// Camera yaw and pitch in degrees at the start.
    pub look: Option<(f32, f32)>,
    /// The camera's start position (the eye).
    pub start_pos: Option<Vec3>,
    /// Start flying instead of walking.
    pub fly: bool,
    pub third_person: bool,
    /// The third-person camera's zoom at the start: 0 nearest, 1
    /// farthest ([`crate::view::View::zoom`]).
    pub camera_zoom: f32,
    /// The mouse's and the buttons' settings (the ini files' `[Controls]`).
    pub controls: ControlSettings,
    /// Distant LOD (off with `--no-lod`).
    pub lod: bool,
    /// The sound output; `None` runs without sound.
    pub audio: Option<AudioStart<A>>,
    pub ui: UiConfig,
    pub saves: SavesConfig,
    /// When the run started, for the timing logs.
    pub started: Instant,
    /// The run shows one named cell (`--cell`): the log says when it is
    /// all resident.
    pub cell: bool,
    /// Who the player's debug acts are about (`--meet-ref`,
    /// `--meet-distance`).
    pub act_target: ActTarget,
    /// The frame count the session starts at: the frames the window
    /// presented while the session was loading. The scripted input's
    /// frame numbers, `--screenshot-at` and `--max-frames` all read this
    /// one clock ([`Session::frame`]).
    pub start_frame: u64,
    /// Keep the last minutes of play for a report ([`crate::recorder`]),
    /// with the viewer's flags to write in it; `None` records nothing.
    pub record: Option<String>,
}

impl<A: AudioOut> Default for SessionConfig<A> {
    fn default() -> SessionConfig<A> {
        SessionConfig {
            threads: 4,
            stream: StreamConfig::from_grids_to_load(5),
            water: WaterOptions::default(),
            prefetch: true,
            nif_water: true,
            scripts: None,
            ai: true,
            difficulty: Difficulty::default(),
            settings: Default::default(),
            clock: SkyClock::new(8.0, crate::sky::DEFAULT_TIME_SCALE),
            weather: WeatherConfig::default(),
            look: None,
            start_pos: None,
            fly: false,
            third_person: false,
            camera_zoom: crate::view::View::default().zoom,
            controls: ControlSettings::default(),
            lod: true,
            audio: None,
            ui: UiConfig::default(),
            saves: SavesConfig {
                dir: PathBuf::from("saves"),
                autosave: true,
            },
            started: Instant::now(),
            cell: false,
            act_target: ActTarget::default(),
            start_frame: 0,
            record: None,
        }
    }
}

/// The actor the player's debug acts ([`Act::Meet`], [`Act::Behind`],
/// [`Act::Face`], [`Act::Provoke`]) are about, and how far from it
/// [`Act::Meet`] puts the player.
///
/// [`Act::Meet`]: crate::player::Act::Meet
/// [`Act::Behind`]: crate::player::Act::Behind
/// [`Act::Face`]: crate::player::Act::Face
/// [`Act::Provoke`]: crate::player::Act::Provoke
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActTarget {
    /// `--meet-ref`: this actor reference rather than the nearest armed
    /// one.
    pub actor: Option<GlobalFormId>,
    /// `--meet-distance`.
    pub distance: f32,
    /// `--fly-actor`: this actor takes off and flies a circle over where it
    /// stands, once the AI runs it (cleared when it has been ordered).
    pub fly: Option<GlobalFormId>,
    /// `--fly-fight`: that actor fights the player instead.
    pub fight: bool,
}

impl Default for ActTarget {
    fn default() -> ActTarget {
        ActTarget {
            actor: None,
            distance: 200.0,
            fly: None,
            fight: false,
        }
    }
}

/// What a frame draws: everything [`Session::step`] decided that the
/// binary's drawing needs. The menus are drawn from [`Session::ui_mut`].
#[derive(Debug, Clone)]
pub struct FrameView {
    pub dt: f32,
    /// How far the frame fades to black (a destination still loading).
    pub fade: f32,
    /// The view: the player's eye, or behind the body in third person.
    pub camera: FlyCamera,
    /// Where the player's eye is (what actors animate for).
    pub eye: Vec3,
    /// Seconds of frame time so far: drives actor animation.
    pub anim_time: f64,
    /// Seconds of frame time so far, menus included: what moves in a
    /// menu's own 3D view (the skills' sky).
    pub menu_time: f64,
    /// The lighting: the sky's or the cell's, the 16 lights picked, the
    /// spells', torch's and book's, faded.
    pub lighting: Lighting,
    /// What the frame clears to (before fog and the fade).
    pub clear: wgpu::Color,
    /// The crosshair's activate prompt.
    pub prompt: Option<String>,
    /// The local map's picture, while the map shows it.
    pub local_map: Option<sky_render::MapShot>,
    /// Sway amplitude of the grass under the weather.
    pub grass_wind: f32,
    /// The player asked to quit.
    pub quit: bool,
    /// The view model's vertical field of view, in radians (the first
    /// person arms are drawn with their own).
    pub view_model_fov: f32,
    /// The skills menu is up with a 3D sky of its own: the world is left
    /// out and this is drawn in its place ([`crate::constellation`]).
    pub constellation: Option<crate::constellation::Frame>,
    /// The world map is up: the camera is over it and the world is drawn
    /// as a map ([`sky_render::Renderer::set_map_view`]).
    pub map_view: bool,
    /// The journal's "Main Menu" was chosen: this game is to be put down.
    pub main_menu: bool,
    /// Saves waiting for their picture: take it from this frame, under the
    /// interface. Dropped, they are written without one.
    pub shutters: Vec<Shutter>,
    /// A report waiting for its picture: take it from this frame, with the
    /// interface over it.
    pub report_picture: Option<Shutter>,
}

impl FrameView {
    /// What is drawn before there is a session: an empty scene.
    pub fn empty() -> FrameView {
        FrameView {
            dt: 0.0,
            fade: 0.0,
            camera: FlyCamera::default(),
            eye: Vec3::ZERO,
            anim_time: 0.0,
            menu_time: 0.0,
            lighting: Lighting::default(),
            clear: CLEAR,
            prompt: None,
            local_map: None,
            grass_wind: 1.0,
            quit: false,
            view_model_fov: crate::view::vertical_fov(crate::view::DEFAULT_VIEW_MODEL_FOV),
            constellation: None,
            map_view: false,
            shutters: Vec::new(),
            report_picture: None,
            main_menu: false,
        }
    }
}

/// A trip through a load door, for the timing log.
struct TripLog {
    pressed: Instant,
    /// When the destination swapped in, and whether it was prefetched.
    swapped: Option<(Instant, bool)>,
    first_frame: bool,
}

/// What a session shows in the scene when it is first lent one.
struct FirstFrame {
    /// Instances by the record flags (without scripts).
    instances: Vec<sky_render::Instance>,
    water_plane: Option<sky_render::WaterPlane>,
    mesh_water: Option<Arc<sky_render::WaterStyle>>,
    water_types: Vec<(u64, Arc<sky_render::WaterStyle>)>,
}

/// Saving and loading (see [`crate::saves`]).
struct Saves {
    /// Saves swapped in so far.
    pub(super) applied: u32,
    dir: PathBuf,
    autosave: bool,
    /// A save being written on a worker.
    writing: Option<Receiver<Result<crate::saves::Written, String>>>,
    /// The file of the save written last, or being written.
    writing_to: Option<PathBuf>,
    /// Seconds of hidden frames in a row; a presented one starts it again.
    hidden: f32,
    /// The save to load once those still being written are: it may be one
    /// of them. The flow counts it as loading.
    load_next: Option<PathBuf>,
    /// A save being loaded on a worker.
    loading: Option<Receiver<Result<crate::saves::Loaded, String>>>,
    /// What may run when (see [`crate::saves::Flow`]).
    flow: Flow<saving::PendingSave, crate::saves::Loaded>,
    /// Frames spent showing the references again after a load, and the
    /// longest script frame among them (logged when done).
    reshow: Option<(u32, Duration)>,
    /// The saves waiting for a frame to take their picture from, each with
    /// the space it was made in.
    shutters: Vec<(Shutter, SpaceKey)>,
    /// Frames presented in a row with all they draw loaded, since the last
    /// change of place: a picture waits for [`saving::SETTLED_FRAMES`].
    settled: u32,
    /// Seconds played, loading screens left out; a load brings its own.
    played: f64,
    /// The saves being listed to load one after the player's death.
    after_death: Option<Option<std::sync::mpsc::Receiver<Vec<crate::journal::SaveEntry>>>>,
    /// Set while the load under way is the one after the player's death:
    /// the older saves to try should it fail.
    death_older: Option<std::vec::IntoIter<PathBuf>>,
}

/// The running game (see the module docs).
pub struct Session<A: AudioOut> {
    /// The last minutes of play, for a report.
    recording: Option<Box<recording::Recording>>,
    /// The traps touching someone.
    trap_contacts: crate::traps::TrapContacts,
    /// The load doors the player walks through.
    auto_doors: crate::auto_doors::AutoDoors,
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    started: Instant,
    threads: usize,
    stream_config: StreamConfig,
    /// `--cell`.
    cell: bool,
    /// NIF water meshes get their water styles.
    nif_water: bool,
    /// Shown in the scene on the first step.
    first: Option<FirstFrame>,
    /// Frames presented or ticked hidden so far.
    frame: u64,
    /// The game clock (the sky's while in a worldspace with one).
    clock: SkyClock,
    /// The launch's time scale, which a load goes back to after the
    /// console's `set timescale`.
    launch_time_scale: f32,
    /// Seconds of frame time so far: drives actor animation.
    anim_clock: f64,
    /// [`FrameView::menu_time`].
    menu_clock: f64,
    /// [`Session::pause_world`].
    paused_by_host: bool,
    /// Silence after a voiced line ([`crate::dialogue::line_pause`]).
    line_pause: f32,
    /// Who looks at whom.
    heads: crate::head_track::HeadTracking,
    /// The last [`TICK_TIMES`] frames' game-side time.
    tick_times: VecDeque<Duration>,
    quit: bool,

    // The player and what it sees.
    camera: FlyCamera,
    /// The movement keys held.
    input: MoveInput,
    /// The bindings and what of them is down.
    binds: Binds,
    /// The mouse's settings.
    controls: ControlSettings,
    /// Which keys the menus have, until released.
    keys: KeyRouter,
    /// The mouse cursor in window pixels.
    cursor: (f64, f64),
    torch: bool,
    /// The player sneaks (as the fight has it).
    sneaking: bool,
    /// `sSneakHidden` and `sSneakDetected`, once the string tables are in.
    stealth_words: Option<[Arc<str>; 2]>,
    /// `sCriticalStrike`, once the string tables are in.
    critical_words: Option<Arc<str>>,
    /// First or third person (F, the mouse wheel), and the zoom
    /// ([`crate::view`]).
    view: crate::view::View,
    /// The third-person camera's and the view model's settings.
    camera_settings: crate::view::CameraSettings,
    /// The furniture the player asked for, is on or gets up from
    /// ([`crate::player_furniture`]).
    furniture: crate::player_furniture::PlayerFurniture,
    /// Where the tied carts were put this frame.
    carts: carts::CartPoses,
    /// The way the seat the player rides faces, and that less its
    /// vehicle's heading (`rides.rs`).
    ride_heading: Option<(f32, f32)>,
    /// Where the view is from while the player rides.
    ride_eye: Option<Vec3>,
    /// Walking instead of running (Caps Lock).
    walk_toggle: bool,
    /// The collision world and the walking player.
    rig: Rig,
    /// The space the camera is in and the load doors out of it.
    travel: Travel,
    trip: Option<TripLog>,
    grid_logged: bool,
    failures_logged_cells: usize,
    /// [`Travel::failure_count`] already logged.
    travel_failures_logged: usize,
    /// All resident was logged (`--cell`).
    all_resident: bool,
    lighting: Lighting,
    /// Stable choice of the 16 evaluated point lights.
    selector: LightSelector,
    /// Seconds the world has run, for the flickering lights.
    light_time: f64,
    clear: wgpu::Color,
    /// Lights of spells this frame.
    spell_lights: Vec<PointLight>,
    /// Emittance sources of the placed references, resolved.
    emitters: crate::emittance::Emitters,

    // The scripts and the actors.
    scripts: Option<ScriptState>,
    /// Held actors shown on the host's timeout, so far.
    held_timeouts: usize,
    /// Whether the actors' AI runs (scripts on and no `--no-ai`).
    ai_on: bool,
    ai: Option<LiveAi>,
    ai_perf: AiPerf,
    /// Actors holding a package a scene gave them.
    scene_held: scene_host::Held,
    /// Seconds since the actors around were last looked at for ambient
    /// lines.
    ambient_clock: f32,
    /// The player's fight between frames: trespass, alarms and arrests,
    /// its death, its weapons out ([`crate::combat::player_turn`]).
    turn: PlayerTurn,
    difficulty: Difficulty,
    settings: crate::settings::Settings,
    /// The sound categories of the settings, once read.
    sound_sliders: Option<Vec<settings::SoundSlider>>,
    /// What the HUD says of bounties (the game settings' texts, read with
    /// the string tables).
    crime_texts: crate::crime::CrimeTexts,
    /// The impacts blows resolve to, read on first use.
    impacts: Option<crate::impacts::Impacts>,
    water: water::Water,
    /// The sprays and blood the blows left.
    hit_effects: crate::hit_effects::HitEffects,
    /// The blood on the player's screen.
    screen_blood: screen_blood::BloodView,
    /// The player's body and its graph.
    player_body: PlayerBodyView,

    // Names, sky and weather.
    names: Option<Names>,
    /// The map markers' settings, and `sDiscoveredText` (with the names).
    marker_rules: crate::map_markers::MarkerRules,
    discovered_text: Option<String>,
    pending_names: Option<Receiver<(Names, Vec<String>)>>,
    /// The crosshair's activate prompt.
    prompt: Option<String>,
    /// The view the prompt was picked for, and when.
    prompt_view: Option<(Vec3, f32, f32, Instant)>,
    /// The current worldspace's climate and weather.
    sky: Option<Sky>,
    /// The sky of the worldspace last left. Weathers are game data, so a
    /// load keeps it: what the new state says is shown over it.
    sky_left: Option<(GlobalFormId, Sky)>,
    /// Its assets, uploaded on the first frame after it is set.
    sky_assets: Option<sky::ReadSky>,
    sky_loaded: bool,
    /// Worldspace of `sky`.
    sky_ws: Option<GlobalFormId>,
    /// Weather: what is shown and where it is going.
    weather_view: WeatherView,
    /// Skies by worldspace.
    skies: HashMap<GlobalFormId, SkySlot>,
    /// Distant LOD (off with `--no-lod`).
    lod: LodView,
    /// The world map.
    map: world_map::MapState,
    quest_markers: crate::quest_targets::QuestMarkers,

    // Sound.
    audio: Option<GameAudio<A>>,
    /// Opens the sound output once the session starts.
    audio_start: Option<AudioStart<A>>,
    /// The player's footfalls while it has no graph to raise them.
    strides: crate::audio::strides::Strides,

    saves: Saves,

    // The menus.
    journal: journal::State,
    /// The last line the game put on the HUD.
    notice: Option<String>,
    /// The menus over the frame; none until they are started, or with
    /// `--no-ui` or after they failed to load.
    ui: Option<UiLayer>,
    ui_config: UiConfig,
    /// The conversation the player is in.
    talk: Option<Talk>,
    /// The lines scripts have actors say, until they end.
    scripted: Vec<talk::Scripted>,
    /// How many of those lines had the player himself as speaker, since the
    /// session began: the tests over the game's data want none.
    player_lines: u32,
    /// Who is looking around a body ([`bodies`]).
    searches: Vec<bodies::Search>,
    /// The actors whose face or head the dialogue moves now.
    face_keys: std::collections::HashSet<String>,
    /// The `fFavorRequest*` settings, read once.
    favor_limits: Option<favor::Limits>,
    /// The player's items: pickups, the item menus, carry weight.
    items: crate::item_menus::ItemsView,
    /// The sleep and wait menu's question or the hours passing
    /// ([`sleeping`]).
    rest: Option<sleeping::Rest>,
    /// Fast travels ended in this run, and the last one's hours.
    journeys: (u32, f64),
    /// `--fast-travel`: the marker to go to once the player stands.
    travel_flag: Option<GlobalFormId>,
    /// The save chosen in the main menu, until the scripts are up to take
    /// it; the picture is black until it is in.
    menu_load: Option<PathBuf>,
    covered: bool,
    /// The loading screen.
    loading: loading::Loading,
    /// "Main Menu" was chosen in the journal.
    main_menu_asked: bool,
    /// The controls of the last frame, to see one taken.
    had_controls: sky_runtime::player_controls::PlayerControls,
    /// The start date, read on first use.
    rest_date: Option<crate::calendar::StartDate>,
    /// The skills and level-up menus.
    progression: crate::progression_menus::ProgressionMenus,
    /// The skills menu's camera ([`crate::constellation`]) and the frame
    /// of its sky; the menu was up last frame.
    constellation: crate::constellation::Constellation,
    sky_menu: Option<crate::constellation::Frame>,
    sky_menu_was_open: bool,
    /// The sky's models are in the data (the movie then draws no flat
    /// stars); read once.
    sky_models: Option<bool>,
    /// The lock being picked ([`crate::lockpicking`]).
    lockpicking: Option<crate::lockpicking::Lockpicking>,
    /// The bench whose crafting menu is open ([`crate::crafting_menu`]).
    crafting: Option<crate::crafting_menu::CraftingSession>,
    /// The crafting menu's texts, read once.
    craft_texts: Option<crate::crafting_menu::MenuTexts>,
    /// Lockpicking's texts and the lock's and pick's models, read once.
    lock_texts: Option<crate::lockpicking::LockTexts>,
    lock_models: Option<(String, String)>,
    /// The generator that places sweet spots.
    lock_random: u64,
    /// Character creation ([`race_menu`]).
    race_menu: race_menu::RaceMenu,
    /// Scripts' help messages, and the one on screen.
    help: crate::help::HelpMessages,
    help_shown: Option<String>,
    /// The key that opened a menu's text field, while it is held.
    name_opener: Option<winit::keyboard::KeyCode>,
    /// The book being read ([`crate::books`]).
    reading: Option<crate::books::Reading>,
    /// Reading's texts, read once, and the books' animations and paper.
    book_texts: Option<crate::books::BookTexts>,
    book_art: crate::books::BookArt,
    /// Who the debug acts are about.
    act_target: ActTarget,
    /// What is the game being played's alone.
    play: GameInPlay,
    killcam: killcam::KillCamera,
}

/// The script runtime's side of a session.
pub(crate) struct ScriptState {
    pub(crate) host: ScriptHost,
    pub(crate) log: GameLog,
    /// The runtime starting on a worker thread.
    boot: Option<Receiver<Result<crate::boot::Booted, String>>>,
    started: Instant,
}

impl<A: AudioOut> Session<A> {
    /// A session in an interior cell assembled on a worker (`--cell`).
    pub fn interior(setup: CellSetup, config: SessionConfig<A>) -> Session<A> {
        let CellSetup {
            edid,
            vfs,
            instances,
            refs,
            world,
            lighting,
            water,
            mesh_water,
            water_types,
            mut spawn,
            problems,
            interior,
            physics,
            elapsed,
        } = setup;
        eprintln!(
            "cell {edid}: {} instances, {} point lights, {problems} problem refs, assembled in {elapsed:.2?}",
            instances.len(),
            lighting.points.len(),
        );
        // `--pos` puts the player elsewhere in the cell (for screenshots).
        if let Some(p) = config.start_pos {
            spawn.position = p;
        }
        let cell_id = interior.cell;
        let travel = Travel::in_interior(Arc::clone(&world), travel_config(&config), interior);
        let mut s = Session::base(
            Arc::clone(&world),
            Arc::clone(&vfs),
            physics,
            spawn,
            400.0,
            travel,
            lighting,
            CLEAR,
            config,
        );
        // Before the cell loads: the host holds its actors for the AI.
        s.start_ai(physics);
        let mut first = FirstFrame {
            instances: Vec::new(),
            water_plane: None,
            mesh_water: None,
            water_types: Vec::new(),
        };
        match s.scripts.as_mut() {
            Some(sc) => {
                // The host shows the references and the lights.
                s.lighting.points.clear();
                sc.start(world, vfs);
                sc.host
                    .cell_loaded_in(CellKey::Interior, Some(cell_id), refs);
            }
            None => first.instances = instances,
        }
        s.start_names();
        s.start_load_screens();
        s.start_audio();
        first.water_plane = water;
        first.mesh_water = mesh_water.filter(|_| s.nif_water);
        if s.nif_water {
            first.water_types = water_types;
        }
        s.first = Some(first);
        s
    }

    /// A session in a worldspace opened on a worker (`--worldspace`).
    pub fn exterior(mut setup: ExteriorSetup, config: SessionConfig<A>) -> Session<A> {
        if let Some(p) = config.start_pos {
            setup.spawn.position = p;
        }
        eprintln!(
            "worldspace {}: opened in {:.2?}, camera at {:?}",
            setup.edid, setup.elapsed, setup.spawn.position
        );
        let scripted = config.scripts.is_some();
        let nif_water = config.nif_water;
        let (threads, stream_config) = (config.threads, config.stream);
        let weather = config.weather.start.clone();
        let travel_config = travel_config(&config);
        let slow_disk = Arc::clone(&travel_config.slow_disk);
        let travel = Travel::in_exterior(
            Arc::clone(&setup.world),
            travel_config,
            setup.worldspace,
            ExteriorStream::with_slow_disk(
                Arc::clone(&setup.world),
                setup.worldspace,
                stream_config,
                threads,
                scripted,
                slow_disk,
            ),
            setup.spawn.position,
        );
        let mut s = Session::base(
            Arc::clone(&setup.world),
            Arc::clone(&setup.vfs),
            setup.physics,
            setup.spawn,
            800.0,
            travel,
            ExteriorStream::default_lighting(),
            EXTERIOR_CLEAR,
            config,
        );
        s.start_audio();
        s.start_ai(setup.physics);
        if let Some(sc) = s.scripts.as_mut() {
            sc.start(Arc::clone(&setup.world), Arc::clone(&setup.vfs));
        }
        // The sky is read on a worker and shows once ready.
        s.want_sky(setup.worldspace, weather);
        s.start_names();
        s.start_load_screens();
        s.first = Some(FirstFrame {
            instances: Vec::new(),
            water_plane: None,
            mesh_water: setup.mesh_water.clone().filter(|_| nif_water),
            water_types: if nif_water {
                setup.water_types.clone()
            } else {
                Vec::new()
            },
        });
        s
    }

    /// The session's state before its first space is started.
    #[allow(clippy::too_many_arguments)]
    fn base(
        world: Arc<World<'static>>,
        vfs: Arc<Vfs>,
        physics: PhysicsData,
        spawn: crate::adapt::Spawn,
        camera_speed: f32,
        travel: Travel,
        lighting: Lighting,
        clear: wgpu::Color,
        config: SessionConfig<A>,
    ) -> Session<A> {
        let mut camera = FlyCamera {
            position: spawn.position,
            yaw: spawn.yaw,
            speed: camera_speed,
            fov_y: crate::view::vertical_fov(config.settings.fov.world),
            ..FlyCamera::default()
        };
        if let Some((yaw, pitch)) = config.look {
            camera.yaw = yaw.to_radians();
            camera.pitch = pitch.to_radians();
        }
        // The walking player and its collision world.
        let collision = CollisionWorld::with_layers(
            vfs_source(Arc::clone(&vfs)),
            config.threads.min(4),
            physics.layers,
        );
        let mut rig = Rig::new(
            collision,
            physics.player(),
            camera.position - Vec3::Z * EYE_HEIGHT,
        );
        if config.fly {
            rig.set_mode(Mode::Fly, rig.player().feet());
        }
        eprintln!("player: {:?}; F1 toggles flying", physics.movement);
        let controlmap = Arc::new(ControlMap::load(&vfs));
        let marker_rules = crate::map_markers::MarkerRules::load(&world);
        let mut turn = PlayerTurn::default();
        turn.set_power_delay(config.controls.power_attack_delay);
        let scripted = config.scripts.is_some();
        let started = config.started;
        let padding = sky_world::settings::float_settings(&world, &["fGameplayVoiceFilePadding"]);
        let killcam = killcam::KillCamera::read(&world, &vfs);
        Session {
            killcam,
            line_pause: crate::dialogue::line_pause(padding[0]),
            heads: crate::head_track::HeadTracking::new(crate::head_track::Settings::read(&world)),
            world,
            book_art: crate::books::BookArt::read(Arc::clone(&vfs)),
            vfs,
            started,
            threads: config.threads,
            stream_config: config.stream,
            cell: config.cell,
            nif_water: config.nif_water,
            first: None,
            frame: config.start_frame,
            clock: config.clock,
            launch_time_scale: config.clock.time_scale,
            anim_clock: 0.0,
            menu_clock: 0.0,
            paused_by_host: false,
            tick_times: VecDeque::with_capacity(TICK_TIMES),
            quit: false,
            camera,
            input: MoveInput::default(),
            binds: Binds::new(Arc::clone(&controlmap)),
            controls: config.controls,
            keys: KeyRouter::new(controlmap),
            cursor: (0.0, 0.0),
            torch: false,
            sneaking: false,
            stealth_words: None,
            critical_words: None,
            view: crate::view::View {
                third_person: config.third_person,
                zoom: crate::view::clamp_zoom(config.camera_zoom),
            },
            camera_settings: crate::view::CameraSettings::default(),
            furniture: Default::default(),
            carts: Default::default(),
            ride_heading: None,
            ride_eye: None,
            walk_toggle: !config.controls.always_run,
            trap_contacts: Default::default(),
            auto_doors: Default::default(),
            rig,
            travel,
            trip: None,
            grid_logged: false,
            failures_logged_cells: 0,
            travel_failures_logged: 0,
            all_resident: false,
            lighting,
            selector: LightSelector::new(64.0),
            light_time: 0.0,
            clear,
            spell_lights: Vec::new(),
            emitters: crate::emittance::Emitters::default(),
            scripts: config.scripts.map(|log| ScriptState {
                host: ScriptHost::new(HostConfig::default()),
                log,
                boot: None,
                started,
            }),
            held_timeouts: 0,
            ai_on: scripted && config.ai,
            ai: None,
            ai_perf: AiPerf::default(),
            scene_held: Default::default(),
            ambient_clock: 0.0,
            turn,
            difficulty: config.difficulty,
            settings: config.settings,
            sound_sliders: None,
            crime_texts: crate::crime::CrimeTexts::default(),
            impacts: None,
            hit_effects: Default::default(),
            water: Default::default(),
            screen_blood: Default::default(),
            player_body: PlayerBodyView::default(),
            names: None,
            marker_rules,
            quest_markers: Default::default(),
            discovered_text: None,
            pending_names: None,
            prompt: None,
            prompt_view: None,
            sky: None,
            sky_left: None,
            sky_assets: None,
            sky_loaded: false,
            sky_ws: None,
            weather_view: WeatherView {
                fast: config.weather.fast,
                forced: config.weather.start,
                ..WeatherView::default()
            },
            skies: HashMap::new(),
            lod: LodView {
                on: config.lod,
                streams: Vec::new(),
                space: None,
                since: None,
                failures_logged: [0; 2],
            },
            audio: None,
            audio_start: config.audio,
            strides: Default::default(),
            saves: Saves {
                dir: config.saves.dir,
                autosave: config.saves.autosave,
                writing: None,
                writing_to: None,
                hidden: 0.0,
                load_next: None,
                loading: None,
                flow: Flow::default(),
                reshow: None,
                shutters: Vec::new(),
                played: 0.0,
                applied: 0,
                settled: u32::MAX,
                after_death: None,
                death_older: None,
            },
            journal: Default::default(),
            notice: None,
            ui: None,
            ui_config: config.ui,
            talk: None,
            favor_limits: None,
            scripted: Vec::new(),
            player_lines: 0,
            searches: Vec::new(),
            face_keys: Default::default(),
            items: Default::default(),
            rest: None,
            journeys: (0, 0.0),
            travel_flag: None,
            menu_load: None,
            covered: false,
            loading: Default::default(),
            main_menu_asked: false,
            had_controls: Default::default(),
            rest_date: None,
            progression: Default::default(),
            constellation: Default::default(),
            sky_menu: None,
            sky_menu_was_open: false,
            sky_models: None,
            map: Default::default(),
            lockpicking: None,
            crafting: None,
            craft_texts: None,
            lock_texts: None,
            lock_models: None,
            lock_random: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
                | 1,
            race_menu: Default::default(),
            help: Default::default(),
            help_shown: None,
            name_opener: None,
            reading: None,
            book_texts: None,
            act_target: config.act_target,
            play: Default::default(),
            recording: config
                .record
                .map(|args| Box::new(recording::Recording::new(args))),
        }
    }
}

fn travel_config<A: AudioOut>(config: &SessionConfig<A>) -> TravelConfig {
    TravelConfig {
        threads: config.threads,
        stream: config.stream,
        water: config.water,
        scripted: config.scripts.is_some(),
        prefetch: config.prefetch,
        ..TravelConfig::default()
    }
}

impl<A: AudioOut> Session<A> {
    /// One frame of the game: `input` is what the player did since the
    /// last one, `dt` the seconds it took. The scene is lent for the frame
    /// as a [`SceneSink`] and the renderer as a [`RenderSink`]. Returns
    /// what the frame draws.
    pub fn step(
        &mut self,
        dt: f32,
        input: &Input,
        scene: &mut dyn SceneSink,
        render: &mut dyn RenderSink,
    ) -> FrameView {
        self.saves.hidden = 0.0;
        let waiting = self.waiting();
        let (fade, world_dt) = self.tick(dt, input, scene, render);
        self.record(dt, input, (false, waiting));
        frame_parts::time(Part::Hud, || self.update_ui(dt));
        self.update_sky(world_dt, fade, render);
        self.update_screen_blood(world_dt, render);
        self.update_screen_look(render);
        self.update_emittance(scene);
        let mut view = self.frame_view(world_dt, fade);
        view.shutters = self.take_shutters(&view);
        view.report_picture = self.take_report_picture();
        view
    }

    /// Whether the world stands still: a menu that pauses is up
    /// ([`sky_ui::UiLayer::pauses_game`]), or the host said so.
    pub fn world_paused(&self) -> bool {
        self.console_is_open() || self.world_paused_under_console()
    }

    /// [`Session::world_paused`] with the console left out: what a command
    /// typed in it finds under way.
    fn world_paused_under_console(&self) -> bool {
        self.paused_by_host
            || self.loading.up
            || (self.ui.as_ref()).is_some_and(UiLayer::pauses_game_under_console)
            // `tfc 1`.
            || self.play.free_camera.is_some_and(|f| f.frozen)
    }

    /// Stops the world as a menu does, for a menu the host draws itself
    /// (or a test without the game's movies).
    pub fn pause_world(&mut self, paused: bool) {
        self.paused_by_host = paused;
    }

    /// A frame without presenting, for a window the compositor does not
    /// ask to redraw (hidden or occluded): the game goes on and the sky's
    /// clock runs, but the menus and the sky's drawing do not. Returns the
    /// view the scene needs to keep loading.
    pub fn step_hidden(
        &mut self,
        dt: f32,
        input: &Input,
        scene: &mut dyn SceneSink,
        render: &mut dyn RenderSink,
    ) -> FrameView {
        let waiting = self.waiting();
        let (fade, world_dt) = self.tick(dt, input, scene, render);
        self.record(dt, input, (true, waiting));
        // No picture will be drawn: the report is written without one.
        drop(self.take_report_picture());
        if let Some(sky) = self.sky.as_mut() {
            sky.clock.advance(world_dt);
            self.clock = sky.clock;
        }
        self.frame += 1;
        // No frame will be seen for a while: the saves waiting for a
        // picture are written without one. Not at once: a slow frame of a
        // window in sight is followed by a hidden one too.
        self.saves.hidden += dt;
        if self.saves.hidden >= saving::HIDDEN_FOR_GOOD {
            self.saves.shutters.clear();
        }
        FrameView {
            dt,
            fade,
            camera: self.free_camera().unwrap_or(self.camera),
            eye: self.free_camera().unwrap_or(self.camera).position,
            anim_time: self.anim_clock,
            menu_time: self.menu_clock,
            quit: self.quit,
            main_menu: self.leaving_for_the_menu(),
            ..FrameView::empty()
        }
    }

    /// The frame was presented: its timing logs, then the next frame.
    /// `load` is what the scene had loaded when it was drawn.
    pub fn presented(&mut self, load: LoadStats) {
        if let Some(t) = &mut self.trip
            && let Some((swapped, prefetched)) = t.swapped
        {
            let kind = if prefetched { "prefetched" } else { "cold" };
            if !t.first_frame {
                t.first_frame = true;
                eprintln!(
                    "door timing ({kind}): E to swap {:.2?}, E to first destination frame {:.2?}",
                    swapped - t.pressed,
                    t.pressed.elapsed()
                );
            }
            // What is drawn; the prefetch of the next doors loads after.
            if load.drawn_pending == 0 {
                eprintln!(
                    "door timing ({kind}): E to destination fully resident {:.2?}",
                    t.pressed.elapsed()
                );
                self.trip = None;
            }
        }
        if self.cell && !self.all_resident && load.drawn_pending == 0 && load.models_resident > 0 {
            self.all_resident = true;
            eprintln!(
                "time to all resident: {:.2?} ({} models, {} textures, {} failed)",
                self.started.elapsed(),
                load.models_resident,
                load.textures_resident,
                load.failed
            );
        }
        self.saves.settled = match load.drawn_pending {
            0 => self.saves.settled.saturating_add(1),
            _ => 0,
        };
        if let Some(free) = self.play.free_camera.as_mut() {
            free.pending = Some(load.drawn_pending);
        }
        self.frame += 1;
    }

    /// The game side of a frame (loading, streaming, travel, scripts, the
    /// AI, saves); the fade level and the time the world moved (none under
    /// a menu that pauses).
    fn tick(
        &mut self,
        dt: f32,
        input: &Input,
        scene: &mut dyn SceneSink,
        render: &mut dyn RenderSink,
    ) -> (f32, f32) {
        self.apply_input(input);
        self.poll_names();
        self.poll_skies();
        if let Some(first) = self.first.take() {
            // The player waits for collision from the first frame on, not
            // from when the session was made (the menus start between).
            let feet = self.rig.player().feet();
            self.rig.teleport(feet);
            PhysicsSink {
                scene: &mut *scene,
                world: Some(&mut self.rig.world),
            }
            .add_instances(first.instances);
            if let Some(p) = first.water_plane {
                PhysicsSink {
                    scene: &mut *scene,
                    world: Some(&mut self.rig.world),
                }
                .add_water(crate::travel::INTERIOR_WATER_KEY, p);
            }
            crate::water::set_mesh_water(scene, first.mesh_water, &first.water_types);
        }
        // Under a menu that pauses, what follows the game's time does not
        // run (or runs for no time); loading, the menus, their sounds and
        // the scripts' answers to them go on.
        let paused = self.world_paused();
        self.menu_clock += f64::from(dt);
        // A killmove's camera slows the game; a menu or the console gives
        // the view back.
        let real = dt;
        if paused {
            self.killcam.drop_view();
        }
        // Slow Time: the world's clock, and the player's own. A menu that
        // pauses (the map, a lock) runs at its usual speed.
        let (mut slow, mut pace) = self.time_pace();
        if paused {
            (slow, pace) = (1.0, 1.0);
        } else {
            self.rig.set_world_rate(slow / pace);
        }
        let dt = dt * self.killcam.rate() * slow;
        let mine = dt * pace / slow;
        let work = Instant::now();
        if paused {
            self.play.jump = false;
        } else {
            self.move_player(mine);
        }
        self.update_travel(dt, scene);
        self.update_free_camera(dt);
        self.start_wanted_opening();
        self.start_menu_load();
        if !paused {
            self.update_carts(dt);
            self.update_rides();
        }
        frame_parts::time(Part::Scripts, || self.update_scripts(dt, paused, scene));
        self.update_ui_messages();
        self.update_map(dt, scene);
        // After the map, which takes the distant land over in the frame
        // it opens and gives it back in the frame it closes.
        self.update_lod(scene);
        if !paused {
            self.discover_markers();
        }
        self.update_items();
        self.update_progression();
        self.update_lockpicking(dt, scene);
        self.update_crafting();
        self.update_books(dt, scene, render);
        // After the books: the book menu takes the item view's place.
        self.update_item_view(scene);
        self.update_sleep_wait(dt);
        self.update_race_menu();
        // A menu opened in this frame stops the rest of it; one closed in
        // it lets the world go on from the next.
        let paused = paused || self.world_paused();
        let world_dt = if paused { 0.0 } else { dt };
        // A menu or a loading screen breaks off a power being cast.
        if (self.loading.up || self.ui.as_ref().is_some_and(UiLayer::pauses_game))
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver.combat.break_player_power();
        }
        self.anim_clock += f64::from(world_dt);
        if !paused {
            self.update_dialogue(dt, scene);
            self.update_favor(dt);
            self.update_greetings(dt);
            self.update_ai(dt, scene);
            self.update_disarms(dt);
            // The perks' graph booleans (Block Runner's).
            let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
            if let (Some(ai), Some(rt)) = (self.ai.as_mut(), rt) {
                ai.driver
                    .set_perk_booleans(&rt.perk_graph_booleans(rt.player()));
            }
            self.unseat_for_killmove();
            self.update_heads(dt, scene);
            self.update_traps(world_dt);
            self.update_scene_host(dt);
        }
        self.update_help(world_dt);
        self.update_player_controls(world_dt);
        frame_parts::time(Part::Animation, || {
            self.update_player_body((mine, real), paused, scene)
        });
        self.update_torch(world_dt, scene);
        self.update_bearers(world_dt, scene);
        self.draw_splash(world_dt, scene);
        if self.turn.is_dead() {
            // The dead neither talk nor start to; the scripts waiting for
            // a line go on.
            self.finish_scripted();
            self.end_talk(scene);
            self.play.talk_request = None;
            self.play.activate = None;
        }
        if std::mem::take(&mut self.play.reload_after_death) {
            self.load_last_save();
        }
        // Spoken lines wait under what stops the world, the loading screen
        // included (which nothing else of the audio runs under).
        let held = self.world_paused();
        if let Some(audio) = self.audio.as_mut() {
            audio.hold_voices(held);
        }
        if !self.loading.up {
            self.update_audio(dt, world_dt);
        } else {
            self.drop_world_sounds();
        }
        self.go(scene);
        self.scripted_travel(scene);
        self.make_requested_save();
        self.poll_saves(scene);
        self.update_loading(dt, scene);
        if self.tick_times.len() == TICK_TIMES {
            self.tick_times.pop_front();
        }
        self.tick_times.push_back(work.elapsed());
        if !(self.covered || self.loading.up || self.travel.is_waiting()) {
            self.saves.played += f64::from(real);
        }
        let fade = if self.covered || self.loading.up || self.loading.settling.is_some() {
            1.0
        } else {
            self.travel
                .fade_level(Instant::now())
                .max(self.script_fade())
        };
        (fade, world_dt)
    }

    /// [`Combat::player_pace`] and the sounds that go with it; 1 and 1
    /// with no scripts or no AI.
    fn time_pace(&mut self) -> (f32, f32) {
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let (slow, pace) = match (rt, self.ai.as_mut()) {
            (Some(rt), Some(ai)) => ai.driver.combat.player_pace(rt),
            _ => (1.0, 1.0),
        };
        if let Some(audio) = self.audio.as_mut() {
            audio.slow_time(slow < 1.0);
        }
        (slow, pace)
    }

    /// The frames so far, counting those the window presented before the
    /// session started: the one clock of the frame-numbered hooks.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// The player's eye, yaw and pitch.
    pub fn camera(&self) -> &FlyCamera {
        &self.camera
    }

    /// The mouse's settings: how far a motion turns the view, and which way.
    pub fn controls(&self) -> ControlSettings {
        self.controls
    }

    /// Whether the player reels from a blow.
    pub fn player_staggered(&self) -> bool {
        (self.ai.as_ref()).is_some_and(|ai| ai.driver.combat.player_staggered())
    }

    /// Whether the player holds its block up.
    pub fn player_blocks(&self) -> bool {
        (self.ai.as_ref()).is_some_and(|ai| ai.driver.combat.player_blocks_now())
    }

    /// Whether the player stands on something: off the ground its body
    /// falls and its steps are not heard.
    pub fn player_grounded(&self) -> bool {
        self.rig.player().grounded()
    }

    /// The loaded world.
    pub fn world(&self) -> &Arc<World<'static>> {
        &self.world
    }

    /// The files the game reads.
    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.vfs
    }

    /// The script runtime, once it has started.
    /// Whether the loose thing or clutter `id` lies still
    /// ([`sky_physics::CollisionWorld::is_asleep`]).
    pub fn lies_still(&self, id: GlobalFormId) -> bool {
        self.rig.world.is_asleep(id.0)
    }

    pub fn runtime(&self) -> Option<&Runtime> {
        self.scripts.as_ref().and_then(|s| s.host.runtime())
    }

    /// The impact of the last swing or arrow that met the world.
    pub fn last_world_impact(&self) -> Option<GlobalFormId> {
        self.hit_effects.last_world()
    }

    /// The collision world the player moves in.
    pub fn collision(&self) -> &sky_physics::CollisionWorld {
        &self.rig.world
    }

    pub fn runtime_mut(&mut self) -> Option<&mut Runtime> {
        self.scripts.as_mut().and_then(|s| s.host.runtime_mut())
    }

    /// The player is dead (the last save loads after a wait).
    pub fn is_dead(&self) -> bool {
        self.turn.is_dead()
    }

    /// The actors' AI, when it runs.
    pub fn ai(&self) -> Option<&LiveAi> {
        self.ai.as_ref()
    }

    /// [`Session::ai`] to change: a test gives a package of its own.
    pub fn ai_mut(&mut self) -> Option<&mut LiveAi> {
        self.ai.as_mut()
    }

    /// The space the player is in.
    pub fn space(&self) -> SpaceKey {
        self.travel.current()
    }

    /// The game's audio, once it is open.
    pub fn audio(&self) -> Option<&GameAudio<A>> {
        self.audio.as_ref()
    }

    /// Prints what the run cost, at its end: collision, AI, audio, the
    /// menus, the game side of the frame and the scripts' log.
    pub fn exit_report(&mut self, audio_report: impl Fn(&GameAudio<A>) -> String) {
        eprintln!("{}", self.rig.report());
        if self.ai.is_some() {
            eprintln!("{}", self.ai_perf.report());
        }
        if let Some(a) = &self.audio {
            eprintln!("{}", audio_report(a));
        }
        if let Some(ui) = &self.ui {
            let t = ui.timings();
            eprintln!(
                "ui: per frame (last {} frames) mean {:.3?}, max {:.3?}",
                sky_ui::UiTimings::WINDOW,
                t.mean,
                t.max
            );
        }
        if !self.tick_times.is_empty() {
            let mut t: Vec<Duration> = std::mem::take(&mut self.tick_times).into();
            t.sort_unstable();
            let at = |q: f64| t[((t.len() - 1) as f64 * q) as usize].as_secs_f64() * 1e3;
            eprintln!(
                "game side per frame: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms ({} frames)",
                at(0.5),
                at(0.99),
                at(1.0),
                t.len()
            );
        }
        if let Some(sc) = &self.scripts {
            eprintln!("{}", crate::boot::report(&sc.host, &sc.log));
            if let Some(e) = sc.log.flush() {
                eprintln!("papyrus log: write failed: {e}");
            }
        }
    }
}
