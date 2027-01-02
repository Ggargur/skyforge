# Architecture

Skyforge is a Cargo workspace. Every crate lives in `crates/<name>` and is
published in the workspace as `sky-<name>`.

## Dependencies

Format parsers depend on nothing else in the workspace. `sky-game` depends on
almost everything and nothing depends on it.

| Crate | Depends on |
|---|---|
| `sky-esp`, `sky-bsa`, `sky-nif`, `sky-hkx`, `sky-tri`, `sky-dds`, `sky-pex`, `sky-audio` | — |
| `sky-loadorder` | `sky-esp` |
| `sky-vfs` | `sky-bsa` |
| `sky-records` | `sky-esp`, `sky-loadorder` |
| `sky-world` | `sky-esp`, `sky-loadorder`, `sky-records` |
| `sky-conditions` | `sky-loadorder`, `sky-records` |
| `sky-papyrus` | `sky-pex` |
| `sky-runtime` | `sky-esp`, `sky-loadorder`, `sky-records`, `sky-world`, `sky-conditions`, `sky-papyrus` |
| `sky-physics` | `sky-nif` |
| `sky-ai` | `sky-loadorder`, `sky-records`, `sky-conditions`, `sky-physics` |
| `sky-render` | `sky-nif`, `sky-hkx`, `sky-tri`, `sky-dds`, `sky-vfs` |
| `sky-ui` | `sky-vfs` |
| `sky-save` | `sky-loadorder`, `sky-papyrus`, `sky-runtime` |
| `sky-optimise` | `sky-bsa`, `sky-dds`, `sky-vfs` |
| `sky-launcher` | `sky-esp`, `sky-loadorder`, `sky-vfs` |
| `sky-ctl` | — |
| `sky-game` | all of the above except `sky-bsa`, `sky-tri`, `sky-pex` and `sky-optimise` |

The renderer does not know about records, and the runtime does not know about
the renderer. `sky-game` is the only place they meet.

## Crates

### Data layer

| Crate | Role |
|---|---|
| `sky-esp` | Plugin (ESM/ESP/ESL) parser: header, groups, records, subrecords, compressed records |
| `sky-bsa` | BSA v104/v105 archive reader (zlib + LZ4) |
| `sky-loadorder` | `plugins.txt`, master resolution, FormID → global id mapping without limits |
| `sky-vfs` | Virtual filesystem: loose files over archives, archive priority by load order |

### Asset formats

| Crate | Role |
|---|---|
| `sky-nif` | NIF mesh parser (SSE 20.2.0.7 / BS 100): scene graph, BSTriShape packed vertices, skinning, shader properties, Havok collision and constraint blocks (`bhk*`) |
| `sky-hkx` | Havok packfile reader (SSE 64-bit `hk_2010.2.0-r1`): skeletons, spline-compressed and interleaved animations, behavior projects and graphs, and a per-actor graph runtime |
| `sky-tri` | FaceGen `.tri` morph files (FRTRI003) |
| `sky-dds` | DDS texture reader (BC1–BC7, DX10, cubemaps, volumes), optional RGBA8 decode |
| `sky-pex` | Papyrus PEX (compiled script) reader, writer (byte-exact round trip) and disassembler |
| `sky-records` | Zero-copy typed record views with byte-exact round trip; localized string tables |

### World and simulation

| Crate | Role |
|---|---|
| `sky-world` | Whole-load-order record index (parallel, override-aware), shared by the worlds opened over the same files while one holds it; interior and exterior cell assembly; NPC appearance and base stats |
| `sky-conditions` | `CTDA` condition evaluator over a query trait (OR binds tighter than AND) |
| `sky-papyrus` | Papyrus VM: lazy script linking, all 36 opcodes, states, events, natives, latent waits, a green-thread scheduler with a per-frame budget, snapshots |
| `sky-runtime` | Game state over the record index (references, quests, aliases, globals, factions, actors, actor values), script attachment, new-game startup, the Papyrus natives |
| `sky-physics` | Collision world on rapier3d: NIF Havok shapes and terrain built on workers, the character controller, clutter, joints, triggers |
| `sky-ai` | NPC AI: navmesh paths, package selection, procedures, furniture, locomotion |

