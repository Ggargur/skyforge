# Saves

Skyforge has its own save format. It does not read or write the original's
`.ess` files.

## Using saves

| Action | How |
|---|---|
| Quicksave | F5 |
| Quickload | F9 |
| Autosave | Happens when you go through a load door. `--no-autosave` turns it off |

Saves go to `--save-dir` (default `saves`).

When the player dies, the newer of the quicksave and the autosave loads after
`fPlayerDeathReloadTime` (5 seconds). There is no saving while dead.

## What is saved

**The script VM** (`sky-papyrus`):

- script instances with their properties and variables, restored by name;
- every call stack, including suspended and waiting ones;
- the queue, the sleepers and the clocks;
- array identity.

A stack whose function changed since the save, or whose script is gone, is
dropped and reported.

**The game state** (`sky-runtime`):

- quests, stages, objectives and aliases;
- globals and game time;
- changed and created references: position, cell, flags, open state,
  lock state and level;
- factions, spells, reactions, essential flags;
- perks: the changes against the actor's records (perks added and
  removed); the records' perks are read again on load;
- actor values;
- items (section `INVT`, version 3): every inventory with its equipped and
  stolen items (the player's, containers', bodies'), what each hand holds, the containers already
  filled, the seed their leveled lists roll with, the references picked up
  and who holds them, and dropped stacks; see [Items](items.md#saves);
- magic: the effects on actors and their time left, abilities applied, the
  spells in hands, weapon charge used and poisons on weapons (section
  `MAGI`);
- crime: the player's bounty with each faction, the crimes and their
  witnesses, the arrests it resists (section `CRIM`);
- barter: the game day each vendor chest was last filled (its restock
  counts from it) and the player's experience towards each skill's next
  level (section `BRTR`); a save without it keeps what each vendor chest
  holds (section `INVT`) but restarts every restock clock, and has no
  experience; see [Items](items.md#barter);
- crafting: the effects known of each ingredient, the enchantments known,
  the potions, enchantments and items made, the improvements and trapped
  souls of each stack, and the enchantments worn apparel applied (section
  `CRFT`); a save without it knows nothing; see
  [Crafting](crafting.md#saves);
- thievery: the strain on the lockpick in hand, the locks picked (each
  gives its experience once) and the victims that caught the player
  pickpocketing, with the day (section `THIF`); a save without it has a
  new pick; see [Items](items.md#lockpicking);
- books: the books the player has read (section `BOOK`); a save without
  it has none read; see [Items](items.md#books);
- AI packages;
- registrations for updates and events, and timers;
- form lists, leveled lists and keyword data;
- the weather: current and outgoing, the transition, the script override;
- the RNG state.

Not everything is restored yet, and saving and loading can hitch (#101).

## The file format

`sky-save` writes a versioned file:

```
magic, version
header (CRC)        INFO, PLUG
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

## How saving and loading run

**Saving.** The snapshot is taken on the main thread. Encoding and writing run
on a worker, through a temporary file and a rename, so a crash never leaves a
half-written save.

**Loading.** Decoding and restoring run on a worker. The main thread then
swaps the runtime in, re-shows every reference, puts physics-moved bodies
back, syncs doors and re-sends cell load events. The player travels to the
saved spot, across spaces if needed.

## Numbers

Vanilla, release build, saved in the Bannered Mare:

| Step | Thread | Time |
|---|---|---|
| Snapshot | main | 17–19 ms |
| Encode | worker | 18–23 ms |
| Write | worker | 0.2 ms |
| Decode | worker | 9.4 ms |
| Restore | worker | 85 ms |
| Swap | main | 27.6 ms |

The file is about 1 MiB.

## Tests

Snapshots are sorted, so equal state gives equal snapshots. The real-data test
uses that: new game, run 10 game minutes, save, load into a fresh runtime,
then run both on and compare them every 600 frames.

```sh
cargo test -p sky-save --release --test real_data -- --ignored --nocapture
```
