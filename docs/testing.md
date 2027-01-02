# Testing

## Two kinds of tests

| | Synthetic | Real data |
|---|---|---|
| Input | Binary fixtures built in code | Your installed game |
| Runs in CI | Yes | No |
| Marked | — | `#[ignore]` |
| Needs | Nothing | `SKYRIM_DATA`, and often a GPU |

**No copyrighted data is in the repository.** Unit tests build their plugins,
archives, meshes and scripts in code. Never commit a game file or a piece of
one.

## Running

```sh
# What CI runs:
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Real-data tests read the `SKYRIM_DATA` environment variable, the path to the
game's `Data` directory:

```sh
export SKYRIM_DATA="<Skyrim>/Data"
cargo test -p sky-nif --test real_data -- --ignored --nocapture
```

They need no `--release`: the dev profile is optimised (see
[Builds](#builds)), and a release build would compile the whole engine a
second time. Add it only for timings you want to quote, with
`--test-threads 1`.

Running the whole workspace's ignored tests at once uses a lot of memory. Run
one crate at a time.

## Where tests go

A crate's integration tests are one binary, `tests/it`. Each binary links the
whole engine again, so one per file made most of a test run's time and
hundreds of gigabytes of writes.

- A new test file goes in `crates/<crate>/tests/it/`, with a `mod` line in the
  `main.rs` there (a crate with no `tests/it` yet needs both). A test
  (`crates/game/tests/it/test_layout.rs`) fails if a file is missing from it,
  or if a crate grows a second binary.
- To run one file's tests, filter by its module:
  `cargo test -p sky-game --test it live::`. Without the `::` the word matches
  anywhere in a test's path.
- The tests of a crate share a process and run in parallel. Write to a
  `tempfile::tempdir()`, or to a name no other test uses, and set no
  environment variable or other process-wide state.

A real-data test that needs more than the game (`SKYFORGE_UI_MODS`,
`SKY_VIEWS`) says so and returns without it.

## Builds

The dev profile (`Cargo.toml`) serves the synthetic tests, the real-data tests
and quick runs of the viewer: our crates at `opt-level` 1, except for 13 of the
engine's crates, listed there with the reason, which are fully optimised like the
dependencies; and debug information cut to files and lines. Overflow checks and
debug assertions stay on in all of our crates. For a debugger's view of
variables, build once with `CARGO_PROFILE_DEV_DEBUG=full`.
`CARGO_PROFILE_DEV_OPT_LEVEL=0` does not reach the 13 crates. To step through one
of them, name it: `--config 'profile.dev.package.sky-nif.opt-level=0'`.

wgpu takes its validation and debug flags from the dependencies' debug
assertions, which are off: for the Vulkan validation layers in the viewer, or a
test that makes its device with `Gpu::headless()`, set
`WGPU_VALIDATION=1 WGPU_DEBUG=1`. The GPU tests of `sky-game` use
`wgpu::Instance::default()`, which does not read the environment.

## Real-data tests by area

| Area | Command (after `cargo test`, before `-- --ignored --nocapture`) |
|---|---|
| Plugins, archives, VFS | `-p sky-esp --test real_data`, `-p sky-bsa --test real_data`, `-p sky-vfs --test it real_data::`, `-p sky-loadorder --test it real_data::` |
| Meshes, textures | `-p sky-nif --test real_data`, `-p sky-dds --test vanilla` |
| Records | `-p sky-records --test it` |
| World assembly | `-p sky-world --test it` |
| Renderer | `-p sky-render --test it headless::`, `-p sky-render --test it real_data::`; `-p sky-render --test it materials_gpu::` (a GPU, no game data) |
| Cells, sky, water, LOD | `-p sky-game --test it cells::`, `--test it exteriors::`, `--test it water::`, `--test it lod_real::`, `--test it placement_real::`, `--test it models_real::`, `--test it textures_real::`, `--test it materials_real::` |
| Actors | `-p sky-game --test it actors_real::`, `--test it faces_real::`, `--test it animation_real::` |
| Animation files | `-p sky-hkx --test it real_data::`, `--test it behavior_real::`, `--test it spline_real::`, `--lib layout_tests::` |
| Physics | `-p sky-game --test it physics_real::` |
| Scripts | `-p sky-pex --test it real_data::`, `-p sky-papyrus --test it real_data::`, `-p sky-runtime --test it real_data::`, `-p sky-game --test it scripts_real::` |
| Doors | `-p sky-game --test it doors_real::` |
| AI | `-p sky-game --test it ai_real::`, `--test it live_real::`, `--test it mare_real::`; `-p sky-records --test it idle_data::` |
| Combat | `-p sky-game --test it combat_real::` |
| Audio | `-p sky-audio --test it real_data::`, `-p sky-game --test it audio_real::` |
| Saves | `-p sky-save --test it real_data::` |
| UI | `-p sky-ui --test it real_data::` |
| Optimiser | `-p sky-optimise --test it real_data::` |

`crates/game/tests/it/session.rs` steps a whole `Session` over a synthetic cell
with a `RecordingScene` and the audio fake: input keys, a quicksave and
quickload, the player's death and the reload.

A test over the game's data starts with `common::real::start`, which takes a
`Place` (`Cell`, `Grid` or `Spot`) and a closure over the `SessionConfig`,
and returns the running game with the player standing (`None` without
`SKYRIM_DATA`). The closure is the only way to vary a start. The player is
then driven as the viewer drives it, by `Headless`'s acts: `wait`, `tap`,
`hold`, `face`, `walk_to` (a straight line), `quicksave`, `quickload` and
`feet`. A test about the first frames of a place builds its own `Session`.

```rust
let Some(mut r) = start(Place::Cell("RiftenRaggedFlagon"), |c| c.ui.on = true)
else {
    return;
};
r.hold(KeyCode::KeyS, 30);
r.quicksave();
r.quickload();
```

The audio fake (`sky_game::audio::fake`) ends no voice on its own. A test
that waits for spoken lines takes `FakeAudio::timed`: each line then lasts
its voice file's length, counted in the frames' time, and a line with no
readable file lasts by its text. Without it a voiced line ends only when the
60 s give-up runs out.

`crates/game/tests/it/scripted.rs` drives that session with a scripted input
built from flag values (`sky_game::scripted::Script`): the same frame
numbers as the `--quicksave-at`, `--act`, `--give` and `--door-at` flags, by
the session's own frame clock. The viewer plays the flags the same way: the
scripted input returns what a player would have pressed at each frame, and
asks the session for what no key does (gifts, a menu opened on a reference)
with its setup calls. The session itself knows no test flag.

Tests that render save pictures. Look at them: a render test passing does not
mean the picture is right.

## Viewer smoke runs

After a change that touches the frame loop, run the viewer for a fixed number
of frames and read the exit summary:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunBanneredMare --max-frames 600
skyforge-viewer --data "$SKYRIM_DATA" --worldspace Tamriel --at 4 -3 --max-frames 600
```

