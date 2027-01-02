# Contributing to Skyforge

Thanks for wanting to help. Read the first section before anything else; the
rest is reference.

## The one hard rule

Skyforge is an independent reimplementation. **Do not disassemble or decompile
the game's native binaries, do not work from a published listing of their code
or from leaked material, and do not copy or translate code from the game or from
a reverse-engineering project.**
Facts that others have published about the engine, such as CommonLibSSE's
layouts and enums, may be used if you name the source. Do not commit game data.

The full policy, with the list of allowed sources, is in
[docs/clean-room.md](docs/clean-room.md). A pull request that breaks it cannot
be merged, however good the code is.

## Setting up

You need Rust (stable, 1.100 or newer), a copy of Skyrim Special Edition, and
on Linux the ALSA headers. [Getting started](docs/getting-started.md) has the
details.

```sh
git clone https://github.com/Ggargur/skyforge
cd skyforge
cargo test --workspace
```

To run the tests that use the real game:

```sh
export SKYRIM_DATA="<Skyrim>/Data"
```

## Finding something to do

- The [roadmap](docs/roadmap.md) shows what is open in each area.
- Issues list concrete follow-ups, usually with the context needed to start.
- Checking an "unverified" behaviour against the running game is valuable and
  needs no knowledge of the code. Search the crate docs for `unverified`.

For anything larger than a fix, open or comment on an issue first so the
approach is agreed before you write it.

## Making a change

1. **Branch** from `main`. One feature or fix per branch.
2. **Write a failing test first**, then the minimum code, then refactor.
3. **Run the checks** CI runs:

   ```sh
   cargo fmt --all --check
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo test --locked --workspace
   ```

4. **Run the real-data tests** of the crates you touched. See
   [Testing](docs/testing.md).
5. **Open a pull request.** The template asks for what changed, your sources,
   how you tested, and what is left.

A pull request is reviewed before it is merged. Review comments that are not
fixed in the pull request go into a follow-up issue.

## Code conventions

- Errors through `thiserror`. No `unwrap()` in library code.
- No `unsafe`, except for memory-mapping files.
- Parsers are zero-copy where practical (`&[u8]` borrowed from the map).
- Parsers treat input as hostile: check every length, return errors, never
  panic, never allocate without a bound.
- The frame never waits on IO. Loading and decoding go on worker threads.
- Default behaviour matches the original game. Enhancements are opt-in flags.
- Where the public docs leave a behaviour open, pick one and record it as
  unverified in the module docs.
- Cite the format source in a parser's module docs.

[Architecture](docs/architecture.md) explains the crates and the rules the
systems share.

## Performance claims

If a change could affect frame time, load time or memory, measure it and put
the numbers in the pull request, with the hardware. The viewer's `--max-frames`
flag and its exit summary exist for this.

## Reporting bugs

Use the bug report form. The most useful reports include:

- the exact viewer command;
- where you were (cell or worldspace, and coordinates if you have them);
- your load order, if you use mods;
- a screenshot for anything visual;
- the Papyrus log (`--papyrus-log`) for script problems.

## Licence

By contributing you agree that your contribution is licensed under
GPL-3.0-or-later, like the rest of the project.
