# Glossary

Domain terms used across the code and the docs. When a name in the code
and a term here disagree, one of them is wrong.

**Session**: the running game, without the window or the GPU. It owns the
frame order and every game-state system: the runtime and its scripts, the
world, physics, live AI, audio, the menus, travel, doors and saves. It
exists from the moment a world, a VFS and a script host are ready (new game
or loaded save). Systems that arrive later or that a flag turns off stay
optional inside it. The viewer binary keeps the window, the GPU, the
`Scene` and drawing. It lends the `Scene` to the Session each frame as a
`SceneSink`. Tests drive the same Session step the viewer does.
_Avoid_: App, game loop, engine.

**Game in play**: what the Session holds of the one game being played and no
other: what was asked for and is not yet done, what is open or under way (a
conversation, a menu, the seat), and what this game has gathered for its
menus. A load replaces it whole (`GameInPlay`, the Session's `play`), except
that the conversation, the open menus and the seat are still fields of the
Session, which the load clears one by one. The runtime's own state of the game
is not part of it. _Avoid_: game state (the runtime owns that), playthrough
(it goes on across the loads of its saves), session state (the Session
outlives it).

**Player turn**: what combat does with the player's acts in one frame. It
takes the acts (attack, bow, dual wield, cast), resolves the blows,
knockback, the death steps and the law events, and returns an outcome
(blows landed, deaths, kill pushes, effects, crimes, requests such as
"arrest dialogue" or "reload after death"). The caller applies the outcome
to the scene, audio and log.

**Saved section**: one feature's tagged, versioned piece of a save file,
such as `PROG` or `CRFT`. The feature's runtime file owns its snapshot type,
how the snapshot is taken and restored, and its validation rules. The save
crate owns one file per section with the encoding, and one entry in the
section table (tag, version, write, read). _Avoid_: chunk, record (a record
is a plugin record).

**Scripted input**: what drives a Session in a smoke run from the command
line (`sky_game::scripted::ScriptedInput`, built from the flags). Each frame,
before the step, it returns the input a player would have given at that
frame (F5, F9, I, K, the fight's acts, menu keys), merged with the window's.
What no key does (`--give`, a menu opened on a given reference, a weather)
it asks of the Session through public setup calls (`give`, `open_barter`,
`set_weather`...). The Session holds no test flags and checks no smoke
frame. _Avoid_: test hooks, smoke flags.

**Template chain**: the `NPC_` records an actor's base leads through by its
`TPLT` templates, a leveled list on the way picked for the reference. For each
kind of data it stops at the first record that does not use its template for
it, and that record governs it. _Avoid_: inheritance, parent NPC.

**Base facts**: what an actor's base gives it, each fact read from the record
of its template chain that governs it (`sky_world::base_facts`). What scripts
and aliases set lies on top and is not among them. Ghost, invulnerable, unique
and "doesn't bleed" are always the own record's. _Avoid_: NPC info, traits,
actor state.
