<!-- Link the issue: "Closes #123" or "Addresses #123". -->

## What changed

<!-- What the change does, per crate if it spans several. -->

## Sources

<!-- Which public sources the behaviour or format comes from (UESP, xEdit,
nifxml, CK wiki, the data files, observing the game...). Name each interface
movie whose code you read and each layout taken from HKX2Library. List anything
you had to guess as unverified. -->

## Tests

<!-- New tests, and which real-data tests you ran. -->

## Performance

<!-- Numbers and hardware if the change could affect frame time, load time or
memory. Otherwise delete this section. -->

## Not in this pull request

<!-- What is left, with the follow-up issue. -->

## Checklist

- [ ] No code, constants or notes derived from disassembling or decompiling the game's executable or its other native binaries (one exception: `.hkx` layouts from HKX2Library); any interface movie whose code was read and any layout taken from HKX2Library are named under the sources ([clean-room policy](https://github.com/Ggargur/skyforge/blob/main/docs/clean-room.md))
- [ ] No game data added to the repository
- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo test --locked --workspace`
- [ ] Docs updated if behaviour, flags or status changed
