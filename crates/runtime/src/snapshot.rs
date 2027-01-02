//! Runtime snapshots for save games: the game state scripts changed plus
//! the Papyrus VM ([`sky_papyrus::VmSnapshot`]).
//!
//! [`Runtime::snapshot`] copies the state out as plain data, every list
//! sorted so the same state always gives the same snapshot;
//! [`Runtime::restore`] puts it into a fresh runtime built with
//! [`Runtime::new`] over the same (or a compatible) load order. Encoding,
//! FormID remapping and versioning are `sky-save`'s job.
//!
//! What is kept: quests (stages, objectives, flags, run-once history),
//! the alias table in order (alias handles index it), references whose
//! state differs from their record (enabled, position, angles, cell,
//! lock, open state, dead, destroyed, activation block, favor and
//! friendly-hit flags, crime faction) and every created reference,
//! globals, actors (factions, spells, perks, essential overrides, current
//! package, pending package evaluations, actor values, bleeding out,
//! combat targets), faction reactions, form list and
//! leveled list contents, location keyword data, event registrations and
//! inventory filters, update registrations and their clocks, the random
//! generator, the sky's weather (current, outgoing, transition, override,
//! time to the next change), open user logs, queued runtime commands, running stage
//! fragments, queued player teleports, which scripts this runtime
//! attached where, `PlayAndWait` and `PlayAnimationAndWait` stacks, dialogue (the responses
//! said and when, topics scripts added), inventories (the player's
//! items and what it has equipped, items the game gave other references),
//! and crime (the player's bounties, the crimes behind them with their
//! witnesses, whose arrest it resists, whom it attacked first). Perks are
//! part of an actor's state.
//!
//! What is not: `Debug` messages and sound requests nobody took yet,
//! `StartCombat`/`StopCombat` requests the game has not taken, `OnHit` and
//! `OnCombatStateChanged` events not sent yet, the conversation the
//! player is in (a load ends it), `Say` requests nobody took, the
//! counters ([`crate::RuntimeStats`], enable flips, unknown condition
//! functions), who sneaks, blocks and has detected whom (the game says so
//! again every frame) and caches rebuilt on demand.
//!
//! On restore: nothing is loaded. References that were loaded wait (their
//! update registrations are paused) until the host loads their cells
//! again, which sends `OnCellAttach`/`OnLoad` as on any load. Every
//! restored reference is reported by [`Runtime::take_changed_references`]
//! and [`Runtime::take_open_changes`] so the host shows it as saved. A
//! `PlayAndWait` plays its sound again from the start and returns when it
//! ends; one whose play the snapshot lacks (a save from before plays were
//! kept) returns true at the next [`Runtime::take_sound_requests`]. A
//! `PlayAnimationAndWait` returns false (the graphs start over). A `Say` goes
//! on at once: the line is not said again.

use std::collections::{BTreeSet, HashMap, HashSet};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, RestoreReport, StackId, VmSnapshot};
use sky_records::quest::AliasKind;

use crate::activation::Teleport;
use crate::actor_values::{ActorValues, AvState, CombatData};
use crate::actors::ActorState;
use crate::alias_items::AliasGift;
use crate::conditions::CREATED_PLUGIN;
use crate::forms::{EventKind, LeveledAddition};
use crate::handle::form_handle;
pub use crate::inventory::{InventorySnapshot, ItemsSnapshot};
use crate::natives::lock;
use crate::quest::{EarlierRun, QuestState};
use crate::runtime::Runtime;
use crate::state::{AliasSlot, Command, RefState, State, Timer};

/// A reference's state.
#[derive(Debug, Clone, PartialEq)]
pub struct RefSnapshot {
    pub id: GlobalFormId,
    /// Record signature (`REFR`, `ACHR`); used for created references.
    pub signature: [u8; 4],
    /// Base object; used for created references.
    pub base: Option<GlobalFormId>,
    pub disabled: bool,
    pub position: [f32; 3],
    /// Radians.
    pub angle: [f32; 3],
    pub cell: Option<GlobalFormId>,
    pub activation_blocked: bool,
    pub locked: bool,
    pub lock_level: u8,
    pub open_state: i32,
    pub destroyed: bool,
    pub no_favor_allowed: bool,
    pub ignores_friendly_hits: bool,
    pub crime_faction: Option<GlobalFormId>,
    pub dead: bool,
    /// Dead with its head off.
    pub beheaded: bool,
}

/// One slot of the alias table.
#[derive(Debug, Clone, PartialEq)]
pub struct AliasSnapshot {
    pub quest: GlobalFormId,
    pub id: u32,
    pub location: bool,
    pub name: String,
    pub flags: u32,
    pub filled: Option<GlobalFormId>,
}

/// An actor's mutable state.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorSnapshot {
    pub id: GlobalFormId,
    /// Faction and rank (negative: left the faction).
    pub factions: Vec<(GlobalFormId, i8)>,
    pub spells: Vec<GlobalFormId>,
    /// Perks it has besides those of its records.
    pub perks: Vec<GlobalFormId>,
    /// Perks of its records it lost.
    pub removed_perks: Vec<GlobalFormId>,
}

/// An actor's values ([`crate::actor_values`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ActorValuesSnapshot {
    pub id: GlobalFormId,
    /// By canonical name, sorted.
    pub values: Vec<(String, AvState)>,
    pub bleeding_out: bool,
    /// The health share it gets up at (its override or its class's
    /// `Bleedout Default`).
    pub bleedout_default: f32,
    /// `SetNoBleedoutRecovery`: held down.
    pub no_bleedout_recovery: bool,
    /// Seconds until stamina comes back again.
    pub stamina_wait: f32,
}

/// An update registration.
#[derive(Debug, Clone, PartialEq)]
pub struct TimerSnapshot {
    pub handle: Handle,
    pub script: String,
    pub game_time: bool,
    pub due: f64,
    pub interval: Option<f64>,
}

/// Work queued for the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandSnapshot {
    QuestStarted {
        quest: GlobalFormId,
        reset: bool,
    },
    Died {
        actor: GlobalFormId,
        killer: Option<GlobalFormId>,
    },
    Activate {
        target: GlobalFormId,
        activator: Option<GlobalFormId>,
        default_only: bool,
        /// The target's `BlockActivation` at the call; `None` in a save
        /// from before it was kept.
        blocked: Option<bool>,
    },
    StageSet {
        quest: GlobalFormId,
        stage: u16,
    },
}

