# Skyforge — clean-room reimplementation of the Skyrim SE engine

An open-source Rust engine that runs Skyrim Special Edition using the game data
you own, in the spirit of OpenMW. It is **not** a decompilation: no Bethesda
code is copied or disassembled. Behaviour is rebuilt from publicly documented
file formats (UESP, xEdit, nif.xml) and from observing the original game.

## Goals

| Goal | How |
|---|---|
| Native Linux + Windows | Pure Rust, no platform-specific code outside `std` and portable crates |
| Mod support | Reads ESM/ESP/ESL, BSA and loose files exactly like the original; SKSE plugins need a translation layer (later phase) |
| No plugin limit | FormIDs are remapped into an internal 32-bit-per-plugin global id space; the 254 full / 4096 light caps do not exist |
| Same gameplay | Formats and record semantics follow the original; optimisations never change observable behaviour |
| Faster loading | Memory-mapped archives, parallel plugin parsing, lazy record decoding, asset streaming instead of load screens |
| Leaner assets | Offline optimiser (later phase): BC7 textures, mesh optimisation, deduplicated archives |

## Workspace

| Crate | Role |
|---|---|
| `sky-esp` | Plugin (ESM/ESP/ESL) parser: header, groups, records, subrecords, compressed records |
| `sky-bsa` | BSA v104/v105 archive reader (zlib + LZ4) |
| `sky-loadorder` | `plugins.txt`, master resolution, FormID → global id mapping without limits |
| `sky-vfs` | Virtual filesystem: loose files over archives, archive priority by load order |
| `sky-nif` | NIF mesh parser (SSE 20.2.0.7 / BS 100): scene graph, BSTriShape packed vertices, skinning, shader properties, Havok collision blocks (`bhk*`) |
| `sky-hkx` | Havok packfile reader (SSE 64-bit `hk_2010.2.0-r1`): sections and fixups, `hkaSkeleton`, `hkaAnimationBinding`, spline-compressed and interleaved animations |
| `sky-pex` | Papyrus PEX (compiled script) reader, writer (byte-exact round trip) and disassembler |
| `sky-papyrus` | Papyrus VM core: lazy script linking, values and casts, all 36 opcodes, states, events, natives, latent waits, green-thread scheduler with a per-frame budget |
| `sky-runtime` | Game state over the record index (references, quests, aliases, globals, factions, actors, lists), VMAD script attachment, alias fills, new-game quest startup, cell load/unload events and the core Papyrus natives |
| `sky-conditions` | `CTDA` condition evaluator over a query trait (OR binds tighter than AND); the condition functions vanilla quests use most |
| `sky-dds` | DDS texture reader (BC1–BC7, DX10, cubemaps, volumes), optional RGBA8 decode |
| `sky-records` | Zero-copy typed record views with byte-exact round trip (incl. `QUST` with log entries and alias fill types, `CTDA` conditions with the xEdit function table, `LCTN`, `VMAD` scripts and fragments, `FACT`, `RELA`, `FLST`, `LVLI`, `LVLN`, `ARMA` armor addons, `OTFT` outfits, NPC appearance and `RACE` skin/skeleton fields, `NAVM` navmesh geometry, `NAVI`, `PACK` packages); localized string tables |
| `sky-world` | Whole-load-order record index (parallel, override-aware); interior and exterior (worldspace grid, persistent refs, landscape) cell assembly; placed NPC appearance (templates, leveled picks, outfit, race-matched addons, slot masking, FaceGen head) |
| `sky-optimise` | Offline texture recompression into a cache BSA, gated by per-mip PSNR (`skyforge-optimise` CLI) |
| `sky-render` | wgpu renderer: mesh packing, BSLightingShader materials, compressed texture upload, background asset streaming, GPU skinning, actor idle animation |
| `sky-physics` | Collision world on rapier3d: NIF Havok shapes and `LAND` terrain built on workers, the player's character controller at a fixed 60 Hz |
| `sky-ai` | NPC AI: navmesh A* and funnel paths, package selection by schedule and conditions, Sandbox/Travel/Wait/Sleep procedures, capsule or navmesh locomotion, idle/walk/run blend weights |
| `sky-audio` | Sound: WAV/xWMA/FUZ decoding, a mixer with 3D attenuation and categories, and an engine that decodes on loader threads and outputs to the sound device (cpal) or a null backend |
| `sky-game` | Glue between world and renderer: cell scene to instances, XCLL/LIGH lighting, spawn point; the script host that runs `sky-runtime` in the frame loop; the `skyforge-viewer` CLI |

