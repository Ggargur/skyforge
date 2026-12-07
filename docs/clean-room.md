# Clean-room policy

Skyforge is a reimplementation, not a decompilation. This is what keeps the
project legal, and it is the one rule with no exceptions.

## The rule

**Nothing in this repository may come from Bethesda's executable.**

Not allowed as a source, for code, comments, constants or documentation:

- disassembly or decompilation of `SkyrimSE.exe` or any other game binary;
- code or notes derived from someone else's disassembly, such as address
  libraries and reverse-engineered class layouts of the engine;
- leaked source code or internal documents.

If you have studied the executable's disassembly for some system, do not
contribute to that system here.

## Allowed sources

| Source | Examples |
|---|---|
| Public format documentation | UESP, the xEdit record definitions, nif.xml / nifxml, the Creation Kit wiki |
| The data files themselves | Inspecting plugins, archives, meshes and animations you own |
| Bethesda's shipped script sources | The `.psc` files, to learn what a script expects of a native |
| Open-source mods and their docs | SkyUI's ActionScript, the xLODGen and DynDOLOD docs |
| Public specifications | The SWF spec, WAV and xWMA formats |
| Observing the game | Playing it and measuring what it does |
| Open-source tools as a reference | NifSkope's preview shaders, FFmpeg's decoders (mind their licences) |

Say which source you used. Parsers cite their format source in the module
docs, and pull requests state their sources.

## When the sources run out

Public documentation leaves many behaviours open. When it does:

1. Pick the behaviour that best fits the data and what the game visibly does.
2. Write it down as unverified, in the crate or module docs or as a
   `TODO(unverified)`.
3. If it matters, open an issue to check it against the running game.

Never fill a gap by looking at the executable.

## Game data

No game data is in the repository: no plugins, archives, meshes, textures,
sounds, scripts, or pieces of them. Tests build synthetic fixtures in code.
See [Testing](testing.md).

Skyforge needs a legally owned copy of Skyrim Special Edition to run.

## Licence

Skyforge is GPL-3.0-or-later. Dependencies must be compatible with that.