Pull requests that could change frame cost report these numbers.

## Console

`Session::console(line)` runs one line of the console and returns its answer.
The game's console window gives it what a player types; a program reaches it
by the socket below.
Names and arguments are the original's (UESP "Skyrim:Console"; CK wiki "Category:Console Commands"),
`state`, `near`, `frames`, `report`, `slowdisk`, `lookat`, `ai`, `cam`, `strike` and `killmove` are ours. Forms are hex ids through the load order (leading zeros
optional) or editor ids; a reference is `player.command`,
`<id>.command`, or the one `prid` picked (forgotten on load). `help` lists
the commands.

| Command | Does |
|---|---|
| `help`, `state` | the commands; frame, place, feet, facing, health, magicka, stamina, hands, what the crosshair is on, menu, combat, weather, time, the free camera while it is out, and the shot filming a killmove |
| `near [radius] [kind]` | ours: the references of the loaded cells within `radius` (1000) of the player's feet, nearest first: id, editor id (else the base's), the base's record type (`npc`, `cont`, `door`, ... is the `kind` asked for), distance, on or off (disabled, or gone by its critical stage), 3D loaded or not. 20 lines and how many more (the game's window shows 8 at a time: PageUp) |
| `frames [n]` | ours: the frame rate over the last `n` frames (at most 300, the default) and the median and worst milliseconds of each part (docs/getting-started.md, "Where a frame goes"), in any build. Frames drawn under the console, where the world stands still, are not counted. Seven lines, which fit the console's window |
| `frames parts [on\|off]` | ours: for hitches. `on` starts anew; while on, each frame keeps what was taken in (cells, their references and collision, distant land, a base save and each step of the scene's update) and a frame over twice the median is logged, as is each script's native call of 3 ms or more (`slow native Keyword.SendStoryEvent ...`: a native runs to its end whatever the VM's budget). `frames parts` says the frames since, those over 25 ms and 50 ms, and the three worst with what they did. Off, it costs a test of a flag |
| `report [words]` | ours: writes a [playtest report](#playtest-reports) with the words and answers with its name |
| `tgm` | the original's god mode (UESP "Skyrim:Console"), the player's: blows, falls, drowning and harmful effects take no health, magicka or stamina from him, casting and stamina acts cost nothing and need nothing left, he is never over-encumbered, arrows are not used up and the voice needs no recovery. A script's `DamageActorValue` on health and `kill` still work; an enchantment's charge is still spent and a lasting drain (a disease's, a vampire's in the sun) still lowers its value while it is on him. Again to end it; a load ends it |
| `tcl` | the original's (UESP "Skyrim:Console"; CK wiki "ToggleCollision"), the player's only: through walls and floors, no gravity, the movement keys going where he looks, at the speeds he walks and runs. He stays in the world: seen, and in triggers. Again to end it: he stands and falls from where he is (inside a wall or under the ground he may stick or fall for good: `tcl` again). Not saved; a load ends it |
| `slowdisk <seconds>` | ours: each load of an exterior cell from now on waits a random time up to that (to 60; 0 ends it) on its loader thread, as on a slow disk. Kept over loads; interiors are not held back. A worldspace left behind waits for its loads under way, so the game may halt that long then |
| `prid <ref>` | picks the reference |
| `getstage`, `sqs`, `sqv <quest>` | stage; stages done; the quest scripts' variables |
| `getpos <x\|y\|z>`, `getav <name>`, `showinventory` | about the reference |
| `additem <item> <count>`, `equipitem <item>`, `addspell <spell>` | as a script's `AddItem`; as `--equip` (an NPC's drawn look does not follow, as with a script's `EquipItem`); as `AddSpell` |
| `setstage <quest> <stage>` | as `SetStage` |
| `stagger` (ours) | the actor reels, as from a power attack; `player.stagger` too |
| `setav <name> <value>`, `kill`, `resurrect`, `unlock` | the actor value's base; as `Kill` with no killer; as `Resurrect` (refused once the player's death is under way); unlocks |
| `coc <cell>`, `player.moveto <ref> [x y z]` | one trip, as a load door's; refused while fast travel could not start. `coc` arrives at the `COCMarkerHeading`, else the newest `XMarkerHeading` or `XMarker` (CK wiki "CenterOnCell") |
| `tfc [1]` | the original's free camera (UESP "Skyrim:Console"), and back: the movement keys and the mouse fly it (no menu up), the player stands, and his other keys still act; `1` also stops the world. Only the picture moves: aim, ears, scripts' sight and the loaded cells stay the player's, whose body is drawn. A load or going to another space puts it back |
| `cam [<x> <y> <z> <yaw> <pitch>]`, `cam <ref> face` | ours: the free camera to a place (angles as `player.setangle`'s), or level before an actor's face at its standing eye height (a seated or lying one's is lower; the dead are refused). Answers where it is and whether the scene's models are in (`not drawn yet` until a frame), as `state` does: wait for `models in`, then `look` |
| `fw <weather> [1]` | as `ForceActive`; `1` keeps the place from replacing it |
| `ai <ref>` | ours: of an actor, one thing a line: alive, dead or off and where; package, procedure and activity; the move, its goal and path; furniture held and in use; combat target and order; scene and phase; hands; the graph's states and clips with weights; what an idle has it hold. One the AI does not run (its cell is not loaded) says so; the player is `state`'s |
| `strike <ref> <weapon or spell>`, `<attacker>.strike ...` | ours: a killing blow from the player or the attacker. The target is brought to the brink of death, then the weapon's blow (its damage by the attacker's skill, perks, armour and difficulty; a bow or crossbow throws as a shot) or the hostile spell (of a concentration spell, one second of it) lands through the fight's code, so crime, events, the push and the ragdoll are the fight's. Reach, aim, block and stamina are passed over; the weapon's enchantment is what the weapon carries. An essential one goes down; one that lives through it has its health back |
| `killmove <victim> [pa_event] [camera path]`, `<attacker>.killmove ...` | ours: the player's or the attacker's killmove on the victim starts, whatever their healths, the foes near and the way they face (the attacker turns to the victim, who is put where the pair wants it). Without an event the idle tree picks as for a killing blow of the attacker's weapons (weapon out). A camera path (a `CPTH` editor id, such as `KillCamSlowFrontSideFarA`) films a pair the player is in, its conditions unasked. Refused for the dead, those who cannot die, the player in god mode or on furniture and a pair the attacker's graph does not play |
| `set <global> to <value>` | `gamehour`, `timescale` (0 freezes the hour) and `gamedayspassed` set the clock; a load goes back to the launch's `timescale`. Days set forward move the game-time clock too (cell resets, vendors, update registrations; no actor is moved to where its day would have it); days set back, and `gamehour`, move the date and hour only. Any other global is kept in the save |
| `player.setangle <x\|z> <degrees>` | `z` the compass heading, `x` the pitch, below zero up; answers the angle he has after the limit |
| `lookat <ref>` | ours: the player turns so the crosshair's line passes through the middle of the reference's bounds, as far as the pitch allows; refused where it is not. What stands in between stays: `state`'s `crosshair` line says what is met, a frame later |
| `<ref>.activate [activator]` | the player, if no activator: from the next frame as the activate key (a door's trip, picking up, a chair, a lock), reach aside, dropped if he dies, a menu (the console aside) stops the world or a trip begins before it. The original's second argument (RunOnActivateBlock) is refused: `OnActivate` always runs. Another actor: the default processing and `OnActivate`; nobody moves and nothing is taken |

A known command not done (`tim`, `tai`, ...) answers "not done yet".
A test runs a line with `Headless::console`, which fails on a refused or
unknown one; `Session::console` alone would change nothing in silence.
The replies' wording is ours (TODO(unverified): the original's).

### The console socket

`--console-socket <path>` lets a program drive the running game, one somebody
is playing or one with no player. Whoever reaches the socket has that game
and its saves, so it is off without the flag, is a Unix socket and no network
port, and its folder must be its owner's alone (the file is made `0600`, and
removed when the game ends).

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunBanneredMare \
  --console-socket "$XDG_RUNTIME_DIR/skyforge.sock"
# in another shell; any tool that talks to a Unix socket does
nc -U "$XDG_RUNTIME_DIR/skyforge.sock"
```

A request is a line, and its answer a line: `ok <text>` or `err <text>`, a
newline in the text written `\n` and a backslash `\\`. A console command that
is refused (unknown, a bad argument, not done yet) answers `err` with the
console's words.

| Request | Does |
|---|---|
| `ready` | `ok` while the player stands, with no load or trip under way: wait for it after a start, a quickload or `coc` |
| `console <line>` | the console line, between two frames |
| `keys <frames> <key>...` | holds the keys (1 to 3600 frames): letters, digits, `space`, `tab`, `esc`, `enter`, `shift`, `ctrl`, `alt`, the arrows, `f1`, `f5`, `f9`, and the mouse buttons `lmb` and `rmb`. Answers once they are up |
| `wait <frames>` | answers after that many frames of the game (1 to 3600), with no key held |
| `turn <dx> <dy>` | a mouse motion, in counts: how far it turns the eye is the player's sensitivity |
| `cursor <x> <y>` | the mouse's cursor at that pixel of the window: a `lmb` or `rmb` hold then clicks there in a menu |
| `look <path>` | the next presented frame, as a PNG at a full path where no file is. A hidden window presents none, and the request gives up |
| `stop` | ends the game, as closing the window does (no save of its own) |

`--console-socket` with no path puts it at `$XDG_RUNTIME_DIR/skyforge.sock`.

`skyforge-ctl` (`crates/ctl`, built by `cargo build -p sky-ctl`) speaks the
protocol, so no other tool is needed. It builds without the renderer and
holds no state: `--help`, of each command too, shows how it is written.

```sh
skyforge-ctl start --data "$SKYRIM_DATA" --cell WhiterunBanneredMare
skyforge-ctl look before.png
skyforge-ctl keys 60 w
skyforge-ctl look after.png
skyforge-ctl compare before.png after.png difference.png
skyforge-ctl stop
```

`start` takes the viewer's flags, returns once `ready` answers and leaves the
game running, its output in `<socket>.log`. It runs the `skyforge-viewer`
beside itself (else in `$PATH`, or `--viewer`): build both. A bug's steps are
kept as a file of requests, one a line, and played with `skyforge-ctl run
steps.txt` (`#` starts a remark, `ready` there and on the command line waits
up to 120 s, `state` is `console state`). What a script can rely on: stdout
holds answers only, and the exit code is 0 only if every request was answered
`ok`; `run` stops at the first that was not and names its line. `compare`
needs no game and exits 0 whether or not the pictures differ.

The keys named are physical ones, pressed as the player's are: what they do
follows the bindings, and they reach whatever has the input, a menu too
(`tilde` opens the console, where letters, digits and `space` type as on a US
layout). `lmb` and `rmb`
go the window's own way, so in a menu they click where its cursor is
(`cursor`). A hold counts on under a loading screen,
while the game has let its keys go: after a door, wait for `ready` and hold
again. A request is at most 4160 bytes. A game
killed by a signal leaves the socket's file, and the next run replaces it.

## Playtest reports

The viewer records play (`sky_game::recorder`, issue #657) unless
`--no-record`: each frame's `Input`, time step and view, a line for what
happened, and a base save about every two minutes, held in memory (at most
64 MiB). Kept are the last base at least three minutes old and everything
after it. A load, a new game and the main menu begin again. F10 or the
console's `report` writes a folder in `reports`, beside the saves' folder:

| File | Holds |
|---|---|
| `base.skysave` | the save the input starts from; absent if none could be taken |
| `start.txt` | what that save leaves out: view, walk and sneak toggles, cursor, `tgm`, `tcl` and `tfc` when on, the keys and buttons the game held |
| `input.txt` | a line a frame: time step, `h` hidden or `w` waiting for a load, the view after it, what was done (`recorder::decode`), and `L` with each console line run from outside the keys (the socket, a test) |
| `trace.txt` | by seconds before the report: place a second, cell, menus, stages set, activations, blows, messages, saves, console lines, and the slowest frames with their parts |
| `options.txt` | the viewer's flags (of a path the file's name only), version, settings, plugins |
| `words.txt`, `picture.png` | the player's words; the screen at that moment |

`skyforge-ctl report <folder>` prints it: words, place, the last minute by the
second, the slowest frames, stages and activations. It needs no game.

A load after a death sets the play up to it apart: a report made later also
has it, in a folder `death` with the same files, which `replay` plays like any
report. Only the last death's is kept.

A base save is the snapshot any save takes, so it holds its frame: 30 to
110 ms measured (the whole cost of the recorder; a frame without one takes
microseconds). So after the first, one that is due waits until the player has
done nothing for a second or has just arrived in another cell or worldspace
(a grid cell crossed outside is no arrival). It waits out a fight, and stops
waiting for stillness fifteen minutes after the last. None is taken while a menu, a talk, a load or a trip is under
way, or while saving is forbidden. The first of a run or after a load is taken
as soon as it can be.

### Playing one again

```sh
skyforge-ctl replay reports/2026-01-31_20-15-00 -- --data "$SKYRIM_DATA"
```

starts the viewer with `--replay <folder>` and the flags of `options.txt` that
say what game it was (cell or worldspace, not the data's paths, gifts or
acts; a flag given after `--` takes a recorded one's place, and `--plugins`,
`--ini` or `--instance` are to be given again). The viewer loads
`base.skysave`, puts back the settings of `options.txt` and `start.txt`, and
feeds `input.txt` with its time steps; the player's own keys do nothing until
it is done. Its saves and settings go to a folder of the system's temporary
directory, removed as it ends, and nothing is recorded. The command prints
each console line run, the first place where the eye is more than 64 units or
0.1 rad from the recorded one (our own marks), and `done:`; the game keeps
running (`skyforge-ctl stop`). `--correct` (`--replay-correct`) puts the
player back on the recorded path every time he leaves it. The 30 frames after
a door, trip or load in either run are not compared.

A replay is not exact: dice, loader threads and the frames the load takes
differ, and the world's other actors may be elsewhere. A correction moves the
player where he is: if the replay did not go through a door, it does not put
him in the other cell. What a menu has open is not in the base (none is taken
under one), and the console window's history starts empty.

A test calls the same, so that a bug's report can be its test:
`sky_game::replay::Replay::open(folder, correct)?.run(&mut session, &mut scene)`
answers how many frames it played and where it left the path
(`tests/it/recorder_real.rs`). The session is to be booted in the report's
cell, and with menus on if the input uses them.

## Conventions

- **Test first.** Write a failing test, then the minimum code, then refactor.
- **Hostile input.** A parser gets tests with truncated and mutated files. It
  must return an error, not panic and not allocate without bound.
- **Round trips.** Where a format has a writer, reading then writing must give
  the same bytes.
- **Real-data tests assert, not just print.** Counts such as "every vanilla
  NIF parses" are assertions.
- **A long scan uses the cores.** A run waits for its slowest
  test, so a test that reads every file of a kind, or walks places that
  share nothing it writes to, does them on several threads (`par_blocks` in
  `sky-render`'s tests). Mind the memory: every mapped archive that is read
  counts.
- **No short time by the clock.** A busy machine stretches it, and a false
  failure costs another run of the suite. In order of preference:
  - count the work: actions, lookups, bytes loaded, path triangles;
  - compare a small and a large input in the same test (linear work, not
    quadratic);
  - limit the CPU time of the test's thread (`cpu_time::ThreadTime`), which
    load does not stretch. It does not see a wait, nor work on other threads;
  - for "does not wait for a load", block the load until the test releases
    it, give up after a minute and assert that nobody gave up;
  - for a short wait in every frame, limit the *fastest* of many frames by
    the clock.

  A deadline that only stops a test from hanging on another thread's work is
  not a speed limit; give it a minute or more.

## CI

`.github/workflows/ci.yml` runs format and clippy in one job and the synthetic
tests in another:

- a pull request runs them on Ubuntu;
- every commit of `main` runs them on Ubuntu and Windows, so a break on Windows
  shows after the merge, and is fixed next.

To try a branch on Windows before it is merged, start the workflow by hand:
`gh workflow run CI --ref <branch>`.
