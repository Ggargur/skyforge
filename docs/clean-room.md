# Source policy

Skyforge is an independent reimplementation: its code is its own, and none of it
is copied or translated from Bethesda's. What others have published about how the
engine works may be used as a source of facts.

Until 29 December 2026 the policy was stricter, a clean room: published
reverse-engineering was forbidden too, with one exception for the animation
files. Module docs and pull requests from before then may still say so. The file
keeps its old name because many of them link to it.

## The rule

**Facts may come from published research. Code is never copied or translated.**

Not allowed as a source, for code, comments, constants or documentation:

- your own disassembly, decompilation or memory dump of `SkyrimSE.exe` or any
  other native game binary (`.exe`, `.dll`);
- a listing of the game's native code that someone else published: disassembly,
  decompiler output, or code that transcribes it;
- leaked source code or internal documents.

Do not contribute code written from such a listing, even in your own words.

## Allowed sources

| Source | Examples |
|---|---|
| Public format documentation | UESP, the xEdit record definitions, nif.xml / nifxml, the Creation Kit wiki |
| The data files themselves | Inspecting plugins, archives, meshes and animations you own |
| Bethesda's shipped script sources | The `.psc` files, to learn what a script expects of a native |
| Open-source mods and their docs | SkyUI's ActionScript, the xLODGen and DynDOLOD docs |
| The code inside the interface movies | The ActionScript of the game's `.swf` files, read under the conditions below |
| Published reverse-engineering | CommonLibSSE, SKSE's headers, address libraries, HKX2Library, the source of open SKSE plugins, notes on UESP and forums, under the conditions below |
| Public specifications | The SWF spec, WAV and xWMA formats |
| Observing the game | Playing it and measuring what it does |
| Open-source tools as a reference | NifSkope's preview shaders, FFmpeg's decoders (mind their licences) |

Say which source you used. Parsers cite their format source in the module
docs, and pull requests state their sources.

## Published reverse-engineering

Modders have worked out and published much of what the public format
documentation leaves out. It may be used, with these conditions:

- **Take facts, not code.** Facts are names, enum values, flags, offsets, class
  layouts, constants, formulas, and the order in which things happen. Describe
  them in your own words and write your own code. Do not copy or translate the
  project's code, whatever its licence. Some projects rewrite functions of the
  engine in their own source: you may learn a formula or an order from one, but
  do not follow its structure.
- **It must be published openly by the people who did the work.** Read their
  description or their own source. If what they published is a listing of the
  game's native code, the rule above applies: leave it alone.
- **Say so.** The module docs and the pull request name the project or page, with
  a link, and the version or commit when it has one. An excerpt from a web search
  is not a source: open the page.
- **Mind the version.** Many offsets and some values differ between Skyrim LE, SE,
  AE and VR. Note which one the source describes.
- **Check it where you can**, against the game's data or the running game. A
  published claim can be wrong, and a name does not prove what a value means.
  If a claim rests on such a source alone, say so where you use it. What is only
  inferred from a name stays `TODO(unverified)`.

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
they were generated from Skyrim's classes, dumped by an SKSE plugin.

The conditions for published reverse-engineering apply, and one more: each layout
is checked against the game's own files, and the module docs say how. Unless the
game's files, the running game or a source that explains it show what a value
means, mark the meaning as `TODO(unverified)`.

## When the sources run out

The allowed sources still leave behaviours open. When they do:

1. Pick the behaviour that best fits the data and what the game visibly does.
2. Write it down as unverified, in the crate or module docs or as a
   `TODO(unverified)`.
3. If it matters, open an issue to check it against the running game.

Never fill a gap by looking at the executable yourself.

## Game data

No game data is in the repository: no plugins, archives, meshes, textures,
sounds, scripts, or pieces of them. Tests build synthetic fixtures in code.
See [Testing](testing.md).

Skyforge needs a legally owned copy of Skyrim Special Edition to run.

## Licence

Skyforge is GPL-3.0-or-later. Dependencies must be compatible with that.
