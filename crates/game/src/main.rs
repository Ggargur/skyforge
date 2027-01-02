//! `skyforge-viewer`: streams vanilla meshes through the VFS and shows them
//! with a fly camera.
//!
//! ```text
//! skyforge-viewer --data <Skyrim Data dir> --mesh meshes/clutter/barrel01.nif
//! skyforge-viewer --data <Data> --instances placed.txt
//! skyforge-viewer --data <Data> --cell WhiterunBanneredMare [--plugins plugins.txt]
//! skyforge-viewer --data <Data> --worldspace Tamriel --at 4 -3
//! skyforge-viewer --data <Data>                  (the main menu)
//! skyforge-viewer --data <Data> --new-game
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
//! and jumps (`sky_game::physics`); F1 toggles flying, `--fly` starts flying.
//!
//! The controls are the game's, read from `controlmap.txt`
//! (`sky_game::controls`, `docs/getting-started.md`): the mouse looks
//! around with the pointer taken while no menu is up, its buttons use the
//! hands, R draws, E activates, Tab opens the tween menu, Esc twice quits.
//! The viewer's own tools are on F1 to F8.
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

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Parser;
use glam::{Mat4, Vec3};
use sky_audio::{Backend, Engine, EngineConfig};
use sky_game::audio::vfs_reader;
use sky_game::boot::GameLog;
use sky_game::combat::Difficulty;
use sky_game::console_socket::{ConsoleSocket, write_png};
use sky_game::controls::{ControlSettings, PointerGrab, typed_char, wants_pointer};
use sky_game::exterior::{ExteriorSetup, open_worldspace, open_worldspace_from};
use sky_game::frame_pace::{FramePace, refresh_time};
use sky_game::frame_parts::{self, Part};
use sky_game::keys::{Binds, KeyAction, apply_key};
use sky_game::load;
use sky_game::lod::ViewDistances;
use sky_game::main_menu::{Choice, LOGO, MainMenuScreen, logo_camera};
use sky_game::replay::Replay;
use sky_game::scripted::{Script, ScriptedInput};
use sky_game::session::{
    ActTarget, FrameView, Input, Key, Pointer, PointerButton, SavesConfig, Session, SessionConfig,
    UiConfig, WeatherConfig, torch_light,
};
use sky_game::settings::{self, Settings};
use sky_game::setup::CellSetup;
use sky_game::sink::{SceneSink, UiTarget};
use sky_game::sky::{DEFAULT_TIME_SCALE, SkyClock};
use sky_game::stream::StreamConfig;
use sky_game::view::FovSettings;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_render::{
    FlyCamera, Gpu, Instance, Lighting, ModelOptions, MoveInput, Renderer, Scene, ShadingSpace,
    parse_instances, plan_frame,
};
use sky_ui::UiGpu;
use sky_vfs::Vfs;
use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as Logical, KeyCode, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorGrabMode, Window, WindowId};

#[derive(Parser, Debug, Clone)]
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
    /// Start the game's opening: the quest `MQ101` is started once the
    /// scripts are up, and its script takes the player to where it begins.
    /// No `--cell` or `--worldspace` is needed (until then the camera is in
    /// `Tamriel`).
    #[arg(long, conflicts_with_all = ["cell", "worldspace", "no_scripts", "mesh", "instances"])]
    new_game: bool,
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
    /// `fGrassStartFadeDistance`; without it the ini's, else 7000.
    #[arg(long)]
    grass_fade_distance: Option<f32>,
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
    /// Draw the world without the image spaces of its cells and weathers
    /// (to compare).
    #[arg(long)]
    no_image_space: bool,
    /// Debug: draw the effect shapes (`BSEffectShaderProperty`) of placed
    /// references and actors, unanimated, without their particles. Off by
    /// default: their controllers and particle systems are not played
    /// there yet (#208). Spell art is drawn either way.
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
    /// Open character creation (the race menu) once the world is up.
    #[arg(long)]
    race_menu: bool,
    /// The third-person camera's zoom at the start: 0 nearest, 1
    /// farthest.
    #[arg(long, default_value_t = 0.5)]
    camera_zoom: f32,
    /// Start flying instead of walking (F1 toggles).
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
    /// setting). Without it, the journal's settings, then the ini's
    /// `iDifficulty`, then adept.
    #[arg(long)]
    difficulty: Option<sky_game::combat::Difficulty>,
    /// The file the journal's settings are kept in (default:
    /// `preferences.txt` in the launcher's per-user folder; none in a run
    /// with `--max-frames` or `--screenshot-at`).
    #[arg(long)]
    preferences: Option<PathBuf>,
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
    /// from it), torch (F2), cast and release (the right hand's
    /// spell or the staff), castleft and releaseleft, spell (the next
    /// one known), sneak (the left Ctrl key), behind (the player is
    /// put `--meet-distance` behind the nearest armed actor), ready (R),
    /// walk (Caps Lock), forward and sprint (hold W, with left Alt), stop
    /// (let go of the movement keys), jump, view (F), shout and
    /// shoutrelease (Z), or the attack buttons right, rightup, lefthand,
    /// lefthandup and letgo (let go of both without swinging).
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
    /// Debug: this actor (a placed reference, its form id in hex) takes
    /// off and flies a circle over where it stands once the AI runs it;
    /// it must be of a race that flies (a dragon). For smoke runs and
    /// screenshots of flight.
    #[arg(long, value_parser = parse_hex)]
    fly_actor: Option<u32>,
    /// Debug: with `--fly-actor`, the actor fights the player (its fight
    /// flies it: it circles, hovers, dives and lands by its combat
    /// style) instead of circling.
    #[arg(long, requires = "fly_actor")]
    fly_fight: bool,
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
    /// Open the training menu with this trainer (a placed actor whose
    /// class teaches a skill; `--give Gold001:500` gives gold) once the
    /// scripts and menus are up: its form id in hex, as `--talk-to` (for
    /// smoke runs and screenshots).
    #[arg(long, value_parser = parse_hex)]
    train_with: Option<u32>,
    /// Open the journal on its quests page (J) at this presented frame.
    #[arg(long)]
    journal_at: Option<u64>,
    /// Open the journal on its system page (Escape) at this presented
    /// frame.
    #[arg(long)]
    pause_at: Option<u64>,
    /// Open the tween menu (Tab) at this presented frame (for smoke runs).
    #[arg(long)]
    tween_at: Option<u64>,
    /// Open the favourites menu at this presented frame, as Q does (for
    /// smoke runs; `--ui-key-at` marks favourites with `f` first).
    #[arg(long)]
    favorites_at: Option<u64>,
    /// Open the wait menu at this presented frame, as T does (for smoke
    /// runs; `--ui-key-at` moves the slider and presses Enter).
    #[arg(long)]
    wait_at: Option<u64>,
    /// Activate this locked door or container once the scripts and menus
    /// are up (its key, or the lockpicking menu; `--give Lockpick:5`
    /// gives picks): its form id in hex, as `--talk-to` (for smoke runs).
    #[arg(long, value_parser = parse_hex)]
    lockpick: Option<u32>,
    /// Fast travel to this map marker once the scripts are up and the
    /// player stands, discovering it first: its form id in hex, as
    /// `--talk-to` (for smoke runs).
    #[arg(long, value_parser = parse_hex)]
    fast_travel: Option<u32>,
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
    /// Listen on a Unix socket for console lines, keys and pictures
    /// (docs/testing.md), at this path or, with none given, at
    /// `$XDG_RUNTIME_DIR/skyforge.sock`, where `skyforge-ctl` looks. Its
    /// folder must be yours alone.
    #[arg(long)]
    console_socket: Option<Option<PathBuf>>,
    /// Do not keep the last minutes of play: F10 and the console's
    /// `report` then write nothing (docs/testing.md, "Playtest reports").
    #[arg(long)]
    no_record: bool,
    /// Play a playtest report again, from its `base.skysave` and recorded
    /// input, saying when it leaves the recorded path (`skyforge-ctl
    /// replay` passes this with the report's flags). Saves and settings go
    /// to a folder of its own, and nothing is recorded.
    #[arg(long)]
    replay: Option<PathBuf>,
    /// Put the player back on the recorded path when a replay leaves it.
    #[arg(long, requires = "replay")]
    replay_correct: bool,
}

