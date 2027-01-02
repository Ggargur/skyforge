# Actors

Placed NPCs (`ACHR`) are assembled from their records on the cell loader and
drawn GPU-skinned.

## Assembly

For each placed NPC, `sky-world` resolves:

1. The `TPLT` template chain, per template flag.
2. The race's skeleton and skin (`WNAM`).
3. What it wears:
   - the default outfit, with leveled items picked deterministically per
     reference;
   - armor from its inventory (`CNTO`). The best armor per slot wins by armor
     rating, then by value. Ties go to the outfit, then to list order (the
     tie-breaks are unverified).
4. The `ARMA` addons matching the race, sex and weight. `_0`/`_1` meshes are
   morphed on the worker: positions, normals and tangents. Vertices pair by
   number when the two shapes have the same index buffer. 121 shapes of the
   five masters' addons do not (110 pairs of files, mostly first person):
   there each vertex takes the sibling's vertex of the same UV that is
   nearest by squared position plus squared unit normal (the normal tells
   apart the two sides of doubled cloth). Paired by number, clothes such as
   the ragged robes tear the arms apart in first person. This mends a defect
   of the shipped files that the original very likely shows: a
   [report of gaps in the arms](https://afktrack.afkmods.com/index.php?a=issues&i=22097)
   under unpatched Skyrim SE blames the conversion of the meshes. That the
   original pairs by number is inferred from it, not stated anywhere.
5. Biped slot masking.
6. The head: the FaceGen file if there is one, else a head built from head
   parts.

Drawing uses a bone palette storage buffer and one draw per visible skin
partition. Disabled actors are hidden through the runtime's reference state.

## Who governs what

An `NPC_` may take parts of its data from its template (`TPLT`, an `NPC_` or a
leveled list), one `ACBS` template flag per part. The walk down that chain
picks each list for the reference, at the level it is at, and for each part
stops at the first record that does not use its template for it (CK wiki
"Template Data", UESP "Skyrim Mod:Mod File Format/NPC_").

`sky_world::base_facts` answers from one walk, for the runtime and the
dual-wielding choice:

| Fact | Template flag |
| --- | --- |
| Level | Use Stats |
| Race, sex, voice type | Use Traits |
| Combat style, AI data | Use AI Data |
| Essential, protected, respawn, "Doesn't affect stealth meter", the record that names the actor | Use Base Data |
| Which scripts it runs ([Scripting](scripting.md)) | Use Script |

Ghost, invulnerable, unique and "doesn't bleed" are always the own record's:
the Creation Kit writes inherited values into the child, and many children of
the masters differ from their base-data template in these four (`MQ206Alduin`
is invulnerable, `AlduinBase` is not) and hardly any in the Use Base Data
flags. TODO(unverified): whether Unique follows Use Base Data (UESP does not
list it), and whether `SetEssential` on a template reaches the actors that use
it (only respawning looks there). What scripts and aliases set lies on top;
`ActorBase.*` answers from the record alone.

A voice type the governing record lacks is the race's for the sex. `GetLevel`
of an actor is the level its stats are computed at; what the original reports
for a leveled actor, and when that changes, is not documented
(`TODO(unverified)`). A scaled actor's level follows the player until
something keeps a level for the reference.

## Skin and hair

- A FaceGen head uses its baked face tint map (texture slot 6).
- Bodies, hands, feet and head parts use the NPC's skin tone (`QNAM`).
- Both blend over the diffuse map with the overlay blend, in gamma space.
- Hair takes the NPC's hair colour (`HCLF` / `CLFM`) or the FaceGen shader
  colour.
- Face shaders apply the detail map.

Actors with different tints or head part textures share meshes and get their
own material variants.

## Heads built from head parts

When an NPC has no FaceGen file, its head is built the way FaceGen builds it.

**Parts.** The NPC's own `PNAM` parts all stay. Race defaults fill every type
the NPC lacks.

**Textures.** Every slot except diffuse and specular comes from `FTST`, else
the race's default face texture set, else the part's own `TNAM`.

**Morphs.** `sky-tri` reads the `.tri` files and the morphs run on the loading
worker:

| Tri file | Morphs applied |
|---|---|
| Race | The morph named after the race |
| Chargen | Each `NAM9` slider; the `NAMA` nose, eyes and lip presets; `VampireMorph` for vampire races |
| Base | `SkinnyMorph`, by weight (`NAM7`) |

Checked against the 3157 vanilla human NPCs' FaceGen heads, the built heads
are within 0.2 game units (about 3 mm) at the worst vertex.
This holds for both sexes of all ten playable races.

The player's face sliders ([ui.md](ui.md#character-creation),
[`sky_world::face`](../crates/world/src/face.rs)) put values over the
record's `NAM9` and `NAMA`, so the head parts are morphed as above. Eyes,
brows, beards and scars follow by their own chargen files; vanilla hair has
none and stays put, as in FaceGen heads.

**Tint layers.** A race lists, per sex, mask textures with the colours offered
for each (`RACE` `TINI`, `TINT`, `TINP`, `TIND`, `TINC`, `TINV`, `TIRS`), and
an `NPC_` the ones it wears (`TINI`, `TINC`, `TINV`), by xEdit's definitions
([`sky_world::tints`](../crates/world/src/tints.rs)). The player's face tint
map is painted from them on a worker, once per choice
([`sky_render::face_tint`](../crates/render/src/face_tint.rs)): over mid grey,
layer by layer in the race's order, each mask's red channel times the value
over the colour, at 512 by 512. Painted so from their own records, ten NPCs of
the ten playable races come within a mean of 2.8 levels of 255 of their exported
FaceGen tint textures (`crates/game/tests/it/face_tint_real.rs`). The body's
skin tone is the skin layer painted the same way over mid grey, which is what
`QNAM` holds on all 1851 `NPC_` of `Skyrim.esm` that have the layer and their
own traits.

