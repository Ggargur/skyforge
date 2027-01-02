//! Mutable game state shared between the runtime and its natives.
//!
//! Natives cannot reach the VM, so whatever needs it (running a fragment,
//! attaching scripts on quest start) is queued as a [`Command`] that the
//! runtime applies between VM slices.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ArrayRef, Handle, ObjRef, StackId, Value};
use sky_records::field::decode_form_array;
use sky_records::quest::AliasKind;
use sky_records::world::{Achr, Placed, Refr};
use sky_records::{Glob, RecordView};
use sky_world::{CellSpace, World};

use crate::actors::ActorData;
use crate::forms::FormData;
use crate::handle::{
    Target, alias_handle, form_handle, handle_target, papyrus_type, player_base, player_ref,
};
use crate::quest::{EarlierRun, QuestDef, QuestState};
use crate::scripts::PropValue;

/// Record header flag: initially disabled (references).
const FLAG_INITIALLY_DISABLED: u32 = 0x800;
/// Record header flag: an actor reference that starts dead (`ACHR`).
const FLAG_STARTS_DEAD: u32 = 0x200;
/// `XESP` flag: the child's state is the opposite of the parent's.
const XESP_OPPOSITE: u8 = 0x01;
/// Longest enable-parent chain followed (guards against cycles).
const MAX_PARENT_DEPTH: usize = 32;
/// Messages kept until they are taken; older ones are dropped (and
/// counted) so a script that traces in a loop cannot grow memory without
/// bound.
pub const MAX_MESSAGES: usize = 10_000;
/// Open user logs at most; `OpenUserLog` fails past this.
pub const MAX_USER_LOGS: usize = 256;

/// Something scripts showed or logged through `Debug`.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// `Debug.Trace(text, severity)`.
    Trace { text: String, severity: i32 },
    /// `Debug.Notification`.
    Notification(String),
    /// `Debug.MessageBox`.
    MessageBox(String),
    /// A line of the game's own: the text of the game setting.
    Setting(&'static str),
    /// The text of a game setting, then the name of a form.
    SettingOf(&'static str, GlobalFormId),
    /// `Message.Show` of a message that is not a box.
    Shown {
        message: GlobalFormId,
        args: [f32; 9],
        /// The record's owner quest, for the text's alias tags.
        quest: Option<GlobalFormId>,
    },
    /// What the HUD announces of a quest.
    Quest(crate::notices::QuestNotice),
    /// `Message.ShowAsHelpMessage`: the text of `message`, until the input
    /// event `event` is performed.
    Help {
        message: GlobalFormId,
        event: String,
        duration: f32,
        interval: f32,
        times: i32,
    },
    /// `Message.ResetHelpMessage`.
    ResetHelp(String),
    /// `Debug.TraceUser(log, text, severity)` to an open user log.
    UserTrace {
        log: String,
        text: String,
        severity: i32,
    },
    /// `Keyword.SendStoryEvent`: logged, and sent to the story manager.
    StoryEvent {
        keyword: GlobalFormId,
        location: Option<GlobalFormId>,
        ref1: Option<GlobalFormId>,
        ref2: Option<GlobalFormId>,
        value1: i32,
        value2: i32,
    },
}

/// A table by reference. Alias filling, conditions and the AI look up
/// thousands of references a frame, so it does not use std's SipHash. The
/// ids are the data files' own, a mod's included: foldhash is seeded at
/// random, so a plugin cannot choose ids ahead of time that collide. Nothing
/// depends on the order of the entries (a save sorts them). The states are
/// boxed: inline, a bucket was several hundred bytes wide.
pub(crate) type RefMap<V> = HashMap<GlobalFormId, V, foldhash::fast::RandomState>;

/// A placed reference's mutable state, loaded from its record on first use.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RefState {
    pub signature: [u8; 4],
    pub base: Option<GlobalFormId>,
    pub disabled: bool,
    pub position: [f32; 3],
    /// Radians, as stored in `DATA`.
    pub angle: [f32; 3],
    /// The cell it was moved to (`MoveTo`, the host's AI); None: its
    /// record's cell.
    pub cell: Option<GlobalFormId>,
    /// Parent and whether the child takes the opposite state.
    pub enable_parent: Option<(GlobalFormId, bool)>,
    /// `BlockActivation`.
    pub activation_blocked: bool,
    /// `XLOC` lock state, changed by `Lock` and `SetLockLevel`.
    pub locked: bool,
    pub lock_level: u8,
    /// `XLOC`'s key (`KEYM`) and "leveled lock" flag, from the record.
    pub lock_key: Option<GlobalFormId>,
    pub lock_leveled: bool,
    /// `GetOpenState`: 0 none, 1 open, 2 opening, 3 closed, 4 closing.
    pub open_state: i32,
    /// `XTEL`: the linked door, and the position and angles the activator
    /// arrives at.
    pub teleport: Option<(GlobalFormId, [f32; 3], [f32; 3])>,
    pub destroyed: bool,
    pub no_favor_allowed: bool,
    pub ignores_friendly_hits: bool,
    /// `SetCrimeFaction`; None: the base's `CRIF`
    /// (`State::actor_crime_faction`).
    pub crime_faction: Option<GlobalFormId>,
    /// An `ACHR` that starts dead.
    pub starts_dead: bool,
    /// Dead now: it started dead, or a script killed it (`Kill`), and no
    /// script brought it back (`Resurrect`).
    pub dead: bool,
    /// Dead, and its head was cut off (a killmove): the body is drawn
    /// beheaded from then on, in whatever cell it is shown again, and in
    /// a save. Cleared when it comes back to life.
    pub beheaded: bool,
    /// The location of the cell it was placed in (outdoors the grid cell
    /// under it; CK wiki "GetEditorLocation - ObjectReference"), else its
    /// worldspace's (CK wiki "World Spaces"). Not its persist location
    /// (`XLCN`).
    pub editor_location: Option<GlobalFormId>,
    /// `XLCN`: the location it persists with, when it is one.
    pub persist_location: Option<GlobalFormId>,
    /// `XLRT`: location ref types.
    pub ref_types: Vec<GlobalFormId>,
    /// `XLKR`: linked references as (keyword, reference).
    pub linked: Vec<(Option<GlobalFormId>, GlobalFormId)>,
    /// `XOWN`: who owns it (an `NPC_` or a `FACT`), from the record.
    pub owner: Option<GlobalFormId>,
    /// `XRNK`: the rank in the owning faction that may take it.
    pub owner_rank: Option<i32>,
    /// A script gave it to someone else (`SetActorOwner`,
    /// `SetFactionOwner`): saved, as `owner` is no longer the record's.
    pub owner_set: bool,
    /// `XCNT`: how many items it stands for, from the record.
    pub item_count: Option<u32>,
}

impl RefState {
    /// Whether `GetDeadCount` counts it: dead, and not from the start.
    /// Only an actor is counted: a save could mark anything dead.
    pub(crate) fn counts_as_dead(&self) -> bool {
        self.signature == *b"ACHR" && self.dead && !self.starts_dead
    }

    /// A reference with default state: enabled, at the origin, unlocked.
    pub(crate) fn created(signature: [u8; 4], base: Option<GlobalFormId>) -> RefState {
        RefState {
            signature,
            base,
            disabled: false,
            position: [0.0; 3],
            angle: [0.0; 3],
            cell: None,
            enable_parent: None,
            activation_blocked: false,
            locked: false,
            lock_level: 0,
            open_state: 0,
            teleport: None,
            destroyed: false,
            no_favor_allowed: false,
            ignores_friendly_hits: false,
            crime_faction: None,
            starts_dead: false,
            dead: false,
            beheaded: false,
            editor_location: None,
            persist_location: None,
            ref_types: Vec::new(),
            linked: Vec::new(),
            owner: None,
            owner_rank: None,
            owner_set: false,
            item_count: None,
            lock_key: None,
            lock_leveled: false,
        }
    }
}

pub(crate) struct AliasSlot {
    pub quest: GlobalFormId,
    pub id: u32,
    pub kind: AliasKind,
    pub name: String,
    /// `FNAM` flags.
    pub flags: u32,
    pub filled: Option<GlobalFormId>,
    /// What the reference filling it was given, if it had the alias's
    /// items ([`crate::alias_items`]).
    pub gave: Option<Vec<(GlobalFormId, u32)>>,
}