/// Everything [`Runtime::restore`] needs. See the module docs.
///
/// The fields are by name, here and wherever they are all listed: a new
/// one goes where it sorts, so that two branches adding one each merge.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuntimeSnapshot {
    /// Actor values of every actor that has them.
    pub actor_values: Vec<ActorValuesSnapshot>,
    pub actors: Vec<ActorSnapshot>,
    pub aliases: Vec<AliasSnapshot>,
    /// The aliases whose reference had their items, and what
    /// ([`crate::alias_items`]), by quest and id.
    pub aliases_gave: Vec<AliasGift>,
    /// `PlayAnimationAndWait` stacks: a load ends them with false.
    pub anim_waiting: Vec<u64>,
    /// `RegisterForAnimationEvent`s, in the order made.
    pub anim_registrations: Vec<crate::anim_events::AnimationRegistration>,
    /// Scripts attached by this runtime, per handle, in attach order.
    pub attached: Vec<(Handle, Vec<String>)>,
    /// Vendor chests' fill days and the player's skill experience.
    pub barter: crate::barter::BarterSnapshot,
    /// The books the player has read.
    pub books: crate::books::BooksSnapshot,
    /// What the player chose in character creation.
    pub character: crate::character::Character,
    /// The player's switched race ([`crate::race_switch`]).
    pub race_switch: crate::race_switch::RaceSwitch,
    /// Actors in a deferred kill ([`crate::deferred_kill`]).
    pub deferred_kills: Vec<crate::deferred_kill::Deferred>,
    pub clock_game: f64,
    /// Unpaused real seconds and game hours update registrations count on.
    pub clock_real: f64,
    /// Actor and its combat target.
    pub combat_targets: Vec<(GlobalFormId, GlobalFormId)>,
    pub commands: Vec<CommandSnapshot>,
    /// What scripts took from the player ([`crate::player_controls`]).
    pub controls: crate::player_controls::ControlsState,
    /// What the player made and learned crafting.
    pub crafting: crate::crafting::CraftingSnapshot,
    /// Created references so far (their ids count up from 1).
    pub created_refs: u32,
    /// The player's bounties and the crimes behind them.
    pub crime: crate::crime::CrimeSnapshot,
    /// Topics scripts added to the player's list (`Topic.Add`).
    pub dialogue_added: Vec<GlobalFormId>,
    /// The exclusive branch speakers are in: (speaker, branch), sorted.
    pub dialogue_entered: Vec<(GlobalFormId, GlobalFormId)>,
    /// Dialogue responses said, with the game hour of the last time.
    pub dialogue_said: Vec<(GlobalFormId, f64)>,
    /// Who may not say which response again: (response, speaker, the game
    /// hour it may from), sorted ([`crate::said_by`]).
    pub dialogue_said_by: Vec<(GlobalFormId, GlobalFormId, f64)>,
    /// Responses said before speakers were kept, by the older save.
    pub dialogue_said_by_all: Vec<GlobalFormId>,
    /// Actors the player talked with.
    pub dialogue_talked: Vec<GlobalFormId>,
    /// Bases whose essential flag scripts set.
    pub essential: Vec<(GlobalFormId, bool)>,
    pub evaluate: Vec<GlobalFormId>,
    /// The player's favourites and hotkeys.
    pub favorites: crate::favorites::FavoritesSnapshot,
    pub form_lists: Vec<(GlobalFormId, Vec<GlobalFormId>)>,
    /// Running stage fragments and the quest each stops when it ends.
    pub fragments: Vec<(u64, Option<GlobalFormId>)>,
    pub globals: Vec<(GlobalFormId, f32)>,
    /// What the player carries and wears, and what the game gave other
    /// references, by holder.
    pub inventories: Vec<InventorySnapshot>,
    pub inventory_filters: Vec<(Handle, String, Vec<GlobalFormId>)>,
    /// Containers filled, picked-up and dropped references.
    pub items: ItemsSnapshot,
    /// Location, keyword, value.
    pub keyword_data: Vec<(GlobalFormId, GlobalFormId, f32)>,
    pub leveled: Vec<(GlobalFormId, Vec<LeveledAddition>)>,
    /// References loaded when the snapshot was taken.
    pub loaded: Vec<GlobalFormId>,
    /// The pick in hand and the locks the player picked.
    pub lockpicking: crate::lockpicking::LockpickSnapshot,
    /// The effects on actors, spells in hands, weapon charges.
    pub magic: crate::magic::MagicSnapshot,
    /// Map markers whose flags differ from their records'.
    pub markers: crate::markers::MarkerSnapshot,
    pub next_sound_instance: i32,
    /// The owners scripts gave references.
    pub owners: crate::owners::OwnerSnapshot,
    /// Actor and the package it runs.
    pub packages: Vec<(GlobalFormId, GlobalFormId)>,
    /// Objects whose update registrations wait for a reload.
    pub paused: Vec<Handle>,
    /// Who caught the player pickpocketing, and when.
    pub pickpocket: crate::pickpocket::PickpocketSnapshot,
    /// The player's own marker on the world map.
    pub player_marker: Option<crate::player_marker::PlayerMarker>,
    /// The player's level, experience and perk points, and the levels
    /// leveled things keep.
    pub progression: crate::progression::ProgressionSnapshot,
    /// Bases whose protected flag scripts set.
    pub protected: Vec<(GlobalFormId, bool)>,
    /// References `Actor.SetGhost` changed.
    pub ghosts: Vec<(GlobalFormId, bool)>,
    /// Bases `ActorBase.SetInvulnerable` changed.
    pub invulnerable: Vec<(GlobalFormId, bool)>,
    /// References `Actor.AllowPCDialogue` changed.
    pub pc_dialogue: Vec<(GlobalFormId, bool)>,
    /// References `Actor.SetNotShowOnStealthMeter` set true, sorted.
    pub off_stealth_meter: Vec<GlobalFormId>,
    /// Locations `Location.SetCleared` changed.
    pub cleared: Vec<(GlobalFormId, bool)>,
    /// References `Actor.SetAllowFlying` changed.
    pub flying: Vec<(GlobalFormId, bool)>,
    /// `Actor.SetForcedLandingMarker`: actor, marker.
    pub forced_landing: Vec<(GlobalFormId, GlobalFormId)>,
    pub quests: Vec<(GlobalFormId, QuestState)>,
    /// The last finished run of each quest reset since, by quest.
    pub earlier_runs: Vec<(GlobalFormId, EarlierRun)>,
    /// Faction, other faction, reaction.
    pub reactions: Vec<(GlobalFormId, GlobalFormId, u32)>,
    pub refs: Vec<RefSnapshot>,
    pub refused_quests: Vec<GlobalFormId>,
    pub registrations: Vec<(Handle, String, EventKind)>,
    /// When the player left each cell (they reset after the respawn
    /// hours).
    pub resets: crate::cell_resets::ResetSnapshot,
    /// Actors tied to vehicles ([`crate::vehicle`]).
    pub riders: Vec<(GlobalFormId, GlobalFormId)>,
    /// The cart idle each rider was last told, by rider.
    pub cart_idles: Vec<(GlobalFormId, String)>,
    pub rng: u64,
    /// `Say` stacks: a load ends them (the lines were being said).
    pub say_waiting: Vec<u64>,
    /// The `Message.Show` calls waiting for an answer, by stack: a load
    /// asks them again.
    pub questions: Vec<crate::SavedQuestion>,
    /// The scenes that play.
    pub scenes: crate::scenes::SceneSnapshot,
    /// Words of power, voice slots and recovery.
    pub shouts: crate::shouts::ShoutSnapshot,
    /// Greater powers used, with the game hour of the use.
    pub powers_used: Vec<(GlobalFormId, f64)>,
    /// What the waited-on instances play, by instance: a load plays them
    /// again (a save without them has each wait return at once).
    pub sound_plays: Vec<crate::sound::SoundPlay>,
    /// `PlayAndWait` stacks by sound instance.
    pub sound_waiting: Vec<(i32, u64)>,
    /// Who the player bribed or intimidated.
    pub speech: crate::speech::SpeechSnapshot,
    pub started_once: Vec<GlobalFormId>,
    /// The misc stats counted ([`crate::stats`]), by lowercase name.
    pub stats: Vec<(String, i32)>,
    /// What the story manager remembers.
    pub story: crate::story::StorySnapshot,
    /// Ranks and dressing ([`crate::followers`]).
    pub followers: crate::followers::FollowersSnapshot,
    /// What scripts did to actors' bodies, by actor.
    pub bodies: Vec<crate::actor_bodies::Body>,
    /// What scripts play, the oldest first.
    pub script_effects: Vec<crate::script_effects::ScriptEffect>,
    /// Line of sight registrations and `HasLOS` calls.
    pub sight: crate::sight::SightSnapshot,
    /// The player's teammates, sorted.
    pub teammates: Vec<GlobalFormId>,
    /// Seconds the player has held its breath ([`crate::breath`]).
    pub breath: f32,
    /// Seconds the torch in the player's hand has burned
    /// ([`crate::torch`]).
    pub torch: f32,
    /// Activations a delay holds back: child, parent, seconds left.
    pub delayed_activations: Vec<(GlobalFormId, GlobalFormId, f32)>,
    /// What objects were left in ([`crate::object_state`]), by id.
    pub object_states: Vec<(GlobalFormId, crate::object_state::MachineStates)>,
    /// The references scripts are translating.
    pub translations: Vec<(GlobalFormId, crate::translate::Translation)>,
    /// References `Delete` was called on that something still holds
    /// (`deleting.rs`), by id.
    pub deleting: Vec<GlobalFormId>,
    /// What `SetScale` gave references made in game, by id.
    pub scales: Vec<(GlobalFormId, f32)>,
    /// The plants harvested, by reference.
    pub harvested: Vec<GlobalFormId>,
    /// What is left of damaged references, and who is to blame for them.
    pub wrecks: Vec<(GlobalFormId, crate::destruction::Wreck)>,
    pub causes: Vec<(GlobalFormId, GlobalFormId)>,
    pub teleports: Vec<Teleport>,
    /// Parts in idles played together ([`crate::scene_idles`]).
    pub held_idles: Vec<crate::scene_idles::HeldIdle>,
    /// Carts tied to horses ([`crate::tether`]).
    pub tethers: Vec<(GlobalFormId, crate::tether::Tether)>,
    pub timers: Vec<TimerSnapshot>,
    /// Who is inside which trigger volume.
    pub triggers: crate::triggers::TriggerSnapshot,
    pub user_logs: Vec<String>,
    pub vm: VmSnapshot,
    /// The sky's weather: current, outgoing, transition, override.
    pub weather: crate::weather::WeatherState,
}