### Presentation and persistence

| Crate | Role |
|---|---|
| `sky-render` | wgpu renderer: materials, compressed texture upload, background asset streaming, GPU skinning, sky, water, distant LOD |
| `sky-audio` | WAV/xWMA/FUZ decoding, a mixer with 3D attenuation and categories, device or null output |
| `sky-ui` | The vanilla Scaleform menus, played with Ruffle |
| `sky-save` | The versioned save file format |

### Applications

| Crate | Role |
|---|---|
| `sky-game` | Glue between all of the above: the running game (`Session`: the frame order, the script host, live AI, combat, doors, saves), and `skyforge-viewer`, which keeps the window, the GPU and drawing |
| `sky-optimise` | Offline texture recompression. Builds `skyforge-optimise` |
| `sky-launcher` | Instances, profiles, mods layered over Data, conflicts, MO2 import. Builds `skyforge-launcher` |
| `sky-ctl` | The command line over the viewer's console socket. Builds `skyforge-ctl` |

## The running game

`sky_game::session::Session` is the game without the window or the GPU. It
owns the frame order and every game-state system: the runtime and its
scripts, the world, physics, live AI, audio, the menus, travel, doors, the
sky and weather state, and saves. `Session::step(dt, &Input, &mut dyn
SceneSink, &mut dyn RenderSink)` runs one frame and returns a `FrameView`
(camera, lighting, fade, prompt) for the caller to draw. The viewer binary
keeps the window, the `Scene`, the GPU and drawing, and lends the scene to
the session each frame; a test lends a `RecordingScene` and drives the same
step (`crates/game/tests/it/session.rs`). A session exists once a world, a VFS
and a script host are ready; until then the viewer only waits for the setup
worker.

A new `Session` field has to say how long it lives. What belongs to the one
game being played goes into `GameInPlay` (`session/in_play.rs`), which a load
replaces whole. Any other field is named, under the group that says who
clears it or why it stays, in the destructure of
`Session::forget_game_in_play`, without which the crate does not compile.

## Rules every system follows

**The frame never waits on IO.** Meshes, textures, cells, collision shapes,
animations, sounds and save files are read and decoded on worker threads. The
main thread only takes finished results, within a time budget. Things appear
when they are ready.

**GPU budget.** Streamed meshes and textures stay resident up to 2 GiB;
past it the least recently used that nothing draws are dropped. A texture
that comes back is bound again in every material that uses it, whoever asked
for it: a model drawn later finds it resident and asks for nothing.

**Per-frame budgets.** Systems that could run long are capped each frame:

| System | Budget |
|---|---|
| Papyrus VM | 1.2 ms (`fUpdateBudgetMS`) |
| Cell script work | 1 ms |
| Inserting finished collision shapes | 1 ms |
| Physics after-step (settling, waking) | 1.5 ms |
| Starting AI actors | 2 ms |

**The runtime owns game state.** Where a reference is, whether it is enabled,
whether a door is open and what an actor's health is all live in
`sky-runtime`. The renderer, physics and AI follow it. That is also why a save
is a snapshot of the runtime and the VM.

**Parsers treat input as hostile.** Mods are untrusted files. Parsers check
every length against the bytes left, return errors, and never panic. Most have
tests that mutate valid files.

**Zero-copy where practical.** Archives and plugins are memory-mapped, and
record views borrow `&[u8]` from the map.

**Default rendering matches the original.** Shading is in gamma space like
the original. Anything that looks different is opt-in (`--linear-lighting`).

**Unverified choices are written down.** Where the public documentation
leaves a behaviour open, the code picks one and lists it in the crate or
module docs, often as `TODO(unverified)`.