/// The viewer's flags for a report, with no folder of this machine: of a
/// path only the file's name.
fn flags_for_a_report() -> String {
    let flags: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| {
            let a = a.to_string_lossy();
            let (flag, value) = match a.split_once('=') {
                Some((f, v)) if f.starts_with('-') => (format!("{f}="), v),
                _ => (String::new(), &*a),
            };
            let name = value.trim_end_matches(['/', '\\']);
            format!("{flag}{}", name.rsplit(['/', '\\']).next().unwrap_or(""))
        })
        .collect();
    format!("flags {}", flags.join(" "))
}

/// The frame's time step and the player's input: a replay's while one
/// plays, else `live`.
fn played(
    replay: &mut Option<Replay>,
    session: &mut Session<Engine>,
    dt: f32,
    live: Input,
) -> (f32, Input) {
    match replay.as_mut().filter(|r| !r.done()) {
        Some(r) => {
            let step = r.drive(session);
            (step.dt, step.input)
        }
        None => (dt, live),
    }
}

/// The frame to be drawn ahead of the compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    No,
    /// After the events that came while the last one was drawn are read.
    Next,
    Now,
}

/// Frames whose times `--max-frames` runs report.
const FRAME_TIMES: usize = 300;

/// How often the game ticks while the window gets no redraws (hidden or
/// occluded); four of these without a redraw count as hidden.
const HIDDEN_TICK: Duration = Duration::from_millis(16);

/// Texture bytes uploaded per frame at most (keeps frames smooth while streaming).
const UPLOAD_BUDGET: usize = 64 << 20;
/// The frame thread's time for taking models and textures in, while the
/// player sees the world (ours): what does not fit comes in the next frames.
const TAKE_TIME: Duration = Duration::from_millis(3);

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

/// Clears `target` to black.
fn black_out(gpu: &Gpu, target: &wgpu::TextureView) {
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("black"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(sky_game::session::CLEAR),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    gpu.queue.submit([enc.finish()]);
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
        None => sky_game::session::CLEAR,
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

/// A reference given on the command line: load-order byte first.
fn form_id(id: u32) -> GlobalFormId {
    GlobalFormId::new(id >> 24, id & 0x00FF_FFFF)
}

struct Gfx {
    window: Arc<Window>,
    /// A frame drawn ahead of the compositor, to be presented at the next
    /// redraw ([`sky_game::frame_pace`]); declared before the surface it
    /// is of, to be dropped first.
    held: Option<wgpu::SurfaceTexture>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    view_format: wgpu::TextureFormat,
    gpu: Gpu,
    renderer: Renderer,
    /// Takes the pictures saves keep.
    copier: sky_render::FrameCopier,
}

/// A cell or worldspace being assembled on a worker thread, and what its
/// session starts with; the window opens first.
struct Booting {
    cell: Option<Receiver<Result<CellSetup>>>,
    exterior: Option<Receiver<Result<ExteriorSetup>>>,
    config: Option<Box<SessionConfig<Engine>>>,
    /// `--race-menu`.
    race_menu: bool,
}

impl Booting {
    /// Takes the finished setup from its worker, if any, and starts the
    /// session over it.
    ///
    /// `frame` is the frames the window has counted so far: the session's
    /// frame clock continues from it.
    fn poll(&mut self, frame: u64) -> Result<Option<Session<Engine>>> {
        let config = &mut self.config;
        if let Some(rx) = &self.cell {
            let setup = match rx.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => Err(anyhow::anyhow!("cell loader thread died")),
            };
            self.cell = None;
            let mut config = config.take().context("session already started")?;
            config.start_frame = frame;
            let mut session = Session::interior(setup?, *config);
            if self.race_menu {
                session.ask_race_menu();
            }
            return Ok(Some(session));
        }
        if let Some(rx) = &self.exterior {
            let setup = match rx.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => Err(anyhow::anyhow!("worldspace loader thread died")),
            };
            self.exterior = None;
            let mut config = config.take().context("session already started")?;
            config.start_frame = frame;
            let mut session = Session::exterior(setup?, *config);
            if self.race_menu {
                session.ask_race_menu();
            }
            return Ok(Some(session));
        }
        Ok(None)
    }
}

/// `--mesh` and `--instances`: meshes shown with a fly camera, no world,
/// no scripts.
struct MeshView {
    vfs: Arc<Vfs>,
    instances: Vec<Instance>,
    camera: FlyCamera,
    input: MoveInput,
    looking: bool,
    binds: Binds,
    torch: bool,
    framed: bool,
}

impl MeshView {
    fn step(&mut self, dt: f32, input: &Input, quit: &mut bool) {
        for p in &input.pointer {
            match *p {
                Pointer::Button {
                    button: PointerButton::Left | PointerButton::Right,
                    pressed,
                } => self.looking = pressed,
                Pointer::Motion { dx, dy } if self.looking => {
                    self.camera.rotate(dx, dy, 0.003);
                }
                _ => {}
            }
        }
        for k in &input.keys {
            if k.code == KeyCode::Escape && k.pressed {
                *quit = true;
            }
            let action = apply_key(
                &mut self.binds,
                &mut self.input,
                k.code,
                k.pressed,
                k.repeat,
                false,
            );
            if action == KeyAction::ToggleTorch {
                self.torch = !self.torch;
            }
        }
        self.camera.update(&self.input, dt);
    }

    fn view(&self, dt: f32, quit: bool) -> FrameView {
        let mut v = FrameView::empty();
        v.dt = dt;
        v.camera = self.camera;
        v.eye = self.camera.position;
        if self.torch {
            v.lighting.points.push(torch_light(self.camera.position));
        }
        v.quit = quit;
        v
    }
}

/// What a session is made with, again for each one the main menu starts.
struct Launch {
    sources: Box<dyn Fn() -> Result<load::Sources>>,
    config: Box<dyn Fn(Instant) -> Result<SessionConfig<Engine>>>,
    save_dir: PathBuf,
}

/// The main menu, and the world being read behind it.
struct FrontEnd {
    screen: Option<MainMenuScreen<Engine>>,
    /// The archives being mounted for the screen.
    mounting: Receiver<Result<sky_game::main_menu::Mounted>>,
    loading: Option<Receiver<Result<ExteriorSetup>>>,
    setup: Option<ExteriorSetup>,
    since: Instant,
    logged: bool,
}

impl FrontEnd {
    fn new(launch: &Launch) -> FrontEnd {
        let (tx, rx) = std::sync::mpsc::channel();
        let sources = (launch.sources)();
        let (mount_tx, mounting) = std::sync::mpsc::channel();
        match (launch.sources)() {
            Ok(s) => {
                std::thread::spawn(move || {
                    let _ = mount_tx.send(sky_game::main_menu::mount(&s));
                });
            }
            Err(e) => {
                let _ = mount_tx.send(Err(e));
            }
        }
        std::thread::spawn(move || {
            // Where `--new-game` opens too: a load goes on from there.
            let _ = tx.send(sources.and_then(|s| open_worldspace_from(&s, "Tamriel", (0, 0))));
        });
        FrontEnd {
            screen: None,
            mounting,
            loading: Some(rx),
            setup: None,
            since: Instant::now(),
            logged: false,
        }
    }

