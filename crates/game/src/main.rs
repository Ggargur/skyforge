//! `skyforge-viewer`: streams vanilla meshes through the VFS and shows them
//! with a fly camera.
//!
//! ```text
//! skyforge-viewer --data <Skyrim Data dir> --mesh meshes/clutter/barrel01.nif
//! skyforge-viewer --data <Data> --instances placed.txt
//! skyforge-viewer --data <Data> --cell WhiterunBanneredMare [--plugins plugins.txt]
//! skyforge-viewer --data <Data> --worldspace Tamriel --at 4 -3
//! skyforge-viewer --instance <name> [--profile <p>] --worldspace Tamriel
//! ```
//!
//! `--instance` starts from a `skyforge-launcher` instance instead of
//! `--data`: the game's Data with the profile's enabled mods and Overwrite
//! layered over it, the profile's plugins, INI and saves folder
//! (`docs/launcher.md`).
//!
//! With `--cell` or `--worldspace`, Papyrus scripts run in the game loop
//! (`--no-scripts` turns them off, `--papyrus-log <file>` writes the VM
//! log); a summary of errors and unbound natives is printed on exit.
//!
//! With `--cell` or `--worldspace` the camera is a walking player: it
//! collides with the world (Havok shapes of the NIFs, the landscape), falls
//! and jumps (`sky_game::physics`); N toggles flying, `--fly` starts flying.
//!
//! Controls: WASD move, Space jumps (flying: Space/C up/down), Shift
//! sprints (flying: fast), hold a mouse button to look, E activates the reference under the crosshair (doors open and
//! close, load doors take the camera to their destination, `OnActivate`
//! goes to its scripts), L toggles a torch light at the camera, R punches
//! the actor in front (T: a power attack; it fights back), P puts the
//! next spell known in the right hand (R then casts it, Q the left
//! hand's), Z shouts, F switches between first and third person, Esc
//! quits.
//! The crosshair's activate prompt ("Open Whiterun") is logged and shown
//! in the window title.
//!
//! Load doors need no loading screen: the destination of the load door
//! near or aimed at is prefetched (`--no-prefetch` turns that off), so
//! going through swaps in one frame; a destination still loading fades
//! the frame to black until it is resident. The time from E to the swap
//! and to the first destination frame is logged.
//!
//! Exteriors draw distant LOD (terrain, water and objects from
//! `meshes/terrain/<world>`) beyond the loaded cells, streamed on worker
//! threads; `--no-lod` turns it off.
//!
//! Shading matches the original (gamma space) unless `--linear-lighting`
//! opts into the non-default linear pipeline.
//!
//! Sound (`sky_game::audio`): ambient loops of sound markers and acoustic
//! spaces, region sounds, music by location, the NPCs' footsteps and the
//! scripts' sounds, heard from the camera. `--no-audio` mixes without a
//! sound device (as when none opens); the exit report has its cost.

/// The system allocator, counting each thread's allocations: the heap
/// cap of mods' menus needs it (`sky_ui::heap`).
#[global_allocator]
static HEAP: sky_ui::CountingAlloc = sky_ui::CountingAlloc;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Parser;
use glam::{Mat4, Vec3};
use sky_ai::GameTime;
use sky_audio::{Backend, Engine, EngineConfig, Listener};
use sky_game::adapt::{EYE_HEIGHT, Spawn};
use sky_game::audio::{AudioFrame, GameAudio, vfs_reader};
use sky_game::boot::{Booted, GameLog, spawn_boot};
use sky_game::dialogue::{self, Conversation, Step};
use sky_game::doors::faded;
use sky_game::exterior::{ExteriorSetup, ExteriorStream, open_worldspace, open_worldspace_from};
use sky_game::keys::{KeyAction, apply_key};
use sky_game::live::{LiveAi, LiveConfig, LiveFrame, LiveStats};
use sky_game::lod::{LodConfig, LodStream};
use sky_game::names::Names;
use sky_game::physics::{Mode, PhysicsData, PhysicsSink, Rig, move_input, vfs_source};
use sky_game::pick::{CollisionRays, NoCollision};
use sky_game::player::{Act, DeathStep};
use sky_game::saves::{self, Loaded, Written};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::CellSetup;
use sky_game::sink::SceneSink;
use sky_game::sky::{
    DEFAULT_TIME_SCALE, Sky, SkyAssets, SkyClock, SkyData, open_sky, read_sky_assets,
};
use sky_game::stream::StreamConfig;
use sky_game::travel::{Arrival, SpaceKey, Travel, TravelConfig, Trip};
use sky_game::ui::{KeyRoute, KeyRouter, hud_state, ui_messages};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_render::{
    FlyCamera, Gpu, Instance, LightSelector, Lighting, ModelOptions, MoveInput, PointLight,
    Renderer, Scene, ShadingSpace, parse_instances, plan_frame,
};
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_runtime::{DefaultAction, Runtime, Teleport};
use sky_ui::{DialogueEvent, UiAssets, UiGpu, UiLayer, UiMouse, UiOptions};
use sky_vfs::Vfs;
use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

#[derive(Parser, Debug)]
#[command(about = "Skyforge mesh viewer")]
struct Args {
    /// Skyrim `Data` directory; every `Skyrim - *.bsa` in it is mounted.
    #[arg(
        long,
        required_unless_present = "instance",
        conflicts_with = "instance"
    )]
    data: Option<PathBuf>,
    /// Start from a `skyforge-launcher` instance (its name, or the path of
    /// its folder) instead of `--data`: its Data folder with the profile's
    /// enabled mods and Overwrite over it, the profile's plugins, INI and
    /// saves folder.
    #[arg(long)]
    instance: Option<String>,
    /// The instance's profile (default: the instance's default profile).
    #[arg(long, requires = "instance")]
    profile: Option<String>,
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
    /// Start camera position for `--worldspace` in game units (the eye),
    /// e.g. `--pos 19000 -10600 -4300`; its cell is the start cell unless
    /// `--at` is given. With `--cell`, where in the cell the player starts.
    #[arg(long, num_args = 3, value_names = ["X", "Y", "Z"], allow_negative_numbers = true)]
    pos: Option<Vec<f32>>,
    /// Cells loaded around the camera per side, as the original's
    /// `uGridsToLoad` (odd; 5 loads a 5×5 grid).
    #[arg(long, default_value_t = 5)]
    grids_to_load: u32,
    /// Do not draw landscape grass.
    #[arg(long)]
    no_grass: bool,
    /// Camera yaw and pitch in degrees at the start of `--worldspace` or
    /// `--cell` (yaw 0 looks east, 90 north), for screenshots.
    #[arg(long, num_args = 2, value_names = ["YAW", "PITCH"], allow_negative_numbers = true)]
    look: Option<Vec<f32>>,
    /// Present without waiting for the display (for timing runs).
    #[arg(long)]
    no_vsync: bool,
    /// Distance where grass starts to fade out, as the original's
    /// `fGrassStartFadeDistance`.
    #[arg(long, default_value_t = sky_render::grass::DEFAULT_GRASS_FADE_START)]
    grass_fade_distance: f32,
    /// Grid spacing of the grass, as the original's `iMinGrassSize`
    /// (larger: thinner grass).
    #[arg(long, default_value_t = sky_world::grass::DEFAULT_MIN_GRASS_SIZE)]
    grass_size: f32,
    /// `plugins.txt` listing extra plugins for `--cell`/`--worldspace` (`*Name` is active).
    #[arg(long, conflicts_with = "instance")]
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
    /// cell's XCLW height. Off by default: every vanilla flagged interior
    /// has XCLW 0, which floods many of them (#36).
    #[arg(long)]
    interior_water_planes: bool,
    /// Debug: hide BSWaterShaderProperty meshes (streams, pools), drawn
    /// with the default water type by default.
    #[arg(long)]
    no_nif_water: bool,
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
    /// Debug: fade to this weather (EditorID) at frame `--weather-at`.
    #[arg(long, requires = "weather_at")]
    weather_to: Option<String>,
    /// Frame for `--weather-to`.
    #[arg(long)]
    weather_at: Option<u64>,
    /// Debug: `--weather-to` fades accelerated (`fWeatherTransAccel`).
    #[arg(long)]
    weather_fast: bool,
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
    /// Do not prefetch the destinations of nearby load doors: going
    /// through one fades out while the destination loads.
    #[arg(long)]
    no_prefetch: bool,
    /// Start in third person (F switches, as does the mouse wheel): the
    /// player's body is drawn, played by its own behavior graph. First
    /// person is the default, as in the game.
    #[arg(long)]
    third_person: bool,
    /// The third-person camera's zoom at the start: 0 nearest, 1
    /// farthest.
    #[arg(long, default_value_t = 0.5)]
    camera_zoom: f32,
    /// Start flying instead of walking (N toggles).
    #[arg(long)]
    fly: bool,
    /// Do not run the actors' AI (it runs with scripts): NPCs stand where
    /// their records place them.
    #[arg(long)]
    no_ai: bool,
    /// Do not draw distant LOD: nothing shows beyond the loaded cells.
    #[arg(long)]
    no_lod: bool,
    /// Do not open a sound device: sound is still mixed, into nothing
    /// (also the case when the device fails to open or the viewer is
    /// built without the `audio-device` feature).
    #[arg(long)]
    no_audio: bool,
    /// Where quicksaves (F5/F9) and autosaves (on going through a load
    /// door) are kept (default: `saves`, or the instance's saves folder).
    #[arg(long)]
    save_dir: Option<PathBuf>,
    /// Press F5 (quicksave) at this presented frame (for timing runs).
    #[arg(long)]
    quicksave_at: Option<u64>,
    /// Press F9 (quickload) at this presented frame (for timing runs).
    #[arg(long)]
    quickload_at: Option<u64>,
    /// Do not autosave when going through a load door.
    #[arg(long)]
    no_autosave: bool,
    /// Go through the load door nearest the player at this presented
    /// frame, as if activated (for smoke runs of doors and autosaves).
    #[arg(long)]
    door_at: Option<u64>,
    /// Do not run the menus (`Interface/*.swf` through Ruffle): no HUD,
    /// notifications or message boxes (they are logged instead).
    #[arg(long)]
    no_ui: bool,
    /// Run the base game's menus even where a mod replaces them
    /// (`Interface/*.swf` from loose files or mod archives). By default a
    /// mod's menu runs, under a script budget: one that fails to load or
    /// whose script runs past the budget falls back to the base game's.
    #[arg(long)]
    no_modded_menus: bool,
    /// Show a message box with this text once the menus are up (for smoke
    /// runs of the message box and its input).
    #[arg(long)]
    ui_message: Option<String>,
    /// Start talking to this actor once the scripts and menus are up:
    /// its reference's form id in hex, load-order byte first, as the
    /// log's `activate` lines show it (for smoke runs of dialogue).
    #[arg(long, value_parser = parse_hex)]
    talk_to: Option<u32>,
    /// With `--talk-to`: choose the topic at this position of the list
    /// (from 0) the first time it shows.
    #[arg(long, requires = "talk_to")]
    talk_topic: Option<usize>,
    /// How hard fights are: novice, apprentice, adept, expert, master or
    /// legendary (what the player deals and takes, as the original's
    /// setting).
    #[arg(long, default_value = "adept")]
    difficulty: sky_game::combat::Difficulty,
    /// Put this in the player's inventory at the start: a weapon, armor,
    /// ammunition, ingredient, soul gem or potion by editor id,
    /// `EDID[:COUNT]` (repeatable), e.g. `--give IronArrow:40`.
    #[arg(long, value_parser = sky_game::player::parse_give)]
    give: Vec<(String, u32)>,
    /// Equip this at the start (editor id, repeatable); given first when
    /// not carried.
    #[arg(long)]
    equip: Vec<String>,
    /// Equip this one-handed weapon in the left hand at the start (editor
    /// id); given first when not carried (a second when the right hand
    /// holds the same one).
    #[arg(long)]
    equip_left: Option<String>,
    /// Put a spell in the player's right hand at the start, by editor id
    /// (`--spell Firebolt`); it learns it if it has to. R (or `--act
    /// N:cast` and `N:release`) casts it.
    #[arg(long)]
    spell: Option<String>,
    /// The same for the left hand (Q, or `castleft` and `releaseleft`).
    #[arg(long)]
    spell_left: Option<String>,
    /// Put a shout in the player's voice slot at the start, by editor id
    /// (`--shout UnrelentingForceShout`), its words learned and
    /// unlocked. Z (or `--act N:shout` and `N:shoutrelease`) shouts it.
    #[arg(long)]
    shout: Option<String>,
    /// Give the player a perk at the start, by editor id (repeatable:
    /// `--perk Armsman00 --perk Backstab`).
    #[arg(long)]
    perk: Vec<String>,
    /// Debug: set a global variable at the start, `EDID=VALUE`
    /// (repeatable; `--global DecapitationChance=100` makes every
    /// decapitating killmove the tree allows behead, for screenshots).
    #[arg(long, value_parser = parse_global)]
    global: Vec<(String, f32)>,
    /// Debug: after `--give`, improve each weapon and armor carried once
    /// at the load order's grindstones and workbenches, and mix the
    /// ingredients carried into a potion (for smoke runs of crafting with
    /// `--inventory-at`).
    #[arg(long)]
    craft_smoke: bool,
    /// Start with a bounty, `FACTION:GOLD` by the faction's editor id
    /// (repeatable; `--bounty CrimeFactionWhiterun:40`): its guards come
    /// to arrest the player.
    #[arg(long, value_parser = sky_game::player::parse_bounty)]
    bounty: Vec<(String, u32)>,
    /// Have the player act at a presented frame, `FRAME:ACT` (repeatable;
    /// for smoke runs of fights): attack, power, left, dual, dualpower
    /// (the left hand and both with a weapon in each), block, unblock, draw,
    /// loose, weapon (the next one carried), face (turn to the nearest
    /// actor fighting the player, else to `--meet-ref`), provoke (the nearest armed actor
    /// attacks the player), meet (the player is put `--meet-distance`
    /// from it), torch (the L key), cast and release (the right hand's
    /// spell or the staff), castleft and releaseleft, spell (the next
    /// one known), sneak (the left Ctrl key), behind (the player is
    /// put `--meet-distance` behind the nearest armed actor), ready (H),
    /// walk (Caps Lock), forward and sprint (hold W, with Shift), stop
    /// (let go of the movement keys), jump, view (F), or shout and
    /// shoutrelease (Z).
    #[arg(long, value_parser = sky_game::player::parse_act)]
    act: Vec<(u64, sky_game::player::Act)>,
    /// How far from the actor `--act N:meet` puts the player, in units.
    #[arg(long, default_value_t = 200.0)]
    meet_distance: f32,
    /// Have `--act N:meet`, `provoke` and `behind` pick this actor (a
    /// placed reference, its form id in hex) instead of the nearest armed
    /// one.
    #[arg(long, value_parser = parse_hex)]
    meet_ref: Option<u32>,
    /// Write the presented frames with these numbers to `--screenshot`
    /// (with more than one, the frame number goes into the file name).
    #[arg(long, requires = "screenshot", num_args = 1..)]
    screenshot_at: Vec<u64>,
    /// PNG file for `--screenshot-at`.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Open the inventory menu at this presented frame, on its item list
    /// (for smoke runs).
    #[arg(long)]
    inventory_at: Option<u64>,
    /// Open the skills menu at this presented frame (for smoke runs; with
    /// `--player-xp`, the level-up menu comes up over it).
    #[arg(long)]
    skills_at: Option<u64>,
    /// Give the player this much experience at the start (a level-up
    /// waits once it reaches the next level's cost; for smoke runs).
    #[arg(long)]
    player_xp: Option<f32>,
    /// Debug: start the player at this level (leveled lists and encounter
    /// zones follow it).
    #[arg(long)]
    player_level: Option<u16>,
    /// Open the container menu on this reference (a chest or a body) once
    /// the scripts and menus are up: its form id in hex, as `--talk-to`
    /// (for smoke runs).
    #[arg(long, value_parser = parse_hex)]
    open_container: Option<u32>,
    /// Open the barter menu with this vendor (a placed actor) once the
    /// scripts and menus are up: its form id in hex, as `--talk-to` (for
    /// smoke runs).
    #[arg(long, value_parser = parse_hex)]
    barter_with: Option<u32>,
    /// Activate this locked door or container once the scripts and menus
    /// are up (its key, or the lockpicking menu; `--give Lockpick:5`
    /// gives picks): its form id in hex, as `--talk-to` (for smoke runs).
    #[arg(long, value_parser = parse_hex)]
    lockpick: Option<u32>,
    /// Use this workbench (a forge, grindstone, workbench, alchemy lab
    /// or arcane enchanter reference) once the scripts and menus are up:
    /// its form id in hex, as `--talk-to` (for smoke runs and
    /// screenshots of the crafting menu).
    #[arg(long, value_parser = parse_hex)]
    craft: Option<u32>,
    /// Take a marker of this furniture reference (a chair, a bed, a
    /// woodchopping block) once its cell's furniture is known: its form
    /// id in hex, 0 for the nearest chair (for smoke runs and
    /// screenshots of the player's furniture).
    #[arg(long, value_parser = parse_hex)]
    sit: Option<u32>,
    /// Read this book (a `BOOK`, given when the player has none) from
    /// the inventory once the scripts and menus are up: its form id in
    /// hex, as `--talk-to` (for smoke runs and screenshots).
    #[arg(long, value_parser = parse_hex)]
    read: Option<u32>,
    /// Pickpocket this actor once the scripts and menus are up: its form
    /// id in hex, as `--talk-to` (for smoke runs).
    #[arg(long, value_parser = parse_hex)]
    pickpocket: Option<u32>,
    /// Press a menu key at a presented frame, `FRAME:KEY` (repeatable;
    /// `--ui-key-at 400:tab` leaves an item menu): for smoke runs of the
    /// menus.
    #[arg(long, value_parser = sky_game::ui::parse_ui_key_at)]
    ui_key_at: Vec<(u64, sky_ui::UiKey)>,
}

/// `--give`, `--equip`, `--spell`, `--spell-left`, `--perk` and
/// `--bounty`.
struct Gifts {
    give: Vec<(String, u32)>,
    equip: Vec<String>,
    equip_left: Option<String>,
    /// By hand ([`sky_runtime::magic::HAND_LEFT`] first).
    spells: [Option<String>; 2],
    shout: Option<String>,
    perks: Vec<String>,
    /// `--global`.
    globals: Vec<(String, f32)>,
    bounties: Vec<(String, u32)>,
    /// `--craft-smoke`.
    craft: bool,
}

/// How much of its walking pace the player keeps while sneaking.
const SNEAK_SPEED: f32 = 0.8;

/// The light of a spell in flight or held, and of a light spell.
const SPELL_LIGHT: (Vec3, f32) = (Vec3::new(1.0, 0.6, 0.3), 350.0);
const MAGELIGHT: (Vec3, f32) = (Vec3::new(0.8, 0.9, 1.0), 900.0);
/// Damage of small spell blows (a stream's, by the frame) summed before
/// a line is logged.
const STREAM_LOG: f32 = 10.0;

/// Frames whose times `--max-frames` runs report.
const FRAME_TIMES: usize = 300;

/// Saving and loading (see [`sky_game::saves`]).
struct Saves {
    dir: PathBuf,
    autosave: bool,
    /// A save being written on a worker.
    writing: Option<Receiver<Result<Written, String>>>,
    /// A save being loaded on a worker.
    loading: Option<Receiver<Result<Loaded, String>>>,
    /// What may run when (see [`saves::Flow`]).
    flow: saves::Flow<PendingSave, Loaded>,
    save_at: Option<u64>,
    load_at: Option<u64>,
    /// `--door-at`.
    door_at: Option<u64>,
    /// Frames spent showing the references again after a load, and the
    /// longest script frame among them (logged when done).
    reshow: Option<(u32, Duration)>,
}

/// A save captured while another was being written.
struct PendingSave {
    save: sky_save::SaveGame,
    path: PathBuf,
    snapshot: Duration,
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

/// Frames whose game-side time is kept for the exit report.
const TICK_TIMES: usize = 8192;

/// What the AI cost over the run, for the exit report.
#[derive(Default)]
struct AiPerf {
    frames: u64,
    total: Duration,
    worst: Duration,
    actors: usize,
    most_actors: usize,
    paths: usize,
    moved: usize,
    visits: usize,
    away: usize,
}

impl AiPerf {
    fn add(&mut self, s: &LiveStats) {
        self.frames += 1;
        self.total += s.time;
        self.worst = self.worst.max(s.time);
        self.actors = s.tick.actors;
        self.most_actors = self.most_actors.max(s.tick.actors);
        self.paths += s.tick.paths;
        self.moved += s.moved;
        self.visits += s.visits;
        self.away = s.away;
    }

