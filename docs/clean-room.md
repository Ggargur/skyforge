# Clean-room policy

Skyforge is a reimplementation, not a decompilation. This is what keeps the
project legal, and it is the project's one hard rule. It has a single exception,
for the layout of the animation files, described below.

## The rule

**Nothing in this repository may come from Bethesda's executable.**

Not allowed as a source, for code, comments, constants or documentation:

- disassembly or decompilation of `SkyrimSE.exe` or any other native game binary
  (`.exe`, `.dll`);
- code or notes derived from someone else's disassembly, such as address
  libraries and reverse-engineered class layouts of the engine (one exception:
  [the animation files](#the-animation-files));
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
| The code inside the interface movies | The ActionScript of the game's `.swf` files, read under the conditions below |
| HKX2Library | The layout of the `.hkx` files, under the conditions below |
| Public specifications | The SWF spec, WAV and xWMA formats |
| Observing the game | Playing it and measuring what it does |
| Open-source tools as a reference | NifSkope's preview shaders, FFmpeg's decoders (mind their licences) |

Say which source you used. Parsers cite their format source in the module
docs, and pull requests state their sources.

## The interface movies

The menus are Flash movies in the game's data. Skyforge plays those same files,
so it has to be what they expect: the functions they call, the ones they wait
for, and the order and meaning of what passes between them. Public sources
cover only part of that. The maintainer therefore allows reading the compiled
ActionScript of the `.swf` files, with these conditions:

- Read it to learn how a movie behaves and what it expects of the engine, and
  describe that in your own words and your own code. Do not copy or translate
  its code, and do not commit a listing of it, whole or in part. The names and
  arguments the engine has to use (functions, members, callbacks) are not a
  listing; statements and function bodies are.
- Read the movies in your own copy of the game, not a decompilation that someone
  else published.
- Say so. The module docs and the pull request name the movie that was read.
- It covers the game's `.swf` files only: not the executable, not any other
  native binary. It decides nothing about other compiled files, such as `.pex`
  scripts.

## The animation files

Skeletons, animations and behavior graphs are Havok packfiles (`.hkx`), and a
packfile is the memory layout of Havok's classes written to disk, so describing
the file is describing the classes. The member lists `sky-hkx` uses come from
[HKX2Library](https://github.com/ret2end/HKX2Library) (MIT). Its README says
they were generated from Skyrim's classes, dumped by an SKSE plugin. The
maintainer allows this one source, with these conditions:

- It is for the `.hkx` file format only: the container (header, sections,
  fixups) and the class and member names, types, offsets and enum values that
  are needed to read the files. It is no source for what
  the engine does with them, nor for any other class of the engine.
- Each layout taken from it is checked against the game's own files, and the
  module docs say how. A name does not prove what a value means: unless the
  game's files or the running game show it, mark the meaning as
  `TODO(unverified)`.
- Beyond those names and numbers, nothing of its code is copied, translated or
  linked.
- Say so, in the module docs and in the pull request.

CommonLibSSE, address libraries and any other source of the engine's class
layouts stay forbidden, for `.hkx` files too. Published notes on the data inside
a file, such as how an animation is compressed, are format documentation like
any other, as long as they do not come from the executable.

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