    /// Takes the world once it is read.
    fn poll(&mut self) -> Result<()> {
        let Some(rx) = &self.loading else {
            return Ok(());
        };
        match rx.try_recv() {
            Ok(setup) => {
                self.setup = Some(setup?);
                self.loading = None;
                eprintln!(
                    "main menu: the world's data in {:.2?}",
                    self.since.elapsed()
                );
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => bail!("the worldspace loader thread died"),
        }
        Ok(())
    }
}

/// What the viewer shows.
enum Game {
    Menu(Box<FrontEnd>),
    Booting(Booting),
    Playing(Box<Session<Engine>>),
    Meshes(MeshView),
}

/// The skills menu's scenes: the dome, and the tree's stars and beams
/// over it ([`sky_game::constellation::Frame`]).
struct SkyScenes {
    dome: Scene,
    tree: Scene,
}

impl SkyScenes {
    /// Both scenes, their models loading ahead of the first time the
    /// menu opens.
    fn new(vfs: Arc<Vfs>, options: ModelOptions) -> SkyScenes {
        let mut dome = Scene::with_options(Arc::clone(&vfs), 1, options);
        dome.set_prefetch([sky_game::constellation::SKY_MODEL.to_string()], Vec::new());
        let mut tree = Scene::with_options(vfs, 1, options);
        tree.set_prefetch(
            [
                sky_game::constellation::STAR_MODEL.to_string(),
                sky_game::constellation::LINE_MODEL.to_string(),
            ],
            Vec::new(),
        );
        SkyScenes { dome, tree }
    }
}

/// Puts `models` into `scene` as effects and takes out the ones it has
/// that are not among them.
fn follow(scene: &mut Scene, models: &[sky_game::constellation::Placed]) {
    let keep: std::collections::HashSet<u64> = models.iter().map(|p| p.id).collect();
    for id in scene.effect_ids() {
        if !keep.contains(&id) {
            scene.remove_effect(id, false);
        }
    }
    for p in models {
        scene.set_effect(p.id, p.model, p.transform, p.sequence);
        scene.set_effect_hidden(p.id, &p.hidden);
    }
}

/// Draws the skills menu's sky when the frame has one: the sky's scenes
/// follow the frame's models, the renderer leaves the world out, and
/// the frame's camera, light and clear colour become the sky's. Returns
/// the plan to draw; `None` for a frame of the world (the sky's models
/// are then stopped, so that they cost nothing while the menu is shut).
fn draw_sky_menu(
    sky: Option<&mut SkyScenes>,
    renderer: &mut Renderer,
    view: &mut FrameView,
) -> Option<sky_render::batch::FramePlan> {
    let Some(sky) = sky else {
        renderer.set_world_hidden(false);
        return None;
    };
    let Some(frame) = view.constellation.take() else {
        renderer.set_world_hidden(false);
        for scene in [&mut sky.dome, &mut sky.tree] {
            // The effects taken out hold their GPU resources until the
            // scene's next update: the frame the menu shuts is the last
            // one to run it, so it drops them now.
            if scene.effect_count() > 0 {
                follow(scene, &[]);
                scene.update(renderer, UPLOAD_BUDGET);
            }
        }
        return None;
    };
    renderer.set_world_hidden(true);
    follow(&mut sky.dome, &frame.dome);
    follow(&mut sky.tree, &frame.tree);
    for scene in [&mut sky.dome, &mut sky.tree] {
        scene.set_animation_view(Some(frame.camera.position));
        scene.set_animation_time(view.menu_time);
        scene.update(renderer, UPLOAD_BUDGET);
    }
    view.camera = frame.camera;
    view.lighting = Lighting::default();
    view.clear = wgpu::Color::BLACK;
    let mut plan = sky.dome.frame_plan(frame.camera.position);
    plan.append_over(sky.tree.frame_plan(frame.camera.position));
    Some(plan)
}

struct App {
    game: Game,
    launch: Launch,
    /// When the main menu's choice was made, until its game is shown.
    chosen: Option<Instant>,
    /// `--ui-key-at`, for the main menu.
    menu_keys: Vec<(u64, sky_ui::UiKey, bool)>,
    threads: usize,
    model_options: ModelOptions,
    space: ShadingSpace,
    /// `--no-image-space`.
    no_image_space: bool,
    started: Instant,
    gfx: Option<Gfx>,
    scene: Option<Scene>,
    placeholder: Scene,
    /// The skills menu's sky ([`sky_game::constellation`]), a scene of its
    /// own drawn with the world left out; made with the scene.
    sky_scene: Option<SkyScenes>,
    /// What the player did since the last frame.
    input: Input,
    /// The test flags, playing the player into the session.
    scripted: ScriptedInput,
    /// `--replay`: the report played instead of the player's input.
    replay: Option<Replay>,
    /// Frames counted here while there is no session (booting, `--mesh`);
    /// the session continues the count from it, and then owns it.
    window_frames: u64,
    max_frames: Option<u64>,
    /// When the last redraw ended, for the frame's report by part.
    redrawn: Option<Instant>,
    /// Milliseconds between the last redraws.
    frame_times: VecDeque<f32>,
    /// Milliseconds the last frames took to draw (`--no-vsync` only).
    render_times: VecDeque<f32>,
    /// `--no-vsync` off.
    vsync: bool,
    /// `--grass-fade-distance`.
    grass_fade: f32,
    first_frame: bool,
    last: Instant,
    /// When the window last got a `RedrawRequested`.
    last_redraw: Instant,
    /// When the last frame drawn began.
    last_frame: Instant,
    /// Whether frames are drawn ahead of the compositor, and the one
    /// that is to be.
    pace: FramePace,
    ahead: Ahead,
    /// On Wayland, where a redraw waits for the compositor.
    wayland: bool,
    title_at: Instant,
    frames: u32,
    failures_logged: usize,
    /// `--screenshot-at` and `--screenshot`.
    screenshot: Option<(Vec<u64>, PathBuf)>,
    /// The hold of the pointer, taken while a game is played with no
    /// menu up.
    grab: PointerGrab,
    focused: bool,
    /// The focus came back since the last frame: the click that brought
    /// it does nothing in the game.
    just_focused: bool,
    /// The dead accent of the console key, which the system still puts
    /// on the next character ([`sky_game::controls::typed_char`]).
    console_accent: Option<char>,
    /// A `--max-frames` or `--screenshot-at` run: never takes the pointer.
    scripted_run: bool,
    /// `--console-socket`.
    socket: Option<ConsoleSocket>,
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
        self.wayland = on_wayland(el);
        let mut renderer = Renderer::new(&gpu, view_format, self.space);
        renderer.set_place_grade_off(self.no_image_space);
        if !renderer.bc_supported {
            eprintln!("warning: adapter lacks BC textures; decoding them on the CPU");
        }
        self.gfx = Some(Gfx {
            copier: sky_render::FrameCopier::new(&gpu.device),
            window,
            held: None,
            surface,
            config,
            view_format,
            gpu,
            renderer,
        });
        Ok(())
    }

