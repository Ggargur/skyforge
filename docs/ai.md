# AI

`sky-ai` runs NPCs on their AI packages. Sources: the CK wiki "Package" page,
UESP "AI Packages", and the `NAVM` and `PACK` layouts from xEdit. Every guess
is a `TODO(unverified)` in the crate docs.

## Navmeshes

`sky-records` decodes `NVNM` geometry zero-copy: vertices, triangles with
their neighbours and edge links, door and cover triangles, and the search
grid.

All 15 966 `NAVM`s of the masters (2.7 M vertices, 3.3 M triangles) and every
`NAVI` and `PACK` decode strictly, with every field consumed whole.

- Only edge links of kind 0 join meshes. Kinds 1 and 2 (unnamed in xEdit,
  maybe ledges) are treated as boundaries for now.
- Meshes with non-finite vertices are rejected. Degenerate or huge triangles
  stay out of the lookup grid.

**Paths** are A* over triangles, bounded to 30 000 expansions, then
string-pulled through the crossed edges. Turning points are kept 24 units off
the corners they wrap.

## Packages

An actor runs the first package of its `PKID` list (or its template's) whose
`PSDT` schedule allows the game time and whose conditions pass.

Packages are re-evaluated every real second, staggered, and on
`EvaluatePackage`.

- The procedure comes from the `PKCU` template's tree. Branch conditions pick
  the branch (Stacked, Sequence, Simultaneous, Random).
- The location and target come from the data inputs the main procedure reads
  (`PKC2`).

Changes send `OnPackageEnd`, `OnPackageChange` and `OnPackageStart` to the
actor's scripts, and `GetCurrentPackage` answers.

## Procedures

| Procedure | Behaviour |
|---|---|
| Sandbox | Wander to random navmesh points in the radius and idle; sometimes use a free marker it is allowed |
| Travel | Go there |
| Sleep, Sit, Eat, UseIdleMarker | Take a free marker (the one the package names, else the nearest), walk to its entry, take the pose |
| Follow | Follow the target |
| Patrol | Walk linked-ref chains: wait at idle markers, go round loops, walk back from the end when repeatable |
| Wait and others | Go to the location and stand |
| Escort, Flee, UseItemAt, Dialogue | Minimal |

## Furniture

`FURN` markers come from the model's `BSFurnitureMarkerNode`: offset, heading,
sit/sleep/lean type and entry bits. `IDLM` idle markers are included. Each
marker tracks who holds it.

The actor's root rises only by however far the marker stands above the
standard height for its use (sit 34, sleep 37.1), so users of bar stools and
cart benches sit on them and nobody floats. The standard heights come from a
census of vanilla markers and are unverified against the original.

## Locomotion

- Within 4096 units of the player an actor walks a `sky-physics` capsule with
  the speeds from `NPC_Default_MT`.
- Further away it slides along the navmesh and ticks every fourth frame.
- Walkers near the player step around each other.
- An actor that sinks 128 units under its navmesh is put back.

**Budgets.** Path searches are resumable: 4 new searches and 4096 triangle
expansions per frame, and a longer search carries on next frame. The whole AI
tick stops starting actors after 2 ms.

Animation follows the actor's motion through its behavior graph. See
[Actors](actors.md#animation).

## AI in the viewer

With scripts on, the viewer runs the AI of the shown cells. `--no-ai` turns it
off.

Cells are read on a worker as they stream in. Actors move in the scene each
frame and their positions go back to the runtime, so `GetPosition` follows
and a script `MoveTo` moves the AI.

**The runtime owns where each actor is**: a position and the cell holding it.

### Travel between spaces

The load doors between spaces form a graph, read from door references
(`XTEL`). A route is the list of legs with the fewest doors, up to 6.

| Situation | What the actor does |
|---|---|
| Its package place is in another space and it is on screen | Walks to the door's navmesh door triangle, goes through, continues from the far side |
| It is offstage | Walks its route at walking speed, crossing each door at once |
| No route is known | Moves at once |

**No actor appears or vanishes within 8192 units of the player.** One
arriving nearby comes out of a load door and walks. Otherwise it waits, and
after 60 s it walks out of view first, then goes.

An actor away from its own cell is hidden there and shows in the cell it is
in when that cell is shown.

### Example: Whiterun at 08:00

At a new game the 43 garrison actors staged behind Dragonsreach end at their
posts or out of sight: the 12 Stormcloaks stay disabled, the night shift
sleeps in the jail, the Dragonsreach and porch guards go to those spaces, the
gate and exterior guards go to Tamriel, the guardhouse pair take their chairs,
and the market guard stands at his post.

In the Bannered Mare, Hulda keeps `WhiterunInnkeeperPackage`, Saadia takes her
9x12 package at 09:00 and drops it at 21:00, and Brenuin leaves for the market
at 14:00 and is back at 19:00.

## Numbers

Headless runs over the real data, time scale 240, 60 ticks per second:

| Run | Actors | AI tick p50 / p99 / max | Paths (mean search) |
|---|---|---|---|
| Bannered Mare, 08:00–24:00, capsules | 6 | 109 µs / 0.40 ms / 0.96 ms | 145 (4.5 µs) |
| Whiterun exterior (7×7 cells), 06:00–18:00 | 32 | 6.6 µs / 7.6 µs / 0.27 ms | 44 (35 µs) |

In the viewer the AI costs 0.1 to 0.3 ms a frame.

## Not done

Door open and close animation, ownership, and procedure details (#84).

## Tests

```sh
cargo test -p sky-game --release --test ai_real -- --ignored --nocapture --test-threads 1
cargo test -p sky-game --release --test live_real -- --ignored --nocapture
```