Not done: tint layers on the built heads of NPCs without a FaceGen file
(#92).

## Animation

Every actor is animated through its race's behavior project (`sky-hkx`),
creatures included: a dog plays `Actors\Canine\DogProject.hkx`, a horse
`Actors\Horse\HorseProject.hkx`. The graph picks the rig and the clips, the
AI drives the graph's variables and events, and the renderer blends whatever
clips the graph plays.

A clip loads on a worker the first time a mix asks for it. While most of a
mix's weight is in clips that are not there yet, the actor keeps the pose it
was last drawn in: the rest clip in its place would put a first person
weapon out of view at the start of a jump or a run (#290). An actor with no
earlier pose plays the rest clip.

- The AI sets `Speed`, the sampled speed (`SpeedSampled`; `SampledSpeed` for
  draugr and others, `HorseSpeedSampled` for horses), `Direction` and
  `TurnDelta`, and sends `moveStart`, `moveStop` and the turn events. The
  creature graphs read the same variables and events as the human one; this
  was checked on every vanilla race's project.
- Some creature locomotion machines start in a gait the actor may not be
  in. The horse's starts in its sprint, the falmer's in its run, the
  dragon's ground walk in its backward walk. After `moveStart` the AI sends
  `SprintStop` and `walkStart` or `runStart` until a state takes them, and
  sets `iDirectionForward` while the actor moves forward.
- A clip's triggers at its very start fire on the graph's first update. The
  ice wraith and the wisp start in an `Initialize` state that leaves on such
  a trigger.
- A synchronised blender's children share one cycle, so their foot falls are
  one pair of feet. Only the child with the most weight raises its triggers
  and annotations; another child raises only the events the leader does not
  have. The human walk and its forward-right walk put the same foot at
  different phases, and `mt_runforwardfast`, at a weight of 0.001, puts a
  right foot where the run has none, so raising all of them doubled the
  steps.
- A clip that joins a synchronised cycle already under way (a direction
  blend's child gaining weight) raises what the cycle passed in that update,
  not everything from the clip's start. On rough ground the direction moves
  every frame, and this gave up to 100 footsteps a second.
- TODO(unverified): both rules are this engine's. No source read here says
  how Havok times the events of synchronised children, or which child it
  takes them from; the leader rule stands in for it.
- Furniture use sends the enter and exit events that the idle tree picks
  for the marker and the furniture's keywords (see
  [AI](ai.md#furniture)). The enter, loop and exit clips chain through the
  graph's own triggers.
- A walking actor that gets to a marker whose enter event its graph cannot
  take from the walk is sent `moveStop` and stands on it: a seated or lying
  actor is told nothing more, so its walk would go on at a speed of 0. The
  carriage horse's cart is such a marker: its package sits it there, and the
  horse's graph has no chair events (issue #346). What the game plays on
  that marker is TODO(unverified); here the horse stands in its graph's
  standing idles.
- An actor that is already on its marker (it was placed there, or the
  marker is taken on its first frame) is sent the marker's `...EnterInstant`
  event. It is seated at once, without the enter clip. The vanilla human
  graph has these events, but none of its states takes them from standing,
  so when no state takes the event the actor is sent the normal enter
  event on the next frame and plays the enter clip.
- Combat sends the equip and attack events. Creatures go into their combat
  stance (`combatStanceStart`) instead of drawing a weapon, and attack with
  one of their race's attacks (`ATKE`) that their graph takes where it
  stands and whose arc covers the foe, picked by the attack chances. Stagger is `staggerStart` for everyone. See
  [Combat](combat.md).
- A state entered again while it still plays (fading out) starts over as
  the graph says: a transition naming a nested state goes there; else the
  transition effect's and the machine's `selfTransitionMode` decide (the
  vanilla attack machines force their start state); and what plays once
  (a single-play clip, a synchronised blend of them) plays again unless the
  effect says to continue. The mode names and values are
  HKX2Library's enums. TODO(unverified): what each mode does is read from
  its name; how Havok treats a clip that already ended is inferred.
- The graph's own modifiers run: the expression evaluators (`turnSpeedMult =
  fabs(TurnDelta/90)` paces the turn clips, a creature's `iState = ...`
  picks its state), the damped variables (`TurnDeltaDamped`,
  `SpeedDamped`), event-driven modifier lists, interpolators and the
  `bIsActive` flags (see [Graph modifiers](#graph-modifiers)).
- Walk speed is matched to the clip's pace so feet stay on the ground
  (see [Locomotion pace](#locomotion-pace)).

### Root motion

The animation data (`meshes\animationdatasinglefile.txt`, the file that
FNIS and Nemesis write for SSE; it also covers the DLC creatures) gives each
clip's root motion. Only the section of the project being loaded is
parsed, so a section another tool wrote oddly does not stop the others from
loading. If the file is unreadable, the project's own files under
`meshes\animationdata` are used. It also gives the clip's length; some 70
human clips that stay in place (the executioner's chop, cart idles) are listed
with no motion, and their length is read from their own files. The furniture
enter and exit clips use the root motion:

- Entering, the actor is drawn where the enter clip has it, placed so that
  the clip ends on the marker. The AI holds it still until the clip is over.
- Getting up, the exit clip moves it from the marker. The AI waits for the
  graph's `IdleFurnitureExit` and then puts the actor where the clip ended,
  so it walks off from there. Where an exit raises none (the smelter, the
  grain mill), `IdleChairGetUp` ends it, which the graph raises as it stands
  up. It counts only once the graph is in `MT_Standing_State`: the same
  event leaves sub-states of furniture still in use (the woodchopper's
  pickup).

The player gets up the same way (#289): its capsule follows the exit clip
and it is held until the graph ends it. Where the clip ends it must have
room (no wall, table or actor, and a floor level with the furniture's);
else it goes to the marker's entry point, that of another side the marker
allows, or the free spot nearest (`sky-game::player_exit`, this engine's
rule, unverified). A crafting station's user, whose clip does not move it
off, stays on the marker when there is room there. A quicksave made on
furniture stores such a free spot: the furniture is not saved and a load
finds the player standing.

Sitting down puts the weapons away, lets go of a bow draw or a held spell
and ends sneaking. Root motion that would place a body more than 4096 units
from its marker (`MAX_ROOT_OFFSET`), or nowhere at all, is left out: the
data file may say anything. The longest vanilla furniture clips, Tel
Mithryn's floats, ride about 2,100 units.

A jump is told to the player's graphs from the first frame off the ground,
so a hop of any length also lands. The land states end in the standing
ones, so for 0.3 s after a landing the graph is told again that the player
moves, sneaks or sprints (unverified against the engine). The land states
go back to the weapon or magic ones by `bAttached` and `currentDefaultState`,
which the player's graphs are told while off the ground.

Attacks use it too. From an attack event the graph takes (`attackStart`, the
power attacks, `bashStart`, a creature's `attackStart_Bite`...) until the
graph raises `attackStop` (`bashStop` for a bash), the clips that started
after the event move the actor by their root motion, the heaviest each frame.
An event the graph refuses moves nobody, and a stagger ends the move. Clips under a blend by the actor's
own speed (`Speed`, `SpeedSampled`, `SpeedDamped`, `SampledSpeed`,
`HorseSpeedSampled`) add nothing: the input moves the actor, and their speed
follows it. In the human graphs those are the walking and running swings,
no power attack and no bash; the werewolf's and the vampire lord's running
swings are under one too. A power attack lunges this way,
the NPC's through the AI's capsule and the player's through the collision.
An NPC's lunge stops at its foe, and a creature's side or back attack also
turns it by the clips' root turn ([Combat](combat.md#where-an-attack-goes)).
The lunge is otherwise the clip's whole root motion: the one-handed forward power
attack (`1hm_attackpowerfwd.hkx`) carries the player 485 units over its
1.5 seconds, as its animation data says (unverified against the game,
which may scale or cut it). The lunge is added to the walk: a forward power
attack made while running moves at run speed plus the clip's root motion,
where the game lets the attack's animation drive the movement instead
(#196).
Turning in place is not root-motion driven: the AI turns the actor at its
own rate.

### Movement types

An actor's gait speeds are those of its race's movement types
(`RaceSpeeds`, `sky_game::movement_types`). A race record can name them:
`WKMV` (walk), `RNMV` (run), `SWMV` (swim), `FLMV` (fly) and `SNMV` (sneak)
hold the form IDs of `MOVT` records (as xEdit and UESP lay out `RACE`). Most
creature races of `Skyrim.esm` do (the dragon: `Dragon_Default_MT` for the
first three and `Dragon_Flying_MT` for flight), the people, the wolf and the
giant do not. A race without them takes the default type whose editor ID
(`<Stem>_Default_MT`, `<Stem>Default_MT`, `<Stem>_Default`) has its stem as a
word of the race's own: a wolf's forward walk and run are
`Wolf_Default_MT`'s 74.5 and 556 units a second, a dog's 500, a bear's 638,
a mudcrab's 146, and the people's `NPC_Default_MT`'s 80 and 370. The word
rule reaches the races an editor-ID prefix did not (`C06WolfSpiritRace` is a
wolf, `C00GiantOutsideWhiterunRace` a giant, `DLC2MudcrabSolstheimRace` and
`ccBGSSSE001_MudcrabRace` mudcrabs, `UndeadDragonRace` a dragon); the longest
stem wins (`DragonPriestRace` is not a dragon), a stem inside a longer word
is none (`WerewolfRace` is no wolf, `NordRace` is no type `N_Default`), and a
few types answer to another race's stem (`MCrab`, `Spider`, `Sphere`,
`Steam`). A race with none keeps the people's. For the races that name no
types this is not verified against the game.

After the speeds, `SPED` holds how fast the type turns, in radians a second:
on the spot walking, on the spot running, and while running (UESP "MOVT"; the
last is missing from the 40-byte form, where the running one on the spot then
stands in). In degrees: the people 180 each; a giant 45, 90, 90 and in combat
45, 120, 120; a mammoth 45; a brown bear 120, 180, 360; a wolf 180, 270, 360.
An actor that runs along turns at the third; one that walks along at the
first, the CK wiki ("Movement Type") having no rate of its own for that; one
on the spot at the first, or at the second while it fights or is to run.
TODO(unverified): which the original takes when.

The giant's default type has no running gait (its run is its walk, 62), and
a default type with no run faster than its walk and slower than the people's
run, with no combat type, keeps the people's run.

**Switching.** The AI moves an actor at its default type, and at another one
when it does something else (`AiActor::movement`, `sky_ai::MovementModes`):

| While | The type | Where it comes from |
|---|---|---|
| the game has it fight | its combat type | the type named `<Stem>CombatRun_MT`, `<Stem>CombatWalk_MT`, `<Stem>Combat_MT`, `<Stem>_Combat` or `<Stem>_1HM_Run` for the default type's stem: a giant walks at `GiantCombatWalk_MT`'s 82 and runs at `GiantCombatRun_MT`'s 415, the centurion at `SteamCombat_MT`'s 415, the spriggan at `Spriggan_Combat` |
| it sneaks (`Ai::set_stance`) | its sneaking type | `SNMV` |
| it swims | its swimming type | `SWMV` |

A giant on a non-combat package, or one following, asked to run moves at its
default type's 62, not at 415. The people have no `SNMV` or `SWMV` in their
race (the game's own link for them is not known), so they keep
`NPC_Default_MT` when they sneak or swim. The viewer sets the stance only of
actors whose race has such a type, from the runtime's sneak flag; nothing
reads whether an NPC swims yet. The left, right and back speeds a type does
not have keep the people's. Which weapon-specific or blocking types the
game switches an NPC to (`NPC_1HM_MT`, `DraugrBlocking_MT`...) is not
followed; the player's follow its graph (below).

### The player's states

A `BSiStateTaggingGenerator` of a behavior graph holds an `iStateToSetAs` and
an `iPriority`, and sets the actor's `iState` while it plays
(`Instance::state`). A movement type's `MNAM` is the end of a variable
`iState_<MNAM>` of the graphs, whose value is that state: in `0_master.hkx`
`NPCDefault` 0, `NPCSneaking` 2, `NPCBowDrawn` 3, `NPCBlocking` 4,
`NPCAttacking` 12 and so on. The player moves at the type of its
third-person graph's state (`RaceSpeeds::states`); the sprint keeps its own
speeds. Of several tags playing, the greatest priority wins: a guard (15)
over a swing (8), sneaking (12) over a swing, the guard over sneaking, the
drawn bow (13) over the crouched walk (12). TODO(unverified): no public
source gives the engine's rule; it is read off the numbers. The vanilla
graphs tag the crouched walk but not the crouched idle, so a sneaker in no
tagged state has the sneaking type.

Not followed: the perk tree's quick shot and `iIsPlayer`, which picks the
player's own power attack states (state 12) over the NPCs' (14): the graph
is not told it, so a power attack moves at `NPC_PowerAttacking_MT`, the
default type's speeds forward. NPCs do not move by their graphs' states.

### Locomotion pace

The AI asks the graph for the speed of the actor's gait. The human graph
plays its walk and run clips at the rate that puts the feet at that speed. A
wolf's graph does not: its clips move the root at 52 and 211 units a second,
so a wolf moved at its gait's speed slid its feet. While an actor walks, the
AI now corrects the gait's speed by the pace of the clips it plays
(`Animator::pace`: how far the root of each clip went over the ground in the
update, ahead, back or sideways, at the rate the graph played it, weighted by
the clip's weight on the root bone),
within a quarter of the gait's speed either way (`PACE_SLACK`): the speeds
that combat and following rely on stay near the movement type's, and a wolf
still runs faster than the player. The speed asked of the graph does not
follow the pace, so the clips do not chase their own speed. A wall still
slows the walk clips. An actor with no animator, or one that has not
updated, moves at the gait's speed, so the same creature's speed differs by
at most that quarter with distance and animation state.

Foot slide is the mean gap, over eight seconds from a standstill, between
the speed the actor moves at and the speed the root of the clips it plays
moves at (`locomotion_real.rs`, 30 updates a second, units a second; the
wolf at its own movement type's speeds, with and without the correction):

| Actor | Gait | Foot slide at the gait | With the pace | Speed |
|---|---|---|---|---|
| Human | walk (80) | 0.0 | 0.0 | 80 |
| Human | run (370) | 0.1 | 0.1 | 370 |
| Wolf | walk (74.5) | 22.4 | 3.7 | 56 |
| Wolf | run (556) | 278.1 | 139.2 | 417 |

The wolf's clips move the root slower than its movement type does, and the
correction is held to a quarter, so a wolf's feet still slide when it runs.
How the game closes that gap is not known here (#254).

The pace stands aside, and the AI keeps the gait's speed, for an attack's
lunge, furniture and getting up, a pose whose clips have no motion data, and
a graph whose clips do not move a walking actor for a second (the storm
atronach glides in its idle). A pace the animator stops telling lapses after
half a second. The player is still moved at the input's speed.

### Flying

The dragon's graph (`dragonproject.hkx`) has a top state machine with
`ST_Ground`, `ST_TakeOff`, `ST_Flight`, `ST_Hover`, `ST_Land` and
`ST_Perch`. Its events (read from the shipped graph) move between them:
`TakeOff` (or `TakeOff_Vertical`) from the ground, the take-off clip's own
`TakeOff_to_WingState` into flight, `HoverStart` into the hover and
`HoverToCruise` out of it, `FlyStopDefault` into the landing, whose approach
clip gives way to its touch-down on `BeginLand`, and `LandEnd` back to the
ground. A flying actor ([AI](ai.md#flying)) is told its flight with
`Animator::set_flight`: the graph gets `Speed` (units a second along the
heading), `TurnDelta` (degrees a second, left positive), `Pitch` (degrees)
and `MoveDirZ`, takes no `moveStart`, turn-in-place events or pace, and
`Animator::flight_pose` reports the state it is in. The graph's own damping
and expressions run on those. `flight_real` checks the graph on real data: a
dragon takes off, flies a circle and lands, through `ST_Ground`,
`ST_TakeOff`, `ST_Flight`, `ST_Land`, `ST_Ground`.

A flight loaded from a save (`FLYR`) starts with the graph on the ground: the
flier sends `TakeOff` once, and `HoverStart` for a hover once the graph is in
`ST_Flight`.

Not done: the graph's other flight states (perches, the crash, forceful and
hasty landings, the injured and staggered variants), a vertical take-off,
the head and neck look-at, and root motion from the take-off and landing
clips (the flier moves the dragon at its own rates, the clips play in
place; unverified, the original lets the clips carry it).

### Graph modifiers

A graph's modifier generators run their modifiers after each update, so the
variables they write are read by the next one. The vanilla graphs rely most
on these modifier classes (objects of each class in the 117 behavior files of
`Actors`; the loader reaches 661 lists, 647 `BSIsActiveModifier`, 414
expression evaluators, 154 event-driven modifiers, 36 interpolators and 28
dampers from the graphs' roots, and runs those):

| Modifier | Uses | Run |
|---|---|---|
| `hkbModifierList` | 663 | yes, in order |
| `BSIsActiveModifier` | 647 | yes: `bIsActive0..4` while it runs |
| `hkbEvaluateExpressionModifier` | 444 | assignments only |
| `hkbEventDrivenModifier` | 154 | yes: between its two events |
| `BSLookAtModifier` | 119 | no (head tracking) |
| `hkbPoweredRagdollControlsModifier`, `hkbRigidBodyRagdollControlsModifier`, `hkbKeyframeBonesModifier`, `BSRagdollContactListenerModifier`, `hkbGetUpModifier` | 91, 54, 89, 48, 45 | no (ragdolls are the engine's) |
| `BSEventOnDeactivateModifier` | 50 | yes: its event once it no longer runs, unless one with the same event still does |
| `BSEventEveryNEventsModifier`, `BSEventOnFalseToTrueModifier`, `BSModifyOnceModifier`, `hkbTimerModifier` | 82, 23, 26, 58 | no |
| `BSSpeedSamplerModifier` | 41 | no: the AI sets `SpeedSampled` |
| `BSInterpValueModifier` | 36 | yes: `gain` of the way per update at 60 a second, whatever the frame rate (unverified: whether the original's is per update) |
| `hkbDampingModifier` | 30 | yes (scalar) |
| `hkbFootIkControlsModifier`, `BSDirectAtModifier`, `hkbTwistModifier` | 24, 23, 18 | no |

The reachable expression evaluators hold 406 assignments (and 187 event
expressions, not run), in
the form `name = expression` with `fabs`, `clamp`, `cond`, `max`, `min`,
`sind`, `cos` and `%`; integer variables truncate. A clip's `playbackSpeed`
follows its bound variable (`weaponSpeedMult` is 1; `leftWeaponSpeedMult`,
which some graphs start at 0, is set to 1); a bound speed is held to 0..16,
so a negative one stops the clip instead of playing it backward (the root
motion and the pace do not follow a clip backward yet, #254). The events of expressions
(`weaponDraw if (iCombatStance == 1)`) are not sent: the game sends the ones it
owns, and the variables they read (`IsAttacking`, `IsStaggering`...) are the
engine's and not all provided.

### Bone switches

A `BSBoneSwitchGenerator` plays its default generator and each of its
children at once, the child on the bones of a list and the default on the
rest: the guard over walking legs (`Block_3rdP_BoneSwitch`), an equip
over them, first person's readied arms. The list is a property of the
character that the child binds (`Arms`, `ExcludeRoot+Cam+CamCtrl+Look`),
read from its `.hkx` under `characters`; the graph holds a placeholder.
Blenders' children bound the same way read the character's list too,
unless it is empty (a horse rider's saddle offset moved fingers it should
leave alone). That this is how the engine plays a switch, and what it does
with an empty list, is read from the data's names, not from a source
(TODO(unverified)). The clips carry these lists as their bone weights, as a
blender's layers do, and the three things that are not poses go by these
rules:

- the lunge and the walking pace count each clip by what its list gives
  the root bone, so one half moves the actor (the enter and exit of
  furniture still take their clip whole);
- both halves' clips send their events; one that two of them raise in the
  same update is sent once (TODO(unverified): no source read says what the
  engine does);
- a synchronised blend takes a switch's cycle from its default generator.

One pose comes as a sample for each list it plays on, so an update keeps up
to 32 samples (`MAX_CLIPS`).

### The player's graph

The player plays its own race's project (`defaultmale.hkx` or
`defaultfemale.hkx`), loaded on a worker when the world is up
(`sky_game::player_graph`). Its locomotion goes through the same animator
as an NPC's: speed, direction and turn come from how the player moves and
where the camera faces. The rest comes from what the player does:

| The player | The graph is told |
|---|---|
| Sneaks / stops | `iIsInSneak` and `SneakStart` (every frame while it sneaks, but not during a block) / `SneakStop` |
| Sprints while moving | `SprintStart` (the same) / `SprintStop` |
| Draws (H, or an attack) / puts away | `iRightHandType`, `iLeftHandType`, `iRightHandEquipped`, `iLeftHandEquipped`, `bEquipOK`, `WeapEquip` or for spells and staves the magic events (below) / `iRightHandEquipped` and `iLeftHandEquipped` 0, `Unequip` |
| Jumps standing / moving | `JumpStandingStart` / `JumpDirectionalStart`; landing `JumpLand` / `JumpLandDirectional`; off a ledge `JumpFall` |
| Attacks | `attackStart`, the left and dual events; a power attack while moving goes the way it moves (`attackPowerStartForward`, `...Backward`, `...Left`, `...Right`); out of a sprint, with `CriticalCharge` or `GreatCriticalCharge`, the sprint attack idles' events (`attackStartSprint`, `attackPowerStart_Sprint`, `_2HWSprint`, `_2HMSprint`, `_SprintLeftHand`), a power one by way of the plain one's state |
| Blocks, bashes | `iWantBlock` with `blockStart` / `blockStop`; `bashStart` |
| Draws and looses a bow | `bowAttackStart` (`crossbowAttackStart`), `attackRelease` |
| Casts and lets go | `bWantCastRight` with `BeginCastRight` (left: `...Left`, `MLh_...`) and the events of the spell's cast (below); with no hand casting any more, `CastStop` |

**Casting** follows what the fight holds in each hand
(`sky_game::player_graph`, `cast.rs`). The graph gets the start event of the
spell's kind (`MRh_SpellAimedStart`, `...SpellSelfStart`, the two
concentration starts, `...WardStart`; `DualMagic_...` for a dual cast), then,
once the spell is charged, `..._SpellReady_Event` (a stream or a ward:
`..._SpellRelease_Event`). Letting a charged spell go plays
`..._SpellRelease_Event`, and `CastStop` waits for it to end. The graph works
out `CastBlend = bWantCastRight - bWantCastLeft`: at 0 each hand's machine has
its own arm, at -1 the left's has both, so a dual cast, which only the left
hand's machine plays, wants the left hand alone until its release ends. A hand whose
cast ends while the other goes on is told `..._Equipped_Event`. A load or
putting the hands away drops the cast. TODO(unverified): when the original
sends these is not public, and the spell still leaves when the key is let go,
not at the release clip's own event.

**Spells and staves** are readied by the root behaviour's magic states, not
by the weapon's draw, whose selector gives a spell the sword's clip. That is
so with a spell or a staff (hand types 9 and 8) in the right hand, or a
staff in the left beside an empty right. The left hand's spell goes with the
weapon's states, beside a weapon or nothing: only those take the empty
right hand's swing. With the hands down the graph is told `Magic_Equip`.
With them up it takes, from anywhere, `MagicForceEquipRight`,
`...Left` or `MagicForceEquip` (the hand that changed, or both) and, back to
a weapon, `MagicWeap_ForceEquip`. TODO(unverified): which of these the
original sends when what is held changes is not known. A raise or a
lowering no state takes at once (the hands put away while they still come
up) is told again until one does, for 3 s at most. Without `CastStop` the
casting states stay, and with them the casting walk and run. NPCs still
draw everything with `WeapEquip` (issue #329).

A weapon that takes both hands (greatsword, battleaxe or warhammer, bow,
crossbow) is the left hand type too, for the player and the NPCs: the block,
bash and readied selectors pick by the left type, and their entries 5, 6, 7
(and the bashes' 12) are those weapons' own clips. In first person the
arms' own idle for a greatsword, battleaxe, bow or crossbow is a bone
switch's child (below).

NPCs' graphs are told the same hand variables as they draw and put away.
`iRightHandEquipped` / `iLeftHandEquipped` take the hand types' numbers
(0 fists, 1 dagger, 2 sword, 3 axe, 4 mace, 5 greatsword, 6 battleaxe, 7
bow, 8 staff, 9 spell, 10 shield, 12 crossbow), as the clips behind each
value in the graphs show. The sprint blends an arm from each, so a weapon
that takes both hands is in both (TODO(unverified): that the engine does
so; the left arm's selector has sprints for them no left hand reaches
otherwise). The sprint and the shout inhale differ by them; the player's
jump and landing clips are the same for every value (the crossbow adds a
bone switch of its own), and the stagger goes by `iRightHandType`.

`moveStart` is told when the player starts moving, and again whenever a
state the graph is in would take it while the player still moves. The
states of an attack, a draw or a sheathe, a block, a bow shot and a cast
end in standing ones, so without this the player glided in its idle
afterwards, and the legs stood under a raised guard.

Every actor's graph is also told `iSyncIdleLocomotion` each update (0
standing, 1 moving). Many machines bind their start state to it, so an
equip, a cast or a stagger entered on the move starts in its moving state;
the arms' guard (`BlockIdle_MovingStanding_Behavior`) follows it in sync
mode. TODO(unverified): that the engine writes the variable so; the graphs
read it and none sets it. So in first person a spell charged on the move
shows the walking arms until it starts.

The human graph's locomotion and drawn idle machines are in sync mode
(`startStateMode` 1) with `iIsInSneak`: entered while sneaking, the six the
port follows (`SNEAK_MACHINES` in `sky-hkx`) start in their sneaking state,
so no frame shows the standing pose
(before, the body stood up for about 0.2 s as it started or stopped walking,
#452). `SneakStart` and `SprintStart` are still repeated for the machines that
are not, which start upright or running (the one `moveStart` enters for a
sprint, or a draw or a landing returns to); a graph already sneaking or
sprinting takes neither event. The other machines in sync, with this variable
or others, are not followed (TODO(unverified): when the engine writes them). A block is the exception: in first person it takes
`SneakStart` and gives up its pose for the sneaking idle, so the events wait
until the block ends. The graph of an NPC in the AI's sneaking stance is told the
same `iIsInSneak`, `SneakStart` and `SneakStop`; nothing puts a person in
that stance yet (there is no `StartSneaking`, and the stance follows only
actors whose race has a sneaking movement type).

The hand types are the graph's own numbering (1 dagger, 2 sword, 9 a
spell, 10 a shield, 12 a crossbow), which differs from the `WEAP`
animation types for daggers, swords and crossbows.

NPCs tell their graphs the same numbering as they draw
(`sky_game::combat::Gear::graph_hands`).

### First and third person

First person is the default view, as in the game. F switches, and so
does the mouse wheel: zooming in past the nearest third-person distance
goes to first person, a notch out of first person goes back
(`sky_game::view`).

**First person.** The view model is the `_1stperson` skeleton
(`meshes/actors/character/_1stperson/skeleton.nif`; the race records
name only third-person skeletons) with the first-person models (`ARMA`
`MOD4`/`MOD5`) of the skin's addons (the race's arms and hands) and of
the worn armor's (a cuirass's sleeves), slot masking as in third person,
no head, and the weapons it holds. Vanilla gauntlets, rings and shields
have no first-person model: a worn addon without one on the hands,
forearms, a ring or the shield (slots 33, 34, 36, 39) wears its
third-person model on the first person skeleton; any other (a helmet,
boots) is not drawn. The High Elf and Wood Elf torsos have no
first-person model either, so only their hands are drawn. One vanilla
first-person model is missing from the archives
(`ThievesGuildVariantCuirassAA`). A second graph plays it: the first
person project (`_1stperson/firstperson.hkx`) with `i1stPerson` 1, told
the same frames and acts as the third-person graph
(`PlayerGraph::first_person`). Only the third-person graph's events go
to scripts and only its root motion moves the player. The second graph
is made once its project has loaded on a worker: it starts from the
graph's initial state and catches up with what each frame says (a weapon
drawn), but a one-shot act sent before it exists (a shout, a swing under
way) is not played on it. The view model is placed with the skeleton's
`Camera1st [Cam1]` node (as posed) on the eye, turned with the camera's
yaw and pitch. The eye goes with that node: it stands at z 120.5 in the
standing clips and at about 86 in the sneaking ones, so a crouched
player sees from 34 units lower (UESP "Skyrim:Sneak": the first person
view "will be lower as if sneaking"), and it dips with the landing and
the swings. The view, the arms, the aim, the activation ray, a book and
a lock being picked are all from that drawn eye; the feet are still
taken from the eye at its standing height, and so is everything else.
Sneaking, the eye does not rise over the crouched height: under a raised
guard the first person graph poses the standing node (and near it in a
punch), and rising from the crouch it comes up no faster than it went
down. Without a posed view model (third person, furniture, arms hidden
by a script) the eye is at its standing height. The renderer draws it
after the world in its own pass over a cleared depth buffer, with its
own field of view, `fDefault1stPersonFOV` (80 by default, read as the
horizontal angle at 4:3; unverified: `Skyrim.esm` does not set it, and
the vanilla idles only fit near 80, see below): it never goes into a
wall.

The pitch is the first person graph's own: `0_master.hkx` runs, while
`IsFirstPerson`, a `hkbTwistModifier` (`LookNodeRotateModifierFixed`)
that turns the `NPC LookNode [Look]` bone about model X by the
`PitchOffset` variable (enabled by `m_bEnablePitchTwistModifier`, 1). In
the vanilla skeleton every bone hangs from the look node, and the look
node and the camera node are both at (0, 0, 120.5) standing. Turning the
whole skeleton about the camera node is that twist, so the arms stay
where the clips put them on the screen whatever the pitch. Looking
level, the clips put the fists (`h2h_idle`) and the spell hands
(`mlh_idle`, `mrh_idle`) 20 to 28 degrees under the view, in the lower
half of the screen. The one-handed idle (`1hm_idle`) holds its grip 34
degrees under it, at the bottom edge: the blade rises into the frame and
the hand is mostly below it (`first_person_real` measures these). The
graph's other first person twist, `1stPRotTwistModifier` (`NPC Rotate`
about Z by up to `RotMax` 5 when moving sideways, `sind(Direction * 360)
* RotMax * clamp(Speed, 0, 1)`, damped), is not run.

**Third person** (F, the wheel, or `--third-person`, `--camera-zoom`).
The body is drawn where the player stands, facing where the camera
faces, with the weapons it carries and the armor it wears: the
third-person models of its equipped `ARMO`s' addons for its race and
sex, the skin's addons only for the slots nothing covers, and the body's
partitions under worn slots hidden (the NPCs' rules, with the player's
equipment in place of the outfit). The camera orbits a pivot 110 units
over the feet: it sits behind it by the zoom, between
`fVanityModeMinDist` and `fVanityModeMaxDist`, moved over the shoulder
by `fOverShoulderPosX` and `fOverShoulderPosZ` (with a weapon out, the
`fOverShoulderCombat...` settings). A ray from the pivot to that spot
stops it 12 units in front of a wall (what never moves: the landscape,
walls, fixed props; clutter and characters do not stop it). The player's
eye (what it aims, activates and hears from) does not move with the view
camera, and in third person it is not lowered in a crouch. Both graphs
run whatever the view.

Unverified: which slots fall back to the third-person model in first
person; the settings' defaults when the load order sets none (the
community's `Skyrim.ini` values); the pivot height; a ray where the game
may sweep a sphere; that the game sets `PitchOffset` to the whole camera
pitch (no graph expression sets it); that the game places the view model
and its camera by the camera node as posed, one to one; that the view
stays down under a crouched player's guard, and the 120 units a second
at which the eye comes down when no clip takes it; `i1stPerson` stays 0
on the third-person graph.

### The player's furniture

Activating a chair, a bed, a crafting station or a woodchopping block
takes the free marker whose entry point is nearest the player, reserved
so no NPC takes it (`sky_game::player_furniture`). The player's graph is
told the enter and exit idles the idle tree picks for it, as an NPC's is,
and holds the pose, and the body is drawn in third person while it sits.
Of the sides the marker allows, the player enters from the one whose entry
point is nearest. The enter clips of chairs and beds carry the body into
the furniture from beside it (`Chair_FrontEnterVar1` by about 63 units, the
side enters by 52), so the player starts there and follows the clip onto
the marker, body, capsule and eye together
(`sky_game::player_furniture::GettingOn`). While a weapon is being put away,
or the exit of the furniture just left still fades out, it stays where it
stood. Once the enter is over, moving, jumping or
activating again gets it up; the player stays put until the exit clip
ends. The graph's clip events reach the scripts, so a woodchopping
block's `ResourceFurnitureScript` gives firewood on the chopping clip's
`AddToInventory`. `--sit <formid>` takes a furniture's marker at the
start.

What an idle puts in the hands (a woodchopper's axe and split logs, a
broom, a tankard, a lute) is an `ANIO` record the graph names in the text
of its `AnimObjLoad` and `AnimObjDraw` events, hung from the skeleton node
the mesh's `Prn` names and taken away on `AnimObjectUnequip`
(`sky_game::anim_objects`, which says what has no source). It is also let
go when the graph stands up from furniture (the exits of the cooking pot
and the smelter raise no unload), when it is dropped out of its idle
(`IdleForceDefaultState`, a weapon drawn, a stagger, a knockdown, a
bleedout), by the dead, and by a load. Nothing
of it is saved: the graph asks again as it enters its states. Of the 80
`ANIO` editor ids (82 records), the human `mt_behavior.hkx` files (third and first person)
name 67 between them.

At a crafting bench the view is the actor's own camera. The bench states of
`mt_behavior.hkx` (sharpening wheel, forge, enchanter, tanning rack,
alchemy lab, cooking spit and pot, smelter, oven, mills) raise
`StartAnimatedCamera`, and from then until the player is up the view is the
skeleton's bone `Camera3rd [Cam3]`, in the space of the body, as the
graph's clips pose it, looking along its +Y. It gets there as the state's
clips fade in. The clips' translation counts although the skeleton locks it: from
its reference place every bench would look the same, and the clips' place
puts the enchanter within 3 units and half a degree of the view measured
in UESP's picture `File:SR-activity-Enchanting.jpg`. The mouse does not
turn it and walls do not stop it (UESP, Skyrim:Frostmere Crypt, a
grindstone whose camera leaves the cell). Once up, the view from before is
back. The sawmill's clip leaves the player standing on its lever, and the
exits of the smelter and the grain mill raise no `IdleFurnitureExit`: the
graph's `IdleChairGetUp` ends the getting up for all three (and sends the
player off the lever), and from it on the ordinary view is back, as the
bone of a standing body is behind its head. TODO(unverified): that the original takes no view key or
wheel under the bench's camera; ours takes neither.

Furniture with the keyword `FurnitureForce1stPerson` (`000A56D7`, the
default object `FFFP`: the two executioner's blocks) keeps the player in
first person while on it, and the view from before is back once up. It is
from the first person skeleton's `Camera1st [Cam1]`, as the first person
clips of the files the graph plays pose it (`_1stperson` has all five
`AOExecutionee` clips), else from the head bone, turned from its rest pose.
On the block it looks left, up and rolled by some 40 degrees, at the
headsman and the tower Alduin lands on, as UESP's picture of it does
(Skyrim:Unbound, `File:SR-quest-Unbound 12.jpg` and `13.jpg`, by eye). The
head bone lies a quarter turn over and looks below level, with the dragon
out of the picture. The camera only moves as the headsman's clips push the
player down, so furniture sat down on by itself is seen from the eye. The
body and the first person arms are not drawn. The mouse turns the view about the
picture's own axes, where the scripts leave looking. Up again, the view is
level and faces as the body does, but for what the mouse had turned it by,
which is kept. The view key and the wheel
wait, as under a bench's camera. TODO(unverified): that the original hides
the whole body and lets the mouse turn the view so.

Other furniture whose state raises no camera event (chairs, beds, the armor
workbench) keeps the third-person view, which is also all that
`FurnitureForce3rdPerson` (120 `FURN` records) asks. TODO(unverified): what
the original shows on furniture with neither keyword.

Closing a crafting station's menu gets the player up (the exit plays).
Loading a save, going through a door, a scripted move and dying all
forget the furniture: the marker is released, a pending request dropped,
and the player is no longer held on it. A marker more than 2048 units from
the player (`SEAT_REACH`) is never taken.

A package's walk gives its body the marker's heading in one step. The view
does not take that step: it turns the short way with the body as it gets on,
and what the player had looked away from the walk's heading is kept, on the
block too. A player told up before it was ever on looks where it did.

TODO(unverified): no public source says how the game brings the player to
the start of the enter clip, how it picks a side, or whether moving breaks
the clip off. Ours: the player slides there from where it stood over 0.35 s
(at once from more than 320 units, as `--sit` across a room), through
whatever is in the way; it takes the nearest side; and it cannot get up
until the enter is over (at most 10 s). The game stays in first person on
some furniture.

### Layers

A blender child can weigh only some bones. A creature's idle is a body clip
with a head layer and a tail layer over it. Each clip carries its bone
weights, and the renderer blends each bone over the clips that weigh it.
The human walk comes as three samples of one clip, over its arms and body,
decoded once. A machine or blend that several layers share advances once
per frame. At most 8 samples play; a clip's samples are kept or dropped
together, so no bone loses its layer mid-fade.

Havok bones drive the NIF nodes of the same name. A paired clip (a
killmove) binds its tracks by name, each actor its own side (see
[Combat](combat.md#killmoves)). Actors farther than 4096 units from the camera
keep their last pose, and only re-posed palette ranges are uploaded. A
ragdoll's bones are matched to the skeleton's nodes once per skeleton; when
one moves only its actor is posed again.

A beheaded actor draws each skinned shape twice, cut by its dismemberment
partitions: the part that stays on the body, and the part that goes with the
severed head, which has its own palette entries posed as the head was when
it came off and moved with the head's body.

**Additive clips and the body build.** A clip whose animation binding has
blend hint 1 (`mt_idle_skinny`, `mt_idlemuscularoffset`,
`mt_walkingcamera`, `mt_morphweightsampledblend`) holds local deltas, not a
pose. It takes no share of the normal clips' `weight` either, so that root
motion and the furniture's hold clip read a pose's whole weight: the project
reads, as it loads, the blend hint of the clips a blender plays without root
motion (`Project::is_additive`; every clip would be thousands of files).
The graph hands each sample its `raw_weight`, the weight before the
blenders above scaled their children down to a total of 1; the renderer
blends the normal clips first (their weights normalised among
themselves), then composes each additive clip on top at its raw weight:
translations added, scales multiplied by the delta lerped from 1, the
rotation `base * slerp(identity, delta, weight)`, a locked translation
holding no delta and a bone no track drives the identity. Blending them as
poses (the viewer did so from #255, when the modifiers started to run)
left every actor in a near T-pose. The human graphs weigh the two body
clips from `weapAdj` (`bodyMorphWeight = clamp(1 - 2 weapAdj, 0, 1)`,
`bodyMorphMuscular = clamp(2 weapAdj, 0, 1)`), which the game feeds half
the actor's body weight (`NAM7` over 100; the player's from its record
too; half way when unknown): skinny at 0, muscular at 1.
Unverified (TODO): the composition order of the additive blend, that the
additive clips are left out of the blenders' normalisation, and the
engine's own value for `weapAdj`.

Not done (#196, #254): root motion for turns in place and for the glide to a
stop, the player's locomotion (input speed), the other modifiers (look-at,
foot IK, ragdoll controls, the event modifiers), the events of expressions
and the engine's `Is...` variables, `bAnimationDriven`, and
flying for the other creatures (the chaurus hunter and the other fliers
have no flight order; the dragon's is in [Flying](#flying)). Floaters
such as the storm atronach and the seeker have no walk clips and move in
their idle. The walk/run switch is by speed, not by the AI's running state.
There is no vanity camera.

## Weapons

The equipped weapon hangs from its sheath node (`WeaponSword`,
`WeaponBack`, ...) and moves to the `WEAPON` node when drawn. The scabbard
stays on the body. Effect shapes (Dawnbreaker's rays, the Daedric red, the
Ghostblade's whole blade) go with the weapon
([Rendering](rendering.md), "Placed effects").

A shield is not drawn while a weapon that takes both hands is in hand: a
two-handed melee weapon, a bow or a crossbow. The player's is taken off as
she equips one ([Combat](combat.md)); an NPC's stays worn and returns when
the weapon is put away. The graphs are told of the weapon in the left hand
too, leaving none for a shield, and UESP "Skyrim:Butcher" says of a bandit
with a two-handed weapon that he carries a shield but does not use it unless
disarmed. TODO(unverified): where the original puts that shield meanwhile,
and whether a two-handed weapon's owner wears it with the weapon away.

The ammunition that is on is a quiver on the skeleton's `QUIVER`, with or
without a bow (UESP "Skyrim:Archery": arrows "appear on the back of your
character" even with the bow unequipped). Its model (`AMMO` `MODL`, `Prn` =
`QUIVER`) holds the quiver under a node `ArrowQuiver` and one arrow beside
it. That arrow is shown on the `WEAPON` node, which the bow clips move to
where its point is, while the bow is in hand and the graph has it on the
string: from `arrowAttach` (the draw clips; a crossbow's equip and reload) to
`arrowRelease` (the release clips) or `arrowDetach` (the states that put
weapons away or take them out, a stagger and a called-off draw among the
ways in). NPCs and both views of the player are the same, except that the
first person draws no quiver, its back being behind the eye. A ragdoll holds
no arrow.

- The quiver does not empty as arrows are shot; it goes with the last one.
  TODO(unverified): whether the original takes arrows out of it.
- A crossbow has no bolt on it. TODO(unverified): where the original puts it.
  `WEAPON` carries the crossbow, and neither its model nor the skeleton has a
  node for the bolt. Arrows left on beside a crossbow stay in the quiver.
- The bow's string stays straight.

A worn model's unskinned shapes, those that glow included, hang from the
skeleton node its NIF names: the root's `Prn` string extra data, else the
root's own name, else the actor's root. In the five masters' `ARMA` and head
part models it is the shields that need it: of 35 such models with `Prn` =
`SHIELD`, 30 have a root of another name (`IronShield`, `HideShield`, ...)
and 5 one called `SHIELD`. The only other is the Vampire Lord's cape (`Prn` =
`NPC Spine2 [Spn2]`). No head part has an unskinned shape.

## Dead actors

- `ACHR` flag 0x200 marks a reference as starting dead. `Skyrim.esm` has
  1151, 1097 of them with a placed ragdoll pose (`XRGD`).
- `Kill`, `KillSilent` and `Resurrect` are bound; `KillEssential` runs as the
  vanilla script. `Kill` on an essential actor puts it down in bleedout (see
  [Combat](combat.md#bleedout)). `OnDying` and `OnDeath` go to the actor's
  scripts with the killer.
- Dead actors leave the AI and become ragdolls (see
  [Combat](combat.md#ragdolls)); those that start dead too.

### The placed ragdoll pose

`XRGD` is a list of 28-byte entries, one per rigid body of the skeleton's
ragdoll, in the order of the skeleton's `bhkRigidBody` blocks: the body's
part number (a byte), three unknown bytes, a position and a rotation (three
floats each, Euler angles like a reference's). The first entry is the root
body (the pelvis), relative to the reference; each other is relative to its
parent body (the body the joint hangs it from). A human corpse has 18.

A corpse with one starts as its ragdoll in that pose and settles from there
(`sky_physics::placed_pose`). The convention (the reference's Euler order,
each body relative to its joint parent) was checked over the 200 first human
corpses of `Skyrim.esm`: it is the one that lays them flattest.
TODO(unverified): whether the stored frame is the body's or its node's; the
lengths between bodies in `XRGD` are a little shorter than the skeleton's.

The human corpses of Bleak Falls Barrow lie as placed, one face down on the
rocks:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell BleakFallsBarrow01 \
  --meet-ref 373a6 --meet-distance 160 --act 200:meet ...
```

## Collision

The walking player and every living actor in the loaded cells have a capsule.
Its size comes from the skeleton's bounding box (the `BBX` extra data on its
root: centre and half extents): radius the half width, height the top of the
box, both times the actor's scale. The human skeleton's box gives the
player's capsule (22 by 128); a creature's gives its own. A skeleton
without one gets the player's.
The player cannot walk through NPCs, and NPCs walk round the player and each
other.

## Numbers

On the vanilla data:

| Measure | Value |
|---|---|
| `.hkx` files in `Skyrim - Animations.bsa` | 7699, all parse |
| Behavior graphs | 428, all read, in 0.25 s |
| One animation file decode | 17 µs average |
| One behavior graph update | 0.94 µs |
| Actors in vanilla interiors | 5839 in 759 cells, assembled in 334 ms |
| Posing and palette upload, Bannered Mare (6 actors) | 24 µs per frame |
| Posing and palette upload, 150 actors | 0.54 ms per frame |

## Tests

```sh
cargo test -p sky-game --test it actors_real:: -- --ignored --nocapture
cargo test -p sky-game --test it faces_real:: -- --ignored --nocapture
cargo test -p sky-game --test it animation_real:: -- --ignored --nocapture
cargo test -p sky-game --test it creatures_real:: -- --ignored --nocapture
cargo test -p sky-game --test it flight_real:: -- --ignored --nocapture
cargo test -p sky-game --test it locomotion_real:: -- --ignored --nocapture
cargo test -p sky-hkx --test it real_data:: -- --ignored --nocapture
cargo test -p sky-hkx --test it behavior_real:: -- --ignored --nocapture
```

Unverified choices are listed in the docs of `sky_world::actors`,
`sky_render::skin` and `sky_render::anim`.
