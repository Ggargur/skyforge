# Load doors

Load doors (`XTEL`) need no loading screen. The destination is loaded while
you walk up to the door, and going through swaps the spaces in one frame.

## Prefetch

A door's destination is staged when the camera aims at it within 4096 units
or stands within 1024 units of it.

- An interior is assembled on a worker.
- An exterior gets a detached cell stream around the arrival point. Its sky
  is read on a worker too.
- Models and textures are made resident without being drawn.

Prefetching never delays the current view:

- its loads are queued only once everything drawn is resident;
- its assets are the first to go when the GPU budget is full;
- at most two spaces are staged.

## Going through

The swap takes one frame:

1. The old space's references unload in the script host and the new ones
   load.
2. Lighting, fog, sky and water switch with the worldspace.
3. The old space stays staged for 30 s for the way back.
4. The game autosaves (unless `--no-autosave`).

A door within the same space only moves the camera.

## When the destination is not ready

With `--no-prefetch`, or when E is pressed straight away, the frame fades to
black over 120 ms until the destination is resident, then fades back in.

A wait of more than three quarters of a second brings the game's
[loading screen](ui.md#loading-screens) over the black.

The frame never stays black: a cell that fails to load counts as settled, and
a trip still waiting after 10 s is abandoned.

## Timings

E to the first destination frame, RX 9060 XT, warm file cache:

| Trip | Prefetched | Cold |
|---|---|---|
| Whiterun → Bannered Mare | 3.1 ms | 58 ms |
| Bannered Mare → Whiterun | 7.5 ms | 161 ms |
| Dragonsreach → Dragonsreach basement | 2.2 ms | 42 ms |

Prefetch barely slows the start. Starting in the Bannered Mare, whose exit
door is prefetched from the spawn point, time until everything drawn is
resident:

| File cache | Without prefetch | With prefetch | Prefetch complete |
|---|---|---|---|
| Warm | 78 ms | 82 ms | 227 ms |
| Cold | 211 ms | 225 ms | 643 ms |

The viewer logs the time from E to the swap and to the first destination
frame.

## Doors one walks through

A `DOOR` with the Automatic flag (`FNAM` 0x02) is an area: entering it on
foot activates the door, as the activate key would (`OnActivate`,
`BlockActivation`, a lock, the trip), also with activation switched off, and
plays the base's open sound. The way into Helgen's keep, out of its cave and
out of Bleak Falls Barrow are such doors.

A door goes off only for a player who was outside it the frame before. One
who arrives in it, loads a save in it or has it enabled or loaded around him
leaves it first. Nothing of this is saved.

The area is a sphere of 300 units times the reference's scale around the
door. TODO(unverified): no public source gives it
(`crates/game/src/auto_doors.rs` says what it rests on).

The other flags of the byte: Hidden (0x04) leaves a door off the local map;
quest targets take a Minimal Use (0x08) door only without another way.

## Door swing

A door that is not a load door swings. Every vanilla door model has a
`NiControllerManager` with the sequences `Open` and `Close` (clamped, about
0.8 s and 1.1 s for `wrdoor02.nif`, one `NiTransformController` per moving
node). When the runtime changes a door's open state (the activate key, a
script's `SetOpen`), the host asks the scene to play the sequence from its
start; the scene poses the door's nodes from it in `draw_items`, a frame at
a time, so it needs no dirty flag. Once the sequence has run to its end the
leaf stays there (open) or is back in its frame (closed).

The collision follows the leaf. The parts of a model's collision whose node
those sequences move are its leaves; each frame of a swing they are put
where the scene draws them, and they stay solid there while the door is
open. The frame and whatever else the model holds stay solid throughout.

- A leaf that would move into a character gives way instead: it is off until
  nobody stands in it, so no one is crushed, thrown or shut into the leaf.
  TODO(unverified): no public source says what the original does with someone
  in a door's way.
- Only the player's controller meets an open leaf, or one swinging shut.
  Actors pass it: their navmesh paths run through doorways the mesh does not
  cut, and some would stick at an open leaf. TODO(unverified): how the
  original's actors get past one.
- A leaf whose pose is not known (its model not resident, no renderer) is off
  while the door is open or swinging shut.
- A model whose collision no sequence moves (some trapdoors and load doors)
  has all of it off from the start of `Open` until `Close` has run out, as
  has a model posed by a behavior graph (the Nordic portcullis).

A door that is open when its cell loads, or that is shown again after a
script enabled it, stands open without swinging. The open state is saved
as before (`RUNT`, the reference's open state).

Where a leaf is in a save is not kept: a door saved mid-swing loads standing
at the end of it. Not done: the text keys of the sequences (the creak) and a
load door's own swing. These are in #249.

## Not done

- A load door does not swing: the cell changes at once.
- Actors' ways between spaces do not yet avoid Minimal Use doors (#514).

## Tests

```sh
cargo test -p sky-game --test it doors_real:: -- --ignored --nocapture --test-threads 1
```
