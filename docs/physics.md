# Physics

`sky-physics` replaces Havok with **rapier3d 0.36.1** (pure Rust).

The world runs in Havok units (metres). The CK wiki's "Unit" page gives
`hk × 69.99125 = game units`. NIF collision is stored in Havok units and node
transforms in game units.

Shapes are built on worker threads; the frame inserts finished ones within
1 ms. The collision world follows the scene, so what scripts enable, disable
or move gains or loses collision.

## Static collision

Every `bhkRigidBody` of a placed model becomes a fixed collider at the
reference's transform and scale when:

- its layer is one the character controller collides with
  (`L_CHARCONTROLLER`'s row of the `COLL` records), and
- it is solid (not a trigger, water, acoustic space, ...).

Supported shapes: box, sphere, capsule, cylinder, convex vertices, transform,
list, MOPP over compressed mesh, and NiTriStrips.

Each loaded exterior cell adds its `LAND` heights as a mesh, split like the
drawn landscape.

In a filter's flags, bit `0x40` means "no collision". Bit `0x80` is a linked
group and does collide (buckets, food and doors carry it).

## The player

| Property | Value | Source |
|---|---|---|
| Capsule height | 128 units | 6 ft, the playable races at scale 1.0 |
| Walk / run | 80.1 / 370 | `MOVT` `NPC_Default_MT`, or the type of the body's state (below) |
| Sprint | 500 | `MOVT` `NPC_Sprinting_MT` |
| Jump height | 76 | `fJumpHeightMin` |
| Step rate | 60 Hz | the original's `fMaxTime` 0.0166 |

Speeds by direction (forward, back, left, right) come from `MOVT`. The sprint
set falls back to run's sideways speeds because its own are 0.

The walk and run follow what the body does (`PlayerGraph::gait_speeds`): the
player's graph says its state and [the movement type of that
state](actors.md#the-players-states) is used. Forward, walk and run:
sneaking 47 / 222, a drawn bow 120 / 135, a raised guard 81 / 81, a swing
80 / 288, a two-handed one 76 / 180 (`NPC_Sneaking_MT` 0003580B,
`NPC_BowDrawn_MT` 0003580C, `NPC_Blocking_MT` 00035B4C, `NPC_Attacking_MT`
000A0BC2, `NPC_Attacking2H_MT` 000CEDFC). Without a graph a sneaking player
walks. A sneaking player does not sprint: the sprint key leaves it at its run.

Movement is interpolated between steps for drawing.

The character controller slides along one face at a time, so between two
faces it can go from one into the other and back, step after step. A walking
character shakes when its move gets less than a quarter of the way it was
asked and goes back on the move before; it counts as shaking for 6 steps
more. While it shakes its feet hang back (standing, its graph is told a speed
of about 0). The controller goes on from where it would have the character,
against the world as it is at each step, and drags the feet only once it is
more than 5 units from them, or 1 unit above or below. A character that is
blocked but keeps its way, slowly along a wall or up a slope, does not shake:
its feet are where the controller is, as they are once a shake is over. This
costs no extra shape casts. `shake_real` compares walks with and without
this.

The controller can also be left with no way at all. Its shape casts report a
hit at once for a capsule that starts within the skin's width (0.7 units) of a
face or inside a mesh, even along the face or away from it: between a few faces,
on a capsule it overlaps, or inside clutter, every direction is then refused,
and it stays there for good. So a move that got nowhere (under 2% of its wish,
or a fall that does not fall) takes the capsule out to twice the skin from what
it touches or overlaps, loose clutter only when overlapped, and tries again
from there (`player/unwedge.rs`). That is kept only if the second try gains a
quarter of the step: a capsule overlapping the works of a trap on its plate is
left as it is. It goes no further than
two radii, no more than 4 units up or down, and never where a ray from its
axis meets a wall. One blocked for
good (square into a wall) is tried for again after 15 steps, or at once in
another direction. `stuck_real` wanders among walls and people at Whiterun's
gate, in Riverwood, Helgen's keep and Bleak Falls Barrow, and asks eight ways
out of 150 resting places in each.

An NPC that gets nowhere rests (`player/rest.rs`): standing still, or walking
into what holds it, a step that moved its feet no more than 0.05 units
(walking: not at all, for a step along a wall can move it by next to nothing
and the next go on) is remembered with the colliders round its capsule. While
the feet, the asked move and those colliders (which, where, what shape) are
the same, the controller is not asked again. A floor taken away, a door that
moves, someone walking up, a teleport, a push or another way asked wakes it. A
step that left `unwedge` waiting, or walked into something it can push, is not
remembered. This matters because one held in a bad contact spends all of the
controller's iterations on every step to move nowhere. The player's controller
never rests.

After a spawn or a load door the player is held until the collision within
2048 units is resident, so it never falls through a floor that is still
loading.

The diagnostic of how far a grounded player has been below the ground
(`Rig::lowest_below_ground`) measures against what does not move: a loose
thing lying about is not the ground, and the capsule walks a few units into
some of it (a patch of leeks in Whiterun).

## Actors

A living actor is met by the others' walks as a shape in the world that the
simulation ignores. Its own walk is an upright capsule from the skeleton's
bound (`BSBound`, nif.xml: half the width across, the height of its top).

A creature's **hull** is what others meet, walk round, strike and shoot in
place of that capsule (`sky_physics::Hull`), at the actor's scale and turned
with it:

- a `bhkSimpleShapePhantom` on layer 30 (CHARCONTROLLER) at a node on the
  ground, where the skeleton has one (deer, mammoth, giant, troll, dragon,
  atronachs, ice wraith, riekling, werewolf, steam centurion, lurker). The
  phantom's transform already holds its node's place, taken off once. Those
  hung higher are left out: people's `CharacterBumper`, the draugr's
  `Capsule01` and the dragon's `Capsule09` ahead, and likewise the second
  capsule ahead of the giant and the troll;
- else, where the bound is longer (y) than wide (x), the upright capsule and
  one lying along the facing at the bound's height, as wide as the bound and
  ending where it ends (wolf 74 units each way, cow 90, horse 103);
- else nothing: the capsule (people).

Blows, bashes, lunges, arrows, streams and blasts meet the hull. A creature's own
reach counts from where its hull ends toward the foe, so a wolf bites from
its head. An actor's own walk, its navmesh paths, falls, triggers and the
crosshair pick are unchanged.

TODO(unverified): the original's shape for an actor with and without such a
phantom, and where it measures a reach from.

## Swimming

The player swims where the water over its feet is deeper than 100/128 of
its height, floating with its feet that deep (the eye 20 units above the
surface). Water is the cell's water plane, the same one that is drawn and
that the eye goes under: `PhysicsSink` hands each plane to the collision
world as it is shown and takes it out as it goes, and
`CollisionWorld::water_surface` is the one rule. A cell without water has
none, however low it lies. Interiors have none unless the viewer runs with
`--interior-water-planes` (#36), so nobody swims indoors. Placed water
meshes and water activators (streams, waterfalls, pools made of them) are
no planes and are walked through.

- Speeds: `NPC_Swimming_MT` (walk and run; no sprint). No playable race
  names a swimming type of its own.
- At the surface the view can look around freely; looking down more than
  0.35 rad and moving dives. Under water the swimmer goes where it looks,
  and left alone it comes up.
- No jump, sneak, weapons, spells or shouts. Weapons go away and stay away
  until drawn again; what is equipped stays.
- It stands again where its feet find ground near the float line, and
  climbs a ledge up to 24 units above the surface by pushing into it.
- A fall into water ends in it, slowed by the water.
- `IsSwimming` is true for the player while it swims. The graph is sent
  `SwimStart` / `SwimStop` ([`player_graph`](../crates/game/src/player_graph.rs)),
  again until a state takes it.
- Nothing of the swim is saved: the first step after a load finds the
  water again.
- Nobody else swims: actors still walk on the bottom (issue #477).

### Breath and drowning

With the head under water (the surface over the eye, 120 units up in both
views) the player holds its breath ([`breath`](../crates/runtime/src/breath.rs)):
22 seconds, then it loses 8% of its full health a second until it dies,
the ordinary way, or gets its head out, which gives the whole breath back
at once. Water breathing, from the actor value or any effect on it, holds
for as long as it does. Menus, a conversation, loading, the free camera
and a killmove use none up. What is left is saved. There is no meter:
`hudmenu.swf` names none. TODO(unverified): the 22 seconds (see the module
for what is sourced), the damage, the refill and the drowning voice.

### What is heard and seen

- Strokes and treading: the swim clips' `SoundPlay.FSTSwimSwim` and, for
  the idle's bare `SoundPlay`, its animation's `FSTSwimTread`.
- Wading: a step with the feet in water no deeper than one swims from is
  the footstep set's sound for `MaterialWater`.
- Falling in faster than 200 units/s: the arrow's splash
  (`PHYWaterSplashImpact`: the sound, and `waterSplash.nif` played as an
  effect mesh, drops and ripple quads) at the surface. TODO(unverified).
- Nothing for leaving, going under or coming up, and no ripples while
  swimming: the data names none that was found.

## Falling

A fall is measured where the body is stepped
([`sky-physics`](../crates/physics/src/fall.rs)), so the frame rate does
not change it, and paid for in the runtime
([`sky_runtime::fall`](../crates/runtime/src/fall.rs)):

- damage = ((height - `fJumpFallHeightMin`) x `fJumpFallHeightMult`) ^
  `fJumpFallHeightExponent`, then the "Mod Falling Damage" perks
  (Cushioned); the player's settings are 600, 0.1 and 1.45, everybody
  else's (ending in `NPC`) 450, 0.1 and 1.65 (UESP
  [Skyrim:Damage](https://en.uesp.net/wiki/Skyrim:Damage));
- the player's is less on the difficulties below Adept and no more on
  those above (the same page; TODO(unverified): by `fDiffMultHPToPC*`);
- none in water deep enough to swim in, for the ethereal or for one
  paralysed as it lands; ghosts and the invulnerable keep their health,
  the essential and protected go down;
- the player and the actors walking in the collision world by their
  capsules; those thrown down (a shout) by their ragdolls;
- the height is from the top of the way down (TODO(unverified): or from
  where the ground was left); a dash
  ([Whirlwind Sprint](magic.md#whirlwind-sprint)) falls nothing while it
  lasts, so its fall starts where it ends;
- nothing falls that was put somewhere and has not stood since (a door,
  fast travel, `MoveTo`, a load, a killmove), is carried (the cart,
  furniture, a scene's walk), flies (the free camera, a race with a flying
  type) or goes down less than half as fast as gravity asks (a lift, a
  wedge);
- a ragdoll tells only a fall higher than any since its push, so its
  bounces cost nothing.

A fall under way is not saved, and a load ends it.

Not done: who a death by falling is charged to (nobody is named as the
killer), falls of the ridden horse's rider
(`fJumpFallRiderMult`), and the pain of a landing as a sound (the data
names none).

## Clutter

A `bhkRigidBody` with dynamic motion becomes a simulated body, except on a
`STAT`'s reference, where it is a fixed collision shape that nothing pushes or
wakes: statics do not move under Havok (CK wiki "Bethesda Tutorial Clutter").
In the masters' records 291 `STAT` bases, 2101 references, have models with
moving bodies (the logs of the steps by Embershard Mine, pots, candlesticks,
lanterns, antlers). A save that saw one pushed puts it back where its record
places it.

- Mass, friction, restitution, damping and centre of mass come from its
  `cinfo`. Friction and restitution of two surfaces multiply, as in Havok.
- All dynamic parts of an unconstrained model are one body. Dynamic meshes are
  simulated as convex hulls. CCD is on.
- The player pushes it as a 90 kg character. Pushes act at the contact point,
  so an off-centre push spins the body.
- Its pose feeds the render instance and the runtime's `GetPosition` and
  `GetAngle`.

**Sleeping.** Bodies farther than 2048 units are created asleep. A body settles
after 4 s near where it was, after 10 s of slow movement, or (not jointed)
after 10 s within 0.3 m of one place, however much it turns or shakes, as long
as it is slower than 1 m/s. Rapier sleeps touching bodies only together, so
without that last rule one dagger rocking in a dropped heap kept the whole heap
awake and creeping. With more than 128 awake, the slow ones farthest from the
player are put to sleep, but a moving body is never frozen. The settling rules
look at 1024 awake bodies a step at most: a count, not a time, so that what
comes to rest where does not depend on how busy the machine is. Neither those
rules nor the cap puts to sleep a body that would hang in the air: one with
gravity and no joint that nothing fixed holds, by an active contact of its own
or through others that touch (bodies that only hold each other fall together;
one going 1 m/s or faster holds nothing). A body woken while it touches one
that fast starts its rest counts over (what held it may be kicked from under
it).

**Waking.** Wake looks along the swept motion of the step, so a fast body
wakes what it is about to hit. A reference taken out of the world (an item
picked up, a reference a script disables) wakes the bodies resting on it or
touching it, so the cheese wedges on a wheel fall when the wheel is taken.
A cell unloading (more than 64 references at once) wakes nothing.

## Constraints

An unskinned model whose bodies have constraints (hanging signs, cart wheels)
gets one rapier body per `bhkRigidBody`, joined by joints that keep their
limits.

Parsed and mapped: ball and socket, hinge, limited hinge, ragdoll, prismatic,
stiff spring, ball chain, and the malleable and breakable wrappers. A
breakable joint is removed past its threshold.

Skinned constrained models are not simulated (#95). Dead actors become ragdolls (see [Combat](combat.md#ragdolls)), falling from the pose they died in and thrown by the killing blow; a severed head is a ball of its own. Pre-placed corpses fall from the skeleton's rest pose where they are placed, because their `XRGD` pose is not decoded (#90). The crosshair's ray is cast against a ragdoll's bodies, so a corpse is picked where it lies.

## Carts

A cart tied to a horse is kinematic: nothing pushes it and it has no joints.
The tip of its pole is where the horse is, and the front axle and then the
back axle trail the path it took, followed in steps of 4 units so the frame
time does not change the way. The axles, wheels and pole come from the mesh
(`WheelFrontLeft`, `WheelBackLeft` and so on, and `FrontBar`); the body lies
with each wheel on the ground under it, the front wheels turn with the pole
and all roll by the distance gone. Its collision goes with it, and a player in
its way is moved aside, at most 12 units a frame.

- A horse that dies or is disabled leaves the cart standing (the opening's
  carts have their horses as enable parents, so those go with them).
- A horse moved more than 512 units at once takes the cart straight behind it.
- A tied cart that a script moves trails on from where it was put (more than
  64 units from where its trail left it).
- A cart cannot be tied to a horse that it pulls, itself or through others.
- A cart whose collision is not loaded waits; it follows the horse again when
  it loads. A cart that drives into another exterior cell is unloaded with
  that cell.
- Its horse waits too: a horse that draws a cart does not walk while the
  cell it stands in is not loaded, near the player or far (one whose cart is
  held, keyframed or fixed, or disabled does not wait). Otherwise, on a
  slow disk, the lead horse of the opening walked on alone, stayed at the
  height it had where it found no navmesh, passed over the trigger of stage
  20 and the ride stopped for good. TODO(unverified): what the original's
  horse does at a cell not loaded.
- A save holds the tie and the trail (`CART`) and the cart's placement. A
  tied cart is shown in the loaded cell it stands in, also when the cell its
  record places it in is not loaded (a load on the opening's road, where the
  cart is cells away from where it started).
- The horse does not move to the pole when tied, as the original moves it
  into place: the cart comes to the horse.

## Triggers

Volumes on the `COLL` trigger layers (`L_TRIGGER`, `L_ACTORZONE`, `L_GASTRAP`,
`L_TRAP_TRIGGER`) are sensors. While the player walks, and for every actor
run, entering or leaving one sends `OnTriggerEnter` or `OnTriggerLeave`
through the runtime to the reference and its aliases (see
[scripting](scripting.md#triggers-and-package-fragments)).

`XPRM` box and sphere references with an `XTRI` layer are built without a
model file: a sensor on trigger layers, a fixed box otherwise. Vanilla
interiors have 2388 of them. An activator's box or sphere with no `XTRI` is
put on `L_TRIGGER` (unverified).

## Doors and activation

A door's collision follows its open state, which the runtime journals, so
scripts and activation both move it. The leaves of a swinging door go with
their sequence and stay solid where they are drawn; the rest of the model
never goes. A leaf moving into a character lets them through until they
stand clear, and actors pass an open leaf. A model whose collision no
sequence moves is off while open and until `Close` has run out. See
[Load doors](load-doors.md#door-swing).

Activation picks use collision where the reference has it (clutter, doors),
and the render triangles otherwise.

## Unverified

These are listed in the crate docs:

- gravity 9.8 m/s², capsule radius 22, step height 32, max slope 50°;
- character mass 90 kg;
- the settle rules, the 128 bound and the 1024 bodies looked at a step;
- the friction of terrain;
- inertia from the shape around the authored centre of mass (ragdolls use
  the skeleton's tensor, everything else the shape's);
- whether the original sends a trigger leave when the trigger unloads;
- the joint mapping details (#95).

The swim depth, the dive angle, the speed of coming up (60 units/s), how
the water slows a fall, the climb of 24 units and what becomes of drawn
weapons are all unverified: no public source was found.

## Numbers

Headless walk over the real data on a Ryzen 5 9600X. Step is the player move
plus the world step. Measured before constraints were added.

| Walk | Step p50 | Step p99 | Colliders | Simulated bodies | Landscape cells | Collision resident after load |
|---|---|---|---|---|---|---|
| Bannered Mare | 256 µs | 0.90 ms | 614 | 245 | 0 | 8.8 ms |
| Whiterun streets | 261 µs | 0.71 ms | 785 | 116 | 7 | 11.2 ms |
| Tamriel 4,-3 | 117 µs | 0.56 ms | 1607 | 63 | 48 | 10.2 ms |

Those steps include a cell's clutter falling and settling at load. Idle in the
viewer, with nothing awake, the step is about 30 µs (p50).

The Mare's clutter, left alone, settles the same way on every run. The player
never went below the ground it stood on in any walk.

## Tests

```sh
cargo test -p sky-game --test it physics_real:: -- --ignored --nocapture --test-threads 1
```
