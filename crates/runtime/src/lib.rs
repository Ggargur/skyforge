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
//! [`Runtime::position`] and [`Runtime::global`]; what scripts changed on
//! forms with [`Runtime::reference_info`], [`Runtime::form_list`],
//! [`Runtime::leveled_additions`], [`Runtime::faction_reaction`],
//! [`Runtime::actor_perks`], [`Runtime::is_registered`] and
//! [`Runtime::inventory_event_filters`]; `Debug` output with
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
//!   enabled, position, angle, lock, open and destroyed state; quests:
//!   running, active, stage, stages done, objectives, completed; aliases;
//!   global values; actors: factions with ranks, spells, perks; faction
//!   reactions; form lists and leveled list additions; location keyword
//!   data). Records are read lazily on first use (`NPC_` `SNAM`, `SPLO`
//!   and `ACBS`, `FACT` `XNAM`, `RELA`, `FLST` `LNAM`, `REFR` `XLOC`,
//!   `CELL` and `WRLD` `XLCN`); nothing is copied up front.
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
//! 3. All VMAD properties are filled (an auto property directly; a
//!    function-backed one by queueing its setter, see
//!    [`RuntimeStats::setters_run`]), then every attached object gets
//!    `OnInit` (same order), then the start-up stage fragments are queued.
//!
//! # Unverified choices
//!
//! The public docs (CK wiki, UESP) leave these open; each is a guess:
//!
//! - `OnInit`: quest scripts get it at game start; a quest's scripts are
//!   reset (re-attached, `OnInit` again) whenever it starts, except the
//!   first start of a start-game-enabled quest at game start. Alias scripts
//!   are re-attached on every start. A script that stays attached is reset
//!   in place (initial variables, auto state, properties filled again), so
//!   a function that started its own quest goes on in it, and so do the
//!   stacks and queued events of the quest's earlier run, which then read
//!   the reset variables.
//! - Order at startup: quests in FormID order, then persistent
//!   references; all `OnInit` events before any start-up stage fragment.
//! - `SetStage` on a stopped quest starts it first. A stage that does not
//!   exist in the `QUST`, or one already done without the "allow repeated
//!   stages" flag, is refused (returns false). The current stage is the
//!   highest one set, counted afresh when the quest is reset.
//! - Log entries: every entry of a stage whose `CTDA` conditions pass
//!   gives its complete/fail flags and runs the VMAD fragment with that
//!   entry's index, in the record's order (CK wiki "Quest Stages Tab"); no
//!   passing entry means no flags and no fragment. A stage without entries
//!   uses entry 0. The subject of log entry conditions is the player. The
//!   conditions are judged when the stage's work runs (between VM slices,
//!   and after the startup property fills), not inside `SetStage`, so the
//!   flags apply then.
//! - `SetStage` returns at once; the fragment runs on its own stack
//!   shortly after. Fragments on one quest still run in order (the
//!   fragment script instance runs one stack at a time).
//! - A shut-down stage stops the quest when the last of its fragments ends,
//!   and runs whenever the quest stops (CK wiki "Quest Stages Tab"): by
//!   `Stop` or a scene's `Stop Quest on End` it is set then, unless a script
//!   set it in this run. While its fragments run the quest is stopping: its
//!   aliases hold, `IsStopping` is true, `IsRunning` and `IsStopped` false,
//!   a `Stop` in it does nothing and `Start` is refused (TODO(unverified),
//!   the last two answers and the refusal).
//! - A quest's registered updates and its aliases' end as it stops (CK wiki
//!   "RegisterForUpdate - Form").
//! - Stopping a quest clears its aliases and keeps its stages and
//!   objectives until it starts again, which resets it (CK wiki "Quest
//!   Data Tab"). A run-once quest cannot start again (TODO(unverified)).
//!   The journal keeps a finished run of a reset quest.
//! - Alias fills, in alias order: forced reference or location, unique
//!   actor (the first `ACHR` in FormID order whose base is that actor; the
//!   player base `00000007` gives the player), external alias (the other
//!   quest's current fill), created reference (a runtime-only reference
//!   at the `ALCA` alias's position, else the origin; it is never
//!   written to a plugin), location alias reference (the location's
//!   `LCSR` special references with the ref type, then persistent
//!   references with that type in `XLRT` whose editor location is the
//!   location or one of its descendants), reference alias location (the
//!   reference's current location, walked up `PNAM` to the first one with
//!   the keyword), linked-ref child of another alias, and find matching.
//!   Fill from event takes the member (`R1`, `L1`, ...) of the story
//!   manager event being processed ([`story`]) and fails without one or
//!   when the event is of another kind. An alias with `ALFI` also forces its reference into the named alias.
//! - Find matching reference searches the player and every persistent,
//!   non-deleted reference ("in loaded area": the player only, as nothing
//!   is loaded); find matching location searches every `LCTN`. One of
//!   those that match is taken at random; with "closest" the smallest
//!   squared distance to the player. An alias without conditions is left
//!   empty for scripts. The match conditions of a specific reference and
//!   of an external alias are asked of what fills it, those of a unique
//!   actor and a created reference of the player (CK wiki "Quest Alias
//!   Tab"); a location alias reference's of each candidate, and a specific
//!   location's not at all (TODO(unverified)). A
//!   reference is skipped when it is dead (without "allow dead"), disabled
//!   (without "allow disabled"), destroyed (without "allow destroyed"),
//!   already in an alias of the quest (without "allow reuse"), or
//!   reserved by another running quest (without "allow reserved").
//! - A location's special references, persistent references, unique
//!   actors and enable points ([`Runtime::location_lists`]) merge every
//!   version of its `LCTN` in load order. Per version: its `RC..` list
//!   removes entries of the earlier versions only (references; unique
//!   actors by NPC; enable points have no removal list), then its `LC..`
//!   and `AC..` entries are added, so a later version can add back what
//!   an earlier one removed and an entry a version adds and removes
//!   itself stays (the reading of "removed by a later plugin" is
//!   unverified). `PNAM` comes from the last version that has one.
//! - A non-optional alias that cannot be filled makes the quest refuse to
//!   start: it stays stopped with its aliases cleared and
//!   [`Runtime::refused_quests`] lists it. A refused start-game-enabled
//!   quest still gets its scripts attached, like any quest with scripts.
//!   Unfilled aliases are counted by fill type
//!   ([`Runtime::unfilled_aliases_by_fill`]).
//! - Conditions use `sky-conditions`; functions it does not evaluate pass
//!   and are counted ([`Runtime::unknown_condition_functions`]).
//!   `GetVMQuestVariable` reads 0 when the variable cannot be read (the
//!   quest's script is not attached yet); where no VM is to hand (perks,
//!   spells, story nodes) it reads the value copied out around the script
//!   run (`script_values.rs`). A reference's current location
//!   is that of the cell it is in now (`GetCurrentLocation` too, and the
//!   reference alias location fill); `Location.IsChild` is a strict
//!   descendant test. `GetIsChild` is the race `DATA` flag `0x4`,
//!   `GetIsSex` the `ACBS` female flag.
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
//! - Update registrations are per object (form, alias or effect) and
//!   clock: a new `RegisterFor[Single]Update` from any of its scripts
//!   replaces the previous one, and the event goes to all of them (CK wiki
//!   "OnUpdate - Form"). TODO(unverified): that one script's registration
//!   replaces another's and one's `UnregisterForUpdate` drops another's (the
//!   game's data leans on it: the stage fragments of `MQ106`, `MQ201`,
//!   `MQ305` and `TG05` unregister what the quest script's `OnUpdate`
//!   registered).
//!   `RegisterForUpdate` with an interval of zero or less only
//!   unregisters. Real-time updates count unpaused time; a repeating update fires at most once
//!   per [`Runtime::update`] however much time passed. Events are sent at
//!   the start of an update, before queued work runs.
//! - `Form.HasKeyword` on a reference checks its base object's `KWDA` and,
//!   for an actor, its race's; on a spell, its magic effects' too.
//!   Location-ref-type keywords are not considered.
//! - `Debug.OpenUserLog` returns false for a log that is already open or
//!   when [`MAX_USER_LOGS`] are open; `TraceUser` returns false for a log
//!   that is not open.
//! - `Debug` messages wait in a buffer of [`MAX_MESSAGES`] until
//!   [`Runtime::take_messages`]; when it is full the oldest is dropped and
//!   counted ([`Runtime::messages_dropped`]).
//! - At startup every script is attached before any property is filled,
//!   so object properties can be cast to the script types of their targets;
//!   then all `OnInit` events are sent, then start-up stage fragments run.
//!   A VMAD value for a function-backed property runs the property's
//!   setter on its own stack, queued before every `OnInit` and so run
//!   after all auto properties are filled; a setter that takes long may
//!   still overlap an `OnInit` of another object, but not of its own
//!   (a script instance runs one stack at a time). A property with
//!   neither an auto variable nor a setter (read-only, or not declared by
//!   the script) is counted in
//!   [`RuntimeStats::unfilled_properties`].
//!
//! Cells (for a host that streams them, see [`Runtime::reference_loaded`]):
//!
//! - Scripts of a non-persistent reference attach when its cell loads, not
//!   at startup; `OnInit` is sent once, on that first attach.
//! - Order on a load: `OnInit` (first time only), `OnCellAttach`, `OnLoad`;
//!   on an unload: `OnCellDetach`, `OnUnload`. Each goes to the
//!   reference's scripts and then to the aliases holding it. The CK wiki
//!   describes the events but not their order relative to each other or
//!   to `OnInit`, so this order is an unverified choice. A reference with
//!   no scripts and no alias gets nothing; a deleted one is never loaded.
//! - `OnCellLoad` follows once every reference of the cell has had those
//!   ([`Runtime::reference_cell_loaded`], sent by the host), once per
//!   attach, disabled references included (TODO(unverified) for them). The CK
//!   wiki: it comes when the 3D of every object of the cell is ready, and
//!   after `OnCellAttach`. It also says neither is sent for the first
//!   cells of a loaded save; here both are (every reference is attached
//!   anew). `OnAttachedToCell` (a reference moving into an attached cell)
//!   is not sent, and the player gets none of these.
//! - `ObjectReference.Is3DLoaded`: true for the player and for an enabled
//!   reference of a shown cell; one a script moved counts by the cell it
//!   stands in now.
//! - A script's `MoveTo` on the player queues a [`Teleport`] for
//!   [`Runtime::take_player_teleport`]: the host moves the player and
//!   loads the place. It names the cell the target stands in now, which
//!   its record may not (moved, or made at run time).
//! - `OnLoad`/`OnUnload` mean "the 3D is there", which only an enabled
//!   reference has: a disabled reference gets `OnCellAttach` but no
//!   `OnLoad` until a script enables it, and `OnUnload` when a script
//!   disables it (and on a cell unload only if it had been sent `OnLoad`).
//!   Only `Enable`/`Disable` on the reference itself is followed; a child
//!   whose enable parent flips gets no `OnLoad`/`OnUnload` (gap). Vanilla
//!   needs this: `CWArrowVolleyParentScript` starts a loop on `OnLoad`
//!   that would otherwise run in every Whiterun frame.
//! - "Detached" means not live: the script instances and their variables
//!   stay in the VM, so a reload finds the state as it was, and there is
//!   no second `OnInit` (unverified: the original may serialise the
//!   instance and re-create it) until a cell reset starts the scripts over
//!   ([`cell_resets`]). Persistent references are attached at
//!   startup and also get the load events when their cell is shown.
//! - Update registrations of an unloaded reference wait (the original's
//!   behaviour is unverified): a reference registration due meanwhile
//!   fires once on the first [`Runtime::update`] after the reload.
//! - [`Runtime::take_changed_references`] lists references scripts
//!   enabled, disabled, moved or turned, and [`Runtime::activate`] is the
//!   player's activate key.
//!
//! Factions, actors and relationships:
//!
//! - Faction membership starts from the base `NPC_` `SNAM` list (template
//!   actors, races and packages are not consulted). A member is an actor
//!   with rank 0 or more; `GetFactionRank` is -1 for anyone else.
//!   `AddToFaction` joins at rank 0 and keeps an existing rank;
//!   `SetFactionRank` also joins the faction when needed and saturates the
//!   rank to a signed byte. `RemoveFromFaction` sets a member's rank to -1,
//!   so it is no longer a member and joining again starts at rank 0. A
//!   non-faction argument or `None` does nothing.
//! - Faction reactions start from `FACT` `XNAM` (0 neutral, 1 enemy, 2
//!   ally, 3 friend; none listed is neutral). `SetAlly` and `SetEnemy`
//!   set both directions; the first bool softens this faction's reaction
//!   toward the other (friend instead of ally, neutral instead of enemy),
//!   the second the other's toward this one. `Faction.GetReaction` is
//!   bound for reading them back.
//! - `IsDead` is true for an `ACHR` with the "starts dead" record flag
//!   (`0x200`) and for actors scripts killed (`Kill`, `KillSilent`)
//!   until `Resurrect`. An essential actor (`ACBS` `0x2` of its base data, as
//!   `ActorBase.SetEssential` last set it, or an Essential reference alias
//!   holding it) goes down in bleedout instead ([`bleedout`]); a
//!   protected one (`ACBS` `0x800` or a Protected alias) does unless the
//!   player killed it. `ActorBase.SetEssential` and `SetProtected`
//!   (default true) each clear the other. The player's kills count in
//!   the misc stats ([`stats`]). `KillEssential` is `Actor.psc` script code: it clears a
//!   unique base's (`ACBS` `0x20`, `ActorBase.IsUnique`) essential flag
//!   for good and calls `Kill`. Both natives send `OnDying` then
//!   `OnDeath(killer)` (unverified for `KillSilent`, see its native); a
//!   death or resurrection is reported with the changed references. `GetLevel` of the player is
//!   its own level ([`progression`]); of another actor the level its stats
//!   are computed at ([`sky_world::base_facts`]).
//! - A **ghost** (`Actor.SetGhost` of the reference, else `ACBS`
//!   `0x20000000`): no blow or arrow touches it (no `OnHit`), and nobody
//!   else's harmful or hostile effect lands on it or takes anything, nor
//!   does a script's damage to its health. An **invulnerable** actor
//!   (`ActorBase.SetInvulnerable`, else `ACBS` `0x80000000`) is struck
//!   (`OnHit`, the fight goes on) and as unharmed. Neither gets a
//!   killmove; `Kill` still kills both (TODO(unverified)). Unlike these,
//!   essential and protected actors lose health and only do not die.
//!   Falls and traps spare ghosts and the invulnerable too. The quests
//!   lift these with `Actor.GetLeveledActorBase` (the reference's own base), Alduin's
//!   ability by its condition `IsAllowedToFly` (`SetAllowFlying`,
//!   Dragonrend), and the transformation scripts after `SetRace`, which
//!   changes no race yet and only tells the player the switch is over
//!   (`OnRaceSwitchComplete`).
//! - `AllowPCDialogue` overrides the race's "Allow PC Dialogue" flag for
//!   one reference ([`Runtime::approach`]). `Location.SetCleared` and
//!   `IsCleared`: the flag, under which the location's cells wait a
//!   cleared cell's time to reset, and the local map says "cleared" (the
//!   player killing everyone does not set it).
//! - `HasSpell` is the base's `SPLO` list plus runtime additions;
//!   `AddSpell` returns whether it added the spell (false for a form that
//!   is not a `SPEL`, or one already known). An actor's perks are
//!   those of its base (`PRKR`) and those `AddPerk` gave it
//!   ([`Runtime::actor_perks`], `HasPerk`, `RemovePerk`); what they do
//!   is in [`perks`].
//! - `GetRelationshipRank` reads `RELA` in either direction (parent and
//!   child are not told apart): rank code 0 lover is 4 down to code 8
//!   archnemesis at -4; unrelated actors give 0. It is not changed at
//!   runtime.
//! - Actor values (`GetActorValue`, `DamageActorValue`, `ModActorValue`
//!   and the rest) live in [`actor_values`]: plain data per actor, made
//!   from the NPC, race and class records on first use. Health at 0
//!   kills through the `Kill` path (essential and protected actors bleed
//!   out). `IsInCombat`, `GetCombatState` and `GetCombatTarget` follow
//!   what the game's AI reports ([`Runtime::set_combat_target`]);
//!   `StartCombat`/`StopCombat` are queued for it
//!   ([`Runtime::take_combat_requests`]).
//! - `IsCommandedActor` is true of the raised only, not of summons.
//!   `SetCrimeFaction` is stored per actor
//!   ([`RefInfo::crime_faction`]; `None` clears it, a non-faction is
//!   ignored) over the base's own (`CRIF`); bounties, crimes and their
//!   natives are in [`crime`].
//!
//! Lists, locations, locks and the rest:
//!
//! - `FormList.AddForm` appends (duplicates allowed) to the `FLST`
//!   contents, and `GetSize` counts both. `GetAt` indexes that merged
//!   list (an index out of range, or negative, gives `None`) and `HasForm`
//!   tests direct membership only: nested form lists are not searched
//!   (unverified). `AddForm` on leveled lists is
//!   stored only ([`Runtime::leveled_additions`]; `LeveledItem` takes a
//!   level and count, the others level only). Lists, spells, perks,
//!   inventory filters and keyword data stop growing at
//!   [`MAX_ENTRIES`] (this crate's own safety net).
//! - `Location.SetKeywordData` stores a value per (location, keyword)
//!   whether or not the location has the keyword; `GetKeywordData` is 0
//!   until set.
//! - A reference with `XLOC` is locked (UESP lists level 0 as "Novice", a
//!   real lock level, so a level-0 `XLOC` is locked too);
//!   `Lock(false)` unlocks it,
//!   `Lock(true)` locks any reference (level unchanged, so a lock
//!   created by script has level 0), `SetLockLevel` clamps to 0..=255. The
//!   `abAsOwner` flag is ignored. Vanilla has `XLOC` blocks with level 0.
//! - `GetOpenState` is 3 (closed) for doors and containers, else 0;
//!   `SetOpen` switches it instantly between 1 and 3 on those only. The
//!   other values (opening 2, closing 4) are never produced: the runtime
//!   state is open or shut at once; the game host plays the door model's
//!   swing over it (`ScriptHost`, see `docs/load-doors.md`).
//! - `SetActorOwner` and `SetFactionOwner` give a reference an owner (the
//!   rent-a-room scripts do, to a bed) and `GetActorOwner` and
//!   `GetFactionOwner` return the reference's own owner (a faction owner
//!   is not an actor owner and vice versa; the owner of its cell is not
//!   returned, TODO(unverified)). Saved in `OWNR` ([`owners`]).
//! - `SetDestroyed` only flips a flag ([`RefInfo::destroyed`]); damage and
//!   its stages are [`destruction`]'s.
//! - `GetEditorLocation` is the location of the cell the reference was
//!   placed in (outdoors the grid cell under it; CK wiki
//!   "GetEditorLocation - ObjectReference"), else the one its worldspace
//!   has as a whole (CK wiki "World Spaces"). `GetCurrentLocation`,
//!   `GetParentCell`, `GetInCell` and the other "where is it" questions
//!   answer for the cell it is in now; one carried in an inventory is in
//!   none. The persist location (`XLCN` of the reference) counts only
//!   beside the current one while an alias is filled (CK wiki
//!   "GetInCurrentLoc"). Its other use, which temporary actors run while
//!   the player is in their location, is not built yet.
//! - `Activate(activator, defaultProcessingOnly)` returns true. Unless
//!   `defaultProcessingOnly` is set it sends `OnActivate(activator)` to
//!   the target's scripts, also when activation is blocked or the
//!   activator is `None`; with it set no event is sent and only the
//!   default processing runs, ignoring `BlockActivation` (CK wiki; scripts
//!   call it that way from their own `OnActivate`).
//! - Default processing ([`DefaultAction`], run by the activate key
//!   ([`Runtime::activate`]) and by `Activate`), in this order: blocked
//!   activation does nothing; a locked door or container refuses (the
//!   game then opens it with its key or the lockpicking menu:
//!   [`lockpicking`]); a door with `XTEL` gives a [`Teleport`] (only one for the
//!   player is acted on: [`Runtime::activate`] returns it, a script's
//!   `Activate` queues it for [`Runtime::take_player_teleport`]; an NPC
//!   going through a load door is not modelled); another door swings open
//!   or shut (open state 1 or 3) and gets `OnOpen` or `OnClose` after
//!   `OnActivate` (the order is unverified); containers, actors (dead
//!   ones are searched), items, books, furniture and flora report the
//!   menu or action the original would start. Activators have no default
//!   processing.
//!   When it ran (neither blocked nor locked), the reference's activate
//!   children are activated too (`activate_parents`).
//! - Alias event forwarding: an event sent to a form with
//!   [`Runtime::send_event`] (`OnActivate` is the only one the runtime
//!   sends today) goes to the form's own scripts and then to the scripts
//!   of every alias that holds it right now: reference aliases for a
//!   reference, location aliases for a location (nothing sends location
//!   events yet). The order, own scripts first and then the aliases in
//!   alias table order (quest start order, alias id order), is an
//!   unverified choice; public docs say a script on a reference alias
//!   receives the events of the reference but not in which order. An
//!   alias that was cleared or moved no longer gets them. Update events
//!   are not forwarded: `OnUpdate` goes to every script of the object
//!   that registered (a quest's own scripts for one its stage fragment
//!   made), never from an alias to its reference or back (CK wiki
//!   "RegisterForSingleUpdate - Form", "OnUpdate - Form").
//! - `Keyword.SendStoryEvent` is logged as [`Message::StoryEvent`], sent to
//!   the story manager ([`story`]) and returns false;
//!   `SendStoryEventAndWait` does the same and returns whether a quest
//!   started.
//! - `HasLOS` and the line of sight registrations are answered by the
//!   host (see [`sight`]).
//! - `RegisterForSleep`, `RegisterForTrackedStatsEvent` and
//!   `AddInventoryEventFilter` are stored per script instance (the script
//!   that made the call). The sleep events are
//!   sent ([`Runtime::send_sleep_start`]), the tracked stats one never is.
//!   Filters are kept once each.
//! - `SetNoFavorAllowed` and `IgnoreFriendlyHits` are stored
//!   ([`RefInfo`]); the host refuses a follower's order on the former's
//!   ([`favor`]), friendly fire asks the latter ([`regard`]).
//! - What a quest and its objectives do is queued for the player
//!   ([`notices`]), and a quest's first objective makes it active when no
//!   other is.
//! - `Quest.IsActive`/`SetActive`: a quest is active when set so; only a
//!   running quest can become active (`SetActive(true)` returns false
//!   otherwise) and stopping a quest clears it. `IsStopped` is "not
//!   running and not stopping", including a quest that never ran. `Reset` clears the
//!   stage (to 0), stages done, log, objectives and the completed and
//!   failed flags, and leaves the quest running, active and its aliases
//!   filled; it does nothing to a stopped or a Run Once quest.
//!   `CompleteAllObjectives`/`FailAllObjectives` mark every objective the
//!   quest defines (`QOBJ`) or scripts touched, without displaying them.
//!   `UpdateCurrentInstanceGlobal` returns whether its argument is a
//!   global variable; quest text display globals are not modelled.