/// What [`Runtime::restore`] could not bring back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeRestoreReport {
    pub vm: RestoreReport,
    /// Saved references that are no longer references.
    pub refs_dropped: usize,
    /// Saved globals that are no longer globals.
    pub globals_dropped: usize,
}

fn kind_order(k: EventKind) -> u8 {
    match k {
        EventKind::Sleep => 0,
        EventKind::TrackedStats => 1,
    }
}

impl RefSnapshot {
    fn of(id: GlobalFormId, r: &RefState) -> RefSnapshot {
        RefSnapshot {
            id,
            signature: r.signature,
            base: r.base,
            disabled: r.disabled,
            position: r.position,
            angle: r.angle,
            cell: r.cell,
            activation_blocked: r.activation_blocked,
            locked: r.locked,
            lock_level: r.lock_level,
            open_state: r.open_state,
            destroyed: r.destroyed,
            no_favor_allowed: r.no_favor_allowed,
            ignores_friendly_hits: r.ignores_friendly_hits,
            crime_faction: r.crime_faction,
            dead: r.dead,
            // A head cut off a victim that is still alive is the
            // killmove's moment: the save has nothing of it.
            beheaded: r.beheaded && r.dead,
        }
    }

    fn apply(&self, r: &mut RefState) {
        r.disabled = self.disabled;
        r.position = self.position;
        r.angle = self.angle;
        r.cell = self.cell;
        r.activation_blocked = self.activation_blocked;
        r.locked = self.locked;
        r.lock_level = self.lock_level;
        r.open_state = self.open_state;
        r.destroyed = self.destroyed;
        r.no_favor_allowed = self.no_favor_allowed;
        r.ignores_friendly_hits = self.ignores_friendly_hits;
        r.crime_faction = self.crime_faction;
        r.dead = self.dead;
        // Only the dead are beheaded: a hostile save cannot behead the
        // living.
        r.beheaded = self.beheaded && self.dead;
    }
}