    /// Takes or gives back the pointer as the game stands.
    fn hold_pointer(&mut self) {
        let want = match &self.game {
            Game::Playing(s) => wants_pointer(
                self.focused,
                !self.scripted_run,
                s.menu_open(),
                s.picking_a_lock(),
            ),
            _ => false,
        };
        let Some(gfx) = self.gfx.as_ref() else {
            return;
        };
        match self.grab.update(want) {
            Some(true) => {
                // Locked where the system can (Wayland), else kept in the
                // window (X11, Windows).
                let taken = gfx
                    .window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| gfx.window.set_cursor_grab(CursorGrabMode::Confined));
                match taken {
                    Ok(()) => gfx.window.set_cursor_visible(false),
                    Err(e) => {
                        if self.grab.failed() {
                            eprintln!("pointer: could not be taken, no mouse look: {e}");
                        }
                    }
                }
            }
            Some(false) => {
                if let Err(e) = gfx.window.set_cursor_grab(CursorGrabMode::None) {
                    eprintln!("pointer: could not be given back: {e}");
                }
                gfx.window.set_cursor_visible(true);
            }
            None => {}
        }
    }

    /// The menus, once a session has them.
    fn ui(&mut self) -> Option<&mut sky_ui::UiLayer> {
        match &mut self.game {
            Game::Playing(s) => s.ui_mut(),
            Game::Menu(m) => m.screen.as_mut().map(MainMenuScreen::ui_mut),
            _ => None,
        }
    }

    /// The files the scene reads, once they are known.
    fn vfs(&self) -> Option<Arc<Vfs>> {
        match &self.game {
            Game::Playing(s) => Some(Arc::clone(s.vfs())),
            Game::Meshes(m) => Some(Arc::clone(&m.vfs)),
            Game::Menu(m) => m.screen.as_ref().map(|s| Arc::clone(s.vfs())),
            Game::Booting(_) => None,
        }
    }

    /// The compositor asks for a picture: the one drawn ahead of it, or
    /// else a frame now. True to quit.
    fn redraw(&mut self) -> bool {
        self.last_redraw = Instant::now();
        self.ahead = Ahead::No;
        if let Some(gfx) = self.gfx.as_mut()
            && let Some(frame) = gfx.held.take()
        {
            // Its time is counted with the wait since the last frame.
            present(gfx, frame);
            if self.pace.ahead() {
                self.ahead = Ahead::Next;
            }
            return false;
        }
        self.frame_step(false)
    }

    /// A frame: the game steps and is drawn; `keep` leaves the picture for
    /// the next redraw to present. True to quit.
    fn frame_step(&mut self, keep: bool) -> bool {
        let now = Instant::now();
        if let Some(done) = self.redrawn.take() {
            // Between the last frame and this one the display was waited
            // for.
            frame_parts::add(Part::Display, now - done);
            // Under the console the world stands still: such a frame says
            // nothing of the game's, and `frames` is read there.
            match &self.game {
                Game::Playing(s) if s.console_is_open() => frame_parts::drop_frame(),
                _ => frame_parts::end_frame(now - self.last_frame),
            }
        }
        if self.frame_times.len() == FRAME_TIMES {
            self.frame_times.pop_front();
        }
        self.frame_times
            .push_back((now - self.last_frame).as_secs_f32() * 1000.0);
        self.last_frame = now;
        match self.tick() {
            Some(view) => {
                let quit = view.quit;
                self.draw(view, keep, now);
                self.redrawn = Some(Instant::now());
                quit
            }
            None => false,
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
        let parts = frame_parts::report();
        if !parts.is_empty() {
            eprintln!("{parts}");
        }
        if let Some(gfx) = &self.gfx {
            let g = gfx.renderer.grass_stats();
            eprintln!(
                "grass: {} instances in {} batches uploaded, {} in {} drawn last frame",
                g.instances, g.batches, g.drawn, g.batches_drawn
            );
        }
    }

    /// Takes a finished setup from its worker and starts the session.
    fn poll_boot(&mut self) {
        let Game::Booting(b) = &mut self.game else {
            return;
        };
        match b.poll(self.window_frames) {
            Ok(Some(session)) => self.game = Game::Playing(Box::new(session)),
            Ok(None) => {}
            Err(e) => self.error = Some(e),
        }
    }

    /// The frames so far: the one clock of the scripted input,
    /// `--screenshot-at` and `--max-frames`.
    fn frame(&self) -> u64 {
        match &self.game {
            Game::Playing(s) => s.frame(),
            _ => self.window_frames,
        }
    }

    /// A frame ended; a session counts its own.
    fn count_frame(&mut self) {
        if !matches!(self.game, Game::Playing(_)) {
            self.window_frames += 1;
        }
    }

    /// The session starts once its setup is ready, and the scene exists
    /// once the files it reads are known.
    fn prepare(&mut self) {
        self.poll_boot();
        if let Err(e) = self.prepare_menu() {
            self.error = Some(e);
        }
        // The menus start with the session, before the frame's time step
        // is taken (loading them takes a while).
        if let (Some(gfx), Game::Playing(s)) = (&self.gfx, &mut self.game)
            && s.wants_ui()
        {
            let g = &gfx.gpu;
            let gpu = UiGpu::new(&g.instance, &g.adapter, &g.device, &g.queue);
            let size = (gfx.config.width, gfx.config.height);
            s.step_ui(UiTarget {
                gpu,
                format: gfx.view_format,
                size,
            });
        }
        if self.scene.is_none()
            && let Some(vfs) = self.vfs()
        {
            let mut scene = Scene::with_options(vfs, self.threads, self.model_options);
            match &mut self.game {
                Game::Meshes(m) => scene.add_instances(std::mem::take(&mut m.instances)),
                Game::Menu(_) => {
                    scene.add_instances(vec![Instance::new(LOGO.to_owned(), Mat4::IDENTITY)]);
                }
                _ => {}
            }
            self.scene = Some(scene);
        }
        if self.sky_scene.is_none()
            && matches!(self.game, Game::Playing(_))
            && let Some(vfs) = self.vfs()
        {
            self.sky_scene = Some(SkyScenes::new(vfs, self.model_options));
        }
    }

    /// The main menu comes up once the window is there.
    fn prepare_menu(&mut self) -> Result<()> {
        let (Some(gfx), Game::Menu(m)) = (&self.gfx, &mut self.game) else {
            return Ok(());
        };
        m.poll()?;
        if m.screen.is_some() {
            return Ok(());
        }
        let mounted = match m.mounting.try_recv() {
            Ok(r) => r?,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => bail!("the archive mounting thread died"),
        };
        let config = (self.launch.config)(self.started)?;
        let g = &gfx.gpu;
        let target = UiTarget {
            gpu: UiGpu::new(&g.instance, &g.adapter, &g.device, &g.queue),
            format: gfx.view_format,
            size: (gfx.config.width, gfx.config.height),
        };
        m.screen = Some(sky_game::main_menu::open(
            mounted,
            &config.ui,
            self.launch.save_dir.clone(),
            Some(target),
            config.audio,
        )?);
        Ok(())
    }

    /// A frame of the main menu; true to quit. A choice starts a session.
    fn step_menu(&mut self, dt: f32) -> bool {
        let Game::Menu(m) = &mut self.game else {
            return false;
        };
        let Some(screen) = m.screen.as_mut() else {
            return false;
        };
        for &(at, key, down) in &self.menu_keys {
            if at == self.window_frames {
                screen.ui_mut().key(key, down);
            }
        }
        let input = std::mem::take(&mut self.input);
        let world = m.setup.as_ref().map(|s| &s.world);
        let choice = screen.step(dt, &input, world);
        if !m.logged && screen.listed() {
            m.logged = true;
            eprintln!("main menu: up in {:.2?}", m.since.elapsed());
        }
        let Some(choice) = choice else {
            return false;
        };
        if choice == Choice::Quit {
            return true;
        }
        let Some(setup) = m.setup.take() else {
            return false;
        };
        let chosen = Instant::now();
        self.chosen = Some(chosen);
        match (self.launch.config)(chosen) {
            Ok(mut config) => {
                config.start_frame = self.window_frames;
                let mut session = Session::exterior(setup, config);
                match choice {
                    Choice::Load(path) => session.load_when_ready(path),
                    _ => session.start_opening_when_ready(),
                }
                self.game = Game::Playing(Box::new(session));
                self.drop_picture();
            }
            Err(e) => self.error = Some(e),
        }
        false
    }

    /// The journal's "Main Menu": the game and all it drew are dropped.
    fn return_to_menu(&mut self) {
        if let Game::Playing(s) = &mut self.game {
            s.exit_report(|a| a.report());
        }
        self.window_frames = self.frame();
        self.game = Game::Menu(Box::new(FrontEnd::new(&self.launch)));
        self.drop_picture();
    }

    /// The scene and all the renderer holds of it go, for another game.
    fn drop_picture(&mut self) {
        self.scene = None;
        self.sky_scene = None;
        self.failures_logged = 0;
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer = Renderer::new(&gfx.gpu, gfx.view_format, self.space);
            gfx.renderer.set_place_grade_off(self.no_image_space);
        }
    }

    /// What the console socket's clients do in the frame to come.
    fn socket_input(&mut self) -> Input {
        let Some(socket) = self.socket.as_mut() else {
            return Input::default();
        };
        match &mut self.game {
            // No scene, no step: what it would be given would be lost.
            Game::Playing(_) if self.scene.is_none() => Input::default(),
            Game::Playing(s) => socket.drive(Some(s)),
            _ => socket.drive::<Engine>(None),
        }
    }

    /// Ends the run after a frame if it asked to, or was the last.
    fn after_frame(&mut self, el: &ActiveEventLoop, quit: bool) {
        let quit = quit || self.stop_asked();
        if quit || self.max_frames.is_some_and(|n| self.frame() >= n) {
            if !quit {
                self.log_frame_times();
            }
            el.exit();
        }
    }

    /// A socket's client asked the game to end.
    fn stop_asked(&self) -> bool {
        self.socket.as_ref().is_some_and(ConsoleSocket::stopping)
    }

    /// The window's side of a frame: the session starts, the scene exists,
    /// the menus have their GPU; then the game steps. `None` before the
    /// window exists.
    fn tick(&mut self) -> Option<FrameView> {
        self.prepare();
        self.gfx.as_ref()?;
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        let mut quit = false;
        let asked = self.socket_input();
        if matches!(self.game, Game::Menu(_)) {
            let mut v = FrameView::empty();
            v.dt = dt;
            v.quit = self.step_menu(dt);
            if let Some(b) = self.scene.as_ref().and_then(Scene::bounds) {
                v.camera = logo_camera(&b);
                v.eye = v.camera.position;
            }
            self.hold_pointer();
            self.just_focused = false;
            return Some(v);
        }
        let gfx = self.gfx.as_mut()?;
        let view = match (&mut self.game, self.scene.as_mut()) {
            (Game::Playing(s), Some(scene)) => {
                let live = std::mem::take(&mut self.input);
                let (dt, mut input) = played(&mut self.replay, s, dt, live);
                input.merge(self.scripted.drive(s));
                input.merge(asked);
                let v = s.step(dt, &input, scene, &mut gfx.renderer);
                if let Some(r) = self.replay.as_mut() {
                    r.check(s);
                }
                v
            }
            (Game::Meshes(m), _) => {
                let input = std::mem::take(&mut self.input);
                m.step(dt, &input, &mut quit);
                m.view(dt, quit)
            }
            (Game::Booting(_), _) => {
                // Only an Escape is looked for; the rest waits for the
                // session.
                if self
                    .input
                    .keys
                    .iter()
                    .any(|k| k.pressed && k.code == KeyCode::Escape)
                {
                    quit = true;
                }
                let mut v = FrameView::empty();
                v.dt = dt;
                v.quit = quit;
                v
            }
            (Game::Playing(_), None) => FrameView::empty(),
            (Game::Menu(_), _) => FrameView::empty(),
        };
        if view.main_menu {
            self.return_to_menu();
        }
        self.hold_pointer();
        self.just_focused = false;
        Some(view)
    }

    /// A frame without presenting, for a window the compositor does not
    /// ask to redraw (hidden or occluded; Wayland sends no frame
    /// callbacks then): the game goes on, assets still upload, and it
    /// counts toward `--max-frames`.
    fn tick_hidden(&mut self) -> bool {
        // A tick without a picture (a hidden window, or a frame so slow one
        // comes between) is part of the frame under way in the report by
        // part, and its work is not a wait for the display.
        let work = Instant::now();
        let quit = self.hidden_frame();
        self.redrawn = self.redrawn.map(|done| done + work.elapsed());
        quit
    }

    fn hidden_frame(&mut self) -> bool {
        self.prepare();
        let asked = self.socket_input();
        if matches!(self.game, Game::Menu(_)) {
            let now = Instant::now();
            let dt = (now - self.last).as_secs_f32().min(0.1);
            self.last = now;
            let quit = self.step_menu(dt);
            self.count_frame();
            return quit;
        }
        let Some(gfx) = self.gfx.as_mut() else {
            return false;
        };
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        let mut quit = false;
        let mut leave = false;
        let (eye, anim) = match (&mut self.game, self.scene.as_mut()) {
            (Game::Playing(s), Some(scene)) => {
                let live = std::mem::take(&mut self.input);
                let (dt, mut input) = played(&mut self.replay, s, dt, live);
                input.merge(self.scripted.drive(s));
                input.merge(asked);
                let v = s.step_hidden(dt, &input, scene, &mut gfx.renderer);
                if let Some(r) = self.replay.as_mut() {
                    r.check(s);
                }
                (quit, leave) = (v.quit, v.main_menu);
                (v.eye, v.anim_time)
            }
            (Game::Meshes(m), _) => {
                let input = std::mem::take(&mut self.input);
                m.step(dt, &input, &mut quit);
                (m.camera.position, 0.0)
            }
            _ => (Vec3::ZERO, 0.0),
        };
        if let Some(scene) = self.scene.as_mut() {
            scene.set_animation_view(Some(eye));
            scene.set_animation_time(anim);
            // Nobody sees a hitch.
            scene.set_take_time(None);
            scene.update(&mut gfx.renderer, UPLOAD_BUDGET);
        }
        // A session counted the hidden frame in `step_hidden`.
        self.count_frame();
        if leave {
            self.return_to_menu();
        }
        quit
    }

    /// Renders the frame `tick` prepared and presents it, or with `keep`
    /// holds it; `started` is when the frame's work began.
    fn draw(&mut self, mut view: FrameView, keep: bool, started: Instant) {
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        if !matches!(self.game, Game::Playing(_)) {
            gfx.renderer.set_sky(None);
            gfx.renderer.set_precipitation(Vec::new());
        }
        // Until the cell arrives, an empty scene keeps the frame loop going.
        let scene = match self.scene.as_mut() {
            Some(s) => s,
            None => &mut self.placeholder,
        };
        // Water and grass move on the game's time, which a menu stops.
        let moving = match self.game {
            Game::Playing(_) => view.anim_time as f32,
            _ => self.started.elapsed().as_secs_f32(),
        };
        gfx.renderer.set_water_time(moving);
        gfx.renderer.set_grass_frame(sky_render::GrassFrame {
            time: moving,
            fade_start: self.grass_fade,
            wind: view.grass_wind,
            ..Default::default()
        });
        gfx.renderer.set_view_model_fov(Some(view.view_model_fov));
        // The skills menu's sky replaces the world while the menu is up.
        let sky_plan = draw_sky_menu(self.sky_scene.as_mut(), &mut gfx.renderer, &mut view);
        // Never blocks: uploads whatever finished loading since last frame.
        scene.set_animation_view(Some(view.eye));
        scene.set_animation_time(view.anim_time);
        let update = Instant::now();
        scene.take_pose_time();
        // Under a fade to black or a loading screen there is no frame to
        // hitch, and the wait is what counts.
        scene.set_take_time((view.fade < 1.0).then_some(TAKE_TIME));
        scene.set_timed(frame_parts::watching());
        scene.update(&mut gfx.renderer, UPLOAD_BUDGET);
        for &(name, took, count) in scene.laps() {
            frame_parts::note(name, took, count);
        }
        let posing = scene.take_pose_time();
        frame_parts::add(Part::Animation, posing);
        frame_parts::add(Part::Upload, update.elapsed().saturating_sub(posing));
        for (path, err) in scene.failures().iter().skip(self.failures_logged) {
            eprintln!("failed to load {path}: {err}");
        }
        self.failures_logged = scene.failures().len();
        if let Game::Meshes(m) = &mut self.game
            && !m.framed
            && let Some(b) = scene.bounds()
        {
            m.camera.frame(&b);
            m.framed = true;
            view.camera = m.camera;
        }
        gfx.renderer.set_map_view(view.map_view);
        let fade = view.fade;
        let planning = Instant::now();
        let plan = if view.map_view {
            plan_frame(&[], view.camera.position)
        } else if let Some(sky) = sky_plan {
            sky
        } else if fade >= 1.0 {
            plan_frame(&[], view.camera.position)
        } else {
            let aspect = gfx.config.width as f32 / gfx.config.height.max(1) as f32;
            scene.frame_plan_seen(&view.camera, aspect)
        };
        frame_parts::add(Part::Plan, planning.elapsed());

        let waiting = Instant::now();
        let current = gfx.surface.get_current_texture();
        let waited = waiting.elapsed();
        frame_parts::add(Part::Display, waited);
        let frame = match current {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                return;
            }
            _ => return,
        };
        let texture = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(gfx.view_format),
            ..wgpu::TextureViewDescriptor::default()
        });
        let render_started = Instant::now();
        gfx.renderer.render(
            &texture,
            (gfx.config.width, gfx.config.height),
            &view.camera,
            &view.lighting,
            &plan,
            if view.lighting.fog.is_some() {
                clear_color(&view.lighting, self.space)
            } else {
                faded_color(view.clear, fade)
            },
        );
        // The local map's picture, under the movie.
        match &view.local_map {
            Some(shot) => gfx.renderer.draw_map_shot(
                &texture,
                (gfx.config.width, gfx.config.height),
                shot,
                || scene.map_plan(shot.camera.position),
            ),
            None => gfx.renderer.drop_map_picture(),
        }
        if fade >= 1.0 && !view.map_view {
            // Terrain and water are drawn whatever the plan: cover them.
            black_out(&gfx.gpu, &texture);
        }
        // A save's picture is the world, before the interface is over it.
        let shutters = std::mem::take(&mut view.shutters);
        if !shutters.is_empty() {
            gfx.copier.copy(
                &gfx.gpu.device,
                &gfx.gpu.queue,
                &frame.texture,
                sky_game::saves::PICTURE_SIZE,
                move |rgb| shutters.iter().for_each(|s| s.take(rgb.clone())),
            );
        }
        frame_parts::add(Part::Record, render_started.elapsed());
        if !self.vsync {
            // Timing run: wait for the GPU, so the time covers recording
            // the frame and drawing it.
            frame_parts::time(Part::Display, || {
                let _ = gfx.gpu.device.poll(wgpu::PollType::wait_indefinitely());
            });
            if self.render_times.len() == FRAME_TIMES {
                self.render_times.pop_front();
            }
            self.render_times
                .push_back(render_started.elapsed().as_secs_f32() * 1000.0);
        }
        if let Some(ui) = match &mut self.game {
            Game::Playing(s) => s.ui_mut(),
            Game::Menu(m) => m.screen.as_mut().map(MainMenuScreen::ui_mut),
            _ => None,
        } {
            frame_parts::time(Part::Hud, || ui.render(&texture));
        }
        let frame_no = match &self.game {
            Game::Playing(s) => s.frame(),
            _ => self.window_frames,
        };
        if let Some((at, path)) = &self.screenshot
            && at.contains(&frame_no)
        {
            let numbered;
            let path = if at.len() > 1 {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                numbered = path.with_file_name(format!("{stem}_{:05}.png", frame_no));
                &numbered
            } else {
                path
            };
            match screenshot(&gfx.gpu, &frame.texture, path) {
                Ok(()) => eprintln!("screenshot: {}", path.display()),
                Err(e) => eprintln!("screenshot: {e:#}"),
            }
        }
        // A report's picture is the whole screen, the interface and all.
        if let Some(shutter) = view.report_picture.take() {
            let size = (gfx.config.width, gfx.config.height);
            gfx.copier.copy(
                &gfx.gpu.device,
                &gfx.gpu.queue,
                &frame.texture,
                size,
                move |rgb| shutter.take_sized(size, rgb),
            );
        }
        if let Some(look) = self.socket.as_mut().and_then(ConsoleSocket::take_look) {
            match capture(&gfx.gpu, &frame.texture) {
                Ok((width, height, rgba)) => look.save(width, height, rgba),
                Err(e) => look.fail(format!("{e:#}")),
            }
        }
        // The wait for the swap chain's picture is no work of the frame's.
        let work = started.elapsed().saturating_sub(waited);
        let paced = self.wayland && self.vsync;
        let refresh = paced.then(|| refresh_of(&gfx.window)).flatten();
        let ahead = self.pace.worked(work, refresh);
        if keep {
            gfx.held = Some(frame);
        } else {
            frame_parts::time(Part::Display, || present(gfx, frame));
            if ahead {
                self.ahead = Ahead::Next;
            }
        }
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("time to first frame: {:.2?}", self.started.elapsed());
        }
        let load = scene.load_stats();
        if let Game::Playing(s) = &mut self.game {
            s.presented(load);
            if !s.menu_load_pending()
                && load.drawn_pending == 0
                && load.models_resident > 0
                && let Some(t) = self.chosen.take()
            {
                eprintln!(
                    "main menu: the game in {:.2?} after the choice",
                    t.elapsed()
                );
            }
        }

        self.frames += 1;
        if !matches!(self.game, Game::Playing(_)) {
            // A session counts its own frames, in `presented`.
            self.window_frames += 1;
        }
        let now = Instant::now();
        let since = now - self.title_at;
        if since.as_secs_f32() >= 0.5 {
            let s = scene.stats();
            gfx.window.set_title(&format!(
                "skyforge-viewer | {}{:.0} fps | {} draws | models {}/{} (+{} failed) | textures {} (+{} pending)",
                view.prompt
                    .as_ref()
                    .map_or(String::new(), |p| format!("[E] {} | ", plain_text(p))),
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
                    // A picture of the old size is not shown.
                    g.held = None;
                    g.config.width = size.width;
                    g.config.height = size.height;
                    g.surface.configure(&g.gpu.device, &g.config);
                    if let Some(ui) = self.ui() {
                        ui.resize(size.width, size.height);
                    }
                }
            }
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                self.just_focused = focused;
                if !focused {
                    self.input.focus_lost();
                    self.console_accent = None;
                    self.hold_pointer();
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // The keys winit reports down as the focus comes back were
                // not pressed in the game.
                if let PhysicalKey::Code(code) = event.physical_key
                    && !(is_synthetic && event.state == ElementState::Pressed)
                {
                    let pressed = event.state == ElementState::Pressed;
                    let mut text = None;
                    if pressed && let Some(t) = event.text.as_deref() {
                        let base = match event.key_without_modifiers() {
                            Logical::Character(c) => c.chars().next(),
                            _ => None,
                        };
                        text = typed_char(t, base, self.console_accent.take());
                    }
                    // A text field takes the key as its own, accent and all.
                    let field = match &mut self.game {
                        Game::Playing(s) => {
                            s.ui_mut().is_some_and(sky_ui::UiLayer::field_wants_text)
                        }
                        _ => false,
                    };
                    if pressed
                        && !field
                        && code == KeyCode::Backquote
                        && let Logical::Dead(accent) = &event.logical_key
                    {
                        self.console_accent = *accent;
                    }
                    self.input.keys.push(Key {
                        code,
                        pressed,
                        repeat: event.repeat,
                        text,
                    });
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.input.pointer.push(Pointer::Cursor {
                    x: position.x,
                    y: position.y,
                });
            }
            // A click or a wheel turn on the loading window is not
            // queued for the first frame of play.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
            | WindowEvent::MouseWheel { .. }
                if matches!(self.game, Game::Booting(_)) => {}
            WindowEvent::MouseInput { state, button, .. } => {
                let click_to_focus = self.just_focused
                    && state == ElementState::Pressed
                    && matches!(&self.game, Game::Playing(s) if !s.menu_open());
                if click_to_focus {
                    return;
                }
                self.input.pointer.push(Pointer::Button {
                    button: match button {
                        MouseButton::Left => PointerButton::Left,
                        MouseButton::Right => PointerButton::Right,
                        MouseButton::Middle => PointerButton::Middle,
                        _ => PointerButton::Other,
                    },
                    pressed: state == ElementState::Pressed,
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.input.pointer.push(Pointer::Wheel {
                    notches: match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                    },
                });
            }
            WindowEvent::RedrawRequested => {
                let quit = self.redraw();
                self.after_frame(el, quit);
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            // In a game, loading included, the view moves only while the
            // window holds the pointer (the lockpicking menu's pick goes
            // with it); the mesh viewer looks while a button is held.
            let mesh = matches!(self.game, Game::Meshes(_));
            if !self.grab.motion_counts(mesh) {
                return;
            }
            self.input.pointer.push(Pointer::Motion {
                dx: delta.0 as f32,
                dy: delta.1 as f32,
            });
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Game::Playing(s) = &mut self.game {
            // A picture on its way arrives, then the save is written.
            if let Some(g) = &self.gfx {
                let _ = g.gpu.device.poll(wgpu::PollType::wait_indefinitely());
            }
            s.finish_saves();
        }
        self.focused = false;
        self.hold_pointer();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        match self.ahead {
            // Once more round the loop first, for the input that came
            // while the last frame was drawn.
            Ahead::Next => {
                self.ahead = Ahead::Now;
                el.set_control_flow(ControlFlow::Poll);
                return;
            }
            Ahead::Now => {
                self.ahead = Ahead::No;
                let quit = self.frame_step(true);
                self.after_frame(el, quit);
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN_TICK));
                return;
            }
            Ahead::No => {}
        }
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        // The compositor paces redraws and sends none while the window is
        // hidden or occluded: keep the game ticking without presenting
        // then, and wake up at least that often to check.
        if self.gfx.is_some() && self.last_redraw.elapsed() >= HIDDEN_TICK * 4 {
            let quit = self.tick_hidden() || self.stop_asked();
            if quit || self.max_frames.is_some_and(|n| self.frame() >= n) {
                el.exit();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN_TICK));
    }
}
/// The session's settings from the flags.
fn session_config(
    args: &Args,
    data_dir: &std::path::Path,
    save_dir: &std::path::Path,
    ini_text: &Option<String>,
    (view, fov): (ViewDistances, FovSettings),
    started: Instant,
) -> Result<SessionConfig<Engine>> {
    let stream_config = stream_config(args);
    let water_options = water_options(args);
    let log = GameLog::new(args.papyrus_log.as_deref()).context("opening --papyrus-log")?;
    let backend = if args.no_audio || !cfg!(feature = "audio-device") {
        Backend::Null
    } else {
        Backend::Device
    };
    let mut controls = ini_text
        .as_deref()
        .map_or_else(ControlSettings::default, ControlSettings::from_ini);
    // A smoke run is not the player's: it leaves the real file alone.
    let scripted = args.max_frames.is_some() || !args.screenshot_at.is_empty();
    let path = args.preferences.clone().or_else(|| {
        let folder = sky_launcher::platform_dir().filter(|_| !scripted)?;
        Some(folder.join(settings::FILE_NAME))
    });
    let mut settings = Settings::load(path, ini_text.as_deref());
    settings.view = view;
    settings.fov = fov;
    if let Some(d) = args.difficulty {
        settings.force(settings::DIFFICULTY, d.index() as f32);
    }
    if args.no_autosave {
        settings.force(settings::SAVE_ON_TRAVEL, 0.0);
    }
    controls.invert_y = settings.on(settings::INVERT_Y);
    controls.sensitivity = settings.get(settings::SENSITIVITY);
    let difficulty = Difficulty::ALL[settings.get(settings::DIFFICULTY).round() as usize];
    let autosave = settings.on(settings::SAVE_ON_TRAVEL);
    Ok(SessionConfig::<Engine> {
        threads: args.threads,
        stream: stream_config,
        water: water_options,
        prefetch: !args.no_prefetch,
        nif_water: !args.no_nif_water,
        scripts: (!args.no_scripts).then_some(log),
        ai: !args.no_ai,
        difficulty,
        clock: SkyClock::new(args.hour, args.time_scale),
        weather: WeatherConfig {
            start: args.weather.clone(),
            fast: args.weather_fast,
        },
        look: args
            .look
            .as_deref()
            .and_then(|l| Some((*l.first()?, *l.get(1)?))),
        start_pos: args
            .pos
            .as_deref()
            .and_then(|p| Some(Vec3::new(*p.first()?, *p.get(1)?, *p.get(2)?))),
        fly: args.fly,
        third_person: args.third_person,
        camera_zoom: args.camera_zoom,
        controls,
        settings,
        lod: !args.no_lod,
        audio: Some(Box::new(move |vfs: &Arc<Vfs>| {
            let engine = Engine::new(
                EngineConfig {
                    backend,
                    ..EngineConfig::default()
                },
                vfs_reader(Arc::clone(vfs)),
            );
            eprintln!(
                "audio: {:?} backend at {} Hz",
                engine.backend(),
                engine.sample_rate()
            );
            engine
        })),
        ui: UiConfig {
            on: !args.no_ui,
            options: sky_ui::UiOptions {
                modded_menus: !args.no_modded_menus,
                ..sky_ui::UiOptions::default()
            },
            data_dir: data_dir.to_path_buf(),
            language: args
                .ini
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| sky_ui::translations::language_from_ini(&t))
                .unwrap_or_else(|| sky_ui::translations::DEFAULT_LANGUAGE.to_string()),
        },
        saves: SavesConfig {
            dir: save_dir.to_path_buf(),
            autosave,
        },
        started,
        cell: args.cell.is_some(),
        // Set when the session starts, from the frames drawn until then.
        start_frame: 0,
        record: (!args.no_record).then(flags_for_a_report),
        act_target: ActTarget {
            actor: args.meet_ref.map(form_id),
            distance: args.meet_distance,
            fly: args.fly_actor.map(form_id),
            fight: args.fly_fight,
        },
    })
}

