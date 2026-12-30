<!-- Link the issue: "Closes #123" or "Addresses #123". -->

## What changed

<!-- What the change does, per crate if it spans several. -->

## Sources

<!-- Which public sources the behaviour or format comes from (UESP, xEdit,
nifxml, CK wiki, the data files, observing the game...). Name each interface
movie whose code you read, and link each published reverse-engineering source
(CommonLibSSE, HKX2Library, an SKSE plugin...) with its version, the game
version it describes and what you took from it. List anything you had to guess
as unverified. -->

## Tests

<!-- New tests, and which real-data tests you ran. -->

## Performance

<!-- Numbers and hardware if the change could affect frame time, load time or
memory. Otherwise delete this section. -->

## Not in this pull request

<!-- What is left, with the follow-up issue. -->

## Checklist

- [ ] I did not disassemble or decompile the game's native binaries or work from a published listing of their code or from leaked material, and no code is copied or translated from them or from a reverse-engineering project; any interface movie whose code was read and any published reverse-engineering used are named under the sources ([source policy](https://github.com/Ggargur/skyforge/blob/main/docs/clean-room.md))
- [ ] No game data added to the repository
- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo test --locked --workspace`
- [ ] Docs updated if behaviour, flags or status changed