/// Work for the runtime, which owns the VM.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Command {
    /// The quest started: attach its alias scripts (and reset its own
    /// scripts when `reset`), then send `OnInit`.
    QuestStarted { quest: GlobalFormId, reset: bool },
    /// An actor died (`Kill`, `KillSilent`): `OnDying` then `OnDeath`
    /// to its scripts, with the killer.
    Died {
        actor: GlobalFormId,
        killer: Option<GlobalFormId>,
    },
    /// An actor went down, bleeding out: `OnEnterBleedout` to its
    /// scripts.
    EnteredBleedout { actor: GlobalFormId },
    /// A translation's event to the reference's scripts and aliases.
    Translation {
        reference: GlobalFormId,
        event: &'static str,
    },
    /// `Activate`: the default processing (ignoring `BlockActivation`
    /// when `default_only`), and unless `default_only` `OnActivate`
    /// to the target's scripts.
    Activate {
        target: GlobalFormId,
        activator: Option<GlobalFormId>,
        default_only: bool,
        /// The target's `BlockActivation` when `Activate` was called;
        /// `None` from a save that did not keep it.
        blocked: Option<bool>,
    },
    /// A melee hit: `OnHit` to the target's scripts.
    Hit {
        target: GlobalFormId,
        attacker: Option<GlobalFormId>,
        source: Option<GlobalFormId>,
        power: bool,
        blocked: bool,
    },
    /// Combat started (a target) or ended: `OnCombatStateChanged`.
    CombatState {
        actor: GlobalFormId,
        target: Option<GlobalFormId>,
        state: i32,
    },
    /// A script moved the player (`MoveTo`): the host makes the trip.
    /// Not saved: applied in the update that queued it.
    PlayerMoved(crate::activation::Teleport),
    /// An actor is in another location ([`crate::location_events`]).
    /// Not saved, as a hit is not.
    LocationChanged {
        actor: GlobalFormId,
        from: Option<GlobalFormId>,
        to: Option<GlobalFormId>,
    },
    /// A reference moved between an attached and a detached cell
    /// ([`crate::attach_events`]). Not saved, as a hit is not.
    CellMoved {
        reference: GlobalFormId,
        attached: bool,
    },
    /// A stage was set: find its passing log entries (conditions may read
    /// script variables, so the runtime does it), apply their flags and run
    /// their fragments.
    StageSet { quest: GlobalFormId, stage: u16 },
    /// A magic effect was put on an actor: `OnMagicEffectApply` to its
    /// scripts.
    MagicApplied {
        target: GlobalFormId,
        caster: Option<GlobalFormId>,
        effect: GlobalFormId,
    },
    /// A reference's lock was locked or unlocked: `OnLockStateChanged`
    /// to its scripts.
    LockChanged { target: GlobalFormId },
    /// `SetRace` on the player: `OnRaceSwitchComplete`.
    /// Not saved: applied in the update that queued it.
    RaceSwitched { actor: GlobalFormId },
}

/// The most stages kept for a host that does not ask.
const MAX_STAGES_NOTED: usize = 64;

