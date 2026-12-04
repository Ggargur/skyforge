//! `sky-runtime`: mutable game state over the record index, VMAD script
//! attachment, new-game quest startup and the core Papyrus natives.
//!
//! # Usage
//!
//! [`Runtime::new`] takes an `Arc<World<'static>>`, a script source (e.g.
//! `scripts/*.pex` from the VFS) and a VM log. [`Runtime::start_new_game`]
//! starts the start-game-enabled quests and attaches the other scripts;
//! then call [`Runtime::update`] every frame. Game state is read with
//! [`Runtime::quest`], [`Runtime::alias_ref`], [`Runtime::is_disabled`],
//! [`Runtime::position`] and [`Runtime::global`]; `Debug` output with
//! [`Runtime::take_messages`]. [`summarize_log`] counts VM errors and the
//! unbound natives scripts called.
//!
//! # Model
//!
//! - Handles: a form or reference is `Handle(GlobalFormId)`; a quest alias
//!   is a tagged index into the runtime's alias table. The player is
//!   `000014` in `Skyrim.esm` ([`player_ref`], [`Runtime::player`]; plugin
//!   0 when `Skyrim.esm` is not loaded).
//! - State lives in one place shared with the natives (references:
//!   enabled, position, angle; quests: running, stage, stages done,
//!   objectives, completed; aliases; global values). Records are read
//!   lazily on first use; nothing is copied up front.
//! - Natives cannot reach the VM, so a native that needs it (a stage
//!   fragment, the scripts of a started quest) queues a command; the
//!   runtime applies commands between VM slices of [`SLICE_OPS`] instructions.
//! - Scripts are attached from `VMAD`: quests (fragment scripts included),
//!   quest aliases (from the quest's fragment section), and references,
//!   which also get their base object's scripts. Auto properties are filled
//!   from VMAD values: forms become objects typed by their record
//!   ([`papyrus_type`]), alias values become alias objects.
//!
//! # Startup
//!
//! 1. Every quest in FormID order: a start-game-enabled quest starts
//!    (aliases filled, its scripts and its aliases' scripts attached, its
//!    start-up stage set); another quest with scripts gets them attached.
//! 2. Every persistent, non-deleted reference with scripts gets them.
//! 3. All VMAD properties are filled, then every attached object gets
//!    `OnInit` (same order), then the start-up stage fragments are queued.
//!
//! # Unverified choices
//!
//! The public docs (CK wiki, UESP) leave these open; each is a guess:
//!
//! - `OnInit`: quest scripts get it at game start; a quest's scripts are
//!   reset (re-attached, `OnInit` again) whenever it starts, except the
//!   first start of a start-game-enabled quest at game start. Alias scripts
//!   are re-attached on every start.
//! - Order at startup: quests in FormID order, then persistent
//!   references; all `OnInit` events before any start-up stage fragment.
//! - `SetStage` on a stopped quest starts it first. A stage that does not
//!   exist in the `QUST`, or one already done without the "allow repeated
//!   stages" flag, is refused (returns false). The current stage is the
//!   last one set.
//! - Log entry conditions are not evaluated: the first log entry of a
//!   stage gives the complete/fail flags, and the stage's VMAD fragment
//!   with the lowest log entry index runs (index 0 when there is one).
//! - `SetStage` returns at once; the fragment runs on its own stack
//!   shortly after. Fragments on one quest still run in order (the
//!   fragment script instance runs one stack at a time).
//! - A shut-down stage stops the quest when its fragment ends.
//! - Stopping a quest clears its aliases and keeps its stages and
//!   objectives. A run-once quest cannot start again.
//! - Alias fills: forced reference, unique actor (the first `ACHR` in
//!   FormID order whose base is that actor; the player base `00000007`
//!   gives the player) and forced location. Other fill types leave the
//!   alias empty and the quest starts anyway (the original would refuse to
//!   start when a non-optional alias fails); they are counted in
//!   [`StartupReport::unfilled_aliases`].
//! - A reference with an enable parent follows the parent (inverted for
//!   "opposite" children) and ignores `Enable`/`Disable` on itself.
//!   `Enable`/`Disable` are instant (the original waits for 3D).
//! - `MoveTo` offsets are in world axes. Angles are degrees in Papyrus and
//!   radians in records.
//! - A reference's scripts are its base object's then its own; a script on
//!   both keeps the base's property values unless the reference sets them.
//!   A script the reference's VMAD marks removed (status 2 or 3) is taken
//!   off the base's list.
//! - Objects handed to scripts are typed by record signature (`REFR` is
//!   `ObjectReference`, `ACHR` is `Actor`, ...), not by the declared type
//!   of the receiving variable.
//! - `Form.GetFormID` returns the vanilla runtime FormID when the load
//!   order fits vanilla limits, else the plugin-local id.
//! - `Utility.RandomInt`/`RandomFloat` use a seeded xorshift64*, so runs
//!   are reproducible.
//! - Update registrations are per script instance and clock: a new
//!   `RegisterFor[Single]Update` from the same script replaces its previous
//!   one, and the event goes to that script (and scripts extending it)
//!   only. `RegisterForUpdate` with an interval of zero or less only
//!   unregisters. Real-time
//!   updates count unpaused time; a repeating update fires at most once
//!   per [`Runtime::update`] however much time passed. Events are sent at
//!   the start of an update, before queued work runs.
//! - `Form.HasKeyword` on a reference checks its base object's `KWDA`
//!   (race and location-ref-type keywords are not considered).
//! - `Debug.OpenUserLog` returns false for a log that is already open or
//!   when [`MAX_USER_LOGS`] are open; `TraceUser` returns false for a log
//!   that is not open.
//! - `Debug` messages wait in a buffer of [`MAX_MESSAGES`] until
//!   [`Runtime::take_messages`]; when it is full the oldest is dropped and
//!   counted ([`Runtime::messages_dropped`]).
//! - At startup every script is attached before any property is filled,
//!   so object properties can be cast to the script types of their targets;
//!   then all `OnInit` events are sent, then start-up stage fragments run.
//!   Function-backed properties are not filled from VMAD (their setters
//!   are not run); they are counted in [`RuntimeStats::unfilled_properties`].

mod error;
mod handle;
mod natives;
pub mod quest;
mod runtime;
pub mod scripts;
mod state;
mod summary;

pub use error::{Error, Result};
pub use handle::{Target, form_handle, papyrus_type, player_base, player_ref};
pub use natives::IMPLEMENTED;
pub use quest::{ObjectiveState, QuestStatus};
pub use runtime::{Runtime, RuntimeStats, StartupReport};
pub use state::{MAX_MESSAGES, MAX_USER_LOGS, Message};
pub use summary::{LogSummary, summarize_log};

/// Instructions the runtime lets the VM run between passes over its
/// command queue.
pub const SLICE_OPS: u64 = 2_000;