/// References whose state differs from their record, the player and
/// every created one, in id order. Compared with the record as first
/// decoded (`State::ref_baseline`), so nothing is decoded again.
fn changed_refs(st: &mut State) -> Vec<RefSnapshot> {
    // One pass over every cached reference (tens of thousands in a town):
    // only those that changed are sorted.
    let mut ids = Vec::new();
    let mut unknown = Vec::new();
    for (&id, r) in &st.refs {
        let Some(r) = r else { continue };
        if st.temporary.contains(&id) {
            continue;
        }
        if id == st.player || id.plugin_index() == CREATED_PLUGIN {
            ids.push(id);
            continue;
        }
        match st.ref_baseline.get(&id) {
            Some(base) if **r != *base => ids.push(id),
            Some(_) => {}
            None => unknown.push(id),
        }
    }
    for id in unknown {
        let fresh = st.load_ref(id);
        if st
            .refs
            .get(&id)
            .is_some_and(|r| fresh.as_ref() != r.as_deref())
        {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    ids.into_iter()
        .filter_map(|id| match st.refs.get(&id) {
            Some(Some(r)) => Some(RefSnapshot::of(id, r)),
            _ => None,
        })
        .collect()
}

impl Runtime {
    /// Copy the game state and the VM out. See the module docs.
    ///
    /// Every field of the runtime and its state is named here: a field
    /// added later fails to compile until it is saved or marked as not
    /// needing it.
    pub fn snapshot(&mut self) -> RuntimeSnapshot {
        // An alias left since the last magic tick (a quest stopped under a
        // menu or a loading screen): its abilities would stay for good.
        lock(&self.shared).end_left_alias_spells();
        // Effects that started or ended since the scripts last ran: their
        // events go to the VM now, so that the save has them.
        self.sync_effects();
        // A reset the world queued and the runtime has not followed yet
        // (up to a frame): its timer is gone, so the save must have what
        // it brought back.
        lock(&self.shared).apply_cell_resets();
        self.reset_scripts();
        let Runtime {
            vm,
            shared,
            attached,
            fragments,
            // Built from the records again on demand.
            base_scripts: _,
            // Counters for the host, not game state.
            stats: _,
            // Only during start_new_game, which a save never interrupts
            // (the host saves between frames).
            deferred: _,
            scriptless: _,
            teleports,
            // Empty between frames: the host seats them in the frame they
            // are made in.
            furniture_uses: _,
            heard_activations: _,
            // Taken by the host the frame after.
            player_talk: _,
            since_sweep: _,
        } = self;
        let vm = vm.snapshot();
        let mut attached: Vec<_> = attached.iter().map(|(&h, v)| (h, v.clone())).collect();
        attached.sort_unstable_by_key(|a| a.0);
        let fragments = fragments.iter().map(|&(id, q)| (id.0, q)).collect();
        let teleports = teleports.iter().copied().collect();
        let mut guard = lock(shared);
        let refs = changed_refs(&mut guard);
        let guard_progression = guard.progression_snapshot();
        let guard_resets = guard.resets_snapshot();
        let guard_owners = guard.owners_snapshot();
        let delayed_activations = guard.delayed_snapshot();
        let State {
            actors,
            // The console's, not saved: a load ends it.
            god: _,
            // Not saved: a load closes the box.
            choices: _,
            // Temporary references: not saved.
            blasts: _,
            // The game says it every frame.
            player_swimming: _,
            breath_held,
            torch_burned,
            // Not saved: the game asks again.
            torches_out: _,
            harvested,
            deleting,
            made: _,
            sweep_due: _,
            scales,
            // Read from the records again.
            cell_bases: _,
            // Rebuilt from `aliases` on restore.
            alias_index: _,
            // Rebuilt from the aliases.
            alias_table: _,
            aliases,
            // Timers and who greeted are per session ([`crate::ambient`]).
            ambient: _,
            // Animation event registrations are saved, and the waits, to
            // end them.
            anim,
            sight,
            barter,
            books,
            cell_load_due: _,
            // Followed just above: none is left.
            script_resets: _,
            // Saved with the cell timers.
            reset_events: _,
            // A change journal for the host: a load re-shows everything.
            changed: _,
            character,
            race_switch,
            clock_game,
            clock_real,
            commands,
            controls,
            crafting,
            crime,
            // Debug output and diagnostics, not game state.
            data_errors: _,
            // A cache of records, rebuilt on demand.
            defs: _,
            dialogue,
            // A change journal for the host: a load re-shows everything.
            enable_flipped: _,
            // A change journal for the host: a load re-shows everything.
            enable_flips: _,
            // A cache of records, rebuilt on demand.
            evaluator: _,
            // Game settings, read again on demand.
            face_type_counts: _,
            favorites,
            // Pending OnLoad/OnUnload checks run within the frame that
            // flipped them; 3D is rebuilt when the host reloads the cells.
            flipped: _,
            forms,
            // Only while a time skip runs; a save has the timers due.
            game_updates_held: _,
            globals,
            // Taken by the host within the frame; the hour is saved as the
            // days passed.
            hour_set: _,
            // A cache of records, rebuilt on demand.
            imads: _,
            inventories,
            // A cache of records, rebuilt on demand.
            keywords: _,
            // A cache of records, rebuilt on demand.
            legacy_prefixes: _,
            level_hold: _,
            loaded_refs,
            lockpicking,
            lookups,
            magic,
            markers,
            // Debug output and diagnostics, not game state.
            messages: _,
            // Debug output and diagnostics, not game state.
            messages_dropped: _,
            // A change journal for the host: a load re-shows everything.
            open_changed: _,
            paused,
            // Records, and what is worked out from the actors' perks
            // (the perks themselves are saved with the actors).
            perks: _,
            pickpocket,
            // The player's ids come from Skyrim.esm.
            player: _,
            player_base: _,
            player_cell: _,
            player_unplaced: _,
            // Who flies is the host's to say again.
            in_flight: _,
            player_marker,
            progression: _,
            quests,
            // A request the host has not taken is not saved.
            race_menu: _,
            // Who lies thrown down is not saved: a save stands them up
            // where they lie ([`crate::ragdoll`]).
            ragdoll: _,
            // A cache of records, rebuilt on demand.
            ref_baseline: _,
            // Saved above (`changed_refs`).
            refs: _,
            refused_quests,
            riders,
            cart_idles,
            cart_replay: _,
            rng,
            save_requests: _,
            scenes,
            script_effects,
            bodies,
            shake: _,
            // Dealt within the frame; the game settings.
            trap_hits: _,
            shots: _,
            object_magic: _,
            level_mults: _,
            followers,
            delayed: _,
            destruction,
            object_states,
            shouts,
            filling: _,
            shown_cells: _,
            sounds,
            questions,
            speech,
            // Emptied by every run of the scripts, so never set when saved.
            start_waiting: _,
            started_once,
            earlier_runs,
            story,
            teammates,
            // Left out ([`crate::created`]).
            temporary,
            moved_boxes: _,
            tethers,
            scene_idles,
            // Pending OnLoad/OnUnload checks run within the frame that
            // flipped them; 3D is rebuilt when the host reloads the cells.
            three_d: _,
            timers,
            // Saved with the progression.
            training: _,
            triggers,
            // A cache of records, rebuilt on demand.
            types: _,
            // Debug output and diagnostics, not game state.
            unfilled_aliases: _,
            // Debug output and diagnostics, not game state.
            unfilled_by_fill: _,
            user_logs,
            weather,
            // A cache of records, rebuilt on demand.
            // Found again from the fragments and commands on a restore.
            stopping: _,
            world: _,
            // The playtest recorder's, of this run alone.
            stages_set: _,
            // Copied out of the VM again by the next refresh.
            script_values: _,
            // A cache of records, rebuilt on demand.
            item_scripts: _,
            translations,
            // The host's to take; a load places everything anyway.
            translated: _,
            node_source: _,
            model_nodes: _,
        } = &mut *guard;
        let barter = barter.snapshot();
        let books = books.snapshot();
        let character = character.clone();
        let race_switch = race_switch.clone();
        let controls = crate::player_controls::ControlsState {
            turn: None,
            view: None,
            ..controls.clone()
        };
        let crafting = crafting.snapshot();
        let crime = crime.snapshot();
        let favorites = favorites.snapshot();
        let followers = followers.snapshot();
        let (inventories, items) = inventories.snapshot();
        let lockpicking = lockpicking.snapshot();
        let magic = magic.snapshot();
        let markers = markers.snapshot();
        let owners = guard_owners;
        let player_marker = *player_marker;
        let pickpocket = pickpocket.snapshot();
        let progression = guard_progression;
        let resets = guard_resets;
        let riders = riders.iter().map(|(r, v)| (*r, *v)).collect();
        let cart_idles = cart_idles.iter().map(|(r, e)| (*r, e.clone())).collect();
        let scenes = scenes.snapshot();
        let powers_used = shouts.powers_used.iter().map(|(&p, &t)| (p, t)).collect();
        let shouts = shouts.snapshot();
        let speech = speech.snapshot();
        let story = story.snapshot();
        let script_effects = script_effects.clone();
        let bodies = bodies.values().copied().collect();
        let teammates = teammates.iter().copied().collect();
        let held_idles = scene_idles.snapshot();
        let tethers = tethers.iter().map(|(c, t)| (*c, *t)).collect();
        let triggers = triggers.snapshot();
        let crate::weather::WeatherData {
            state: weather,
            // The host reports where the player is every frame.
            sky_mode: _,
            choices: _,
            // A cache of the weather record's class: rebuilt on demand.
            class_of: _,
        } = weather;
        let crate::conditions::Lookups {
            persistent: _,
            persistent_actors: _,
            base_factions: _,
            all_locations: _,
            locations: _,
            cell_locations: _,
            // Counted from the references' dead flags, which are saved.
            dead: _,
            regions: _,
            created,
            ref_index: _,
            scan_all: _,
            candidates_tried: _,
        } = lookups;
        let crate::sound::Sounds {
            next_instance,
            // Requests the host has not taken yet are not replayed.
            requests: _,
            waiting,
            plays,
            dropped_plays: _,
            dropped: _,
        } = sounds;
        let crate::dialogue::DialogueSnapshot {
            added: dialogue_added,
            entered: dialogue_entered,
            said: dialogue_said,
            said_by: dialogue_said_by,
            said_by_all: dialogue_said_by_all,
            talked: dialogue_talked,
        } = dialogue.snapshot(*clock_game);
        let mut say_waiting = dialogue.say_waiting_stacks();
        say_waiting.sort_unstable();
        let crate::actors::ActorData {
            states,
            reactions,
            relationships: _,
            race_flags: _,
            essential,
            protected,
            stats,
            deferred,
            kill_keywords: _,
            packages,
            evaluate,
            values,
            combat,
            // Read from the load order again.
            settings: _,
            // Lives seconds: not saved.
            friend_hits: _,
            traits: _,
            // Caches of looks, never saved.
            looked_states: _,
            looked_values: _,
            ghosts,
            invulnerable,
            pc_dialogue,
            off_stealth_meter,
            cleared,
            flying,
            forced_landing,
            // Asked again by the script that wants it.
            leveled_asked: _,
        } = actors;
        let crate::actor_values::CombatData {
            targets,
            // `StartCombat`/`StopCombat` the game has not taken yet.
            requests: _,
        } = combat;
        let crate::forms::FormData {
            form_lists,
            leveled,
            keyword_data,
            registrations,
            inventory_filters,
        } = forms;

        let mut quests: Vec<_> = quests.iter().map(|(&k, v)| (k, v.clone())).collect();
        quests.sort_unstable_by_key(|q| q.0);
        let earlier_runs = earlier_runs.iter().map(|(&q, r)| (q, r.clone())).collect();
        let mut started_once: Vec<_> = started_once.iter().copied().collect();
        started_once.sort_unstable();
        let mut aliases_gave: Vec<_> = aliases
            .iter()
            .filter_map(|a| {
                Some(AliasGift {
                    quest: a.quest,
                    alias: a.id,
                    items: a.gave.clone()?,
                })
            })
            .collect();
        aliases_gave.sort_unstable_by_key(|g| (g.quest, g.alias));
        let aliases = aliases
            .iter()
            .map(|a| AliasSnapshot {
                quest: a.quest,
                id: a.id,
                location: a.kind == AliasKind::Location,
                name: a.name.clone(),
                flags: a.flags,
                filled: a.filled,
            })
            .collect();
        let mut globals: Vec<_> = globals
            .iter()
            .filter_map(|(&k, v)| v.map(|v| (k, v)))
            .collect();
        globals.sort_unstable_by_key(|g| g.0);
        let mut user_logs: Vec<_> = user_logs.iter().cloned().collect();
        user_logs.sort_unstable();
        let commands = commands
            .iter()
            .filter_map(|c| match *c {
                Command::QuestStarted { quest, reset } => {
                    Some(CommandSnapshot::QuestStarted { quest, reset })
                }
                Command::Died { actor, killer } => Some(CommandSnapshot::Died { actor, killer }),
                Command::Activate {
                    target,
                    activator,
                    default_only,
                    blocked,
                } => Some(CommandSnapshot::Activate {
                    target,
                    activator,
                    default_only,
                    blocked,
                }),
                Command::StageSet { quest, stage } => {
                    Some(CommandSnapshot::StageSet { quest, stage })
                }
                // Hit, combat and lock events of the frame the save was
                // made in are not replayed.
                Command::Hit { .. }
                | Command::EnteredBleedout { .. }
                | Command::CombatState { .. }
                | Command::MagicApplied { .. }
                | Command::LocationChanged { .. }
                | Command::CellMoved { .. }
                | Command::Translation { .. }
                | Command::PlayerMoved(_)
                | Command::RaceSwitched { .. }
                | Command::LockChanged { .. } => None,
            })
            .collect();
        let mut sound_waiting: Vec<_> = waiting.iter().map(|(&i, s)| (i, s.0)).collect();
        sound_waiting.sort_unstable();
        let mut sound_plays: Vec<_> = plays
            .values()
            .filter(|p| waiting.contains_key(&p.instance))
            .copied()
            .collect();
        sound_plays.sort_unstable_by_key(|p| p.instance);
        let timers = timers
            .iter()
            .map(|t| {
                let Timer {
                    handle,
                    script,
                    game_time,
                    due,
                    interval,
                } = t;
                TimerSnapshot {
                    handle: *handle,
                    script: script.clone(),
                    game_time: *game_time,
                    due: *due,
                    interval: *interval,
                }
            })
            .collect();

        let mut actors: Vec<_> = states
            .iter()
            .map(|(&id, a)| {
                let ActorState {
                    factions,
                    spells,
                    perks,
                    base_perks,
                } = a;
                // Only the changes against the records' perks are saved.
                let base = &base_perks[..];
                ActorSnapshot {
                    id,
                    factions: factions.iter().map(|(&f, &r)| (f, r)).collect(),
                    spells: spells.iter().copied().collect(),
                    perks: perks
                        .iter()
                        .filter(|p| !base.contains(p))
                        .copied()
                        .collect(),
                    removed_perks: base
                        .iter()
                        .filter(|p| !perks.contains(p))
                        .copied()
                        .collect(),
                }
            })
            .collect();
        actors.sort_unstable_by_key(|a| a.id);
        let mut actor_values: Vec<_> = values
            .iter()
            .map(|(&id, v)| {
                let crate::actor_values::ActorValues {
                    values,
                    bleeding_out,
                    bleedout_default,
                    bleedout_time: _,
                    no_bleedout_recovery,
                    stamina_wait,
                } = v;
                ActorValuesSnapshot {
                    id,
                    values: values
                        .iter()
                        .map(|(n, s)| (n.clone(), s.storable()))
                        .collect(),
                    bleeding_out: *bleeding_out,
                    bleedout_default: *bleedout_default,
                    no_bleedout_recovery: *no_bleedout_recovery,
                    stamina_wait: *stamina_wait,
                }
            })
            .collect();
        actor_values.sort_unstable_by_key(|a| a.id);
        let mut combat_targets: Vec<_> = targets.iter().map(|(&a, &t)| (a, t)).collect();
        combat_targets.sort_unstable();
        let mut reactions: Vec<_> = reactions
            .iter()
            .flat_map(|(&f, row)| row.iter().map(move |(&o, &r)| (f, o, r)))
            .collect();
        reactions.sort_unstable_by_key(|r| (r.0, r.1));
        let mut essential: Vec<_> = essential.iter().map(|(&k, &v)| (k, v)).collect();
        essential.sort_unstable();
        let mut protected: Vec<_> = protected.iter().map(|(&k, &v)| (k, v)).collect();
        protected.sort_unstable();
        let mut ghosts: Vec<_> = ghosts.iter().map(|(&k, &v)| (k, v)).collect();
        ghosts.sort_unstable();
        let mut invulnerable: Vec<_> = invulnerable.iter().map(|(&k, &v)| (k, v)).collect();
        invulnerable.sort_unstable();
        let mut pc_dialogue: Vec<_> = pc_dialogue.iter().map(|(&k, &v)| (k, v)).collect();
        pc_dialogue.sort_unstable();
        let off_stealth_meter: Vec<_> = off_stealth_meter.iter().copied().collect();
        let mut cleared: Vec<_> = cleared.iter().map(|(&k, &v)| (k, v)).collect();
        cleared.sort_unstable();
        let mut flying: Vec<_> = flying.iter().map(|(&k, &v)| (k, v)).collect();
        flying.sort_unstable();
        let mut forced_landing: Vec<_> = forced_landing.iter().map(|(&k, &v)| (k, v)).collect();
        forced_landing.sort_unstable();
        let stats: Vec<_> = stats.iter().map(|(k, &v)| (k.clone(), v)).collect();
        let mut packages: Vec<_> = packages.iter().map(|(&k, &v)| (k, v)).collect();
        packages.sort_unstable();

        let mut form_lists: Vec<_> = form_lists
            .iter()
            .filter_map(|(&k, v)| v.clone().map(|v| (k, v)))
            .collect();
        form_lists.sort_unstable_by_key(|l| l.0);
        let mut leveled: Vec<_> = leveled.iter().map(|(&k, v)| (k, v.clone())).collect();
        leveled.sort_unstable_by_key(|l| l.0);
        let mut keyword_data: Vec<_> = keyword_data.iter().map(|(&(l, k), &v)| (l, k, v)).collect();
        keyword_data.sort_unstable_by_key(|k| (k.0, k.1));
        let mut registrations: Vec<_> = registrations.iter().cloned().collect();
        registrations.sort_unstable_by(|a, b| {
            (a.0, &a.1, kind_order(a.2)).cmp(&(b.0, &b.1, kind_order(b.2)))
        });
        let mut inventory_filters: Vec<_> = inventory_filters
            .iter()
            .map(|((h, s), v)| (*h, s.clone(), v.clone()))
            .collect();
        inventory_filters.sort_unstable_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut loaded: Vec<_> = loaded_refs.iter().copied().collect();
        loaded.sort_unstable();
        let mut paused: Vec<_> = paused.iter().copied().collect();
        paused.sort_unstable();

        let temporary = temporary.clone();
        let mut snap = RuntimeSnapshot {
            actor_values,
            actors,
            aliases,
            aliases_gave,
            anim_registrations: anim.registrations(),
            anim_waiting: anim.waiting_stacks(),
            attached,
            barter,
            books,
            character,
            race_switch,
            deferred_kills: crate::deferred_kill::listed(deferred),
            clock_game: *clock_game,
            clock_real: *clock_real,
            combat_targets,
            commands,
            controls,
            crafting,
            created_refs: *created,
            crime,
            dialogue_added,
            dialogue_entered,
            dialogue_said,
            dialogue_said_by,
            dialogue_said_by_all,
            dialogue_talked,
            essential,
            evaluate: evaluate.clone(),
            favorites,
            form_lists,
            fragments,
            globals,
            inventories,
            inventory_filters,
            items,
            keyword_data,
            leveled,
            loaded,
            lockpicking,
            magic,
            markers,
            next_sound_instance: *next_instance,
            owners,
            packages,
            paused,
            pickpocket,
            player_marker,
            progression,
            protected,
            ghosts,
            invulnerable,
            pc_dialogue,
            off_stealth_meter,
            cleared,
            flying,
            forced_landing,
            questions: questions.save(&self.vm),
            quests,
            earlier_runs,
            reactions,
            refs,
            refused_quests: refused_quests.clone(),
            registrations,
            resets,
            riders,
            cart_idles,
            rng: *rng,
            say_waiting,
            scenes,
            sight: sight.snapshot(),
            shouts,
            powers_used,
            sound_plays,
            sound_waiting,
            speech,
            started_once,
            stats,
            story,
            followers,
            script_effects,
            bodies,
            teammates,
            breath: *breath_held,
            torch: *torch_burned,
            harvested: harvested.iter().copied().collect(),
            translations: translations.iter().map(|(&i, &t)| (i, t)).collect(),
            deleting: deleting.iter().copied().collect(),
            scales: scales.iter().map(|(&i, &s)| (i, s)).collect(),
            delayed_activations,
            object_states: object_states.iter().map(|(&i, s)| (i, s.clone())).collect(),
            wrecks: destruction.wrecks.iter().map(|(&i, &w)| (i, w)).collect(),
            causes: destruction.causes.iter().map(|(&i, &a)| (i, a)).collect(),
            teleports,
            tethers,
            held_idles,
            timers,
            triggers,
            user_logs,
            vm,
            weather: *weather,
        };
        snap.leave_out(&temporary);
        snap
    }

    /// Put a snapshot into this runtime, which should be fresh from
    /// [`Runtime::new`] (no [`Runtime::start_new_game`]). See the module
    /// docs.
    pub fn restore(&mut self, snap: &RuntimeSnapshot) -> RuntimeRestoreReport {
        let mut report = RuntimeRestoreReport {
            vm: self.vm_mut().restore(&snap.vm),
            ..Default::default()
        };
        // The graphs start over, so what a `PlayAnimationAndWait` waited
        // for may never come: it returns false, as when its graph unloads.
        for &s in &snap.anim_waiting {
            self.vm_mut()
                .resume(StackId(s), sky_papyrus::Value::Bool(false));
        }
        // The lines being said when the game was saved are not said again:
        // the scripts that waited for them go on.
        for &s in &snap.say_waiting {
            self.vm_mut().resume(StackId(s), sky_papyrus::Value::None);
        }
        for &s in &snap.sight.waiting {
            self.vm_mut()
                .resume(StackId(s), sky_papyrus::Value::Bool(false));
        }
        self.attached = snap.attached.iter().cloned().collect();
        // Found again from the records and the loaded levels.
        self.scriptless.clear();
        self.fragments = snap
            .fragments
            .iter()
            .map(|&(id, q)| (StackId(id), q))
            .collect();
        self.teleports = snap.teleports.iter().copied().collect();
        self.furniture_uses.clear();
        self.heard_activations.clear();
        self.player_talk = None;
        let mut guard = lock(&self.shared);
        let st = &mut *guard;

        // Waits of the stacks just replaced go; the host tells the graphs
        // again.
        st.anim = Default::default();
        st.sight.restore(&snap.sight);
        st.dialogue.restore(snap);
        // Off the frame, as on a new game.
        st.warm_dialogue();
        st.quests = snap.quests.iter().cloned().collect();
        // What was still to be announced is of the game left.
        st.messages
            .retain(|m| !matches!(m, crate::state::Message::Quest(_)));
        st.earlier_runs = snap.earlier_runs.iter().cloned().collect();
        st.started_once = snap.started_once.iter().copied().collect();
        st.aliases.clear();
        st.alias_index.clear();
        st.alias_table = Default::default();
        for (i, a) in snap.aliases.iter().enumerate() {
            st.aliases.push(AliasSlot {
                quest: a.quest,
                id: a.id,
                kind: if a.location {
                    AliasKind::Location
                } else {
                    AliasKind::Reference
                },
                name: a.name.clone(),
                flags: a.flags,
                filled: None,
                gave: None,
            });
            st.alias_index.entry((a.quest, a.id)).or_insert(i);
            st.alias_table.add_slot(a.quest, i);
            st.fill_slot(i, a.filled);
        }

        // The host says again where the player is and who flies: what the
        // game left behind knew must not make a change of location (the
        // save's own cell of the player goes in below).
        st.player_cell = None;
        st.player_unplaced = false;
        st.in_flight.clear();
        st.lookups.created = snap.created_refs;
        // Before the references: what a leveled one is comes from the
        // rolls, not from what the game left behind had rolled.
        let mut rolled: Vec<_> = st.level_locks().rolls.into_keys().collect();
        rolled.extend(snap.progression.locks.rolls.keys());
        for id in rolled {
            st.refs.remove(&id);
            st.ref_baseline.remove(&id);
        }
        st.hold_level_locks(snap.progression.locks.clone());
        for r in &snap.refs {
            if r.id.plugin_index() == CREATED_PLUGIN {
                let actor = r.signature == *b"ACHR";
                st.refs
                    .insert(r.id, Some(Box::new(RefState::created(r.signature, r.base))));
                st.types
                    .insert(r.id, if actor { "Actor" } else { "ObjectReference" });
                st.lookups.created = st.lookups.created.max(r.id.local_id());
            }
            match st.reference(r.id) {
                Some(state) => r.apply(state),
                None => {
                    report.refs_dropped += 1;
                    continue;
                }
            }
            st.changed.insert(r.id);
            st.open_changed.insert(r.id);
            st.note_box(r.id);
        }
        // The dead flags were written past `set_dead`.
        st.lookups.dead = None;
        // Where the save last had the player: an arrival's autosave is
        // taken before the runtime hears of the new cell, and the host's
        // first word after the load is then that change of location.
        let player = st.player;
        st.player_cell = (snap.refs.iter().find(|r| r.id == player)).and_then(|r| r.cell);

        for &(id, v) in &snap.globals {
            if !st.set_global(id, v) {
                report.globals_dropped += 1;
            }
        }
        st.user_logs = snap.user_logs.iter().cloned().collect();
        st.commands = snap
            .commands
            .iter()
            .map(|c| match *c {
                CommandSnapshot::QuestStarted { quest, reset } => {
                    Command::QuestStarted { quest, reset }
                }
                CommandSnapshot::Died { actor, killer } => Command::Died { actor, killer },
                CommandSnapshot::Activate {
                    target,
                    activator,
                    default_only,
                    blocked,
                } => Command::Activate {
                    target,
                    activator,
                    default_only,
                    blocked,
                },
                CommandSnapshot::StageSet { quest, stage } => Command::StageSet { quest, stage },
            })
            .collect();
        st.find_stopping(&snap.fragments);
        st.refused_quests = snap.refused_quests.clone();
        st.rng = snap.rng;
        st.questions.restore(&snap.questions, &self.vm);
        st.sounds.next_instance = snap.next_sound_instance;
        st.sounds.waiting = snap
            .sound_waiting
            .iter()
            .map(|&(i, s)| (i, StackId(s)))
            .collect();
        // A waited-on sound plays again from its start; one whose play is
        // unknown (a save from before plays were kept) returns at once.
        // Looked up by instance, so restoring stays linear however many
        // waits a (hostile) save lists; the first play of an instance wins.
        st.sounds.plays.clear();
        st.sounds.dropped_plays.clear();
        let mut saved_plays: HashMap<i32, crate::sound::SoundPlay> =
            HashMap::with_capacity(snap.sound_plays.len());
        for p in &snap.sound_plays {
            saved_plays.entry(p.instance).or_insert(*p);
        }
        // An instance listed twice is taken once; the requests stay within
        // the cap like any others (a play pushed out is dropped, so its
        // wait returns).
        let mut seen = HashSet::with_capacity(snap.sound_waiting.len());
        for &(instance, _) in &snap.sound_waiting {
            if !seen.insert(instance) {
                continue;
            }
            let play = saved_plays
                .get(&instance)
                .copied()
                .filter(|p| st.form_type(p.sound) == "Sound");
            match play {
                Some(p) => {
                    st.sounds.plays.insert(instance, p);
                    st.sounds.push(crate::SoundRequest::Play {
                        instance,
                        sound: p.sound,
                        source: p.source,
                    });
                }
                None => st.sounds.dropped_plays.push(instance),
            }
        }
        st.timers = snap
            .timers
            .iter()
            .map(|t| Timer {
                handle: t.handle,
                script: t.script.clone(),
                game_time: t.game_time,
                due: t.due,
                interval: t.interval,
            })
            .collect();
        st.clock_real = snap.clock_real;
        st.clock_game = snap.clock_game;
        st.restore_delayed(&snap.delayed_activations);
        st.translations = (snap.translations.iter().copied())
            .filter(|(_, t)| t.is_sound())
            .take(crate::MAX_TRANSLATIONS)
            .collect();
        st.harvested = (snap.harvested.iter().copied())
            .take(crate::harvest::MAX_HARVESTED)
            .collect();
        st.object_states = (snap.object_states.iter())
            .filter(|(_, s)| crate::object_state::check(s).is_ok())
            .take(crate::object_state::MAX_OBJECT_STATES)
            .cloned()
            .collect();
        // A save is untrusted: a form that is not a weather is no weather.
        let mut weather = snap.weather;
        let is_weather = |st: &mut State, id: Option<GlobalFormId>| {
            id.is_none_or(|id| st.form_type(id) == "Weather")
        };
        if !is_weather(st, weather.current) {
            weather = crate::weather::WeatherState {
                rng: weather.rng,
                ..Default::default()
            };
        } else if !is_weather(st, weather.outgoing) {
            weather.outgoing = None;
            weather.transition = 1.0;
            weather.accelerated = false;
        }
        st.weather.state = weather;
        st.restore_wrecks(&snap.wrecks, &snap.causes);

        // An actor's perks: those of its records (read again: a save
        // holds the changes only, and one from before perks came from the
        // records holds none of them), less those removed, then those
        // added.
        let states: HashMap<_, _> = snap
            .actors
            .iter()
            .map(|a| {
                let base_perks = st.base_perks(a.id);
                let mut perks: Vec<GlobalFormId> = base_perks
                    .iter()
                    .copied()
                    .filter(|p| !a.removed_perks.contains(p))
                    .collect();
                for &p in &a.perks {
                    if !perks.contains(&p) && perks.len() < crate::actors::MAX_ENTRIES {
                        perks.push(p);
                    }
                }
                (
                    a.id,
                    ActorState {
                        factions: a.factions.iter().copied().collect(),
                        spells: a.spells.iter().copied().collect::<BTreeSet<_>>(),
                        perks,
                        base_perks: base_perks.into(),
                    },
                )
            })
            .collect();
        st.actors.states = states;
        // What was looked at was the old game's.
        st.actors.looked_states.clear();
        st.actors.looked_values.clear();
        st.actors.traits.clear();
        st.actors.values = snap
            .actor_values
            .iter()
            .map(|a| {
                (
                    a.id,
                    ActorValues {
                        values: a.values.iter().cloned().collect(),
                        bleeding_out: a.bleeding_out,
                        bleedout_default: a.bleedout_default,
                        bleedout_time: 0.0,
                        no_bleedout_recovery: a.no_bleedout_recovery,
                        stamina_wait: a.stamina_wait,
                    },
                )
            })
            .collect();
        st.restore_carry_weight();
        st.actors.combat = CombatData {
            targets: snap.combat_targets.iter().copied().collect(),
            requests: Vec::new(),
        };
        st.actors.reactions.clear();
        for &(f, o, r) in &snap.reactions {
            st.actors.reactions.entry(f).or_default().insert(o, r);
        }
        st.actors.essential = snap.essential.iter().copied().collect();
        st.actors.protected = snap.protected.iter().copied().collect();
        st.actors.ghosts = snap.ghosts.iter().copied().collect();
        st.actors.invulnerable = snap.invulnerable.iter().copied().collect();
        st.actors.pc_dialogue = snap.pc_dialogue.iter().copied().collect();
        st.actors.off_stealth_meter = snap.off_stealth_meter.iter().copied().collect();
        st.actors.cleared = snap.cleared.iter().copied().collect();
        st.actors.flying = snap.flying.iter().copied().collect();
        st.actors.forced_landing = snap.forced_landing.iter().copied().collect();
        st.actors.leveled_asked.clear();
        st.actors.stats = snap
            .stats
            .iter()
            .take(crate::stats::MAX_STATS)
            .map(|(k, v)| (k.to_ascii_lowercase(), *v))
            .collect();
        st.actors.packages = snap.packages.iter().copied().collect();
        st.actors.evaluate = snap.evaluate.clone();

        st.forms.form_lists = snap
            .form_lists
            .iter()
            .map(|(k, v)| {
                // Copies a save of an earlier build holds go (no vanilla
                // list's record has one).
                let mut seen = HashSet::new();
                let v = v.iter().copied().filter(|f| seen.insert(*f)).collect();
                (*k, Some(v))
            })
            .collect();
        st.forms.leveled = snap.leveled.iter().cloned().collect();
        st.forms.keyword_data = snap
            .keyword_data
            .iter()
            .map(|&(l, k, v)| ((l, k), v))
            .collect();
        st.forms.registrations = snap.registrations.iter().cloned().collect();
        st.forms.inventory_filters = snap
            .inventory_filters
            .iter()
            .map(|(h, s, v)| ((*h, s.clone()), v.clone()))
            .collect();

        st.inventories.restore(&snap.inventories, &snap.items);

        st.restore_magic(&snap.magic);
        // Nobody is down in a loaded game: whoever lay on the ground
        // when it was saved stands where it lay.
        st.ragdoll.clear();
        st.restore_shouts(&snap.shouts);
        st.restore_powers(&snap.powers_used);
        st.restore_crime(&snap.crime);
        st.restore_barter(&snap.barter);
        st.lockpicking.restore(&snap.lockpicking);
        st.pickpocket.restore(&snap.pickpocket);
        st.speech.restore(&snap.speech);
        st.ambient.clear();
        st.restore_crafting(&snap.crafting, &snap.magic.charges);
        st.books.restore(&snap.books);
        st.favorites.restore(&snap.favorites);
        st.controls = snap.controls.clone();
        st.scene_idles = crate::scene_idles::SceneIdles::restore(&snap.held_idles);
        st.tethers = snap.tethers.iter().copied().collect();
        st.riders = snap.riders.iter().copied().collect();
        let tied = |(r, _): &&(GlobalFormId, String)| st.riders.contains_key(r);
        st.cart_idles = snap.cart_idles.iter().filter(tied).cloned().collect();
        st.cart_replay = st.cart_idles.keys().copied().collect();
        st.markers.restore(&snap.markers);
        st.player_marker = snap.player_marker;
        st.followers.restore(&snap.followers);
        // Blows of the game left behind.
        st.actors.friend_hits.clear();
        // Read here as a new game does, not in a fight's frame.
        st.ensure_relationships();
        st.restore_teammates(&snap.teammates);
        st.breath_held = crate::breath::check(snap.breath).map_or(0.0, |()| snap.breath);
        st.torch_burned = crate::torch::check(snap.torch).map_or(0.0, |()| snap.torch);
        st.torches_out.clear();
        // Never the player or a placed one, whatever the file says.
        let player = st.player;
        st.deleting = (snap.deleting.iter().copied())
            .filter(|i| i.plugin_index() == crate::conditions::CREATED_PLUGIN && *i != player)
            .take(crate::deleting::MAX_DELETING)
            .collect();
        st.sweep_due = !st.deleting.is_empty();
        st.made.clear();
        st.scales = (snap.scales.iter().copied())
            .filter(|&(_, s)| crate::critters::check_scale(s))
            .take(crate::deleting::MAX_DELETING)
            .collect();
        st.script_effects = snap.script_effects.clone();
        st.bodies = snap.bodies.iter().map(|b| (b.actor, *b)).collect();
        st.shake = None;
        st.trap_hits.clear();
        st.shots.clear();
        st.object_magic = Default::default();
        st.character = snap.character.clone();
        // A save naming something else than a race has the record's.
        st.character.look = st.character.look.filter(|l| st.race_info(l.race).is_some());
        st.restore_deferred_kills(&snap.deferred_kills);
        st.race_switch = snap.race_switch.clone();
        st.race_switch.race = st.race_switch.race.filter(|&r| st.race_info(r).is_some());
        st.race_menu = false;
        st.hour_set = None;
        st.save_requests = Default::default();
        st.triggers.restore(&snap.triggers);
        st.restore_progression(&snap.progression);
        st.restore_resets(&snap.resets);
        st.restore_owners(&snap.owners);
        // The quests run again by now: the scenes of those that do play on.
        st.restore_scenes(&snap.scenes);
        st.restore_story(&snap.story);
        st.restore_alias_items(&snap.aliases_gave);
        st.perks.clear_index();
        // Off the frame, as on a new game.
        st.warm_magic();
        st.warm_story();
        st.refresh_script_values(&self.vm);
        // Script objects of effects that are gone are dropped after the
        // usual while.
        let now = st.clock_real;
        let mut gone: Vec<u32> = self
            .attached
            .keys()
            .filter_map(|&h| match crate::handle::handle_target(h) {
                crate::handle::Target::Effect(id) if !st.magic.objects.contains_key(&id) => {
                    Some(id)
                }
                _ => None,
            })
            .collect();
        gone.sort_unstable();
        // After the effects are back: a registration of one that is not
        // goes with it.
        let kept: Vec<_> = snap
            .anim_registrations
            .iter()
            .filter(|r| match crate::handle::handle_target(r.owner) {
                crate::handle::Target::Effect(id) => st.magic.objects.contains_key(&id),
                _ => true,
            })
            .cloned()
            .collect();
        st.anim.restore_registrations(&kept);
        st.magic.ended.extend(gone.into_iter().map(|id| (id, now)));

        st.loaded_refs.clear();
        st.cell_load_due.clear();
        st.shown_cells.clear();
        st.three_d.clear();
        st.flipped.clear();
        // A reset of the game this one replaces.
        st.script_resets.clear();
        st.paused = snap.paused.iter().copied().collect();
        st.paused
            .extend(snap.loaded.iter().map(|&id| form_handle(id)));
        // A save from before the player's abilities were applied at once
        // gets them now; one that has them is left alone.
        let player = st.player;
        st.ensure_abilities(player);
        // The lock above is a local of this function: the pass takes it anew.
        drop(guard);
        self.add_template_scripts();
        report
    }
}
