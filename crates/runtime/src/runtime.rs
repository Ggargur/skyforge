//! The runtime: owns the VM and the shared state, attaches scripts and
//! applies the work natives queue.

use crate::actors::Approach;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{
    Handle, NativeCall, ObjRef, ScriptSource, StackId, StackStatus, UpdateStats, Value, Vm, VmLog,
};
use sky_records::quest::AliasKind;
use sky_world::World;

use crate::SLICE_OPS;
use crate::activation::{self, DefaultAction, Facts, Teleport};
use crate::conditions::LocationLists;
use crate::error::Result;
use crate::forms::{EventKind, LeveledAddition};
use crate::handle::{alias_handle, form_handle};
use crate::natives::this_form;
use crate::natives::{self, Shared, lock};
use crate::quest::{QuestDef, QuestStatus};
use crate::scripts::{ScriptAttach, merge, own_scripts};
use crate::state::{Command, Message, State};

/// Record header flags of references.
pub(crate) const FLAG_DELETED: u32 = 0x20;
pub(crate) const FLAG_PERSISTENT: u32 = 0x400;

/// What [`Runtime::reference_loaded`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadedRef {
    /// Scripts attached by this call (0 when they already were).
    pub newly_attached: usize,
    /// Event handlers queued (`OnCellAttach` and `OnLoad`, on the
    /// reference's scripts and those of the aliases holding it).
    pub handlers: usize,
}

/// The step of a package's life ([`Runtime::package_event`]); the value is
/// its bit in the `PACK` `VMAD` fragment flags (xEdit's `wbPACKFragments`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackagePhase {
    Begin = 1,
    End = 2,
    Change = 4,
}

/// `Package.GetOwningQuest()`: the `PACK` `QNAM`, which the fragments
/// that set stages ask for.
pub(crate) fn package_owning_quest(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let owner = st.world.with_record(id, |info, body| {
        use sky_records::RecordView;
        let owner = sky_records::Pack::decode(body, false).ok()?.owner_quest?;
        st.world.load_order().resolve(info.plugin, owner.raw()).ok()
    });
    Ok(match owner {
        Some(Ok(Some(quest))) => st.form_value(quest),
        _ => Value::None,
    })
}

/// What [`Runtime::activate`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Activated {
    /// `OnActivate` handlers queued.
    pub handlers: usize,
    /// The default processing.
    pub action: DefaultAction,
}

/// A reference's position and angles (radians, as in the records).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Placement {
    pub position: [f32; 3],
    pub angle: [f32; 3],
}

/// How often scripts changed the enable state of references.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnableChanges {
    /// `Enable`/`Disable` calls that flipped a state.
    pub flips: usize,
    /// Distinct references flipped.
    pub references: usize,
}

/// Script attachment counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeStats {
    /// Script instances attached (re-attachments on quest restart count).
    pub scripts_attached: usize,
    /// Scripts named by VMAD that could not be loaded or linked, by name.
    pub missing_scripts: BTreeMap<String, usize>,
    /// VMAD properties with no matching auto property on the script.
    pub unfilled_properties: BTreeMap<String, usize>,
    /// Stage fragments started.
    pub fragments_run: usize,
    /// Setters of function-backed properties queued for VMAD values.
    pub setters_run: usize,
}

/// A rune placed in the game's records ([`Runtime::placed_rune`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedRune {
    pub projectile: GlobalFormId,
    pub position: [f32; 3],
    /// Radians, as stored in `DATA`.
    pub angle: [f32; 3],
    /// `XOWN`: a faction or an actor's base.
    pub owner: Option<GlobalFormId>,
}

/// What scripts changed on a reference, for callers (see
/// [`Runtime::reference_info`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefInfo {
    pub no_favor_allowed: bool,
    pub ignores_friendly_hits: bool,
    /// `SetCrimeFaction`; the base's own crime faction is not read.
    pub crime_faction: Option<GlobalFormId>,
    pub destroyed: bool,
    pub locked: bool,
    pub lock_level: u8,
    /// 0 none, 1 open, 2 opening, 3 closed, 4 closing.
    pub open_state: i32,
    /// `GetEditorLocation`.
    pub editor_location: Option<GlobalFormId>,
    /// `BlockActivation` is on: activating it only sends `OnActivate`.
    pub activation_blocked: bool,
}

/// What [`Runtime::start_new_game`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupReport {
    /// `QUST` records in the load order.
    pub quests: usize,
    /// Start-game-enabled quests started.
    pub started: usize,
    /// Start-game-enabled quests that could not start.
    pub not_started: usize,
    /// Persistent references with scripts (own or from the base object).
    pub refs_with_scripts: usize,
    /// Start-game-enabled quests refused because a non-optional alias
    /// could not be filled (counted in `not_started` too).
    pub refused: usize,
    /// Non-optional aliases that could not be filled (each refused start
    /// counts its failed aliases).
    pub unfilled_aliases: usize,
    /// Records that failed to decode.
    pub data_errors: usize,
}

/// Activations to be heard kept until the host takes them.
const MAX_HEARD_ACTIVATIONS: usize = 32;
/// Player teleports a script queued that the host has not taken yet, at
/// most; the oldest is dropped past this.
pub const MAX_QUEUED_TELEPORTS: usize = 8;

/// Furniture activations the host has not taken yet, at most.
const MAX_QUEUED_FURNITURE: usize = 64;

/// Game state plus the Papyrus VM, bound together. See the crate docs.
pub struct Runtime {
    pub(crate) vm: Vm,
    pub(crate) shared: Shared,
    /// Scripts attached per handle by this runtime.
    pub(crate) attached: HashMap<Handle, Vec<String>>,
    /// Running stage and scene fragments; the quest to stop when one ends.
    pub(crate) fragments: Vec<(StackId, Option<GlobalFormId>)>,
    /// Base object scripts, by base.
    pub(crate) base_scripts: HashMap<GlobalFormId, Vec<ScriptAttach>>,
    pub(crate) stats: RuntimeStats,
    /// During startup: work held back until every script is attached.
    pub(crate) deferred: Option<Deferred>,
    /// References known to have no scripts, so a reload skips the lookup.
    pub(crate) scriptless: HashSet<GlobalFormId>,
    /// Real seconds since the deleted references were looked at.
    pub(crate) since_sweep: f64,
    /// Load doors scripts activated for the player, oldest first.
    pub(crate) teleports: VecDeque<Teleport>,
    /// Whom a script's `Activate` had the player talk to, until the host
    /// takes it (the next frame; not saved).
    pub(crate) player_talk: Option<GlobalFormId>,
    /// Furniture somebody other than the player activated, `(actor,
    /// furniture)`, that the host has not seated yet
    /// ([`Runtime::take_furniture_uses`]). The host takes it in the same
    /// frame, so a save never holds one.
    pub(crate) furniture_uses: Vec<(GlobalFormId, GlobalFormId)>,
    /// Activations to be heard ([`Runtime::take_heard_activations`]). Of
    /// the frame: not saved.
    pub(crate) heard_activations: Vec<GlobalFormId>,
}

/// Startup work deferred until every script is attached.
#[derive(Default)]
pub(crate) struct Deferred {
    /// Handles whose properties to fill and that get `OnInit`, in order.
    inits: Vec<(Handle, Vec<ScriptAttach>)>,
    /// Stages set, in order: their log entries are judged and fragments
    /// run once every property is filled.
    stages: Vec<(GlobalFormId, u16)>,
}

impl Runtime {
    /// A runtime over `world`, loading scripts from `source` and logging VM
    /// errors to `log`. The core natives are bound.
    pub fn new(
        world: Arc<World<'static>>,
        source: impl ScriptSource + 'static,
        log: impl VmLog + 'static,
    ) -> Runtime {
        let mut vm = Vm::new(source, log);
        let mut state = State::new(world);
        // Read once here: never in a frame.
        state.actors.settings = crate::actor_values::AvSettings::from_world(&state.world);
        state.actors.friend_hits.settings =
            crate::regard::FriendHitSettings::from_world(&state.world);
        state.magic =
            crate::magic::MagicData::new(crate::magic::MagicSettings::from_world(&state.world));
        state.shouts =
            crate::shouts::ShoutData::new(crate::shouts::ShoutSettings::from_world(&state.world));
        state.crime =
            crate::crime::CrimeData::new(crate::crime::CrimeGold::from_world(&state.world));
        let shared = Arc::new(Mutex::new(state));
        natives::register(&mut vm, &shared);
        // Reads every placed reference: not on the frame of the first lever.
        let world = Arc::clone(&lock(&shared).world);
        std::thread::spawn(move || {
            world.activate_children(GlobalFormId::NULL);
        });
        // The player has no record to read a type from; a missing `Actor`
        // script only matters to casts, so the error is ignored.
        let player = lock(&shared).player;
        let _ = vm.set_native_type(form_handle(player), "Actor");
        Runtime {
            vm,
            shared,
            attached: HashMap::new(),
            fragments: Vec::new(),
            base_scripts: HashMap::new(),
            stats: RuntimeStats::default(),
            deferred: None,
            scriptless: HashSet::new(),
            since_sweep: 0.0,
            teleports: VecDeque::new(),
            player_talk: None,
            furniture_uses: Vec::new(),
            heard_activations: Vec::new(),
        }
    }

    pub fn vm(&self) -> &Vm {
        &self.vm
    }

    pub fn vm_mut(&mut self) -> &mut Vm {
        &mut self.vm
    }

    pub fn stats(&self) -> &RuntimeStats {
        &self.stats
    }

    /// Records that failed to decode when first used.
    pub fn data_errors(&self) -> Vec<String> {
        lock(&self.shared).data_errors.clone()
    }

    // ------------------------------------------------------------ startup

    /// New-game startup: start-game-enabled quests start (aliases filled,
    /// scripts attached with `OnInit`, start-up stage set), the other
    /// quests' scripts are attached and get `OnInit`, then persistent
    /// references with scripts do. Scripts run on the next
    /// [`Runtime::update`] / [`Runtime::run_ops`].
    pub fn start_new_game(&mut self) -> Result<StartupReport> {
        let world = lock(&self.shared).world.clone();
        let mut report = StartupReport::default();
        // Attach everything first so properties can be cast to the script
        // types of their targets, then fill, then OnInit, then fragments.
        self.deferred = Some(Deferred::default());
        let quests = world.ids_with_signature(*b"QUST");
        report.quests = quests.len();
        for &q in &quests {
            let Some(def) = lock(&self.shared).quest_def(q) else {
                continue;
            };
            if def.data.start_game_enabled() {
                if lock(&self.shared).start_quest(q, false) {
                    report.started += 1;
                } else {
                    report.not_started += 1;
                    if lock(&self.shared).refused_quests.contains(&q) {
                        report.refused += 1;
                    }
                    // Like any quest that is not running: scripts attached.
                    if !def.scripts.is_empty() {
                        self.attach_quest(q, &def, false);
                    }
                }
            } else if !def.scripts.is_empty() {
                self.attach_quest(q, &def, false);
            }
            self.apply_commands();
        }
        for &id in world.persistent_references() {
            if self.attach_form(id) > 0 {
                report.refs_with_scripts += 1;
            }
        }
        let d = self.deferred.take().unwrap_or_default();
        for (handle, scripts) in &d.inits {
            self.fill_properties(*handle, scripts);
        }
        for (handle, _) in &d.inits {
            self.vm.send_event(*handle, "OnInit", vec![]);
        }
        for (quest, stage) in d.stages {
            self.stage_set(quest, stage);
        }
        // The race's and the quests' abilities are on the player from the
        // start, not from the first look at the magic menu. What applying
        // them tells the scripts goes to the VM here, so that a save made
        // at once has it.
        {
            let mut st = lock(&self.shared);
            st.warm_magic();
            let player = st.player;
            st.ensure_abilities(player);
        }
        self.apply_commands();
        let mut st = lock(&self.shared);
        // Build the lazy indexes now, on the caller's startup thread, so no
        // frame of the game loop pays for them.
        st.ensure_relationships();
        st.warm_dialogue();
        st.warm_scenes();
        st.warm_story();
        st.refresh_script_values(&self.vm);
        st.warm_ambient();
        st.warm_magic();
        report.unfilled_aliases = st.unfilled_aliases;
        report.data_errors = st.data_errors.len();
        Ok(report)
    }

    /// Attach the VMAD scripts of a form or reference (a reference gets its
    /// base object's scripts too, its own property values winning) and send
    /// `OnInit`. Returns how many scripts were attached; 0 when already done.
    pub fn attach_form(&mut self, id: GlobalFormId) -> usize {
        if self.attached.contains_key(&form_handle(id)) || self.scriptless.contains(&id) {
            return 0;
        }
        let class = lock(&self.shared).form_type(id);
        let scripts = self.form_scripts(id);
        if scripts.is_empty() {
            // An actor with no script of its own is still an `Actor`: one
            // held as an `ObjectReference` casts back (Arvel in his web).
            if class == "Actor" {
                let _ = self.vm.set_native_type(form_handle(id), class);
            }
            self.scriptless.insert(id);
            return 0;
        }
        self.attach_scripts(form_handle(id), Some(class), &scripts, false)
    }

    /// Gives the references scripts just made their scripts, `OnInit`
    /// first: the script that made one uses it as its script type in its
    /// next instruction. Disabled ones too (CK wiki "PlaceAtMe -
    /// ObjectReference": `OnInit` runs on such a one).
    fn attach_made(&mut self) {
        let made = std::mem::take(&mut lock(&self.shared).made);
        for id in made {
            {
                let mut st = lock(&self.shared);
                // As for one that loads: the level is kept before an
                // actor's template is looked at.
                st.attach_leveling();
                if st.level_hold_attached() && st.is_actor(id) {
                    st.world.reference_level(id);
                }
            }
            self.attach_form(id);
        }
    }

    /// The scripts the records give the form or reference `id`: its base
    /// object's, then its own.
    pub(crate) fn form_scripts(&mut self, id: GlobalFormId) -> Vec<ScriptAttach> {
        let (world, base) = {
            let mut st = lock(&self.shared);
            let base = st.reference(id).and_then(|r| r.base);
            (st.world.clone(), base)
        };
        let own = match own_scripts(&world, id) {
            Ok(s) => s,
            Err(e) => {
                lock(&self.shared).data_errors.push(format!("{id:?}: {e}"));
                Vec::new()
            }
        };
        let base_scripts = match base {
            Some(b) => self.base_object_scripts(id, b),
            None => Vec::new(),
        };
        merge(base_scripts, own)
    }

    // ------------------------------------------------------- cell events

    /// A reference's cell was loaded (the reference is now live in the
    /// world): attach its scripts if that was not done yet (`OnInit`
    /// follows), then send `OnCellAttach` and `OnLoad` to its scripts and
    /// to the scripts of the aliases holding it. Update registrations
    /// that waited while it was unloaded resume. Does nothing for a
    /// deleted reference or one that is already loaded.
    pub fn reference_loaded(&mut self, id: GlobalFormId) -> LoadedRef {
        self.reset_scripts();
        let world = lock(&self.shared).world.clone();
        let deleted = world
            .with_record(id, |info, _| info.flags & FLAG_DELETED != 0)
            .and_then(|r| r.ok())
            .unwrap_or(false);
        if deleted || !lock(&self.shared).loaded_refs.insert(id) {
            return LoadedRef::default();
        }
        {
            let mut st = lock(&self.shared);
            st.cell_load_due.insert(id);
            st.paused.remove(&form_handle(id));
            st.breakable_loaded(id);
            // An actor loaded near the player is who it is from now on,
            // and its zone is entered (see [`sky_world::leveling`]).
            st.attach_leveling();
            if st.level_hold_attached() && st.is_actor(id) {
                st.world.reference_level(id);
            }
        }
        let newly_attached = self.attach_form(id);
        self.note_heeding(id);
        let mut handlers = self.send_events(id, &["OnCellAttach"]);
        // After `OnCellAttach` (CK wiki "OnReset - ObjectReference").
        if lock(&self.shared).reset_events.remove(&id) {
            handlers += self.send_events(id, &["OnReset"]);
        }
        handlers += self.sync_3d(id);
        LoadedRef {
            newly_attached,
            handlers,
        }
    }