pub(crate) struct State {
    /// The console's god mode, the player's ([`State::is_god`]); the host
    /// says it each frame, and no save holds it.
    pub(crate) god: bool,
    /// Ranks, trades and dressing ([`crate::followers`]).
    pub(crate) followers: crate::followers::FollowersData,
    /// What scripts did to bodies and the camera shake under way
    /// ([`crate::actor_bodies`]).
    pub(crate) bodies: std::collections::BTreeMap<GlobalFormId, crate::actor_bodies::Body>,
    pub(crate) shake: Option<crate::actor_bodies::CameraShake>,
    /// Trap hits to be dealt this frame ([`crate::traps`]); not saved.
    pub(crate) trap_hits: Vec<crate::traps::TrapHit>,
    pub(crate) shots: Vec<crate::traps::ObjectShot>,
    pub(crate) object_magic: crate::traps::ObjectMagic,
    /// `fLeveledActorMult*`, once read.
    pub(crate) level_mults: Option<[f32; 4]>,
    /// What scripts play ([`crate::script_effects`]).
    pub(crate) script_effects: Vec<crate::script_effects::ScriptEffect>,
    /// The player's teammates ([`crate::teammates`]).
    pub teammates: std::collections::BTreeSet<GlobalFormId>,
    /// The player is swimming: told by the game every frame, so not saved.
    pub(crate) player_swimming: bool,
    /// Seconds the player has held its breath ([`crate::breath`]).
    pub(crate) breath_held: f32,
    /// Seconds the player's torch has burned (`torch.rs`).
    pub(crate) torch_burned: f32,
    /// Who the game has take a torch out, and which (`torch.rs`). Not
    /// saved: the game asks again.
    pub(crate) torches_out: std::collections::BTreeMap<GlobalFormId, GlobalFormId>,
    /// The plants harvested since their cell last reset
    /// ([`crate::harvest`]).
    pub(crate) harvested: std::collections::BTreeSet<GlobalFormId>,
    pub world: Arc<World<'static>>,
    pub(crate) defs: HashMap<GlobalFormId, Option<Arc<QuestDef>>>,
    pub quests: HashMap<GlobalFormId, QuestState>,
    /// Quests that have run at least once (for the run-once flag).
    pub(crate) started_once: std::collections::HashSet<GlobalFormId>,
    /// The last finished run of each quest reset since.
    pub(crate) earlier_runs: BTreeMap<GlobalFormId, EarlierRun>,
    /// Quests whose shut-down stage's fragments are pending or running:
    /// still running, aliases and all, until they end. Not saved: a restore
    /// finds them again in the commands and fragments it holds.
    pub(crate) stopping: BTreeSet<GlobalFormId>,
    pub aliases: Vec<AliasSlot>,
    pub(crate) alias_index: HashMap<(GlobalFormId, u32), usize>,
    /// The alias slots and who fills them, indexed both ways.
    pub(crate) alias_table: crate::alias_packages::AliasIndex,
    pub(crate) refs: RefMap<Option<Box<RefState>>>,
    /// Each cached reference as its record has it, so a save can tell what
    /// changed without decoding the record again.
    pub(crate) ref_baseline: RefMap<RefState>,
    pub(crate) globals: HashMap<GlobalFormId, Option<f32>>,
    pub(crate) types: HashMap<GlobalFormId, &'static str>,
    /// The newest [`MAX_MESSAGES`] messages.
    pub(crate) messages: VecDeque<Message>,
    /// Messages dropped because the buffer was full.
    pub messages_dropped: u64,
    /// Open user logs (`Debug.OpenUserLog`), lowercase; at most
    /// [`MAX_USER_LOGS`].
    pub user_logs: std::collections::HashSet<String>,
    pub commands: VecDeque<Command>,
    /// Stages set since the host last asked
    /// ([`crate::runtime::Runtime::take_stages_set`]); not saved.
    pub(crate) stages_set: Vec<(GlobalFormId, u16)>,
    /// Stacks suspended in a call that started a quest, with the call's
    /// result: resumed once `commands` has run.
    pub start_waiting: Vec<(StackId, Value)>,
    /// Records that failed to decode when first used.
    pub data_errors: Vec<String>,
    /// Non-optional aliases that could not be filled on a quest start.
    pub unfilled_aliases: usize,
    /// The same, by fill type.
    pub unfilled_by_fill: std::collections::BTreeMap<&'static str, usize>,
    /// Quests that refused to start because a non-optional alias could
    /// not be filled, in order (a quest refused twice is listed twice).
    pub refused_quests: Vec<GlobalFormId>,
    /// Condition evaluation (counts unknown functions).
    pub evaluator: sky_conditions::Evaluator,
    /// Caches for conditions and alias fills (see `conditions.rs`).
    pub(crate) lookups: crate::conditions::Lookups,
    pub(crate) rng: u64,
    /// Sound requests and `PlayAndWait` stacks (`sound.rs`).
    pub(crate) sounds: crate::sound::Sounds,
    pub(crate) questions: crate::message::Questions,
    pub(crate) choices: crate::activate_choices::Choices,
    /// Behavior graphs, animation event registrations and requests
    /// (`anim_events.rs`).
    pub(crate) anim: crate::anim_events::AnimEvents,
    /// The hour a script set `GameHour` to, until the host takes it.
    pub(crate) hour_set: Option<f32>,
    /// Activations a delay holds back ([`crate::activate_parents`]).
    pub(crate) delayed: Vec<crate::activate_parents::Delayed>,
    /// What objects were left in ([`crate::object_state`]).
    pub(crate) object_states:
        std::collections::BTreeMap<GlobalFormId, crate::object_state::MachineStates>,
    /// Things that break ([`crate::destruction`]).
    pub(crate) destruction: crate::destruction::Destruction,
    /// Line of sight registrations and calls (`sight.rs`).
    pub(crate) sight: crate::sight::Sights,
    /// Dialogue: what was said, and the definitions read so far.
    pub(crate) dialogue: crate::dialogue::Dialogue,
    pub(crate) scenes: crate::scenes::Scenes,
    pub(crate) story: crate::story::Story,
    pub(crate) ambient: crate::ambient::Ambient,
    /// `PlayerRef` and `Player`, in `Skyrim.esm`.
    pub player: GlobalFormId,
    pub player_base: GlobalFormId,
    /// What the player chose in character creation.
    pub(crate) character: crate::character::Character,
    /// `SetRace` and beast form.
    pub(crate) race_switch: crate::race_switch::RaceSwitch,
    /// The switched race when its body is drawn, not the character's own;
    /// worked out again on a load.
    pub(crate) race_body: Option<GlobalFormId>,
    /// The nose, eye and mouth types there are, once read; not saved.
    pub(crate) face_type_counts: Option<[u8; 3]>,
    /// `Game.ShowRaceMenu` was called and the host has not opened it; not
    /// saved.
    pub(crate) race_menu: bool,
    /// The saves scripts asked for; not saved.
    pub(crate) save_requests: crate::natives_opening::SaveRequests,
    /// Vanilla FormID prefix (load-order byte, or 0xFE + light index) to
    /// plugin position, built on first use.
    pub(crate) legacy_prefixes: Option<HashMap<u32, usize>>,
    pub(crate) keywords: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    pub(crate) timers: Vec<Timer>,
    /// Time passes at once: game-time registrations wait
    /// (`time_skip`).
    pub(crate) game_updates_held: bool,
    /// The cell the player is in, as the host tells it (not saved: told
    /// again every frame).
    pub(crate) player_cell: Option<GlobalFormId>,
    /// Where the player stands is not where the story has him: his next
    /// change of cell is his first placing ([`crate::location_events`]).
    pub(crate) player_unplaced: bool,
    /// Actors in the air and the location each took off from
    /// ([`crate::location_events`]).
    pub(crate) in_flight: std::collections::HashMap<GlobalFormId, Option<GlobalFormId>>,
    /// Unpaused real seconds and game hours since startup.
    pub(crate) clock_real: f64,
    pub(crate) clock_game: f64,
    /// Factions, spells, perks and relationships of actors.
    pub(crate) actors: ActorData,
    /// Form lists, leveled lists, location data, registrations.
    pub(crate) forms: FormData,
    /// References scripts enabled, disabled, moved or turned since the
    /// caller last took them.
    pub(crate) changed: BTreeSet<GlobalFormId>,
    /// References whose open state changed since the caller last took
    /// them.
    pub(crate) open_changed: BTreeSet<GlobalFormId>,
    /// Enable/Disable calls that flipped a reference's state, and the
    /// distinct references they flipped.
    pub(crate) enable_flips: usize,
    pub(crate) enable_flipped: HashSet<GlobalFormId>,
    /// References whose cell is loaded (see `Runtime::reference_loaded`).
    pub(crate) loaded_refs: HashSet<GlobalFormId>,
    /// Loaded references still owed `OnCellLoad`
    /// ([`crate::Runtime::reference_cell_loaded`]). Not saved: a load of a
    /// save attaches every reference anew.
    pub(crate) cell_load_due: HashSet<GlobalFormId>,
    /// An alias is being filled (its match conditions are asked).
    pub(crate) filling: bool,
    /// The cells the host shows now. Not saved: the host shows them anew.
    pub(crate) shown_cells: HashSet<GlobalFormId>,
    /// Trigger boxes scripts have moved ([`crate::created`]), so that a
    /// cell's load need not look through every reference for them. Not
    /// saved: a load notes them again from the references it restores. One
    /// put back stays: it is then loose in its own cell, which lists it.
    pub(crate) moved_boxes: BTreeSet<GlobalFormId>,
    /// References on their way ([`crate::translate`]).
    pub(crate) translations: BTreeMap<GlobalFormId, crate::translate::Translation>,
    /// Those a translation moved, until the host takes them.
    pub(crate) translated: BTreeSet<GlobalFormId>,
    pub(crate) node_source: Option<crate::translate::NodeSource>,
    /// The nodes of the models asked about, by base.
    pub(crate) model_nodes: HashMap<GlobalFormId, Arc<Vec<crate::translate::ModelNode>>>,
    /// References made at play that saves leave out ([`crate::created`]).
    pub(crate) temporary: HashSet<GlobalFormId>,
    /// Explosions scripts placed. Not saved: they are temporary.
    pub(crate) blasts: crate::created::Blasts,
    /// Objects whose cell unloaded: their update registrations wait.
    pub(crate) paused: HashSet<Handle>,
    /// References a cell reset took back, whose scripts the runtime has yet
    /// to start over ([`crate::cell_resets`]); empty between frames.
    pub(crate) script_resets: Vec<GlobalFormId>,
    /// Those that wait for their `OnReset` (saved in `RSET`).
    pub(crate) reset_events: BTreeSet<GlobalFormId>,
    /// Loaded references that are enabled, so have a 3D (`OnLoad` was sent).
    pub(crate) three_d: HashSet<GlobalFormId>,
    /// References flipped by Enable/Disable that the runtime has not yet
    /// looked at for `OnLoad`/`OnUnload`.
    pub(crate) flipped: Vec<GlobalFormId>,
    /// References a script just made, waiting for their scripts: taken
    /// before the script goes on, so never saved.
    pub(crate) made: Vec<GlobalFormId>,
    /// Deleted references something still holds (`deleting.rs`).
    pub(crate) deleting: BTreeSet<GlobalFormId>,
    /// What `SetScale` gave references made in game (`critters.rs`).
    pub(crate) scales: BTreeMap<GlobalFormId, f32>,
    /// The placed objects of the cells searched, with their bases.
    pub(crate) cell_bases: HashMap<GlobalFormId, crate::critters::CellBases>,
    /// One joined, or a second passed: look at them again.
    pub(crate) sweep_due: bool,
    /// The sky's weather (`weather.rs`).
    pub(crate) weather: crate::weather::WeatherData,
    /// What the player carries and wears, and what the game gave other
    /// references (`inventory.rs`).
    pub(crate) inventories: crate::inventory::Inventories,
    /// Spells and the effects on actors (`magic.rs`).
    pub(crate) magic: crate::magic::MagicData,
    /// Living actors thrown to the ground ([`crate::ragdoll`]); not saved.
    pub(crate) ragdoll: crate::ragdoll::RagdollData,
    /// Words of power, voice slots and recovery (`shouts.rs`).
    pub(crate) shouts: crate::shouts::ShoutData,
    /// Perk records and what the actors' perks come to (`perks.rs`).
    pub(crate) perks: crate::perks::PerkData,
    /// Bounties, crimes, and who sneaks and detects whom (`crime.rs`).
    pub(crate) crime: crate::crime::CrimeData,
    /// Vendors, restocking and skill experience (`barter.rs`).
    pub(crate) barter: crate::barter::BarterData,
    /// The pick in hand and the locks picked (`lockpicking.rs`).
    pub(crate) lockpicking: crate::lockpicking::LockpickData,
    /// Who caught the player pickpocketing (`pickpocket.rs`).
    pub(crate) pickpocket: crate::pickpocket::PickpocketData,
    /// Who the player bribed or intimidated (`speech.rs`).
    pub(crate) speech: crate::speech::SpeechData,
    /// What the player made and learned crafting (`crafting.rs`).
    pub(crate) crafting: crate::crafting::CraftingData,
    /// Script variables for conditions without a VM.
    pub(crate) script_values: crate::script_values::ScriptValues,
    /// Which item records have scripts, as asked.
    pub(crate) item_scripts: HashMap<GlobalFormId, bool>,
    /// The books the player has read (`books.rs`).
    pub(crate) books: crate::books::BooksData,
    /// What scripts took from the player (`player_controls.rs`).
    pub(crate) controls: crate::player_controls::ControlsState,
    /// The image space modifiers decoded (`image_space.rs`).
    pub(crate) imads: crate::image_space::Loaded,
    /// Idles played together ([`crate::scene_idles`]).
    pub(crate) scene_idles: crate::scene_idles::SceneIdles,
    /// Carts tied to horses, by cart (`tether.rs`).
    pub(crate) tethers: std::collections::BTreeMap<GlobalFormId, crate::tether::Tether>,
    /// Actors tied to vehicles, by rider (`vehicle.rs`).
    pub(crate) riders: std::collections::BTreeMap<GlobalFormId, GlobalFormId>,
    /// The cart idle each rider was last told, and the riders a load has
    /// still to tell theirs ([`crate::vehicle`]).
    pub(crate) cart_idles: std::collections::BTreeMap<GlobalFormId, String>,
    pub(crate) cart_replay: std::collections::BTreeSet<GlobalFormId>,
    /// The player's favourites and hotkeys (`favorites.rs`).
    pub(crate) favorites: crate::favorites::FavoritesData,
    /// Map markers whose flags play or scripts changed (`markers.rs`).
    pub(crate) markers: crate::markers::MarkerData,
    /// The player's own marker on the world map (`player_marker.rs`).
    pub(crate) player_marker: Option<crate::player_marker::PlayerMarker>,
    pub(crate) triggers: crate::triggers::TriggerData,
    /// The player's level, experience and perk points (`progression.rs`).
    pub(crate) progression: crate::progression::ProgressionData,
    /// Trainings taken, legendary skills and the training menu's requests
    /// (`training.rs`).
    pub(crate) training: crate::training::TrainingData,
    /// The leveling state the world holds for this game (see
    /// [`crate::level_hold`]).
    pub(crate) level_hold: crate::level_hold::LevelHold,
}