## Building

On Linux the viewer's sound output (cpal) links ALSA, so install its
headers first (`sudo apt-get install libasound2-dev` on Debian/Ubuntu,
`alsa-lib` on Arch, `alsa-lib-devel` on Fedora). Without a device, or with
`--no-audio`, the viewer mixes into a null backend; `cargo build -p sky-game
--no-default-features` builds it without cpal at all.

## Renderer

`sky-render` uses **wgpu 30.0.2**, **winit 0.30.13** (latest stable; 0.31 is
still in beta) and **glam 0.34.3**. Vulkan on Linux, DX12/Vulkan on Windows.

```sh
cargo run --release -p sky-game --bin skyforge-viewer -- \
    --data "<Skyrim>/Data" --mesh meshes/clutter/barrel01.nif
# or placed instances: one `model-path m0..m15` (column-major) per line
cargo run --release -p sky-game --bin skyforge-viewer -- --data "<Skyrim>/Data" --instances placed.txt
```

Interior cells (five masters, plus the active plugins of `--plugins plugins.txt`;
archives and loose files mounted like the game does; the window opens at once
and the log prints time to first frame and to all resident):

```sh
cargo run --release -p sky-game --bin skyforge-viewer -- \
    --data "<Skyrim>/Data" --cell WhiterunBanneredMare
```