mod activate_parents;
pub use activate_choices::{Choice, ChoiceBox};
pub use activate_parents::{MAX_DELAYED, check_left};
pub use critters::{MAX_SCALE, check_scale};
pub use deleting::MAX_DELETING;
mod activate_choices;
mod activation;
pub mod actor_values;
mod actors;
pub use actors::MAX_FORCED_LANDINGS;
pub mod alchemy;
mod alias_area;
mod alias_index;
pub mod alias_items;
mod alias_packages;
pub mod ambient;
pub mod anim_events;
mod attach_events;
pub mod barks;
pub mod barter;
pub mod bleedout;
pub mod bodies;
pub mod books;
mod bound;
pub mod breath;
pub mod cell_resets;
pub mod character;
mod clearing;
mod conditions;
pub mod copies;
pub mod crafting;
mod created;
mod greet;
pub mod harvest;
pub mod object_state;
pub mod reset_natives;
pub mod torch;
mod translate;
pub use created::{Blast, LooseItem};
pub use translate::{MAX_TRANSLATIONS, ModelNode, NodeSource, Translation};
pub mod actor_bodies;
pub mod crime;
mod critters;
mod deleting;
pub mod destruction;
pub mod dialogue;
pub mod enchanting;
mod error;
mod explosions;
pub use explosions::{Explosion, Hazard};
pub mod fall;
pub mod favor;
pub mod favorites;
pub mod followers;
mod forms;
mod handle;
pub mod image_space;
pub mod inventory;
mod item_scripts;
pub mod items;
mod level_hold;
pub mod load_screens;
pub mod location_events;
pub mod lockpicking;
pub mod magic;
pub mod markers;
mod message;
mod natives;
mod natives_answers;
mod natives_basics;
mod natives_crime;
mod natives_items;
mod natives_opening;
mod natives_world;
pub mod notices;
pub mod outfits;
pub mod owners;
pub mod perk_tree;
pub mod perks;
pub mod pickpocket;
pub mod player_controls;
pub mod player_marker;
pub mod progression;
pub mod quest;
mod quest_objects;
mod quest_targets;
pub mod ragdoll;
mod reanimate;
pub mod regard;
pub mod remarks;
mod runtime;
mod runtime_items;
pub mod said_by;
pub mod scene_idles;
pub mod scenes;
pub mod script_effects;
mod script_values;
pub mod scripts;
mod shout_lines;
pub mod shouts;
pub mod sight;
pub mod smithing;
mod snapshot;
mod sound;
pub mod speech;
mod state;
pub mod stats;
pub mod story;
pub mod story_events;
mod summary;
pub mod survival;
pub mod teammates;
mod template_scripts;
pub mod tether;
pub mod text_tags;
mod time_skip;
pub mod training;
pub mod traps;
pub mod triggers;
pub mod use_events;
pub mod vehicle;
mod weather;

