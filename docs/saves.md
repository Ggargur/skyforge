# Saves

Skyforge has its own save format. It does not read or write the original's
`.ess` files.

## Using saves

| Action | How |
|---|---|
| Quicksave | F5 |
| Quickload | F9 |
| Save, load, delete | The journal's system page (Esc) |
| Autosave | Happens when you go through a load door. `--no-autosave` turns it off |

Saves go to `--save-dir` (default `saves`). A new save made in the journal
is `save-<n>.skysave`; its list shows every `.skysave` there, the newest
first (at most 1000), and a file whose header cannot be read is listed as
damaged. Damage further in is found on loading, which is then refused.
Saving over the autosave's or the quicksave's row makes a new file, so the
next door or F5 does not write over it.

When the player dies, the newest save that can be read (quicksave, autosave or
one made in the journal) loads after `fPlayerDeathReloadTime` (5 seconds). If it
turns out not to load (a damaged body, say), the next older one is tried. When
none loads, or a quickload fails, the HUD says why. There is no saving while
dead. The saves are listed once those still being written are.

## The header: what a list shows

The header can be read without the body (`sky_save::read_info_from` reads no
further). It holds the description, the game time, when the save was made,
the place, the player's level and name, the race's name (in the language of
the game that saved), the seconds played and a picture. A save without the
race and the time, from an older build, has none.

The picture is the world as it was seen, without HUD or menus, squeezed
into 320x192 as raw RGB (184 KB). The original's saves hold one of that size
too, right after their header
([UESP](https://en.uesp.net/wiki/Skyrim_Mod:Save_File_Format)). The window
takes it from a frame it draws and reads it back without waiting,
while the save's writer waits for it, 10 seconds at most. A save made under a
loading screen, or on arriving through a door, gets the first frame that
shows that place with everything it draws loaded (10 frames in a row). A
save gets none if the player leaves the place first, asks for a load, the
window stays hidden for a second, or no such frame comes in time. A load reads
its file only once every save asked for before it is written. A save without a picture, or with one that cannot
be read, loads as any other; the card is then left without it.

The time played is the frames' time in the game, menus included, loading
screens left out. A load takes up the save's.

The list reads headers only. A row's line is the place, with "Quicksave - "
or "Autosave - " before it for those (the movie cuts the line at 20
characters). The card of the selected save gets the character's name (the
movie cuts one over 20 characters to 17 and dots), the race, the level, the
time played as hours.minutes.seconds and the real date and time of saving,
local, as `2026-12-24 20:34`. A save that holds no name gets "Prisoner", the
name of the game's `Player` record: the movie shows no line at all without a
name. A save without race or time played leaves those blank.

The header of the original's saves holds the time played in that form, in
the field UESP calls `gameDate` (seen in saves the game wrote), and the real
time of saving; no date of the game is in it. TODO(unverified): that the
card's date is the real one, how it writes it and the time played (the game
has the word "Play Time", `sMenuDisplayPlayTime`, which is not shown), and
how the row's line puts a quicksave and its place together.

## What is saved

**The script VM** (`sky-papyrus`):

- script instances with their properties and variables, restored by name;
- every call stack, including suspended and waiting ones;
- the queue, the sleepers and the clocks;
- array identity.

A stack whose function changed since the save, or whose script is gone, is
dropped and reported.

**The game state** (`sky-runtime`):

- quests, stages, objectives and aliases, whether each is tracked, and the
  log entries reached, in order (at most 256 a quest, appended to the
  quest's record; a save without them shows the highest stage's text);
- globals and game time;
- changed and created references: position, cell, flags, open state,
  lock state and level;
- factions, spells, reactions, essential and protected flags (the spells
  quest aliases give are not saved: the saved aliases give them again);
- the player's carry weight with its race's part noted (`carrybase` among its
  actor values): a save without it held the level-ups' gains alone, and gets
  the race's part back on load;
- perks: the changes against the actor's records (perks added and
  removed); the records' perks are read again on load;
- actor values (section `AVAL`, version 2: with the actors scripts hold
  down in bleedout and the protected flags scripts set);
- misc stats, the kill counters among them (section `STAT`);
- what scripts took from the player: the controls, character generation's
  locks, restraint, the first person arms, the cart HUD, the screen fade and
  the heading of the seat, the image space modifiers running and whether
  the AI drives the player (section `CTRL`; a save without it has every
  control);
- the player's own marker on the world map (section `PMRK`; a save without
  it has none);