    /// Every reference of `id`'s cell is in: send `OnCellLoad` to its
    /// scripts and aliases. Once per [`Runtime::reference_loaded`];
    /// returns the handlers queued.
    pub fn reference_cell_loaded(&mut self, id: GlobalFormId) -> usize {
        if !lock(&self.shared).cell_load_due.remove(&id) {
            return 0;
        }
        self.send_events(id, &["OnCellLoad"])
    }

    /// The host is about to show actor `id` with the body its cell was
    /// assembled with, picked at `level`: that is who it is from now on
    /// (see [`sky_world::leveling`]). Does nothing for a level already
    /// kept. Called when the cell is loaded, before anything reads the
    /// actor; [`Runtime::reference_loaded`] then fixes its zone.
    pub fn actor_drawn_at(&self, id: GlobalFormId, level: u16) {
        let mut st = lock(&self.shared);
        st.attach_leveling();
        if st.level_hold_attached() && st.is_actor(id) {
            st.world.keep_level_at(id, level);
        }
    }

    /// A reference's cell was unloaded: send `OnCellDetach` and `OnUnload`
    /// and pause its update registrations. Its script instances and their
    /// variables stay in the VM, so a later [`Runtime::reference_loaded`]
    /// finds the state as it was. Returns the handlers queued; 0 when the
    /// reference was not loaded.
    pub fn reference_unloaded(&mut self, id: GlobalFormId) -> usize {
        if !lock(&self.shared).loaded_refs.remove(&id) {
            return 0;
        }
        lock(&self.shared).cell_load_due.remove(&id);
        lock(&self.shared).breakable_unloaded(id);
        let mut handlers = self.send_events(id, &["OnCellDetach"]);
        if lock(&self.shared).three_d.remove(&id) {
            handlers += self.send_events(id, &["OnUnload"]);
        }
        lock(&self.shared).paused.insert(form_handle(id));
        handlers
    }

    /// `OnLoad`/`OnUnload` follow the 3D, which only an enabled loaded
    /// reference has: sends `OnLoad` when a loaded reference is enabled
    /// and had no 3D, `OnUnload` when it is disabled and had one.
    fn sync_3d(&mut self, id: GlobalFormId) -> usize {
        let (loaded, enabled, has) = {
            let mut st = lock(&self.shared);
            (
                st.loaded_refs.contains(&id),
                !st.is_disabled(id),
                st.three_d.contains(&id),
            )
        };
        match (loaded && enabled, has) {
            (true, false) => {
                lock(&self.shared).three_d.insert(id);
                self.send_events(id, &["OnLoad"])
            }
            (false, true) => {
                lock(&self.shared).three_d.remove(&id);
                self.send_events(id, &["OnUnload"])
            }
            _ => 0,
        }
    }

    /// Enable/Disable calls of scripts reach loaded references as
    /// `OnLoad`/`OnUnload`. A child of an enable parent is not followed
    /// when only its parent flips (unverified gap).
    fn sync_flipped(&mut self) -> usize {
        let flipped = std::mem::take(&mut lock(&self.shared).flipped);
        flipped.into_iter().map(|id| self.sync_3d(id)).sum()
    }