/// An update registration (`RegisterForUpdate` and friends): the object's,
/// heard by every script of it.
pub(crate) struct Timer {
    pub handle: Handle,
    pub script: String,
    pub game_time: bool,
    pub due: f64,
    /// Repeat interval; None for single updates.
    pub interval: Option<f64>,
}

impl State {
    pub fn new(world: Arc<World<'static>>) -> State {
        let player = player_ref(world.load_order());
        let player_base = player_base(world.load_order());
        // Read once here: never in a frame.
        world
            .leveling()
            .set_settings(sky_world::leveling::LevelSettings::from_world(&world));
        State {
            world,
            defs: HashMap::new(),
            quests: HashMap::new(),
            started_once: Default::default(),
            earlier_runs: Default::default(),
            stopping: Default::default(),
            aliases: Vec::new(),
            alias_index: HashMap::new(),
            alias_table: Default::default(),
            refs: RefMap::default(),
            ref_baseline: RefMap::default(),
            globals: HashMap::new(),
            types: HashMap::new(),
            messages: VecDeque::new(),
            messages_dropped: 0,
            user_logs: Default::default(),
            commands: VecDeque::new(),
            stages_set: Vec::new(),
            start_waiting: Vec::new(),
            data_errors: Vec::new(),
            unfilled_aliases: 0,
            unfilled_by_fill: Default::default(),
            refused_quests: Vec::new(),
            evaluator: Default::default(),
            lookups: Default::default(),
            rng: 0x9E37_79B9_7F4A_7C15,
            sounds: Default::default(),
            questions: Default::default(),
            choices: Default::default(),
            anim: Default::default(),
            sight: Default::default(),
            dialogue: Default::default(),
            scenes: Default::default(),
            story: Default::default(),
            ambient: Default::default(),
            player,
            player_base,
            character: Default::default(),
            race_switch: Default::default(),
            race_body: None,
            face_type_counts: None,
            race_menu: false,
            save_requests: Default::default(),
            hour_set: None,
            legacy_prefixes: None,
            keywords: HashMap::new(),
            timers: Vec::new(),
            game_updates_held: false,
            player_cell: None,
            god: false,
            player_unplaced: false,
            in_flight: Default::default(),
            clock_real: 0.0,
            clock_game: 0.0,
            actors: ActorData::default(),
            forms: FormData::default(),
            changed: BTreeSet::new(),
            open_changed: BTreeSet::new(),
            enable_flips: 0,
            enable_flipped: HashSet::new(),
            loaded_refs: HashSet::new(),
            cell_load_due: HashSet::new(),
            filling: false,
            shown_cells: HashSet::new(),
            temporary: HashSet::new(),
            moved_boxes: BTreeSet::new(),
            translations: BTreeMap::new(),
            translated: BTreeSet::new(),
            node_source: None,
            model_nodes: HashMap::new(),
            blasts: Default::default(),
            destruction: Default::default(),
            paused: HashSet::new(),
            script_resets: Vec::new(),
            reset_events: BTreeSet::new(),
            three_d: HashSet::new(),
            flipped: Vec::new(),
            made: Vec::new(),
            deleting: BTreeSet::new(),
            sweep_due: false,
            scales: BTreeMap::new(),
            cell_bases: HashMap::new(),
            inventories: Default::default(),
            magic: Default::default(),
            ragdoll: Default::default(),
            shouts: Default::default(),
            perks: Default::default(),
            crime: Default::default(),
            barter: Default::default(),
            lockpicking: Default::default(),
            pickpocket: Default::default(),
            speech: Default::default(),
            crafting: Default::default(),
            script_values: Default::default(),
            item_scripts: Default::default(),
            books: Default::default(),
            controls: Default::default(),
            imads: Default::default(),
            scene_idles: Default::default(),
            tethers: Default::default(),
            riders: Default::default(),
            cart_idles: Default::default(),
            cart_replay: Default::default(),
            favorites: Default::default(),
            markers: Default::default(),
            player_marker: None,
            followers: Default::default(),
            delayed: Vec::new(),
            object_states: Default::default(),
            bodies: Default::default(),
            shake: None,
            trap_hits: Vec::new(),
            shots: Vec::new(),
            object_magic: Default::default(),
            level_mults: None,
            script_effects: Default::default(),
            teammates: Default::default(),
            player_swimming: false,
            breath_held: 0.0,
            torch_burned: 0.0,
            torches_out: Default::default(),
            harvested: Default::default(),
            triggers: Default::default(),
            progression: Default::default(),
            training: Default::default(),
            level_hold: Default::default(),
            weather: Default::default(),
        }
    }

    // ------------------------------------------------------ change journal

    /// Notes that scripts changed a reference's visibility or placement.
    pub fn note_changed(&mut self, id: GlobalFormId) {
        self.changed.insert(id);
        self.note_box(id);
    }

    /// Notes an Enable/Disable that flipped `id`.
    pub fn note_enable_flip(&mut self, id: GlobalFormId) {
        self.enable_flips += 1;
        self.enable_flipped.insert(id);
        self.changed.insert(id);
        self.flipped.push(id);
    }

    pub fn enable_flipped_refs(&self) -> usize {
        self.enable_flipped.len()
    }