pub use activation::{DefaultAction, Teleport};
pub use actors::{Approach, MAX_ENTRIES};
pub use alias_packages::AliasPackage;
pub use anim_events::{
    AnimationGraph, AnimationRegistration, AnimationRequest, MAX_ANIMATION_REQUESTS,
};
pub use conditions::{CREATED_PLUGIN, LocationEnablePoint, LocationLists, UniqueActor};
pub use copies::ItemCopy;
pub use dialogue::{
    DialogueLine, DialogueText, NamesOf, ObjectNames, SayStage, ScriptedSay, SpokenResponse,
    TopicChoice,
};
pub use error::{Error, Result};
pub use forms::{EventKind, LeveledAddition};
pub use greet::OpeningTopic;
pub use handle::{
    Target, alias_handle, effect_handle, form_handle, handle_target, papyrus_type, player_base,
    player_ref,
};
pub use message::{Question, SavedQuestion, put_args};
pub use natives::{IMPLEMENTED, PLAYER_EYE_HEIGHT};
pub use natives_opening::SaveRequest;
pub use notices::{ObjectiveChange, QuestNotice};
pub use player_marker::PlayerMarker;
pub use quest::{EarlierRun, ObjectiveState, QuestStatus};
pub use quest_targets::{MAX_QUEST_TARGETS, QuestTarget};
pub use runtime::{
    Activated, EnableChanges, LoadedRef, MAX_QUEUED_TELEPORTS, PackagePhase, Placement, RefInfo,
    Runtime, RuntimeStats, StartupReport,
};
pub use snapshot::{
    ActorSnapshot, ActorValuesSnapshot, AliasSnapshot, CommandSnapshot, InventorySnapshot,
    ItemsSnapshot, RefSnapshot, RuntimeRestoreReport, RuntimeSnapshot, TimerSnapshot,
};
pub use sound::{MAX_SOUND_REQUESTS, SoundPlay, SoundRequest};
pub use state::{MAX_MESSAGES, MAX_USER_LOGS, Message};
pub use summary::{LogSummary, summarize_log};
pub use weather::{
    SKY_MODE_DOME_ONLY, SKY_MODE_FULL, SKY_MODE_INTERIOR, SKY_MODE_NONE, WeatherState,
};

/// Instructions the runtime lets the VM run between passes over its
/// command queue.
pub const SLICE_OPS: u64 = 2_000;