    fn report(&self) -> String {
        let mean = self.total.as_secs_f64() * 1e3 / self.frames.max(1) as f64;
        format!(
            "ai: {} frames, {mean:.3} ms mean, {:.3} ms worst; {} actors at exit ({} most), \
             {} paths, {} moved to another space, {} visits, {} away",
            self.frames,
            self.worst.as_secs_f64() * 1e3,
            self.actors,
            self.most_actors,
            self.paths,
            self.moved,
            self.visits,
            self.away
        )
    }
}

/// A worldspace's climate and weather with its dome models and textures.
type ReadSky = Arc<(SkyData, SkyAssets)>;

/// A worldspace's sky: its records and assets read on a worker, kept for
/// every later visit.
enum SkySlot {
    Loading(Receiver<Result<Option<ReadSky>, String>>),
    /// `None`: the worldspace has no climate.
    Ready(Option<ReadSky>),
    Failed,
}

/// The viewer's side of the weather: the state when no runtime keeps it,
/// and what the place the camera is in allows.
#[derive(Default)]
struct WeatherView {
    /// The weather state without a runtime (`--no-scripts`).
    state: sky_world::weather_state::WeatherState,
    /// Worldspace and cell the weather lists below are of.
    place: Option<(GlobalFormId, i32, i32)>,
    choices: Vec<sky_world::weather::ClimateWeather>,
    /// Entered a worldspace: a weather it does not allow goes at once.
    settle: bool,
    /// The weather list changed since the last roll.
    arrived: bool,
    /// `--weather`, forced when the first sky shows.
    forced: Option<String>,
    /// `--weather-to` and `--weather-at`.
    to: Option<(String, u64)>,
    /// `--weather-fast`.
    fast: bool,
    /// `fWeatherTransAccel`, read once.
    accel: Option<f32>,
}

/// Starts reading the sky of `ws` on a worker.
fn spawn_sky(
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

/// A trip through a load door, for the timing log.
struct TripLog {
    pressed: Instant,
    /// When the destination swapped in, and whether it was prefetched.
    swapped: Option<(Instant, bool)>,
    first_frame: bool,
}

/// The crosshair prompt is picked again at least this often while the
/// view stands still.
const PROMPT_REFRESH: Duration = Duration::from_millis(250);

/// How often the game ticks while the window gets no redraws (hidden or
/// occluded); four of these without a redraw count as hidden.
const HIDDEN_TICK: Duration = Duration::from_millis(16);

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

/// What the default processing of an activation did, for the log.
fn describe(action: &DefaultAction) -> String {
    match action {
        DefaultAction::None => "nothing".into(),
        DefaultAction::Blocked => "blocked by script".into(),
        DefaultAction::Locked { level } => {
            format!("locked ({})", sky_game::names::lock_level_name(*level))
        }
        DefaultAction::Opened => "opened".into(),
        DefaultAction::Closed => "closed".into(),
        DefaultAction::Teleport(t) => format!("load door to {:?}", t.destination),
        DefaultAction::Container => "container".into(),
        DefaultAction::Talk => "talk".into(),
        DefaultAction::PickUp => "pick up".into(),
        DefaultAction::Read => "read".into(),
        DefaultAction::UseFurniture => "furniture (not used yet)".into(),
        DefaultAction::Harvest => "harvest (not yet)".into(),
    }
}

/// `c` darkened by fade level `level`.
fn faded_color(c: wgpu::Color, level: f32) -> wgpu::Color {
    let k = f64::from((1.0 - level).clamp(0.0, 1.0));
    wgpu::Color {
        r: c.r * k,
        g: c.g * k,
        b: c.b * k,
        a: c.a,
    }
}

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
    /// The water types water activators name.
    water_types: Vec<(u64, Arc<sky_render::WaterStyle>)>,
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
    /// The game clock (the sky's while in a worldspace with one).
    clock: SkyClock,
    /// Emittance sources of the placed references, resolved.
    emitters: sky_game::emittance::Emitters,
    /// Seconds of frame time so far: drives actor animation.
    anim_clock: f64,
    /// When the activate key was pressed, until handled.
    activate: Option<Instant>,
    /// What the fight keys (and `--act`) asked for, until handled.
    acts: Vec<Act>,
    /// `--act`, by frame.
    act_script: Vec<(u64, Act)>,
    /// `--meet-distance`.
    meet_distance: f32,
    /// `--meet-ref`.
    meet_ref: Option<GlobalFormId>,
    /// `--give` and `--equip`, until the scripts run.
    gifts: Option<Gifts>,
    /// Trespass, alarms and arrests.
    law: sky_game::crime::Law,
    /// What the HUD says of bounties (the game settings' texts, read with
    /// the string tables).
    crime_texts: sky_game::crime::CrimeTexts,
    /// Bounty notices raised before the string tables were read.
    held_notices: sky_game::crime::HeldNotices,
    /// The player sneaks (as the fight has it).
    sneaking: bool,
    /// Whether the log last said the sneaking player was detected.
    stealth_shown: Option<bool>,
    /// Lights of spells this frame.
    spell_lights: Vec<PointLight>,
    /// Stream damage dealt and taken, not logged yet.
    stream_damage: [f32; 2],
    /// The impacts blows resolve to, read on first use.
    impacts: Option<sky_game::impacts::Impacts>,
    /// The sprays and blood the blows left.
    hit_effects: sky_game::hit_effects::HitEffects,
    /// `--difficulty`.
    difficulty: sky_game::combat::Difficulty,
    /// The player's death and the load after it.
    death: sky_game::player::Death,
    /// `fPlayerDeathReloadTime`, once the world is known.
    death_reload: Option<f32>,
    /// The wait after the death is over: load the last save this frame.
    reload_after_death: bool,
    total_frames: u64,
    max_frames: Option<u64>,
    /// Milliseconds between the last redraws.
    frame_times: VecDeque<f32>,
    /// Milliseconds the last frames took to draw (`--no-vsync` only).
    render_times: VecDeque<f32>,
    /// `--no-vsync` off.
    vsync: bool,
    /// `--grass-fade-distance`.
    grass_fade: f32,
    /// `--look`, radians applied when the worldspace opens.
    look: Option<(f32, f32)>,
    /// `--pos`, the camera position applied when the worldspace opens.
    start_pos: Option<Vec3>,
    first_frame: bool,
    all_resident: bool,
    cell: Option<String>,
    /// Worldspace being opened on a worker thread.
    pending_exterior: Option<Receiver<Result<ExteriorSetup>>>,
    /// The space the camera is in and the load doors out of it.
    travel: Option<Travel>,
    world: Option<Arc<sky_world::World<'static>>>,
    stream_config: StreamConfig,
    water_options: WaterOptions,
    prefetch: bool,
    /// `--weather` for the starting worldspace's sky.
    weather: Option<String>,
    /// The current worldspace's climate and weather.
    sky: Option<Sky>,
    /// Its assets, uploaded on the first frame after it is set.
    sky_assets: Option<ReadSky>,
    sky_loaded: bool,
    /// Worldspace of `sky`.
    sky_ws: Option<GlobalFormId>,
    /// Weather: what is shown and where it is going.
    weather_view: WeatherView,
    /// Skies by worldspace.
    skies: HashMap<GlobalFormId, SkySlot>,
    /// Display names, read on a worker.
    names: Option<Names>,
    pending_names: Option<Receiver<(Names, Vec<String>)>>,
    /// The crosshair's activate prompt.
    prompt: Option<String>,
    /// The view the prompt was picked for, and when.
    prompt_view: Option<(Vec3, f32, f32, Instant)>,
    /// A load door to go through this frame.
    teleport: Option<(Teleport, Instant)>,
    trip: Option<TripLog>,
    grid_logged: bool,
    clear: wgpu::Color,
    gfx: Option<Gfx>,
    scene: Option<Scene>,
    placeholder: Scene,
    camera: FlyCamera,
    /// Collision layers and movement values, from the setup.
    physics: Option<PhysicsData>,
    /// Whether the actors' AI runs (scripts on and no `--no-ai`).
    ai_on: bool,
    ai: Option<LiveAi>,
    ai_perf: AiPerf,
    /// Wall time of each frame's game side (player, travel, scripts, AI).
    /// The last [`TICK_TIMES`] frames' game-side time.
    tick_times: VecDeque<Duration>,
    /// Held actors shown on the host's timeout, so far.
    held_timeouts: usize,
    /// The collision world and the walking player (cells and worldspaces).
    rig: Option<Rig>,
    /// Start flying (`--fly`).
    start_flying: bool,
    /// Space pressed while walking, until the next physics frame.
    jump: bool,
    framed: bool,
    input: MoveInput,
    looking: bool,
    /// Which keys the menus have, until released.
    keys: KeyRouter,
    torch: bool,
    last: Instant,
    /// When the window last got a `RedrawRequested`.
    last_redraw: Instant,
    title_at: Instant,
    frames: u32,
    failures_logged: usize,
    failures_logged_cells: usize,
    /// [`Travel::failure_count`] already logged.
    travel_failures_logged: usize,
    /// Distant LOD (off with `--no-lod`).
    lod: LodView,
    /// Sound: ambience, music, footsteps and the scripts' sounds.
    audio: Option<GameAudio<Engine>>,
    audio_backend: Backend,
    /// The player's footfalls while it has no graph to raise them.
    strides: sky_game::audio::strides::Strides,
    /// First or third person (F, the mouse wheel), and the zoom
    /// ([`sky_game::view`]).
    view: sky_game::view::View,
    /// The third-person camera's and the view model's settings.
    camera_settings: sky_game::view::CameraSettings,
    /// The player's weapons are out (H, or an attack).
    player_drawn: bool,
    /// Walking instead of running (Caps Lock).
    walk_toggle: bool,
    /// The player's body and its graph.
    player_body: PlayerBodyView,
    saves: Saves,
    /// The menus over the frame; none until the VFS is known, or with
    /// `--no-ui` or after they failed to load.
    ui: Option<UiLayer>,
    ui_on: bool,
    ui_options: UiOptions,
    /// The game's `Data` directory (the base game's menus are read from
    /// its `Skyrim - Interface.bsa`).
    data_dir: PathBuf,
    /// `--ui-message`, shown once the menus are up.
    ui_message: Option<String>,
    /// The conversation the player is in.
    talk: Option<Talk>,
    /// `--talk-to` and `--talk-topic`, until done.
    talk_to: Option<GlobalFormId>,
    talk_topic: Option<usize>,
    /// The actor the player activated this frame, to talk to.
    talk_request: Option<GlobalFormId>,
    /// The player's items: pickups, the item menus, carry weight.
    items: sky_game::item_menus::ItemsView,
    /// What the player activated this frame that is an item, a
    /// container or a body.
    item_activation: Option<(GlobalFormId, DefaultAction)>,
    /// I was pressed: the inventory menu opens.
    inventory_request: bool,
    /// The skills and level-up menus.
    progression: sky_game::progression_menus::ProgressionMenus,
    /// K was pressed: the skills menu opens.
    skills_request: bool,
    /// `--skills-at`, until done.
    skills_at: Option<u64>,
    /// `--player-xp` and `--player-level`, until given.
    start_progression: Option<(Option<u16>, Option<f32>)>,
    /// `--inventory-at` and `--open-container`, until done.
    inventory_at: Option<u64>,
    /// Keys the smoke run presses in the menus: frame, key, down.
    ui_keys_at: Vec<(u64, sky_ui::UiKey, bool)>,
    open_container: Option<GlobalFormId>,
    /// `--barter-with`, until done.
    barter_with: Option<GlobalFormId>,
    /// A locked door or container the player activated (or
    /// `--lockpick`): its key opens it, or the lockpicking menu.
    lock_activation: Option<GlobalFormId>,
    /// The lock being picked ([`sky_game::lockpicking`]).
    lockpicking: Option<sky_game::lockpicking::Lockpicking>,
    /// A workbench the player activated (or `--craft`): its crafting
    /// menu opens.
    bench_activation: Option<GlobalFormId>,
    /// The furniture the player asked for, is on or gets up from
    /// ([`sky_game::player_furniture`]).
    furniture: sky_game::player_furniture::PlayerFurniture,
    /// The bench whose crafting menu is open
    /// ([`sky_game::crafting_menu`]).
    crafting: Option<sky_game::crafting_menu::CraftingSession>,
    /// The crafting menu's texts, read once.
    craft_texts: Option<sky_game::crafting_menu::MenuTexts>,
    /// `--craft`: the player is put at the bench when its menu opens.
    craft_flag: bool,
    /// Lockpicking's texts and the lock's and pick's models, read once.
    lock_texts: Option<sky_game::lockpicking::LockTexts>,
    lock_models: Option<(String, String)>,
    /// `--read`: a book to read once the menus are up.
    read_request: Option<GlobalFormId>,
    /// The book being read ([`sky_game::books`]).
    reading: Option<sky_game::books::Reading>,
    /// Reading's texts and the papers (a book's, a note's), read once.
    book_texts: Option<sky_game::books::BookTexts>,
    book_paper: [Option<Option<sky_game::books::Rgba>>; 2],
    /// A living actor the player activated sneaking (or `--pickpocket`):
    /// its pockets open.
    pickpocket_request: Option<GlobalFormId>,
    /// The generator that places sweet spots.
    lock_random: u64,
    /// The game's language (`sLanguage` of `--ini`; `ENGLISH` without):
    /// its strings and interface translations are used.
    language: String,
    /// The mouse cursor in window pixels.
    cursor: (f64, f64),
    /// `--screenshot-at` and `--screenshot`.
    screenshot: Option<(Vec<u64>, PathBuf)>,
    error: Option<anyhow::Error>,
}

/// A conversation and what the menu shows of it.
struct Talk {
    conversation: Conversation,
    /// The topics listed, in the menu's order.
    choices: Vec<sky_runtime::TopicChoice>,
    /// The voice of the line being said.
    voice: Option<sky_audio::VoiceId>,
}

/// The player's actor base (`Player`, `NPC_`).
const PLAYER_BASE: u32 = sky_game::player_body::PLAYER_BASE;

/// The player's body ([`sky_game::player_body`]): its graph's project
/// being read, and the gear the body in the scene was made with.
#[derive(Default)]
struct PlayerBodyView {
    loading: Option<Receiver<Option<Arc<sky_hkx::graph::Project>>>>,
    tried: bool,
    shown: Option<Option<sky_game::combat::Gear>>,
    scale: f32,
    last_feet: Option<Vec3>,
    /// The first person project and skeleton's camera node being read,
    /// and the gear the view model in the scene was made with.
    view_loading: Option<Receiver<ViewModelAssets>>,
    view_tried: bool,
    view_shown: Option<Option<sky_game::combat::Gear>>,
    /// The first person skeleton's camera node at rest (model space).
    view_camera: Vec3,
}

/// What the view model needs read: the first person project and its
/// skeleton's camera node at rest.
type ViewModelAssets = Option<(Arc<sky_hkx::graph::Project>, Vec3)>;

/// What is under `feet` for a footstep's sound: the landscape, or a
/// placed object's Havok material.
fn ground_under(world: &sky_physics::CollisionWorld, feet: Vec3) -> sky_game::audio::Ground {
    use sky_game::audio::Ground;
    match world.ground_hit_below(feet + Vec3::Z * 40.0, 120.0) {
        Some(h) => match (h.surface, h.material) {
            (sky_physics::HitSurface::Terrain(_), _) => Ground::Land,
            (_, Some(m)) => Ground::Havok(m),
            _ => Ground::Unknown,
        },
        None => Ground::Unknown,
    }
}

/// Frames an activated furniture's marker is waited for (its cell's
/// furniture is read on the AI's worker), and for `--sit`.
const SIT_WAIT: u32 = 30;
const SIT_WAIT_FLAG: u32 = 3000;

/// Height of a speaker's mouth over its feet, for where its voice comes
/// from (the head node's own position is not used yet).
const SPEAKER_MOUTH_HEIGHT: f32 = 110.0;

/// The sound, spray and blood of each blow that landed: its impact
/// (`sky_game::impacts`) from what struck and what was struck, placed at
/// the wound (`sky_game::hit_effects`). Blood lands on the ground past the
/// target and on a wall behind it; none for a blocked blow or one on an
/// actor that does not bleed.
#[allow(clippy::too_many_arguments)]
fn blow_effects(
    blows: &[sky_game::combat::Blow],
    at: &dyn Fn(GlobalFormId) -> Option<Vec3>,
    rt: &Runtime,
    impacts: &mut sky_game::impacts::Impacts,
    fx: &mut sky_game::hit_effects::HitEffects,
    vfs: Option<&Vfs>,
    collision: Option<&CollisionWorld>,
    mut audio: Option<&mut GameAudio<Engine>>,
) {
    use sky_game::combat::BlowKind;
    use sky_game::hit_effects::{BLOOD_REACH, HitSpot, WALL_REACH, wound};
    use sky_game::impacts::Striker;
    for b in blows {
        if matches!(b.outcome, sky_runtime::actor_values::HitOutcome::Ignored) {
            continue;
        }
        let striker = match (b.kind, b.source) {
            (BlowKind::Melee | BlowKind::Shot, Some(w)) => Striker::Weapon(w),
            (BlowKind::Melee, None) => Striker::Unarmed,
            (BlowKind::Bash, Some(w)) => Striker::Bash(w),
            _ => continue,
        };
        let (Some(from), Some(to)) = (at(b.attacker), at(b.target)) else {
            continue;
        };
        let Some(impact) = impacts.blow(
            striker,
            rt.actor_race(b.attacker),
            rt.actor_race(b.target),
            b.blocked_with,
        ) else {
            continue;
        };
        let (at_wound, out) = wound(from, to);
        if let (Some(a), Some(sound)) = (audio.as_deref_mut(), impact.sound) {
            a.play_at(sound, at_wound);
        }
        let spray = match (&impact.model, vfs) {
            (Some(m), Some(v)) => {
                let addons = impacts.addons();
                fx.spray_of(m, &addons, |p| v.read(p).ok().map(|b| b.into_owned()))
            }
            _ => Arc::from([]),
        };
        let decal = impact
            .decal
            .as_ref()
            .filter(|_| !b.blocked && rt.bleeds(b.target))
            .map(|d| {
                (
                    Arc::<str>::from(sky_render::decal::decal_key(
                        &d.diffuse,
                        d.normal.as_deref(),
                    )),
                    d.data,
                )
            });
        let mut surfaces = Vec::new();
        if decal.is_some()
            && let Some(c) = collision
        {
            // Through the target, the way the blow went.
            let past = at_wound - out * (2.0 * sky_game::hit_effects::WOUND_DEPTH + BLOOD_REACH);
            if let Some(g) = c.ground_hit_below(past, 2.0 * sky_game::hit_effects::WOUND_HEIGHT) {
                surfaces.push((Vec3::new(past.x, past.y, g.z), Vec3::Z));
            }
            if let Some(t) = c.world_ray(past, -out, WALL_REACH) {
                surfaces.push((past - out * t, out));
            }
        }
        if b.attacker == rt.player() || b.target == rt.player() {
            eprintln!(
                "impact: {} ({} spray systems, {} blood decals)",
                impact.edid,
                spray.len(),
                if decal.is_some() { surfaces.len() } else { 0 }
            );
        }
        fx.spawn(&HitSpot {
            at: at_wound,
            normal: out,
            spray,
            decal,
            surfaces,
        });
    }
}

/// `--global EDID=VALUE`.
fn parse_global(s: &str) -> Result<(String, f32), String> {
    let (name, value) = s.split_once('=').ok_or("expected EDID=VALUE")?;
    let value: f32 = value.trim().parse().map_err(|e| format!("{value}: {e}"))?;
    Ok((name.trim().to_owned(), value))
}

fn parse_hex(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| e.to_string())
}

/// The viewer's distant LOD: the stream of the worldspace the camera is
/// in (kept across worldspaces drawing the same LOD, e.g. `Tamriel` and
/// `WhiterunWorld`), none in interiors.
struct LodView {
    on: bool,
    stream: Option<LodStream>,
    /// The worldspace the stream was picked for.
    space: Option<GlobalFormId>,
    /// When the stream was opened or last moved, until it settled.
    since: Option<Instant>,
    failures_logged: usize,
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
        config.present_mode = if self.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        // For `--screenshot`.
        if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface.configure(&gpu.device, &config);
        let renderer = Renderer::new(&gpu, view_format, self.space);
        if !renderer.bc_supported {
            eprintln!("warning: adapter lacks BC textures; decoding them on the CPU");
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
        let mut setup = match rx.try_recv() {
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
        self.physics = Some(setup.physics);
        // `--pos` puts the player elsewhere in the cell (for screenshots).
        if let Some(p) = self.start_pos {
            setup.spawn.position = p;
        }
        self.camera.position = setup.spawn.position;
        self.camera.yaw = setup.spawn.yaw;
        if let Some((yaw, pitch)) = self.look {
            self.camera.yaw = yaw.to_radians();
            self.camera.pitch = pitch.to_radians();
        }
        self.camera.speed = 400.0;
        self.spawn = Some(setup.spawn);
        // The AI reads the actors' behavior graphs through it.
        self.vfs = Some(Arc::clone(&setup.vfs));
        // Before the cell loads: the host holds its actors for the AI.
        self.start_ai(&setup.world, setup.physics);
        match self.scripts.as_mut() {
            Some(sc) => {
                // The host shows the references and the lights.
                self.lighting.points.clear();
                sc.start(Arc::clone(&setup.world), Arc::clone(&setup.vfs));
                sc.host.cell_loaded(CellKey::Interior, setup.refs);
            }
            None => self.instances = setup.instances,
        }
        // The cell is shown above (by the host, or as instances when the
        // scene is created); travel takes it from here.
        self.travel = Some(Travel::in_interior(
            Arc::clone(&setup.world),
            self.travel_config(),
            setup.interior,
        ));
        self.start_names(&setup.world, &setup.vfs);
        self.world = Some(setup.world);
        self.vfs = Some(setup.vfs);
        self.start_audio();
        self.ensure_ui();
        self.water_plane = setup.water;
        self.mesh_water = setup.mesh_water.filter(|_| self.draw_nif_water);
        if self.draw_nif_water {
            self.water_types = setup.water_types;
        }
    }

    fn travel_config(&self) -> TravelConfig {
        TravelConfig {
            threads: self.threads,
            stream: self.stream_config,
            water: self.water_options,
            scripted: self.scripts.is_some(),
            prefetch: self.prefetch,
            ..TravelConfig::default()
        }
    }

    /// Reads the plugins' string tables on a worker, and the activation
    /// reach (`fActivatePickLength`).
    fn start_names(&mut self, world: &Arc<sky_world::World<'static>>, vfs: &Arc<Vfs>) {
        let reach = sky_game::pick::activate_reach(world);
        eprintln!("activate: reach {reach:.0} units (fActivatePickLength)");
        if let Some(sc) = self.scripts.as_mut() {
            sc.host.set_activate_reach(reach);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (world, vfs) = (Arc::clone(world), Arc::clone(vfs));
        let language = self.language.to_ascii_lowercase();
        std::thread::spawn(move || {
            let _ = tx.send(Names::load(&world, &vfs, &language));
        });
        self.pending_names = Some(rx);
    }

    fn poll_names(&mut self) {
        let Some(rx) = &self.pending_names else {
            return;
        };
        match rx.try_recv() {
            Ok((names, problems)) => {
                eprintln!("names: string tables of {} plugins", names.plugins());
                for p in problems {
                    eprintln!("names: {p}");
                }
                if let Some(world) = &self.world {
                    self.crime_texts = sky_game::crime::CrimeTexts::read(&names, world);
                }
                self.names = Some(names);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => eprintln!("names: the string table thread died"),
        }
        self.pending_names = None;
    }

    /// Takes finished skies from their workers; the current worldspace's
    /// becomes the sky once ready.
    fn poll_skies(&mut self) {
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
            && let Some(SpaceKey::Exterior(ws)) = self.travel.as_ref().map(Travel::current)
        {
            self.enter_sky(ws);
        }
    }

    /// Starts reading the sky of `ws` unless known.
    fn want_sky(&mut self, ws: GlobalFormId, weather: Option<String>) {
        if self.skies.contains_key(&ws) {
            return;
        }
        let (Some(world), Some(vfs)) = (&self.world, &self.vfs) else {
            return;
        };
        let slot = spawn_sky(Arc::clone(world), Arc::clone(vfs), ws, weather);
        self.skies.insert(ws, slot);
    }

    /// Makes the sky of worldspace `ws` current when it is read; the clock
    /// carries over.
    fn enter_sky(&mut self, ws: GlobalFormId) {
        self.want_sky(ws, None);
        let Some(SkySlot::Ready(Some(read))) = self.skies.get(&ws) else {
            return;
        };
        let data = &read.0;
        eprintln!(
            "sky: climate {}, weather {}, hour {:.2}",
            data.climate.edid, data.weather.edid, self.clock.hour
        );
        self.sky = Some(Sky::new(data.clone(), self.clock));
        self.sky_assets = Some(Arc::clone(read));
        self.sky_loaded = false;
        self.sky_ws = Some(ws);
        self.weather_view.settle = true;
    }

    /// Leaves the current sky; the clock goes on without it.
    fn leave_sky(&mut self) {
        if let Some(sky) = self.sky.take() {
            self.clock = sky.clock;
        }
        self.sky_assets = None;
        self.sky_ws = None;
    }

    /// The camera arrived through a load door: lighting, sky and clear
    /// colour switch to the destination's (a door within the space only
    /// moves the camera).
    fn arrive(&mut self, a: Arrival) {
        let autosave = self.saves.flow.arrived();
        self.forget_furniture();
        self.camera.position = a.spawn.position;
        self.camera.yaw = a.spawn.yaw;
        if let Some(rig) = self.rig.as_mut()
            && rig.mode() == Mode::Walk
        {
            rig.teleport(a.spawn.position - Vec3::Z * EYE_HEIGHT);
        }
        // The blood and sprays stay with the space left behind.
        self.hit_effects.arrived(a.switched);
        if !a.switched {
            eprintln!("door: moved within {:?}", a.space);
            self.trip = None;
            return;
        }
        self.leave_sky();
        match a.space {
            SpaceKey::Interior(_) => {
                self.lighting = a.lighting.unwrap_or_default();
                self.lighting.points = a.lights;
                self.clear = CLEAR;
                self.camera.speed = 400.0;
            }
            SpaceKey::Exterior(ws) => {
                self.lighting = ExteriorStream::default_lighting();
                self.clear = EXTERIOR_CLEAR;
                self.camera.speed = 800.0;
                self.enter_sky(ws);
            }
        }
        self.grid_logged = false;
        self.failures_logged_cells = 0;
        eprintln!(
            "door: arrived in {:?} {:.2?} after E ({})",
            a.space,
            a.elapsed,
            if a.prefetched { "prefetched" } else { "cold" }
        );
        if let Some(t) = &mut self.trip {
            t.swapped = Some((Instant::now(), a.prefetched));
        }
        if autosave && self.saves.autosave {
            let path = saves::autosave_path(&self.saves.dir);
            self.save(path, "autosave");
        }
    }

    /// Activates the load door nearest the player (`--door-at`).
    fn nearest_door(&mut self) {
        let Some(sc) = self.scripts.as_ref() else {
            eprintln!("door: scripts are off; no doors known");
            return;
        };
        let at = self.camera.position;
        let Some((id, pos, link)) = sc
            .host
            .load_doors()
            .into_iter()
            .min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)))
        else {
            eprintln!("door: no load door shown");
            return;
        };
        eprintln!(
            "door: going through {:08x}, {:.0} units away",
            id.0,
            pos.distance(at)
        );
        let t = sky_runtime::Teleport {
            door: id,
            destination: link.door,
            position: link.position,
            rotation: link.rotation,
        };
        self.teleport = Some((t, Instant::now()));
        self.go();
    }