    /// The changed references in FormID order, clearing the journal.
    pub fn take_changed(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.changed).into_iter().collect()
    }

    /// Notes that the open state of `id` changed.
    pub fn note_open_changed(&mut self, id: GlobalFormId) {
        self.open_changed.insert(id);
    }

    /// The references whose open state changed, with the state now.
    pub fn take_open_changes(&mut self) -> Vec<(GlobalFormId, i32)> {
        let ids = std::mem::take(&mut self.open_changed);
        ids.into_iter()
            .filter_map(|id| Some((id, self.reference(id)?.open_state)))
            .collect()
    }

    // ------------------------------------------------------------- forms

    /// Papyrus type of a form, from its record signature.
    pub fn form_type(&mut self, id: GlobalFormId) -> &'static str {
        if id == self.player {
            return "Actor";
        }
        if let Some(t) = self.types.get(&id) {
            return t;
        }
        if self.crafting.potions.contains_key(&id) {
            return "Potion";
        }
        if self.crafting.enchantments.contains_key(&id) {
            return "Enchantment";
        }
        if self.crafting.items.contains_key(&id) {
            // The base is a record of the load order, never made at play.
            let base = self.base_item(id);
            if base.plugin_index() == crate::conditions::CREATED_PLUGIN {
                return "Form";
            }
            return self.form_type(base);
        }
        let t = match self.world.with_record(id, |info, _| info.signature.0) {
            Some(Ok(sig)) => papyrus_type(sig),
            _ => "Form",
        };
        self.types.insert(id, t);
        t
    }

    pub fn exists(&self, id: GlobalFormId) -> bool {
        id == self.player
            || self.world.winner(id).is_some()
            || (id.plugin_index() == crate::conditions::CREATED_PLUGIN
                && self.refs.contains_key(&id))
    }

    /// A form as a script value; None for the null form.
    pub fn form_value(&mut self, id: GlobalFormId) -> Value {
        if id == GlobalFormId::NULL {
            return Value::None;
        }
        let t = self.form_type(id);
        Value::Object(ObjRef::new(form_handle(id), t))
    }

    /// The vanilla runtime FormID (`Form.GetFormID`), or the local id when
    /// the load order exceeds the vanilla limits.
    pub fn legacy_id(&self, id: GlobalFormId) -> i32 {
        self.world
            .load_order()
            .to_legacy(id)
            .unwrap_or(id.local_id()) as i32
    }

    pub fn prop_value(&mut self, v: &PropValue) -> Value {
        match v {
            PropValue::None => Value::None,
            PropValue::Form(id) => self.form_value(*id),
            PropValue::Alias { quest, id } => match self.alias_slot(*quest, *id) {
                Some(i) => self.alias_value(i),
                None => Value::None,
            },
            PropValue::String(s) => Value::from(s.as_str()),
            PropValue::Int(i) => Value::Int(*i),
            PropValue::Float(f) => Value::Float(*f),
            PropValue::Bool(b) => Value::Bool(*b),
            PropValue::Array(a) => Value::Array(ArrayRef::new(
                a.iter().map(|x| self.prop_value(x)).collect(),
            )),
        }
    }

    // ----------------------------------------------------------- quests

    pub fn quest_def(&mut self, id: GlobalFormId) -> Option<Arc<QuestDef>> {
        if let Some(d) = self.defs.get(&id) {
            return d.clone();
        }
        let def = match QuestDef::load(&self.world, id) {
            Ok(d) => d.map(Arc::new),
            Err(e) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
        };
        self.defs.insert(id, def.clone());
        def
    }

    pub fn quest_state(&mut self, id: GlobalFormId) -> &mut QuestState {
        self.quests.entry(id).or_default()
    }

    /// Starts a quest: fills its aliases, marks it running, queues the
    /// script work and sets the start-up stage. `reset` re-initialises the
    /// quest's own scripts (any start except a start-game-enabled quest's
    /// first one). Returns false when it cannot start.
    pub fn start_quest(&mut self, id: GlobalFormId, reset: bool) -> bool {
        let Some(def) = self.quest_def(id) else {
            return false;
        };
        // TODO(unverified): what `Start` does while the quest is stopping;
        // here it is refused.
        if self.stopping.contains(&id) {
            return false;
        }
        if self.quest_state(id).running {
            return true;
        }
        let again = self.started_once.contains(&id);
        // TODO(unverified): that Run Once forbids a second start at all.
        // The CK wiki only says it keeps the quest from being reset.
        if again && def.data.run_once() {
            return false;
        }
        // A quest that ran before is reset as it starts (CK wiki "Quest
        // Data Tab"), before its aliases fill; a refused start resets
        // nothing.
        let last = again.then(|| self.clear_run(id));
        if !self.fill_aliases(id, &def) {
            if let Some(last) = last {
                *self.quest_state(id) = last;
            }
            return false;
        }
        if let Some(last) = last {
            self.keep_run(id, last);
        }
        self.started_once.insert(id);
        self.quest_state(id).running = true;
        self.commands
            .push_back(Command::QuestStarted { quest: id, reset });
        if let Some(stage) = def.start_up_stage() {
            self.set_stage(id, i32::from(stage));
        }
        self.quest_scenes_start(id);
        true
    }

    /// Stops a quest: its shut-down stage runs first, while the aliases
    /// still hold ([`State::stopping`]), and [`State::finish_stop`] follows.
    /// Nothing while it is stopping already.
    pub fn stop_quest(&mut self, id: GlobalFormId) {
        if self.stopping.contains(&id) {
            return;
        }
        if self.quest_state(id).running
            && let Some(def) = self.quest_def(id)
            && let Some(stage) = def.shut_down_stage(&self.quest_state(id).stages_done)
            && self.set_stage(id, i32::from(stage))
        {
            self.quest_state(id).active = false;
            return;
        }
        self.finish_stop(id);
    }

    /// A fragment that was to stop `quest` when it ended has ended, and no
    /// other is running for it.
    pub(crate) fn stop_after_fragment(&mut self, quest: GlobalFormId) {
        if !self.stopping.contains(&quest) {
            // A scene's end fragment (`Stop Quest on End`).
            self.stop_quest(quest);
        } else if !self.shut_down_queued(quest) {
            self.finish_stop(quest);
        }
    }

    /// Whether the fragments of a shut-down stage of `quest` are still to
    /// be started.
    fn shut_down_queued(&mut self, quest: GlobalFormId) -> bool {
        let Some(def) = self.quest_def(quest) else {
            return false;
        };
        self.commands.iter().any(|c| {
            matches!(c, Command::StageSet { quest: q, stage }
                if *q == quest && def.stage(*stage).is_some_and(crate::quest::is_shut_down))
        })
    }

    /// Finds [`State::stopping`] again after a restore: the running quests
    /// with a shut-down stage done whose fragments `fragments` or the
    /// queued commands still hold.
    pub(crate) fn find_stopping(&mut self, fragments: &[(u64, Option<GlobalFormId>)]) {
        let mut pending: Vec<_> = fragments.iter().filter_map(|f| f.1).collect();
        pending.extend(self.commands.iter().filter_map(|c| match c {
            Command::StageSet { quest, .. } => Some(*quest),
            _ => None,
        }));
        self.stopping.clear();
        for quest in pending {
            let Some(def) = self.quest_def(quest) else {
                continue;
            };
            let state = self.quest_state(quest);
            let mut done = def
                .stages
                .iter()
                .filter(|s| state.stages_done.contains(&s.index));
            if state.running && done.any(crate::quest::is_shut_down) {
                self.stopping.insert(quest);
            }
        }
    }

    /// The end of a stop: the quest no longer runs, its aliases are cleared
    /// and, as it was running, its registered updates and theirs end (CK
    /// wiki "RegisterForUpdate - Form"). The rest of the run is kept until
    /// the quest starts again.
    pub(crate) fn finish_stop(&mut self, id: GlobalFormId) {
        self.stopping.remove(&id);
        let q = self.quest_state(id);
        let was_running = std::mem::replace(&mut q.running, false);
        q.active = false;
        let slots = self.alias_table.slots_of(id);
        if was_running {
            self.timers.retain(|t| match handle_target(t.handle) {
                Target::Form(f) => f != id,
                Target::Alias(slot) => !slots.contains(&slot),
                Target::Effect(_) => true,
            });
        }
        let mut held = Vec::new();
        for slot in slots {
            held.extend(self.aliases.get(slot).and_then(|a| a.filled));
            self.fill_slot(slot, None);
        }
        self.unmake_unseen(&held);
        self.quest_scenes_stop(id);
        self.story_quest_stopped(id);
    }

    /// `Quest.Reset`: the run is cleared and the quest keeps running (and
    /// stays active). Nothing for a stopped quest (CK wiki "Reset -
    /// Quest") or a Run Once one ("Quest Data Tab").
    pub fn reset_quest(&mut self, id: GlobalFormId) {
        let run_once = self.quest_def(id).is_some_and(|d| d.data.run_once());
        // Not after `Stop` (CK wiki "Reset - Quest").
        if run_once || !self.quest_state(id).running || self.stopping.contains(&id) {
            return;
        }
        let last = self.clear_run(id);
        self.keep_run(id, last);
    }

    /// Clears stage, stages done, log, objectives and the completed and
    /// failed flags, and returns the state from before.
    fn clear_run(&mut self, id: GlobalFormId) -> QuestState {
        let q = self.quest_state(id);
        let last = q.clone();
        *q = QuestState {
            running: q.running,
            active: q.active,
            ..Default::default()
        };
        last
    }

    /// Keeps what the journal shows of `last`, if that run was over.
    fn keep_run(&mut self, id: GlobalFormId, last: QuestState) {
        if !last.completed && !last.failed {
            return;
        }
        let run = self.earlier_runs.entry(id).or_default();
        run.counted |= last.completed;
        run.completed = last.completed;
        run.failed = last.failed;
        run.objectives = last.objectives;
        // Only the current run is announced.
        run.objectives.values_mut().for_each(|o| o.shown = false);
        run.log = last.log;
    }

    /// `CompleteAllObjectives` (`complete`) and `FailAllObjectives`: every
    /// objective the quest defines (`QOBJ`) and every one scripts touched.
    pub fn sweep_objectives(&mut self, id: GlobalFormId, complete: bool) {
        let defined = self.quest_def(id).map(|d| d.objectives.clone());
        let q = self.quest_state(id);
        for index in defined.into_iter().flatten() {
            q.objectives.entry(index).or_default();
        }
        let all: Vec<u16> = q.objectives.keys().copied().collect();
        for index in all {
            self.change_objective(id, index, false, |o| {
                if complete {
                    o.completed = true;
                } else {
                    o.failed = true;
                }
            });
        }
    }

    /// `SetActive`: only a running quest can become the active one.
    pub fn set_quest_active(&mut self, id: GlobalFormId, active: bool) -> bool {
        let q = self.quest_state(id);
        if active && !q.running {
            return false;
        }
        q.active = active;
        true
    }

    /// `SetStage`: see the crate docs for the rules. Returns whether the
    /// stage was set.
    pub fn set_stage(&mut self, id: GlobalFormId, stage: i32) -> bool {
        let Ok(index) = u16::try_from(stage) else {
            return false;
        };
        let Some(def) = self.quest_def(id) else {
            return false;
        };
        if def.stage(index).is_none() {
            return false;
        }
        if !self.quest_state(id).running && !self.start_quest(id, true) {
            return false;
        }
        let st = self.quest_state(id);
        if st.stages_done.contains(&index) && !def.data.allow_repeated_stages() {
            return false;
        }
        // The current stage is the highest one done (the shipped
        // `Quest.psc` on `GetCurrentStageID`): a lower stage set later
        // runs without moving the quest back.
        st.stages_done.insert(index);
        st.stage = st.stage.max(stage);
        if self.stages_set.len() < MAX_STAGES_NOTED {
            self.stages_set.push((id, index));
        }
        if def.stage(index).is_some_and(crate::quest::is_shut_down) {
            self.stopping.insert(id);
        }
        // `SetStage` returns when the stage's work is done (CK wiki
        // "SetCurrentStageID - Quest"), and here it does not wait: what
        // ends the quest whatever the conditions say ends it now, so that
        // the caller's next objective finds it over (`MQ102` stage 10
        // completes `MQ101`, then shows its own).
        let always = |f: fn(&crate::quest::LogEntryDef) -> bool| {
            let entries = def.stage(index).into_iter().flat_map(|s| &s.log_entries);
            entries.into_iter().any(|e| e.conditions.is_empty() && f(e))
        };
        if always(crate::quest::LogEntryDef::fails_quest) {
            self.fail_quest(id);
        }
        if always(crate::quest::LogEntryDef::completes_quest) {
            self.complete_quest(id);
        }
        self.commands.push_back(Command::StageSet {
            quest: id,
            stage: index,
        });
        true
    }

    // ---------------------------------------------------------- aliases

    /// The alias table slot of `(quest, alias)`, created on first use.
    pub fn alias_slot(&mut self, quest: GlobalFormId, alias: u32) -> Option<usize> {
        if let Some(&i) = self.alias_index.get(&(quest, alias)) {
            return Some(i);
        }
        let def = self.quest_def(quest)?;
        let a = def.aliases.iter().find(|a| a.id == alias)?;
        let i = self.aliases.len();
        self.aliases.push(AliasSlot {
            quest,
            id: alias,
            kind: a.kind,
            name: a.name.clone(),
            flags: a.flags,
            filled: None,
            gave: None,
        });
        self.alias_index.insert((quest, alias), i);
        self.alias_table.add_slot(quest, i);
        Some(i)
    }

    /// The alias slots that currently hold `form`, in table order.
    pub fn aliases_holding(&self, form: GlobalFormId) -> Vec<usize> {
        self.alias_table.holding(form).to_vec()
    }

    pub fn alias_value(&self, slot: usize) -> Value {
        let class = match self.aliases.get(slot).map(|a| a.kind) {
            Some(AliasKind::Location) => "LocationAlias",
            Some(AliasKind::Reference) => "ReferenceAlias",
            None => return Value::None,
        };
        Value::Object(ObjRef::new(alias_handle(slot), class))
    }

    /// The placed reference of unique actor `npc` (first `ACHR` in FormID
    /// order whose base it is).
    pub(crate) fn unique_ref(&self, npc: GlobalFormId) -> Option<GlobalFormId> {
        if npc == self.player_base {
            return Some(self.player);
        }
        self.world.unique_reference(npc)
    }

    // ------------------------------------------------------- references

    /// A reference's state, loaded on first use; None for non-references.
    pub fn reference(&mut self, id: GlobalFormId) -> Option<&mut RefState> {
        if !self.refs.contains_key(&id) {
            let r = self.load_ref(id);
            if let Some(r) = &r {
                self.ref_baseline.insert(id, r.clone());
            }
            self.refs.insert(id, r.map(Box::new));
        }
        self.refs.get_mut(&id)?.as_deref_mut()
    }

    /// The cell a reference is in: where it was moved, else its record's.
    pub fn parent_cell(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        let moved = self.reference(id)?.cell;
        moved.or_else(|| self.world.reference_cell(id))
    }

    /// How far apart two references are, for a script's `GetDistance` and
    /// the conditions alike; None when one of them is no reference. CK wiki
    /// "GetDistance - ObjectReference": two that are not in one interior or
    /// one worldspace give "a very large number". One whose space is not
    /// known is measured by its coordinates alone.
    /// TODO(unverified): which number (the largest float is given); that
    /// the condition answers as the script function (CK wiki "GetDistance"
    /// names it, and says nothing of spaces); that a city's own worldspace
    /// is not one with the worldspace around it.
    pub(crate) fn distance(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<f32> {
        let from = self.reference(a)?.position;
        let to = self.reference(b)?.position;
        if let (Some(a), Some(b)) = (self.space_of(a), self.space_of(b))
            && a != b
        {
            return Some(f32::MAX);
        }
        let square: f32 = (0..3).map(|i| (from[i] - to[i]).powi(2)).sum();
        Some(square.sqrt())
    }

    /// The interior cell a reference is in, or its worldspace.
    fn space_of(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        let cell = self.parent_cell(id)?;
        match self.world.cell_space(cell)? {
            CellSpace::Exterior { world, .. } => Some(world),
            CellSpace::Interior => Some(cell),
        }
    }

    /// The cell a reference is in now, for whoever asks where someone is:
    /// [`State::parent_cell`], but outdoors the grid cell under its
    /// position (where it walked or was taken, and for one of a
    /// worldspace's persistent cell, which holds the whole world and is
    /// never shown itself). One carried in an inventory is in no cell.
    pub(crate) fn standing_cell(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        if self.inventories.held.contains_key(&id) {
            return None;
        }
        let at = self.reference(id)?.position;
        self.standing_in(id, at)
    }

    /// See [`crate::Runtime::moved_actor`].
    pub(crate) fn moved_actor(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        if id == self.player {
            return None;
        }
        let r = self.reference(id)?;
        let (actor, base, cell, at) = (r.signature == *b"ACHR", r.base, r.cell, r.position);
        let base = base.filter(|_| actor)?;
        let cell = cell?;
        if Some(cell) != self.world.reference_cell(id) {
            return Some(base);
        }
        // A worldspace's persistent cell holds the whole world: there the
        // grid square says where the reference is.
        let persistent = matches!(
            self.world.cell_space(cell),
            Some(CellSpace::Exterior { grid: None, .. })
        );
        let was = self.ref_baseline.get(&id)?.position;
        (persistent && sky_world::grid_of(at[0], at[1]) != sky_world::grid_of(was[0], was[1]))
            .then_some(base)
    }

    /// Whether `actor` is the player in god mode (UESP "Skyrim:Console",
    /// `tgm`): no damage, no magicka or stamina spent, no encumbrance, no
    /// shout cooldown, arrows that do not run out.
    pub(crate) fn is_god(&self, actor: GlobalFormId) -> bool {
        self.god && actor == self.player
    }

    /// Whether the reference has its 3D: the player, or an enabled
    /// reference of a shown cell. One a script moved counts by the cell it
    /// stands in now (in a worldspace's persistent cell, the grid cell of
    /// its position).
    pub(crate) fn has_3d(&mut self, id: GlobalFormId) -> bool {
        if id == self.player {
            return true;
        }
        if self.is_disabled(id) {
            return false;
        }
        if self.reference(id).is_some_and(|r| r.cell.is_none()) {
            return self.loaded_refs.contains(&id);
        }
        self.standing_cell(id)
            .is_some_and(|cell| self.shown_cells.contains(&cell))
    }

    pub(crate) fn load_ref(&mut self, id: GlobalFormId) -> Option<RefState> {
        let order = self.world.load_order();
        let mut leveled = false;
        let loaded = self.world.with_record(id, |info, body| {
            let placed: Option<Placed<'_>> = match &info.signature.0 {
                b"REFR" => Refr::decode(body, false).ok().map(|r| r.0),
                // A placed projectile: a trap's rune.
                b"PGRE" => sky_records::decode_projectile(body).ok(),
                b"ACHR" => Achr::decode(body, false).ok().map(|a| a.0),
                _ => return None,
            };
            let p = placed?;
            leveled = p.leveled_item.is_some();
            let res = |f: sky_records::FormRef| f.resolve(order, info.plugin).ok();
            let place = p.placement.unwrap_or_default();
            let location = |f: Option<sky_records::FormRef>| {
                f.and_then(res).filter(|g| *g != GlobalFormId::NULL)
            };
            Some(RefState {
                signature: info.signature.0,
                base: p.base.and_then(res),
                disabled: info.flags & FLAG_INITIALLY_DISABLED != 0,
                position: place.position,
                angle: place.rotation,
                enable_parent: p
                    .enable_parent
                    .and_then(|e| res(e.parent).map(|g| (g, e.flags & XESP_OPPOSITE != 0))),
                activation_blocked: false,
                locked: p.lock.is_some(),
                lock_level: p.lock.map_or(0, |l| l.level),
                open_state: 0,
                teleport: p.teleport.and_then(|t| {
                    let door = res(t.destination).filter(|g| *g != GlobalFormId::NULL)?;
                    Some((door, t.position, t.rotation))
                }),
                destroyed: false,
                no_favor_allowed: false,
                ignores_friendly_hits: false,
                crime_faction: None,
                starts_dead: info.signature.0 == *b"ACHR" && info.flags & FLAG_STARTS_DEAD != 0,
                dead: info.signature.0 == *b"ACHR" && info.flags & FLAG_STARTS_DEAD != 0,
                beheaded: false,
                editor_location: None,
                persist_location: location(p.persistent_location),
                ref_types: p
                    .location_ref_types
                    .iter()
                    .filter_map(|&f| location(Some(f)))
                    .collect(),
                linked: p
                    .linked_refs
                    .iter()
                    .filter_map(|&(k, r)| location(Some(r)).map(|r| (location(k), r)))
                    .collect(),
                owner: location(p.owner),
                owner_rank: p.owner_rank,
                owner_set: false,
                item_count: p.item_count.and_then(|n| u32::try_from(n).ok()),
                lock_key: p
                    .lock
                    .and_then(|l| res(l.key))
                    .filter(|g| *g != GlobalFormId::NULL),
                lock_leveled: p
                    .lock
                    .is_some_and(|l| l.flags & sky_records::world::LOCK_LEVELED != 0),
                ..RefState::created(info.signature.0, None)
            })
        });
        let loaded = match loaded {
            Some(Ok(Some(mut r))) => {
                if leveled && let Some(roll) = self.placed_roll(id) {
                    r.base = roll.item;
                    r.item_count = Some(roll.count);
                }
                r.open_state = self.initial_open_state(r.base);
                let home = self
                    .world
                    .reference_cell(id)
                    .map(|c| self.grid_cell(c, r.position));
                r.editor_location = home.and_then(|c| self.location_of_cell(c));
                r.persist_location = r
                    .persist_location
                    .filter(|&l| self.form_type(l) == "Location");
                Some(Some(r))
            }
            Some(Ok(None)) => Some(None),
            _ => None,
        };
        match loaded {
            Some(r) => r,
            None if id == self.player => Some(RefState {
                signature: *b"ACHR",
                base: Some(self.player_base),
                disabled: false,
                position: [0.0; 3],
                angle: [0.0; 3],
                cell: None,
                enable_parent: None,
                activation_blocked: false,
                locked: false,
                lock_level: 0,
                open_state: 0,
                teleport: None,
                destroyed: false,
                no_favor_allowed: false,
                ignores_friendly_hits: false,
                crime_faction: None,
                starts_dead: false,
                dead: false,
                beheaded: false,
                editor_location: None,
                persist_location: None,
                ref_types: Vec::new(),
                linked: Vec::new(),
                owner: None,
                owner_rank: None,
                owner_set: false,
                item_count: None,
                lock_key: None,
                lock_leveled: false,
            }),
            _ => None,
        }
    }

    /// What the leveled reference `id` rolled to. A game not yet handed
    /// the world reads what its save kept, and keeps nothing.
    pub(crate) fn placed_roll(
        &mut self,
        id: GlobalFormId,
    ) -> Option<sky_world::placed_rolls::PlacedRoll> {
        if self.level_hold_attached() {
            return self.world.placed_roll(id);
        }
        match self.held_roll(id) {
            Some(r) if r.count > 0 => Some(r),
            kept => {
                let roll = self.world.roll_placed(id, kept.map_or(0, |r| r.generation));
                if roll.is_some() {
                    self.guessed_roll(id);
                }
                roll
            }
        }
    }

    /// Doors and containers start closed; other objects have no open state
    /// (unverified, see the crate docs).
    fn initial_open_state(&mut self, base: Option<GlobalFormId>) -> i32 {
        match base.map(|b| self.form_type(b)) {
            Some("Door" | "Container") => 3,
            _ => 0,
        }
    }

    /// Whether a reference is disabled: its own flag, or its enable
    /// parent's state (inverted for opposite children).
    pub fn is_disabled(&mut self, id: GlobalFormId) -> bool {
        // Picked up: in an inventory, not in the world.
        if self.inventories.held.contains_key(&id) {
            return true;
        }
        let mut cur = id;
        let mut invert = false;
        for _ in 0..MAX_PARENT_DEPTH {
            let Some(r) = self.reference(cur) else {
                // Made at play and taken out of the game: the host, told
                // that it changed, must not show it again.
                return invert ^ (cur.plugin_index() == crate::conditions::CREATED_PLUGIN);
            };
            match r.enable_parent {
                Some((parent, opposite)) => {
                    invert ^= opposite;
                    cur = parent;
                }
                None => return r.disabled ^ invert,
            }
        }
        invert
    }

    // ---------------------------------------------------------- globals

    pub fn global(&mut self, id: GlobalFormId) -> Option<f32> {
        if let Some(v) = self.globals.get(&id) {
            return *v;
        }
        let v = self.global_from_record(id);
        self.globals.insert(id, v);
        v
    }

    /// A global's value without remembering it (for callers that only
    /// have `&self`).
    pub(crate) fn global_peek(&self, id: GlobalFormId) -> Option<f32> {
        match self.globals.get(&id) {
            Some(v) => *v,
            None => self.global_from_record(id),
        }
    }

    fn global_from_record(&self, id: GlobalFormId) -> Option<f32> {
        match self.world.with_record(id, |info, body| {
            (info.signature.0 == *b"GLOB")
                .then(|| {
                    Glob::decode(body, false)
                        .ok()
                        .map(|g| g.value.unwrap_or(0.0))
                })
                .flatten()
        }) {
            Some(Ok(v)) => v,
            _ => None,
        }
    }

    /// Sets a global; false when `id` is not a `GLOB`.
    pub fn set_global(&mut self, id: GlobalFormId, v: f32) -> bool {
        if self.global(id).is_none() {
            return false;
        }
        self.globals.insert(id, Some(v));
        true
    }

    // ----------------------------------------------------- forms by id

    /// `Game.GetForm`: a vanilla runtime FormID back to a form.
    pub fn form_by_legacy_id(&mut self, raw: u32) -> Option<GlobalFormId> {
        if self.legacy_prefixes.is_none() {
            let order = self.world.load_order();
            let map = (0..order.len())
                .filter_map(|i| {
                    order
                        .to_legacy(GlobalFormId::new(i as u32, 0))
                        .map(|p| (p, i))
                })
                .collect();
            self.legacy_prefixes = Some(map);
        }
        let light = raw >> 24 == 0xFE;
        let (prefix, local) = if light {
            (raw & 0xFFFF_F000, raw & 0xFFF)
        } else {
            (raw & 0xFF00_0000, raw & 0x00FF_FFFF)
        };
        let idx = *self.legacy_prefixes.as_ref()?.get(&prefix)?;
        let id = GlobalFormId::new(idx as u32, local);
        self.exists(id).then_some(id)
    }

    /// Keywords (`KWDA`) of a form; a reference has its base's.
    pub fn keywords(&mut self, id: GlobalFormId) -> Vec<GlobalFormId> {
        self.keywords_ref(id).to_vec()
    }

    fn keywords_ref(&mut self, id: GlobalFormId) -> &[GlobalFormId] {
        let id = match self.reference(id).map(|r| r.base) {
            Some(Some(base)) => base,
            _ => id,
        };
        // An item enchanted at play has its base's keywords.
        let id = self.base_item(id);
        let world = &self.world;
        self.keywords.entry(id).or_insert_with(|| {
            let order = world.load_order();
            world
                .with_record(id, |info, body| {
                    Subrecords::new(body.data())
                        .filter_map(Result::ok)
                        .find(|s| s.signature.0 == *b"KWDA")
                        .and_then(|s| decode_form_array(s.data).ok())
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|f| f.resolve(order, info.plugin).ok())
                        .collect::<Vec<_>>()
                })
                .and_then(|r| r.ok())
                .unwrap_or_default()
        })
    }

    /// `HasKeyword`, for scripts, conditions and the engine: the form's own
    /// (a reference has its base's), an actor's race's and those of the
    /// record its template chain gives for "Use Keywords" (CK wiki
    /// "Template Data"), and a spell's effects'.
    ///
    /// The CK wiki's "Race" page gives its keywords to all actors of the
    /// race, but does not name `HasKeyword`, whose pages speak of the base
    /// object. TODO(unverified): that it sees the race's is read off the
    /// masters, where scripts and conditions ask the player for `Vampire`,
    /// which vampire races carry and the player's base lacks.
    ///
    /// "`HasKeyword` - Form" (CK wiki): run on a spell it checks all the
    /// attached magic effects, on a potion or an ingredient it does not.
    /// TODO(unverified): any effect counts, not only the one being applied.
    pub fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        if self.keywords_ref(form).contains(&keyword) {
            return true;
        }
        if let Some(from) = self.actor_facts(form).map(|f| f.keywords_from)
            && self.keywords_ref(from).contains(&keyword)
        {
            return true;
        }
        if let Some(race) = self.actor_race(form) {
            return self.keywords_ref(race).contains(&keyword);
        }
        self.form_type(form) == "Spell" && self.effects_have_keyword(form, keyword)
    }

    /// Whether any effect of the magic item `form` has `keyword`.
    pub(crate) fn effects_have_keyword(
        &mut self,
        form: GlobalFormId,
        keyword: GlobalFormId,
    ) -> bool {
        self.magic_item(form)
            .is_some_and(|i| i.effects.iter().any(|e| e.def.keywords.contains(&keyword)))
    }

    // --------------------------------------------------------- messages

    /// Queue a message, dropping the oldest past [`MAX_MESSAGES`].
    pub fn push_message(&mut self, m: Message) {
        if self.messages.len() >= MAX_MESSAGES {
            self.messages.pop_front();
            self.messages_dropped += 1;
        }
        self.messages.push_back(m);
    }

    pub fn take_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.messages).into()
    }

    /// `OpenUserLog`: false when already open or at [`MAX_USER_LOGS`].
    pub fn open_user_log(&mut self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        if self.user_logs.len() >= MAX_USER_LOGS && !self.user_logs.contains(&name) {
            return false;
        }
        self.user_logs.insert(name)
    }

    // ----------------------------------------------------------- timers

    /// Advance the clocks update registrations count on.
    pub fn advance(&mut self, real: f64, menu_mode: bool, game_hours: f64) {
        if !menu_mode {
            self.clock_real += real;
        }
        self.clock_game += game_hours;
        // A running game: it owns the world's leveling from now on (one
        // that gave it back leaves it alone).
        self.attach_leveling();
        if self.level_hold_attached() {
            self.world.leveling().set_clock(self.clock_game);
        }
        self.apply_cell_resets();
    }

    pub(crate) fn now(&self, game_time: bool) -> f64 {
        if game_time {
            self.clock_game
        } else {
            self.clock_real
        }
    }

    /// `RegisterFor[Single]Update[GameTime]`: one registration per object
    /// (form, alias or effect) and clock, whichever of its scripts made
    /// it; a new one replaces the old. The event goes to all its scripts
    /// (CK wiki "OnUpdate - Form": a fragment's registration is received
    /// by the quest's other scripts too). A repeating
    /// registration with an interval of zero or less only unregisters
    /// (unverified: it is the safe reading, as it would fire every frame).
    pub fn register_update(
        &mut self,
        handle: Handle,
        script: &str,
        game_time: bool,
        after: f64,
        repeat: bool,
    ) {
        self.unregister_update(handle, game_time);
        if repeat && (after.is_nan() || after <= 0.0) {
            return;
        }
        // An effect that ended gets no more updates.
        if let Target::Effect(id) = handle_target(handle)
            && self
                .magic
                .objects
                .get(&id)
                .is_none_or(|o| o.ended.is_some())
        {
            return;
        }
        let after = if after > 0.0 { after } else { 0.0 };
        self.timers.push(Timer {
            handle,
            script: script.to_owned(),
            game_time,
            due: self.now(game_time) + after,
            interval: repeat.then_some(after),
        });
    }

    pub fn unregister_update(&mut self, handle: Handle, game_time: bool) {
        self.timers
            .retain(|t| !(t.handle == handle && t.game_time == game_time));
    }

    /// Timers that are due, as `(object, event)`, rescheduling
    /// repeating ones (one event per check even if several periods passed).
    pub fn due_updates(&mut self) -> Vec<(Handle, &'static str)> {
        let (real, game) = (self.clock_real, self.clock_game);
        let paused = &self.paused;
        let held = self.game_updates_held;
        let mut out = Vec::new();
        // Game-time ones, with when they were due, to go in that order.
        let mut game_due = Vec::new();
        self.timers.retain_mut(|t| {
            if paused.contains(&t.handle) || (held && t.game_time) {
                return true;
            }
            let now = if t.game_time { game } else { real };
            if now < t.due {
                return true;
            }
            if t.game_time {
                game_due.push((t.due, t.handle));
            } else {
                out.push((t.handle, "OnUpdate"));
            }
            match t.interval {
                Some(i) if i > 0.0 => {
                    t.due = now + i;
                    true
                }
                _ => false,
            }
        });
        game_due.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.extend(game_due.into_iter().map(|(_, h)| (h, "OnUpdateGameTime")));
        out
    }

    // ------------------------------------------------------------- misc

    /// xorshift64*: deterministic, seeded per runtime.
    pub fn next_random(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}
