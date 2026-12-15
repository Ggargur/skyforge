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
cargo test -p sky-nif --release --test real_data -- --ignored --nocapture
```

Run them in release mode; some walk every file in the game. The `sky-game`
ones that measure time want `--test-threads 1`.

Running the whole workspace's ignored tests at once uses a lot of memory. Run
one crate at a time.

## Real-data tests by area

| Area | Command (after `cargo test --release`, before `-- --ignored --nocapture`) |
|---|---|
| Plugins, archives, VFS | `-p sky-esp --test real_data`, `-p sky-bsa --test real_data`, `-p sky-vfs --test real_data`, `-p sky-loadorder --test real_data` |
| Meshes, textures | `-p sky-nif --test real_data`, `-p sky-dds --test vanilla` |
| Records | `-p sky-records` (several test files) |
| World assembly | `-p sky-world` (several test files) |
| Renderer | `-p sky-render --test headless`, `-p sky-render --test real_data`; `-p sky-render --test materials_gpu` (a GPU, no game data) |
| Cells, sky, water, LOD | `-p sky-game --test cells`, `--test exteriors`, `--test water`, `--test lod_real`, `--test placement_real`, `--test models_real`, `--test textures_real`, `--test materials_real` |
| Actors | `-p sky-game --test actors_real`, `--test faces_real`, `--test animation_real` |
| Animation files | `-p sky-hkx --test real_data`, `--test behavior_real` |
| Physics | `-p sky-game --test physics_real` |
| Scripts | `-p sky-pex --test real_data`, `-p sky-papyrus --test real_data`, `-p sky-runtime --test real_data`, `-p sky-game --test scripts_real` |
| Doors | `-p sky-game --test doors_real` |
| AI | `-p sky-game --test ai_real`, `--test live_real`, `--test mare_real`; `-p sky-records --test idle_data` |
| Combat | `-p sky-game --test combat_real` |
| Audio | `-p sky-audio --test real_data`, `-p sky-game --test audio_real` |
| Saves | `-p sky-save --test real_data` |
| UI | `-p sky-ui --test real_data` |
| Optimiser | `-p sky-optimise --test real_data` |

`crates/game/tests/session.rs` steps a whole `Session` over a synthetic cell
with a `RecordingScene` and the audio fake: input keys, a quicksave and
quickload, the player's death and the reload.

`crates/game/tests/scripted.rs` drives that session with a scripted input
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

## Conventions

- **Test first.** Write a failing test, then the minimum code, then refactor.
- **Hostile input.** A parser gets tests with truncated and mutated files. It
  must return an error, not panic and not allocate without bound.
- **Round trips.** Where a format has a writer, reading then writing must give
  the same bytes.
- **Real-data tests assert, not just print.** Counts such as "every vanilla
  NIF parses" are assertions.

## CI

`.github/workflows/ci.yml` runs format, clippy and the synthetic tests on
Ubuntu and Windows for every pull request and every push to `main`.