- the carts scripts tied to horses, with the path each has followed (section
  `CART`; a save without it has none);
- the actors tied to vehicles (section `RIDE`; a save without it has none);
- the cart idle each rider was last told (section `CIDL`), told again to
  the graphs after a load, as those start over; a save without it has none,
  and its riders sit in no cart idle until a script plays one;
- the owners scripts gave references, with the faction rank (section
  `OWNR`; a save without it has the owners the records give);
- items (section `INVT`, version 3): every inventory with its equipped and
  stolen items (the player's, containers', bodies'), what each hand holds, the containers already
  filled, the seed their leveled lists roll with, the references picked up
  and who holds them, dropped stacks, and the copies (quality and used charge)
  of what lies dropped, and (appended, a save without it has none) the
  armor, weapons and ammunition actors had the last of taken from them; see
  [Items](items.md#saves);
- the plants harvested, by reference (section `HARV`; a save without it has
  them all whole); see [Items](items.md#harvesting);
- magic: the effects on actors and their time left, abilities applied, the
  spells in hands, poisons on weapons and the
  bound weapons with what they took the place of (section
  `MAGI`); the summoned creatures, their casters and their time left
  (section `SUMN`, the creatures themselves are references made at play; a
  save without it has no summons); shouts: the words of power learned and unlocked, the shout in
  each voice slot and the time each voice still needs (section `SHOU`);
- the runes laid and not yet gone off, with their casters (section `RUNE`;
  a save without it has none); see [Magic](magic.md#runes);
- the greater powers used, with the game hour of each (section `PWRS`);
- dialogue: the responses said with the game hour of the last time, the
  topics scripts added, the actors the player talked with, and who may not
  say which response again and until when, and the exclusive branch speakers
  are in (section `DLOG`, the last two appended at its end; a save from
  before them keeps every Say Once response said for everybody); see [Dialogue](dialogue.md);
- crime: the player's bounty with each faction, the crimes and their
  witnesses, the arrests it resists and the sentence it serves, with what
  the guards put in the evidence chest for it, what of it was worn, the
  jail clothes given (section
  `CRIM`, the sentence appended at its end, then the gear and the days
  after it, and after those the cells `Cell.SetPublic` changed, with no version bump: a save from before the sentence serves
  none, one from before the gear wears nothing again and takes no clothes
  off; the days of the sentence served last that older saves end with are
  read and not used, and an older build skips what it does not know);
- barter: the game day each vendor chest was last filled (its restock
  counts from it) and the player's experience towards each skill's next
  level (section `BRTR`); a save without it keeps what each vendor chest
  holds (section `INVT`) but restarts every restock clock, and has no
  experience; see [Items](items.md#barter);
- progression: the player's level, experience and perk points, and the
  levels kept by encounter zones and leveled references, the trainings
  taken at this level, the times each skill was made legendary and what
  placed leveled items rolled
  (section `PROG`; a save from before the last two loads with 0 and none);
  a save without it loads at level 1 with nothing kept; see
  [Progression](progression.md);
- cell resets: the game hour each cell the player left was left at and
  whether it was cleared, the references a reset started over that
  still wait for `OnReset` and the cells `Cell.Reset` flagged (section `RSET`); a save without it loads with
  no cell left, so none resets until the player leaves it; see
  [Progression](progression.md#resets);
- crafting: the effects known of each ingredient, the enchantments known,
  the potions, enchantments and items made, the copies of each stack (quality
  or trapped soul, and used charge), and the enchantments worn apparel applied (section
  `CRFT`); a save without it knows nothing; see
  [Crafting](crafting.md#saves);
- thievery: the strain on the lockpick in hand, the locks picked (each
  gives its experience once) and the victims that caught the player
  pickpocketing, with the day (section `THIF`); a save without it has a
  new pick; see [Items](items.md#lockpicking);
- speech: the actors the player bribed and the ones it intimidated
  (section `SPCH`); a save without it has marked no one; see
  [Dialogue](dialogue.md#speech-attempts);
- books: the books the player has read (section `BOOK`); a save without
  it has none read; see [Items](items.md#books);
- scenes: the scenes playing, each with its phase, which phases began,
  which actions are done, the seconds its timers have left, the
  completion fragment it waits for and the answers its package actions'
  conditions had, and the scenes not yet asked whether they start (section
  `SCNE`); a save without it plays none; see
  [Dialogue](dialogue.md#scenes);
- what the journal shows of a quest's finished run after the quest was
  reset, and whether it was counted (section `QRUN`);
- the quest aliases whose reference was given their items, and what they
  were (section `ALGV`);
  see [Items](items.md#what-a-quest-alias-gives);
- the story manager's memory: when it started each quest, the quests
  each node ran in its round and the event of each running quest it
  started (section `STMG`); a save without it remembers nothing, so
  every quest may start again at once; see
  [Dialogue](dialogue.md#story-manager);
- the relationship ranks and outfits scripts set and the followers a
  trade dressed (section `FLWR`; a save without it has the records' ranks
  and outfits and nobody dressed);
- the effects scripts play, with the seconds they have played (section
  `SCFX`; a save without it plays none);
- what scripts did to actors' bodies: alpha, critical stage and ash pile
  (section `BODY`; a save without it has every body whole); a camera shake
  is not saved; nor is what objects are casting (streams of flame) or whom a
  `RemoteCast` of one blames;
- the line of sight registrations, each with what it last saw, and the
  waiting `HasLOS` calls (section `SGHT`; a save without it has none);
- the seconds the player has held its breath (section `BRTH`; a save
  without it has a whole breath);
- the player's teammates (section `TEAM`; a save without it has none) and
  who is inside which trigger volume (section `TRIG`);
- AI packages;
- registrations for updates and events, and timers;
- form lists, leveled lists and keyword data;
- the weather: current and outgoing, the transition, the script override;
- the RNG state;
- sounds a script waits on (`Sound.PlayAndWait`, section `SOND`): a load
  plays each again from the start and the script waits for its end. A save
  without them lets the call return at once;
- scripts waiting on a message box (`Message.Show`, section `ASKS`): a load
  asks again; a save without it has no script waiting on one;
- scripts waiting in `PlayAnimationAndWait` or `WaitForAnimationEvent` (end
  of section `RUNT`): the behavior graphs start over on a load, so each call
  returns false;
- scripts waiting in `ObjectReference.Say` (end of section `RUNT`, after the
  animation ones): a load resumes each, the line is not played again.

**What the game keeps itself** (`WorldState`, saved by the viewer):

- AI (section `AIPR`): for each running actor, the package it runs, the
  procedure's phase (going somewhere, sitting, sleeping, wandering), its
  patrol trail, its seat or bed and the side it enters it from, its facing, its random state and when it
  next re-evaluates, whether the package told its end and which branch of its
  procedure tree ran (a load asks the tree as the run did: a `Random` branch
  keeps its child, and with no branch able to run what ran goes on), and the
  furniture it was told to use (a script's `Activate`) with whether it has sat
  down on it, so that sitting down activates it no second time. A load resumes each procedure where it was instead of
  restarting the package; an actor whose package changed meanwhile starts
  the new one. A save without it restarts every procedure.
- Flights (section `FLYR`): each actor in the air (a dragon): the phase
  and motion of its flier (heading, pitch, speed, the seconds in the
  phase), its order (circle, fly to, hover, land) and who gave it (the
  viewer, its package or its fight). The place is the actor's own, which
  the runtime keeps. A load flies it on from there and sends its graph
  `TakeOff` (and `HoverStart`) again, so the wings open; a landing that was
  under way is flown again from its approach. A flight whose actor is not
  loaded when the save is made or when it loads is kept until the actor is
  run, at most 256. The dragon's fight (what it picks next) is not kept: it
  circles first. A save without the section has nobody flying: an actor in
  the air falls and walks, as it did.
- The player (section `PLYR`): space, feet, heading, pitch, flying, then
  (appended) whether the weapons are out and the view is third person. A
  save without the two loads with the weapons away, in first person.
  TODO(unverified): that the original's saves hold both.
- Physics (section `PHYS`): every body something moved (clutter knocked
  over, thrown, picked up and dropped), with its pose, velocity, spin and
  whether it was asleep. The body takes that state as its reference comes
  into the world, so a cup in flight lands where it would have.
- Ragdolls (section `RGDL`): the pose, velocity and sleep of each bone of
  every corpse, so a body lies as it fell instead of falling again. A
  severed head is saved as one more body of its corpse (node `0xffffffff`)
  and is made again with it, the corpse drawn beheaded. Whether the corpse
  is beheaded is a flag of its reference (`RUNT`), so it is drawn headless
  in any cell, with or without the ragdoll.

- Idles played together (section `PIDL`): each actor's part, played again
  once it is back on its marker, at most 64. The graphs start over on a load,
  and the block's script takes no activation in the two seconds after it
  asked for the idle: without this a save made in them could leave the
  victim kneeling for good.

- What was damaged (section `DSTR`): for each damaged object, the health
  left and the stages it passed, at most 65,536, and who an object's deeds
  are blamed on (`SetActorCause`). A broken one comes back broken, with no
  event. A save without the section has everything whole.

A save without these sections (one written before them) loads as before.

## The file format

`sky-save` writes a versioned file:

```
magic, version
header (CRC)        INFO (with the place's name, level, character), PLUG
body (LZ4, CRC)     tagged, versioned sections
```

**Load-order independence.** FormIDs are stored as (plugin name, local id)
and remapped on read. A save survives load-order changes and has no plugin
limit. Forms from a missing plugin are dropped and counted.

**Forward compatibility.** Composite entries are length-prefixed records, so
later builds can append fields that older readers skip. New kinds of state go
in new sections.

**Hostile input.** A save is an untrusted file:

- every length is checked against the bytes left;
- decoded element memory is charged to a 256 MiB budget before anything is
  reserved, and so is every string copied out of the string table (a short
  list naming a 1 MiB string over and over is refused);
- the body is capped at 128 MiB;
- the reader returns errors and never panics.

## Adding a saved feature

Each optional section is one file in `crates/save/src/sections/` and one line
in the table there (`sections::OPTIONAL`): its tag, its version and its file,
which has the `write` and `read` functions. Writing, reading, the list of tags
(`OPTIONAL_SECTIONS`) and the section version check all come from the table, so
a new saved feature is:

1. **In `sky-runtime`, the feature's own file.** A `*Snapshot` type, how the
   feature takes and restores it (`snapshot`, `restore`), and, where a decoder
   must refuse some values, `check(&self) -> Result<(), String>` on the
   snapshot (`ProgressionSnapshot::check`, `BarterSnapshot::check`, ...). The
   limits are constants in that file. `restore` clamps what it is given using
   the same constants; the decoder calls `check`, so the rule is written once.
2. **In `runtime/src/snapshot.rs`,** a field on `RuntimeSnapshot` and one line
   each in `Runtime::snapshot` and `Runtime::restore`. Both destructure `State`
   exhaustively: a new `State` field does not compile until someone decides
   whether it is saved. The field lists (there, in `RuntimeSnapshot` and in
   `saves_real`'s comparison) are by name: a new line goes where its name
   sorts, never at the end, so that two branches adding one each merge.
3. **In `sky-save`,** `sections/<feature>.rs` with
   `write(&mut Writer, &SaveGame)` and
   `read(&mut Reader, &mut SaveGame) -> Result<()>` (drop entries whose form is
   gone, then `check()` the snapshot and map its error to `Error::Corrupt`),
   and one line in `OPTIONAL` where the tag sorts. In the file, the sections
   that were there before the table was sorted keep their places (`FIRST`,
   which is closed) and the later ones follow them by tag.
4. **In `crates/save/tests/it/sections_table.rs`,** something in the section in
   `full_save()` and one line in `PINS` (the failing test prints it), each
   where the tag sorts. The tests there run every table entry through
   round-trips, truncation, mutation and the newer-version refusal.

State of the same feature that an existing section already holds stays there
(skill experience travels in `BRTR`, the tempered flag in `CRFT`): a layout
change bumps that section's version instead.

## How saving and loading run

**Saving.** The snapshot is taken on the main thread, with what the AI and
the physics hold. Encoding and writing run on a worker, through a temporary
file and a rename, so a crash never leaves a half-written save. The snapshot
keeps its cost low by not reading records: an actor's perks from its records
are kept from when its state was first made, and the references are gone over
once, sorting only those that changed.

**Loading.** Decoding and restoring run on a worker. The main thread then
swaps the runtime in; the game it replaces is dropped on a worker. The swap
only queues the work of showing the references again: the frames after it
re-show every reference (enabled, placement, dead, door open or shut, a
physics-moved body back where the save has it), at most 4 ms a frame, then
re-send the cells' load events, a few per frame. The AI reads its cells again
and each actor resumes from its memory; bodies and ragdolls take their saved
state as they come into the world. The player travels to the saved spot,
across spaces if needed.

**What a load takes away.** Nothing of the game left behind carries over: a
new game still starting is dropped, so it never replaces the loaded one; items
dropped since the save go, as do the music, sounds and category changes
scripts asked for (none of them is saved, so the place's own music starts
again); and who had left their cell is what the save says. The player flies or
walks as saved. Menus asked for and not yet open go too. While a trip is under
way (a door, fast travel, a script's move, a load's own) nothing is saved, the
autosave included: the state and the player's place do not belong together
until the arrival.

## What is not saved

- An actor's trip between cells while away from the player: it re-routes
  from where the runtime places it.
- A fall under way ([Falling](physics.md#falling)): after a load the
  player and the others have fallen nothing until they stand.
- A sound is played again from its start, not from where it was.
- Sounds started without `PlayAndWait`, debug messages, and the requests
  the host had not taken yet in the frame of the save.
- Containers refill only when their cell resets (a respawning vendor
  chest also restocks on its own clock, which is saved).
- The ambient lines' timers, who said hello and the lines being said
  (they start again from the actors around after a load), and the line a
  scene waits on (it is said again).
- Who is thrown down by a push ([Magic](magic.md#ragdoll-pushes)):
  a save is made with them standing where their ragdoll lies (their
  ragdoll is left out), and they are up after a load.
- The menus, the conversation and an arrest under way: a load closes them.
  (The favourites and their hotkeys are saved, `FAVS`; the map markers play
  or scripts changed and whether a script turned fast travel off, `MARK`.
  A fast travel under way is not saved: a load waits for trips to end.
  Character creation's race, sex, name, weight, head, tint, face and preset choices are
  saved, `CHAR`; a save without them has the records' player.)
- How old an AI memory is. A memory not taken yet (an actor of the save the
  AI has not added since the load, or one removed before it resumed) is kept
  until that actor is added again, however late, at most 16384 of them. The
  actor then resumes the saved procedure if its package is still the one
  chosen, even if hours have gone by since; an age limit is open.

These are tracked in #184. Reading the original's `.ess` saves is #183.

## Numbers

Vanilla, release build, on a busy machine (other builds running). The viewer
starts in the Bannered Mare, autosaves on the door out to Whiterun (frame
700), quicksaves (1600) and quickloads (1800). Two runs each:

| Step | Thread | Before (main, 958d63f) | Now |
|---|---|---|---|
| Snapshot | main | 51–54 ms | 18–21 ms |
| Encode | worker | 27–64 ms | 24–44 ms |
| Write | worker | 0.2–0.5 ms | 0.2–0.7 ms |
| Decode | worker | 13–14 ms | 10–11 ms |
| Restore | worker | 149–150 ms | 139–145 ms |
| Swap | main | 36–37 ms | 0.7–1.0 ms |
| Re-showing the references | main, after the swap | (in the swap) | 1 frame, 1.2 ms script frame |

Most of the swap was dropping the replaced game. Most of what is left of the
snapshot is the script VM's copy (about 10 ms, #184). The
file is about 1 MiB.

## Tests

Snapshots are sorted, so equal state gives equal snapshots. The real-data test
uses that: new game, run 10 game minutes, save, load into a fresh runtime,
then run both on and compare them every 600 frames.

```sh
cargo test -p sky-save --test it real_data:: -- --ignored --nocapture
```

The audit of what a save keeps (`sky-game`'s `saves_real`) plays a session
in Whiterun: clutter knocked loose (one item in flight when saved), items
given, dropped, eaten and read, a container opened and taken from, health
damaged, a lasting spell cast, a theft, a conversation and a kill. It saves,
loads into a fresh game (runtime, AI and collision) and compares every
runtime field, each running actor's package and procedure, the moved
clutter and the ragdolls. `SKY_SAVE_AUDIT_LEGACY=1` saves without the game's
own sections instead and lists what such a save loses: every actor restarts
its procedure, every moved body comes back fixed and every corpse falls
again.

```sh
cargo test -p sky-game --test it saves_real:: -- --ignored --skip viewer_saves_real --nocapture --test-threads 1
```

`viewer_saves_real` runs the viewer through the Mare's door (autosave),
quicksaves and quickloads outside, and reads the autosave back. It opens a
window; run it in a memory scope:

```sh
systemd-run --user --scope -p MemoryMax=6G \
    cargo test -p sky-game --test it viewer_saves_real:: -- --ignored --nocapture
```

A save written by main at 958d63f (`sky-save/tests/fixtures`) must keep
loading (`old_saves`). Hostile and duplicated sections are refused
(`hostile`). `sections_table` needs no game data: a save with something in every
section is written byte for byte as it always was (a fingerprint per section, so
a section's layout cannot change by accident, and the failure names it) and in
the order it always had, and each entry of the table
round-trips on its own and survives being cut short or mutated at every byte.