fn stream_config(args: &Args) -> StreamConfig {
    StreamConfig {
        grass: (!args.no_grass).then(|| sky_world::grass::GrassSettings {
            // 8 units is already 262,144 grid points a cell.
            spacing: args.grass_size.max(8.0),
            ..Default::default()
        }),
        ..StreamConfig::from_grids_to_load(args.grids_to_load)
    }
}

fn water_options(args: &Args) -> WaterOptions {
    WaterOptions {
        interior_planes: args.interior_water_planes,
        nif_meshes: !args.no_nif_water,
    }
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    // The opening's own script says where it begins.
    if args.new_game {
        args.worldspace = Some("Tamriel".to_owned());
    }
    let started = Instant::now();
    let replay = args
        .replay
        .as_deref()
        .map(|folder| Replay::open(folder, args.replay_correct))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    // A replay's saves and settings are not the player's.
    let replay_dir = replay
        .is_some()
        .then(|| std::env::temp_dir().join(format!("skyforge-replay-{}", std::process::id())));
    if let Some(dir) = &replay_dir {
        // New: not one somebody else left there.
        std::fs::create_dir(dir).with_context(|| format!("making {}", dir.display()))?;
        args.save_dir = Some(dir.join("saves"));
        args.preferences = Some(dir.join("preferences.txt"));
        args.no_record = true;
        if args.cell.is_none() && args.worldspace.is_none() {
            args.worldspace = Some("Tamriel".to_owned());
        }
    }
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
    let water_options = water_options(&args);
    let mut pending_exterior = None;
    let menu =
        args.worldspace.is_none() && args.cell.is_none() && instances.is_empty() && !args.no_ui;
    let (vfs, pending) = if menu {
        (None, None)
    } else if let Some(ws) = args.worldspace.clone() {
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
    // Before the data is read, so that a refused path fails at once.
    let socket = match &args.console_socket {
        Some(Some(path)) => Some(ConsoleSocket::open(path)?),
        Some(None) => Some(ConsoleSocket::open(&sky_ctl::default_socket()?)?),
        None => None,
    };
    let event_loop = EventLoop::new()?;
    let now = Instant::now();
    let ini_text = match &instance_sources {
        Some(s) => s.ini_text()?,
        None => args
            .ini
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok()),
    };
    let ini_path = instance_sources.as_ref().and_then(|s| s.ini.clone());
    let inis = sky_game::lod::read_inis(ini_path.as_deref().or(args.ini.as_deref()));
    let inis = inis.as_deref().unwrap_or_default();
    let distances = ViewDistances::from_ini(inis);
    let fov = FovSettings::from_ini(inis);
    // A smoke run leaves the pointer to the desktop.
    let scripted_run = args.max_frames.is_some() || !args.screenshot_at.is_empty();
    let launch = Launch {
        sources: {
            let (data, plugins, ini) = (data_dir.clone(), args.plugins.clone(), args.ini.clone());
            Box::new(move || match &instance_sources {
                Some(s) => Ok(s.clone()),
                None => load::Sources::from_data(&data, plugins.as_deref(), ini.as_deref()),
            })
        },
        save_dir: save_dir.clone(),
        config: {
            let args = args.clone();
            Box::new(move |started| {
                let view = (distances, fov);
                session_config(&args, &data_dir, &save_dir, &ini_text, view, started)
            })
        },
    };
    let script = Script {
        acts: args.act,
        gifts: sky_game::session::Gifts {
            give: args.give,
            equip: args.equip,
            equip_left: args.equip_left,
            spells: [args.spell_left, args.spell],
            shout: args.shout,
            perks: args.perk,
            globals: args.global,
            bounties: args.bounty,
            craft: args.craft_smoke,
        },
        quicksave_at: args.quicksave_at,
        quickload_at: args.quickload_at,
        door_at: args.door_at,
        inventory_at: args.inventory_at,
        skills_at: args.skills_at,
        ui_keys: sky_game::ui::ui_key_schedule(&args.ui_key_at),
        weather_to: args.weather_to.zip(args.weather_at),
        ui_message: args.ui_message,
        talk_to: args.talk_to.map(form_id),
        talk_topic: args.talk_topic,
        progression: (args.player_level.is_some() || args.player_xp.is_some())
            .then_some((args.player_level, args.player_xp)),
        open_container: args.open_container.map(form_id),
        barter_with: args.barter_with.map(form_id),
        train_with: args.train_with.map(form_id),
        tween_at: args.tween_at,
        journal_at: args.journal_at,
        pause_at: args.pause_at,
        favorites_at: args.favorites_at,
        wait_at: args.wait_at,
        pickpocket: args.pickpocket.map(form_id),
        lockpick: args.lockpick.map(form_id),
        craft: args.craft.map(form_id),
        read: args.read.map(form_id),
        sit: args.sit.map(form_id),
        fast_travel: args.fast_travel.map(form_id),
        new_game: args.new_game,
    };
    let game = match vfs {
        None if menu => Game::Menu(Box::new(FrontEnd::new(&launch))),
        Some(vfs) => Game::Meshes(MeshView {
            vfs,
            instances,
            camera: FlyCamera::default(),
            input: MoveInput::default(),
            looking: false,
            binds: Binds::default(),
            torch: false,
            framed: false,
        }),
        None => Game::Booting(Booting {
            cell: pending,
            exterior: pending_exterior,
            config: Some(Box::new((launch.config)(started)?)),
            race_menu: args.race_menu,
        }),
    };
    let mut app = App {
        game,
        launch,
        chosen: None,
        menu_keys: sky_game::ui::ui_key_schedule(&args.ui_key_at),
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
        no_image_space: args.no_image_space,
        started,
        gfx: None,
        scene: None,
        placeholder: Scene::new(Arc::new(Vfs::builder().build()?), 1),
        sky_scene: None,
        input: Input::default(),
        grab: PointerGrab::default(),
        focused: false,
        just_focused: false,
        console_accent: None,
        scripted_run,
        scripted: ScriptedInput::new(script),
        window_frames: 0,
        max_frames: args.max_frames,
        redrawn: None,
        frame_times: VecDeque::new(),
        render_times: VecDeque::new(),
        vsync: !args.no_vsync,
        grass_fade: args.grass_fade_distance.unwrap_or(distances.grass_fade),
        first_frame: false,
        last: now,
        last_redraw: now,
        last_frame: now,
        pace: FramePace::default(),
        ahead: Ahead::No,
        wayland: false,
        title_at: now,
        frames: 0,
        failures_logged: 0,
        screenshot: args
            .screenshot
            .filter(|_| !args.screenshot_at.is_empty())
            .map(|p| (args.screenshot_at.clone(), p)),
        socket,
        replay,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Game::Playing(s) = &mut app.game {
        s.exit_report(|a| a.report());
    }
    if let Some(dir) = replay_dir {
        // The session writes its last saves as it goes.
        drop(app.game);
        let _ = std::fs::remove_dir_all(dir);
    }
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Presents `frame`, and asks to be told when the compositor wants the
/// next one.
fn present(gfx: &Gfx, frame: wgpu::SurfaceTexture) {
    gfx.window.pre_present_notify();
    gfx.gpu.queue.present(frame);
}

/// The time between two refreshes of the screen `window` is on.
fn refresh_of(window: &Window) -> Option<Duration> {
    refresh_time(
        window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz()),
        window
            .available_monitors()
            .map(|m| m.refresh_rate_millihertz()),
    )
}

#[cfg(target_os = "linux")]
fn on_wayland(el: &ActiveEventLoop) -> bool {
    use winit::platform::wayland::ActiveEventLoopExtWayland;
    el.is_wayland()
}

#[cfg(not(target_os = "linux"))]
fn on_wayland(_: &ActiveEventLoop) -> bool {
    false
}

/// Writes the surface `texture` (the frame about to be presented) as a PNG.
fn screenshot(gpu: &Gpu, texture: &wgpu::Texture, path: &std::path::Path) -> Result<()> {
    let (width, height, rgba) = capture(gpu, texture)?;
    let f = std::fs::File::create(path)?;
    write_png(std::io::BufWriter::new(f), width, height, &rgba)
}

/// The pixels of the surface `texture`, as opaque RGBA, with its size.
fn capture(gpu: &Gpu, texture: &wgpu::Texture) -> Result<(u32, u32, Vec<u8>)> {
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
    Ok((texture.width(), texture.height(), rgba))
}

/// `text` without its `<...>` markup (the game's prompts carry
/// `<font color=...>`): a window title shows no markup.
fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn markup_is_dropped_from_a_title() {
        assert_eq!(
            plain_text("<font color='#ff0000'>Steal</font> Iron Sword"),
            "Steal Iron Sword"
        );
        assert_eq!(plain_text("Take Iron Sword"), "Take Iron Sword");
    }
}