Exterior worldspaces stream the (2k+1)² cells around the camera on worker
threads (`--grids-to-load 5`, the original's `uGridsToLoad`), prefetch the
next ring in the direction of travel and unload with hysteresis; the frame
never waits on a load. Landscape is drawn from `LAND` (heights, normals,
vertex colours, base + alpha texture layers per quadrant via `LTEX` → `TXST`).
The log prints time to first frame and to the full grid being resident:

```sh
cargo run --release -p sky-game --bin skyforge-viewer -- \
    --data "<Skyrim>/Data" --worldspace Tamriel --at 4 -3
```

Exteriors have a sky and weather: the worldspace's climate (`WRLD` `CNAM`, `CLMT`) picks a weather (`WTHR`; the first by chance, or `--weather <EditorID>`), whose colours per time of day drive the sun, directional ambient (`DALC`) and fog on terrain and objects, and the sky dome (atmosphere gradient, scrolling cloud layers, stars, sun and glare). `--hour <0-24>` sets the start hour (default 8, the original's `GameHour`) and `--time-scale` the game seconds per real second (default 20, the original's `TimeScale`; 0 freezes the clock). The time-of-day model is `sky_world::sky`; its unverified parts (blend shape, sun arc, star visibility, cloud speed, sun size) are listed in its module docs. Weather transitions and moons are not done (#31, #32).

Water: every exterior cell with the has-water flag gets a plane at its `XCLW` height (else the worldspace `DNAM` default, hidden under the land when below it); interiors with the flag use `XCLW`. The type is `XCWT`, else the worldspace `NAM2`, else `DefaultWater`. The water pass runs after the opaque pass with the depth buffer bound read-only: shallow-to-deep colour by water thickness, three scrolling noise-normal layers from the `WATR` wind directions and speeds, fresnel between the body colour and the sky (time-of-day colours) tinted by the reflection colour, sun specular and water fog. Shapes with `BSWaterShaderProperty` use the same shading with `DefaultWater`. Screen-space reflections, refraction and the weather water multiplier are not done; the `WATR` `DNAM` fields other than colours, wind and fog are partly guessed (see `sky_records::water`). Distant LOD and grass are not drawn yet.

The camera spawns at the first `XMarkerHeading`/`COCMarkerHeading`, else the
centre of the placed references. With scripts running (the default for `--cell` and
`--worldspace`) whether a reference shows, and where, comes from the script runtime:
initially-disabled and enable-parent references, and whatever scripts enable, disable
or move. With `--no-scripts` only the initially-disabled flag hides a reference. Cell fog (XCLL near/far, colours, power, max) is drawn in every pass and the clear colour is the far fog colour; the formula is documented on `sky_render::Fog`.

With `--cell` or `--worldspace` the camera is a walking player (see [Physics](#physics)); F toggles
flying (`--fly` starts flying). WASD to move, Space jumps (flying: Space/C up and down), Shift
sprints (flying: faster), hold a mouse button to look
around, E activates the reference under the crosshair (see [Load doors](#load-doors)),
L toggles a torch light, Esc quits. Meshes and textures load on worker
threads and appear when they are ready, so the frame loop never waits on IO.
The GPU test (`tests/headless.rs`) is `#[ignore]` and runs only locally:
`SKYRIM_DATA=... cargo test -p sky-render --release --test headless -- --ignored`;
the cell renders are `cargo test -p sky-game --release --test cells -- --ignored --nocapture`;
the sky renders (Whiterun at hours 6, 12, 19, 23) are `cargo test -p sky-game --release --test exteriors renders_whiterun_sky -- --ignored --nocapture`.

### Actors

Placed NPCs (`ACHR`) are assembled from their records on the cell loader:
the `TPLT` template chain (per template flag), race skeleton and skin
(`WNAM`), the default outfit with leveled items picked deterministically per
reference, `ARMA` addons matched to the race, sex and weight (`_0`/`_1` meshes
are morphed on the worker), biped slot masking, and the FaceGen head (the head from head parts when the
NPC has no FaceGen file). They draw
GPU-skinned (a bone palette storage buffer, one draw per visible skin
partition). Disabled actors are hidden through the runtime ref state.

Skin is tinted per actor: a FaceGen head uses its baked face tint map
(texture slot 6), bodies, hands, feet and head parts use the NPC's skin tone
(`QNAM`), both blended over the diffuse map with the overlay blend in gamma
space. Hair takes the NPC's hair colour (`HCLF` / `CLFM`) or the FaceGen
shader colour. Actors with different tints or head part textures share the
meshes and get their own material variants. Heads from head parts (`HDPT`)
follow the NPC's `PNAM` list, plus the race's default face, mouth and eyes
when the NPC names none; the head part texture sets (`TNAM`) apply to the
eyes, brows and face. Face morphs (`NAM9`, the tri files) are not applied
yet, so such heads show the race's default face. Skin with model-space
normals and no specular map (the vanilla female hands) has no specular; it
drew bright golden specks before.

Human actors (skeletons under `meshes/actors/character/`) loop their default
idle: the rig and clip the vanilla character files name
(`character assets/skeleton.hkx` + `animations/male/mt_idle.hkx`, the female
ones for women), read by `sky-hkx` on a worker. Every frame each actor samples
the idle at the animation clock plus a per-actor phase (a hash of its
reference), Havok bones drive the NIF nodes of the same name (bones with
`lockTranslation` keep their reference translation) and the palette is
rewritten. Creatures keep the rest pose until behavior graphs are read.
Unverified choices are listed in the `sky_world::actors`, `sky_render::skin`
and `sky_render::anim` docs; `sky-hkx` cites its format sources.

On the vanilla `Skyrim - Animations.bsa`: 7699 `.hkx` files, all parse
(6126 spline-compressed animations, 376 skeletons, 1238 behavior and project
files), no unknown animation class; every animation stores its rotations as
`THREECOMP40` (the 48-bit and polar formats are verified only by round
trip). An animation file decodes in 17 µs on average (max 0.6 ms).
`mt_idle` (99 tracks, 275 frames) decodes in 75 µs; posing 99 bones takes
2 µs. Posing and palette upload per frame, on the main thread: 24 µs for the
Bannered Mare's 6 actors, 0.54 ms for 150 actors (22125 palette bones).
Animated actors farther than 4096 units from the camera keep their last
pose, and only re-posed palette ranges are uploaded.

On the vanilla interiors: 5839 actors in 759 cells assemble in 334 ms (no
errors). All 2603 human actors have a FaceGen head; the 3236 without one are
creatures, undead and automata, whose heads are in their skin addon. With the
FaceGen files hidden, all 2603 humans build a head from head parts. The
Bannered Mare: 6 visible actors, 885 palette bones built in about 0.2 ms, 72
skinned draws, about 0.1 ms of GPU time per frame (1.05 ms vs 0.94 ms without
actors, AMD on radv, 1280x720). Renders (two animation times per
actor): `SKYRIM_DATA=... cargo test -p sky-game --release --test actors_real --
--ignored --nocapture`; HKX checks: `SKYRIM_DATA=... cargo test -p sky-hkx
--release --test real_data -- --ignored --nocapture`.

## Physics

`sky-physics` uses **rapier3d 0.36.1** (pure Rust, maintained; triangle meshes, convex hulls,
compounds and a kinematic character controller with autostep, slope limit and ground snapping).
The world runs in Havok units (metres): the CK wiki's "Unit" page gives `hk × 69.99125 = game
units`; NIF collision is stored in Havok units, node transforms in game units.

- Every `bhkRigidBody`/`bhkRigidBodyT` of a placed model (box, sphere, capsule, cylinder, convex
  vertices, (convex) transform, list, MOPP over compressed mesh, NiTriStrips shapes) becomes a
  fixed collider at the reference's transform and scale, when its layer is one the character
  controller collides with (`L_CHARCONTROLLER`'s row of the `COLL` records) and solid (not
  trigger, water, acoustic space, ...). Each loaded exterior cell adds its `LAND` heights as a
  mesh split like the drawn landscape.
- Shapes are built on worker threads; the frame inserts finished ones within 1 ms. The collision
  world follows the scene, so what scripts enable, disable or move gains or loses collision.
- The player: a 128-unit capsule (6 ft, the playable races' scale 1.0), gravity, walk/run/sprint
  from the `MOVT` records (`NPC_Default_MT` 80.1/370, `NPC_Sprinting_MT` 500), jump height from
  `fJumpHeightMin` (76), stepped at 60 Hz (the original's `fMaxTime` 0.0166) and interpolated for
  drawing. After a spawn or a load door the player is held until the collision within 2048 units
  is resident, so it never falls through a floor that is still loading.
- Unverified (crate docs): gravity 9.8 m/s², capsule radius 22, step height 32, max slope 50°.
- Clutter: a `bhkRigidBody` with dynamic motion becomes a simulated body (mass, friction,
  restitution, damping and centre of mass from its `cinfo`; friction and restitution of two
  surfaces multiply, as in Havok; all dynamic parts of a model are one body; inertia from the
  shape; CCD on). The player pushes it (a 90 kg character, no spin), it sleeps at rest, and its
  pose feeds the render instance (interpolated between steps) and the runtime's
  `GetPosition`/`GetAngle`. Bounds: bodies farther than 2048 units are created asleep; over 128
  awake, the slow ones farthest from the player are put to sleep, but a moving body is never
  frozen, so the count passes 128 while a cell's items fall at load and settles back; a body that
  stays slow (0.3 m/s, 2 rad/s) or within 5 cm of where it was for 4 s is put to sleep (piles keep
  each other awake otherwise). Dynamic meshes are simulated as convex hulls. A dynamic body with
  constraints (hanging signs, hanging game, impaled corpses, cart wheels; constraints are parsed but
  not simulated yet) stays a fixed collider at its rest pose. The `0x40` bit of a filter's flags
  means "no collision"; `0x80` is a linked group and collides (buckets, food, doors carry it).
- Triggers: volumes on the `COLL` trigger layers (`L_TRIGGER`, `L_ACTORZONE`, `L_GASTRAP`,
  `L_TRAP_TRIGGER`) are sensors; while the player walks, entering or leaving one sends
  `OnTriggerEnter`/`OnTriggerLeave` (player as the argument) through the runtime, to the reference
  and its aliases. The player also leaves when the trigger unloads or the free camera takes over
  (unverified that the original does). `XPRM` primitive triggers are not done.
- Doors: collision is removed while a door is open (state 1 or 2) and restored when closed (3);
  the runtime journals the open state, so scripts and activation both move the collision.
- Activation picks use collision where the reference has it (clutter, doors), and the render
  triangles otherwise.
- Walking speeds by direction come from `MOVT` (forward, back, left, right; the sprint set falls
  back to run's sideways speeds because its own are 0).
- Unverified (crate docs): gravity 9.8 m/s², capsule radius 22, step height 32, max slope 50°,
  character mass 90 kg, the settle rule and the 128 bound, the friction of terrain, inertia from
  the shape around the authored centre of mass, and whether the original sends a trigger leave
  when the trigger unloads.

Headless walk over the real data (Bannered Mare, Whiterun's streets, the tundra at Tamriel 4,-3):
`SKYRIM_DATA=... cargo test -p sky-game --release --test physics_real -- --ignored --nocapture --test-threads 1`.
Step (player move + world step), Ryzen 5 9600X:

| Walk | Step p50 | Step p99 | Colliders | Simulated bodies (awake at most) | Landscape cells | Collision resident after load |
|---|---|---|---|---|---|---|
| Bannered Mare | 256 µs | 0.90 ms | 614 | 245 (245) | 0 | 8.8 ms |
| Whiterun streets | 261 µs | 0.71 ms | 785 | 116 (115) | 7 | 11.2 ms (streamed cells: ≤ 15 ms) |
| Tamriel 4,-3 | 117 µs | 0.56 ms | 1607 | 63 (37) | 48 | 10.2 ms |

The Mare's clutter, left alone, settles (nothing awake, no drift over 10 s after the first 50 s;
rolling cheese wheels take about 40 s), the same way on every run; at rest the step is 15 µs
(p50). The step cost in the table above is the awake bodies falling and settling at load; the
first 5 s of the Mare alone are p50 295 µs, p99 0.93 ms, max 2.8 ms.

The player never went below the ground it stood on in any walk.

## Scripts

`sky-runtime` binds the Papyrus VM to the load order. A new game starts the
start-game-enabled quests (aliases filled, scripts attached from `VMAD` with
their properties, `OnInit`, start-up stage fragments) and attaches the scripts
of the other quests and of persistent references. Aliases are filled by every
fill type but "from event" (find matching with its conditions, location alias
reference, external, created reference, ...); a quest whose non-optional alias
cannot be filled refuses to start. A stage runs the fragment of its first log
entry whose conditions pass. Conditions are evaluated by `sky-conditions`;
functions it does not know pass and are counted by name. 123 natives are
bound (quests, stages, objectives, aliases, references, locks and open
state, factions, actors, form and leveled lists, locations, linked refs,
globals, `Debug`, update registrations); the rest log as unbound and are
counted by name. A VMAD value for a function-backed property runs its setter. The
semantics the public docs leave open are listed in the crate docs.

```sh
# Boot the five masters, run 600 frames and print errors and unbound natives:
SKYRIM_DATA=... cargo test -p sky-runtime --release --test real_data -- --ignored --nocapture
# Count the condition functions and alias fill types vanilla quests use:
SKYRIM_DATA=... cargo test -p sky-conditions --release --test usage -- --ignored --nocapture
```

### Scripts in the viewer

With `--cell` or `--worldspace` the viewer runs Papyrus scripts in the frame loop;
`--no-scripts` turns them off. The runtime starts a new game on a worker thread (about
1.4 s over the vanilla masters), so the window and the first frame never wait for it;
cells that stream in before it is ready show by their record flags and are reconciled when it
arrives. After that every frame gives the VM at most 1.2 ms (`fUpdateBudgetMS`) and cell
work at most 1 ms:

- the scripts of non-persistent references attach when their cell loads (`OnInit` once, then
  `OnCellAttach` and `OnLoad`; `OnLoad` only for enabled references, since it means the 3D is
  there) and get `OnCellDetach`/`OnUnload` when it unloads, with their state and update
  registrations kept for the next load;
- what scripts enable, disable or move shows in the scene on the next frame, enable parents
  and lights included;
- the game clock is the sky's (`--hour`, `--time-scale`) and feeds `GameHour`,
  `GameDaysPassed` and `TimeScale`; the camera is the player;
- `E` activates the reference the crosshair ray hits first (up to 512 units, against the
  triangles of resident models, else their bounds; statics stop the ray but are never picked):
  the default processing runs (doors open and close and keep their state, locked doors
  refuse, load doors move the camera, containers, actors and items are logged), then
  `OnActivate`, then `OnOpen`/`OnClose`; `BlockActivation` skips the default processing.
  The crosshair's activate prompt ("Open The Bannered Mare", "Search Chest (Locked:
  Adept)") is logged and shown in the window title, with names from the plugins' string
  tables;
- on exit a summary lists script time per frame (p50/p99/max), cells and references handled,
  Papyrus errors and the unbound natives scripts called; `--papyrus-log <file>` writes every
  log entry to a file; `--max-frames N` exits after N frames for timing runs.

```sh
# Headless run over the real data (Whiterun's exterior, then the Bannered Mare), no GPU:
SKYRIM_DATA=... cargo test -p sky-game --release --test scripts_real -- --ignored --nocapture
```

### Load doors

Load doors (`XTEL`) need no loading screen. The destination of the load door the camera
aims at (within 4096 units) or stands by (within 1024) is staged while the player walks
up: an interior is assembled on a worker, an exterior gets a detached cell stream around
the arrival point, and their models and textures are made resident without being drawn
(the worldspace's sky is read on a worker too). Prefetching never delays the current
view: its loads are queued only once everything drawn is resident, and its assets are
the first to go when the GPU budget is full. At most two spaces are staged. Going
through then swaps the spaces in
one frame: the old space's references unload in the script host and the new ones load,
lighting, fog, sky and water switch with the worldspace, and the old space stays staged
for 30 s for the way back. A destination that is not resident yet (`--no-prefetch`, or E
pressed straight away) fades the frame to black (120 ms) until it is, then fades back
in; a cell that fails to load counts as settled, and a trip still waiting after 10 s is
abandoned, so the frame never stays black. A door within the same space only moves the
camera. The viewer logs the time from E to the swap and to the first destination frame.
Door swing animations are not played: a door's open state changes at once.

Timings (`SKYRIM_DATA=... cargo test -p sky-game --release --test doors_real -- --ignored
--nocapture --test-threads 1`, RX 9060 XT, warm file cache), E to first destination frame:

| Trip | Prefetched | Cold |
|---|---|---|
| Whiterun → Bannered Mare | 3.1 ms | 58 ms |
| Bannered Mare → Whiterun | 7.5 ms | 161 ms |
| Dragonsreach → Dragonsreach basement | 2.2 ms | 42 ms |

Starting in the Bannered Mare (its exit door is prefetched from the spawn point), time
until everything drawn is resident: 78 ms without prefetch and 82 ms with it (warm file
cache), 211 ms and 225 ms with a cold one; the prefetch completes afterwards (227 ms
warm, 643 ms cold).

## AI

`sky-ai` runs NPCs on their AI packages (CK wiki "Package", UESP "AI Packages", the
`NAVM`/`PACK` layouts from xEdit; every guess is a `TODO(unverified)` in the crate docs):

- **Navmeshes**: `sky-records` decodes `NVNM` geometry (vertices, triangles with their
  neighbours and edge links, door and cover triangles, the search grid) zero-copy; all 15966
  `NAVM`s of the masters (2.7 M vertices, 3.3 M triangles) and every `NAVI` and `PACK` decode
  strictly (every field consumed whole). Only edge links of kind 0 join meshes; kinds 1 and 2
  (2351 each, unnamed in xEdit, maybe ledges) are treated as boundaries for now. Meshes with
  non-finite vertices are rejected, and degenerate or huge triangles stay out of the lookup grid,
  so loading costs as much as the mesh. Paths are A* over triangles (bounded to 30 000
  expansions), string-pulled through the crossed edges, turning points kept 24 units off the
  corners they wrap.
- **Packages**: an actor runs the first package of its `PKID` list (or its template's) whose
  `PSDT` schedule allows the game time and whose conditions pass, re-evaluated every real
  second (staggered) and on `EvaluatePackage`; the procedure comes from the `PKCU` template's tree, the
  location and target from the data inputs the main procedure reads (`PKC2`; door and
  dialogue procedures and a `Wait` that only times another one are not the main one). Sandbox and Eat (wander to random navmesh points in
  the radius and idle), Travel, Sleep (go there and lie still; no furniture yet) and Follow
  run; Wait, Sit and the other procedures go to the location and stand. Changes send `OnPackageEnd`/`OnPackageChange`/`OnPackageStart` to the
  actor's scripts and `GetCurrentPackage` answers.
- **Locomotion**: within 4096 units of the player an actor walks a `sky-physics` capsule (the
  player's controller and speeds from `NPC_Default_MT`); further away it slides along the
  navmesh and ticks every fourth frame. Path searches are resumable and budgeted per frame (4 new
  searches and 4096 triangle expansions between them; a longer search carries on next frame), and
  the whole AI tick stops starting actors after 2 ms; an actor that sinks 128 units under its navmesh is put back. The renderer blends
  `mt_idle`, `mt_walkforward` and `mt_runforward` by the actor's speed.

Headless runs over the real data (`SKYRIM_DATA=... cargo test -p sky-game --release --test
ai_real -- --ignored --nocapture --test-threads 1`), time scale 240, 60 ticks per second:

| Run | Actors | AI tick p50 / p99 / max | Paths (mean search) | Under the navmesh (worst) |
|---|---|---|---|---|
| Bannered Mare, 08:00–24:00, capsules | 6 | 109 µs / 0.40 ms / 0.96 ms | 145 (4.5 µs) | 17 units, no rescues |
| Whiterun exterior (7×7 cells), 06:00–18:00 | 32 | 6.6 µs / 7.6 µs / 0.27 ms | 44 (35 µs) | none |

In the Mare Hulda keeps `WhiterunInnkeeperPackage` (sandbox by the bar), Saadia takes her 9x12
package at 09:00 and drops it at 21:00, Brenuin switches to `BrenuinMarketPackage14x5` at 14:00
and back to the Mare at 19:00, Lucia switches at 20:00. Most townsfolk start the day in their
houses, and packages that lead to another cell need doors, which the AI does not use yet.

### AI in the viewer

With scripts on, the viewer runs the AI of the shown cells (`sky_game::live`; `--no-ai` turns
it off): cells are read on a worker as they stream in, actors move in the scene each frame and
their positions go back to the runtime (`GetPosition` follows; a script `MoveTo` moves the AI).
The runtime owns where each actor is: a position and the cell holding it (`GetParentCell`;
`MoveTo` into another space works). An actor whose package place is in another space (an
interior, another worldspace) moves there offscreen: at once when its cell loads (its actors are
held back until placed), through the shown load door toward that space (or toward a space it is
reached through, such as the city outside on the way to Dragonsreach) when it reaches it, or at
once when the player is far. Actors offstage (away, or at home in a cell no longer shown) have
their package chosen again a few a frame, in turn; a script's move holds until the package
changes. No actor appears or vanishes within 8192 units of the player: one arriving near comes
out of a load door and walks, else it waits; after 60 s of waiting it goes or comes where the
player does not see. Away from its own cell an actor is hidden there and
shows in the cell it is in when that cell is shown. Moving is instant (no travel time); the crate
docs list the unverified choices.

At a new game (08:00) in Whiterun the 43 garrison actors staged behind Dragonsreach end at their
posts or out of sight: the 12 Stormcloaks stay disabled, the night shift sleeps in the jail, the
Dragonsreach and porch guards go to those spaces, the gate and exterior guards to Tamriel, the
guardhouse pair to their chairs, and the market guard stands at his post in his outfit (the
Stormcloak meshes in Whiterun yellow by their alternate textures, the shield on his arm)
(`SKYRIM_DATA=... cargo test -p sky-game --release --test live_real -- --ignored --nocapture`).
The AI costs 0.1-0.3 ms a frame in the viewer (`--cell WhiterunBanneredMare` and `--worldspace
Tamriel --at 4 -3`, 600 frames).

## Roadmap

1. ~~Data layer~~: esp, bsa, loadorder, vfs
2. ~~Asset formats~~: NIF meshes, DDS textures, typed records, texture optimiser
3. **Renderer** (current) (wgpu), cell/worldspace streaming, terrain
4. Scripting: ~~Papyrus VM~~ (PEX bytecode), game state and core natives (in progress: `sky-runtime`); AI packages (in progress: `sky-ai`), combat; physics (Havok replacement: static collision and the player done, `sky-physics`)
5. Audio, UI (Scaleform replacement), save games
6. Asset optimiser, SKSE compatibility layer

## Conventions (all crates)

- **Test-driven**: write a failing test first, then the minimum code, then refactor.
- Unit tests build **synthetic binary fixtures in code**; no copyrighted data in the repo.
- Integration tests against real game data read the `SKYRIM_DATA` env var
  (path to `Data/`) and are `#[ignore]` so CI runs without the game:
  `SKYRIM_DATA=... cargo test -- --ignored`
- Errors via `thiserror`, no `unwrap()` in library code, no `unsafe` except mmap.
- Parsers are zero-copy where practical (`&[u8]` borrowed from an mmap).
