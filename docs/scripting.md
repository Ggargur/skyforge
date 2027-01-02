# Scripting

Skyforge runs the game's own compiled Papyrus scripts (`.pex`). Three crates
do it:

| Crate | Job |
|---|---|
| `sky-pex` | Reads, writes and disassembles `.pex` files |
| `sky-papyrus` | The VM: values and casts, all 36 opcodes, states, events, latent waits, a green-thread scheduler with a per-frame budget |
| `sky-runtime` | Binds the VM to the load order: game state and the native functions |

## New game

A new game:

1. Starts the start-game-enabled quests: fills their aliases, attaches their
   scripts from `VMAD` with their properties, runs `OnInit` and the start-up
   stage fragments.
2. Attaches the scripts of the other quests and of persistent references.

**Aliases** are filled by every fill type except "from event": find matching
with its conditions, location alias reference, external, created reference,
and so on. A quest whose non-optional alias cannot be filled refuses to
start. Over the vanilla masters no quest is refused. Whoever fills an alias
is given its items ([Items](items.md#what-a-quest-alias-gives)).

A find matching reference alias "in loaded area" is offered the references
the host has loaded (193 aliases of 46 quests in the five masters, 17 of 3 in
Survival Mode), nearest the player first when it asks for the closest, and in a
random order when it does not (CK wiki
[Quest Alias Tab](https://ck.uesp.net/wiki/Quest_Alias_Tab)), so any match may
be taken. The player is not offered. TODO(unverified): an inference from the
masters, where no such alias excludes him while aliases that search everywhere
do, and many would always begin with him as the closest. A
match condition the alias cannot do without (`IsInList`, `GetIsID`,
`GetInFaction`, `GetIsRace`, `GetIsVoiceType`) narrows them before any is
tested (`sky_runtime`'s `alias_area`), so a quest that starts every few
seconds costs about a millisecond in Whiterun.

**Stages** run the fragment of every log entry (the Creation Kit's "stage item")
whose conditions pass, in the record's order, and take the complete and fail
flags of each (CK wiki "Quest Stages Tab"); a stage without entries runs
fragment 0. The conditions are all judged before the first fragment runs
(TODO(unverified): the page does not say). Every passing entry with a journal
text goes into the log, so the last of them is the one shown.

A **shut-down stage** runs each time its quest stops (CK wiki "Quest Stages
Tab"): by `Stop()`, by a scene that stops it, or set by a script, which stops
the quest after the last of its fragments. Until they end the quest is stopping:
its aliases hold, `IsStopping` is true, a `Stop()` in them does nothing and
`Start()` is refused (TODO(unverified)). Once set in a run, the stop does not
run it again (TODO(unverified)). The quest's and its aliases' registered updates
end with it (CK wiki "RegisterForUpdate - Form"). Complete and fail entries do
not stop a quest: "a completed quest can still be running" (CK wiki "Quest
Stages Tab"). `SetStage` returns without waiting for the fragments (#516).

**Where someone is.** `GetInCell`, `GetInSameCell`, `GetInWorldspace`,
`IsInInterior`, `GetParentCell` and the current location answer for the cell a
reference is in now: where `MoveTo` or the simulation put it, the player's as
the host says; outdoors the grid cell under it; none for a reference carried
in an inventory. The editor location is that of the cell it was placed in,
else (outdoors) its worldspace's `XLCN` (CK wiki "World Spaces"). The
reference's own `XLCN` is its persist location (CK wiki "Reference"):
`GetInCurrentLoc` counts it too while an alias is filled (CK wiki
"GetInCurrentLoc"). What it also decides, which temporary actors run while
the player is in their location, is not built yet.

**Template scripts.** An actor whose record has the `ACBS` template flag
"Use Script" runs the scripts of its `TPLT` template, down the chain while the
next record has the flag too, a leveled list picked for the reference as for
its looks. Scripts of its own stay, their property values winning on a script
both carry; the CK wiki's "Template Data" says they are ignored, which the
data speaks against (`MQ304Alduin`'s death is in one). TODO(unverified).
A cell reset's new pick brings the new scripts and drops
the old. A save from before gets the missing ones when it is loaded, `OnInit`
sent to those alone; a dragon it already holds dead gives no soul. This is how
`MQ104Dragon` and `MQ106Dragon` burn and give their soul (`dragonActorSCRIPT`);
the skin that burns away is a `PlaySubGraphAnimation`, which is not built
(#448).

**Conditions** are evaluated by `sky-conditions`. Functions it does not know
pass, and are counted by name.

**Properties.** A `VMAD` value for a function-backed property runs its setter.

`--new-game` also starts the opening quest, `MQ101`, whose script moves the
player to where it begins, takes the controls and fades in from black. It
reaches stage 15, and the ride goes on from there by itself: the lead riders
are on their horses ([Riders and horses](ai.md#riders-and-horses)), whose
passing sets stages 20 and 22, and the cart horses' patrols and triggers take
the quest to stage 41, about four minutes after 15
([#288](https://github.com/Ggargur/skyforge/issues/288)). In Helgen's square
the AI takes the player at stage 70 and walks it into the line. The quest
stops at stage 85: the first prisoner's execution does not happen yet.

## Natives

A script's code may name the variable behind a parent's auto property
(`::Name_var`) as if it were its own; the VM finds it in the parent. 117 of
the 15162 scripts in the game's archives do (Survival Mode's needs, the trap
scripts, the Companions' radiant quests).

Bound natives cover quests, stages, objectives, aliases, references, locks and
open state, factions, actors, actor values and combat state, kill and
resurrect, essential, protected and bleedout, misc stats (`QueryStat`,
`IncrementStat`), map markers ([UI](ui.md#map-markers)), form and leveled lists, locations, linked refs, globals, sound and
music, weather, `Debug`, and update registrations (one per form, alias or
effect and clock; `OnUpdate` reaches every script of it, as CK wiki
"OnUpdate - Form" says, so a quest script hears what its stage fragment
registered). Among the answers
(`sky_runtime`'s `natives_answers`): `Location.GetRefTypeAliveCount` (the
location's own special references, alive and enabled), `Form.GetGoldValue`
(-1 without a value, the base of a placed reference or of an enchanted
item), `Actor.ResetHealthAndLimbs` (the health damage goes; no limb damage
is kept) and `Actor.GetDialogueTarget`
([Dialogue](dialogue.md#faces-turning-scripted-lines)).

`GetStage` and `GetCurrentStageID` answer the highest stage done, as the
shipped `Quest.psc` says: a lower stage set later runs its fragment without
moving the quest back.

A quest without "Run Once" is reset when it starts again (CK wiki "Quest Data
Tab"): stage, stages done, log, objectives, the completed and failed flags and
its scripts' variables start over, and its aliases fill anew, so a stage's
fragment runs again. The reset is at the start: a stopped quest still answers
`GetStageDone` of its last run, and a start whose aliases cannot fill resets
nothing. `Quest.Reset` does the same to a running quest and nothing to a
stopped one ("Reset - Quest") or a Run Once one. No call to it was found in
the game's scripts. A Run Once quest does not start a second time (TODO(unverified): the
page does not say; world encounters and intro scenes of the story manager
could play again).

The journal keeps the last finished run of a reset quest, listed as completed
beside the new run until that one is over, and the stats count a quest the
first time it is completed (UESP "Companions": a radiant quest done twice
"counts as 1"). TODO(unverified): what the original's journal shows.

Before it starts a quest, the story manager asks the node's conditions on it
and the quest's own "Story Manager Conditions" (xEdit's name for those after
`NEXT`). `ClearSkiesQuest`, whose node has none, would otherwise take every
script event, over and over.

A condition on a quest's script variable (`GetVMQuestVariable`) stands in
story nodes, perks, spells and enchantments too, which are asked from the
state alone. The variables they name are read from the data once, and their
values copied out of the VM before and after each script run
(`script_values.rs`); such a condition sees a change one update late at most.

`Quest.Start()`, a `SetStage` that starts its quest and a
`SendStoryEventAndWait` that starts one return once the quest's scripts and
alias scripts have been reset: the calling stack is suspended until then,
so what it writes to the quest next stays. The reset is in place, so a
script that starts its own quest goes on with the initial variables and its
properties filled.

`Game.RequestSave` and `RequestAutoSave` are carried out by the viewer once
saving is allowed, no load is in progress and the player has arrived where
the scripts sent it (the autosave setting applies). `Message.ShowAsHelpMessage` and `ResetHelpMessage` show on the
HUD's tutorial hint until their input event is performed; the text's input
tags become key names, not button art. Also: `MoveToMyEditorLocation`,
`GetDistance`, `GetWorldSpace`, `Cell.IsInterior`, `FormList.Find` and
`Game.UsingGamepad` (no gamepad is read). `GetDistance` between two interiors
or worldspaces is the largest float (the CK wiki's page says "a very large
number"), for the script function and for the conditions `GetDistance` and
`GetWithinDistance` alike.

Magic: `Spell.Cast`, `RemoteCast` and `IsHostile`, `Scroll.Cast`, the actor's
`AddSpell`, `RemoveSpell`, `HasSpell`, `DispelSpell`, `DispelAllSpells`,
`HasMagicEffect`, `HasMagicEffectWithKeyword`, `DoCombatSpellApply`,
`EquipSpell`, `UnequipSpell` and `GetEquippedSpell`, and on
`ActiveMagicEffect` `Dispel`, `GetBaseObject`, `GetTargetActor`,
`GetCasterActor` and the update registrations. A magic effect's scripts get
`OnEffectStart` and `OnEffectFinish`; the target gets `OnMagicEffectApply`.
See [Magic](magic.md#scripts).

Perks, stealth and crime: `AddPerk`, `RemovePerk`, `HasPerk`, `IsSneaking`,
`IsDetectedBy`, `IsGuard`, the crime faction and alarm functions of the
actor, and the faction's bounty functions (`GetCrimeGold`, `ModCrimeGold`,
`PlayerPayCrimeGold`, `SendPlayerToJail` and the rest). The conditions
`IsGuard` and `GetCrimeGold` are evaluated. See
[Perks, stealth and crime](perks-and-crime.md#scripts-and-conditions).

Effects scripts play: `EffectShader.Play`/`Stop` (an `EFSH`) and
`VisualEffect.Play`/`Stop` (an `RFCT`: an art object, a shader and flags),
for the seconds asked, negative for until stopped, as the shipped scripts'
comments say. They are drawn as a spell's hit shader and hit art are
([Spell effects](magic.md#spell-effects)): on an actor the membrane, skin
particles and addon models; on a thing the membrane over its model (no
particles or addons yet) and the art where it stands. A visual effect's art
turns to the object named when its flags ask (TODO(unverified): that the
art's front is +Y), and one attached to the camera follows the
eye. Nothing is drawn on an actor or thing that is not shown.
A cell reset ends them, and so does the end of a reference made at play (a
summoned creature sent away). TODO(unverified): that death,
disabling and leaving the cell do not, and that playing one again starts it
over.

Bodies and the view (`sky_runtime::actor_bodies`):

- `Actor.SetAlpha` draws an actor see-through, what it wears and holds with
  it (copies of its materials, blended, the alpha test's threshold scaled so
  the cut-outs keep their shape). A fade takes one second over the whole
  range and the player never goes under 0.1 (both TODO(unverified)). Spell
  effects, membranes and addon models on a faded actor are not faded.
  Blended draws write no depth, so a see-through body shows its far parts.
- `Actor.AttachAshPile` places the pile where the actor is; activating it
  opens the actor. `None` is `DefaultAshPile1` (TODO(unverified)); a leveled
  list is not resolved. `Actor.SetCriticalStage` 2 and 4 take the body out of
  sight and reach; the player is never removed. Coming back to life, by a
  script or a cell reset, and `Delete` give the body back and take the pile.
  The living keep theirs through a reset (TODO(unverified)).
- `Game.ForceFirstPerson` and `ForceThirdPerson` switch the view once; the
  player's own switch and wheel go on as before. No third person while the
  player rides a vehicle, is in a killmove, is down or dead
  (TODO(unverified)). On furniture the view stays third person (at a
  crafting bench, the bench's camera); the switch shows once the player is
  up.
- `Game.ShakeCamera` turns the view to and fro (angle and rate chosen by
  eye, TODO(unverified)) for `fCameraShakeTime` (1.25 s) when no time is
  given. With a source, full up to 2000 units and nothing past 4500
  (`fCameraShakeDistFadeStart` and `...FadeDelta`, the falloff
  TODO(unverified)), and nothing from another space. What the player aims at
  does not move. A new shake takes the place of the one under way; none lasts
  past a minute. It stands still with a paused game, goes on in dialogue, and
  ends when a save loads or the player is put somewhere else (a load door,
  fast travel, `MoveTo`).

Line of sight: `Actor.HasLOS`, `RegisterForLOS`,
`RegisterForSingleLOSGain`, `RegisterForSingleLOSLost` and
`UnregisterForLOS` (on a form, an alias or an active effect), with
`OnGainLOS` and `OnLostLOS`. The runtime keeps what is asked and the game
answers it in its AI tick, four pairs a frame of at most three rays each:
the `HasLOS` calls first, then the registrations in turn, so with many
registrations each is looked at less often. The player sees what is in
the camera's picture, an actor what is in its view cone and reach (the
senses' settings), and both only where a ray to the target's top, middle
or bottom is clear. `HasLOS` returns a frame later; where no game has
asked for pairs yet it returns false at once. While one of the two is in
a cell not loaded, a call returns false and a registration hears nothing.
The registrations are saved; a load ends a waiting `HasLOS` with false.
See `sky_runtime::sight` for what is unverified.

A property of an engine type that is functions (`GlobalVariable.Value`,
`ObjectReference.X`) is read and written on an object with no script
attached; an auto property needs one.

Animation events: `RegisterForAnimationEvent` and
`UnregisterForAnimationEvent` (on a form, an alias or an active effect),
`OnAnimationEvent` and `OnAnimationEventUnregistered`,
`Debug.SendAnimationEvent`, `PlayAnimation`, `PlayAnimationAndWait`,
`PlayIdle` and `PlayIdleWithTarget`. The viewer tells the runtime which
actors (and the player) have a behavior graph and the events it knows;
registering fails without one, or for an event the graph does not know. A
registration belongs to the script that made it, the events of a frame
arrive in the order the graph raised them, and a registration is dropped
(with `OnAnimationEventUnregistered`) when the actor's graph goes, or
when the active effect that made it ends. The events scripts send go to
the graph the next AI tick. The player's graph runs after the frame's
scripts, so its events reach scripts (and a wait on the player returns)
one frame after the graph raised them. The first person graph's events end
the player's waits too (the first boat ride to Solstheim waits for one that
it alone raises), and `OnAnimationEvent` hears the third person's only;
without a first person graph `WaitForAnimationEvent` on the player returns
false (TODO(unverified): which graph the original listens to). A load ends
every `PlayAnimationAndWait` and `WaitForAnimationEvent` with false, since
the graphs start over. Not done:
`GetAnimationVariable*` and `SetAnimationVariable*`, `PlayGamebryoAnimation`,
`PlaySubGraphAnimation`. Registrations are kept in saves (the `ANRG`
section; TODO(unverified) that the game keeps them), so that the opening's
quest still hears the dragon's landing after a load.

### Objects that move

A loaded `ACTI` or `MSTT` whose model names a behavior project
(`BSBehaviorGraphExtraData`: levers, pull chains, portcullises, puzzle
pillars; of the movable statics the hall that falls in on Helgen's keep,
barriers and fire pillars) has a graph too, run by the same code as the actors'
(`sky_game::objects`). Its events reach scripts, the nodes its animations
move are drawn moved, and their collision goes with them. Only a graph on
its way somewhere is stepped, so one standing still costs nothing per frame;
it rests after 10 s without change, and a `PlayAnimationAndWait` still
waiting then returns false (TODO(unverified): what the original does).
Their `UserControlled` clips, the frames they rest in, stand at their
`userControlledTimeFraction` of their length (the opened frame of a wall, a
gate or a door has 1). Dragon perches with a graph are read as activators
are: the wall of Helgen's tower is one, which opens when the dragon sits
on it ([AI](ai.md#who-flies)).

The state an object was left in (the state each machine of its graph is
in) is kept per reference and saved (`sky_runtime::object_state`): after an
unload or a load it starts there, run on until it rests before it is first
posed, so a turned pillar is not seen turning again. A cell reset takes it
back, except for a reference flagged "No Respawn" or in an encounter zone
that never resets (CK wiki "Cell Reset"; the flag's bit after xEdit;
`Cell.Reset` passes over the cell's own zone). The
reset starts the object's scripts over too
([Progression](progression.md#resets)). A
`PlayAnimationAndWait` on an object at rest whose state ignores the event
returns false at once (TODO(unverified): what the original does): shut
gates ignore the `close` that `default2StateActivator`'s `OnLoad` sends,
and its late `EnableLinkChain` would otherwise close the collision of a
gate opened meanwhile. An event sent right after the graph raised one of
its own waits an update, since a graph takes one change at a time: a trap
told to swing back when it says it is done would otherwise stay out.

**Sequences.** A state of such a graph may play one of the model's own
sequences (`BGSGamebryoSequenceGenerator`: word walls, the words on High
Hrothgar's floor) instead of an animation. The sequence runs while the state
is played, on the model's effect and nodes, and each line of its text keys is
raised as an event: scripts hear it, and the graph takes it where its state
has a transition for it (a word leaves `Play` on `end`, and its script then
enables the trigger that teaches). No public source says how the original
raises them; the graphs' transitions and the scripts' waits are on these
names and nothing else in the graph raises them (TODO(unverified)). A graph
with a sequence that has not run once is not at rest, however long. How far a
sequence is is not saved: after a load or a return, one whose state takes
one of its keys plays from the start again, so that the event still comes,
and any other stands at its end. A collision does not follow a node that a
sequence moves.

`WaitForAnimationEvent` suspends the same way without sending anything
(CK wiki "WaitForAnimationEvent - ObjectReference"). The traps' scripts
tell by it when their part starts and stops striking; a graph that lacks
the event returns false at once.

**Trap hits.** Colliders on the trap layer (`SKYL_TRAP`, 14) that a moving
graph carries are tried against the characters. A touch sends the trap
`OnTrapHitStart` and `OnTrapHit`, then `OnTrapHit` while it lasts (every
0.5 s of game time, whatever the frame rate) and `OnTrapHitStop` when the
two have been apart for 0.25 s (TODO(unverified): both times). What its
script orders with `ProcessTrapHit` is dealt by the combat: damage less
armour, times the difficulty for the player, with stagger, and for the
player alone a shove (`sky_game::combat`, `traps.rs`).
`CalculateEncounterLevel` gives the leveled damage its level. Contacts are
not saved: after a load, a moving trap still against someone strikes again.

**Traps that fire a weapon.** `Weapon.Fire` from an object (CK wiki "Fire
- Weapon": dart ports) sends the ammo's projectile from the object along
its +Y axis, with the damage of the weapon and the ammo and the weapon's
enchantment (the darts' poison). It flies as an arrow does, except that it
passes through its own port; no one is blamed for what it hits, so there is
no crime and nobody turns hostile. A shot with no damage and no enchantment
is not fired, unless its projectile
has the explosion flag (`PROJ` `DATA` 0x2: ballista bolts, catapult shots),
whose [explosion](combat.md#explosions) then does the harm, if any: the
dust that plates and traps drop flags `FXdustProjectileTiny`, `Sm` and `Med`,
so it is fired too.

**Traps that cast a spell.** `Spell.Cast` and `RemoteCast` with an object as
the source (CK wiki "Cast - Spell", "RemoteCast - Spell": flame statues) send
the spell from the object, at the target if one is given, else along its +Y
axis. It goes as an actor's spell does, so walls stop it (not the object's
own collision, nor a solid it is set into) and resistances and wards count.
A concentration spell streams until `InterruptCast` ("InterruptCast -
ObjectReference"), until the object casts again or is no longer loaded, or a
game is loaded; streams are not saved. A `Cast` blames nobody: no crime and
nobody turns hostile. A `RemoteCast` blames the actor it names. Nothing is
cast from or at what is not loaded.

The `MagicTrap` soul gem traps still do not fire: their script arms them
when the gem's base is one of the six filled gems of the list
`trapSoulGems`, and the gems placed on them are `DummySoulGem`, which is not
in it. How the original arms them is not known.

Not done (issue #478): the soul gem traps; the flames of the flame pillars,
which do not move here, so nothing touches them in play (a touch sent by
hand places their explosion); `InterruptCast` on an actor;
`Weapon.Fire` from an actor;
the crossbow traps have not been played; falling
rocks and other traps that are loose bodies; the push of others than the
player; blocking a trap or a dart; models that move by themselves stand
still until sent an event; the clips' and sequences' sounds; an object that is disabled
keeps its graph; an object created at run time, and one whose base is not
an `ACTI`, a dragon perch or a bench (other furniture, traps of another
kind), has none. So the lever of Bleak Falls Barrow's pillar puzzle, a
piece of furniture, does not move when pulled.

**Benches** (the workbenches with a graph, and the sawmill) work with
whoever uses them, the player or another. No public page we know says how, but the
data does: the vanilla human graph raises `BlacksmithSharpeningWheelSpin`,
`Bellows`, `Hammer`, `SlavePush`, `MillLogPileLoadStart`, names nothing in it
waits for and the benches' own graphs take. So the bench is sent every event
its user's graph raises, from when the user is on its marker until its graph
is off it. The bench's clips move its nodes (the grindstone's wheel and
pedal) and its states' model sequences play on its effect and nodes: the
grindstone's `Sparks`, the forge's `Bellows`, `Hammer`, `Temper` and
`Discard`, each started over when the user raises its name again. A sequence
blended beside a clip with no weight plays all the same (TODO(unverified);
`Sparks` is blended so). Once the user is gone, however it went, the bench is
sent `IdleForceDefaultState` and `end` and stops being stepped ten seconds
later, back as it was (TODO(unverified): what the original sends). The
sawmill's graph takes neither: the log its user loaded lies on the chute
until its script, woken by the lever, has it cut. A bench that a script has
sent on is stepped from then, whoever leaves it: the cut takes 49 seconds,
and the player may sit down there again meanwhile. A bench's states are not
saved: a load finds nobody at it, and no log on the chute, though the
sawmill's script may still say one is ready (the next pull of the lever then
cuts nothing, and the script is back at waiting).

Not done there: the forge's leather bellows is a skinned shape and keeps its
form while its rope, pulleys and handle move; the smelter rests, for the
human graph raises nothing its `Pour` or `break` take; the cooking spit has
not been played; the benches' sounds (#516); other furniture with a graph
(levers, the dwemer pipes and ports, coffins, shackles).

`ObjectReference.AddDependentAnimatedObjectReference` makes another actor
play what `PlayIdle` then plays on this one, until
`RemoveDependentAnimatedObjectReference`. The behaviour is inferred from the
executioner's block and unverified (`runtime/src/scene_idles.rs`).

Items: `AddItem`, `RemoveItem`, `RemoveAllItems`, `GetItemCount`,
`DropObject`, `PlaceAtMe`, `EquipItem`, `UnequipItem`, `IsEquipped`,
`GetEquippedWeapon`, `GetEquippedArmorInSlot` and `GetEquippedShield`, with
the events `OnItemAdded`, `OnItemRemoved` (through
`AddInventoryEventFilter`), `OnContainerChanged`, `OnEquipped` and
`OnUnequipped`. See [Items](items.md#scripts), and
[what scripts place](items.md#what-scripts-place) for `PlaceAtMe` of other
forms.

A script and a condition answer the same question with the same rule, written
once on the runtime's `State` (`runtime/tests/it/shared_answers.rs` asks
both):

- `HasKeyword`: the form's own keywords (a reference has its base's), an
  actor's race's (also the race the player chose) and a spell's effects'.
  Only the condition also counts the effects of a scroll, an enchantment, a
  potion or an ingredient: the CK wiki's "HasKeyword - Form" leaves the last
  two out for scripts and names no scroll or enchantment (unverified). That
  an actor has its race's keywords for `HasKeyword` is read off the game's
  data (unverified).
- `GetItemCount` (and the condition `GetGold`): a form list is the sum of its
  forms' counts, and a holder nobody opened counts what its record puts in
  it, leveled lists rolled (TODO(unverified): the CK wiki's "GetItemCount -
  ObjectReference" says the function does not work properly on a holder with
  leveled lists). Asking stores nothing and decides no level. Menus, trade
  and crafting ask what is stored instead, except for a vendor's own gold,
  which trade counts the same way.
- `GetDeadCount` (`ActorBase`): the actors of that base that are dead and did
  not start dead; one brought back to life is no longer counted (the CK
  wiki's "GetDeadCount - ActorBase": the actors of the base "that are dead").
  TODO(unverified): the condition's page says "have been killed", which could
  count more. It is counted over the references the runtime holds, once after
  a death or a return to life and then looked up; the dead flags are saved, so
  nothing else is.

Also, by what the game's script sources say of each: `Math.abs`, `Floor`,
`sqrt`, `cos`, `sin` (degrees) and `pow`; `Utility.GetCurrentGameTime` (the
`GameDaysPassed` global) and `GetCurrentRealTime`; on `ObjectReference`
`PlaceActorAtMe` (its level modifier and encounter zone are not applied),
`GetNthLinkedRef` and `IsInDialogueWithPlayer`; `Actor.ModFactionRank` (one
who is not in the faction stays out, unverified); and `Cell.IsAttached` (the
cell is shown). `GetParentCell` of a reference in a worldspace's persistent
cell is the grid cell it stands in (unverified), so that asking whether it is
attached works outdoors too.

A native that is not bound logs as unbound, returns `None` and the script goes
on: a condition on it is false, a number 0, and nothing waits for it. The
viewer prints the count on exit (#47). The census over the five masters' scripts
lists every native they call that is not bound, by how many quests' records
reach it:

```sh
cargo test -p sky-runtime --test it natives_census:: -- --ignored --nocapture
```

The semantics the public docs leave open are listed in the crate docs.

Carts: `ObjectReference.TetherToHorse` ties a cart to a horse (`None` unties
it) and `SetMotionType` holds a tied cart (keyframed or fixed) or lets it
follow; on other references it does nothing yet. The ties are saved. See
[Physics](physics.md#carts).

Riders: `Actor.SetVehicle` ties an actor, the player included, to a vehicle
(`None` or the actor itself lets it go). Each frame, after the carts have
moved, the rider's root is the vehicle's origin, tilted as it is: the cart
idles hold the body at its seat from there. It neither walks nor falls.
`PlayIdle` with those idles works from standing, because their events are
global wildcards of the behavior graph's cart machine. An exit idle walks
the root out by the clip's root motion; when the clip is over the ride ends
on the ground, the scripts get `ExitCartEnd` and the packages go on. The
prisoners' exit clips also raise `OffsetBoundStandingStart` or
`...CartStart` before their end, while the graph is still in its cart state
where no arm machine runs: the event is sent again once the graph has left
it, so they stand and walk with their hands bound (TODO(unverified): how the
original carries it over). Stage 100's `OffsetStop` lets Ralof and Ulfric
loose. Graph states are not saved, so after a load their hands hang free;
the player's graph outlives the load and is made to let go. The player's
view is from the head of the idle, turns with the cart, and the body is not
drawn from there in first person. The way the seated player faces is the
body's (`NPC COM`) in the idle; with no cart idle playing (not yet, or after
a load of a save that keeps none) it stays as it was against the cart.
Graphs are not saved, so the `IdleCart...` event each rider was last told
(`PlayIdle`, `SendAnimationEvent`) is, and a load tells it to the rider's
graph again.

## The player's controls

`DisablePlayerControls`, `EnablePlayerControls`, the `Is...ControlsEnabled`
functions, `SetInChargen`, `SetRestrained` on the player,
`ShowFirstPersonGeometry`, `SetSittingRotation`, `SetHudCartMode`,
`FadeOutGame` and `SetPlayerAIDriven` are bound. All of it is saved (section
`CTRL`). While the AI drives the player, its packages walk it and the
movement keys do nothing ([The player, driven](ai.md#the-player-driven)).

`ImageSpaceModifier`'s `Apply`, `ApplyCrossFade`, `PopTo`, `Remove` and
`RemoveCrossFade` run `IMAD` records (`runtime/src/image_space.rs` says
how, and what of it is unverified). The running ones are saved at the end
of the `CTRL` section.

- There is one set of flags, not one per script: any `EnablePlayerControls`
  gives a control back. `false` for a control leaves it as it is. Camera
  switching alone is held per system (`aiDisablePOVType`).
- Taking movement takes sneaking and activating with it, stops the movement
  keys and puts the HUD in its `MovementDisabled` mode. The pause key still
  opens the journal's system page, which is all there is without the
  journal tabs.
- Character generation refuses saving and waiting, and says
  `sCharGenControlsDisabled` when a taken control is tried.
- While the `SittingAngleLimit` global is set, the first person view turns
  only that many radians to each side of the seat's heading.
- The seat's heading is the way a rider faces now; off a vehicle, the way
  the view looked when the limit was first seen. `SetSittingRotation`'s
  degrees are from it, to the right (the CK wiki's example: -90 looks left).
  The opening's -55 on the cart looks across it at Ralof. A ride that begins
  keeps the view's turn against the seat, and so does a load.

`SetRestrained` on another actor holds it: it neither walks (nor does the
horse under it) nor turns, does not fight or act its package, and a flier in
the air comes down. One exception: unless it is talking, it goes onto the
marker its `Sit`, `Sleep` or `UseIdleMarker` package has claimed. The stables'
carriage horse is restrained as its cell loads and would else never get into
harness, nor Dawnguard's castle thralls (`DLC1CasteThrallSleepLinkedRef`
restrains them as it begins) into their bedrolls; `TODO(unverified)` how the
original has them there. It still picks packages, detects, talks, may be hit
and knocked down (CK wiki "SetRestrained - Actor" says only that it does not
move and goes on thinking and talking; the rest is unverified). `Resurrect`, a
reset and a delete clear it. Not done: the page's "unflags it as unconscious"
(`SetUnconscious` is not bound).

Not done: the journal's tabs are not locked once it is open; a fade to white
is drawn black.

## Scripts in the viewer

With `--cell` or `--worldspace` the viewer runs scripts in the frame loop.
`--no-scripts` turns them off.

**Startup.** The runtime starts a new game on a worker thread, about 1.4 s
over the vanilla masters. The window and the first frame never wait for it.
Cells that stream in before it is ready show by their record flags and are
reconciled when it arrives.

**Made references.** What `PlaceAtMe`, `PlaceActorAtMe` or `DropObject`
makes has its scripts before the caller's next instruction, so that it can be
cast to its script type. `OnInit` is queued and holds the instance: a call
from another script waits for it to end (CK wiki "OnInit"). Disabled ones
get it too.

`Delete` disables a reference made in game and takes it away once no script
variable, running function, update, animation or line of sight registration
or quest alias holds it (CK wiki "Delete - ObjectReference"); deleted ones
that only hold each other go together. It is looked at when one is deleted
and then once a second, and what waits is saved (`DELE`). A placed reference
is only disabled.

A function or event is the current state's, the script's own or an inherited
one, before any in the empty state (CK wiki "States (Papyrus)").

**Critters** (butterflies, moths, dragonflies, fish) appear where their
spawners put them, fly and swim between plants by translation, flee
(`FindClosestActor`, faster), leave at night as their scripts say and can be
caught. Wing and fin animation events on them do nothing yet
(`SetAnimationVariableFloat` is missing), and fish do not school (#696).
`SetScale` is kept for references made in game and shows on all but actors.

**Translations** (`sky_runtime::translate`). `TranslateTo`,
`SplineTranslateTo` and `SplineTranslateToRefNode` move a reference in real
time, not in menus, and send `OnTranslationAlmostComplete` (at 90% of the
way), `OnTranslationComplete` and `OnTranslationFailed` to it and its
aliases. The host moves the drawn instance and its collision where they are
(`SceneSink::move_reference`); nothing is taken out and added again. Havok
bodies of a translated model stand as fixed shapes from then on. It is saved
(`TRAN`) with how far it has gone. `Disable`, `Delete`, `StopTranslation`,
`MoveTo`, `SetPosition`, `SetAngle` and a new request end it with
`OnTranslationFailed`; one whose cell unloads goes on. `HasNode` and
`MoveToNode` read the node names of the base's model (the host reads the
mesh, once per base). The spline's shape is the port's
(TODO(unverified)). Not done: actors are not translated, a moved water
activator is not water to swim in, and a body resting on a moved thing is
not woken.

**Per frame.** The VM gets at most 1.2 ms (`fUpdateBudgetMS`) and cell work at
most 1 ms.

**Cell events.** The scripts of non-persistent references attach when their
cell loads:

- `OnInit` once, then `OnCellAttach` and `OnLoad`. `OnLoad` is sent only to
  enabled references, since it means the 3D is there.
- `OnCellLoad` to each reference and the aliases holding it once the whole
  cell is in.
- `OnCellDetach` and `OnUnload` when the cell unloads. State and update
  registrations are kept for the next load.

`Is3DLoaded` is true for an enabled reference of a shown cell, and for the
player. A script's `MoveTo` on the player takes the player there, loading the
place if it is another one.

**Effects on the scene.** What scripts enable, disable or move shows on the
next frame, enable parents and lights included.

**Clock.** The game clock is the sky's (`--hour`, `--time-scale`) and feeds
`GameHour`, `GameDaysPassed` and `TimeScale`. A script's
`GameHour.SetValue` moves the clock (the opening's first stage sets 7 in
the morning): the days passed keep their day and take the new hour, also
an earlier one (TODO(unverified)). The camera is the player.

**Messages.** `Debug.Notification`, `Debug.MessageBox` and `Message.Show`
go to the [menus](ui.md), or to the log with `--no-ui`, where a
script's question is declined at once.

## Survival Mode

Survival Mode is the Creation Club plugin `ccqdrsse001-survivalmode.esl`: its
quests and scripts run it, and a new game's box asks for it. The engine shares
a few globals with them (`sky_runtime::survival`, from the scripts' property
descriptions and the records):

| Global | Who writes it | What the engine does |
|---|---|---|
| `Survival_ModeToggle` | the box's Yes, the settings row | writes it from the row; the mode's main script starts or stops the mode within 5 s of play |
| `Survival_ModeCanBeEnabled` | the main script | offers the settings row when 1 |
| `Survival_ModeEnabled` | the main script | shows the HUD's parts while 1 |
| `Update.esm`'s `Survival_TemperatureLevel`, `Survival_Cold`, `Hunger` and `ExhaustionAttributePenaltyPercent` | the needs' scripts | `hudmenu.swf`'s `ShowSurvivalElements` takes them |

What the bars lose is the scripts' and the records' own work: a need writes
the lost points to `Variable02` to `04` and casts an ability whose magnitude
the perk `Survival_NeedsDamageAttributes` takes from them.

Most of the mode's own abilities are spells of the player's quest alias
(`ALSP`): an actor has an alias's spells while it fills it
(`sky_runtime`'s `alias_packages`). Among them the lower carry weight (150 in
place of 300), the warm and cold areas by region and height, the warm races'
and the torch's warmth. Their conditions ask `GetPos`, `IsPlayerInRegion`,
`IsSwimming` (the player here does not swim), `IsOnFlyingMount` (nothing
rides a dragon) and `IsOverEncumbered`; a condition function the engine does
not know passes, so these had to be answered for the abilities not to run
everywhere.

Works (real-data tests): the needs rise with game time, their messages, the
penalties on the bars and their dark part on the HUD, the temperature icon by
the compass, eating lowers hunger, sleeping lowers exhaustion, the warmth of
worn armor and of a torch, the lower carry weight, fast travel switched off by
the mode's script (the map then says `sNoFastTravelScriptBlock`), the settings
row, a save.

Not yet ([#464](https://github.com/Ggargur/skyforge/issues/464)): the warmth
in the inventory; levelling up only asleep; swimming, so the freezing water;
`IsMoving` (the standing detector takes the player to stand, so walking past
a fire warms too); `Game.FindClosestReferenceOfAnyTypeInList`, which the fast
travel check asks for an Apocrypha Black Book near the player.

Fires warm: `Survival_HeatSourceLocatorQuest` fills `HeatSource1` to `8` with
the nearest of the loaded area, each alias's script moves a trigger sphere (580
units) to its own, and entering one is what the mode takes as being near heat.
Raw meat against cooked works (a probe: raw beef
took 18 of the hunger need, cooked 380).

## Change of location

`OnLocationChange(akOldLoc, akNewLoc)` goes to the player and to every actor
whose place the runtime follows, when the location of the cell he stands in
(`GetCurrentLocation`) is another: the host reports the player's cell and
where actors walk, and a script's `MoveTo` or `SetPosition` counts too. It
reaches the actor's scripts, the aliases holding it and the magic effects on
it. Either location may be None.

- Not sent for where someone was first: the player's first cell of a session,
  the cell a new game's opening takes him from,
  a load, an actor the host places for the first time
  (TODO(unverified): what the original sends there), and not for a reset or a
  respawn that takes an actor home.
- Not sent for an actor in the air; on landing the location he took off from
  is compared with the one he is in (CK wiki "OnLocationChange - Actor").
  One killed in the air is down as he dies.
- An event not yet sent is not saved, like a hit of the same frame.

## Containers, casts and readied spells

- `OnOpen(akActionRef)` and `OnClose` of a container go with its menu (CK
  wiki "OnOpen - ObjectReference"), to its scripts and aliases: what sets
  `MQ101` 257 at the warden's chest. Bodies send neither, nor does a
  script's `Activate`, which opens no menu here. TODO(unverified): when the
  original sends them.
- `OnSpellCast(akSpell)` goes to the caster's scripts, aliases and magic
  effects: spells from the hands, staffs (the enchantment) and scrolls,
  powers, potions, food and ingredients, and a shout, by the spell of the
  words shouted (`MQ104` 100 compares that). Once for a concentration spell;
  not for a script's `Cast` (CK wiki "OnSpellCast - ObjectReference").
  TODO(unverified): that page says a shout's `akSpell` must be assigned to a
  shout, which the game's own handlers do not bear out.
- `OnObjectEquipped` and `OnObjectUnequipped` (no reference) tell of a shout
  or power taken into or out of the voice slot and a spell into or out of a
  hand, the old one first (CK wiki "OnObjectEquipped - Actor"); `MQ104` 92
  waits for Unrelenting Force. A spell of both hands is told once, a load
  tells nothing. A potion, food or ingredient the player uses is equipped
  too (the same page counts consumables). They reach the actor's magic
  effects as well as its scripts and aliases.

## Sitting, loading and moved references

- `OnSit(akFurniture)` and `OnGetUp(akFurniture)` (CK wiki "OnSit - Actor",
  "OnGetUp - Actor"): an NPC sits when it takes the pose of a chair, bench or
  bed and gets up when it leaves it; the player sits once the enter clip is
  over and gets up when the exit clip is, or when it is moved off. Idle
  markers are no furniture. A load tells nothing of who was already on
  something, nor does a cell coming back. A load here leaves the player
  standing, with no `OnGetUp` if he was saved on a seat. TODO(unverified):
  what the original sends a sitter whose cell reloads.
- `OnPlayerLoadGame()` goes to the player's scripts, aliases and magic
  effects after a save is loaded, not for a new game (CK wiki
  "OnPlayerLoadGame - Actor").
- `OnAttachedToCell()` and `OnDetachedFromCell()` go to a reference that
  moves between a shown cell (or the player's) and one that is not (CK wiki
  "OnAttachedToCell - ObjectReference"): an actor walking or taken away, a
  script's `MoveTo` or `SetPosition`. Not when its cell loads or unloads with
  it, and never to the player ("OnCellAttach - ObjectReference").
- `OnGrab` and `OnRelease` are not sent: the player cannot hold an object
  here.

## Activation

E activates the reference the crosshair ray hits first, up to
`fActivatePickLength` units from the player: 180 when no plugin sets it, as
in vanilla. In third person the ray is the one through the screen's centre,
counted from where it passes the player's eye, so nothing between the camera
and the player is picked or stops it. A living actor is met on the bodies of
its skeleton's ragdoll, posed as it is drawn (on its capsule when no pose is
known), and hides what is behind it. Statics stop the ray but are never picked, and
so do references whose base has no name (practice dummies, invisible
activators): vanilla offers no prompt for them. Water activators (an `ACTI`
with a water type, such as the Whiterun stream) and trigger volumes do not
stop the ray at all.

In order:

1. The default processing runs:
   - doors open and close and keep their state;
   - a locked door or container opens with its key, else the lockpicking
     menu opens ([Items](items.md#lockpicking));
   - a living actor is pickpocketed by a sneaking player or talked to, as
     [below](#living-actors), or neither;
   - [load doors](load-doors.md) move the player;
   - the player's key harvests a plant ([Items](items.md#harvesting));
   - containers, actors and items are logged.
2. `OnActivate` is sent.
3. A door's `OnOpen` or `OnClose` is sent (a container's goes with
   [its menu](#containers-casts-and-readied-spells)).
4. When step 1 ran, the references that have this one as their activate
   parent (`XAPR`) are activated by it, and theirs in turn: how a lever
   opens its gate. A child passes on to its own only when its step 1 ran.
   One with "Parent Activate Only" (`XAPD`) takes no direct activation,
   only its parent's or a script's (a dead actor is still searched,
   TODO(unverified)). A mannequin, whose parent is a trigger volume around it,
   does take one: the crosshair here passes through such volumes, so it
   answers for its own. Actors are children like any reference: how a trigger
   wakes an ambush, whose `OnActivate` then runs. After the Creation Kit wiki's
   "Reference" page, Activate Parents tab (which also says containers
   appear unable to be activated this way; not reproduced). A parent may
   stand in another cell than its child. A child with a delay is activated
   that many seconds later, on the real clock that stops in menus; the wait
   is saved. Each activation of the parent sends it again, and one whose
   cell unloaded meanwhile is activated all the same (TODO(unverified),
   both).

Step 4 is part of the default processing: a blocked reference activates no
child, and its `Activate(x, true)` does. The game's script sources
(`Scripts.zip`) show it: `ActivateAgainAfterDelay`,
`dunDustmansCairnLever` and `DLC2defaultSlottedItemActivatorScript` block
their activation and call `Activate(self, true)` when the gate is to move;
`Tripwire` unblocks, activates and blocks again. A locked reference refuses
step 1, so its children wait until it has been opened (TODO(unverified)).

`BlockActivation` skips steps 1 and 4. It counts as it was when
`Activate` was called: the call is applied after the scripts' slice, by when
the script may have blocked again.

Blows, arrows, spells, shouts and explosions give an object `OnHit` (and
a spell `OnMagicEffectApply`) when it breaks or when its scripts, or those
of an alias holding it, handle one of the two: the seal of Faralda's test
is an activator with an alias script. The event's projectile and "hit
blocked" are not given.

### Living actors

The prompt and the key make the same choice (`Runtime::approach`), by the
`DATA` flags of the actor's race (xEdit's TES5 definitions):

- the player sneaks, the actor is not fighting the player and its race has
  "Allow Pickpocket": pickpocket;
- else the actor fights no one and its race has "Allow PC Dialogue": talk.
  People's races have it and most beasts' have not (dogs have);
- else neither: no prompt.

`TODO(unverified)`: that the original offers no talk to an actor in combat,
and what of an actor its activation pick meets. `Actor.AllowPCDialogue`,
which lets scripts open a creature to talk, is not implemented.

The activate prompt ("Open The Bannered Mare", "Search Chest (Locked:
Adept)") is shown on the HUD, with names from the plugins' string tables.
A dead actor or creature is searched (the `sSearch` setting and its name,
its template's when it takes its base data from one), however the player
stands; the crosshair finds it on its ragdoll's bodies, where it lies.
`TODO(unverified)`: the `(Empty)` the original may add when there is
nothing on it.

## Beast form

`Actor.SetRace` changes the player's race (no other actor's yet,
`sky_runtime::race_switch`): the body, its behaviour graph, the race's
spells and starting values change, the character's own race comes back with
the way back, and what was worn is put on again. A vampire of the own race
keeps the character's body, face and clothes as they are (its own head parts
and eyes are not drawn yet, #516). `Game.SetBeastForm` takes
away the character menus and the map (the vampire lord keeps magic and
favorites, by its race's equipment flags). The werewolf's claws are its graph's
`AttackStartRight` and `AttackStartLeft`, taken with `IsAttacking` set.

What a beast may activate is its perk's "Filter Activation" (entry point
74): nothing filtered has a prompt either. A body fed on answers
`HasBeenEaten`.

`Actor.StartDeferredKill` holds a death back until `EndDeferredKill`
(`sky_runtime::deferred_kill`). Race, beast form, eaten bodies and held
deaths are saved (`RCSW`, `DKIL`).

## Triggers and package fragments

Trigger volumes report the player and every actor the AI runs: an actor is
sensed with its capsule against the volumes near it, leaves them when it is
disabled or no longer run, and enters when its cell loads around it.
`OnTriggerEnter`, `OnTriggerLeave` and `OnTrigger` (on entering, then twice a
second: CK wiki "OnTrigger - ObjectReference") go to the trigger's scripts with that actor, and
`GetTriggerObjectCount` counts who is inside. Who is inside is saved, so a
load does not enter again (TODO(unverified): the original's). Whoever stands
in a volume when the game starts or its cell loads enters it (CK wiki
"OnTriggerEnter - ObjectReference": a volume's 3D loading may send it). The
entry waits until the trigger's cell has loaded all its references, or a
save's have been shown again: a plate told earlier would activate a trap
that has no graph yet. One who leaves before that is told to a trigger that
has loaded itself, in and out; one the save has inside leaves it.

The trap triggers' script (`TrapTriggerBase.psc`) decides who sets one off:
the plate released in Bleak Falls Barrow takes any actor, and spares who
has Light Foot (`LightFootTriggerPercent` is 100 in the game's data; UESP
"Skyrim:Sneak").

A trigger box of an activator whose interaction keyword is `PlayerKeyword`
takes only the player (`Survival_HeatSourceTriggerScript.psc`: "Player
filtered by Interaction Keyword on Activator"; unverified for the boxes of
the masters). A trigger box a script moves to a loaded cell its records do
not list it in is in the world there, and after a load.

A package's `VMAD` fragment runs on begin, end and change, with the actor,
before `OnPackageStart`, `OnPackageEnd` and `OnPackageChange`.

What counts inside a volume, the `OnTrigger` on entering and the order of
fragment and event are unverified.

## Exit summary

On exit the viewer lists script time per frame (p50, p99, max), cells and
references handled, Papyrus errors, and the unbound natives scripts called.
`--papyrus-log <file>` writes every log entry to a file.

## Tests

```sh
# Boot the five masters, run 600 frames, print errors and unbound natives:
cargo test -p sky-runtime --test it real_data:: -- --ignored --nocapture
# Three quests with the natives the census put first, and without them:
cargo test -p sky-runtime --test it natives_trials_real:: -- --ignored --nocapture
# Count the condition functions and alias fill types vanilla quests use:
cargo test -p sky-conditions --test usage -- --ignored --nocapture
# Headless run of Whiterun's exterior, then the Bannered Mare, no GPU:
cargo test -p sky-game --test it scripts_real:: -- --ignored --nocapture
```

## Not done

Alias event forwarding in full (#47); follow-ups from the viewer integration (#55) and the VM review (#45).