    /// Goes through the load door in `self.teleport`, if any.
    fn go(&mut self) {
        let Some((t, pressed)) = self.teleport.take() else {
            return;
        };
        let (Some(travel), Some(scene)) = (self.travel.as_mut(), self.scene.as_mut()) else {
            return;
        };
        if travel.is_waiting() {
            eprintln!("door: still going through another door");
            return;
        }
        let now = Instant::now();
        // Whether the cell it leads to is a trespass: the door's lock.
        self.law.entered_by(t.door);
        self.trip = Some(TripLog {
            pressed,
            swapped: None,
            first_frame: false,
        });
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: self.rig.as_mut().map(|r| &mut r.world),
        };
        match travel.teleport(t, &mut sink, host, now) {
            Trip::Arrived(a) => self.arrive(*a),
            Trip::Waiting => eprintln!("door: destination not resident, fading out"),
            Trip::Nowhere => eprintln!("door: the linked door is in no cell"),
            Trip::Busy => eprintln!("door: still going through another door"),
        }
    }

    /// Takes the opened worldspace from the worker, if any.
    fn poll_exterior(&mut self) {
        let Some(rx) = &self.pending_exterior else {
            return;
        };
        let mut setup = match rx.try_recv() {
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
        if let Some(p) = self.start_pos {
            setup.spawn.position = p;
        }
        eprintln!(
            "worldspace {}: opened in {:.2?}, camera at {:?}",
            setup.edid, setup.elapsed, setup.spawn.position
        );
        self.camera.position = setup.spawn.position;
        self.camera.yaw = setup.spawn.yaw;
        if let Some((yaw, pitch)) = self.look {
            self.camera.yaw = yaw.to_radians();
            self.camera.pitch = pitch.to_radians();
        }
        self.camera.speed = 800.0;
        self.spawn = Some(setup.spawn);
        self.physics = Some(setup.physics);
        self.lighting = ExteriorStream::default_lighting();
        self.clear = EXTERIOR_CLEAR;
        self.mesh_water = setup.mesh_water.clone().filter(|_| self.draw_nif_water);
        if self.draw_nif_water {
            self.water_types = setup.water_types.clone();
        }
        self.vfs = Some(Arc::clone(&setup.vfs));
        self.world = Some(Arc::clone(&setup.world));
        self.start_audio();
        self.ensure_ui();
        self.start_ai(&setup.world, setup.physics);
        let scripted = self.scripts.is_some();
        if let Some(sc) = self.scripts.as_mut() {
            sc.start(Arc::clone(&setup.world), Arc::clone(&setup.vfs));
        }
        // The sky is read on a worker and shows once ready.
        let weather = self.weather.clone();
        self.want_sky(setup.worldspace, weather);
        let stream = ExteriorStream::with_refs(
            Arc::clone(&setup.world),
            setup.worldspace,
            self.stream_config,
            self.threads,
            scripted,
        );
        self.travel = Some(Travel::in_exterior(
            Arc::clone(&setup.world),
            self.travel_config(),
            setup.worldspace,
            stream,
            setup.spawn.position,
        ));
        self.start_names(&setup.world, &setup.vfs);
    }

    /// Streams exterior cells around the camera and logs when the grid
    /// around the start point is fully resident.
    fn update_travel(&mut self, dt: f32) {
        let (Some(travel), Some(scene)) = (self.travel.as_mut(), self.scene.as_mut()) else {
            return;
        };
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: self.rig.as_mut().map(|r| &mut r.world),
        };
        let arrival = travel.update(
            &mut sink,
            host,
            self.camera.position,
            self.camera.forward(),
            dt,
            Instant::now(),
        );
        let staged: Vec<GlobalFormId> = travel
            .staged()
            .into_iter()
            .filter_map(|(k, _)| match k {
                SpaceKey::Exterior(ws) => Some(ws),
                SpaceKey::Interior(_) => None,
            })
            .collect();
        if let Some(a) = arrival {
            self.arrive(a);
        }
        // A worldspace behind a nearby door gets its sky read too.
        for ws in staged {
            self.want_sky(ws, None);
        }
        let (Some(travel), Some(scene)) = (self.travel.as_mut(), self.scene.as_mut()) else {
            return;
        };
        // Spaces that failed to assemble and trips given up.
        let count = travel.failure_count();
        if count > self.travel_failures_logged {
            let failures = travel.failures();
            let new = (count - self.travel_failures_logged).min(failures.len());
            for f in &failures[failures.len() - new..] {
                eprintln!("door: {f}");
            }
            self.travel_failures_logged = count;
        }
        let Some(ext) = travel.exterior_mut() else {
            return;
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
            && s.drawn_pending == 0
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

    /// Streams the distant LOD of the worldspace the camera is in (blocks
    /// load on workers and swap in whole groups, so nothing pops open),
    /// hidden under the cells drawn at full detail.
    fn update_lod(&mut self) {
        let (Some(travel), Some(scene), Some(world), Some(vfs)) = (
            self.travel.as_ref(),
            self.scene.as_mut(),
            self.world.as_ref(),
            self.vfs.as_ref(),
        ) else {
            return;
        };
        let lod = &mut self.lod;
        let here = match travel.current() {
            SpaceKey::Exterior(ws) if lod.on => Some(ws),
            _ => None,
        };
        if here != lod.space {
            lod.space = here;
            // The same LOD (a child worldspace inheriting its parent's)
            // keeps the stream and its blocks.
            let source = here.and_then(|ws| sky_game::lod::source(world, vfs, ws));
            let same = matches!((&source, &lod.stream), (Some(s), Some(l)) if s.world.eq_ignore_ascii_case(l.world()));
            if !same {
                if let Some(mut old) = lod.stream.take() {
                    old.clear(scene);
                }
                if let Some(s) = source {
                    let cfg = LodConfig {
                        distances: LodConfig::default()
                            .distances
                            .covering(self.stream_config.unload_distance),
                        ..LodConfig::default()
                    };
                    eprintln!("lod: drawing {}'s distant LOD", s.world);
                    lod.stream = Some(LodStream::new(
                        Arc::clone(vfs),
                        &s.world,
                        s.settings,
                        s.water,
                        cfg,
                        self.threads.clamp(1, 2),
                    ));
                    lod.failures_logged = 0;
                }
            }
        }
        let Some(stream) = lod.stream.as_mut() else {
            return;
        };
        let hidden = travel
            .exterior()
            .map(|e| e.lod_hidden_cells())
            .unwrap_or_default();
        let before = Instant::now();
        stream.update(scene, self.camera.position, &hidden);
        if !stream.settled() {
            lod.since.get_or_insert(before);
        } else if let Some(t) = lod.since {
            lod.since = None;
            eprintln!(
                "lod: {} blocks shown, settled in {:.2?}",
                stream.shown().len(),
                t.elapsed()
            );
        }
        for (b, e) in stream.failures().iter().skip(lod.failures_logged) {
            eprintln!("lod: block {b:?}: {e}");
        }
        lod.failures_logged = stream.failures().len();
    }

    fn start_ai(&mut self, world: &Arc<sky_world::World<'static>>, physics: PhysicsData) {
        self.camera_settings = sky_game::view::CameraSettings::read(world);
        if !self.ai_on {
            return;
        }
        let cfg = LiveConfig {
            capsule: physics.player(),
            ..LiveConfig::default()
        };
        let assets = self
            .vfs
            .as_ref()
            .map(|v| sky_game::live::AiAssets::from_vfs(Arc::clone(v)));
        match LiveAi::for_world(Arc::clone(world), assets, cfg) {
            Ok(ai) => {
                if let Some(sc) = self.scripts.as_mut() {
                    ai.attach(&mut sc.host);
                }
                self.ai = Some(ai);
            }
            Err(e) => {
                eprintln!("ai: worker failed to start ({e}); running without the AI");
                self.ai_on = false;
            }
        }
    }

    /// Opens the sound engine once the world is known.
    fn start_audio(&mut self) {
        let (None, Some(world), Some(vfs)) = (&self.audio, &self.world, &self.vfs) else {
            return;
        };
        let engine = Engine::new(
            EngineConfig {
                backend: self.audio_backend,
                ..EngineConfig::default()
            },
            vfs_reader(Arc::clone(vfs)),
        );
        eprintln!(
            "audio: {:?} backend at {} Hz",
            engine.backend(),
            engine.sample_rate()
        );
        self.audio = Some(GameAudio::new(engine, Arc::clone(world)));
    }

    /// One frame of sound, heard from the camera.
    fn update_audio(&mut self, dt: f32) {
        let (Some(audio), Some(world), Some(travel)) = (
            self.audio.as_mut(),
            self.world.as_ref(),
            self.travel.as_ref(),
        ) else {
            return;
        };
        let (cells, here, worldspace) = match (travel.current(), travel.exterior()) {
            (SpaceKey::Interior(c), _) => (vec![c], Some(c), None),
            (SpaceKey::Exterior(ws), ext) => {
                let cells = ext.map_or_else(Vec::new, |e| {
                    e.loaded_grids()
                        .into_iter()
                        .filter_map(|(x, y)| world.exterior_id(ws, x, y))
                        .collect()
                });
                let p = self.camera.position;
                let grid = (
                    (p.x / sky_game::stream::CELL_SIZE).floor() as i32,
                    (p.y / sky_game::stream::CELL_SIZE).floor() as i32,
                );
                (cells, world.exterior_id(ws, grid.0, grid.1), Some(ws))
            }
        };
        let mut footsteps = self
            .ai
            .as_mut()
            .map(|a| a.driver.take_footsteps())
            .unwrap_or_default();
        let graph = self
            .ai
            .as_ref()
            .is_some_and(|a| a.driver.player_graph().is_some());
        if let Some(rig) = self.rig.as_ref()
            && rig.mode() == Mode::Walk
            && !graph
        {
            let p = rig.player();
            // The player's base: its footstep set comes from its skin and
            // worn feet.
            let me = GlobalFormId::new(0, PLAYER_BASE);
            footsteps.extend(self.strides.update(me, p.feet(), p.grounded(), dt));
        }
        // What each foot came down on: a ray into the collision.
        if let Some(rig) = self.rig.as_ref() {
            for s in &mut footsteps {
                s.ground = ground_under(&rig.world, s.feet);
            }
        }
        let runtime = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
        // The weather is heard outdoors only.
        let weather = self
            .sky
            .as_mut()
            .map(Sky::take_sounds)
            .filter(|_| worldspace.is_some());
        audio.update(AudioFrame {
            listener: Listener {
                position: self.camera.position.to_array(),
                forward: self.camera.forward().to_array(),
                up: [0.0, 0.0, 1.0],
            },
            dt,
            cells: &cells,
            here,
            worldspace,
            footsteps,
            runtime,
            weather,
        });
    }

    /// The player's own graph and body ([`sky_game::player_graph`],
    /// [`sky_game::player_body`]): the graph's project is read on a
    /// worker; once it plays, it follows the player each frame, an
    /// attack's root motion moves the player, and in third person its
    /// body is drawn where the player stands.
    fn update_player_body(&mut self, dt: f32) {
        use sky_game::player_body::{
            PLAYER_KEY, PLAYER_REF, VIEW_MODEL_KEY, first_person_appearance, hands,
            player_appearance,
        };
        use sky_game::player_graph::{PlayerFrame, PlayerGraph};
        let (Some(ai), Some(world), Some(vfs), Some(rig)) = (
            self.ai.as_mut(),
            self.world.as_ref(),
            self.vfs.as_ref(),
            self.rig.as_mut(),
        ) else {
            return;
        };
        let me = GlobalFormId::new(0, PLAYER_REF);
        let gear = ai.driver.combat.gear(me).cloned();
        if ai.driver.player_graph().is_none() {
            let body = &mut self.player_body;
            match body.loading.as_ref().map(Receiver::try_recv) {
                Some(Ok(Some(project))) => {
                    eprintln!(
                        "player: plays {} ({} animations)",
                        project.character.behavior,
                        project.character.animations.len()
                    );
                    ai.driver.set_player_graph(Some(PlayerGraph::new(project)));
                    body.loading = None;
                }
                Some(Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    eprintln!("player: its behavior project could not be read");
                    body.loading = None;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {}
                None if !body.tried => {
                    body.tried = true;
                    match player_appearance(world, gear.as_ref()).and_then(|a| a.behavior) {
                        Some(path) => {
                            let source = sky_game::animation::vfs_projects(Arc::clone(vfs));
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let _ = tx.send(source(&path));
                            });
                            body.loading = Some(rx);
                        }
                        None => eprintln!("player: no behavior project in its race"),
                    }
                }
                None => {}
            }
        }
        if ai.driver.view_graph().is_none() {
            let body = &mut self.player_body;
            match body.view_loading.as_ref().map(Receiver::try_recv) {
                Some(Ok(Some((project, camera)))) => {
                    eprintln!(
                        "player: first person plays {} ({} animations)",
                        project.character.behavior,
                        project.character.animations.len()
                    );
                    body.view_camera = camera;
                    ai.driver
                        .set_view_graph(Some(PlayerGraph::first_person(project)));
                    body.view_loading = None;
                }
                Some(Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    eprintln!("player: the first person project could not be read");
                    body.view_loading = None;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {}
                None if !body.view_tried => {
                    body.view_tried = true;
                    let source = sky_game::animation::vfs_projects(Arc::clone(vfs));
                    let vfs = Arc::clone(vfs);
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let project = source(sky_world::actors::FIRST_PERSON_BEHAVIOR);
                        let camera = vfs
                            .read(sky_world::actors::FIRST_PERSON_SKELETON)
                            .ok()
                            .and_then(|b| sky_render::skin::Skeleton::from_nif_bytes(&b).ok())
                            .and_then(|s| s.bones.get(sky_game::player_body::CAMERA_NODE).copied())
                            .map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                        let _ = tx.send(project.map(|p| (p, camera)));
                    });
                    body.view_loading = Some(rx);
                }
                None => {}
            }
        }
        let walking = rig.mode() == Mode::Walk;
        // On furniture: on its marker, facing its heading.
        let (feet, yaw) = match self.furniture.seated {
            Some(s) => (s.marker.at, s.marker.yaw),
            None => (self.camera.position - Vec3::Z * EYE_HEIGHT, self.camera.yaw),
        };
        let speed = match self.player_body.last_feet.replace(feet) {
            Some(l) if dt > 0.0 && walking => (feet - l).truncate().length() / dt,
            _ => 0.0,
        };
        let ranged = gear.as_ref().is_some_and(|g| g.ranged.is_some());
        // A spell in a hand (equipped, or being cast) raises the magic
        // hands, not the fists.
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let spells = [HAND_RIGHT, HAND_LEFT].map(|h| {
            ai.driver.combat.player_casting(h).is_some()
                || rt.is_some_and(|rt| rt.equipped_spell(me, h).is_some())
        });
        let frame = PlayerFrame {
            feet,
            yaw,
            speed,
            grounded: rig.player().grounded() || !walking,
            sprinting: self.input.fast,
            sneaking: self.sneaking,
            drawn: self
                .player_drawn
                .then(|| hands(gear.as_ref(), ranged, spells)),
            pose: self.furniture.seated.map(|s| s.pose),
        };
        let step = ai
            .driver
            .animate_player(&frame, dt, GlobalFormId::new(0, PLAYER_BASE));
        if step.at.truncate().length_squared() > 1e-6 {
            let to_world = glam::Quat::from_rotation_z(yaw - std::f32::consts::FRAC_PI_2);
            rig.shove(to_world * step.at);
        }
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let drawn_hand = self.player_drawn.then_some(u8::from(ranged));
        // Third person: the body where the player stands.
        // On furniture the body is shown whatever the view.
        let third = self.view.third_person || self.furniture.busy();
        let show = third && walking && ai.driver.player_graph().is_some();
        if show {
            let place = |scale: f32| sky_game::ai::actor_matrix(feet, yaw, scale);
            if self.player_body.shown.as_ref() != Some(&gear) || !scene.has_actor(PLAYER_KEY) {
                scene.retain_instances(|k, _| k != PLAYER_KEY);
                if let Some(a) = player_appearance(world, gear.as_ref()) {
                    self.player_body.scale = a.height;
                    scene.add_instances([Instance {
                        model: PLAYER_KEY.to_owned(),
                        transform: place(a.height),
                        actor: Some(Arc::new(sky_game::adapt::actor_recipe(&a))),
                        emittance: None,
                        alternate: None,
                        water: None,
                    }]);
                }
                self.player_body.shown = Some(gear.clone());
            }
            let mix = ai.driver.player_graph().map(PlayerGraph::mix);
            scene.set_actor_motion(PLAYER_KEY, place(self.player_body.scale), mix);
            scene.set_actor_weapon_drawn(PLAYER_KEY, drawn_hand);
        } else if self.player_body.shown.take().is_some() {
            scene.retain_instances(|k, _| k != PLAYER_KEY);
        }
        // First person: the view model on the eye (not while seated: the
        // game turns to the third-person body then).
        let first = !third && walking && ai.driver.view_graph().is_some();
        if first {
            // The camera node as the clip playing has it (as at rest
            // until the view model is posed).
            let camera = scene
                .actor_node(VIEW_MODEL_KEY, sky_game::player_body::CAMERA_NODE)
                .map_or(self.player_body.view_camera, |m| m.w_axis.truncate());
            let place = sky_game::player_body::view_model_matrix(
                self.camera.position,
                yaw,
                self.camera.pitch,
                camera,
            );
            if self.player_body.view_shown.as_ref() != Some(&gear)
                || !scene.has_actor(VIEW_MODEL_KEY)
            {
                scene.retain_instances(|k, _| k != VIEW_MODEL_KEY);
                if let Some(a) = first_person_appearance(world, gear.as_ref()) {
                    eprintln!(
                        "player: first person view model: {}",
                        a.parts
                            .iter()
                            .map(|p| p.model.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    scene.add_instances([Instance {
                        model: VIEW_MODEL_KEY.to_owned(),
                        transform: place,
                        actor: Some(Arc::new(sky_render::ActorRecipe {
                            view_model: true,
                            ..sky_game::adapt::actor_recipe(&a)
                        })),
                        emittance: None,
                        alternate: None,
                        water: None,
                    }]);
                }
                self.player_body.view_shown = Some(gear.clone());
            }
            let mix = ai.driver.view_graph().map(PlayerGraph::mix);
            scene.set_actor_motion(VIEW_MODEL_KEY, place, mix);
            scene.set_actor_weapon_drawn(VIEW_MODEL_KEY, drawn_hand);
        } else if self.player_body.view_shown.take().is_some() {
            scene.retain_instances(|k, _| k != VIEW_MODEL_KEY);
        }
    }

    /// One frame of the actors' AI: the shown cells' actors move in the
    /// scene, the runtime follows them.
    fn update_ai(&mut self, dt: f32) {
        let (Some(ai), Some(world), Some(travel), Some(scene), Some(sc)) = (
            self.ai.as_mut(),
            self.world.as_ref(),
            self.travel.as_ref(),
            self.scene.as_mut(),
            self.scripts.as_mut(),
        ) else {
            return;
        };
        let here = travel.current();
        let cells: Vec<(GlobalFormId, CellKey)> = match (here, travel.exterior()) {
            (SpaceKey::Interior(c), _) => vec![(c, CellKey::Interior)],
            (SpaceKey::Exterior(ws), Some(ext)) => ext
                .loaded_grids()
                .into_iter()
                .filter_map(|(x, y)| Some((world.exterior_id(ws, x, y)?, CellKey::Grid((x, y)))))
                .collect(),
            (SpaceKey::Exterior(_), None) => Vec::new(),
        };
        let days = sc.host.game_days().unwrap_or_else(|| {
            (f64::from(self.clock.hour) + self.clock.game_seconds / 3600.0) / 24.0
        });
        let ext = travel.exterior();
        let ready = |p: Vec3| ext.is_none_or(|e| e.ready_around(p, 0));
        let player = self.camera.position - Vec3::Z * EYE_HEIGHT;
        ai.driver.combat.config.difficulty = self.difficulty;
        let forward = self.camera.forward();
        ai.driver.combat.player.yaw = forward.y.atan2(forward.x);
        ai.driver.combat.player.eye = Some(self.camera.position);
        ai.driver.combat.player.aim = Some(forward);
        let outdoors = matches!(here, SpaceKey::Exterior(_));
        ai.driver.combat.player.exterior = outdoors;
        ai.driver.combat.player.light = Some(sky_game::crime::light_on_player(
            outdoors,
            (days.fract() * 24.0) as f32,
            self.torch,
        ));
        let stats = ai.update(LiveFrame {
            world,
            host: Some(&mut sc.host),
            scene,
            collision: self.rig.as_mut().map(|r| &mut r.world),
            here: Some(here),
            cells: &cells,
            player,
            view: self.camera.forward(),
            dt,
            time: GameTime::from_days_since_start(days),
            ground_ready: &ready,
        });
        self.ai_perf.add(&stats);
        let script = &mut self.act_script;
        let frame = self.total_frames;
        script.retain(|&(at, act)| {
            if at <= frame {
                self.acts.push(act);
            }
            at > frame
        });
        let Some(rt) = sc.host.runtime_mut() else {
            self.acts.clear();
            return;
        };
        let me = rt.player();
        if let Some(Gifts {
            give,
            equip,
            equip_left,
            spells,
            shout,
            perks,
            globals,
            bounties,
            craft,
        }) = self.gifts.take()
        {
            for (name, value) in globals {
                let id = world.ids_with_signature(*b"GLOB").into_iter().find(|&g| {
                    world
                        .edid_of(g)
                        .is_some_and(|e| e.eq_ignore_ascii_case(&name))
                });
                match id {
                    Some(g) if rt.set_global(g, value) => eprintln!("global: {name} = {value}"),
                    _ => eprintln!("global: no global named {name}"),
                }
            }
            for name in perks {
                match rt.find_perk(&name) {
                    Some(perk) => {
                        let new = rt.add_perk(me, perk);
                        eprintln!(
                            "perk: {name} ({:08x}){}",
                            perk.local_id(),
                            if new { "" } else { ", had already" }
                        );
                    }
                    None => eprintln!("perk: no perk named {name}"),
                }
            }
            for (name, gold) in bounties {
                match rt.find_faction(&name) {
                    Some(f) if rt.mod_crime_gold(f, gold.min(i32::MAX as u32) as i32, true) => {
                        eprintln!("bounty: {gold} with {name} ({:08x})", f.local_id());
                    }
                    _ => eprintln!("bounty: no faction named {name}"),
                }
            }
            for (name, count) in give {
                match sky_game::player::find_item(world, &name) {
                    Some(item) => {
                        let n = rt.add_item(me, item, count);
                        eprintln!("give: {n} {name} ({:08x})", item.local_id());
                    }
                    None => eprintln!("give: no item named {name}"),
                }
            }
            if craft {
                for line in sky_game::crafting::smoke(world, rt) {
                    eprintln!("craft: {line}");
                }
            }
            for name in equip {
                let Some(item) = sky_game::player::find_item(world, &name) else {
                    eprintln!("equip: no weapon, armor or ammunition named {name}");
                    continue;
                };
                if rt.item_count(me, item) == 0 {
                    rt.add_item(me, item, 1);
                }
                match sky_game::inventory::equip(&**world, rt, me, item) {
                    Ok(off) => eprintln!("equip: {name} (took off {} other)", off.len()),
                    Err(e) => eprintln!("equip: {name}: {e}"),
                }
            }
            if let Some(name) = equip_left {
                match sky_game::player::find_item(world, &name) {
                    Some(item) => {
                        let right = rt.hands_of(me)[sky_runtime::magic::HAND_RIGHT];
                        let need = if right == Some(item) { 2 } else { 1 };
                        let have = rt.item_count(me, item);
                        if have < need {
                            rt.add_item(me, item, need - have);
                        }
                        match sky_game::inventory::equip_left(&**world, rt, me, item) {
                            Ok(off) => {
                                eprintln!("equip left: {name} (took off {} other)", off.len())
                            }
                            Err(e) => eprintln!("equip left: {name}: {e}"),
                        }
                    }
                    None => eprintln!("equip left: no weapon named {name}"),
                }
            }
            ai.driver.combat.sync_player(&**world, rt);
            for (hand, name) in spells.into_iter().enumerate() {
                let Some(name) = name else { continue };
                match rt.find_magic_item(&name) {
                    Some(item) if ai.driver.combat.player_equip_spell(rt, hand, item.id) => {
                        eprintln!(
                            "spell: {name} ({:08x}) in the {} hand, {:.1} magicka{}",
                            item.id.local_id(),
                            if hand == HAND_RIGHT { "right" } else { "left" },
                            rt.spell_cost(me, &item),
                            if item.concentration() {
                                " a second"
                            } else {
                                ""
                            },
                        );
                    }
                    _ => eprintln!("spell: no spell named {name}"),
                }
            }
            if let Some(name) = shout {
                match rt.find_shout(&name) {
                    Some(def) => {
                        for w in def.words.iter().filter_map(|w| w.word) {
                            rt.unlock_word(w);
                        }
                        rt.equip_shout(me, def.id);
                        eprintln!(
                            "shout: {name} ({:08x}), {} words",
                            def.id.local_id(),
                            rt.shout_words(me, def.id)
                        );
                    }
                    None => eprintln!("shout: no shout named {name}"),
                }
            }
        }
        // A shout's push on the player.
        if let Some(v) = ai.driver.combat.take_player_knock()
            && let Some(rig) = self.rig.as_mut()
        {
            rig.knock(v);
        }
        // The lights of spells: bolts in flight, a stream held, a light
        // spell on the player.
        self.spell_lights.clear();
        let light = |position: Vec3, (color, radius): (Vec3, f32)| PointLight {
            position,
            color,
            radius,
            falloff: 1.0,
        };
        // Each its `LIGH`'s colour: the projectile's in flight, the
        // effect's casting light in the hand.
        let mut lights = Vec::new();
        for a in ai.driver.combat.arrows() {
            if let Some(item) = &a.spell
                && a.stuck.is_none()
                && lights.len() < 8
            {
                let lit = item
                    .projectile()
                    .and_then(|p| rt.spell_projectile(p))
                    .and_then(|p| p.light)
                    .and_then(|l| ai.spell_art.light(world, l));
                lights.push(light(a.position, lit.unwrap_or(SPELL_LIGHT)));
            }
        }
        for h in [HAND_LEFT, HAND_RIGHT] {
            if let Some(item) = ai
                .driver
                .combat
                .player_casting(h)
                .and_then(|s| rt.magic_item(s))
            {
                let lit = item
                    .casting_light()
                    .and_then(|l| ai.spell_art.light(world, l));
                lights.push(light(
                    self.camera.position + self.camera.forward() * 120.0,
                    lit.unwrap_or(SPELL_LIGHT),
                ));
                break;
            }
        }
        self.spell_lights.extend(lights);
        let spellbound = rt.magic_flags(me);
        if spellbound.light {
            self.spell_lights
                .push(light(self.camera.position + Vec3::Z * 40.0, MAGELIGHT));
        }
        if spellbound.paralyzed {
            self.input = MoveInput::default();
            self.acts.clear();
        }
        // The blows: a killing one throws its corpse; those on the player
        // go to the log.
        let blows = ai.driver.combat.take_blows();
        {
            let at = |id| {
                if id == me {
                    Some(player)
                } else {
                    ai.driver.ai.actor(id).map(|a| a.feet())
                }
            };
            let impacts = self
                .impacts
                .get_or_insert_with(|| sky_game::impacts::Impacts::new(Arc::clone(world)));
            blow_effects(
                &blows,
                &at,
                rt,
                impacts,
                &mut self.hit_effects,
                self.vfs.as_deref(),
                self.rig.as_ref().map(|r| &r.world),
                self.audio.as_mut(),
            );
        }
        for b in blows {
            // The killing blow throws the corpse (its ragdoll's push).
            if matches!(b.outcome, sky_runtime::actor_values::HitOutcome::Killed)
                && let Some(rig) = self.rig.as_mut()
            {
                let at = |id| {
                    if id == me {
                        Some(player)
                    } else {
                        ai.driver.ai.actor(id).map(|a| a.feet())
                    }
                };
                if let (Some(from), Some(to)) = (at(b.attacker), at(b.target)) {
                    let push =
                        sky_game::combat::death_push(&ai.driver.combat.config, &b, to - from);
                    rig.push_corpse(b.target, push);
                }
            }
            // A stream lands a little every frame: by the ten points.
            if b.kind == sky_game::combat::BlowKind::Spell
                && b.damage < 2.0
                && matches!(b.outcome, sky_runtime::actor_values::HitOutcome::Damaged(_))
                && (b.target == me || b.attacker == me)
            {
                let i = usize::from(b.target == me);
                self.stream_damage[i] += b.damage;
                if self.stream_damage[i] >= STREAM_LOG {
                    eprintln!(
                        "spell: {:.1} damage {} {:08x} -> {:?}",
                        self.stream_damage[i],
                        if i == 1 { "from" } else { "to" },
                        if i == 1 { b.attacker } else { b.target }.local_id(),
                        b.outcome
                    );
                    self.stream_damage[i] = 0.0;
                }
                continue;
            }
            if b.target == me {
                eprintln!(
                    "hit by {:08x} ({:?}): {:.1} damage ({:.1} before armor and block{}) -> {:?}",
                    b.attacker.local_id(),
                    b.kind,
                    b.damage,
                    b.raw,
                    if b.blocked { ", blocked" } else { "" },
                    b.outcome
                );
            } else if b.attacker == me {
                eprintln!(
                    "{:?} hits {:08x}: {:.1} damage ({:.1} before armor and block{}{}) -> {:?}",
                    b.kind,
                    b.target.local_id(),
                    b.damage,
                    b.raw,
                    if b.blocked { ", blocked" } else { "" },
                    if b.sneak > 1.0 {
                        format!(", sneak attack x{:.1}", b.sneak)
                    } else {
                        String::new()
                    },
                    b.outcome
                );
            }
        }
        // The sprays fly and fall; the blood stays a while.
        self.hit_effects.update(dt);
        for key in self.hit_effects.take_gone() {
            scene.remove_moving(key);
        }
        let right = self.camera.right();
        let up = right.cross(self.camera.forward());
        for (key, model, m) in self.hit_effects.draws(right, up) {
            scene.set_moving(key, &model, m);
        }
        let reload = *self
            .death_reload
            .get_or_insert_with(|| sky_game::player::death_reload_time(world));
        match self.death.step(rt.is_dead(me), dt, reload) {
            DeathStep::Alive => {}
            DeathStep::Died => {
                if self.death.reloads() {
                    eprintln!("the player died; its last save loads in {reload:.1} s");
                } else {
                    eprintln!("the player is dead in the loaded save; it stays dead");
                }
                // A body leaves its chair.
                self.furniture.forget();
                ai.driver.player_leave_seat(me);
                self.input = MoveInput::default();
                self.acts.clear();
            }
            DeathStep::Dead => self.acts.clear(),
            DeathStep::Reload => {
                self.acts.clear();
                self.reload_after_death = true;
            }
        }
        let forward = self.camera.forward();
        let yaw = forward.y.atan2(forward.x);
        for act in std::mem::take(&mut self.acts) {
            let bow = ai
                .driver
                .combat
                .gear(me)
                .is_some_and(|g| g.ranged.is_some());
            // With a bow the attack key draws, in this same frame: a tap
            // (pressed and let go within it) looses too soon and leaves
            // nothing drawn.
            let act = if act == Act::Attack && bow {
                Act::Draw
            } else {
                act
            };
            // With a spell in the hand (or a staff) the hand's key casts.
            let casting =
                [HAND_LEFT, HAND_RIGHT].map(|h| ai.driver.combat.player_casting(h).is_some());
            // A weapon in each hand: the block key swings the left.
            let dual = ai.driver.combat.gear(me).is_some_and(|g| g.dual());
            let act = match act {
                Act::Block if dual => Act::Left,
                Act::Unblock if dual => continue,
                Act::Attack if ai.driver.combat.player_casts(rt) => Act::Cast,
                Act::Loose if casting[HAND_RIGHT] => Act::Release,
                Act::Block if rt.equipped_spell(me, HAND_LEFT).is_some() => Act::CastLeft,
                Act::Unblock if casting[HAND_LEFT] => Act::ReleaseLeft,
                act => act,
            };
            match act {
                Act::Attack | Act::Power | Act::Left | Act::Dual | Act::DualPower => {
                    use sky_game::combat::Swing;
                    let (swing, power) = match act {
                        Act::Left => (Swing::Left, false),
                        Act::Dual => (Swing::Dual, false),
                        Act::DualPower => (Swing::Dual, true),
                        _ => (Swing::Right, act == Act::Power),
                    };
                    self.player_drawn = true;
                    let graph_act = if ai.driver.combat.player.blocking {
                        sky_game::player_graph::PlayerAct::Bash
                    } else {
                        sky_game::player_graph::PlayerAct::Attack { swing, power }
                    };
                    ai.driver.player_act(graph_act);
                    let blow = ai.driver.player_swing(rt, (player, yaw), swing, power);
                    for event in ai.driver.combat.take_player_paired() {
                        eprintln!("killmove: {event}");
                    }
                    match blow {
                        Some(b) => eprintln!(
                            "{:?} {:08x}: {:.1} damage ({:.1} before armor and block{}) -> {:?}",
                            b.kind,
                            b.target.local_id(),
                            b.damage,
                            b.raw,
                            if b.sneak > 1.0 {
                                format!(", sneak attack x{:.1}", b.sneak)
                            } else {
                                String::new()
                            },
                            b.outcome
                        ),
                        None => eprintln!("attack: nobody in reach"),
                    }
                    // Logged above; their sprays and blood show now.
                    let blows = ai.driver.combat.take_blows();
                    let at = |id| {
                        if id == me {
                            Some(player)
                        } else {
                            ai.driver.ai.actor(id).map(|a| a.feet())
                        }
                    };
                    let impacts = self
                        .impacts
                        .get_or_insert_with(|| sky_game::impacts::Impacts::new(Arc::clone(world)));
                    blow_effects(
                        &blows,
                        &at,
                        rt,
                        impacts,
                        &mut self.hit_effects,
                        self.vfs.as_deref(),
                        self.rig.as_ref().map(|r| &r.world),
                        self.audio.as_mut(),
                    );
                }
                Act::Block | Act::Unblock => {
                    let on = ai.driver.combat.player_block(rt, act == Act::Block);
                    if on || act == Act::Unblock {
                        self.player_drawn |= on;
                        ai.driver
                            .player_act(sky_game::player_graph::PlayerAct::Block(on));
                    }
                    eprintln!("block: {}", if on { "up" } else { "down" });
                }
                Act::Draw => match ai.driver.combat.player_draw(rt) {
                    Ok(()) => {
                        self.player_drawn = true;
                        let crossbow = ai
                            .driver
                            .combat
                            .gear(me)
                            .and_then(|g| g.ranged.as_ref())
                            .is_some_and(|w| {
                                w.info.animation_type == sky_world::actors::ANIM_CROSSBOW
                            });
                        ai.driver
                            .player_act(sky_game::player_graph::PlayerAct::BowDraw { crossbow });
                        eprintln!("bow: drawing")
                    }
                    Err(e) => eprintln!("bow: {e:?}"),
                },
                Act::Loose => {
                    match ai
                        .driver
                        .combat
                        .player_loose(rt, self.camera.position, forward)
                    {
                        Ok(s) => {
                            ai.driver
                                .player_act(sky_game::player_graph::PlayerAct::BowRelease);
                            eprintln!(
                                "bow: loosed at {:.0}% draw: {:.1} damage before armor, {:.0} units/s, {} left",
                                s.power * 100.0,
                                s.raw,
                                s.speed,
                                s.left
                            )
                        }
                        // Released without a draw (a melee swing's key).
                        Err(sky_game::combat::NoShot::NotDrawn) => {}
                        Err(e) => eprintln!("bow: {e:?}"),
                    }
                }
                Act::Weapon => {
                    let inv = rt.inventory(me);
                    match sky_game::player::next_weapon(&**world, &inv) {
                        None => eprintln!("weapon: none carried"),
                        Some(None) => {
                            for w in inv.equipped {
                                if matches!(
                                    sky_world::actors::ActorRecords::form(&**world, w),
                                    Some(sky_world::actors::Form::Weapon(_))
                                ) {
                                    sky_game::inventory::unequip(rt, me, w);
                                }
                            }
                            eprintln!("weapon: bare hands");
                        }
                        Some(Some(w)) => {
                            let ammo = sky_game::player::ammo_for(&**world, &inv, w);
                            let db = sky_game::crafting::MadeRecords::new(&**world, rt, me);
                            let r = sky_game::inventory::equip(&db, rt, me, w).and_then(|_| {
                                ammo.map_or(Ok(Vec::new()), |a| {
                                    sky_game::inventory::equip(&db, rt, me, a)
                                })
                            });
                            match r {
                                Ok(_) => eprintln!("weapon: {:08x}", w.local_id()),
                                Err(e) => eprintln!("weapon: {e}"),
                            }
                        }
                    }
                    ai.driver.combat.sync_player(&**world, rt);
                }
                Act::Provoke | Act::Meet => {
                    let nearest = ai
                        .driver
                        .ai
                        .actors()
                        .iter()
                        .filter(|a| !rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
                        .filter(|a| self.meet_ref.is_none_or(|r| r == a.reference))
                        .map(|a| {
                            // The armed before the rest (horses, chickens).
                            let armed = ai
                                .driver
                                .combat
                                .gear(a.reference)
                                .is_some_and(|g| g.weapon.is_some() || g.can_shoot());
                            (a.reference, a.feet().distance(player), !armed)
                        })
                        .min_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)))
                        .map(|(id, d, _)| (id, d));
                    // `--meet-ref` names one to meet even dead: its corpse.
                    let nearest = nearest.or_else(|| {
                        let r = self.meet_ref.filter(|_| act == Act::Meet)?;
                        let at = self.rig.as_ref()?.corpse_at(r)?;
                        Some((r, at.distance(player)))
                    });
                    match nearest {
                        Some((id, d)) if act == Act::Meet => {
                            // A corpse lies where its ragdoll fell.
                            let corpse = self.rig.as_ref().and_then(|r| r.corpse_at(id));
                            let Some(at) = corpse
                                .map(|p| Vec3::new(p.x, p.y, p.z - 10.0))
                                .or_else(|| ai.driver.ai.actor(id).map(|a| a.feet()))
                            else {
                                continue;
                            };
                            let toward = (player - at).truncate().normalize_or(glam::Vec2::X);
                            let reach = self.meet_distance.min(d);
                            // The first of eight sides from which the
                            // actor's chest is in plain sight.
                            let chest = at + Vec3::Z * 90.0;
                            let world = self.rig.as_ref().map(|r| &r.world);
                            let clear = (0..8)
                                .map(|k| {
                                    let turn = k as f32 * std::f32::consts::TAU / 8.0;
                                    glam::Vec2::from_angle(turn).rotate(toward)
                                })
                                .find(|side| {
                                    let eye = at
                                        + side.extend(0.0) * reach
                                        + Vec3::Z * (EYE_HEIGHT + 8.0);
                                    let to = chest - eye;
                                    world
                                        .is_none_or(|w| w.world_ray(eye, to, to.length()).is_none())
                                });
                            if clear.is_none() {
                                eprintln!("meet: no clear line of sight from {reach:.0} units");
                            }
                            let away = clear.unwrap_or(toward);
                            let feet = at + away.extend(0.0) * reach;
                            if let Some(rig) = self.rig.as_mut() {
                                rig.teleport(feet + Vec3::Z * 8.0);
                            }
                            self.camera.position = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
                            self.camera.yaw = (-away.y).atan2(-away.x);
                            // Looking down at a corpse.
                            self.camera.pitch = if corpse.is_some() {
                                -(EYE_HEIGHT + 8.0).atan2(reach)
                            } else {
                                0.0
                            };
                            eprintln!(
                                "meet: {:08x}{}",
                                id.local_id(),
                                if corpse.is_some() {
                                    " (its corpse)"
                                } else {
                                    ""
                                }
                            );
                        }
                        Some((id, d)) => {
                            ai.driver.combat.start(id, me);
                            let g = ai.driver.combat.gear(id);
                            eprintln!(
                                "provoke: {:08x}, {d:.0} units away (melee weapon: {}, bow: {}, shield: {})",
                                id.local_id(),
                                g.is_some_and(|g| g.weapon.is_some()),
                                g.is_some_and(|g| g.can_shoot()),
                                g.is_some_and(|g| g.shield().is_some()),
                            );
                        }
                        None => eprintln!("provoke: nobody around"),
                    }
                }
                Act::Torch => self.torch = !self.torch,
                Act::Ready => {
                    self.player_drawn = !self.player_drawn;
                    eprintln!(
                        "weapons: {}",
                        if self.player_drawn { "drawn" } else { "away" }
                    );
                }
                Act::Walk => {
                    self.walk_toggle = !self.walk_toggle;
                    eprintln!("gait: {}", if self.walk_toggle { "walk" } else { "run" });
                }
                Act::Forward | Act::Sprint => {
                    self.input.forward = true;
                    self.input.fast = act == Act::Sprint;
                }
                Act::Stop => {
                    self.input.forward = false;
                    self.input.back = false;
                    self.input.left = false;
                    self.input.right = false;
                    self.input.fast = false;
                }
                Act::Jump => self.jump = true,
                Act::View => {
                    self.view.toggle();
                    eprintln!(
                        "view: {} person",
                        if self.view.third_person {
                            "third"
                        } else {
                            "first"
                        }
                    );
                }
                Act::Sneak => {
                    let on = !ai.driver.combat.player.sneaking;
                    let on = ai.driver.combat.player_sneak(rt, on);
                    eprintln!("sneak: {}", if on { "sneaking" } else { "standing" });
                }
                Act::Behind => {
                    let nearest = ai
                        .driver
                        .ai
                        .actors()
                        .iter()
                        .filter(|a| !rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
                        .filter(|a| self.meet_ref.is_none_or(|r| r == a.reference))
                        .map(|a| {
                            let armed = ai
                                .driver
                                .combat
                                .gear(a.reference)
                                .is_some_and(|g| g.weapon.is_some() || g.can_shoot());
                            (a, a.feet().distance(player), !armed)
                        })
                        .min_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)))
                        .map(|(a, _, _)| (a.reference, a.feet(), a.yaw()));
                    match nearest {
                        Some((id, at, facing)) => {
                            let back = -glam::Vec2::from_angle(facing);
                            let feet = at + back.extend(0.0) * self.meet_distance;
                            if let Some(rig) = self.rig.as_mut() {
                                rig.teleport(feet + Vec3::Z * 8.0);
                            }
                            self.camera.position = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
                            self.camera.yaw = facing;
                            self.camera.pitch = 0.0;
                            eprintln!("behind: {:08x}", id.local_id());
                        }
                        None => eprintln!("behind: nobody around"),
                    }
                }
                Act::Cast | Act::CastLeft => {
                    let hand = if act == Act::Cast {
                        HAND_RIGHT
                    } else {
                        HAND_LEFT
                    };
                    match ai.driver.combat.player_cast(rt, hand) {
                        Ok(spell) => {
                            self.player_drawn = true;
                            ai.driver
                                .player_act(sky_game::player_graph::PlayerAct::Cast {
                                    right: hand == HAND_RIGHT,
                                    on: true,
                                });
                            eprintln!("cast: {:08x}", spell.local_id())
                        }
                        Err(e) => eprintln!("cast: {e:?}"),
                    }
                }
                Act::Release | Act::ReleaseLeft => {
                    let hand = if act == Act::Release {
                        HAND_RIGHT
                    } else {
                        HAND_LEFT
                    };
                    ai.driver
                        .player_act(sky_game::player_graph::PlayerAct::Cast {
                            right: hand == HAND_RIGHT,
                            on: false,
                        });
                    let r = ai.driver.player_cast_release(
                        rt,
                        self.rig.as_ref().map(|r| &r.world),
                        player,
                        self.camera.position,
                        forward,
                        hand,
                    );
                    match r {
                        Ok(c) => match c.stream {
                            Some(s) => eprintln!(
                                "cast: {:08x} held {s:.2} s for {:.1} magicka ({:.1} damage \
                                 not logged yet)",
                                c.item.local_id(),
                                c.cost,
                                std::mem::take(&mut self.stream_damage[0])
                            ),
                            None => eprintln!(
                                "cast: {:08x} goes for {:.1} magicka, {:.1} left",
                                c.item.local_id(),
                                c.cost,
                                rt.actor_value(me, "magicka").unwrap_or(0.0)
                            ),
                        },
                        Err(e) => eprintln!("cast: {e:?}"),
                    }
                }
                Act::Shout => match ai.driver.combat.player_shout(rt) {
                    Ok(s) => eprintln!("shout: {:08x} starts", s.local_id()),
                    Err(e) => eprintln!("shout: {e:?}"),
                },
                Act::ShoutRelease => {
                    let r = ai.driver.player_shout_release(
                        rt,
                        self.rig.as_ref().map(|r| &r.world),
                        player,
                        self.camera.position,
                        forward,
                    );
                    match r {
                        Ok(s) => eprintln!(
                            "shout: {:08x}, {} words, {:08x}; the voice needs {:.1} s",
                            s.shout.shout.local_id(),
                            s.shout.words,
                            s.shout.spell.local_id(),
                            s.shout.recovery
                        ),
                        Err(e) => eprintln!("shout: {e:?}"),
                    }
                }
                Act::Spell => match ai.driver.combat.player_next_spell(rt) {
                    Some(s) => eprintln!("spell: {:08x} in the right hand", s.local_id()),
                    None => eprintln!("spell: none known"),
                },
                Act::Face => {
                    let eye = self.camera.position;
                    let nearest = ai
                        .driver
                        .combat
                        .attackers(me)
                        .into_iter()
                        .filter_map(|id| Some(ai.driver.ai.actor(id)?.feet() + Vec3::Z * 90.0))
                        .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)))
                        // Else `--meet-ref`: one down in bleedout fights
                        // nobody, and kneels.
                        .or_else(|| {
                            let id = self.meet_ref?;
                            let kneels = rt.is_bleeding_out(id);
                            let chest = if kneels { 40.0 } else { 90.0 };
                            Some(ai.driver.ai.actor(id)?.feet() + Vec3::Z * chest)
                        });
                    match nearest {
                        Some(chest) => {
                            let to = chest - eye;
                            self.camera.yaw = to.y.atan2(to.x);
                            self.camera.pitch = to.z.atan2(to.truncate().length());
                            eprintln!("face: {:.0} units away", to.length());
                        }
                        None => eprintln!("face: nobody fights the player"),
                    }
                }
            }
        }
        // The stealth meter, for the log: hidden or detected.
        self.sneaking = ai.driver.combat.player.sneaking;
        if self.sneaking {
            let seen = ai.driver.combat.player_detected();
            if self.stealth_shown != Some(seen) {
                self.stealth_shown = Some(seen);
                eprintln!(
                    "stealth: {} (meter {:.2})",
                    if seen { "detected" } else { "hidden" },
                    ai.driver.combat.stealth_meter()
                );
            }
        } else {
            self.stealth_shown = None;
        }
        // The law: trespass, alarms, arrests.
        let cell = match here {
            SpaceKey::Interior(c) => Some(c),
            SpaceKey::Exterior(_) => None,
        };
        let mut fresh = Vec::new();
        for e in self.law.update(rt, &mut ai.driver.combat, cell, dt) {
            use sky_game::crime::LawEvent;
            match e {
                LawEvent::Note(text) => eprintln!("crime: {text}"),
                LawEvent::Notice(n) => fresh.push(n),
                LawEvent::Arrest { guard, faction } => {
                    eprintln!(
                        "crime: guard {:08x} of {:08x} asks for the arrest (bounty {})",
                        guard.local_id(),
                        faction.local_id(),
                        rt.crime_gold(faction).total()
                    );
                    self.talk_request = self.talk_request.or(Some(guard));
                }
                LawEvent::Jail {
                    faction,
                    marker,
                    arrival,
                } => match arrival {
                    Some(t) => {
                        eprintln!(
                            "crime: to the jail of {:08x} through {:08x}, at {:08x}",
                            faction.local_id(),
                            marker.map_or(0, |m| m.local_id()),
                            t.destination.local_id()
                        );
                        self.teleport = Some((t, Instant::now()));
                    }
                    None => eprintln!(
                        "crime: jailed by {:08x}, which has no jail marker in reach",
                        faction.local_id()
                    ),
                },
            }
        }
        // "5 bounty added to Whiterun": the faction's name, not its editor
        // id (#142), so not before the string tables are read (#145).
        let loading = self.pending_names.is_some();
        let mut ready = Vec::new();
        for n in fresh.into_iter().map(Some).chain([None]) {
            ready.extend(self.held_notices.offer(n, loading));
        }
        for n in ready {
            let faction = self.names.as_ref().and_then(|x| x.full(world, n.faction()));
            let text = self.crime_texts.text(&n, faction.as_deref());
            match self.ui.as_mut() {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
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
        let reshowing = sc.host.reshow_pending() > 0;
        let t = Instant::now();
        sc.host.frame(
            &mut PhysicsSink {
                scene,
                world: self.rig.as_mut().map(|r| &mut r.world),
            },
            &input,
        );
        if reshowing {
            let (frames, longest) = self.saves.reshow.get_or_insert_default();
            *frames += 1;
            *longest = (*longest).max(t.elapsed());
            if sc.host.reshow_pending() == 0
                && let Some((frames, longest)) = self.saves.reshow.take()
            {
                eprintln!(
                    "load: references shown again over {frames} frames, longest script frame {longest:.2?}"
                );
            }
        }
        let timeouts = sc.host.stats().held_timeouts;
        if timeouts > self.held_timeouts {
            eprintln!(
                "warning: {} actors held for the AI past the timeout were shown unplaced",
                timeouts - self.held_timeouts
            );
            self.held_timeouts = timeouts;
        }
        // Simulated clutter and triggers report to the scene and scripts.
        if let Some(rig) = self.rig.as_mut() {
            let poses = rig.sync(scene);
            sc.host.bodies_moved(&poses);
            let events = rig.take_trigger_events();
            sc.host.trigger_events(&events);
        }
        if let Some(points) = sc.host.take_lights() {
            self.lighting.points = points;
        }
        let no_collision = NoCollision;
        let collision: &dyn CollisionRays = match &self.rig {
            Some(r) => &r.world,
            None => &no_collision,
        };
        let waiting = self.travel.as_ref().is_some_and(Travel::is_waiting);
        let mut talk_to = None;
        if let Some(pressed) = self.activate.take()
            && !waiting
            && !self.death.is_dead()
        {
            match sc.host.activate_with(
                self.camera.position,
                self.camera.forward(),
                scene,
                collision,
            ) {
                Some(a) => {
                    eprintln!(
                        "activate {:08x}: {:.0} units away, {} OnActivate handlers: {}",
                        a.target.local_id(),
                        a.distance,
                        a.handlers,
                        describe(&a.action)
                    );
                    // A body is searched like a container; a living actor
                    // the player sneaks up on is pickpocketed.
                    let rt = sc.host.runtime();
                    let body = rt.is_some_and(|rt| rt.is_dead(a.target));
                    let pickpocket = rt.is_some_and(|rt| {
                        let me = rt.player();
                        rt.is_sneaking(me) && rt.combat_target(a.target) != Some(me)
                    });
                    match a.action {
                        _ if body => self.item_activation = Some((a.target, a.action)),
                        DefaultAction::Teleport(t) => self.teleport = Some((t, pressed)),
                        DefaultAction::Talk if pickpocket => {
                            self.pickpocket_request = Some(a.target);
                        }
                        DefaultAction::Talk => talk_to = Some(a.target),
                        DefaultAction::PickUp | DefaultAction::Read | DefaultAction::Container => {
                            self.item_activation = Some((a.target, a.action));
                        }
                        DefaultAction::Locked { .. } => self.lock_activation = Some(a.target),
                        // A workbench: its crafting menu (its type and
                        // keywords pick the recipes).
                        DefaultAction::UseFurniture => {
                            self.bench_activation = Some(a.target);
                            self.furniture.sit_request = Some((a.target, SIT_WAIT));
                        }
                        _ => {}
                    }
                }
                None => eprintln!("activate: nothing in reach"),
            }
        }
        // A script activated a load door for the player.
        if let Some(t) = sc.host.take_player_teleport() {
            self.teleport = Some((t, Instant::now()));
        }
        self.talk_request = self.talk_request.or(talk_to);
        // The crosshair's prompt: picked again only when the view changed
        // (or every PROMPT_REFRESH, for state such as a lock changing).
        let view = (self.camera.position, self.camera.yaw, self.camera.pitch);
        let stale = self.prompt_view.is_none_or(|(p, y, pi, at)| {
            p.distance_squared(view.0) > 1.0
                || (y - view.1).abs() > 1e-3
                || (pi - view.2).abs() > 1e-3
                || at.elapsed() >= PROMPT_REFRESH
        });
        if stale && let (Some(world), Some(names)) = (&self.world, &self.names) {
            self.prompt_view = Some((view.0, view.1, view.2, Instant::now()));
            let prompt = sc
                .host
                .prompt_with(
                    self.camera.position,
                    self.camera.forward(),
                    scene,
                    collision,
                    world,
                    names,
                )
                .map(|p| p.1);
            if prompt != self.prompt {
                if let Some(p) = &prompt {
                    eprintln!("crosshair: {p}");
                }
                self.prompt = prompt;
            }
        }
    }

    fn redraw(&mut self) {
        let now = Instant::now();
        if self.frame_times.len() == FRAME_TIMES {
            self.frame_times.pop_front();
        }
        self.frame_times
            .push_back((now - self.last_redraw).as_secs_f32() * 1000.0);
        self.last_redraw = now;
        if let Some((dt, fade)) = self.tick() {
            self.draw(dt, fade);
        }
    }

    /// Logs the time of the last frames and what the grass pass drew (at
    /// the end of a `--max-frames` run).
    fn log_frame_times(&self) {
        let mut t: Vec<f32> = self.frame_times.iter().copied().collect();
        if t.is_empty() {
            return;
        }
        t.sort_by(f32::total_cmp);
        let mean = t.iter().sum::<f32>() / t.len() as f32;
        let p95 = t[(t.len() * 95 / 100).min(t.len() - 1)];
        eprintln!(
            "frame time over the last {} frames: mean {mean:.2} ms, median {:.2} ms, p95 {p95:.2} ms",
            t.len(),
            t[t.len() / 2]
        );
        let mut r: Vec<f32> = self.render_times.iter().copied().collect();
        if !r.is_empty() {
            r.sort_by(f32::total_cmp);
            eprintln!(
                "render time (record, submit, GPU done) over the last {} frames: mean {:.2} ms, median {:.2} ms, p95 {:.2} ms",
                r.len(),
                r.iter().sum::<f32>() / r.len() as f32,
                r[r.len() / 2],
                r[(r.len() * 95 / 100).min(r.len() - 1)]
            );
        }
        if let Some(gfx) = &self.gfx {
            let g = gfx.renderer.grass_stats();
            eprintln!(
                "grass: {} instances in {} batches uploaded, {} in {} drawn last frame",
                g.instances, g.batches, g.drawn, g.batches_drawn
            );
        }
    }

    /// The game side of a frame (loading, streaming, travel, scripts):
    /// the time step and fade level, or `None` before the window exists.
    fn tick(&mut self) -> Option<(f32, f32)> {
        self.poll_setup();
        self.poll_exterior();
        self.poll_names();
        self.poll_skies();
        if self.scene.is_none()
            && let Some(vfs) = &self.vfs
        {
            let mut scene = Scene::with_options(Arc::clone(vfs), self.threads, self.model_options);
            if let (Some(p), Some(_)) = (self.physics, self.spawn) {
                let world = CollisionWorld::with_layers(
                    vfs_source(Arc::clone(vfs)),
                    self.threads.min(4),
                    p.layers,
                );
                let mut rig = Rig::new(
                    world,
                    p.player(),
                    self.camera.position - Vec3::Z * EYE_HEIGHT,
                );
                if self.start_flying {
                    rig.set_mode(Mode::Fly, rig.player().feet());
                }
                eprintln!("player: {:?}; N toggles flying", p.movement);
                self.rig = Some(rig);
            }
            PhysicsSink {
                scene: &mut scene,
                world: self.rig.as_mut().map(|r| &mut r.world),
            }
            .add_instances(std::mem::take(&mut self.instances));
            if let Some(p) = self.water_plane.take() {
                scene.add_water(u64::MAX, p);
            }
            sky_game::water::set_mesh_water(
                &mut scene,
                self.mesh_water.take(),
                &std::mem::take(&mut self.water_types),
            );
            self.scene = Some(scene);
        }
        self.gfx.as_ref()?;
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.anim_clock += f64::from(dt);
        let work = Instant::now();
        self.move_player(dt);
        self.update_travel(dt);
        self.update_lod();
        self.update_scripts(dt);
        self.update_ui_messages();
        self.update_dialogue(dt);
        self.update_items();
        self.update_progression();
        self.update_lockpicking(dt);
        self.update_crafting();
        self.update_books(dt);
        self.update_ai(dt);
        self.update_player_body(dt);
        if self.death.is_dead() {
            // The dead neither talk nor start to.
            self.end_talk();
            self.talk_request = None;
            self.activate = None;
        }
        if std::mem::take(&mut self.reload_after_death) {
            self.load_last_save();
        }
        self.update_audio(dt);
        self.go();
        self.poll_saves();
        if self.saves.save_at.is_some_and(|n| self.total_frames >= n) {
            self.saves.save_at = None;
            let path = saves::quicksave_path(&self.saves.dir);
            self.save(path, "quicksave");
        }
        if self.saves.load_at.is_some_and(|n| self.total_frames >= n) {
            self.saves.load_at = None;
            self.quickload();
        }
        if self.saves.door_at.is_some_and(|n| self.total_frames >= n) {
            self.saves.door_at = None;
            self.nearest_door();
        }
        if self.tick_times.len() == TICK_TIMES {
            self.tick_times.pop_front();
        }
        self.tick_times.push_back(work.elapsed());
        let fade = self
            .travel
            .as_ref()
            .map_or(0.0, |t| t.fade_level(Instant::now()));
        Some((dt, fade))
    }

    /// Moves the camera: the walking player through the collision world,
    /// or the free camera while flying (the world still steps).
    fn move_player(&mut self, dt: f32) {
        let Some(rig) = self.rig.as_mut() else {
            self.camera.update(&self.input, dt);
            return;
        };
        if rig.mode() == Mode::Fly {
            self.camera.update(&self.input, dt);
            rig.frame(&sky_physics::MoveInput::default(), dt, true);
            return;
        }
        let feet = rig.player().feet();
        let waiting = self.travel.as_ref().is_some_and(Travel::is_waiting);
        let ready = !waiting
            && self
                .travel
                .as_ref()
                .and_then(Travel::exterior)
                .is_none_or(|e| e.ready_around(feet, 0));
        let jump = std::mem::take(&mut self.jump);
        let mut input = move_input(&self.input, self.camera.yaw, jump);
        if self.walk_toggle && !self.input.fast {
            input.gait = sky_physics::Gait::Walk;
        }
        if jump
            && rig.player().grounded()
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver
                .player_act(sky_game::player_graph::PlayerAct::Jump);
        }
        if self.sneaking {
            // TODO(unverified): the sneaking movement type's own speeds.
            input.wish *= SNEAK_SPEED;
            input.gait = sky_physics::Gait::Walk;
        }
        if self.items.over_encumbered() {
            // Carrying too much: no running (UESP "Skyrim:Carry Weight").
            input.gait = sky_physics::Gait::Walk;
        }
        if self.death.is_dead() {
            // A body does not walk.
            input = sky_physics::MoveInput::default();
        }
        // Furniture: onto a marker when asked, held there until the
        // player moves, then until the exit clip ends.
        let moving = input.wish.length_squared() > 0.0;
        let settled = self.furniture.seated.is_some();
        if let Some((target, wait)) = self.furniture.sit_request.take()
            && self.furniture.seated.is_none()
            && let Some(ai) = self.ai.as_mut()
        {
            let me = GlobalFormId::new(0, sky_game::player_body::PLAYER_REF);
            // `--sit 0`: the nearest chair.
            let target = if target.0 == 0 {
                ai.driver.nearest_chair(me, feet).unwrap_or(target)
            } else {
                target
            };
            match ai.driver.player_take_seat(me, target, feet) {
                Some(seat) => {
                    eprintln!(
                        "furniture {:08x}: the player takes marker {} ({:?})",
                        target.0, seat.seat.marker, seat.pose
                    );
                    self.furniture.seated = Some(seat);
                    self.furniture.getting_up = false;
                }
                None if wait > 0 => self.furniture.sit_request = Some((target, wait - 1)),
                None => eprintln!("furniture {:08x}: no free marker", target.0),
            }
        }
        // Seated: activating gets up (and activates nothing).
        let activate = settled && self.activate.take().is_some();
        if self.furniture.seated.is_some()
            && sky_game::player_furniture::wants_up(settled, moving, jump, activate)
        {
            self.stand_up();
        }
        let rig = match self.rig.as_mut() {
            Some(r) => r,
            None => return,
        };
        if let Some(seat) = self.furniture.seated {
            input = sky_physics::MoveInput::default();
            if rig.player().feet().distance(seat.marker.at) > 1.0 {
                rig.hold_at(seat.marker.at);
            }
        }
        if self.furniture.getting_up {
            let busy = self
                .ai
                .as_ref()
                .and_then(|a| a.driver.player_graph())
                .is_some_and(sky_game::player_graph::PlayerGraph::busy);
            if busy {
                input = sky_physics::MoveInput::default();
            } else {
                self.furniture.getting_up = false;
            }
        }
        // A killmove's victim stands where the pair puts it, facing its
        // killer, and does not move.
        let held = self.ai.as_ref().and_then(|a| a.driver.combat.player_held());
        if let Some((feet, yaw)) = held {
            input = sky_physics::MoveInput::default();
            if rig.player().feet().distance(feet) > 1.0 {
                rig.hold_at(feet);
            }
            self.camera.yaw = yaw;
        }
        let at = rig.frame(&input, dt, ready);
        self.camera.position = at + Vec3::Z * EYE_HEIGHT;
    }

    /// The player gets up from the furniture it is on.
    fn stand_up(&mut self) {
        let Some(seat) = self.furniture.seated.take() else {
            return;
        };
        eprintln!(
            "furniture {:08x}: the player gets up",
            seat.seat.furniture.0
        );
        self.furniture.getting_up = true;
        if let Some(ai) = self.ai.as_mut() {
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, sky_game::player_body::PLAYER_REF));
        }
    }

    /// The player was moved off its furniture (a load, a door, a scripted
    /// move) or died: no seat held, no request pending, nothing held in
    /// place.
    fn forget_furniture(&mut self) {
        if let Some(seat) = self.furniture.forget() {
            eprintln!(
                "furniture {:08x}: the player is moved off it",
                seat.furniture.0
            );
        }
        if let Some(ai) = self.ai.as_mut() {
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, sky_game::player_body::PLAYER_REF));
        }
    }

    /// Switches between walking and flying.
    fn toggle_fly(&mut self) {
        let Some(rig) = self.rig.as_mut() else {
            return;
        };
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let mode = match rig.mode() {
            Mode::Walk => Mode::Fly,
            Mode::Fly => Mode::Walk,
        };
        rig.set_mode(mode, feet);
        eprintln!("player: {mode:?}");
    }

    /// A frame without presenting, for a window the compositor does not
    /// ask to redraw (hidden or occluded; Wayland sends no frame
    /// callbacks then): the game goes on, assets still upload, and it
    /// counts toward `--max-frames`.
    fn tick_hidden(&mut self) {
        let Some((dt, _)) = self.tick() else {
            return;
        };
        if let Some(sky) = self.sky.as_mut() {
            sky.clock.advance(dt);
            self.clock = sky.clock;
        }
        if let (Some(gfx), Some(scene)) = (self.gfx.as_mut(), self.scene.as_mut()) {
            scene.set_animation_view(Some(self.camera.position));
            scene.set_animation_time(self.anim_clock);
            scene.update(&mut gfx.renderer, UPLOAD_BUDGET);
        }
        self.total_frames += 1;
    }

    /// Renders and presents the frame `tick` prepared.
    fn draw(&mut self, dt: f32, fade: f32) {
        self.update_ui(dt);
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        let mut runtime = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
        match self.sky.as_mut() {
            Some(sky) => {
                if !self.sky_loaded {
                    self.sky_loaded = true;
                    if let Some(assets) = &self.sky_assets {
                        sky.install(&mut gfx.renderer, &assets.1);
                    }
                }
                if let (Some(world), Some(vfs), Some(ws)) = (&self.world, &self.vfs, self.sky_ws) {
                    let view = &mut self.weather_view;
                    // A runtime without a weather (just booted, or a save
                    // from before weathers were saved) takes the one shown.
                    let mut state = runtime
                        .as_ref()
                        .map(|rt| rt.weather_state())
                        .filter(|s| s.current.is_some())
                        .unwrap_or(view.state);
                    let cell = |v: f32| (v / sky_game::stream::CELL_SIZE).floor() as i32;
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
                    if let Some((edid, _)) = view.to.take_if(|(_, at)| self.total_frames >= *at) {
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
                    if sky.follow(&mut gfx.renderer, world, vfs, &state) {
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
                self.lighting = sky.update(&mut gfx.renderer, dt, points);
                // One game clock: indoors it runs on without the sky.
                self.clock = sky.clock;
            }
            None => {
                gfx.renderer.set_sky(None);
                gfx.renderer.set_precipitation(Vec::new());
                self.weather_view.place = None;
                // Also when the run or a loaded save starts inside.
                let inside = matches!(
                    self.travel.as_ref().map(Travel::current),
                    Some(SpaceKey::Interior(_))
                );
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
            gfx.renderer.set_sky(None);
            gfx.renderer.set_precipitation(Vec::new());
        }
        // Until the cell arrives, an empty scene keeps the frame loop going.
        let scene = match self.scene.as_mut() {
            Some(s) => s,
            None => &mut self.placeholder,
        };
        // External emittance follows the clock under the climate's timing
        // (Tamriel's indoors and without a sky).
        if let Some(world) = &self.world {
            let timing = self
                .sky
                .as_ref()
                .map_or_else(Default::default, |s| s.data().timing);
            let weights = timing.weights(self.clock.hour);
            let sources = scene.emittance_sources();
            for (source, color) in
                self.emitters
                    .colors(&sources, |id| world.emittance(id), &weights)
            {
                scene.set_emittance(source, color);
            }
        }

        gfx.renderer
            .set_water_time(self.started.elapsed().as_secs_f32());
        gfx.renderer.set_grass_frame(sky_render::GrassFrame {
            time: self.started.elapsed().as_secs_f32(),
            fade_start: self.grass_fade,
            wind: self.sky.as_ref().map_or(1.0, Sky::grass_wind),
            ..Default::default()
        });
        // Never blocks: uploads whatever finished loading since last frame.
        scene.set_animation_view(Some(self.camera.position));
        scene.set_animation_time(self.anim_clock);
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
        lighting.points.extend(self.spell_lights.iter().cloned());
        if self.reading.is_some() {
            lighting
                .points
                .push(sky_game::books::reading_light(self.camera.position));
        }
        if self.torch {
            lighting.points.push(PointLight {
                position: self.camera.position,
                color: Vec3::new(1.0, 0.8, 0.55),
                radius: 600.0,
                falloff: 1.0,
            });
        }
        // A destination still loading: the frame fades to black, and at
        // full black nothing is drawn.
        let lighting = if fade > 0.0 {
            faded(&lighting, fade)
        } else {
            lighting
        };
        // Third person: the view from behind the body, stopped by walls;
        // the player's eye (what it aims, hears and activates from)
        // stays where it is.
        let view_camera = match self.rig.as_ref() {
            Some(rig)
                if (self.view.third_person || self.furniture.busy())
                    && rig.mode() == Mode::Walk =>
            {
                let wall = |from: Vec3, dir: Vec3, max: f32| rig.world.camera_ray(from, dir, max);
                sky_game::view::third_person_camera(
                    &self.camera,
                    self.camera.position - Vec3::Z * EYE_HEIGHT,
                    &self.camera_settings,
                    self.view.zoom,
                    self.player_drawn,
                    &wall,
                )
            }
            _ => self.camera,
        };
        gfx.renderer
            .set_view_model_fov(Some(sky_game::view::vertical_fov(
                self.camera_settings.view_model_fov,
            )));
        let plan = if fade >= 1.0 {
            plan_frame(&[], view_camera.position)
        } else {
            scene.frame_plan(view_camera.position)
        };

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
        let render_started = Instant::now();
        gfx.renderer.render(
            &view,
            (gfx.config.width, gfx.config.height),
            &view_camera,
            &lighting,
            &plan,
            if lighting.fog.is_some() {
                clear_color(&lighting, self.space)
            } else {
                faded_color(self.clear, fade)
            },
        );
        if !self.vsync {
            // Timing run: wait for the GPU, so the time covers recording
            // the frame and drawing it.
            let _ = gfx.gpu.device.poll(wgpu::PollType::wait_indefinitely());
            if self.render_times.len() == FRAME_TIMES {
                self.render_times.pop_front();
            }
            self.render_times
                .push_back(render_started.elapsed().as_secs_f32() * 1000.0);
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.render(&view);
        }
        if let Some((at, path)) = &self.screenshot
            && at.contains(&self.total_frames)
        {
            let numbered;
            let path = if at.len() > 1 {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                numbered = path.with_file_name(format!("{stem}_{:05}.png", self.total_frames));
                &numbered
            } else {
                path
            };
            match screenshot(&gfx.gpu, &frame.texture, path) {
                Ok(()) => eprintln!("screenshot: {}", path.display()),
                Err(e) => eprintln!("screenshot: {e:#}"),
            }
        }
        gfx.window.pre_present_notify();
        gfx.gpu.queue.present(frame);
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("time to first frame: {:.2?}", self.started.elapsed());
        }
        let s = scene.stats();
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
            if s.drawn_pending == 0 {
                eprintln!(
                    "door timing ({kind}): E to destination fully resident {:.2?}",
                    t.pressed.elapsed()
                );
                self.trip = None;
            }
        }
        if self.cell.is_some()
            && !self.all_resident
            && self.pending.is_none()
            && s.drawn_pending == 0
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
        let now = Instant::now();
        let since = now - self.title_at;
        if since.as_secs_f32() >= 0.5 {
            let s = scene.stats();
            gfx.window.set_title(&format!(
                "skyforge-viewer | {}{:.0} fps | {} draws | models {}/{} (+{} failed) | textures {} (+{} pending)",
                self.prompt
                    .as_ref()
                    .map_or(String::new(), |p| format!("[E] {p} | ")),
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

    /// Starts the menus once the window and the game's files are there:
    /// as the first cell is set up (its loading hitch covers theirs), or
    /// on the first frame after that.
    fn ensure_ui(&mut self) {
        if self.ui.is_some() || !self.ui_on {
            return;
        }
        let (Some(gfx), Some(vfs)) = (&self.gfx, &self.vfs) else {
            return;
        };
        let g = &gfx.gpu;
        let ui_gpu = UiGpu::new(&g.instance, &g.adapter, &g.device, &g.queue);
        let size = (gfx.config.width, gfx.config.height);
        let t = Instant::now();
        // The base game's menus, for when a mod's are off or fail.
        let vanilla = Vfs::builder()
            .archive(self.data_dir.join("Skyrim - Interface.bsa"))
            .build();
        let assets = match vanilla {
            Ok(v) => UiAssets::from_vfs_with_vanilla(Arc::clone(vfs), Arc::new(v)),
            Err(e) => {
                eprintln!("ui: no base game menus to fall back to ({e})");
                UiAssets::from_vfs(Arc::clone(vfs))
            }
        };
        // The interface translations: the base game's file, then the
        // plugins' and other mods' (theirs win), in the game's language.
        let plugins: Vec<String> = self
            .world
            .as_ref()
            .map(|w| {
                w.load_order()
                    .plugins()
                    .iter()
                    .map(|p| p.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let plugins: Vec<&str> = plugins.iter().map(String::as_str).collect();
        let files = sky_ui::translations::translation_files(
            &self.language,
            &plugins,
            vfs.list("interface/translations/"),
        );
        let translations =
            sky_ui::Translations::load(|f| vfs.read(f).ok().map(|d| d.into_owned()), &files);
        eprintln!(
            "ui: {} interface translations ({}) from {} files",
            translations.len(),
            self.language,
            files.len()
        );
        if !assets.set_translations(translations) {
            eprintln!("ui: interface translations were read already; the menus keep those");
        }
        let ui = UiLayer::new(
            assets,
            Some((ui_gpu, gfx.view_format)),
            size,
            self.ui_options,
        );
        let (hud, message_box) = ui.origins();
        eprintln!(
            "ui: menus loaded in {:.2?} (HUD {hud:?}, message box {message_box:?})",
            t.elapsed()
        );
        self.ui = Some(ui);
    }

    /// The scripts' notifications and message boxes, to the menus (or the
    /// log without them).
    fn update_ui_messages(&mut self) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let m = ui_messages(rt.take_messages());
        for text in &m.notifications {
            match self.ui.as_mut() {
                Some(ui) => ui.notify(text),
                None => eprintln!("notification: {text}"),
            }
        }
        for text in &m.message_boxes {
            match self.ui.as_mut() {
                Some(ui) => ui.message(text, &[]),
                None => eprintln!("message box: {text}"),
            }
        }
    }

    /// The player starts talking to `speaker`: its greeting, then the
    /// topics. Without the dialogue menu there is no conversation.
    fn start_dialogue(&mut self, speaker: GlobalFormId) {
        let (Some(sc), Some(ui)) = (self.scripts.as_mut(), self.ui.as_mut()) else {
            return;
        };
        if self.talk.is_some() {
            return;
        }
        let name = match (&self.world, &self.names, sc.host.base_of(speaker)) {
            (Some(w), Some(n), Some(base)) => n.full(w, base),
            _ => None,
        }
        .unwrap_or_default();
        let (Some(rt), Some(menu)) = (sc.host.runtime_mut(), ui.dialogue()) else {
            eprintln!("dialogue: no dialogue menu; {name:?} stays silent");
            return;
        };
        let lines = rt.dialogue_start(speaker);
        let lines = dialogue::spoken(rt, self.names.as_ref(), lines);
        eprintln!(
            "dialogue: talking to {name:?} ({:08x}), {} greeting responses",
            speaker.local_id(),
            lines.len()
        );
        menu.open(&name);
        self.talk = Some(Talk {
            conversation: Conversation::new(speaker, lines),
            choices: Vec::new(),
            voice: None,
        });
    }

    /// Pickups, the item menus and their events, scripts' item notes
    /// and equips, carry weight ([`sky_game::item_menus`]); dropped
    /// references are shown.
    fn update_items(&mut self) {
        let frame = self.total_frames;
        let menus_up = self.ui.is_some() || !self.ui_on;
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let ai = self.ai.as_ref();
        let witnesses =
            |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.driver.combat.witnesses(rt));
        let mut cx = sky_game::item_menus::ItemsContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
            witnesses: &witnesses,
        };
        let items = &mut self.items;
        if let Some((target, action)) = self.item_activation.take() {
            let done = items.activate(&mut cx, self.ui.as_mut(), target, &action);
            eprintln!("items: {:08x}: {done:?}", target.local_id());
        }
        if menus_up && let Some(c) = self.open_container.take() {
            items.open_container(&mut cx, self.ui.as_mut(), c);
            if let Some(t) = items.last_open {
                eprintln!("items: container menu opened in {t:.2?}");
            }
        }
        // What the victim wears comes from the AI, which may not run it
        // yet in the first frames (`--pickpocket`): wait for it a while.
        let victim_unknown = |v: GlobalFormId| {
            frame < PICKPOCKET_WAIT_FRAMES
                && ai.is_some_and(|ai| ai.driver.combat.gear(v).is_none())
        };
        if menus_up
            && let Some(victim) = self.pickpocket_request.take_if(|&mut v| !victim_unknown(v))
        {
            let worn = ai.map_or_else(Vec::new, |ai| ai.driver.combat.worn(victim));
            let opened = items.open_pickpocket(&mut cx, self.ui.as_mut(), victim, &worn);
            eprintln!(
                "items: pickpocket {:08x}: {} ({} worn)",
                victim.0,
                if opened { "opened" } else { "refused" },
                worn.len(),
            );
        }
        // `ShowBarterMenu` (a vendor's barter line), and `--barter-with`.
        let mut barter = cx.rt.take_barter_requests();
        if menus_up && let Some(v) = self.barter_with.take() {
            barter.push(v);
        }
        for vendor in barter {
            let opened = items.open_barter(&mut cx, self.ui.as_mut(), vendor);
            eprintln!(
                "items: barter with {:08x}: {}",
                vendor.0,
                if opened { "opened" } else { "no trade" }
            );
        }
        let at_frame = self.inventory_at.is_some_and(|n| frame >= n);
        if (std::mem::take(&mut self.inventory_request) || at_frame)
            && let Some(ui) = self.ui.as_mut()
        {
            items.open_inventory(&mut cx, ui);
            if at_frame {
                // The smoke run goes on into the item list once the menu
                // has come up:
                self.inventory_at = None;
                // "All", then into its list (as the player would), a
                // few frames apart for the movie to follow.
                self.ui_keys_at.extend([
                    (frame + 30, sky_ui::UiKey::Down, true),
                    (frame + 32, sky_ui::UiKey::Down, false),
                    (frame + 40, sky_ui::UiKey::Right, true),
                    (frame + 42, sky_ui::UiKey::Right, false),
                ]);
                self.ui_keys_at.sort_by_key(|k| k.0);
            }
            if let Some(t) = items.last_open {
                eprintln!("items: inventory menu opened in {t:.2?}");
            }
        }
        if let Some(ui) = self.ui.as_mut() {
            while self.ui_keys_at.first().is_some_and(|k| frame >= k.0) {
                let (_, k, down) = self.ui_keys_at.remove(0);
                ui.key(k, down);
            }
        }
        let step = items.update(&mut cx, self.ui.as_mut());
        let caught = step.caught;
        // Dropped references the cell does not list are shown as visitors
        // where they lie. TODO: they are not shown again when the player
        // comes back after the cell unloaded.
        let mut shown = Vec::new();
        for r in step.dropped {
            let (Some(base), Some(p)) = (cx.rt.base_of(r), cx.rt.placement(r)) else {
                continue;
            };
            let draw = world
                .world_model_of(base)
                .map(|model| sky_game::adapt::Draw {
                    model,
                    transform: sky_world::Transform {
                        position: p.position,
                        rotation: p.angle,
                        scale: 1.0,
                    },
                    actor: None,
                    emittance: None,
                    alternate: world
                        .instance_alternates(base)
                        .as_deref()
                        .map(sky_game::adapt::alternate_textures),
                    water: world.water_type_of(base),
                });
            shown.push((r, base, draw, p.position));
        }
        let exterior = self.travel.as_ref().and_then(Travel::exterior).is_some();
        for (r, base, draw, at) in shown {
            let cell = if exterior {
                CellKey::Grid(sky_game::stream::grid_of(glam::Vec2::new(at[0], at[1])))
            } else {
                CellKey::Interior
            };
            let shown = sc.host.visit(
                cell,
                sky_game::adapt::CellRef {
                    id: r,
                    draw,
                    light: None,
                    enable_parent: None,
                    initially_disabled: false,
                    pick: sky_game::pick::PickRole::Activate,
                    base: Some(base),
                    teleport: None,
                    door: false,
                },
            );
            eprintln!("items: dropped {:08x} (shown: {shown})", r.local_id());
        }
        // Caught pickpocketing where no crime faction answers: the
        // victim fights.
        if let Some((victim, crime)) = caught {
            eprintln!("pickpocket: caught by {:08x}: {crime:?}", victim.0);
            if crime.is_none()
                && let Some(ai) = self.ai.as_mut()
            {
                let me = sc.host.runtime().map(Runtime::player);
                if let Some(me) = me {
                    ai.driver.combat.start(victim, me);
                }
            }
        }
    }

    /// Reading ([`sky_game::books`]): opens the book menu on a book asked
    /// for, turns its pages, takes or closes it, and draws the book with
    /// its pages before the eye.
    fn update_books(&mut self, dt: f32) {
        use sky_game::books::{BOOK_KEY, BookMotion, book_transform};
        use sky_ui::BookEvent;
        let menus_up = (self.ui.is_some() || !self.ui_on) && self.gifts.is_none();
        let mut requests = self.items.take_book_requests();
        if menus_up && let Some(book) = self.read_request.take() {
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                let me = rt.player();
                if rt.item_count(me, book) == 0 {
                    rt.add_item(me, book, 1);
                }
            }
            requests.push(sky_game::item_menus::BookRequest {
                book,
                from: sky_runtime::books::ReadFrom::Inventory,
            });
        }
        for request in requests {
            if self.reading.is_none() {
                self.open_book(request);
            }
        }
        let Some(r) = self.reading.as_mut() else {
            return;
        };
        let events = self
            .ui
            .as_mut()
            .map(sky_ui::UiLayer::take_book_events)
            .unwrap_or_default();
        let mut take = false;
        for e in events {
            match e {
                BookEvent::Turn(d) if !r.closing && !r.view.note => {
                    let turned = self
                        .ui
                        .as_mut()
                        .and_then(|u| u.book_pages())
                        .is_some_and(|p| p.turn(2 * d));
                    if turned {
                        r.play(if d > 0 {
                            BookMotion::PageForward
                        } else {
                            BookMotion::PageBack
                        });
                        r.pages_dirty = true;
                    }
                }
                BookEvent::Take if !r.closing => take = true,
                BookEvent::Close if !r.closing => {
                    r.play(BookMotion::Close);
                    r.closing = true;
                }
                _ => {}
            }
        }
        r.pose.advance(dt);
        let request = r.request;
        if take {
            let taken = self.take_book(request);
            eprintln!("book {:08x}: taken: {taken}", request.book.0);
            if let (true, Some(r)) = (taken, self.reading.as_mut()) {
                r.play(BookMotion::Close);
                r.closing = true;
            }
        }
        let Some(r) = self.reading.as_mut() else {
            return;
        };
        if r.closing && r.pose.done() {
            self.close_book();
            return;
        }
        if r.pages_dirty {
            r.pages_dirty = false;
            let note = r.view.note;
            let vfs = &self.vfs;
            let paper: &Option<sky_game::books::Rgba> = self.book_paper[usize::from(note)]
                .get_or_insert_with(|| {
                    vfs.as_ref().and_then(|v| {
                        sky_game::books::load_rgba(v, sky_game::books::paper_texture(note))
                    })
                });
            let shown = if note { 1 } else { 2 };
            for k in 0..shown {
                let Some(px) = self.ui.as_mut().and_then(|u| u.book_page_rgba(k)) else {
                    continue;
                };
                let n = sky_game::books::PAGE_PIXELS;
                let text = sky_game::books::Rgba {
                    width: n,
                    height: n,
                    pixels: px,
                };
                let page = sky_game::books::compose_page(
                    paper.as_ref(),
                    &text,
                    sky_game::books::page_left(note),
                );
                if let Some(gfx) = self.gfx.as_mut()
                    && let Err(e) = gfx.renderer.write_rgba_texture(
                        sky_game::books::PAGE_TEXTURES[k],
                        page.width,
                        page.height,
                        &page.pixels,
                    )
                {
                    eprintln!("book page {k}: {e}");
                }
            }
        }
        let Some(r) = self.reading.as_ref() else {
            return;
        };
        let pose = r.clip().map(|c| sky_render::ClipMix::new(&[c]));
        let at = book_transform(self.camera.position, self.camera.forward(), r.view.note);
        if let Some(scene) = self.scene.as_mut() {
            scene.set_actor_motion(BOOK_KEY, at, pose);
        }
    }

    /// Opens the book menu on `request` (see [`Self::update_books`]):
    /// reading it does what it does first (a tome it teaches from the
    /// inventory is used up and opens nothing).
    fn open_book(&mut self, request: sky_game::item_menus::BookRequest) {
        use sky_game::books::{BOOK_KEY, BookClips, BookTexts, Reading, book_transform, book_view};
        use sky_runtime::books::ReadFrom;
        let (Some(world), Some(vfs)) = (self.world.clone(), self.vfs.clone()) else {
            return;
        };
        let Some(view) = book_view(&world, self.names.as_ref(), request.book) else {
            return;
        };
        let texts = match (&self.book_texts, &self.names) {
            (Some(t), _) => t.clone(),
            (None, Some(n)) => BookTexts::load(&world, n),
            (None, None) => BookTexts::default(),
        };
        self.book_texts = Some(texts.clone());
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        if rt.combat_target(me).is_some() {
            if let Some(ui) = self.ui.as_mut() {
                ui.notify(&texts.in_combat);
            }
            return;
        }
        let read = rt.read_book(me, request.book, request.from);
        let take = match request.from {
            _ if view.cant_be_taken => None,
            ReadFrom::Inventory => None,
            ReadFrom::World(r) => Some(rt.stolen_from(r, me).is_some()),
            ReadFrom::Container(c) => Some(!rt.is_dead(c) && rt.stolen_from(c, me).is_some()),
        };
        let names = self.names.as_ref();
        let notes = texts.notes(&read, |s| {
            names.and_then(|n| n.full(&world, s)).unwrap_or_default()
        });
        eprintln!(
            "book {:08x} {:?}: {} ({:?}): {read:?}",
            request.book.0, view.name, view.model, request.from
        );
        if let Some(ui) = self.ui.as_mut() {
            for n in &notes {
                ui.notify(n);
            }
        }
        if read.consumed {
            return;
        }
        let Some(pages) = self
            .ui
            .as_mut()
            .and_then(|u| u.open_book(&view.text, view.note, take))
        else {
            eprintln!("book {:08x}: no book menu", request.book.0);
            return;
        };
        eprintln!("book {:08x}: {pages} pages", request.book.0);
        let clips = BookClips::load(&vfs, sky_game::books::book_project(view.note), view.note);
        let reading = Reading::new(request, view, clips);
        let at = book_transform(
            self.camera.position,
            self.camera.forward(),
            reading.view.note,
        );
        if let Some(scene) = self.scene.as_mut() {
            scene.add_instances([sky_render::Instance {
                model: BOOK_KEY.to_owned(),
                transform: at,
                actor: Some(Arc::new(reading.recipe())),
                emittance: None,
                alternate: None,
                water: None,
            }]);
        }
        self.reading = Some(reading);
    }

    /// The book menu's Take.
    fn take_book(&mut self, request: sky_game::item_menus::BookRequest) -> bool {
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            return false;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return false;
        };
        let ai = self.ai.as_ref();
        let witnesses =
            |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.driver.combat.witnesses(rt));
        let mut cx = sky_game::item_menus::ItemsContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
            witnesses: &witnesses,
        };
        self.items.take_book(&mut cx, self.ui.as_mut(), request)
    }

    /// Takes the book menu and the book down.
    fn close_book(&mut self) {
        if self.reading.take().is_none() {
            return;
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.close_book();
        }
        if let Some(scene) = self.scene.as_mut() {
            scene.retain_instances(|key, _| key != sky_game::books::BOOK_KEY);
        }
    }

    /// The skills and level-up menus: K or `--skills-at` opens them.
    fn update_progression(&mut self) {
        let frame = self.total_frames;
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        if let Some((level, xp)) = self.start_progression.take() {
            if let Some(l) = level {
                rt.set_player_level(l);
            }
            if let Some(xp) = xp {
                rt.add_player_xp(xp);
            }
            eprintln!(
                "progression: level {}, {:.0} xp ({:.0}% of the next level)",
                rt.player_level(),
                rt.player_xp(),
                rt.level_meter() * 100.0
            );
        }
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let mut cx = sky_game::progression_menus::ProgressionContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
        };
        let at_frame = self.skills_at.is_some_and(|n| frame >= n);
        if std::mem::take(&mut self.skills_request) || at_frame {
            self.skills_at = None;
            let opened = !ui.wants_input() && self.progression.open(&mut cx, ui);
            eprintln!(
                "progression: skills menu {}",
                if opened { "opened" } else { "not opened" }
            );
        }
        self.progression.update(&mut cx, ui);
    }

    /// The crafting menu ([`sky_game::crafting_menu`]): opens it on a
    /// workbench the player used, and makes, improves, mixes and
    /// enchants what the player chooses in it.
    fn update_crafting(&mut self) {
        use sky_game::crafting_menu::{CraftContext, CraftingSession, MenuTexts};
        // Not before `--give` gave the materials.
        let menus_up = (self.ui.is_some() || !self.ui_on) && self.gifts.is_none();
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            return;
        };
        let names = self.names.as_ref();
        // Read once the string tables are in (until then, the English
        // defaults).
        if self.craft_texts.is_none() && names.is_some() {
            self.craft_texts = Some(MenuTexts::read(&world, names));
        }
        let english;
        let texts = match &self.craft_texts {
            Some(t) => t,
            None => {
                english = MenuTexts::default();
                &english
            }
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let mut cx = CraftContext {
            rt,
            world: &world,
            names,
            catalog: &mut self.items.catalog,
            texts,
        };
        if menus_up
            && self.crafting.is_none()
            && let Some(target) = self.bench_activation.take()
        {
            let bench = cx
                .rt
                .base_of(target)
                .and_then(|b| sky_game::crafting::bench_of(&world, b));
            match (bench, self.ui.as_mut().and_then(|u| u.crafting())) {
                (Some((bench, keywords)), Some(menu)) => {
                    // `--craft`: stand at the bench, facing it.
                    if std::mem::take(&mut self.craft_flag)
                        && let Some(at) = cx.rt.position(target).map(Vec3::from)
                    {
                        let player = self.camera.position - Vec3::Z * EYE_HEIGHT;
                        let away = (player - at).truncate().normalize_or(glam::Vec2::X);
                        let feet = at + away.extend(0.0) * 150.0;
                        if let Some(rig) = self.rig.as_mut() {
                            rig.teleport(feet + Vec3::Z * 8.0);
                        }
                        self.camera.position = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
                        self.camera.yaw = (-away.y).atan2(-away.x);
                        self.camera.pitch = -0.3;
                    }
                    let mut session = CraftingSession::new(bench, keywords);
                    let t = Instant::now();
                    let view = session.view(&mut cx);
                    let lines = view.items.len();
                    menu.open(session.kind(), view);
                    eprintln!(
                        "crafting: {bench:?} at {:08x}: {lines} lines, opened in {:.2?}",
                        target.0,
                        t.elapsed()
                    );
                    self.crafting = Some(session);
                }
                (Some((bench, _)), None) => eprintln!("crafting: {bench:?}: no crafting menu"),
                (None, _) => {}
            }
        }
        let Some(session) = self.crafting.as_mut() else {
            return;
        };
        let Some(ui) = self.ui.as_mut() else {
            self.crafting = None;
            return;
        };
        let mut changed = false;
        let mut notes = Vec::new();
        let mut closed = false;
        for e in ui.take_crafting_events() {
            match e {
                sky_ui::CraftingEvent::Closed => closed = true,
                sky_ui::CraftingEvent::Highlight { .. } => {}
                e => {
                    notes.extend(session.handle(e, &mut cx));
                    changed = true;
                }
            }
        }
        if changed {
            let view = session.view(&mut cx);
            let result = session.result(&mut cx);
            if let Some(menu) = ui.crafting() {
                menu.update_view(view);
                menu.show_result(result);
            }
        }
        for n in notes {
            ui.notify(&n);
        }
        // What crafting taught (effects, enchantments) the items' step
        // tells.
        if closed {
            eprintln!("crafting: closed");
            self.crafting = None;
            // Leaving the menu leaves the bench: the exit plays.
            self.furniture.sit_request = None;
            self.stand_up();
        }
    }

    /// A number in 0..1 for the lockpicking game (xorshift).
    fn lock_random(&mut self) -> f32 {
        let mut x = self.lock_random;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.lock_random = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A locked door or container activated, and the lock being picked:
    /// the menu's input, the runtime's answer, the lock and the pick
    /// drawn ([`sky_game::lockpicking`]).
    fn update_lockpicking(&mut self, dt: f32) {
        use sky_game::lockpicking::{Begin, LockInput, LockStep, LockTexts, Lockpicking};
        // Not before `--give` gave the picks.
        let menus_up = (self.ui.is_some() || !self.ui_on) && self.gifts.is_none();
        let rand = [self.lock_random(), self.lock_random()];
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            return;
        };
        let names = self.names.as_ref();
        let texts = self
            .lock_texts
            .get_or_insert_with(|| LockTexts::read(&world, names))
            .clone();
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let mut reactivate = None;
        if menus_up
            && self.lockpicking.is_none()
            && let Some(target) = self.lock_activation.take()
        {
            match Lockpicking::begin(rt, target, &texts, rand) {
                Begin::Unlocked => reactivate = Some(target),
                Begin::OpenedWithKey(key) => {
                    eprintln!("lock {:08x}: opened with {:08x}", target.0, key.0);
                    reactivate = Some(target);
                }
                Begin::Refused(text) => match self.ui.as_mut() {
                    Some(ui) => ui.notify(&text),
                    None => eprintln!("notification: {text}"),
                },
                Begin::Picking(l) => match self.ui.as_mut().and_then(|u| u.lockpicking()) {
                    Some(menu) => {
                        eprintln!(
                            "lock {:08x}: picking, sweet spot {:.1}° at {:.1}°",
                            target.0, l.game.geometry.sweet, l.game.center
                        );
                        menu.open(&l.info(rt));
                        self.lockpicking = Some(l);
                    }
                    None => eprintln!("lock {:08x}: no lockpicking menu", target.0),
                },
            }
        }
        let mut done = false;
        if let Some(l) = self.lockpicking.as_mut() {
            let ai = self.ai.as_ref();
            let witnesses =
                |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.driver.combat.witnesses(rt));
            let mut input = LockInput::default();
            if let Some(ui) = self.ui.as_mut() {
                input.exit = ui
                    .take_lockpicking_events()
                    .contains(&sky_ui::LockpickingEvent::Exit);
                if let Some(menu) = ui.lockpicking() {
                    input.mouse_dx = menu.take_mouse();
                    input.arrows = menu.arrow_turn();
                    input.turning = menu.turning();
                }
            }
            let step = l.step(rt, input, dt, &texts, &witnesses);
            let mut message = None;
            match &step {
                LockStep::Picking => {}
                LockStep::Broke { picks_left } => {
                    eprintln!("lock {:08x}: a pick broke, {picks_left} left", l.target.0);
                    if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                        menu.set_info(&l.info(rt));
                    }
                }
                LockStep::Opened { key, crime } => {
                    eprintln!(
                        "lock {:08x}: opened (key {key:?}, crime {crime:?})",
                        l.target.0
                    );
                    done = true;
                    // A container opens; a door stays as it is, unlocked.
                    let container = sc
                        .host
                        .base_of(l.target)
                        .and_then(|b| world.with_record(b, |info, _| info.signature.0))
                        .and_then(Result::ok)
                        .is_some_and(|sig| &sig == b"CONT");
                    if container {
                        reactivate = Some(l.target);
                    }
                }
                LockStep::Left { message: m, crime } => {
                    eprintln!("lock {:08x}: left (crime {crime:?})", l.target.0);
                    message = m.clone();
                    done = true;
                }
            }
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                if done {
                    menu.close();
                } else {
                    menu.set_state(l.game.pick, l.game.lock, l.game.health);
                }
            }
            if let (Some(text), Some(ui)) = (message, self.ui.as_mut()) {
                ui.notify(&text);
            }
            if let Some(scene) = self.scene.as_mut() {
                use sky_game::lockpicking::{LOCK_DRAW_KEY, PICK_DRAW_KEY};
                if done {
                    scene.remove_moving(LOCK_DRAW_KEY);
                    scene.remove_moving(PICK_DRAW_KEY);
                } else {
                    let (lock_model, pick_model) = self
                        .lock_models
                        .get_or_insert_with(|| sky_game::lockpicking::models(&world));
                    let (lock, pick) = l.transforms(self.camera.position, self.camera.forward());
                    scene.set_moving(LOCK_DRAW_KEY, lock_model, lock);
                    scene.set_moving(PICK_DRAW_KEY, pick_model, pick);
                }
            }
        }
        if done {
            self.lockpicking = None;
        }
        if let Some(target) = reactivate {
            self.activate_again(target);
        }
    }

    /// Activates `target` again for the player (a lock its key or a pick
    /// opened): the container menu opens, a door opens or leads on.
    fn activate_again(&mut self, target: GlobalFormId) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        let action = rt.activate(target, Some(me)).action;
        eprintln!(
            "activate {:08x} again: {}",
            target.local_id(),
            describe(&action)
        );
        match action {
            DefaultAction::Teleport(t) => self.teleport = Some((t, Instant::now())),
            DefaultAction::Container => self.item_activation = Some((target, action)),
            _ => {}
        }
    }

    /// The conversation goes on: the speaker's lines are shown and
    /// voiced, the player's choices answered. Lines scripts make actors
    /// say (`Say`) are voiced where they stand.
    fn update_dialogue(&mut self, dt: f32) {
        if let Some(speaker) = self.talk_to
            && self.names.is_some()
            && self.ui.as_mut().is_some_and(|u| u.dialogue().is_some())
            && self
                .scripts
                .as_ref()
                .is_some_and(|s| s.host.runtime().is_some() && s.host.base_of(speaker).is_some())
        {
            self.talk_to = None;
            self.start_dialogue(speaker);
        }
        if let Some(speaker) = self.talk_request.take() {
            self.start_dialogue(speaker);
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let names = self.names.as_ref();
        let mouth = |rt: &Runtime, speaker| {
            rt.position(speaker)
                .map(|p| [p[0], p[1], p[2] + SPEAKER_MOUTH_HEIGHT])
        };
        // Lines said outside a conversation: voiced, their fragments run
        // at once (nothing waits on them yet), subtitles to the log.
        for line in rt.take_say_requests() {
            let said = dialogue::spoken(rt, names, vec![line]);
            for s in said {
                for l in &s.said {
                    eprintln!("say {:08x}: {:?}", s.line.speaker.local_id(), l.text);
                }
                if let (Some(audio), Some(at), Some(l)) = (
                    self.audio.as_mut(),
                    mouth(rt, s.line.speaker),
                    s.said.first(),
                ) && let Some(v) = &l.voice
                {
                    audio.speak(v, at);
                }
                rt.dialogue_line_ended(&s.line);
            }
        }
        let Some(talk) = self.talk.as_mut() else {
            return;
        };
        let speaker = talk.conversation.speaker();
        let Some(menu) = self.ui.as_mut().and_then(UiLayer::dialogue) else {
            // The menus went away under the conversation.
            rt.dialogue_close(speaker);
            self.talk = None;
            return;
        };
        for e in menu.take_events() {
            match e {
                DialogueEvent::Topic(_) if talk.conversation.is_leaving() => {}
                DialogueEvent::Topic(i) => {
                    let Some(choice) = talk.choices.get(i) else {
                        continue;
                    };
                    let lines = rt.dialogue_choose(speaker, choice.topic);
                    eprintln!(
                        "dialogue: topic {i} ({:08x}), {} responses",
                        choice.topic.local_id(),
                        lines.len()
                    );
                    talk.choices.clear();
                    menu.set_topics(&[]);
                    talk.conversation.say(dialogue::spoken(rt, names, lines));
                }
                // Leaving again does not pick another goodbye.
                DialogueEvent::Leave if talk.conversation.is_leaving() => {}
                DialogueEvent::Leave => {
                    let lines = rt.dialogue_end(speaker);
                    talk.choices.clear();
                    menu.set_topics(&[]);
                    talk.conversation.leave(dialogue::spoken(rt, names, lines));
                }
                DialogueEvent::Skip => talk.conversation.skip(),
            }
        }
        if let Some(audio) = self.audio.as_mut() {
            for (id, played) in audio.take_speech_ended() {
                if talk.voice == Some(id) {
                    talk.voice = None;
                    if played {
                        talk.conversation.voice_ended();
                    } else {
                        talk.conversation.voice_failed();
                    }
                }
            }
        }
        for step in talk.conversation.update(dt) {
            match step {
                Step::Say {
                    speaker,
                    text,
                    voice,
                } => {
                    eprintln!(
                        "dialogue: {text:?} ({})",
                        voice.as_deref().unwrap_or("no voice")
                    );
                    menu.subtitle(&text);
                    talk.voice = match (self.audio.as_mut(), voice, mouth(rt, speaker)) {
                        (Some(audio), Some(v), Some(at)) => Some(audio.speak(&v, at)),
                        _ => None,
                    };
                    if talk.voice.is_none() {
                        talk.conversation.voice_failed();
                    }
                }
                Step::Silence => {
                    menu.subtitle("");
                    if let (Some(audio), Some(v)) = (self.audio.as_mut(), talk.voice.take()) {
                        audio.stop_speech(v);
                    }
                }
                Step::Ended(line) => rt.dialogue_line_ended(&line),
                Step::Topics => {
                    talk.choices = rt.dialogue_topics(speaker);
                    let topics = dialogue::menu_topics(rt, names, &talk.choices);
                    eprintln!(
                        "dialogue: topics {:?}",
                        topics.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()
                    );
                    if topics.is_empty() {
                        // Nothing to ask: the conversation is over.
                        let lines = rt.dialogue_end(speaker);
                        talk.conversation.leave(dialogue::spoken(rt, names, lines));
                    } else {
                        menu.set_topics(&topics);
                        if let Some(i) = self.talk_topic.take() {
                            menu.choose(i.min(topics.len() - 1));
                        }
                    }
                }
                Step::Close => {
                    // After a response flagged goodbye the conversation
                    // is still on in the runtime; no goodbye is picked.
                    rt.dialogue_close(speaker);
                    menu.close();
                    eprintln!("dialogue: over");
                }
            }
        }
        if talk.conversation.is_closed() {
            self.talk = None;
        }
    }

    /// The HUD follows the game; the menus run for `dt`.
    fn update_ui(&mut self, dt: f32) {
        self.ensure_ui();
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        if let Some(text) = self.ui_message.take() {
            ui.message(&text, &[]);
        }
        let runtime = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let state = hud_state(runtime, self.camera.yaw, self.prompt.as_deref());
        ui.update(Duration::from_secs_f32(dt), &state);
        for a in ui.take_answers() {
            eprintln!(
                "message box: {:?} answered {:?}",
                a.request.text,
                a.request.buttons[a.button.min(a.request.buttons.len() - 1)]
            );
        }
        if ui.wants_input() {
            // Movement keys and a mouse button held when the menu
            // opened are let go.
            self.input = MoveInput::default();
            self.looking = false;
        } else {
            // Keys the menu did not use, still held as it closed, are
            // the game's again (as held: no one-off action fires).
            let walking = self.rig.as_ref().is_some_and(|r| r.mode() == Mode::Walk);
            for code in self.keys.resume(false) {
                let _ = apply_key(&mut self.input, code, true, true, walking);
            }
        }
    }

    /// Where the player is, for a save.
    fn player_state(&self) -> Option<sky_save::PlayerState> {
        let space = match self.travel.as_ref()?.current() {
            SpaceKey::Interior(c) => sky_save::Space::Interior(c),
            SpaceKey::Exterior(ws) => sky_save::Space::Exterior(ws),
        };
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        Some(sky_save::PlayerState {
            space,
            position: feet.to_array(),
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            flying: self.rig.as_ref().is_none_or(|r| r.mode() == Mode::Fly),
        })
    }

    /// Snapshots the game now and writes it to `path` on a worker.
    fn save(&mut self, path: PathBuf, what: &str) {
        if self.death.is_dead() {
            eprintln!("save: no {what}: the player is dead");
            return;
        }
        let check = self.saves.flow.check_save();
        if let saves::SaveCheck::Refuse(why) = check {
            eprintln!("save: no {what}: {why}");
            return;
        }
        let player = self.player_state();
        let t = Instant::now();
        let state = saves::world_state(self.ai.as_ref(), self.rig.as_ref().map(|r| &r.world));
        let game_state = t.elapsed();
        let (Some(sc), Some(world)) = (self.scripts.as_mut(), self.world.clone()) else {
            eprintln!("save: scripts are off; nothing to save");
            return;
        };
        let Some((save, snapshot)) = saves::capture(&mut sc.host, player, state, what) else {
            eprintln!("save: the scripts are still starting");
            return;
        };
        let pending = PendingSave {
            save,
            path,
            snapshot: snapshot + game_state,
        };
        if check == saves::SaveCheck::Queue {
            eprintln!("save: {what} waits for the save being written");
            self.saves.flow.queue(pending);
            return;
        }
        self.write_save(pending, world);
    }

    fn write_save(&mut self, p: PendingSave, world: Arc<sky_world::World<'static>>) {
        self.saves.writing = Some(saves::spawn_write(p.save, world, p.path, p.snapshot));
        self.saves.flow.writing_started();
    }

    /// Starts loading the quicksave on a worker.
    fn quickload(&mut self) {
        let path = saves::quicksave_path(&self.saves.dir);
        if !path.exists() {
            eprintln!("load: no quicksave at {}", path.display());
            return;
        }
        self.load_save(path);
    }

    /// After the player's death: its newest save (the quicksave or the
    /// autosave) loads; without one it stays dead.
    fn load_last_save(&mut self) {
        let saves = [
            saves::quicksave_path(&self.saves.dir),
            saves::autosave_path(&self.saves.dir),
        ];
        match sky_game::player::newest_save(&saves) {
            Some(path) => {
                eprintln!("death: loading {}", path.display());
                self.load_save(path.to_path_buf());
            }
            None => eprintln!(
                "death: no save in {} to load; the player stays dead",
                self.saves.dir.display()
            ),
        }
    }

    /// Starts loading the save at `path` on a worker.
    fn load_save(&mut self, path: PathBuf) {
        if self.saves.flow.is_loading() {
            eprintln!("load: already loading");
            return;
        }
        let (Some(sc), Some(world), Some(vfs)) =
            (self.scripts.as_ref(), self.world.clone(), self.vfs.clone())
        else {
            eprintln!("load: scripts are off; nothing to load into");
            return;
        };
        if !self.saves.flow.start_load() {
            return;
        }
        let warm = sc.host.reference_ids();
        self.saves.loading = Some(saves::spawn_load(path, world, vfs, sc.log.clone(), warm));
    }

    /// Takes finished saves and loads from their workers.
    fn poll_saves(&mut self) {
        if let Some(rx) = &self.saves.writing {
            match rx.try_recv() {
                Ok(Ok(w)) => {
                    let t = w.times;
                    eprintln!(
                        "save: {} ({:.1} KiB): snapshot {:.2?} (frame), encode {:.2?}, write {:.2?}",
                        w.path.display(),
                        t.bytes as f64 / 1024.0,
                        t.snapshot,
                        t.encode,
                        t.write
                    );
                    self.saves.writing = None;
                }
                Ok(Err(e)) => {
                    eprintln!("save failed: {e}");
                    self.saves.writing = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    eprintln!("save failed: the writer thread died");
                    self.saves.writing = None;
                }
            }
            if self.saves.writing.is_none()
                && let Some(next) = self.saves.flow.writing_done()
            {
                match self.world.clone() {
                    Some(world) => self.write_save(next, world),
                    None => while self.saves.flow.writing_done().is_some() {},
                }
            }
        }
        let travelling = self.travel.as_ref().is_some_and(Travel::is_waiting);
        if let Some(l) = self.saves.flow.ready(travelling) {
            self.apply_load(l);
            return;
        }
        let Some(rx) = &self.saves.loading else {
            return;
        };
        let loaded = match rx.try_recv() {
            Ok(Ok(l)) => Some(l),
            Ok(Err(e)) => {
                eprintln!("load failed: {e}");
                None
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                eprintln!("load failed: the loader thread died");
                None
            }
        };
        self.saves.loading = None;
        let ok = loaded.is_some();
        match self.saves.flow.load_done(loaded, travelling) {
            Some(l) => self.apply_load(l),
            None if ok => eprintln!("load: ready; swapping in when the door trip ends"),
            None => {}
        }
    }

    /// Swaps in a loaded save: the runtime, the clock and the player.
    /// Ends the conversation the player is in, if any: closed in the
    /// runtime and in the menu (the player died, or a save loads).
    fn end_talk(&mut self) {
        let Some(talk) = self.talk.take() else {
            return;
        };
        let speaker = talk.conversation.speaker();
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.dialogue_close(speaker);
        }
        if let Some(menu) = self.ui.as_mut().and_then(UiLayer::dialogue) {
            menu.close();
        }
        eprintln!("dialogue: over");
    }

    fn apply_load(&mut self, mut l: Loaded) {
        let t = Instant::now();
        // A save of another space: the cells shown now are left behind,
        // so they must not load into the restored game.
        let here = self.player_state().map(|p| p.space);
        let same_space = match (l.player.map(|p| p.space), here) {
            (Some(saved), Some(now)) => saved == now,
            _ => true,
        };
        // The conversation, the arrows in the air and the player's block
        // and draw belong to the game left behind.
        self.end_talk();
        self.talk_request = None;
        self.acts.clear();
        self.death.loaded();
        // The blood and sprays of the game left behind go.
        self.hit_effects.clear();
        // So do the item menus and the favourites (not saved yet).
        self.items = Default::default();
        self.item_activation = None;
        self.pickpocket_request = None;
        self.read_request = None;
        self.close_book();
        self.lock_activation = None;
        self.bench_activation = None;
        // The furniture too: the player is not on the old game's chair.
        self.forget_furniture();
        if self.crafting.take().is_some()
            && let Some(menu) = self.ui.as_mut().and_then(|u| u.crafting())
        {
            menu.close();
        }
        if self.lockpicking.take().is_some() {
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                menu.close();
            }
            if let Some(scene) = self.scene.as_mut() {
                scene.remove_moving(sky_game::lockpicking::LOCK_DRAW_KEY);
                scene.remove_moving(sky_game::lockpicking::PICK_DRAW_KEY);
            }
        }
        if let Some(ui) = self.ui.as_mut()
            && let Some(kind) = ui.open_item_menu()
            && let Some(m) = ui.item_menu(kind)
        {
            m.close();
        }
        if let Some(ai) = self.ai.as_mut() {
            // Out of the old runtime, before the new one comes.
            ai.drop_summons(self.scripts.as_mut().map(|s| &mut s.host));
            ai.driver.combat.loaded();
        }
        // The AI reads its cells again over the new runtime, each actor
        // resuming what it did; moved clutter and corpses take their
        // saved state as they come into the world.
        saves::apply_world(
            std::mem::take(&mut l.world),
            self.ai.as_mut(),
            self.rig.as_mut().map(|r| &mut r.world),
        );
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let old = sc
            .host
            .load_runtime(l.runtime, Some(l.info.game_days), same_space);
        // The game left behind is large (its record caches): it is
        // dropped on a worker, not in this frame.
        if let Some(old) = old {
            std::thread::spawn(move || drop(old));
        }
        // An arrest or a trespass under way belongs to the game left
        // behind.
        if let Some(rt) = sc.host.runtime_mut() {
            self.law.loaded(rt);
        }
        // The new runtime is told the sky's place again.
        self.weather_view.place = None;
        let hour = (l.info.game_days * 24.0).rem_euclid(24.0) as f32;
        self.clock.hour = hour;
        if let Some(sky) = self.sky.as_mut() {
            sky.clock.hour = hour;
        }
        let swap = t.elapsed();
        let lt = l.times;
        eprintln!(
            "load: {} ({:.1} KiB, {}): read {:.2?}, decode {:.2?}, restore {:.2?} (worker), swap {:.2?} (frame)",
            l.path.display(),
            lt.bytes as f64 / 1024.0,
            l.info.description,
            lt.read,
            lt.decode,
            lt.restore,
            swap
        );
        if !l.report.missing_plugins.is_empty() || l.report.dropped_forms > 0 {
            eprintln!(
                "load: plugins missing {:?}, {} form references dropped",
                l.report.missing_plugins, l.report.dropped_forms
            );
        }
        let r = &l.restore;
        if r.vm.stacks_dropped + r.vm.instances_dropped + r.refs_dropped > 0 {
            eprintln!(
                "load: {} stacks and {} script instances could not be restored, {} references dropped: {:?}",
                r.vm.stacks_dropped, r.vm.instances_dropped, r.refs_dropped, r.vm.notes
            );
        }
        if let Some(p) = l.player {
            self.place_player(p);
        }
    }

    /// Moves the player to a saved place, through a trip when it is in
    /// another space.
    fn place_player(&mut self, p: sky_save::PlayerState) {
        use sky_game::doors::Destination;
        let dest = match p.space {
            sky_save::Space::Interior(cell) => Destination::Interior { cell },
            sky_save::Space::Exterior(world) => Destination::Exterior {
                world,
                at: Vec3::from(p.position),
            },
        };
        let rotation = [0.0, 0.0, std::f32::consts::FRAC_PI_2 - p.yaw];
        let (Some(travel), Some(scene)) = (self.travel.as_mut(), self.scene.as_mut()) else {
            return;
        };
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: self.rig.as_mut().map(|r| &mut r.world),
        };
        let trip = travel.travel_to(dest, p.position, rotation, &mut sink, host, Instant::now());
        match trip {
            Trip::Arrived(a) => {
                self.saves.flow.load_trip_started();
                self.arrive(*a);
                self.camera.pitch = p.pitch;
            }
            Trip::Waiting => {
                self.saves.flow.load_trip_started();
                eprintln!("load: going to {:?}, fading out", p.space);
            }
            Trip::Nowhere => eprintln!("load: the saved space {:?} cannot be shown", p.space),
            // Loads wait for trips to end (`Flow`), so this is not expected.
            Trip::Busy => eprintln!("load: busy going through a door; the player stays"),
        }
    }

    fn key(&mut self, code: KeyCode, pressed: bool, repeat: bool, el: &ActiveEventLoop) {
        let menu_open = self.ui.as_ref().is_some_and(UiLayer::wants_input);
        match self.keys.route(menu_open, code, pressed, repeat) {
            KeyRoute::Game => {}
            KeyRoute::Menu(k) => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.key(k, pressed);
                }
                return;
            }
            KeyRoute::Dropped => return,
        }
        let walking = self.rig.as_ref().is_some_and(|r| r.mode() == Mode::Walk);
        match apply_key(&mut self.input, code, pressed, repeat, walking) {
            KeyAction::None => {}
            KeyAction::Jump => self.jump = true,
            KeyAction::ToggleFly => self.toggle_fly(),
            KeyAction::ToggleTorch => self.torch = !self.torch,
            KeyAction::Activate => self.activate = Some(Instant::now()),
            KeyAction::QuickSave => {
                let path = saves::quicksave_path(&self.saves.dir);
                self.save(path, "quicksave");
            }
            KeyAction::QuickLoad => self.quickload(),
            KeyAction::Attack { power } => {
                self.acts.push(if power { Act::Power } else { Act::Attack });
            }
            KeyAction::AttackRelease => self.acts.push(Act::Loose),
            KeyAction::Block(on) => self.acts.push(if on { Act::Block } else { Act::Unblock }),
            KeyAction::DualAttack { power } => {
                self.acts
                    .push(if power { Act::DualPower } else { Act::Dual });
            }
            KeyAction::NextWeapon => self.acts.push(Act::Weapon),
            KeyAction::NextSpell => self.acts.push(Act::Spell),
            KeyAction::Shout(on) => self
                .acts
                .push(if on { Act::Shout } else { Act::ShoutRelease }),
            KeyAction::Sneak => self.acts.push(Act::Sneak),
            KeyAction::Inventory => self.inventory_request = true,
            KeyAction::Skills => self.skills_request = true,
            KeyAction::Ready => self.acts.push(Act::Ready),
            KeyAction::ToggleWalk => self.acts.push(Act::Walk),
            KeyAction::TogglePov => self.acts.push(Act::View),
            KeyAction::Exit => el.exit(),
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
                    if let Some(ui) = self.ui.as_mut() {
                        ui.resize(size.width, size.height);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed, event.repeat, el);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    ui.mouse(UiMouse::Move {
                        x: position.x,
                        y: position.y,
                    });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (x, y) = self.cursor;
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    // A menu takes the mouse: no looking around.
                    self.looking = false;
                    if button == MouseButton::Left {
                        ui.mouse(if state == ElementState::Pressed {
                            UiMouse::Down { x, y }
                        } else {
                            UiMouse::Up { x, y }
                        });
                    }
                } else if matches!(button, MouseButton::Left | MouseButton::Right) {
                    self.looking = state == ElementState::Pressed;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let menu = self.ui.as_ref().is_some_and(UiLayer::wants_input);
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if !menu {
                    let was = self.view.third_person;
                    self.view.wheel(notches, self.camera_settings.zoom_step);
                    if was != self.view.third_person {
                        eprintln!(
                            "view: {} person",
                            if self.view.third_person {
                                "third"
                            } else {
                                "first"
                            }
                        );
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if self.max_frames.is_some_and(|n| self.total_frames >= n) {
                    self.log_frame_times();
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            // The lockpicking menu turns the pick with the mouse.
            if let Some(menu) = self
                .ui
                .as_mut()
                .filter(|u| u.lockpicking_open())
                .and_then(|u| u.lockpicking())
            {
                menu.mouse_moved(delta.0 as f32);
            } else if self.looking {
                self.camera.rotate(delta.0 as f32, delta.1 as f32, 0.003);
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        // The compositor paces redraws and sends none while the window is
        // hidden or occluded: keep the game ticking without presenting
        // then, and wake up at least that often to check.
        if self.gfx.is_some() && self.last_redraw.elapsed() >= HIDDEN_TICK * 4 {
            self.tick_hidden();
            if self.max_frames.is_some_and(|n| self.total_frames >= n) {
                el.exit();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN_TICK));
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let started = Instant::now();
    // A launcher instance: its merged view replaces `--data`.
    let resolved = args
        .instance
        .as_deref()
        .map(|i| sky_game::load::resolve_instance(i, args.profile.as_deref()))
        .transpose()?;
    let instance_sources = resolved
        .as_ref()
        .map(|r| sky_game::load::Sources::from_resolved(r, args.ini.as_deref()))
        .transpose()?;
    let data_dir = match (&instance_sources, &args.data) {
        (Some(s), _) => s.data.clone(),
        (None, Some(d)) => d.clone(),
        (None, None) => bail!("pass --data or --instance"),
    };
    let save_dir = args.save_dir.clone().unwrap_or_else(|| {
        resolved
            .as_ref()
            .map_or_else(|| PathBuf::from("saves"), |r| r.saves.clone())
    });
    if let Some(r) = &resolved {
        eprintln!(
            "instance {} profile {}: {} folders, {} plugins",
            r.instance,
            r.profile,
            r.roots.len(),
            r.plugins.len()
        );
    }

    let mut instances: Vec<Instance> = args
        .mesh
        .iter()
        .map(|m| Instance::new(m.clone(), Mat4::IDENTITY))
        .collect();
    if let Some(path) = &args.instances {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        instances.extend(parse_instances(&text)?);
    }
    let stream_config = StreamConfig {
        grass: (!args.no_grass).then(|| sky_world::grass::GrassSettings {
            // 8 units is already 262,144 grid points a cell.
            spacing: args.grass_size.max(8.0),
            ..Default::default()
        }),
        ..StreamConfig::from_grids_to_load(args.grids_to_load)
    };
    let water_options = WaterOptions {
        interior_planes: args.interior_water_planes,
        nif_meshes: !args.no_nif_water,
    };
    let mut pending_exterior = None;
    let (vfs, pending) = if let Some(ws) = args.worldspace.clone() {
        let at = match (args.at.as_deref(), args.pos.as_deref()) {
            (Some(&[x, y]), _) => (x, y),
            (Some(_), _) => bail!("--at takes two numbers"),
            (None, Some(&[x, y, _])) => sky_world::grid_of(x, y),
            (None, _) => (0, 0),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (data, plugins, ini) = (data_dir.clone(), args.plugins.clone(), args.ini.clone());
        let sources = instance_sources.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match sources {
                Some(s) => open_worldspace_from(&s, &ws, at),
                None => open_worldspace(&data, plugins.as_deref(), ini.as_deref(), &ws, at),
            });
        });
        pending_exterior = Some(rx);
        (None, None)
    } else if let Some(cell) = args.cell.clone() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (data, plugins, ini) = (data_dir.clone(), args.plugins.clone(), args.ini.clone());
        let sources = instance_sources.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match sources {
                Some(s) => sky_game::setup::load_cell_from(&s, &cell, water_options),
                None => sky_game::setup::load_cell_with(
                    &data,
                    plugins.as_deref(),
                    ini.as_deref(),
                    &cell,
                    water_options,
                ),
            });
        });
        (None, Some(rx))
    } else {
        if instances.is_empty() {
            bail!("nothing to show: pass --worldspace, --cell, --mesh or --instances");
        }
        let archives = match &instance_sources {
            Some(s) => s
                .data_view()?
                .archive_order(&[], s.ini_text()?.as_deref())?,
            None => {
                let ini_text = args
                    .ini
                    .as_ref()
                    .map(std::fs::read_to_string)
                    .transpose()
                    .context("reading --ini")?;
                sky_game::load::archive_paths(&data_dir, &[], ini_text.as_deref())?
            }
        };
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
        water_types: Vec::new(),
        draw_nif_water: !args.no_nif_water,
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
        emitters: sky_game::emittance::Emitters::default(),
        anim_clock: 0.0,
        activate: None,
        acts: Vec::new(),
        act_script: args.act,
        meet_distance: args.meet_distance,
        meet_ref: args
            .meet_ref
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        gifts: Some(Gifts {
            give: args.give,
            equip: args.equip,
            equip_left: args.equip_left,
            spells: [args.spell_left, args.spell],
            shout: args.shout,
            perks: args.perk,
            globals: args.global,
            bounties: args.bounty,
            craft: args.craft_smoke,
        }),
        law: sky_game::crime::Law::default(),
        crime_texts: sky_game::crime::CrimeTexts::default(),
        held_notices: Default::default(),
        sneaking: false,
        stealth_shown: None,
        spell_lights: Vec::new(),
        stream_damage: [0.0; 2],
        impacts: None,
        hit_effects: Default::default(),
        difficulty: args.difficulty,
        death: sky_game::player::Death::default(),
        death_reload: None,
        reload_after_death: false,
        total_frames: 0,
        max_frames: args.max_frames,
        frame_times: VecDeque::new(),
        render_times: VecDeque::new(),
        vsync: !args.no_vsync,
        grass_fade: args.grass_fade_distance,
        look: args
            .look
            .as_deref()
            .and_then(|l| Some((*l.first()?, *l.get(1)?))),
        start_pos: args
            .pos
            .as_deref()
            .and_then(|p| Some(Vec3::new(*p.first()?, *p.get(1)?, *p.get(2)?))),
        first_frame: false,
        all_resident: false,
        cell: args.cell,
        pending_exterior,
        travel: None,
        world: None,
        stream_config,
        water_options,
        prefetch: !args.no_prefetch,
        weather: args.weather.clone(),
        sky: None,
        sky_assets: None,
        sky_loaded: false,
        sky_ws: None,
        skies: HashMap::new(),
        names: None,
        pending_names: None,
        prompt: None,
        prompt_view: None,
        teleport: None,
        trip: None,
        grid_logged: false,
        clear: CLEAR,
        gfx: None,
        scene: None,
        placeholder: Scene::new(Arc::new(Vfs::builder().build()?), 1),
        camera: FlyCamera::default(),
        physics: None,
        ai_on: scripts_on && !args.no_ai,
        ai: None,
        ai_perf: AiPerf::default(),
        tick_times: VecDeque::with_capacity(TICK_TIMES),
        held_timeouts: 0,
        rig: None,
        start_flying: args.fly,
        jump: false,
        framed: false,
        input: MoveInput::default(),
        looking: false,
        keys: KeyRouter::default(),
        torch: false,
        last: now,
        last_redraw: now,
        title_at: now,
        frames: 0,
        failures_logged: 0,
        failures_logged_cells: 0,
        travel_failures_logged: 0,
        lod: LodView {
            on: !args.no_lod,
            stream: None,
            space: None,
            since: None,
            failures_logged: 0,
        },
        audio: None,
        strides: Default::default(),
        view: sky_game::view::View {
            third_person: args.third_person,
            zoom: sky_game::view::clamp_zoom(args.camera_zoom),
        },
        camera_settings: sky_game::view::CameraSettings::default(),
        player_drawn: false,
        walk_toggle: false,
        player_body: PlayerBodyView::default(),
        audio_backend: if args.no_audio || !cfg!(feature = "audio-device") {
            Backend::Null
        } else {
            Backend::Device
        },
        saves: Saves {
            dir: save_dir,
            autosave: !args.no_autosave,
            writing: None,
            loading: None,
            flow: saves::Flow::default(),
            save_at: args.quicksave_at,
            load_at: args.quickload_at,
            door_at: args.door_at,
            reshow: None,
        },
        ui: None,
        ui_on: !args.no_ui,
        ui_options: UiOptions {
            modded_menus: !args.no_modded_menus,
            ..UiOptions::default()
        },
        data_dir,
        ui_message: args.ui_message,
        talk: None,
        talk_to: args
            .talk_to
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        talk_topic: args.talk_topic,
        talk_request: None,
        items: Default::default(),
        item_activation: None,
        inventory_request: false,
        progression: Default::default(),
        skills_request: false,
        skills_at: args.skills_at,
        start_progression: (args.player_level.is_some() || args.player_xp.is_some())
            .then_some((args.player_level, args.player_xp)),
        inventory_at: args.inventory_at,
        ui_keys_at: sky_game::ui::ui_key_schedule(&args.ui_key_at),
        open_container: args
            .open_container
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        barter_with: args
            .barter_with
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        lock_activation: args
            .lockpick
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        lockpicking: None,
        bench_activation: args
            .craft
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        furniture: sky_game::player_furniture::PlayerFurniture {
            sit_request: args
                .sit
                .map(|id| (GlobalFormId::new(id >> 24, id & 0x00FF_FFFF), SIT_WAIT_FLAG)),
            ..Default::default()
        },
        crafting: None,
        craft_texts: None,
        craft_flag: args.craft.is_some(),
        lock_texts: None,
        lock_models: None,
        read_request: args
            .read
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        reading: None,
        book_texts: None,
        book_paper: [None, None],
        pickpocket_request: args
            .pickpocket
            .map(|id| GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)),
        lock_random: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
            | 1,
        language: args
            .ini
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| sky_ui::translations::language_from_ini(&t))
            .unwrap_or_else(|| sky_ui::translations::DEFAULT_LANGUAGE.to_string()),
        cursor: (0.0, 0.0),
        screenshot: args
            .screenshot
            .filter(|_| !args.screenshot_at.is_empty())
            .map(|p| (args.screenshot_at.clone(), p)),
        weather_view: WeatherView {
            to: args.weather_to.zip(args.weather_at),
            fast: args.weather_fast,
            forced: args.weather,
            ..WeatherView::default()
        },
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(rig) = &app.rig {
        eprintln!("{}", rig.report());
    }
    if app.ai.is_some() {
        eprintln!("{}", app.ai_perf.report());
    }
    if let Some(a) = &app.audio {
        eprintln!("{}", a.report());
    }
    if let Some(ui) = &app.ui {
        let t = ui.timings();
        eprintln!(
            "ui: per frame (last {} frames) mean {:.3?}, max {:.3?}",
            sky_ui::UiTimings::WINDOW,
            t.mean,
            t.max
        );
    }
    if !app.tick_times.is_empty() {
        let mut t: Vec<Duration> = std::mem::take(&mut app.tick_times).into();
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

/// Writes the surface `texture` (the frame about to be presented) as a PNG.
fn screenshot(gpu: &Gpu, texture: &wgpu::Texture, path: &std::path::Path) -> Result<()> {
    let format = texture.format().remove_srgb_suffix();
    let bgra = format == wgpu::TextureFormat::Bgra8Unorm;
    if !bgra && format != wgpu::TextureFormat::Rgba8Unorm {
        bail!("surface format {:?} not supported", texture.format());
    }
    if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
        bail!("the surface cannot be copied from");
    }
    let mut rgba = sky_ui::gpu::read_rgba(&gpu.device, &gpu.queue, texture)?;
    for p in rgba.as_chunks_mut::<4>().0 {
        if bgra {
            p.swap(0, 2);
        }
        p[3] = 255;
    }
    let f = std::fs::File::create(path)?;
    let mut e = png::Encoder::new(
        std::io::BufWriter::new(f),
        texture.width(),
        texture.height(),
    );
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(&rgba)?;
    Ok(())
}

/// Frames a pickpocket request waits for the AI to run its victim.
const PICKPOCKET_WAIT_FRAMES: u64 = 1200;