    /// Whether the reference is between [`Runtime::reference_loaded`] and
    /// [`Runtime::reference_unloaded`].
    pub fn is_reference_loaded(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).loaded_refs.contains(&id)
    }

    /// Sends argument-less events to `form` and the aliases holding it.
    fn send_events(&mut self, form: GlobalFormId, names: &[&str]) -> usize {
        let aliases = lock(&self.shared).aliases_holding(form);
        let handle = form_handle(form);
        if aliases.is_empty() && !self.attached.contains_key(&handle) {
            return 0;
        }
        let mut n = 0;
        for name in names {
            n += self.vm.send_event(handle, name, vec![]);
            for &i in &aliases {
                n += self.vm.send_event(alias_handle(i), name, vec![]);
            }
        }
        n
    }

    /// The default processing, `OnActivate` and `OnOpen`/`OnClose` of one
    /// reference. `blocked` is its `BlockActivation` as it was when a
    /// script called `Activate`; `None` takes it as it stands.
    fn activate_one(
        &mut self,
        target: GlobalFormId,
        activator: Option<GlobalFormId>,
        default_only: bool,
        blocked: Option<bool>,
    ) -> (usize, DefaultAction) {
        let action = self.default_processing(target, default_only, blocked);
        // A plain thing whose default processing ran: an activator's
        // sound. A load door's is the host's where it takes the player.
        if action == DefaultAction::None {
            self.hear_activation(target);
        }
        if let (DefaultAction::UseFurniture, Some(actor)) = (action, activator)
            && actor != self.player()
            && self.furniture_uses.len() < MAX_QUEUED_FURNITURE
        {
            self.furniture_uses.push((actor, target));
        }
        let arg = self.activator_value(activator);
        let handlers = if default_only {
            0
        } else {
            self.send_event(target, "OnActivate", vec![arg.clone()])
        };
        self.open_close_events(target, action, arg);
        (handlers, action)
    }

    /// Activates the references that have `parent` as their activate
    /// parent ([`crate::activate_parents`]), and theirs in turn, each once.
    /// Part of the default processing: the caller's ran, and a child passes
    /// on to its own only when its does.
    fn activate_children(&mut self, parent: GlobalFormId) {
        let mut seen = HashSet::from([parent]);
        let mut next = VecDeque::from([parent]);
        let world = self.world();
        while let Some(by) = next.pop_front() {
            for &(child, delay) in world.activate_children(by) {
                if delay > 0.0 {
                    lock(&self.shared).delay_activation(child, by, delay);
                } else if seen.insert(child)
                    && !self.is_disabled(child)
                    && self.activate_one(child, Some(by), false, None).1.ran()
                {
                    next.push_back(child);
                }
            }
        }
    }

    /// `activator` (the player for the activate key) activates `target`:
    /// the default processing runs (unless `BlockActivation` is on; see
    /// [`DefaultAction`]), then `OnActivate(activator)` goes to the
    /// target's scripts and aliases, then `OnOpen`/`OnClose` when a door
    /// swung. When the default processing ran, the target's activate
    /// children are activated too. A teleport is returned, not applied: moving the player is
    /// the host's job.
    pub fn activate(&mut self, target: GlobalFormId, activator: Option<GlobalFormId>) -> Activated {
        // "Parent Activate Only": not for who activates it directly.
        if self.world().parent_activate_only(target) && !self.is_dead(target) {
            return Activated {
                handlers: 0,
                action: DefaultAction::None,
            };
        }
        let (handlers, action) = self.activate_one(target, activator, false, None);
        if action.ran() {
            self.activate_children(target);
        }
        Activated { handlers, action }
    }

    fn hear_activation(&mut self, target: GlobalFormId) {
        if self.heard_activations.len() < MAX_HEARD_ACTIVATIONS
            && !self.heard_activations.contains(&target)
        {
            self.heard_activations.push(target);
        }
    }

    /// The references activated since the last call that may sound of it:
    /// those with no default processing of their own (activators), and the
    /// load doors a script had the player activate.
    pub fn take_heard_activations(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.heard_activations)
    }

    fn queue_teleport(&mut self, t: Teleport) {
        if self.teleports.len() >= MAX_QUEUED_TELEPORTS {
            self.teleports.pop_front();
        }
        self.teleports.push_back(t);
    }

    /// Who activated furniture since the last call and is to use it, the
    /// default processing of furniture (CK wiki "Activate -
    /// ObjectReference"): `(actor, furniture)`, in order. The player's is
    /// in what [`Runtime::activate`] returns.
    pub fn take_furniture_uses(&mut self) -> Vec<(GlobalFormId, GlobalFormId)> {
        std::mem::take(&mut self.furniture_uses)
    }

    /// The next trip a script gave the player: its `Activate` on a load
    /// door (the activate key returns its own from [`Runtime::activate`])
    /// or its `MoveTo` on the player.
    pub fn take_player_teleport(&mut self) -> Option<Teleport> {
        self.teleports.pop_front()
    }

    /// The talking that a script's `Activate` by the player started, the
    /// default processing of an actor or a talking activator (CK wiki
    /// "Activate - ObjectReference").
    pub fn take_player_talk(&mut self) -> Option<GlobalFormId> {
        self.player_talk.take()
    }

    pub(crate) fn activator_value(&self, activator: Option<GlobalFormId>) -> Value {
        let mut st = lock(&self.shared);
        activator.map_or(Value::None, |a| st.form_value(a))
    }

    /// Decides and applies the default processing of activating `target`.
    fn default_processing(
        &mut self,
        target: GlobalFormId,
        ignore_block: bool,
        blocked: Option<bool>,
    ) -> DefaultAction {
        let mut st = lock(&self.shared);
        let Some(r) = st.reference(target) else {
            return DefaultAction::None;
        };
        let (sig, base) = (r.signature, r.base);
        let mut facts = Facts {
            kind: "Form",
            blocked: blocked.unwrap_or(r.activation_blocked),
            locked: r.locked,
            lock_level: r.lock_level,
            open_state: r.open_state,
            dead: r.dead,
            teleport: r.teleport,
        };
        facts.kind = match &sig {
            b"ACHR" => "Actor",
            _ => base.map_or("Form", |b| st.form_type(b)),
        };
        let (mut action, open) = activation::decide(target, &facts, ignore_block);
        // A tome is not read where it lies: it is picked up.
        if action == DefaultAction::Read && base.is_some_and(|b| st.world.is_spell_tome(b)) {
            action = DefaultAction::PickUp;
        }
        // Nothing is left to harvest.
        if action == DefaultAction::Harvest && st.harvested.contains(&target) {
            action = DefaultAction::None;
        }
        if let Some(state) = open
            && let Some(r) = st.reference(target)
            && r.open_state != state
        {
            r.open_state = state;
            st.note_open_changed(target);
        }
        action
    }

    fn open_close_events(&mut self, target: GlobalFormId, action: DefaultAction, arg: Value) {
        let name = match action {
            DefaultAction::Opened => "OnOpen",
            DefaultAction::Closed => "OnClose",
            _ => return,
        };
        self.send_event(target, name, vec![arg]);
    }

    fn attach_quest(&mut self, q: GlobalFormId, def: &QuestDef, reset: bool) {
        self.attach_scripts(form_handle(q), Some("Quest"), &def.scripts, reset);
    }

    /// Attach `scripts` to `handle`, fill their properties and send
    /// `OnInit`. With `reset`, what this runtime attached before is reset in
    /// place when it is in `scripts` (a script may be running in it, having
    /// started its own quest) and detached otherwise.
    pub(crate) fn attach_scripts(
        &mut self,
        handle: Handle,
        class: Option<&str>,
        scripts: &[ScriptAttach],
        reset: bool,
    ) -> usize {
        if let Some(c) = class {
            // Missing engine scripts only break casts; not fatal.
            let _ = self.vm.set_native_type(handle, c);
        }
        if reset {
            for name in self.attached.remove(&handle).unwrap_or_default() {
                if scripts.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
                    self.vm.reset(handle, &name);
                } else {
                    self.vm.detach(handle, &name);
                }
            }
        }
        let mut attached = Vec::new();
        for s in scripts {
            if self.vm.attach(handle, &s.name).is_err() {
                *self
                    .stats
                    .missing_scripts
                    .entry(s.name.clone())
                    .or_default() += 1;
                continue;
            }
            self.stats.scripts_attached += 1;
            attached.push(s.clone());
        }
        let n = attached.len();
        if n == 0 {
            return 0;
        }
        self.attached
            .entry(handle)
            .or_default()
            .extend(attached.iter().map(|s| s.name.clone()));
        match &mut self.deferred {
            Some(d) => d.inits.push((handle, attached)),
            None => {
                self.fill_properties(handle, &attached);
                self.vm.send_event_first(handle, "OnInit");
            }
        }
        n
    }

    pub(crate) fn fill_properties(&mut self, handle: Handle, scripts: &[ScriptAttach]) {
        for s in scripts {
            for (prop, v) in &s.properties {
                let value = lock(&self.shared).prop_value(v);
                if self.vm.set_property(handle, &s.name, prop, value.clone()) {
                    continue;
                }
                // A function-backed property: run its setter (queued, so it
                // runs before the `OnInit` event sent after all fills).
                if self
                    .vm
                    .set_property_via_setter(handle, &s.name, prop, value)
                    .is_some()
                {
                    self.stats.setters_run += 1;
                } else {
                    *self
                        .stats
                        .unfilled_properties
                        .entry(format!("{}.{prop}", s.name))
                        .or_default() += 1;
                }
            }
        }
    }

    // ----------------------------------------------------------- commands

    /// Runs the fragments of the scenes' scripts and sends their events.
    fn run_scene_work(&mut self) {
        use crate::scenes::SceneWork;
        let work = std::mem::take(&mut lock(&self.shared).scenes.work);
        for w in work {
            match w {
                SceneWork::Event(scene, name) => {
                    self.attach_form(scene);
                    self.send_event(scene, name, vec![]);
                }
                SceneWork::Fragment(scene, (script, function), stop) => {
                    self.attach_form(scene);
                    let obj = ObjRef::new(form_handle(scene), &script);
                    let id = self.vm.call_method(obj, &function, vec![]);
                    self.stats.fragments_run += 1;
                    self.fragments.push((id, stop));
                }
                SceneWork::Completion(scene, (script, function)) => {
                    self.attach_form(scene);
                    let obj = ObjRef::new(form_handle(scene), &script);
                    let id = self.vm.call_method(obj, &function, vec![]);
                    self.stats.fragments_run += 1;
                    self.fragments.push((id, None));
                    lock(&self.shared).scene_held_by(scene, id.0);
                }
            }
        }
    }

    fn apply_commands(&mut self) {
        loop {
            let cmd = lock(&self.shared).commands.pop_front();
            let Some(cmd) = cmd else {
                break;
            };
            match cmd {
                Command::QuestStarted { quest, reset } => self.quest_started(quest, reset),
                Command::PlayerMoved(t) => self.queue_teleport(t),
                Command::RaceSwitched { actor } => {
                    self.send_event(actor, "OnRaceSwitchComplete", vec![]);
                }
                Command::Died { actor, killer } => {
                    lock(&self.shared).story_killed(actor, killer);
                    let arg = self.activator_value(killer);
                    self.send_event(actor, "OnDying", vec![arg.clone()]);
                    self.send_event(actor, "OnDeath", vec![arg]);
                }
                Command::EnteredBleedout { actor } => {
                    self.send_event(actor, "OnEnterBleedout", vec![]);
                }
                Command::Hit {
                    target,
                    attacker,
                    source,
                    power,
                    blocked,
                } => {
                    let aggressor = self.activator_value(attacker);
                    let source = self.activator_value(source);
                    self.send_event(
                        target,
                        "OnHit",
                        vec![
                            aggressor,
                            source,
                            Value::None,
                            Value::Bool(power),
                            Value::Bool(false),
                            Value::Bool(false),
                            Value::Bool(blocked),
                        ],
                    );
                }
                Command::CombatState {
                    actor,
                    target,
                    state,
                } => {
                    let target = self.activator_value(target);
                    self.send_event(
                        actor,
                        "OnCombatStateChanged",
                        vec![target, Value::Int(state)],
                    );
                }
                Command::Activate {
                    target,
                    activator,
                    default_only,
                    blocked,
                } => {
                    let (_, action) = self.activate_one(target, activator, default_only, blocked);
                    if action.ran() {
                        self.activate_children(target);
                    }
                    if action == DefaultAction::Talk
                        && activator.is_some_and(|a| a == self.player())
                    {
                        self.player_talk = Some(target);
                    }
                    if let DefaultAction::Teleport(t) = action {
                        if activator.is_some_and(|a| a == self.player()) {
                            self.queue_teleport(t);
                            self.hear_activation(target);
                        } else {
                            self.vm.host_warning(format!(
                                "Activate of load door {:08X} by {}: moving actors other \
                                 than the player through load doors is not supported",
                                t.door.local_id(),
                                activator.map_or("nobody".to_owned(), |a| format!(
                                    "{:08X}",
                                    a.local_id()
                                )),
                            ));
                        }
                    }
                }
                Command::MagicApplied {
                    target,
                    caster,
                    effect,
                } => {
                    let caster = self.activator_value(caster);
                    let effect = self.activator_value(Some(effect));
                    self.send_event(target, "OnMagicEffectApply", vec![caster, effect]);
                }
                Command::LockChanged { target } => {
                    self.send_event(target, "OnLockStateChanged", Vec::new());
                }
                Command::LocationChanged { actor, from, to } => {
                    self.send_location_change(actor, from, to);
                    lock(&self.shared).story_location_change(actor, from, to);
                }
                Command::Translation { reference, event } => {
                    self.send_events(reference, &[event]);
                }
                Command::CellMoved {
                    reference,
                    attached,
                } => self.send_cell_moved(reference, attached),
                Command::StageSet { quest, stage } => match &mut self.deferred {
                    Some(d) => d.stages.push((quest, stage)),
                    None => self.stage_set(quest, stage),
                },
            }
        }
        // The quests they started are set up: their callers go on.
        let started = std::mem::take(&mut lock(&self.shared).start_waiting);
        for (stack, result) in started {
            self.vm.resume(stack, result);
        }
    }

    /// Sends event `name` to the scripts of `form`, then to the scripts of
    /// every alias that holds it (a reference alias holding a reference, a
    /// location alias holding a location), in alias table order. Returns
    /// how many handlers were queued. Update events are not sent this way:
    /// they go to the script that registered.
    pub fn send_event(&mut self, form: GlobalFormId, name: &str, args: Vec<Value>) -> usize {
        let aliases = lock(&self.shared).aliases_holding(form);
        let mut n = self.vm.send_event(form_handle(form), name, args.clone());
        for i in aliases {
            n += self.vm.send_event(alias_handle(i), name, args.clone());
        }
        n
    }

    /// A stage was set: every log entry (the Creation Kit's "stage item")
    /// whose conditions pass runs its fragment and gives its complete and
    /// fail flags, in the record's order (CK wiki "Quest Stages Tab"). A
    /// stage without entries runs the fragment of entry 0.
    ///
    /// All conditions are judged before the first fragment runs.
    /// TODO(unverified): the page does not say; no stage of the masters was
    /// found where an earlier item's fragment changes what a later item's
    /// conditions read.
    fn stage_set(&mut self, quest: GlobalFormId, stage: u16) {
        let (fragments, stop) = {
            let mut st = lock(&self.shared);
            let Some(def) = st.quest_def(quest) else {
                return;
            };
            let Some(sd) = def.stage(stage) else {
                return;
            };
            let stop = crate::quest::is_shut_down(sd);
            // Set in a run that was reset before the stage's work came up:
            // the fragments run, the new run takes no flags or log.
            let current = st.quest_state(quest).stages_done.contains(&stage);
            let passing = st.passing_log_entries(quest, stage, Some(&self.vm));
            if current {
                let entries = || {
                    passing
                        .iter()
                        .filter_map(|&i| Some((i, sd.log_entries.get(i)?)))
                };
                if entries().any(|(_, e)| e.fails_quest()) {
                    st.fail_quest(quest);
                }
                if entries().any(|(_, e)| e.completes_quest()) {
                    st.complete_quest(quest);
                }
                // The journal shows the most recent entry: every passing
                // one with a text goes into the log, the last of them
                // latest. A stage whose passing entries have none keeps
                // the first, so that the log is not empty.
                let texts = entries().any(|(_, e)| e.has_text);
                for (i, _) in entries()
                    .filter(|(_, e)| e.has_text || !texts)
                    .take(if texts { usize::MAX } else { 1 })
                {
                    if let Ok(i) = u16::try_from(i) {
                        st.quest_state(quest).log_entry(stage, i);
                    }
                }
            }
            let runs = |i: usize| {
                if sd.log_entries.is_empty() {
                    i == 0
                } else {
                    passing.binary_search(&i).is_ok()
                }
            };
            let mut fragments: Vec<_> = def
                .fragments
                .iter()
                .filter(|f| f.stage == stage)
                .filter_map(|f| Some((usize::try_from(f.log_entry).ok()?, f)))
                .filter(|&(i, _)| runs(i))
                .collect();
            fragments.sort_by_key(|&(i, _)| i);
            fragments.dedup_by_key(|&mut (i, _)| i);
            let fragments: Vec<_> = fragments
                .iter()
                .map(|(_, f)| (f.script.clone(), f.fragment.clone()))
                .collect();
            (fragments, stop)
        };
        if fragments.is_empty() && stop {
            lock(&self.shared).finish_stop(quest);
        }
        for (script, f) in fragments {
            self.run_fragment(quest, &script, &f, stop);
        }
    }

    fn run_fragment(&mut self, quest: GlobalFormId, script: &str, fragment: &str, stop: bool) {
        let obj = ObjRef::new(form_handle(quest), script);
        let id = self.vm.call_method(obj, fragment, vec![]);
        self.stats.fragments_run += 1;
        self.fragments.push((id, stop.then_some(quest)));
    }

    fn quest_started(&mut self, q: GlobalFormId, reset: bool) {
        let Some(def) = lock(&self.shared).quest_def(q) else {
            return;
        };
        let attached = self.attached.contains_key(&form_handle(q));
        if !attached || reset {
            self.attach_quest(q, &def, true);
        }
        for (alias, scripts) in &def.alias_scripts {
            let slot = {
                let mut st = lock(&self.shared);
                st.alias_slot(q, *alias).map(|i| (i, st.aliases[i].kind))
            };
            let Some((i, kind)) = slot else {
                continue;
            };
            let class = match kind {
                AliasKind::Reference => "ReferenceAlias",
                AliasKind::Location => "LocationAlias",
            };
            self.attach_scripts(alias_handle(i), Some(class), scripts, true);
        }
        self.tell_story(q);
    }

    /// Take the results of finished fragments, stop quests whose last
    /// shut-down stage fragment ended and let the scenes that waited for
    /// one go on.
    fn reap_fragments(&mut self) {
        let mut done = Vec::new();
        self.fragments.retain(|&(id, stop)| {
            let finished = !matches!(
                self.vm.stack_status(id),
                Some(StackStatus::Running | StackStatus::Suspended | StackStatus::Waiting)
            );
            if finished {
                done.push((id, stop));
            }
            !finished
        });
        for (id, stop) in done {
            self.vm.take_result(id);
            // A shut-down stage stops its quest after the last of its
            // fragments.
            if let Some(q) = stop
                && !self.fragments.iter().any(|&(_, s)| s == Some(q))
            {
                lock(&self.shared).stop_after_fragment(q);
            }
        }
        lock(&self.shared).dialogue.fragment_targets.retain(|f| {
            matches!(
                self.vm.stack_status(f.0),
                Some(StackStatus::Running | StackStatus::Suspended | StackStatus::Waiting)
            )
        });
        lock(&self.shared).release_scenes(|id| {
            matches!(
                self.vm.stack_status(StackId(id)),
                Some(StackStatus::Running | StackStatus::Suspended | StackStatus::Waiting)
            )
        });
    }

    fn has_commands(&self) -> bool {
        let st = lock(&self.shared);
        !st.commands.is_empty() || !st.made.is_empty()
    }

    /// Gives the effects that started since the last call their script
    /// objects (`OnEffectStart`), tells those of the effects that ended
    /// (`OnEffectFinish`), and drops the objects of effects that ended a
    /// while ago. Returns how many handlers were queued.
    pub(crate) fn sync_effects(&mut self) -> usize {
        use crate::handle::effect_handle;
        use crate::magic::EFFECT_OBJECT_GRACE;
        let (starts, finishes, drops) = {
            let mut st = lock(&self.shared);
            let now = st.clock_real;
            let due = |t: f64| now - t >= EFFECT_OBJECT_GRACE;
            if st.magic.to_start.is_empty()
                && st.magic.to_finish.is_empty()
                && st.magic.ended.front().is_none_or(|&(_, t)| !due(t))
            {
                return 0;
            }
            let mut starts = Vec::new();
            for id in std::mem::take(&mut st.magic.to_start) {
                let Some(o) = st.magic.objects.get(&id).cloned() else {
                    continue;
                };
                if let Some(def) = st.magic_effect(o.effect) {
                    starts.push((id, o, def));
                }
            }
            let mut finishes = Vec::new();
            for id in std::mem::take(&mut st.magic.to_finish) {
                if let Some(o) = st.magic.objects.get(&id).cloned() {
                    finishes.push((id, o));
                    st.magic.ended.push_back((id, now));
                    // Its updates and animation events stop with it.
                    let h = effect_handle(id);
                    st.timers.retain(|t| t.handle != h);
                    st.forms.registrations.retain(|r| r.0 != h);
                    st.anim.drop_owner(h);
                    st.sight.drop_owner(h);
                }
            }
            let mut drops = Vec::new();
            while st.magic.ended.front().is_some_and(|&(_, t)| due(t)) {
                if let Some((id, _)) = st.magic.ended.pop_front() {
                    st.magic.objects.remove(&id);
                    let h = effect_handle(id);
                    st.timers.retain(|t| t.handle != h);
                    st.forms.registrations.retain(|r| r.0 != h);
                    st.anim.drop_owner(h);
                    st.sight.drop_owner(h);
                    drops.push(h);
                }
            }
            (starts, finishes, drops)
        };
        let mut queued = 0;
        for (id, o, def) in starts {
            let h = effect_handle(id);
            self.attach_scripts(h, Some("ActiveMagicEffect"), &def.scripts, false);
            let args = vec![
                self.activator_value(Some(o.target)),
                self.activator_value(o.caster),
            ];
            queued += self.vm.send_event(h, "OnEffectStart", args);
        }
        for (id, o) in finishes {
            let args = vec![
                self.activator_value(Some(o.target)),
                self.activator_value(o.caster),
            ];
            queued += self
                .vm
                .send_event(effect_handle(id), "OnEffectFinish", args);
        }
        for h in drops {
            for name in self.attached.remove(&h).unwrap_or_default() {
                self.vm.detach(h, &name);
            }
        }
        queued
    }

    // ---------------------------------------------------------- scheduling

    /// Run scripts for up to `budget` of wall time (the original's
    /// `fUpdateBudgetMS` per frame, see [`sky_papyrus::DEFAULT_UPDATE_BUDGET`]).
    pub fn update(&mut self, budget: Duration) -> UpdateStats {
        let start = Instant::now();
        self.run(u64::MAX, Some((start, budget)))
    }

    /// [`Vm::time_natives`].
    pub fn time_natives(&mut self, over: Option<Duration>) {
        self.vm.time_natives(over);
    }

    /// [`Vm::take_slow_natives`].
    pub fn take_slow_natives(&mut self) -> Vec<(String, Duration)> {
        self.vm.take_slow_natives()
    }

    /// Run scripts for up to `max_ops` instructions (deterministic).
    pub fn run_ops(&mut self, max_ops: u64) -> UpdateStats {
        self.run(max_ops, None)
    }

    fn run(&mut self, max_ops: u64, deadline: Option<(Instant, Duration)>) -> UpdateStats {
        let mut total = UpdateStats::default();
        // Before anything of an old run goes on.
        self.reset_scripts();
        let due = lock(&self.shared).due_updates();
        for (handle, event) in due {
            self.vm.send_event(handle, event, vec![]);
        }
        lock(&self.shared).refresh_script_values(&self.vm);
        let waited = lock(&self.shared).due_activations();
        for d in waited {
            let (child, by) = (d.child, Some(d.parent));
            if !self.is_disabled(child) && self.activate_one(child, by, false, None).1.ran() {
                self.activate_children(child);
            }
        }
        let mut first = true;
        loop {
            self.attach_made();
            self.apply_commands();
            self.run_scene_work();
            let mut queued = self.sync_flipped()
                + self.sync_effects()
                + self.sync_inventory()
                + self.sync_destruction();
            self.reap_fragments();
            if total.ops >= max_ops || deadline.is_some_and(|(t, b)| t.elapsed() >= b) {
                break;
            }
            // Sleeping stacks wake once per update: a wait of zero seconds
            // ends at the next update, not at the next slice of this one.
            let slice = SLICE_OPS.min(max_ops - total.ops);
            let s = if std::mem::take(&mut first) {
                self.vm.run_ops(slice)
            } else {
                self.vm.run_ops_resume(slice)
            };
            total.ops += s.ops;
            total.stacks_finished += s.stacks_finished;
            // A native called by a stack costs no instructions, so look at
            // what it flipped before deciding the VM is idle.
            queued += self.sync_flipped()
                + self.sync_effects()
                + self.sync_inventory()
                + self.sync_destruction();
            if s.ops == 0 && queued == 0 && !self.has_commands() {
                self.reap_fragments();
                if !self.has_commands() {
                    break;
                }
            }
        }
        // What scripts asked for, with their variables now to hand.
        let mut st = lock(&self.shared);
        st.refresh_script_values(&self.vm);
        st.start_waiting_scenes(&self.vm);
        drop(st);
        self.sweep_deleted();
        total
    }

    /// Whether a menu that pauses the game is up, as last told to
    /// [`Runtime::advance_time`].
    pub fn menu_mode(&self) -> bool {
        self.vm.menu_mode()
    }

    /// Advance the clocks latent waits count on (see [`Vm::advance_time`]).
    /// Update registrations (`RegisterForUpdate` and friends) count on the
    /// same clocks.
    pub fn advance_time(&mut self, real: Duration, menu_mode: bool, game_hours: f64) {
        // Scripts wait in real seconds (CK wiki "Wait - Utility"): Slow
        // Time slows the world `real` is of, not them. Under a menu that
        // pauses `real` is not slowed.
        let mut st = lock(&self.shared);
        let waited = if menu_mode {
            real
        } else {
            real.div_f32(st.time_rate())
        };
        drop(st);
        self.vm.advance_time(waited, menu_mode, game_hours);
        st = lock(&self.shared);
        st.advance(waited.as_secs_f64(), menu_mode, game_hours);
        // Once a second, what held a deleted reference may have let go.
        self.since_sweep += real.as_secs_f64();
        if self.since_sweep >= 1.0 {
            self.since_sweep = 0.0;
            st.sweep_due = !st.deleting.is_empty();
        }
        if !menu_mode {
            st.update_scenes(real.as_secs_f32().min(60.0), &self.vm);
            st.burn(real.as_secs_f32());
            let moved = st.step_translations(real.as_secs_f64().min(60.0));
            drop(st);
            for (reference, event) in moved {
                self.send_events(reference, &[event]);
            }
            self.sync_destruction();
        }
    }

    // ------------------------------------------------------------- queries

    /// A quest's state; None when `id` is not a quest.
    pub fn quest(&self, id: GlobalFormId) -> Option<QuestStatus> {
        let mut st = lock(&self.shared);
        st.quest_def(id)?;
        Some(QuestStatus::from(&*st.quest_state(id)))
    }

    /// Engine-side `SetStage`; the fragment runs on the next update.
    pub fn set_stage(&mut self, quest: GlobalFormId, stage: i32) -> bool {
        lock(&self.shared).set_stage(quest, stage)
    }

    /// The quest stages set since the last call, oldest first.
    pub fn take_stages_set(&mut self) -> Vec<(GlobalFormId, u16)> {
        std::mem::take(&mut lock(&self.shared).stages_set)
    }

    /// The record index the runtime reads.
    pub fn world(&self) -> Arc<World<'static>> {
        lock(&self.shared).world.clone()
    }

    /// Engine-side `Start`; scripts run on the next update.
    pub fn start_quest(&mut self, quest: GlobalFormId) -> bool {
        lock(&self.shared).start_quest(quest, true)
    }

    /// The reference filling alias `alias` of `quest`.
    pub fn alias_ref(&self, quest: GlobalFormId, alias: u32) -> Option<GlobalFormId> {
        let mut st = lock(&self.shared);
        let i = st.alias_slot(quest, alias)?;
        st.aliases[i].filled
    }

    /// The console's `tgm` for the player ([`Runtime::god`]).
    pub fn set_god(&mut self, on: bool) {
        lock(&self.shared).god = on;
    }

    /// Whether the player is in god mode.
    pub fn god(&self) -> bool {
        lock(&self.shared).god
    }

    /// Whether a reference is disabled (enable parents included).
    pub fn is_disabled(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).is_disabled(id)
    }

    /// `PushActorAway`: the game pushes `target` away from `source` with
    /// `force` ([`crate::magic::MagicEvent::Push`]).
    pub fn push_actor_away(&mut self, source: GlobalFormId, target: GlobalFormId, force: f32) {
        lock(&self.shared).push_actor_away(source, target, force);
    }

    /// `KnockAreaEffect`: the game knocks the actors around `source`
    /// ([`crate::magic::MagicEvent::Knock`]).
    pub fn knock_area(&mut self, source: GlobalFormId, magnitude: f32, radius: f32) {
        lock(&self.shared).knock_area(source, magnitude, radius);
    }

    /// Whether the two stand in one interior or one worldspace.
    pub fn same_space(&self, a: GlobalFormId, b: GlobalFormId) -> bool {
        lock(&self.shared).same_space(a, b)
    }

    /// Disables or enables a reference without an enable parent, as a
    /// script's `Disable` / `Enable` (a summoned creature that goes).
    /// Whether it changed.
    pub fn set_disabled(&mut self, id: GlobalFormId, disabled: bool) -> bool {
        let mut st = lock(&self.shared);
        let flipped = match st.reference(id) {
            Some(r) if r.enable_parent.is_none() && r.disabled != disabled => {
                r.disabled = disabled;
                true
            }
            _ => false,
        };
        if flipped {
            st.note_enable_flip(id);
            if disabled {
                st.scene_idles.forget(id);
            }
        }
        flipped
    }

    /// Whether the actor `id` is dead (started dead or killed by a
    /// script); false for anything that is not an actor.
    pub fn is_dead(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).is_dead(id).unwrap_or(false)
    }

    /// A killmove cut the head off the actor `id` (it dies a moment
    /// later): it is drawn beheaded in any cell, and a save keeps it
    /// (for a corpse). Brought back to life, it has its head again.
    /// Whether that changed anything.
    pub fn note_beheaded(&mut self, id: GlobalFormId) -> bool {
        lock(&self.shared).note_beheaded(id)
    }

    /// Whether the actor `id`'s head was cut off.
    pub fn is_beheaded(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).is_beheaded(id)
    }

    /// A reference's current position and angles; None when `id` is not a
    /// reference.
    pub fn placement(&self, id: GlobalFormId) -> Option<Placement> {
        lock(&self.shared).reference(id).map(|r| Placement {
            position: r.position,
            angle: r.angle,
        })
    }

    /// Where the player stands, set by the host every frame. Not a script
    /// change: it does not show up in [`Runtime::take_changed_references`].
    pub fn set_player_placement(&mut self, position: [f32; 3], angle: [f32; 3]) {
        let mut st = lock(&self.shared);
        let player = st.player;
        if let Some(r) = st.reference(player) {
            r.position = position;
            r.angle = angle;
        }
    }

    /// The cell the player is in, told by the host every frame
    /// (`GetCurrentLocation` and `GetParentCell` of the player, and the
    /// cell of what is dropped by, placed at or moved to it).
    pub fn set_player_cell(&mut self, cell: Option<GlobalFormId>) {
        let mut st = lock(&self.shared);
        let was = std::mem::replace(&mut st.player_cell, cell);
        let player = st.player;
        if let (Some(was), Some(now)) = (was, cell)
            && was != now
            && !std::mem::take(&mut st.player_unplaced)
        {
            let (from, to) = (st.location_of_cell(was), st.location_of_cell(now));
            st.location_changed(player, from, to);
        }
        if cell.is_some()
            && let Some(r) = st.reference(player)
        {
            r.cell = cell;
        }
    }

    /// The hour a script set `GameHour` to since the last call, for the
    /// host's clock to take.
    pub fn take_hour_set(&mut self) -> Option<f32> {
        lock(&self.shared).hour_set.take()
    }

    /// Sets a global variable (the host keeps `GameHour` and friends up to
    /// date); false when `id` is not a global.
    pub fn set_global(&mut self, id: GlobalFormId, value: f32) -> bool {
        lock(&self.shared).set_global(id, value)
    }

    /// References scripts enabled, disabled, moved or turned since the last
    /// call, in FormID order. A child of an enable parent is not listed
    /// when only its parent changed.
    pub fn take_changed_references(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).take_changed()
    }

    /// How often scripts flipped the enable state of references.
    pub fn enable_changes(&self) -> EnableChanges {
        let st = lock(&self.shared);
        EnableChanges {
            flips: st.enable_flips,
            references: st.enable_flipped_refs(),
        }
    }

    /// Moves a reference silently: the host reports where a simulated
    /// body came to rest or moves (`GetPosition` follows it). Not a script
    /// change: it does not show up in [`Runtime::take_changed_references`].
    /// An actor that is in another location by it hears of it
    /// ([`crate::location_events`]). False when `id` is not a reference.
    pub fn set_reference_placement(
        &mut self,
        id: GlobalFormId,
        position: [f32; 3],
        angle: [f32; 3],
    ) -> bool {
        lock(&self.shared).report_place(id, position, angle, None, true)
    }

    /// Puts the reference of a `STAT` back where its record places it,
    /// silently. A save made while physics could push a static holds the
    /// place it was pushed to. False when `id` is no `STAT`'s reference.
    pub fn put_back_static(&mut self, id: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let is_static = st
            .reference(id)
            .and_then(|r| r.base)
            .and_then(|b| st.world.with_record(b, |info, _| info.signature.0))
            .is_some_and(|s| s.is_ok_and(|s| &s == b"STAT"));
        let Some(home) = st.load_ref(id).filter(|_| is_static) else {
            return false;
        };
        st.report_place(id, home.position, home.angle, None, false)
    }

    /// [`Runtime::set_reference_placement`] into `cell` (an interior, or a
    /// cell of a worldspace): the host moved the reference to another
    /// space (an actor its AI sent there). `GetParentCell` and the
    /// reference's space follow. Not a script change.
    pub fn set_reference_location(
        &mut self,
        id: GlobalFormId,
        position: [f32; 3],
        angle: [f32; 3],
        cell: GlobalFormId,
    ) -> bool {
        lock(&self.shared).report_place(id, position, angle, Some(cell), true)
    }

    /// The host places a reference for the first time: as
    /// [`Runtime::set_reference_location`] (`cell` None keeps the cell),
    /// but it was nowhere before, so no change of location is told.
    pub fn place_reference(
        &mut self,
        id: GlobalFormId,
        position: [f32; 3],
        angle: [f32; 3],
        cell: Option<GlobalFormId>,
    ) -> bool {
        lock(&self.shared).report_place(id, position, angle, cell, false)
    }

    /// The base of the actor reference `id` when it is not where its
    /// record has it: moved to another cell, or made at play
    /// (`PlaceAtMe`). Not the player.
    pub fn moved_actor(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).moved_actor(id)
    }

    /// Every [`Runtime::moved_actor`], with its base, in FormID order.
    /// Walks the references touched so far: for a cell change, not a frame.
    pub fn moved_actors(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        let mut st = lock(&self.shared);
        let touched: Vec<GlobalFormId> = st
            .refs
            .iter()
            .filter(|(_, r)| r.as_ref().is_some_and(|r| r.signature == *b"ACHR"))
            .map(|(&id, _)| id)
            .collect();
        let mut out: Vec<_> = touched
            .into_iter()
            .filter_map(|id| Some((id, st.moved_actor(id)?)))
            .collect();
        out.sort_unstable();
        out
    }

    /// The cell a reference is in: where `MoveTo` or
    /// [`Runtime::set_reference_location`] took it, else its record's
    /// cell (a persistent exterior reference's is the worldspace's
    /// persistent cell). None for a form that is not a placed reference.
    pub fn parent_cell(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).parent_cell(id)
    }

    /// References whose open state changed (a script's `SetOpen`, the
    /// default processing of an activation) since the last call, with the
    /// state now (1 open, 3 closed), in FormID order. The host follows a
    /// door's collision with it.
    pub fn take_open_changes(&mut self) -> Vec<(GlobalFormId, i32)> {
        lock(&self.shared).take_open_changes()
    }

    /// Whether `conditions` pass run on `subject` (AI package conditions:
    /// no quest, so alias parameters find nothing).
    pub fn conditions_pass(
        &self,
        subject: GlobalFormId,
        conditions: &[sky_conditions::Cond],
    ) -> bool {
        self.package_conditions_pass(None, subject, conditions)
    }

    /// [`Runtime::conditions_pass`] for the conditions of a package of
    /// `quest` (its owner, or the quest whose alias gave it): alias
    /// parameters name that quest's aliases.
    pub fn package_conditions_pass(
        &self,
        quest: Option<GlobalFormId>,
        subject: GlobalFormId,
        conditions: &[sky_conditions::Cond],
    ) -> bool {
        lock(&self.shared).evaluate(
            quest.unwrap_or(GlobalFormId::NULL),
            conditions,
            Some(subject),
            Some(&self.vm),
        )
    }

    /// `GetLinkedRef(keyword)` of a reference.
    pub fn linked_reference(
        &self,
        id: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        lock(&self.shared).linked_ref(id, keyword)
    }

    /// The AI changed `actor`'s package: the old one ends and changes, the
    /// new one begins ([`Runtime::package_event`]). Returns what was queued.
    pub fn package_changed(
        &mut self,
        actor: GlobalFormId,
        old: Option<GlobalFormId>,
        new: Option<GlobalFormId>,
    ) -> usize {
        let mut n = 0;
        if let Some(p) = old {
            n += self.package_event(actor, PackagePhase::End, p);
            n += self.package_event(actor, PackagePhase::Change, p);
        }
        if let Some(p) = new {
            n += self.package_event(actor, PackagePhase::Begin, p);
        }
        n
    }

    /// `package` of `actor` begins, ends or is changed for another: its
    /// fragment for that runs (with the actor), then `OnPackageStart`,
    /// `OnPackageEnd` or `OnPackageChange` goes to the actor's scripts and
    /// aliases. `GetCurrentPackage` follows. Returns how many were queued.
    ///
    /// TODO(unverified): that the fragment runs before the event.
    pub fn package_event(
        &mut self,
        actor: GlobalFormId,
        phase: PackagePhase,
        package: GlobalFormId,
    ) -> usize {
        let value = {
            let mut st = lock(&self.shared);
            match phase {
                PackagePhase::Begin => {
                    st.actors.packages.insert(actor, package);
                }
                PackagePhase::Change if st.actors.packages.get(&actor) == Some(&package) => {
                    st.actors.packages.remove(&actor);
                }
                _ => {}
            }
            st.form_value(package)
        };
        let name = match phase {
            PackagePhase::Begin => "OnPackageStart",
            PackagePhase::End => "OnPackageEnd",
            PackagePhase::Change => "OnPackageChange",
        };
        self.package_fragment(actor, package, phase) + self.send_event(actor, name, vec![value])
    }

    /// Runs the `VMAD` fragment of a `PACK` for `phase`, if it has one.
    fn package_fragment(
        &mut self,
        actor: GlobalFormId,
        package: GlobalFormId,
        phase: PackagePhase,
    ) -> usize {
        let world = lock(&self.shared).world.clone();
        let read = world.with_record(package, |_, body| {
            let vmad = sky_records::vmad::vmad_of(body).ok()??;
            let sky_records::vmad::Fragments::Package(f) = vmad.fragments.as_ref()? else {
                return None;
            };
            // One fragment per set flag bit, in bit order.
            let bit = phase as u8;
            let at = (f.flags & (bit - 1)).count_ones() as usize;
            let f = (f.flags & bit != 0)
                .then(|| f.fragments.get(at))
                .flatten()?;
            Some((
                f.script.as_str().into_owned(),
                f.fragment.as_str().into_owned(),
            ))
        });
        let Some(Ok(Some((script, fragment)))) = read else {
            return 0;
        };
        self.attach_form(package);
        let arg = self.activator_value(Some(actor));
        let obj = ObjRef::new(form_handle(package), &script);
        let id = self.vm.call_method(obj, &fragment, vec![arg]);
        self.stats.fragments_run += 1;
        self.fragments.push((id, None));
        1
    }

    /// Actors scripts asked to re-evaluate their package
    /// (`EvaluatePackage`) since the last call.
    pub fn take_package_evaluations(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut lock(&self.shared).actors.evaluate)
    }

    /// Drops the AI state of actors that left the loaded cells: their
    /// current package and pending re-evaluations.
    pub fn forget_actor_packages(&mut self, actors: &[GlobalFormId]) {
        if actors.is_empty() {
            return;
        }
        let gone: std::collections::HashSet<_> = actors.iter().copied().collect();
        let mut st = lock(&self.shared);
        for a in &gone {
            st.actors.packages.remove(a);
        }
        st.actors.evaluate.retain(|a| !gone.contains(a));
    }

    /// A reference's current position.
    pub fn position(&self, id: GlobalFormId) -> Option<[f32; 3]> {
        lock(&self.shared).reference(id).map(|r| r.position)
    }

    /// How far apart two references are, as `GetDistance` says it: the
    /// largest number for two that are not in one interior or worldspace.
    pub fn distance(&self, a: GlobalFormId, b: GlobalFormId) -> Option<f32> {
        lock(&self.shared).distance(a, b)
    }

    /// A global variable's current value.
    pub fn global(&self, id: GlobalFormId) -> Option<f32> {
        lock(&self.shared).global(id)
    }

    /// How `faction` regards `other`: 0 neutral, 1 enemy, 2 ally, 3 friend.
    /// None when `faction` is not a faction.
    pub fn faction_reaction(&self, faction: GlobalFormId, other: GlobalFormId) -> Option<u32> {
        lock(&self.shared).faction_reaction(faction, other)
    }

    /// A form list's contents (record entries, then additions by scripts);
    /// None when `id` is not a form list.
    pub fn form_list(&self, id: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        lock(&self.shared).form_list(id)
    }

    /// A location's lists merged over every version of its `LCTN`; None
    /// when `id` is not a location.
    pub fn location_lists(&self, id: GlobalFormId) -> Option<LocationLists> {
        lock(&self.shared).location_lists(id)
    }

    /// Forms scripts added to a leveled list, in order.
    pub fn leveled_additions(&self, id: GlobalFormId) -> Vec<LeveledAddition> {
        lock(&self.shared).leveled_additions(id)
    }

    // ------------------------------------------------------- actor values

    /// An actor value (`GetActorValue`) of the player or a placed actor;
    /// None for anything else.
    pub fn actor_value(&self, id: GlobalFormId, name: &str) -> Option<f32> {
        lock(&self.shared).av_get(id, name)
    }

    /// The maximum of an actor value (no damage).
    pub fn actor_value_max(&self, id: GlobalFormId, name: &str) -> Option<f32> {
        lock(&self.shared).av_max(id, name)
    }

    /// `GetActorValuePercentage`.
    pub fn actor_value_percentage(&self, id: GlobalFormId, name: &str) -> Option<f32> {
        lock(&self.shared).av_percentage(id, name)
    }

    /// `DamageActorValue`; health at 0 kills (or downs) the actor.
    pub fn damage_actor_value(
        &mut self,
        id: GlobalFormId,
        name: &str,
        amount: f32,
    ) -> crate::actor_values::HitOutcome {
        lock(&self.shared).av_damage(id, name, amount)
    }

    /// Stamina paid for an action ([`crate::actor_values`]); returns what
    /// there was of `cost`.
    pub fn spend_stamina(&mut self, id: GlobalFormId, cost: f32) -> f32 {
        lock(&self.shared).spend_stamina(id, cost)
    }

    /// `id` blocked a blow of `damage`, before armor and block.
    pub fn block_stamina(&mut self, id: GlobalFormId, damage: f32) {
        let mut st = lock(&self.shared);
        let cost = st.av_settings().block_cost(damage);
        st.spend_stamina(id, cost);
    }

    /// `dt` seconds of `id` sprinting with `weight` worn.
    pub fn sprint(&mut self, id: GlobalFormId, weight: f32, dt: f32) {
        lock(&self.shared).sprint(id, weight, dt)
    }

    /// `SetActorValue`: the base of an actor value.
    pub fn set_actor_value(&mut self, id: GlobalFormId, name: &str, value: f32) {
        lock(&self.shared).av_set_base(id, name, value)
    }

    /// `RestoreActorValue`.
    pub fn restore_actor_value(&mut self, id: GlobalFormId, name: &str, amount: f32) {
        lock(&self.shared).av_restore(id, name, amount)
    }

    /// The races the player may choose in character creation.
    pub fn playable_races(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).playable_races()
    }

    /// The player's race and whether she is female.
    pub fn player_look(&mut self) -> Option<crate::character::Look> {
        let mut st = lock(&self.shared);
        let player = st.player;
        Some(crate::character::Look {
            race: st.actor_race(player)?,
            female: st.actor_is_female(player)?,
        })
    }

    /// What the player chose in character creation.
    pub fn character(&self) -> crate::character::Character {
        lock(&self.shared).character.clone()
    }

    /// The race and sex the player's body is drawn as, when not the
    /// record's: character creation's, or a switched race.
    pub fn chosen_look(&self) -> Option<crate::character::Look> {
        let mut st = lock(&self.shared);
        let (switched, player) = (st.race_body, st.player);
        match switched {
            Some(race) => Some(crate::character::Look {
                race,
                female: st.actor_is_female(player)?,
            }),
            None => st.character.look,
        }
    }

    /// What character creation chose of the body and head (nothing under
    /// a switched race).
    pub fn player_features(&self) -> sky_world::actors::Features {
        let st = lock(&self.shared);
        // Another race's body takes none of them.
        match st.race_body {
            Some(_) => Default::default(),
            None => st.character.features.clone(),
        }
    }

    /// Each face slider's number, how many places it has and the worn one.
    pub fn face_choices(&mut self) -> Vec<(u8, usize, usize)> {
        let choices = lock(&self.shared).face_choices();
        let count = |(slider, places, at): (u8, Vec<i8>, usize)| (slider, places.len(), at);
        choices.into_iter().map(count).collect()
    }

    /// Moves the face slider `slider` to the place `at`; true when it has
    /// other places now.
    pub fn choose_face(&mut self, slider: u8, at: usize) -> bool {
        lock(&self.shared).choose_face(slider, at)
    }

    /// The preset slider's places and the worn one's.
    pub fn preset_choice(&mut self) -> (usize, usize) {
        lock(&self.shared).preset_choice()
    }

    /// Takes a place of [`Runtime::preset_choice`].
    pub fn choose_preset(&mut self, at: usize) {
        lock(&self.shared).choose_preset(at)
    }

    /// The body's weight, 0..=100.
    pub fn player_weight(&mut self) -> u8 {
        lock(&self.shared).player_weight()
    }

    pub fn set_player_weight(&mut self, weight: u8) {
        lock(&self.shared).character.features.weight = Some(weight.min(100));
    }

    /// What character creation offers the player's race and sex.
    pub fn character_choices(&mut self) -> Vec<crate::character::Choices> {
        lock(&self.shared).character_choices()
    }

    /// Takes one of [`Runtime::character_choices`].
    pub fn choose_feature(&mut self, feature: crate::character::Feature, form: GlobalFormId) {
        lock(&self.shared).choose_feature(feature, form)
    }

    /// The tint sliders: each with its places and the worn one's.
    pub fn tint_choices(&mut self) -> Vec<(crate::character::TintSlot, usize, usize)> {
        lock(&self.shared).tint_choices()
    }

    /// Takes a place of one of [`Runtime::tint_choices`].
    pub fn choose_tint(&mut self, slot: crate::character::TintSlot, at: usize) {
        lock(&self.shared).choose_tint(slot, at)
    }

    /// Character creation's race and sex ([`crate::character`]); true when
    /// either changed, after `OnRaceSwitchComplete` for a new race.
    pub fn set_player_look(&mut self, look: crate::character::Look) -> bool {
        let was = self.player_look();
        let player = self.player();
        let changed = lock(&self.shared).set_player_look(look);
        if changed && was.map(|w| w.race) != Some(look.race) {
            self.send_event(player, "OnRaceSwitchComplete", Vec::new());
        }
        changed
    }

    /// Whether the player is a werewolf or vampire lord
    /// (`Game.SetBeastForm`).
    pub fn beast_form(&self) -> bool {
        lock(&self.shared).race_switch.beast
    }

    /// Whether the player's race takes no weapon or spell (the werewolf).
    pub fn hands_only(&self) -> bool {
        lock(&self.shared).hands_only()
    }

    /// The name of the player's character, cut to what the menu takes.
    pub fn set_player_name(&mut self, name: &str) {
        lock(&self.shared).character.name = name
            .chars()
            .filter(|c| !c.is_control())
            .take(crate::character::MAX_NAME)
            .collect();
    }

    /// Whether `Game.ShowRaceMenu` asked for the menu since the last take.
    pub fn take_race_menu_request(&mut self) -> bool {
        std::mem::take(&mut lock(&self.shared).race_menu)
    }

    /// The actor values of `id`, copied (for saving or inspection).
    pub fn actor_values(&self, id: GlobalFormId) -> Option<crate::actor_values::ActorValues> {
        lock(&self.shared).peek_values(id).cloned()
    }

    /// Takes `amount` of health from `id`, dealt by `attacker` (the
    /// killer, should it die).
    pub fn damage_health(
        &mut self,
        id: GlobalFormId,
        attacker: Option<GlobalFormId>,
        amount: f32,
    ) -> crate::actor_values::HitOutcome {
        lock(&self.shared).damage_health(id, attacker, amount)
    }

    /// A melee hit: `OnHit` to the target's scripts, then the damage (a
    /// kill sends `OnDying` and `OnDeath`).
    pub fn hit(&mut self, h: crate::actor_values::Hit) -> crate::actor_values::HitOutcome {
        lock(&self.shared).hit(h)
    }

    /// Regenerates health, magicka and stamina for `dt` seconds.
    pub fn regenerate(&mut self, dt: f32) {
        lock(&self.shared).regenerate(dt)
    }

    // --------------------------------------------------------------- magic

    /// A spell, enchantment, scroll or potion ([`crate::magic`]).
    pub fn magic_item(&self, id: GlobalFormId) -> Option<Arc<crate::magic::MagicItem>> {
        lock(&self.shared).magic_item(id)
    }

    /// `item` as a dual cast by `caster` (both hands at once), when its
    /// perks allow it (`State::dual_cast_item`).
    pub fn dual_cast_item(
        &self,
        caster: GlobalFormId,
        item: &Arc<crate::magic::MagicItem>,
    ) -> Option<Arc<crate::magic::MagicItem>> {
        lock(&self.shared).dual_cast_item(caster, item)
    }

    /// The game says `actor` casts with both hands at once, or no longer
    /// (`IsDualCasting`).
    pub fn set_dual_casting(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_dual_casting(actor, on);
    }

    /// Whether `actor` casts with both hands at once now.
    pub fn is_dual_casting(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_dual_casting(actor)
    }

    /// How many creatures `caster` keeps summoned with `spell` at once
    /// (`State::summon_limit`).
    pub fn summon_limit(&self, caster: GlobalFormId, spell: GlobalFormId) -> usize {
        lock(&self.shared).summon_limit(caster, spell)
    }

    /// A magic effect (`MGEF`).
    pub fn magic_effect(&self, id: GlobalFormId) -> Option<Arc<crate::magic::EffectDef>> {
        lock(&self.shared).magic_effect(id)
    }

    /// The first magic item with this editor id (reads them all once).
    pub fn find_magic_item(&self, edid: &str) -> Option<Arc<crate::magic::MagicItem>> {
        lock(&self.shared).find_magic_item(edid)
    }

    /// How a spell's projectile (`PROJ`) flies.
    pub fn spell_projectile(
        &self,
        id: GlobalFormId,
    ) -> Option<Arc<sky_world::actors::ProjectileInfo>> {
        lock(&self.shared).spell_projectile(id)
    }

    /// The attacks of `actor`'s race (see
    /// [`sky_world::actors::RaceAttack`]).
    pub fn race_attacks(&self, actor: GlobalFormId) -> Vec<sky_world::actors::RaceAttack> {
        lock(&self.shared).race_attacks(actor)
    }

    /// `actor`'s combat style.
    pub fn combat_style(&self, actor: GlobalFormId) -> Option<sky_records::magic::CombatStyle> {
        lock(&self.shared).combat_style(actor)
    }

    /// The combat style (`CSTY`) `style`.
    pub fn combat_style_record(
        &self,
        style: GlobalFormId,
    ) -> Option<sky_records::magic::CombatStyle> {
        lock(&self.shared).combat_style_record(style)
    }

    /// The `AIDT` of `actor`'s base, or of the template that gives it its
    /// AI data.
    pub fn ai_data(&self, actor: GlobalFormId) -> Option<sky_records::actors::AiData> {
        lock(&self.shared).ai_data(actor)
    }

    /// Whether `actor`'s package allows what `flag` names
    /// ([`sky_records::package::interrupt`]). One with no package may.
    pub fn package_allows(&self, actor: GlobalFormId, flag: u16) -> bool {
        lock(&self.shared).package_allows(actor, flag)
    }

    /// Reads every magic record ahead of time; returns how many items.
    pub fn warm_magic(&mut self) -> usize {
        lock(&self.shared).warm_magic()
    }

    /// The effects of `item` with `caster`'s perks on them, as its card
    /// shows them.
    pub fn shown_effects(
        &self,
        caster: GlobalFormId,
        item: &crate::magic::MagicItem,
    ) -> Vec<crate::magic::ItemEffect> {
        lock(&self.shared).shown_effects(caster, item)
    }

    /// What casting `item` costs `caster` (per second for a concentration
    /// spell).
    pub fn spell_cost(&self, caster: GlobalFormId, item: &crate::magic::MagicItem) -> f32 {
        lock(&self.shared).spell_cost(caster, item)
    }

    /// Takes magicka from `caster` when it has `amount`.
    pub fn spend_magicka(&mut self, caster: GlobalFormId, amount: f32) -> bool {
        lock(&self.shared).spend_magicka(caster, amount)
    }

    /// Puts an item's effects on a target.
    pub fn apply_magic(&mut self, cast: crate::magic::Cast<'_>) -> crate::magic::Applied {
        lock(&self.shared).apply_magic(cast)
    }

    /// Advances the effects on every actor.
    pub fn tick_magic(&mut self, dt: f32) {
        lock(&self.shared).tick_magic(dt)
    }

    /// Whether `weapon` in `actor`'s hands is a spell's.
    pub fn is_bound_weapon(&self, actor: GlobalFormId, weapon: GlobalFormId) -> bool {
        lock(&self.shared).is_bound_weapon(actor, weapon)
    }

    /// How fast the world's clock runs: below 1 under Slow Time.
    pub fn time_rate(&self) -> f32 {
        lock(&self.shared).time_rate()
    }

    /// Whether `ammo` is a bound bow's arrow.
    pub fn is_bound_arrow(&mut self, ammo: GlobalFormId) -> bool {
        lock(&self.shared).is_bound_arrow(ammo)
    }

    /// Which hand `actor`'s cast goes out from; `None` once it has gone.
    pub fn set_cast_hand(&mut self, cast: Option<(GlobalFormId, usize)>) {
        lock(&self.shared).set_cast_hand(cast);
    }

    /// `actor` put its weapons away: its bound ones are dispelled.
    pub fn sheathe_bound(&mut self, actor: GlobalFormId) {
        lock(&self.shared).sheathe_bound(actor)
    }

    // ---------------------------------------------------------- shouts

    /// The `SHOU` `id` ([`crate::shouts`]).
    pub fn shout_def(&self, id: GlobalFormId) -> Option<Arc<crate::shouts::ShoutDef>> {
        lock(&self.shared).shout_def(id)
    }

    /// The `SHOU` with this editor id (any case).
    pub fn find_shout(&self, edid: &str) -> Option<Arc<crate::shouts::ShoutDef>> {
        lock(&self.shared).find_shout(edid)
    }

    /// The game settings of the shout key.
    pub fn shout_settings(&self) -> crate::shouts::ShoutSettings {
        lock(&self.shared).shouts.settings
    }

    /// `IsAllowedToFly` (`SetAllowFlying`, Dragonrend).
    pub fn allowed_to_fly(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).allowed_to_fly(actor)
    }

    /// The marker `actor` is obliged to land at (`SetForcedLandingMarker`).
    pub fn forced_landing_marker(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).forced_landing_marker(actor)
    }

    /// `Game.TeachWord`.
    pub fn teach_word(&mut self, word: GlobalFormId) -> bool {
        lock(&self.shared).teach_word(word)
    }

    /// `Game.UnlockWord`.
    pub fn unlock_word(&mut self, word: GlobalFormId) -> bool {
        lock(&self.shared).unlock_word(word)
    }

    /// Whether the player learned the word.
    pub fn is_word_known(&self, word: GlobalFormId) -> bool {
        lock(&self.shared).is_word_known(word)
    }

    /// The player unlocks a learned word with a dragon soul
    /// ([`crate::shouts`]).
    pub fn unlock_word_with_soul(&mut self, word: GlobalFormId) -> bool {
        lock(&self.shared).unlock_word_with_soul(word)
    }

    /// Puts a power in the voice slot.
    pub fn equip_voice_power(&mut self, actor: GlobalFormId, power: GlobalFormId) -> bool {
        lock(&self.shared).equip_voice_power(actor, power)
    }

    /// The power in the voice slot, when it holds one.
    pub fn voice_power(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).voice_power(actor)
    }

    /// Whether the player can use `power` now (a greater one once a day).
    pub fn power_ready(&self, power: GlobalFormId) -> bool {
        lock(&self.shared).power_ready(power)
    }

    /// The player used `power`.
    pub fn use_power(&mut self, power: GlobalFormId) {
        lock(&self.shared).use_power(power)
    }

    /// Shows the player the text of the game setting `name`.
    pub fn notify_setting(&mut self, name: &'static str) {
        lock(&self.shared).push_message(crate::state::Message::Setting(name))
    }

    /// Empties the voice slot when it holds `held`.
    pub fn unequip_voice(&mut self, actor: GlobalFormId, held: GlobalFormId) -> bool {
        lock(&self.shared).unequip_shout(actor, held)
    }

    /// `ModActorValue`: the permanent modifier.
    pub fn mod_actor_value(&mut self, id: GlobalFormId, name: &str, amount: f32) {
        lock(&self.shared).av_mod(id, name, amount)
    }

    /// Applies the abilities `actor` has, once.
    pub fn ensure_abilities(&mut self, actor: GlobalFormId) {
        lock(&self.shared).ensure_abilities(actor)
    }

    pub fn is_word_unlocked(&self, word: GlobalFormId) -> bool {
        lock(&self.shared).is_word_unlocked(word)
    }

    pub fn add_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        lock(&self.shared).add_shout(actor, shout)
    }

    /// The shouts `actor` has.
    pub fn actor_shouts(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        lock(&self.shared).actor_shouts(actor)
    }

    pub fn equip_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        lock(&self.shared).equip_shout(actor, shout)
    }

    pub fn unequip_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        lock(&self.shared).unequip_shout(actor, shout)
    }

    pub fn equipped_shout(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).equipped_shout(actor)
    }

    /// The words of `shout` `actor` can use.
    pub fn shout_words(&self, actor: GlobalFormId, shout: GlobalFormId) -> usize {
        lock(&self.shared).shout_words(actor, shout)
    }

    /// Seconds `actor`'s voice still needs.
    pub fn voice_recovery(&self, actor: GlobalFormId) -> f32 {
        lock(&self.shared).voice_recovery(actor)
    }

    pub fn set_voice_recovery(&mut self, actor: GlobalFormId, seconds: f32) {
        lock(&self.shared).set_voice_recovery(actor, seconds)
    }

    /// `actor` shouts `words` words of `shout` (see [`crate::shouts`]).
    pub fn shout(
        &mut self,
        actor: GlobalFormId,
        shout: GlobalFormId,
        words: usize,
    ) -> Result<crate::shouts::Shouted, crate::shouts::NoShout> {
        lock(&self.shared).shout(actor, shout, words)
    }

    /// [`Runtime::shout`] of one `actor` need not have: a package's
    /// `Shout` names it.
    pub fn shout_by_order(
        &mut self,
        actor: GlobalFormId,
        shout: GlobalFormId,
        words: usize,
    ) -> Result<crate::shouts::Shouted, crate::shouts::NoShout> {
        lock(&self.shared).shout_by_order(actor, shout, words)
    }

    /// Time passes for the voices.
    pub fn tick_shouts(&mut self, dt: f32) {
        lock(&self.shared).tick_shouts(dt)
    }

    /// The effects on `actor`, oldest first.
    pub fn active_effects(&self, actor: GlobalFormId) -> Vec<crate::magic::ActiveEffect> {
        lock(&self.shared).active_effects(actor).to_vec()
    }

    /// How many wards' build-ups are kept (one per ward up at most).
    pub fn wards_building(&self) -> usize {
        lock(&self.shared).wards_building()
    }

    pub fn has_magic_effect(&self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        lock(&self.shared).has_magic_effect(actor, effect)
    }

    /// Paralysis, calm, fear, frenzy and light on `actor`.
    pub fn magic_flags(&self, actor: GlobalFormId) -> crate::magic::MagicFlags {
        lock(&self.shared).magic_flags(actor)
    }

    /// Cloaks: the actor, the spell it casts on those near, the reach.
    pub fn cloaks(&self) -> Vec<(GlobalFormId, GlobalFormId, f32)> {
        lock(&self.shared).cloaks()
    }

    pub fn dispel_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        lock(&self.shared).dispel_spell(actor, spell)
    }

    pub fn take_magic_events(&mut self) -> Vec<crate::magic::MagicEvent> {
        lock(&self.shared).take_magic_events()
    }

    /// Casts scripts asked for that are not on the caster itself.
    pub fn take_cast_requests(&mut self) -> Vec<crate::magic::CastRequest> {
        lock(&self.shared).take_cast_requests()
    }

    /// `IsOverEncumbered`.
    pub fn is_over_encumbered(&mut self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_over_encumbered(actor)
    }

    /// `HasSpell`.
    pub fn has_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> Option<bool> {
        lock(&self.shared).has_spell(actor, spell)
    }

    /// `RemoveSpell`.
    pub fn remove_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        lock(&self.shared).remove_spell(actor, spell)
    }

    /// `AddSpell`.
    pub fn add_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        lock(&self.shared).add_spell(actor, spell)
    }

    /// The spells `actor` has, in form order.
    pub fn actor_spells(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        lock(&self.shared).actor_spells(actor)
    }

    /// The spell in a hand ([`crate::magic::HAND_LEFT`], `HAND_RIGHT`).
    pub fn equip_spell_by_slot(
        &mut self,
        actor: GlobalFormId,
        hand: usize,
        spell: GlobalFormId,
    ) -> bool {
        lock(&self.shared).equip_spell_by_slot(actor, hand, spell)
    }

    pub fn equipped_spell(&self, actor: GlobalFormId, hand: usize) -> Option<GlobalFormId> {
        lock(&self.shared).equipped_spell(actor, hand)
    }

    pub fn equip_spell(
        &mut self,
        actor: GlobalFormId,
        hand: usize,
        spell: Option<GlobalFormId>,
    ) -> bool {
        lock(&self.shared).equip_spell(actor, hand, spell)
    }

    /// The charge left in `holder`'s `weapon` of `capacity`.
    pub fn weapon_charge(&self, holder: GlobalFormId, weapon: GlobalFormId, capacity: f32) -> f32 {
        lock(&self.shared).weapon_charge(holder, weapon, capacity)
    }

    pub fn use_charge(
        &mut self,
        holder: GlobalFormId,
        weapon: GlobalFormId,
        capacity: f32,
        cost: f32,
    ) -> bool {
        lock(&self.shared).use_charge(holder, weapon, capacity, cost)
    }
    pub fn second_tempers(&self, holder: GlobalFormId) -> BTreeMap<GlobalFormId, u16> {
        lock(&self.shared).second_tempers(holder)
    }
    pub fn hand_charge(
        &self,
        holder: GlobalFormId,
        hand: usize,
        weapon: GlobalFormId,
        capacity: f32,
    ) -> f32 {
        lock(&self.shared).hand_charge(holder, hand, weapon, capacity)
    }
    pub fn use_hand_charge(
        &mut self,
        holder: GlobalFormId,
        hand: usize,
        weapon: GlobalFormId,
        capacity: f32,
        cost: f32,
    ) -> bool {
        lock(&self.shared).use_hand_charge(holder, hand, weapon, capacity, cost)
    }

    /// Puts a poison on `holder`'s weapon for its next hit.
    pub fn poison_weapon(&mut self, holder: GlobalFormId, poison: GlobalFormId) -> bool {
        lock(&self.shared).poison_weapon(holder, poison)
    }

    pub fn poison_of(&self, holder: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).poison_of(holder)
    }

    pub fn take_poison(&mut self, holder: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).take_poison(holder)
    }

    /// What the difficulty does to magic's health damage: dealt by the
    /// player, and taken by it.
    pub fn set_magic_difficulty(&mut self, by_player: f32, to_player: f32) {
        lock(&self.shared).set_magic_difficulty(by_player, to_player)
    }

    // --------------------------------------------------------------- perks

    /// A perk ([`crate::perks`]).
    pub fn perk(&self, id: GlobalFormId) -> Option<Arc<crate::perks::PerkDef>> {
        lock(&self.shared).perk(id)
    }

    /// The first perk with this editor id (reads them all once).
    pub fn find_perk(&self, edid: &str) -> Option<GlobalFormId> {
        lock(&self.shared).find_perk(edid)
    }

    /// `AddPerk`; false when it is not a perk or the actor has it.
    pub fn add_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        lock(&self.shared).add_perk(actor, perk)
    }

    pub fn remove_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        lock(&self.shared).remove_perk(actor, perk)
    }

    pub fn has_perk(&self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        lock(&self.shared).has_perk(actor, perk)
    }

    /// `value` after the entry point effects of `owner`'s perks whose
    /// conditions hold for `tabs` (the forms the entry point's second and
    /// third condition tabs run on).
    pub fn perk_value(
        &self,
        owner: GlobalFormId,
        entry_point: u8,
        value: f32,
        tabs: crate::perks::PerkTabs,
    ) -> f32 {
        lock(&self.shared).perk_value(owner, entry_point, value, tabs)
    }

    /// A number in `0..1` from the game's generator (a critical hit's roll).
    pub fn random_fraction(&self) -> f32 {
        lock(&self.shared).random_fraction()
    }

    /// `State::perk_graph_booleans`.
    pub fn perk_graph_booleans(&self, owner: GlobalFormId) -> Vec<String> {
        lock(&self.shared).perk_graph_booleans(owner)
    }

    /// The spells `owner`'s perks apply at an entry point ("Apply Combat
    /// Hit Spell"...).
    pub fn perk_spells(
        &self,
        owner: GlobalFormId,
        entry_point: u8,
        tabs: crate::perks::PerkTabs,
    ) -> Vec<GlobalFormId> {
        lock(&self.shared).perk_spells(owner, entry_point, tabs)
    }

    // --------------------------------------------------- sneaking, crime

    /// The game says who sneaks, blocks and has detected whom; conditions
    /// and scripts read it back (`IsSneaking`, `GetDetected`...).
    pub fn set_sneaking(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_sneaking(actor, on)
    }

    /// The game says whether the player sprints (`State::set_sprinting`).
    pub fn set_sprinting(&mut self, on: bool) {
        lock(&self.shared).set_sprinting(on)
    }

    pub fn is_sprinting(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_sprinting(actor)
    }

    /// The game says whether the player swims (`IsSwimming`).
    pub fn set_player_swimming(&mut self, on: bool) {
        lock(&self.shared).player_swimming = on;
    }

    pub fn is_player_swimming(&self) -> bool {
        lock(&self.shared).player_swimming
    }

    /// The game says whether `actor` sleeps (`State::set_sleeping`).
    pub fn set_sleeping(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_sleeping(actor, on)
    }

    pub fn is_sleeping(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_sleeping(actor)
    }

    /// The game says who is on furniture and how (`State::set_furniture_users`).
    pub fn set_furniture_users(
        &mut self,
        users: impl IntoIterator<Item = (GlobalFormId, sky_conditions::FurnitureUse)>,
    ) {
        lock(&self.shared).set_furniture_users(users)
    }

    pub fn is_sneaking(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_sneaking(actor)
    }

    /// What the player may do with the living actor `actor`
    /// ([`Approach`]).
    pub fn approach(&self, actor: GlobalFormId) -> Option<Approach> {
        lock(&self.shared).approach(actor)
    }

    pub fn set_blocking(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_blocking(actor, on)
    }

    /// Which type of attack `actor` makes: the attack type keyword of its
    /// race's attack data that `IsAttackType` tests (None once it ends).
    pub fn set_attack_type(&mut self, actor: GlobalFormId, kind: Option<GlobalFormId>) {
        lock(&self.shared).set_attack_type(actor, kind)
    }

    /// Runs `f` with the condition queries of the state (no quest): for
    /// the game to answer some functions itself and leave the rest to
    /// the state.
    pub fn with_queries<R>(&self, f: impl FnOnce(&mut dyn sky_conditions::Queries) -> R) -> R {
        let mut st = lock(&self.shared);
        f(&mut crate::conditions::StateQueries {
            st: &mut st,
            quest: GlobalFormId::NULL,
            vm: Some(&self.vm),
        })
    }

    pub fn set_detected(&mut self, detector: GlobalFormId, target: GlobalFormId, on: bool) {
        lock(&self.shared).set_detected(detector, target, on)
    }

    pub fn detects(&self, detector: GlobalFormId, target: GlobalFormId) -> bool {
        lock(&self.shared).detects(detector, target)
    }

    /// An actor left the loaded area: what it detected is forgotten.
    pub fn forget_detection(&mut self, actor: GlobalFormId) {
        lock(&self.shared).forget_detection(actor)
    }

    /// Whether interior `cell` is private to the player: it is owned,
    /// not public, and not the player's or its faction's.
    pub fn private_cell(&self, cell: GlobalFormId) -> bool {
        lock(&self.shared).private_cell(cell)
    }

    /// Whether entering interior `cell` through `door` is a trespass: a
    /// private cell entered through a locked door, or one just picked
    /// open. Asked once each entry: it uses up the picked door.
    pub fn trespass_in(&self, cell: GlobalFormId, door: Option<GlobalFormId>) -> bool {
        lock(&self.shared).trespass_in(cell, door)
    }

    /// Engine-side `MusicType.Add` (a discovery's music).
    pub fn add_music(&mut self, music: GlobalFormId) {
        lock(&self.shared)
            .sounds
            .push(crate::SoundRequest::MusicAdd(music));
    }

    /// Shows the player a line (as `Debug.Notification`).
    pub fn notify(&mut self, text: String) {
        lock(&self.shared).push_message(crate::state::Message::Notification(text))
    }

    /// Which guard asks for the player's arrest (none once it is over):
    /// `GetAlarmed` holds for it, and it starts talking with its
    /// force-greet topic.
    pub fn set_arresting(&mut self, guard: Option<GlobalFormId>) {
        lock(&self.shared).set_arresting(guard)
    }

    /// The guard that asks for the player's arrest.
    pub fn arresting(&self) -> Option<GlobalFormId> {
        lock(&self.shared).arresting()
    }

    /// Whether a script made `cell` public (`Cell.SetPublic`).
    pub fn made_public(&self, cell: GlobalFormId) -> bool {
        lock(&self.shared).made_public(cell)
    }

    /// Whether the player is where it may not be.
    pub fn set_trespassing(&mut self, on: bool) {
        lock(&self.shared).set_trespassing(on)
    }

    /// `IsTrespassing`: whether `actor` is the player and trespasses.
    pub fn is_trespassing(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_trespassing(actor)
    }

    /// A crime faction's data ([`crate::crime`]).
    pub fn crime_faction(&self, id: GlobalFormId) -> Option<Arc<crate::crime::CrimeFaction>> {
        lock(&self.shared).crime_faction_def(id)
    }

    /// `SetCrimeFaction`.
    pub fn set_crime_faction(&mut self, actor: GlobalFormId, faction: Option<GlobalFormId>) {
        if let Some(r) = lock(&self.shared).reference(actor) {
            r.crime_faction = faction;
        }
    }

    /// `AddToFaction`.
    pub fn add_to_faction(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> bool {
        lock(&self.shared).add_to_faction(actor, faction)
    }

    /// The crime faction of an actor (`SetCrimeFaction`, else its base's).
    pub fn actor_crime_faction(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).actor_crime_faction(actor)
    }

    pub fn is_guard(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_guard(actor)
    }

    /// The first faction with this editor id.
    pub fn find_faction(&self, edid: &str) -> Option<GlobalFormId> {
        lock(&self.shared).find_faction(edid)
    }

    /// The days of the sentence being served, 0 out of jail
    /// (`GetDaysInJail`).
    pub fn days_in_jail(&self) -> u32 {
        lock(&self.shared).days_in_jail()
    }

    /// The player's bounty with a faction.
    pub fn crime_gold(&self, faction: GlobalFormId) -> crate::crime::Bounty {
        lock(&self.shared).crime_gold(faction)
    }

    /// Every bounty the player has, sorted by faction.
    pub fn bounties(&self) -> Vec<(GlobalFormId, crate::crime::Bounty)> {
        lock(&self.shared).bounties()
    }

    /// The factions the player owes a bounty and whether it resists their
    /// arrest, into `out` (cleared first).
    pub fn wanted_into(&self, out: &mut Vec<(GlobalFormId, bool)>) {
        lock(&self.shared).wanted_into(out)
    }

    pub fn mod_crime_gold(&mut self, faction: GlobalFormId, amount: i32, violent: bool) -> bool {
        lock(&self.shared).mod_crime_gold(faction, amount, violent)
    }

    /// The player committed a crime against `victim` that `witnesses`
    /// saw; the faction and the gold added to its bounty.
    pub fn commit_crime(
        &mut self,
        kind: crate::crime::CrimeKind,
        victim: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        lock(&self.shared).commit_crime(kind, victim, witnesses)
    }

    /// Like [`Runtime::commit_crime`], against a faction (trespass).
    pub fn commit_crime_with(
        &mut self,
        kind: crate::crime::CrimeKind,
        faction: GlobalFormId,
        victim: Option<GlobalFormId>,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        lock(&self.shared).commit_crime_with(kind, faction, victim, witnesses)
    }

    pub fn can_pay_crime_gold(&self, faction: GlobalFormId) -> bool {
        lock(&self.shared).can_pay_crime_gold(faction)
    }

    /// The player pays its bounty; the gold paid.
    pub fn pay_crime_gold(&mut self, faction: GlobalFormId) -> u32 {
        lock(&self.shared).pay_crime_gold(faction)
    }

    /// The player goes to jail (`SendPlayerToJail`): its things go to the
    /// faction's chests (`all`: the rest but gold too), and with `real`
    /// it serves the sentence in the cell its marker links to.
    pub fn send_player_to_jail(&mut self, faction: GlobalFormId, all: bool, real: bool) {
        lock(&self.shared).send_player_to_jail(faction, all, real)
    }

    /// The player slept its sentence away: false when it serves none.
    pub fn serve_sentence(&mut self) -> bool {
        lock(&self.shared).serve_sentence()
    }

    /// The player left the jail without serving: false when it serves
    /// none.
    pub fn escape_jail(&mut self) -> bool {
        lock(&self.shared).escape_jail()
    }

    /// The sentence the player serves.
    pub fn sentence(&self) -> Option<crate::crime::Sentence> {
        lock(&self.shared).sentence().cloned()
    }

    /// The interior the player's cell is in (set once it has arrived).
    pub fn set_jail_cell(&mut self, cell: Option<GlobalFormId>) {
        lock(&self.shared).set_jail_cell(cell)
    }

    /// The interior the jail marker leads to, while the sentence has no
    /// cell yet: the one the player is going to.
    pub fn jail_destination(&self) -> Option<GlobalFormId> {
        lock(&self.shared).jail_destination()
    }

    /// The player refuses arrest by `guard`'s faction.
    pub fn resist_arrest(&mut self, guard: GlobalFormId) {
        lock(&self.shared).resist_arrest(guard)
    }

    pub fn resists_arrest(&self, faction: GlobalFormId) -> bool {
        lock(&self.shared).resists_arrest(faction)
    }

    /// The player attacked `actor` first: it may defend itself.
    pub fn note_assaulted(&mut self, actor: GlobalFormId) {
        lock(&self.shared).note_assaulted(actor)
    }

    /// Whether hurting `victim` is a crime at all (not a wild animal).
    pub fn harm_is_crime(&self, victim: GlobalFormId) -> bool {
        lock(&self.shared).harm_is_crime(victim)
    }

    /// Whether `actor` attacks the player on sight (see
    /// `State::attacks_player_on_sight`).
    pub fn attacks_player_on_sight(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).attacks_player_on_sight(actor)
    }

    /// The victims whose murder is to be reported (see
    /// `State::take_murders`).
    pub fn take_murders(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).take_murders()
    }

    pub fn was_assaulted(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).was_assaulted(actor)
    }

    /// What happened to the player's bounties since the last call.
    pub fn take_crime_events(&mut self) -> Vec<crate::crime::CrimeEvent> {
        lock(&self.shared).take_crime_events()
    }

    /// Whether an essential actor is down.
    pub fn is_bleeding_out(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).is_bleeding_out(id)
    }

    /// The race of an actor (the `RNAM` of its base, or of the template
    /// that gives its traits), the player included.
    pub fn actor_race(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).actor_race(actor)
    }

    /// Whether `actor` is female (its traits' `ACBS` flag).
    pub fn actor_is_female(&self, actor: GlobalFormId) -> Option<bool> {
        lock(&self.shared).actor_is_female(actor)
    }

    /// The voice type `actor` speaks with.
    /// Of a speaker that is an object, not an actor (a talking activator, a
    /// marker), whether it is disabled or deleted; None for an actor.
    pub fn object_gone(&self, id: GlobalFormId) -> Option<bool> {
        let mut st = lock(&self.shared);
        (!st.is_actor(id) && id != st.player).then(|| st.is_disabled(id))
    }

    pub fn voice_type(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).voice_type(actor)
    }

    /// Whether an actor bleeds (its base lacks `ACBS` "doesn't bleed").
    pub fn bleeds(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).bleeds(actor)
    }

    /// A misc stat (`Game.QueryStat`; see [`crate::stats`]).
    pub fn query_stat(&self, name: &str) -> i32 {
        lock(&self.shared).query_stat(name)
    }

    /// `Game.IncrementStat` (see [`crate::stats`]).
    pub fn increment_stat(&mut self, name: &str, by: i32) {
        lock(&self.shared).increment_stat(name, by);
    }

    /// Whether a script holds `id` down (`SetNoBleedoutRecovery`).
    pub fn no_bleedout_recovery(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).no_bleedout_recovery(id)
    }

    /// Gives `holder` (the player, or any reference) `count` of `form`;
    /// returns how many were added ([`crate::inventory`]).
    pub fn add_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        lock(&self.shared).add_item(holder, form, count)
    }

    /// What a script's `AddItem` does (form lists, leveled lists, the
    /// player's notice): the console's `additem`.
    pub fn script_add_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) {
        lock(&self.shared).script_add_item(holder, form, count, false);
    }

    /// Takes up to `count` of `form` from `holder`; returns how many.
    pub fn remove_item(&mut self, holder: GlobalFormId, form: GlobalFormId, count: u32) -> u32 {
        lock(&self.shared).remove_item(holder, form, count)
    }

    /// How many of `form` `holder` has.
    pub fn item_count(&self, holder: GlobalFormId, form: GlobalFormId) -> u32 {
        lock(&self.shared).item_count(holder, form)
    }

    /// Marks `form` equipped (or not) on `holder`; false when it has
    /// none. What else that takes off is the game's to decide.
    pub fn set_equipped(&mut self, holder: GlobalFormId, form: GlobalFormId, on: bool) -> bool {
        lock(&self.shared).set_equipped(holder, form, on)
    }

    /// Puts `form` in `holder`'s hand (or empties it); see
    /// [`crate::inventory::Inventory::hands`].
    pub fn set_hand(
        &mut self,
        holder: GlobalFormId,
        hand: usize,
        form: Option<GlobalFormId>,
    ) -> bool {
        lock(&self.shared).set_hand(holder, hand, form)
    }

    /// What the game equipped an NPC with, by hand (its gear is not in
    /// its inventory): scripts and conditions see it.
    pub fn set_held(&mut self, actor: GlobalFormId, hands: [Option<GlobalFormId>; 2]) {
        lock(&self.shared).set_held(actor, hands)
    }

    /// What `actor`'s hands hold: the left hand's form, then the right's.
    pub fn hands_of(&self, actor: GlobalFormId) -> [Option<GlobalFormId>; 2] {
        lock(&self.shared).hands_of(actor)
    }

    /// `GetEquippedItemType(hand)` of `actor`.
    pub fn equipped_item_type(&self, actor: GlobalFormId, hand: usize) -> i32 {
        lock(&self.shared).equipped_item_type(actor, hand)
    }

    /// What `holder` carries and has equipped.
    pub fn inventory(&self, holder: GlobalFormId) -> crate::inventory::Inventory {
        lock(&self.shared).inventory(holder)
    }

    /// A number that changes whenever any inventory does.
    pub fn inventory_revision(&self) -> u64 {
        lock(&self.shared).inventories.revision
    }

    /// The armor, weapons and ammunition `actor` had the last of taken
    /// from it, sorted: what it no longer has on. A living actor that
    /// gets one back is rid of the note; a body keeps it. A trade or a
    /// script's outfit forgets them all, and nothing is noted of the living
    /// one it dressed, which wears what it carries.
    pub fn taken_gear(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let st = lock(&self.shared);
        let forms = st.inventories.taken.get(&actor);
        forms.map_or_else(Vec::new, |f| f.iter().copied().collect())
    }

    /// The dead actors with [`Runtime::taken_gear`], sorted.
    pub fn actors_with_taken_gear(&self) -> Vec<GlobalFormId> {
        let mut st = lock(&self.shared);
        let all: Vec<_> = st.inventories.taken.keys().copied().collect();
        all.into_iter()
            .filter(|&a| st.is_dead(a) == Some(true))
            .collect()
    }

    /// The actors in combat with `target` (whose combat target it is),
    /// in no order.
    pub fn attackers_of(&self, target: GlobalFormId) -> Vec<GlobalFormId> {
        lock(&self.shared).attackers_of(target)
    }

    /// The AI's combat target of `id` (`GetCombatTarget`).
    pub fn combat_target(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).combat_target(id)
    }

    /// The AI tells who `id` fights (None: it stopped); scripts get
    /// `OnCombatStateChanged` on a change.
    pub fn set_combat_target(&mut self, id: GlobalFormId, target: Option<GlobalFormId>) -> bool {
        lock(&self.shared).set_combat_target(id, target)
    }

    /// Scripts' `StartCombat` (Some target) and `StopCombat` (None)
    /// since the last call, oldest first.
    pub fn take_combat_requests(&mut self) -> Vec<(GlobalFormId, Option<GlobalFormId>)> {
        std::mem::take(&mut lock(&self.shared).actors.combat.requests)
    }

    /// How `a` regards `b` by their factions: 0 neutral, 1 enemy, 2 ally,
    /// 3 friend.
    pub fn actor_reaction(&self, a: GlobalFormId, b: GlobalFormId) -> u32 {
        lock(&self.shared).actor_reaction(a, b)
    }

    /// The factions of the player or a placed actor, with ranks.
    pub fn actor_factions(&self, id: GlobalFormId) -> Vec<(GlobalFormId, i8)> {
        lock(&self.shared).actor_factions(id)
    }

    /// Whether anything may shove `actor` (its race's "Not Pushable").
    pub fn actor_is_pushable(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).actor_is_pushable(actor)
    }

    /// Whether `actor` opens doors (its race lacks "Can't Open Doors").
    pub fn actor_opens_doors(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).actor_opens_doors(actor)
    }

    /// Whether `actor` is a person whose head turns to who is near.
    pub fn actor_turns_head(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).actor_turns_head(actor)
    }

    /// Whether `actor` may be knocked down (its race's "No Knockdowns").
    pub fn actor_can_be_knocked_down(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).actor_can_be_knocked_down(actor)
    }

    /// Whether an actor is essential (its base's flag as scripts last set
    /// it, or an alias's): it bleeds out rather than dies.
    pub fn is_essential(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_essential(actor).unwrap_or(false)
    }

    /// Whether `actor`, once dead, comes back when its cell resets (see
    /// [`crate::cell_resets`]).
    pub fn actor_respawns(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).respawns(actor)
    }

    /// Whether an actor is protected: only the player can kill it.
    pub fn is_protected(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_protected(actor).unwrap_or(false)
    }

    /// Whether an actor is a ghost (`Actor.SetGhost`, or its record):
    /// blows and arrows go through it.
    pub fn is_ghost(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_ghost(actor).unwrap_or(false)
    }

    /// Whether blows and arrows go through `actor`: a ghost, or one
    /// ethereal.
    pub fn is_untouchable(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_untouchable(actor)
    }

    /// Whether an actor is invulnerable (`ActorBase.SetInvulnerable`, or
    /// its record).
    pub fn is_invulnerable(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_invulnerable(actor)
    }

    /// `Actor.AllowPCDialogue`.
    pub fn allow_pc_dialogue(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).actors.pc_dialogue.insert(actor, on);
    }

    /// Whether a script marked the location cleared.
    pub fn location_cleared(&self, location: GlobalFormId) -> bool {
        lock(&self.shared).location_cleared(location)
    }

    /// The map markers of the cleared locations.
    pub fn cleared_markers(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).cleared_markers()
    }

    /// Whether the player does not animate on the furniture `furniture`:
    /// its base has the keyword of the default object `AFNP` (xEdit's
    /// `DOBJ`: "Keyword - Activator Furniture No Player"), as levers and
    /// pull chains do. Others still use it.
    pub fn player_stays_off(&mut self, furniture: GlobalFormId) -> bool {
        let Some(keyword) = self.world().default_object(*b"AFNP") else {
            return false;
        };
        let mut st = lock(&self.shared);
        let Some(base) = st.reference(furniture).and_then(|r| r.base) else {
            return false;
        };
        st.has_keyword(base, keyword)
    }

    /// Whether the actor's record keeps it off the stealth meter
    /// ("Doesn't affect stealth meter"): foxes, rabbits, deer.
    pub fn base_off_stealth_meter(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).base_off_stealth_meter(actor)
    }

    /// `Actor.SetNotShowOnStealthMeter`: while not hostile to the player,
    /// the actor does not count on the stealth meter (CK wiki
    /// "SetNotShowOnStealthMeter - Actor"; the host knows who is hostile).
    pub fn set_not_shown_on_stealth_meter(&mut self, actor: GlobalFormId, on: bool) {
        let mut st = lock(&self.shared);
        if on {
            st.actors.off_stealth_meter.insert(actor);
        } else {
            st.actors.off_stealth_meter.remove(&actor);
        }
    }

    /// What `SetNotShowOnStealthMeter` last said of the actor.
    pub fn is_not_shown_on_stealth_meter(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).actors.off_stealth_meter.contains(&actor)
    }

    /// `Actor.SetGhost`.
    pub fn set_ghost(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).actors.ghosts.insert(actor, on);
    }

    /// `ActorBase.SetInvulnerable` for the base of `actor`; false when it
    /// is no actor.
    pub fn set_invulnerable(&mut self, actor: GlobalFormId, on: bool) -> bool {
        let mut st = lock(&self.shared);
        let base = st.actor_base(actor);
        if let Some(base) = base {
            st.actors.invulnerable.insert(base, on);
        }
        base.is_some()
    }

    /// Sets the essential flag of an actor's base, as `SetEssential` on
    /// its `ActorBase`; false when `actor` is not a placed actor.
    pub fn set_essential(&mut self, actor: GlobalFormId, essential: bool) -> bool {
        let mut st = lock(&self.shared);
        let Some(base) = st.actor_base(actor) else {
            return false;
        };
        st.set_base_essential(base, essential);
        true
    }

    /// Kills `actor` (as `Kill`): false when it survives (essential, or
    /// protected and not killed by the player) or was dead already.
    pub fn kill(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        lock(&self.shared).kill(actor, killer)
    }

    /// What a script's `Kill` does with no killer (one that survives it
    /// goes down): the console's `kill`.
    pub fn script_kill(&mut self, actor: GlobalFormId) {
        lock(&self.shared).script_kill(actor, None);
    }

    /// What a script's `Resurrect` does: the console's `resurrect`.
    pub fn resurrect(&mut self, actor: GlobalFormId) {
        lock(&self.shared).resurrect(actor);
    }

    /// Kills `actor` even when essential or protected (a beheaded one);
    /// otherwise as [`Runtime::kill`].
    pub fn kill_outright(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        lock(&self.shared).die(actor, killer)
    }

    /// The form the vanilla runtime FormID `raw` stands for.
    pub fn form_by_legacy_id(&mut self, raw: u32) -> Option<GlobalFormId> {
        lock(&self.shared).form_by_legacy_id(raw)
    }

    /// The variables of the scripts on `quest`, as (script, variable,
    /// value) sorted.
    pub fn quest_variables(&self, quest: GlobalFormId) -> Vec<(String, String, String)> {
        let handle = crate::handle::form_handle(quest);
        let mut out: Vec<_> = (self.vm.variables_of(handle).into_iter())
            .map(|(script, var, v)| (script, var, v.to_string()))
            .collect();
        out.sort();
        out
    }

    /// Perks scripts gave an actor, in order.
    pub fn actor_perks(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        lock(&self.shared).actor_perks(actor)
    }

    /// The rune a `PGRE` reference places: None once it went off, while it
    /// is disabled, and for what is no placed projectile.
    pub fn placed_rune(&self, id: GlobalFormId) -> Option<PlacedRune> {
        let mut st = lock(&self.shared);
        if st.is_disabled(id) {
            return None;
        }
        let r = st.reference(id)?;
        if r.signature != *b"PGRE" || r.destroyed {
            return None;
        }
        Some(PlacedRune {
            projectile: r.base?,
            position: r.position,
            angle: r.angle,
            owner: r.owner,
        })
    }

    /// The rune of `id` went off: kept as destroyed, which a save keeps.
    /// TODO(unverified): whether a cell's reset lays it again; here not.
    pub fn spring_rune(&mut self, id: GlobalFormId) {
        if let Some(r) = lock(&self.shared).reference(id)
            && r.signature == *b"PGRE"
        {
            r.destroyed = true;
        }
    }

    /// What scripts changed on a reference; None when `id` is not one.
    pub fn reference_info(&self, id: GlobalFormId) -> Option<RefInfo> {
        lock(&self.shared).reference(id).map(|r| RefInfo {
            no_favor_allowed: r.no_favor_allowed,
            ignores_friendly_hits: r.ignores_friendly_hits,
            crime_faction: r.crime_faction,
            destroyed: r.destroyed,
            locked: r.locked,
            lock_level: r.lock_level,
            open_state: r.open_state,
            editor_location: r.editor_location,
            activation_blocked: r.activation_blocked,
        })
    }

    /// Whether script `script` on `handle` registered for `kind`.
    pub fn is_registered(&self, handle: Handle, script: &str, kind: EventKind) -> bool {
        lock(&self.shared).is_registered(handle, script, kind)
    }

    /// The forms script `script` on `handle` filters inventory events by.
    pub fn inventory_event_filters(&self, handle: Handle, script: &str) -> Vec<GlobalFormId> {
        lock(&self.shared).inventory_filters(handle, script)
    }

    /// Plays the `SOUN` or `SNDR` `sound` at `source` (unpositioned
    /// without one), as `Sound.Play` would: a game sound (a spell's).
    pub fn play_sound(&mut self, sound: GlobalFormId, source: Option<GlobalFormId>) -> i32 {
        let mut st = lock(&self.shared);
        let instance = st.sounds.new_instance();
        st.sounds.push(crate::SoundRequest::Play {
            instance,
            sound,
            source,
        });
        instance
    }

    /// Stops the sound `instance` of [`Runtime::play_sound`].
    pub fn stop_sound(&mut self, instance: i32) {
        let mut st = lock(&self.shared);
        st.sounds.push(crate::SoundRequest::Stop { instance });
    }

    /// What scripts asked of the sound system since the last take
    /// (`Sound.Play`, `MusicType.Add`, `SoundCategory.Mute`, ...).
    /// A `PlayAndWait` whose play was dropped at the request cap returns
    /// here, so it never waits forever.
    pub fn take_sound_requests(&mut self) -> Vec<crate::SoundRequest> {
        let (requests, dropped) = {
            let mut st = lock(&self.shared);
            (st.sounds.take(), st.sounds.take_dropped_plays())
        };
        for instance in dropped {
            self.sound_finished(instance);
        }
        requests
    }

    /// The host finished (or could not play) a sound instance: a
    /// `PlayAndWait` on it returns true. False when nothing waited.
    pub fn sound_finished(&mut self, instance: i32) -> bool {
        let stack = lock(&self.shared).sounds.finished(instance);
        stack.is_some_and(|s| self.vm.resume(s, Value::Bool(true)))
    }

    /// The behavior graph of `reference` was loaded (`Some`: the events it
    /// knows) or went with its 3D (`None`): its animation event
    /// registrations are dropped, each owner is sent
    /// `OnAnimationEventUnregistered`, and `PlayAnimationAndWait` calls
    /// waiting on it return false (see [`crate::anim_events`]). Returns
    /// the handlers queued.
    pub fn set_animation_graph(
        &mut self,
        reference: GlobalFormId,
        graph: Option<Arc<crate::AnimationGraph>>,
    ) -> usize {
        let (gone, stacks) = lock(&self.shared).anim.set_graph(reference, graph);
        for s in stacks {
            self.vm.resume(s, Value::Bool(false));
        }
        if gone.is_empty() {
            return 0;
        }
        let source = lock(&self.shared).form_value(reference);
        gone.into_iter()
            .map(|(owner, script, event)| {
                self.vm.send_event_to(
                    owner,
                    &script,
                    "OnAnimationEventUnregistered",
                    vec![source.clone(), Value::from(event.as_str())],
                )
            })
            .sum()
    }

    /// Whether any script waits on the animation events of `reference`
    /// (a registration, or a `PlayAnimationAndWait`): the host needs to
    /// pass on its events only then.
    pub fn wants_animation_events(&self, reference: GlobalFormId) -> bool {
        lock(&self.shared).anim.wants(reference)
    }

    /// The events the graph of `reference` raised in its last update, in
    /// order: `OnAnimationEvent(akSource, asEventName)` goes to each
    /// script registered for one, and `PlayAnimationAndWait` calls
    /// waiting for one return true. Returns the handlers queued.
    pub fn animation_events<'a>(
        &mut self,
        reference: GlobalFormId,
        events: impl IntoIterator<Item = &'a str>,
    ) -> usize {
        let (out, woken) = {
            let mut st = lock(&self.shared);
            if !st.anim.wants(reference) {
                return 0;
            }
            st.anim.raised(reference, events)
        };
        for s in woken {
            self.vm.resume(s, Value::Bool(true));
        }
        if out.is_empty() {
            return 0;
        }
        let source = lock(&self.shared).form_value(reference);
        out.into_iter()
            .map(|(owner, script, event)| {
                self.vm.send_event_to(
                    owner,
                    &script,
                    "OnAnimationEvent",
                    vec![source.clone(), Value::from(event.as_str())],
                )
            })
            .sum()
    }

    /// The events a second graph of `reference` raised (the player's
    /// first person one): they end the waits on it, and no registration
    /// hears them ([`Runtime::animation_events`] has those of its own).
    pub fn second_graph_events<'a>(
        &mut self,
        reference: GlobalFormId,
        events: impl IntoIterator<Item = &'a str>,
    ) {
        let mut woken = Vec::new();
        {
            let mut st = lock(&self.shared);
            for e in events {
                st.anim.wake(reference, &e.to_ascii_lowercase(), &mut woken);
            }
        }
        for s in woken {
            self.vm.resume(s, Value::Bool(true));
        }
    }

    /// The `WaitForAnimationEvent` calls on `reference` return false: what
    /// they wait for may be raised by a graph the host does not have.
    pub fn end_event_waits(&mut self, reference: GlobalFormId) {
        for s in lock(&self.shared).anim.take_event_waits(reference) {
            self.vm.resume(s, Value::Bool(false));
        }
    }

    /// Whether the graph of `reference` is loaded and knows `event`.
    pub fn graph_knows(&self, reference: GlobalFormId, event: &str) -> bool {
        lock(&self.shared).anim.knows(reference, event)
    }

    /// The game sends `event` to the graph of `reference`, as a script's
    /// request; nothing where the graph does not know it.
    pub fn send_to_graph(&mut self, reference: GlobalFormId, event: &str) {
        lock(&self.shared).anim.send(reference, event);
    }

    /// Take the events scripts sent to graphs since the last take
    /// (`Debug.SendAnimationEvent`, `PlayAnimation`, `PlayIdle`), oldest
    /// first; at most [`crate::MAX_ANIMATION_REQUESTS`].
    pub fn take_animation_requests(&mut self) -> Vec<crate::AnimationRequest> {
        lock(&self.shared).anim.take()
    }

    /// [`Runtime::take_animation_requests`] for the references `mine`
    /// names; the others stay queued.
    pub fn take_animation_requests_where(
        &mut self,
        mine: impl Fn(GlobalFormId) -> bool,
    ) -> Vec<crate::AnimationRequest> {
        lock(&self.shared).anim.take_where(mine)
    }

    /// The graph of `reference` is at rest and raises nothing more: the
    /// `PlayAnimationAndWait` calls still waiting on it return false, so
    /// that no script hangs on an event the graph did not take.
    ///
    /// TODO(unverified): what the original does with such a wait.
    pub fn end_animation_waits(&mut self, reference: GlobalFormId) {
        for s in lock(&self.shared).anim.take_waits(reference) {
            self.vm.resume(s, Value::Bool(false));
        }
    }

    /// Take the `Debug` messages (traces, notifications, message boxes):
    /// the newest [`crate::MAX_MESSAGES`] since the last take.
    pub fn take_messages(&mut self) -> Vec<Message> {
        lock(&self.shared).take_messages()
    }

    /// Messages dropped so far because nobody took them in time.
    pub fn messages_dropped(&self) -> u64 {
        lock(&self.shared).messages_dropped
    }

    /// The player's reference (`Skyrim.esm:000014`).
    pub fn player(&self) -> GlobalFormId {
        lock(&self.shared).player
    }

    /// Condition functions the evaluator does not know, by name, with how
    /// often each was evaluated (such a condition passes).
    pub fn unknown_condition_functions(&self) -> BTreeMap<String, usize> {
        lock(&self.shared).evaluator.unknown_functions().clone()
    }

    /// How many alias candidates have had their match conditions run.
    pub fn alias_candidates_tried(&self) -> u64 {
        lock(&self.shared).lookups.candidates_tried
    }

    /// For tests that compare: alias fills look at every candidate, as
    /// without the index (`alias_index.rs`).
    #[doc(hidden)]
    pub fn scan_every_alias_candidate(&mut self) {
        lock(&self.shared).lookups.scan_all = true;
    }

    /// Quests that refused to start because a non-optional alias could not
    /// be filled, in order.
    pub fn refused_quests(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).refused_quests.clone()
    }

    /// Non-optional aliases that could not be filled, by fill type.
    pub fn unfilled_aliases_by_fill(&self) -> BTreeMap<&'static str, usize> {
        lock(&self.shared).unfilled_by_fill.clone()
    }

    /// The location filling location alias `alias` of `quest`.
    pub fn alias_location(&self, quest: GlobalFormId, alias: u32) -> Option<GlobalFormId> {
        self.alias_ref(quest, alias)
    }

    /// Every quest the player has a history with: running, completed or
    /// failed, by FormID. A quest reset after a finished run has that run
    /// listed too, after the current one, until the current one is over.
    pub fn journal_quests(&self) -> Vec<(GlobalFormId, QuestStatus)> {
        let st = lock(&self.shared);
        let mut v: Vec<_> = st
            .quests
            .iter()
            .filter(|(_, s)| s.running || s.completed || s.failed)
            .map(|(&id, s)| (id, QuestStatus::from(s)))
            .collect();
        let over = |id| st.quests.get(id).is_some_and(|q| q.completed || q.failed);
        let earlier = st.earlier_runs.iter().filter(|(id, _)| !over(id));
        v.extend(earlier.map(|(&id, r)| (id, QuestStatus::from(r))));
        v.sort_by_key(|(id, _)| *id);
        v
    }

    /// Tracks `quest` or stops tracking it (`SetActive`); only a running
    /// quest can be tracked. Whether it is now.
    pub fn set_quest_active(&mut self, quest: GlobalFormId, active: bool) -> bool {
        let mut st = lock(&self.shared);
        if st.quest_def(quest).is_none() {
            return false;
        }
        st.set_quest_active(quest, active);
        st.quest_state(quest).active
    }

    /// Quests currently running.
    pub fn running_quests(&self) -> Vec<GlobalFormId> {
        let st = lock(&self.shared);
        let mut v: Vec<_> = st
            .quests
            .iter()
            .filter(|(_, s)| s.running)
            .map(|(&id, _)| id)
            .collect();
        v.sort_unstable();
        v
    }

    /// Handles this runtime attached scripts to.
    pub fn attached_handles(&self) -> HashSet<Handle> {
        self.attached.keys().copied().collect()
    }
}
