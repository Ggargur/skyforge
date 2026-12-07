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

## Not done

Door swing animations. A door's open state changes at once (#84).

## Tests

```sh
cargo test -p sky-game --release --test doors_real -- --ignored --nocapture --test-threads 1
```
