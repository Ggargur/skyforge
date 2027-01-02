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

- Edge links of kind 0 join meshes both ways. Kinds 1 and 2 are the two
  sides of a drop-down (xEdit names them "Ledge Up" and "Ledge Down"): a
  path crosses kind 2, from the upper triangle down, and never kind 1. The
  Creation Kit wiki ("Category:Navmesh", "Dropdowns") says an actor may
  jump down and that the AI does not weigh the height, so no limit is put
  on it. A walker near the player walks over the edge and falls; one with
  the navmesh only is put at the foot.
- Two meshes of one interior are also joined along a **seam**: outer edges
  on one line and one height, a triangle on each side, 32 units shared or
  more. The links need edges whose ends match, and 61 interiors of the
  masters have floors or stairs that only touch (Warmaidens, the Drunken
  Huntsman): without the seam a fighter upstairs found no way down.
  TODO(unverified): how the original walks there, and the limits.
- Meshes with non-finite vertices are rejected. Degenerate or huge triangles
  stay out of the lookup grid.

**Paths** are A* over triangles, bounded to 30 000 expansions, then
string-pulled through the crossed edges. Turning points are kept 24 units off
the corners they wrap.
While cells are still being read, as just after a load, a walk with no way
found waits and asks again instead of failing: the meshes between may be the
ones still to come.
A step onto a preferred triangle (the roads) costs half its length, so a walk
keeps to the road where that is at most about twice as long (Creation Kit wiki
"Category:Navmesh", "Preferred Pathing": lower cost; the half is
TODO(unverified)). Without it Hadvar left the road to Riverwood for the
shortest way and stopped under a stump's root that the navmesh passes beneath.
Where no loaded mesh has a preferred triangle (most interiors: 52 of the
masters' 1895 interior navmeshes have one) the search is unchanged.

## Packages

An actor runs the first package whose `PSDT` schedule allows the game time and
whose conditions pass, from this stack (CK wiki,
[Package Stack](https://ck.uesp.net/wiki/Package_Stack); scene and alias
packages lie above it):

1. its own `PKID` list, or its template's with "use AI packages";
2. the form list of its `DPLT` ("Default Package List"), or its template's
   with "use default package list";
3. the form list of the default object `PLST` ("Default Pack List",
   `DefaultMasterPackageList`).

Lists 2 and 3 are left out for an actor without a record (summoned or placed
at play: where its editor location is, is not known) and for one without a
`PKID` of its own that waits where it was put:

- its scripts have "ambush" in their name (25 placed actors);
- it has an activate parent (`XAPR`), which wakes it;
- it is linked without a keyword to a furniture: a Falmer's wall pod, a dragon
  priest's coffin, but also a chair. The master package's patrol branch would
  walk it out to that reference, and a patrol uses no furniture (CK wiki
  "Patrol (Procedure)").

The last two keep 502 more placed actors (of 7,174 without a package of their
own) where they stand. TODO(unverified): what the original does with a summoned actor's lists
and with an ambusher's.

`HasLinkedRef` chooses between the branches of the default packages, and so
do conditions on the package's own inputs (below): the default master package
patrols an actor along its linked references, guards at a `GuardMarker`,
follows a linked actor and sandboxes without a link. TODO(unverified): whether
an animal takes a chair or an idle marker where its sandbox package allows
them; no rule by race is applied here.

### Conditions on a package's own inputs

A branch can run on a data input ("Run on Package Data") or name one as a
parameter. Where the package is loaded, these are replaced by what the input
holds:

- run-on: a reference, the linked reference, the actor itself or an alias, for
  `GetActorValue`, `GetDisabled`, `GetDead`, `GetIsID`, `IsActor`,
  `IsLinkedTo` and `GetWithinDistance`;
- the input parameter of `IsLinkedTo`, `GetIsReference`, `GetDistance` and
  `GetWithinDistance`, likewise. `GetWithinDistance`'s distance then names an
  input too (TODO(unverified): read off the data, where every one of its uses
  in the packages' branches names a number input); the reference must be
  nearer than it (CK wiki "GetWithinDistance"). `GetIsReference` is how a
  `GroupMovement` package tells its members apart: the one in "Actor1" patrols
  or travels and the others follow him;
- `GetNumericPackageData`: the input's number, a bool as 0 or 1, else 0 (CK
  wiki "GetNumericPackageData").

Anything else stays unanswered, and a branch that needs it does not run: inputs
that are object types or lists, the other functions run on an input, and input
parameters of the other functions (`GetDetected`,
`GetWithinPackageLocation`...), and inputs that name "Self" as a parameter.

### Branches are asked again while the package runs

The tree's conditions are asked again at each look at the actor's packages
(every real second, staggered, and on `EvaluatePackage`). The CK wiki speaks
of a procedure "conditionalized out" while it runs
([Follow](https://ck.uesp.net/wiki/Follow_(Procedure))) and of a simultaneous
branch that a procedure made invalid by its conditions does not end
([Package Templates](https://ck.uesp.net/wiki/Category:Package_Templates));
how often the original asks is not said (TODO(unverified)).

- Another branch than the running one starts its procedure, with no package
  event; where both name the same place, the place is kept.
- The same branch goes on as it was: its phase, seat and patrol trail.
- A `Random` branch keeps the child it runs while that one can run.
- When no branch can run, what runs goes on (TODO(unverified)).
- A load asks the tree the same way: the save names the branch that ran.
- A package that told its end does not tell it again.
- TODO(unverified): a `Sequence` is still read as its main procedure, not
  run step by step.

So a guide (`EscortPlayerWhenNear`: escort while the player is within "Travel
if player is outside this radius", else travel) who sets out without the
player waits for her once she has caught up. In the masters 138 trees have
branch conditions; with the functions evaluated here, 44 of them can turn to
another branch: guides, followers told to wait, the default master package
(a link, a dead leader), group movement, `FollowAndKeepDistance`, use-weapon
range, hold-position by distance, patrols and hide-and-seek, and the civil
war's packages (by global, and its hold positions). The others depend on
inputs that do not change or on functions not evaluated.

A walk that fails on the way (the navmesh there not loaded) is asked again by
a travel and an escort: a travel after 2 to 4 seconds, twice as long after each
failure, up to 8 to 16 (TODO(unverified)). Meanwhile it is still on its way: a
scene that waits for the package goes on waiting, at most its 60 seconds
outside a fight (see [Scenes](dialogue.md#scenes)), and no `OnPackageEnd` goes out. A travel
whose place is near a reference that has moved since, as to one who walks about, sets out for
where it is now once it stands or its walk ends, without ending there (CK wiki
[Travel](https://ck.uesp.net/wiki/Travel_(Procedure)): done when the actor gets to the
location; TODO(unverified): when the original looks again). One that stands
short of its place (at the door on the way to it) looks again when its actor is
put elsewhere (a script's `MoveTo`).

### Where an actor stands when its cell loads

The place is that of the branch the tree runs, not of the main procedure: an
actor never moved, farther from it than the location's radius and a margin, is
put there as its cell loads. One that was away from it (it had gone elsewhere
in this game) is left where it is. A patrol whose "Start At Nearest?" input is set
has for its place the marker of its chain nearest where the actor was recorded
(when the first marker is in the actor's own space), so one standing along its
patrol is left there; the walk itself still starts at the first marker.
TODO(unverified): how the original places its actors at a first load.

An actor farther than the full radius from the player walks the navmesh without
collision, so no shut gate or locked door holds it. One running a package from
a default list therefore does not walk for it until there is collision under it
(the caged wolves of `CragslaneCavern01`, the spiders of `Harmugstahl01`). Its
own, alias and scene packages walk at any distance. A horse with a cart tied
to it is the exception ([Carts](physics.md#carts)): it waits for the ground.

An actor whose race has "Can't Open Doors" (CK wiki
[Race](https://ck.uesp.net/wiki/Race): skeevers, spiders, chaurus, dogs) opens
no inner door.

Packages are re-evaluated every real second, staggered, and on
`EvaluatePackage`.

- The procedure comes from the `PKCU` template's tree. Branch conditions pick
  the branch (Stacked, Sequence, Simultaneous, Random).
- The location and target come from the data inputs the main procedure reads
  (`PKC2`).

A change sends `OnPackageChange` and `OnPackageStart` to the actor's
scripts, and `GetCurrentPackage` answers. `OnPackageEnd` goes out once when a
travel or an escort arrives (the actor stands at the package's own place, not at a door on
the way to it nor where it gave up) or a patrol that does not repeat reaches
the end of its chain; a package of another procedure, whose end is not told
apart, ends when it is changed (unverified). "Once" holds while the actor is
run: one whose cell unloads and loads again starts, and may end, its package
again. A patrol whose start is in another space walks to the load door toward
it, as a travel does; along its chain a marker behind a door is not followed.
Each runs the package's
[fragment](scripting.md#triggers-and-package-fragments) first.

### Packages from quest aliases

An actor in an alias of a running quest also has that alias's packages
(`ALPC`). The order, first tried first, is the CK wiki's "Package Stack": a
scene's package, then the alias packages with the higher quest priority first,
then the actor's own. Equal priorities are taken by quest FormID, two aliases
of one quest in the quest's alias order (both TODO(unverified)). Their
conditions and their "reference alias" locations and targets name the aliases
of the quest that gave them.

An alias also puts its actor in factions (`ALFC`), which count for membership
and for who fights whom. Factions that aliases gave two actors and that hold
each other as ally or friend win over an enemy pair of their own factions: the
opening's `MQ101TemporaryFriendsFaction` keeps the Imperial and Stormcloak
riders from fighting. So does such a faction that an alias gave one of them
and the other holds itself, if it is its own ally or friend (Helgen's archers
have the truce from their base records, Ralof from his alias). This precedence is read off the data's intent
(TODO(unverified)).

The runtime keeps who fills which alias, so `ForceRefTo`, `Clear`, quest start
and stop and a loaded save change the list without a scan. Nothing of it is
saved beyond the aliases.

At a new game this is why Jarl Balgruuf holds the place `MQ103` (priority 81)
gives him rather than the throne `DialogueWhiterun` (30) gives him. While
`MQ102` (82) runs, its packages have him on the throne again. This follows
from the data and the order above; it has not been compared with the running
game (TODO(unverified)).

### People an alias or a scene sends

An actor given a package by an alias or a scene is read and kept even when his
cell was never shown (`crates/game/src/live/sent.rs`): Iddra, whose record is
in Kynesgrove's inn, stands on the road at `MQ106` 50 without the inn being
entered. Only who entered or left an alias since the last frame is looked at,
all of them once after a load; they are read on a worker and taken in four a
frame. The runtime, and so a save, hears of one only once he is in a shown
cell. One disabled, or sent where the player looks, stays at home until his
turn offstage takes him there. One no alias and no scene gives a package any
more, whom the runtime was never told of, goes home. One whom the runtime has
short of his package's place after a load, saved on his way there, sets out
again, as does one a script moves while he is away. Nobody offstage in a cell
still being read sets out until it is in.

### Aliases of a scene's package

A package a scene gives names the aliases of its owner quest (CK wiki
"Package (Form)": an owner quest lets a package use that quest's aliases as
data inputs). Its "reference alias" locations and targets are bound when it
is given, and its conditions name that quest's aliases. In the masters 492 of
the 3496 package actions have such a place or target (277 of them a `Travel`).
When one of those aliases is filled or cleared while the package runs, the
package is read again and its procedure starts anew, with no package events;
an empty alias stands for the editor location, as in an alias's package (both
TODO(unverified)). Nothing of it is saved: a load gives the package anew.

The conditions of a scene's package are asked once, when the action starts,
and it stays the actor's until the action ends (CK wiki "Scenes Tab"): in
Helgen's keep Hadvar's package to pull a lever holds while the gate is shut,
and he does not turn to his alias's patrol, out in the worldspace, once it
opens. The answer is kept with the action: offstage it is the same one, it
holds when the package is given back, and it is saved (one not asked before
the save is asked after the load). TODO(unverified): that the original
keeps the answer the same after a load and for an actor offstage. A scene's
package waits for no arrival once its actor is dead or disabled: the action
counts as complete (CK wiki "Scenes Tab", "Edit Actor Flags"). Nor does one
refused by its conditions wait: it is never run (TODO(unverified): the
original's rule). An actor the AI has not taken up (never loaded) is given
none, so a scene waits the whole time for him. In the masters
617 of the 3496 package actions give a conditioned package first. Which of
a stack of several (54 actions) is given is still the first. An actor two
scenes gave packages runs the later one, and the earlier one again once the
later lets go (TODO(unverified)).

A scene's package leads through load doors as an actor's own does, on screen
and off: where an actor's place is chosen, it is tried before the alias and
own packages, at any hour, when its conditions pass. An actor offstage that
reaches the place of its scene's `Travel` package is reported to the scene as
arrived. So Borri comes out of High Hrothgar to teach Whirlwind Sprint. Not one
whose package has a greeting or an act still to give: at Kynesgrove the
innkeeper already stands on her mark while the traveller's cells load, and is
not done until she has run and spoken.

Not yet: the override package lists of an alias (`SPOR`, `OCOR`, `GWOR`,
`ECOR`), location-alias places, alias targets of an actor's own packages, and
the load doors toward a place only an alias or scene package names (they are
known once the space they are in has been read). An actor of a cell never
read is not moved by a scene's package either.

## Procedures

| Procedure | Behaviour |
|---|---|
| Sandbox | Wander to random navmesh points in the radius and idle; sometimes use a free marker it is allowed |
| Travel | Go there; after a reference that has moved |
| Sleep, Sit, Eat, UseIdleMarker | Take a free marker (the furniture the package names, as its place or its target, wherever it stands and whatever its marker; else the nearest within the radius), walk to its entry, take the pose |
| Follow | Follow the target |
| Activate | Walk up to the target and activate it, once (below) |
| Patrol | Walk linked-ref chains: wait at idle markers, go round loops, walk back from the end when repeatable. With "Static Pathing?", straight from marker to marker (below) |
| Wait and others | Go to the location and stand |
| Escort | Go to the place at the package's preferred speed (CK wiki "Package Flags": it holds for the whole package; a walk without the flag), turning to wait while the one escorted is farther than the package's "Distance to Wait for Player" (CK wiki [Escort](https://ck.uesp.net/wiki/Escort_(Procedure)), `EscortWaitDist`), until 64 units inside it (TODO(unverified)); waiting does not count as arriving, and once there he stays. Arriving completes it (the same page): `OnPackageEnd` goes out then, and none when it is taken away on the way. One that fights by its place arrives when the fight is over |
| Flee, UseItemAt, Dialogue | Minimal |

What a sandbox is allowed comes from its data inputs (CK wiki "Sandbox
(Procedure)"): "Allow Sitting" the sit and lean markers, "Allow Idle
Markers" the idle markers, "Allow Sleeping" the beds, and "Allow Special
Furniture" everything with the keyword `FurnitureSpecial` (168 of the
masters' 515 `FURN` records: forges, grindstones, thrones, levers), which
590 of their 2889 packages with a sandbox turn off. The templates spell
the names with and without spaces; both are read.

**What is played on an idle marker.** The marker (`IDLM`) lists idles
(`IDLA`): one at random, or each in turn with "Run In Sequence" (`IDLF` bit 0),
its idle time (`IDLT`) between two; "Do Once" (bit 2) plays each once (CK wiki
[Idle Markers](https://ck.uesp.net/wiki/Idle_Markers); bits from xEdit). Each
`IDLE` plays its event on actors of the graph it names, when its conditions
pass, and the graph gives what it holds (broom, book). One that loops goes on
until the actor leaves, which plays what the idle tree gives `ActionIdleStop`,
or `ActionResetGraph` when the graph does not take that (a sleeping scrib).
One staggered, felled or bleeding out in its idle is out of it already and
is told neither.
A sandbox does not look at markers "Ignored by Sandbox" (bit 4). Only actors
near the player play, and none starts an idle in a scene
(`crates/game/src/marker_idles.rs`, with what is unverified).

A sandbox that allows sleeping sleeps at night (1213 of those 2889 do:
738 as "Allow Sleeping", 25 as "Allow Sleeping*", 450 as "AllowSleeping").
The night starts between 19:00 and 1:00 and lasts 6 to 10 hours (the game
settings `iSandboxSleepStartMin`, `StartMax`, `DurationMin` and
`DurationMax`: the CK wiki's defaults, as the masters set none; a load
order's `GMST` replaces them). Each actor draws it from its own id and the
date of the evening, so nothing is saved and a load in the night wakes
nobody. In it the actor goes to the nearest free bed of its sandbox that
is no one's, its own or its faction's (CK wiki "Sandbox (Procedure)",
"They check ownership"), lies there until the night is over and gets up.
With no such bed it goes on as by day; after three failed walks to one it
does one other thing before it tries again. A sandbox
"in cell" says no radius: its bed is looked for in the whole cell (its
chairs and idle markers still within 128 units, #514). A `Sleep` procedure (a package
with hours of its own) is as before. TODO(unverified): the original's
draw, and what it does with no bed; chairs and idle markers do not ask
who owns them yet.

`Activate` (CK wiki "Activate (Procedure)"; of the 138 packages with one in their tree
the 58 whose main procedure it is, the others run a later one) walks the actor to
the target's pivot and, within 180 units of it over the floor and in height,
activates it with himself as the one who does it, by the way activation takes
for anyone (`OnActivate`, activate children, a door swings), then
`OnPackageEnd` goes out. Farther than that nothing is activated. Whether he did it
is saved (`AIPR`), so a load neither repeats nor drops it. Not done: the same for
a scene's package (it comes back only after he has looked at his own packages, so
he activates again), a tree that activates several things in turn
(`ActivateInSequence`: only the last is), the count input above 1, targets given
as an object type. TODO(unverified):
the reach, that a disabled target is not activated.

A patrol whose "Static Pathing?" input is set (the template
`PatrolStaticPathing`; 30 packages of `Skyrim.esm`, the opening's cart horses
and riders among them) is not searched on the navmesh: it walks the line from
marker to marker, a walker without collision taking its height from that line,
and it is at a marker in plan view. Blocked, it keeps walking into the way
until that is free. The road's markers call for it: several of the opening's
stand in holes of the navmesh, and one hangs 150 units above the ground.
TODO(unverified): that this is what the input does (the CK wiki's "Patrol
(Procedure)" lists it without a description), and what a blocked one does in
the original.

## Actors that come up and talk

A `ForceGreet` package (CK wiki
[ForceGreet (Procedure)](https://ck.uesp.net/wiki/ForceGreet_(Procedure)),
[ForceGreet (Package Template)](https://ck.uesp.net/wiki/ForceGreet_(Package_Template));
454 packages) has its actor wait as the rest of its tree says until the player
is in the trigger location, walk up and open the conversation with the
package's topic. It is done when that line was said and the player has left
the talk. The rule is read off the template's branch conditions
(`sky_game::force_greet`): where the player must be, how close the actor
comes, whether it must have detected the player, and the branch's other
conditions. A tree without a trigger condition (the Orc strongholds' guards)
takes the procedure's own topic and trigger inputs. The walk to the player is
the template's, not the procedure's: where the tree asks no distance
(`ForceGreetFromSitting`: a jarl on his throne, a carriage's driver,
Paarthurnax; the strongholds' guards) the actor speaks from where it waits,
and one on furniture stays on it. One that did get up to walk goes on from
where the walk ends, however it ends: it is not put back on its marker.

The talk opens the way an arrest's does (`Runtime::set_opening`,
`Session::update_greetings`). One actor comes at a time, the nearest, so no
crowd stops the player. It does not come while the player talks, is in a fight
or in the air, is moved by a cart or a script, or is under arrest; nor does a
dead, bleeding, sleeping or fighting actor, nor one a playing scene holds
(unless the scene gave it the package). A scene holds an actor while its
current phase has a line, a package or a timer for him; turning the head is
not one, so Arngeir greets the player while the Greybeards' scene waits for
that talk (TODO(unverified): the original's rule). It gives up when the player leaves the
trigger, and, to try again later, when its walk ended with it no nearer a
player who has not moved. An actor with nothing to say for the topic does not come, and its
package stays. A talk the player starts finishes the package too when the
topic was in it. An end already told is in the AI's saved memory, so a load
does not greet again; who is on the way is not saved. A scene that gave such a
package waits for the greeting. After a talk the actor waits 3 seconds before
it may come again (`fAIForceGreetingTimer`).

A package whose topic is the subtype HELO asks for the actor's greeting, so a
blocking branch with a valid start comes before the plain hellos, as it does
when the player starts the talk (CK wiki
[Dialogue Branch](https://ck.uesp.net/wiki/Dialogue_Branch)): Irileth's quest
hello in Dragonsreach, not a passer-by's. 30 packages of the masters name it.

A package flagged "Weapon Drawn" (`PKDT` bit 23; CK wiki
[Package Flags](https://ck.uesp.net/wiki/Package_Flags): the actor has its
weapon out during the package) has an armed actor draw while it runs it,
657 packages of the masters. It is left to the act of a package that has one
(a `UseWeapon` draws by its order), and not done on a seat. TODO(unverified):
that fists and spells stay away, and that the weapon goes away once the
package ends, as after a fight.

A fight that got an actor off a marker (a seat, a bed) ends with its
procedure starting over, so that it walks back rather than appear on it.
A running actor goes with the shown cell it is in, not the one it was
added in.

TODO(unverified): the states above in which nobody comes, which of several
comes first, the distance where the one a tree asks for is 0 (200 units), how
far above
or below the player one speaks (128 units), and that a package once greeted
stays done while it is the one chosen. Not done: actors on horseback (the
player does not ride), "Once Per Day", the CK wiki's notes on topics of more
than four lines and on actors with an alpha below 1.

## Shouts by order

A package whose main procedure is `Shout` (CK wiki
[Shout (Procedure)](https://ck.uesp.net/wiki/Shout_(Procedure)): go to the
location, use the shout at the target, done when it is over) has its actor
walk there and turn to the target (`sky_ai::act`); the game then draws
breath, shouts and ends the package (`sky_game::combat`). The scene that gave
the package waits for that. The actor uses the shout the package names
whether it has it or not: in the masters no NPC but test ones is given
`MQ105PhantomFormShout`, and none Clear Skies or `MQ105WhirlwindSprintShout`,
which these packages name. All its words are used, its voice must have
recovered, and with `HoldWhenBlocked` it waits while someone else stands in
front of it, nearer than the target. A fight, death, paralysis, a talk or
another package breaks it off, and it starts over after; once the shout went, the
package is done instead. A save made before the package's end starts it over.

This is what `MQ105` needs: the phantoms Einarth, Borri and Wulfgar shout up
(`0002F2D9` to `DB`), Arngeir's Clear Skies (`0007A4CC`) and Wulfgar's
Whirlwind Sprint (`000C3A12`).

TODO(unverified): that the breath takes `fAIShoutMinAimSeconds`, that the
package is over one second after the shout, and that the order waits for the
voice.

A dragon's tree that hovers and shouts once (`ShoutFromHover`: Alduin over
Sahloknir's mound in `MQ106`, and `MQResurrectDragonScene`) shouts from the
air: it is ready once the dragon hangs over its place (`Ai::set_hovering`),
whichever way its body looks, for the tree sets `JustHeadtrack`; the body
turns to the target all the same (TODO(unverified)), and the package is done
after the one shout, though the template repeats (TODO(unverified)). Not
done: the trees that shout more than once from a hover (`MQ101`'s attack,
`MQ206`), from an orbit, a perch or between two walks.

## Casts by order

A package whose main procedure is `UseMagic` (CK wiki
[UseMagic (Procedure)](https://ck.uesp.net/wiki/UseMagic_(Procedure))) goes the
same way: to the location, turned to the target, then the spell for the cast
time, the cool down, and so on until it has cast as often as asked. The package
is then done; the `UseMagicRepeat` template never is. A spell named as a form is
cast whether the actor has it or not, and no magicka is spent. The actor raises
its hands for magic first and lowers them after.

With `HoldWhenBlocked`, no cast begins, and a stream stops, while someone else
than the target is in the line of the cast or within 10 degrees of it, as far
as the spell reaches (`fAIAimBlockedToleranceDegrees`, CK wiki
[FAIAimBlockedToleranceDegrees](https://ck.uesp.net/wiki/FAIAimBlockedToleranceDegrees)).
This is how practice stays practice. The College's students cast real Flames,
Sparks and Frostbite at a marker, and their packages set `HoldWhenBlocked`;
`MG01`'s teaching spell is a copy of Firebolt whose effect lacks the Hostile
flag. No crime comes of a cast, since none is the player's.

The casts made are not saved: after a load or a break (the same as a shout's)
the count starts over. A package already done stays done.

TODO(unverified): that the cast time is the charge of a spell that is let go
(never less than the spell's own) and the whole of a stream (an NPC's usual
stream when 0); that a most below the least means the least, and 0 casts one;
that a broken-off stream does not count; how long raising and lowering the
hands takes (one second here); and what becomes of one a spell already flying
meets (it is a hit like any other). Not done: a spell given as a type ("Spells:
Range Target", 4 of the masters' 74 `UseMagic` packages: J'zargo's practice,
Ancano at the Eye, Ildari, a College change-of-location one).

## Attacks by order

A package with a `UseWeapon` procedure (CK wiki
[UseWeapon (Procedure)](https://ck.uesp.net/wiki/UseWeapon_(Procedure))) goes
the same way. In the masters' templates it sits beside a `Travel` to the same
location, which says where to stand. The actor draws the weapon it holds that
fits (melee, ranged, any, or the one named; without that one, whatever it
holds) and swings or shoots at the target,
in volleys of the number asked, with the pause between them when the package
sets `VolleyFire`, for good (`RepeatFire`, or a branch of the tree that repeats
when complete, as in `UseWeaponMultiTarget`) or for so many volleys, after which
the package is done and the weapon put away. A dead target ends it too. A
weapon stays out if a fight breaks the practice off. NPCs use up no arrows.

Practice is no attack and no crime. With `DoNoDamage` (91 of 116 packages) the
blow or arrow takes nothing off and starts no fight, an arrow passes everyone
but the target (and sets off no explosion), and the target hears `OnHit`. Without it the blow is as any
other; the target fights back only with `AllowCombatStart`. With `AlwaysHit`
the target is hit even if the arrow stops elsewhere. None of it is the
player's, so no crime comes of it. With `HoldWhenBlocked` (82) nobody walks
into it: the actor waits while another than the target is in the line to it,
within 10 degrees (`fAIAimBlockedToleranceDegrees`), or in the half circle
before the actor of radius 250 (`fAIAimBlockedHalfCircleDistance`, CK wiki
[FAIAimBlockedHalfCircleDistance](https://ck.uesp.net/wiki/FAIAimBlockedHalfCircleDistance)).

TODO(unverified): that 0 shots or volleys mean one; the seconds a swing takes
(the blow is timed, not read from the clip); that the line and the half circle
are judged on the ground, among those within a body's height with no wall
between; how far a blow reaches a thing; that a dead target ends the package.
Not done: a creature's own weapons ("Weapons: None": wolves, Dwarven spiders,
the dragons), `AimWithoutFiring` (one package), `CrouchReload` (set by none),
`BlockPercent`, the headtracking, the other targets of `UseWeaponMultiTarget`
(the first is used), and the templates' `Find` and `Acquire` of a weapon the
actor does not hold.

## Lines by order

A package that only walks and says (the `Say` template's tree and the
packages made from it; CK wiki
[Say (Procedure)](https://ck.uesp.net/wiki/Say_(Procedure)): a line without
the dialogue menu, done when it is spoken) goes the same way: the actor walks
to its place, turns to the target and says one line of the topic to it, with
the response's fragments, and the package is done when the line is over. In the
masters five packages are made from the template (`00021EBD`, `0002C438`,
`00101006`, a follower's goodbye, `00104FD6`, `02013013`). The one of them
aimed at "Self" (`00104FD6`, the soldiers' cheer) is left as before: it only
walks. So are the trees that say among other things (the children's games, the
city guards' warnings, `SayToPlayer`, a Dawnguard den's). `FinishSpeaking`,
`LookAtTarget` and `ForceSubtitle` are not read.

## Riders and horses

A placed actor's `XHOR` link is its horse (xEdit names it "Horse"; three of
`Skyrim.esm`'s have one: General Tullius, Hadvar and Elenwen). Package
templates such as `Travel` and `PatrolStaticPathing` have a bool input "Ride
Horse if possible?" (spelled `RideHorseIfPossible` in some). While the running
package sets it and both actors are run, the rider is on the horse at once: the
horse walks the rider's procedure at its own speeds in place of its own
package, the package's conditions, events and fragments stay the rider's, and
the rider stands where the horse stands, so both set off the same triggers.
The rider gets off, on the horse's left, when its package stops asking. Either
one fighting, riding a vehicle (`SetVehicle`), getting up, gone (disabled,
dead, unloaded) or moved by a script also ends it. Once it can ride again it
is on the horse at once, from any distance (after a fight, say). A script's
move of either one, while the rider's package asks for the horse, keeps the
rider off until that package changes, whether it was in the saddle then or
not; a save keeps that (`AIPR` version 3), and the rest follows from the
package and the reference. A move by the game itself (hours passing at once)
takes the horse with its rider, within one space, and a ridden horse is not
sent after its own package. A horse ridden off a furniture marker gives it up.

The rider's root is drawn at the `SaddleBone` of the horse skeleton, as the
clip the horse plays has it, facing as the horse does: the rider clips hold
the body at the root. The human graph's `HorseEnterInstant` puts it into
`HorseRider_State`, whose gaits (`horse_rider/walkforward.hkx` and so on) pair
with the horse's clips of the same names, each pair of one length; getting off
is `HorseExit` then `HorseExitOut`.

TODO(unverified), none compared with the running game: that the original puts a
rider in the saddle without a mounting animation; that the horse takes the
whole package (a rider takes no furniture from the saddle, and stands while it
talks); the side it gets off on. Not done: the player on a horse, mounting by
activation, mounted combat. A mounted actor has no capsule in the collision
world.

## The player, driven

`Game.SetPlayerAIDriven` flags the player as run by the AI, so that packages
run on it (the Creation Kit wiki's page, read as a web search's excerpt).
The player is then run by an AI of its own (`game/src/ai/player_drive.rs`),
with the packages of its quest aliases and of scenes, their conditions and
their start, change and end fragments. It shares the navmeshes and the
furniture with the actors' AI, and is not one of its actors: it is drawn,
fought and sensed as before. The camera turns with the body as it walks and
the look stays free. A script's move carries the walk along; a vehicle, the
player's own use of furniture, flying (F1) or death stop it, and death
clears the flag. The walk is not saved: after a load the package is chosen
again from where the player stands, so its start fragment runs again.

`MQ101` is the case this was built on: its scene walks the player into the
line, and from stage 95 `MQ101PlayerToChoppingBlock` walks it to the block.

**Furniture.** Once a package has the player on a marker, the walk ends and
the player takes the furniture as if it had activated it: its graph plays
the enter clip, the package's end fragment runs, and when it has sat down
(as for the actors) it activates the furniture, so the furniture's scripts
hear it. It gets up when its own graph raises `IdleFurnitureExit`. While
such a seat holds the player after the scripts handed it back (the opening,
stages 140 to 160), saving is refused: neither the pose nor the animation
events the scripts wait for are saved. A load before that walks the player
there again. On the block the chain is: stage 95, the block's script (98),
the scene (100). Alduin, enabled then, flies in and lands on the tower, the
next scene sets 120 to 150, the player's clips 145 and 160, and it stands up
beside the block. From there Ralof can be followed into the tower (stage 30
of `MQ101DragonAttack`): scene phases whose start conditions fail are
skipped, and his travel packages ignore the dragon.

TODO(unverified): that the walk's package counts as ended when the player
takes the furniture, that the original saves in the window above, and the
view from a lying body (the camera stays at standing eye height). Not done:
the player's own `NPC_` packages are not read, so with no alias or scene
package it stands; a package that changes while the player is on furniture
does not get it up; it walks through other actors; its walk follows no door
into another space.

## Furniture

**Activated furniture.** The default processing of activating furniture
(CK wiki "Activate - ObjectReference") is to use it. For the player it is
[`DefaultAction::UseFurniture`]; for anybody else, from a script's
`Activate` or an `Activate` package (41 of the masters' `Activate` packages
name furniture outright: sawmills, levers, woodpiles, sconces,
MQ101's two sitters), the runtime hands the pair to the host
(`take_furniture_uses`), and the actor takes a free marker of it
(`Ai::use_furniture`): there already, it takes the pose; else it walks to
the entry. It holds the marker until its package changes, until the
furniture's clip leaves it standing (a lever, a pull chain), in a sandbox
for the time it gives any marker, and a follower only while who it follows
is within its follow radius.
Nobody is seated who is dead, disabled, in a fight, riding, restrained,
without a package or in a cell not loaded, nor on furniture that is
disabled or has no free marker. `BlockActivation` on the furniture stops it. Nor is anyone seated on the
`AFNP` furniture below (levers and pull chains such as MQ101's): the idle
tree picks no pull for the chains, and Hadvar stayed sitting at one with
the keep behind him. They are activated and nobody moves onto them, as
before (#514).
A save keeps one still on his way, and whether he has sat down on it, so
that the activation is not heard a second time, also when his package or
branch changes before he sits (`AIPR` version 6). One with a package that
walks to markers of its own (`Eat`, `Sleep`, `Sit`, `UseIdleMarker`,
`Patrol`) leaves a lever it was told to pull once its clip is over, too; a
patrol then starts from its first marker again. TODO(unverified): where the original
takes one who activates from far away, when it gets him up again, and
whether `Interaction Keyword` holds back a script.

`FURN` markers come from the model's `BSFurnitureMarkerNode`: offset, heading,
sit/sleep/lean type and entry bits. `IDLM` idle markers are included. Each
marker tracks who holds it.

The `FURN` record narrows the model's markers. Only the markers its `MNAM`
flags are used, and each marker entry's `NAM0` disables entry points. For
example, `CommonChair02L` can only be entered from the left, and a bench
against a wall uses one seat.

**The side it is entered from.** A marker allows every side its entry bits
name (less those the `FURN` record disables), not only the first. The actor
takes the allowed side whose entry point is on the navmesh and nearest where
it comes from, so a bed against a wall is entered from the free side and a
chair from the side the actor walks up on. The side is kept while the actor
holds the marker: the enter and exit clips, `IsFurnitureEntryType` and the
spot it is put back at when it gets up all follow it, and a save keeps it
(`AIPR` version 2). Which side the original picks is unverified; the rule
above is the simplest one that never sends an actor into a wall.

A package that names its furniture (a bed as its target, a cot as its place)
uses it wherever it stands. A `Sit` package naming a cot lies on it: the
Temple of Kynareth's wounded rest that way.

An actor on a marker keeps it when its package changes, and stays on it when
the new package's procedure takes the same seat (the carriage driver's
greeting package, chosen once the player sits behind him). One that goes
elsewhere lets the seat go as it gets up.

**Where the root goes.** Each furniture clip holds the body at some height
above the root, so the root rises only by however far the marker stands above
the height of the clip the graph plays. Before the clip is known that is the
standard height for the use (sit 34, sleep 37.1, a census of vanilla markers).
As the enter clip starts the driver measures its last frame, and once the
actor holds the pose the clip that holds it: the pelvis bone of
the Havok skeleton, posed by the clip and composed up to the root
(`sky-game::pelvis`, cached per clip, the skeletons read when the cell's AI is
read). The clip holds the seat `pelvis - 5` above the root for a seat and
`pelvis - 16` for a bed (the standard chair and bed clips hold the pelvis 5 and
16 above their markers); the marker's root is then `max(0, marker height - held)`
above the floor (`FurnitureSet::hold_height`). The carriage driver's idle
(`carttraveldriveridle`, pelvis 134 above the root, the cart's bench marker 132
above the cart) needs no lift, so he sits on his bench; at the standard
height he was drawn 98 up, through his whole enter clip. Of the human graph's
enter events that reach a held pose from standing on a fresh graph (39 sent),
all but one (`IdleCarryBucketFillEnter`, not a seat) end their clip within 4
units of the pelvis height of the clip that then holds it. The bar stool's own clip (54.7, marker 49.4)
likewise needs none (its user stood 15 up), while a chair clip on a higher
marker (a child's, or an actor whose graph has no stool clip) is lifted by the
difference. An actor's scale scales the height. The learned height stays with
the marker while its user holds it, through a new reading of the cell, and
goes back to the standard one when the user lets go, so the next user starts
at the standard height. The player's seat follows the same rule, by the clip
its own graph plays. A bedroll's marker never
learns one: its clips hold the pelvis 18.6 or 21.1 above the root, which the
16 of a bed does not fit, and its root is on the ground already. The 5 and 16
and the rule itself are measured on the vanilla clips and unverified against
the original (#105).

**The animation comes from the idle tree** (`IDLE` records under
`ActionActivate`), not from a table (#140). Its conditions test:

- the marker's type (`IsFurnitureAnimType`);
- the side the actor enters from (`IsFurnitureEntryType`);
- the furniture's keywords (`isBarCounter`, `isCookingSpit`,
  `FurnitureCounterLeanMarker`);
- how far the actor is in sitting down (`GetSitting`, or `GetSleeping` for
  beds).

Outside the idle tree (dialogue, perks such as Night Thief, package
conditions) the runtime answers the furniture functions from the AI, told
every tick (`AiDriver::tell_furniture`): an actor on a marker (and the
player) has its marker's type and the side it entered from and reads
`GetSitting` 3 on a chair or lean marker, `GetSleeping` 3 on a bed; one on
none reads 0. `GetSitting` 2 and 4 (getting in and out) are not told: the
AI snaps the actor to the marker and the animator plays the clips (#256).

In the Bannered Mare this picks:

| Furniture | Enter |
|---|---|
| Chair | `IdleChair{Side}Enter` |
| Bar counter | `IdleBarCounterEnter` (lean) |
| Bar stool | `IdleStoolEnter` |
| Bench at a table | `IdleTableEnter` |
| Bed | `IdleBed{Left,Right}EnterStart` |
| Cooking spit | `IdleCookingSpitEnter` |

Siblings are walked in load-order insertion order: an idle a later plugin
adds goes in front of the sibling it names. Condition functions that
`sky-conditions` does not evaluate read 0 during the pick, so the torch and
pick-up groups listed before the furniture groups are skipped. Both rules
are unverified.

An actor asked to sit again while its getting-up animation is still fading
out waits for the fade to end, at most 1 s. Otherwise the furniture state
machine would resume in its exit state.

One who fights or flees leaves by the idle picked under
`IsExitingInteractionQuick` ([Combat](combat.md)).
`seat_fight_real` follows a fight from a chair, a bed, the counter, a wall
and a forge.

**Markers that ask a keyword.** A marker entry's `FNMK` names a keyword.
Such a marker takes only an actor that has it (on itself or its race), and
an actor that has it takes no other marker of that furniture
(`FurnitureSet::suits`). In the masters only the two executioner's blocks
have one, and the idle tree asks the same keywords, so the rule is read from
the data and unverified. The victim's idle has an enter and no exit; such a
pose is left with `IdleForceDefaultState`. The player takes no marker that
asks a keyword.

**Furniture the player does not animate on.** A base with the keyword of the
default object `AFNP` (xEdit's `DOBJ`: "Keyword - Activator Furniture No
Player"; the masters have 7 such bases, levers and pull chains) does not take
the player: activating it runs its scripts and activate children, and he stays
as he is. Actors use it as any furniture when their package has them sit;
activating it does not seat them (above).

**Sitting down does things.** An actor on its marker activates the furniture,
so its scripts get `OnActivate`; one whose activation put it there has done so
already and does not again. A clip that raises `KillActor` kills the
actor playing it, with no killer, and one that raises `Decapitate` takes its
head off unless the actor is essential or protected (`ai/seated.rs`). That is
how Helgen's first execution runs: the headsman, the captain and the prisoner
sit on the block, its script makes the first two dependents of the prisoner
and plays `IdleExecutionerChop` on him, and his clip cuts off his head.

## Locomotion

- Within 4096 units of the player an actor walks a `sky-physics` capsule with
  the speeds of its race's movement type (`NPC_Default_MT` for the people,
  `Wolf_Default_MT` for a wolf; see
  [Locomotion pace](actors.md#locomotion-pace)), corrected by the pace of the
  clips its graph plays when the game tells it one, within a quarter of the
  gait's speed either way (`Ai::set_pace`). The pace lapses after half a
  second.
- The movement type changes with what the actor does
  ([`AiActor::movement`](actors.md#movement-types)): the combat type while
  the game has it fight (a giant runs at `GiantCombatRun_MT`'s 415 only
  then, and on a package at its default type's 62), the sneaking or
  swimming type for the stance `Ai::set_stance` gives, where its race has
  one.
- It turns at its movement type's rates ([`MOVT`
  `SPED`](actors.md#movement-types)). Turning on the spot, its way behind
  it, is not counted by the rule that gives up on a walk that gets nowhere.
  Too fast for its rate to bring it to the next corner, it slows into the
  bend. TODO(unverified): how the original takes such a bend.
- Further away it slides along the navmesh and ticks every fourth frame.
- A walk is over in the tick the body gets within its tolerance (48 units
  across at the least): the procedure takes what follows then (the next
  patrol point, the idle), near or far. So a save, made between ticks, has
  nobody still on its way to where it already stands, and the loaded game
  goes on as the running one does. A marker reached is held in that tick
  too. Follow, escort, use item at, dialogue with someone and flight from
  someone (no place to flee to) judge by the distance to their target at
  each tick instead.
- Walkers near the player step around each other.
- An actor that sinks 128 units under its navmesh is put back.
- A path corner counts as reached within 24 units across and 64 units in
  height, so a corner on the floor above is not skipped from below.
- A path can end short of its goal (one off the navmesh). At its end the
  actor stands until the stuck rule gives up; it used to step over the
  point and back, walking on the spot (issue #346). A path that ends within
  the goal's tolerance is walked on until the actor arrives.
- A goal off the loaded navmesh (512 units or more away, in a cell not
  read) is walked toward. The navmesh info map (`NAVI`) says which navmesh
  leads to which over the whole world, with a preferred merge counted at half
  its length: the way over it to the navmesh nearest the goal, among those
  the walker's leads to, is found, the whole loaded mesh is searched, and the walk goes to the reached point
  furthest along that way. At its end a new way is asked for, and these ends
  count as no failure. Hadvar so takes the road past the Guardian Stones to
  Riverwood, where the point nearest the goal would have led him east.
  Without an info map (or a way in it) the walk goes to where the loaded mesh
  comes nearest the goal. After a search that found no way, the actor waits
  a second before its next for a goal near the failed one (a follower at the
  end of the mesh would search it every frame). Only a goal in the actor's own space is walked toward this
  way, judged by where the reference is now: an interior's coordinates are no
  place in the worldspace, and one who follows somebody gone indoors stays
  where he is. TODO(unverified): that the original plans long walks this way.
- A walker that stalls twice on one walk asks for a path through the middle
  of each navmesh edge instead of the one pulled tight round the corners:
  what stands at a corner can reach into the navmesh (the pillar of the
  stairs in Helgen's tower held Ralof there). With that path it first steps
  back and aside for 0.7 s, to one side after the second stall and the other
  after the third, keeping its heading and not leaving the navmesh: one
  wedged on something the navmesh does not know of would walk straight back
  into it (rubble held Hadvar on Helgen's street). An escort whose walk fails
  all the same waits a moment and tries again. All of this is unverified.

**Stairs.** The capsule's autostep fails on steep stairs at walking speed
(the Bannered Mare's are 21 units high per 16 deep). When a walker is
blocked, it steps up onto the next tread if all of these hold:

- the tread is at most a step height above its feet;
- the navmesh is there at that height;
- there is room above its head.

This stands in for the original's character controller and is unverified.

**Inner doors.** Doors without a teleport are not in the navmesh door list,
and a closed one blocks the path with its collision (an open one's leaves
do not stop actors, see [Load doors](load-doors.md#door-swing)). A walker whose next
stretch goes through a closed, unlocked door opens it:

- through the runtime's activation when scripts run;
- otherwise by turning the door's collision off.

A door an actor opened closes again after 3 s with nobody within 128 units.
Locked doors stay shut: keys are not looked up. A door that refuses to open,
or whose script shuts it again as it opens, is not asked again for 5 s; a
door the player shuts behind an actor is opened again at once.

**Budgets.** Path searches are resumable: 4 new searches and 4096 triangle
expansions per frame, and a longer search carries on next frame. The whole AI
tick stops starting actors after 2 ms.

Animation follows the actor's motion through its behavior graph. See
[Actors](actors.md#animation).

## Flying

A creature whose race has a flying movement type (`FLMV` of the race
record: the dragon, Alduin, the undead dragon) can be ordered to fly
(`AiDriver::fly`, `sky_game::flight`). The game then owns its body: the AI
stops ticking it (`Ai::set_flying`), and a `sky_ai::Flier` steers a point in
three dimensions each frame: it turns toward where the order wants it at the
turn rate of the type (90 degrees a second flying, 45 hovering: a circle at
`Dragon_Flying_MT`'s cruise of 2000 units a second is no tighter than 1270
units across), pitches to the goal's height, and changes speed at the dragon
graph's `MaxAcc` and `MaxDec`.

| Order | The dragon |
|---|---|
| `Circle` | circles a point at its height, either way round |
| `FlyTo` | flies there, then circles |
| `Hover` | slows to stop over the place, hovers there |
| `Land` | flies a line to the place along a heading, glides down onto it |
| `Stay` | stays on the ground, or hovers where it is |

Its phases go with the vanilla graph's states, and the flier tells the graph
which event to send when it changes phase: `TakeOff` from `ST_Ground`,
`HoverStart` and `HoverToCruise` for the hover, `FlyStopDefault` into
`ST_Land`, `BeginLand` near the ground. The take-off and the landing last as
long as the graph plays their clips: the flier waits for `ST_Flight` and
`ST_Ground`. While it flies, the graph gets `Speed`, `TurnDelta`, `Pitch` and
`MoveDirZ`, and takes no walking events (see
[Actors](actors.md#flying)).

### Who flies

A flight has a source (`sky_ai::flight::Source`): the viewer's `--fly-actor`
(manual: nothing else changes it), the actor's package, or its fight.

**Packages.** A flying actor's package is still chosen every evaluation
(`AiActor::flight_wish`); its body is not ticked. The dragon packages of
`Skyrim.esm` are `Orbit`, `Hover` and a `Sit` at a perch (the
`DefaultDragonOrbitAndPerchTemplate` cycles orbit, wait, sit). An `Orbit`
circles the package's place (at 1800 units above it, in its radius), a
`Hover` hangs as far above it as its "Height" says (CK wiki
[Hover (Procedure)](https://ck.uesp.net/wiki/Hover_(Procedure)); 900 where a
tree names none, TODO(unverified)) and a package on foot (travel, wait, sandbox)
brings a dragon in the air down where it is. A `Sit` (or an idle marker)
lands it at the place the package names; on the ground the AI walks it to
the marker. The graph's perch events (`FlyStopPerch`) are not used.

A dragon perch is a `FURN` whose marker flags have "Is Perch" (xEdit). A
dragon told to sit on one comes down on the marker itself, at its height,
and stays there until its package asks for something else; a scene's package
counts as arrived. A fight that would have it on foot does not take it down
(ours; TODO(unverified): what a perched dragon does in a fight).

- A perch whose model's behaviour graph knows `Open` (in `Skyrim.esm` the
  wall of Helgen's tower alone) is flown to straight from where the dragon
  is, and sent `Open` once the dragon sits there (TODO(unverified): the
  source of that event in the game). The wall's script takes it from there.
- Any other is come to along the marker's heading: out to a point 6 turn
  radii behind it, then slowly along that line, the glide starting between
  6 and 1.5 radii out and only on the line; one that gets nearer than that
  off the line goes out again (the line and its numbers are ours). Until the
  perch's cell is loaded the dragon flies as to any place.

**A forced landing marker** (`Actor.SetForcedLandingMarker`, CK wiki
"SetForcedLandingMarker - Actor": the place at which the actor must land from
flight) takes the next landing: a fight's ground attack, a patrol's end or
coming down with nothing to fly to. A package that has it sit on a perch or a
marker still gets it there: in "Alduin's Bane" the scene sends Alduin to the
word wall after the quest has set his landing marker. The marker does not call
the flier down by itself (both TODO(unverified)), and `SetAllowFlying(false)`
or Dragonrend still brings it down where it is. It is kept (saved in `NATV`)
until set to None; a reset or a delete clears it. A marker in another space
is not used.

A package whose tree hovers and waits between shouts
(`dunCGAlduinShoutFromHoverMultipleTargetsRepeatTemplate`) hovers; its
shouts are not done. A scene counts a hover as arrived once the dragon hangs
there, or, where it shouts, once it has.

A `Patrol` whose first marker is in the air (more than 500 units above the
ground under it; TODO(unverified)) is flown marker by marker. One that
starts on the ground is walked, and a flier in the air comes down for it.
Where no ground is loaded under the first marker, a flier already in the air
flies the chain and one on the ground walks. A chain that does not link back
ends by its last marker. On the ground it lands there, the patrol is over once
it is down and it stays down. In the air the patrol is over once the flier
gets there, and it circles the marker until another package takes it; where
the ground there is not loaded, the terrain's record says whether it is in the
air. Either way the package's end is told once, saves included
(TODO(unverified): how the game ends such a patrol). `MQ102AlduinExitChargenPatrol`
ends so: its end fragment sets `MQ102` 17 and Alduin goes on to Skuldafn. A
fight breaks into a chain not yet ended, and it then starts again at the first
marker.
The marker flown to is known by its place, so a chain that visits one twice
goes back to the first visit (A, B, A, C never reaches C). The opening's
`MQ101AlduinApproachPatrol` takes Alduin over Helgen this way. Not done:
walking a repeatable chain back, and flying a chain while no cell of its
actor is shown.

**Fights.** A package with "Ignore Combat" (CK wiki "Package Flags") flies
the dragon instead of its fight. Else an actor that flies and has a foe
flies a fight
(`sky_ai::dragon::Brain`), by its combat style's flight data (its package's
[where it names one](combat.md#combat-styles); `CSFL`: hover
chance, dive bomb chance, ground attack chance, hover time, ground attack
time, perch attack chance and time, flying attack chance). It circles its
foe 1100 units above it; every 5 to 10 seconds it picks, weighted by the
three chances, to hover 1500 from it (for `hover time` of 2 to 12 s), to dive
at it, or to land 1200 from it and fight on foot (the combat then has it: it
walks up and bites) for `ground attack time` of 8 to 40 s, then takes off
again. A dragon that meets its foe on the ground fights on foot with the
chance of `ground attack chance`, else takes off. From the air it breathes
or shouts at a foe within 0.5 radians of its heading, by `flying attack
chance`, and does nothing else (no melee). A foe gone (dead, out of reach),
it comes down where it is. A flier keeps its target to three times the
distance a walker does (its circles pass the walker's 4096).

**May not fly.** One that `IsAllowedToFly` says no of (Dragonrend on it,
or `SetAllowFlying(false)`) has no fight or package flown: in the air, once
a take-off under way is over, it lands straight ahead, three and a half turn
radii on (TODO(unverified): how the game brings it down), on foot the combat
or its package has it, and no take-off is ordered until it may fly. A manual
flight is left alone. `CanFlyHere`, which Durnehviir's quest hands to
`SetAllowFlying`, is true outside interiors (TODO(unverified)).

**Death and falls.** A flier that dies or is thrown down in the air leaves its
flight; its corpse's ragdoll gets the velocity it flew at, so the dragon
crashes forward instead of dropping straight down.

**Saves.** A flight is saved (`FLYR`, [Saves](saves.md)): a load flies the
actor on from where it is. The fight's brain is not: it picks again.

The viewer's `--fly-actor` still starts a manual circle: `skyforge-viewer --data "$SKYRIM_DATA" --cell aaaMarkers --fly --pos 4003 -300 2300 --look 90 5 --fly-actor 10fe97` shows the dragon that stands in the test cell `aaaMarkers` taking off and circling (most placed dragons start disabled and are not run until a quest enables them).

Unverified: the climb rate, glide angle, approach distance and the choice of
events beyond the graph's own (the numbers have no public source); and of the
fight, every distance and time above, that the three chances are weights of one
pick, and the 0 to 1 `CSFL` times as shares of a range of seconds. The fields'
names and meanings are the CK wiki's.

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
Of several doors to the same space it takes the nearest, but for the last
one it adds the walk from where the door lets out to the goal (straight
lines, TODO(unverified)): Helgen's keep has a front door for each side, into
two halves of one cell. An actor on screen picks its door by the same rule.
Two linked doors are one way: an actor comes through to where the far door's
partner lets out, however far that is from the door itself (an automatic door,
such as Helgen's cave mouth, lets out some 700 units in).

| Situation | What the actor does |
|---|---|
| Its package place is in another space and it is on screen | Walks to the door's navmesh door triangle, goes through, continues from the far side |
| It is offstage | Walks its route at walking speed, crossing each door at once |
| No route is known | Moves at once |

**One that was away is not moved when its cell loads.** An actor running for
the first time is put at its package's place (above), but one that was on its
way, or offstage, when its cell loads runs from where the runtime has it, and
leaves through a door as any running actor. Hadvar comes out of Helgen's cave
ahead of the player while `MQ102A`'s stage 10 force greet still waits at a
marker in the keep; moved there, he was left behind, and the road to Riverwood
started without him.

**A guide walks on without a player far behind.** Hadvar's escort package is
built on `EscortPlayerWhenNear` (Skyrim.esm), whose tree escorts while the
player is within its "Travel if player is outside this radius:" input (1500
for Hadvar) and travels to the destination otherwise. The escort waits past
600. So a player who turns back or falls more than 1500 behind is not waited
for, until within that distance again.

**A guide waits on the other side of a load door.** While the player is in
another space, the `GetWithinDistance` branch of a guide's template is false
and its tree turns to `Travel`. A guide (a package that escorts the player)
who stands where a load door from the player's space lets out does not walk
on: the player follows and finds the guide there, whose tree then escorts
again. One whose way goes back through the player's space (the player opened
the door first) does not wait but comes after. A guide's cell loading does not
put it at the place it leads to either, in that space or another. Nothing of
this is saved; positions tell it.
TODO(unverified): no public source says what the original does here (the CK
wiki's [Escort](https://ck.uesp.net/wiki/Escort_(Procedure)) page only warns
that the procedure breaks across load doors).

**No actor appears or vanishes within 8192 units of the player.** One
arriving nearby comes out of a load door and walks. Otherwise it waits, and
after 60 s it walks out of view first, then goes. The exception is a temporary
actor read as the player comes into its persist location (next section).

An actor away from its own cell is hidden there and shows in the cell it is
in when that cell is shown.

### People of places not visited

A persistent reference stays in memory when its cell is not loaded (CK wiki,
"Persistence", excerpt only); TODO(unverified): that the original runs the
packages of those whose cell was never loaded, and of no others. A temporary
actor whose reference names a persist location (`XLCN`) is persistent too
while the player is in that location (CK wiki "Reference", Persist Location,
<https://ck.uesp.net/wiki/Reference>); TODO(unverified): that the locations
inside it (`LCTN` `PNAM`) count, as they do here. A census reads both kinds
once, on a thread of its own, and lists for each cell those a package sends
there from another one. A shown cell's list is read on a second worker, so
that no cell waits for the census, and each actor stands where its package of
now has it. The guard at Whiterun's outer gate (`000DC9E4`) is one of the
temporary ones.

| Case | What happens |
|---|---|
| Its package is in a shown cell | It is there, a visitor like any other |
| Its package is elsewhere | Known to the AI only: the runtime and a save are not told |
| Its hour comes while the player stays | It travels as any offstage actor, in through a door near the player |
| Waiting, sleeping, fast travel | Placed with the others |
| The last cell listing one it never told of goes | It is forgotten |
| Seen before a load, at home in the save, its package now elsewhere | Put at its package's place, as when its own cell loads |
| Seen before a load, elsewhere in the save | Where the save has it, until its package changes or it runs |
| Temporary, and the player outside its persist location | Not read; when he comes in, the shown cells are asked about again, and it stands at its place at once, however near (2900 units off at the edge of Riften's); TODO(unverified): that the original shows it so |
| He leaves it, and the runtime was never told of the actor | It is forgotten |
| He leaves it, and the runtime was told | It stays where the runtime has it |
| Temporary, and dead where it was placed | Left there |

Not covered: an actor only a quest alias's package or a script sends there,
and actors placed as corpses.

### Actors scripts bring in

| Case | How the AI learns of it |
|---|---|
| Placed initially disabled, then enabled by a script or its enable parent | Read with its cell, run once enabled |
| Moved by `MoveTo` into a shown cell from a cell never read | Read alone on the worker, shown as a visitor |
| Made by `PlaceAtMe` | The same, from its base; it has no package place of its own cell |

Moved out, disabled or (for `Delete`, which only disables so far) deleted, it
stops being run and drawn. The runtime saves where it is, and a cell that comes
in looks the moved actors up (`Runtime::moved_actors`). Not yet: an enable
parent does not wake a moved-in actor that was disabled when it arrived.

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

In the viewer (release build, `--no-vsync`, the machine busy with builds, load
6 to 17 on 12 threads) the AI's median outside Whiterun, at its market and in
Riverwood is under 2 ms a frame, walking and the rest together. NPCs that get
nowhere cost no sweep ([Physics](physics.md#the-player)); before that, the
spot outside Whiterun took 15 to 32 ms a frame (median) for walking alone, nearly all
of it one NPC held in a bad contact. How to time it:
[Getting started](getting-started.md#where-a-frame-goes).

## Not done

Dragons: perch attacks (`perch attack chance` lands it on a perch to
fight; no perch is looked for), `FlyStopPerch` landings, the crash and
forceful landings (the dead dragon falls as a ragdoll, it does not play the
crash clip), the `FlightGrab` and `Patrol` procedures in the air, a vertical
take-off; packages that lock doors at their start or end, hours (shops closing,
trespass at night), and NPCs that honour who owns a bed or a chair. Door
swinging is in [Load doors](load-doors.md#door-swing) and the player's side
of ownership in [Items](items.md#theft). Furniture and navigation follow-ups
(keys for locked doors, saving the doors actors hold open, how far a sleeper
looks for a bed, enter and exit root motion, the stair controller) are in
#256.

## Tests

```sh
cargo test -p sky-game --test it ai_real:: -- --ignored --nocapture --test-threads 1
cargo test -p sky-game --test it live_real:: -- --ignored --nocapture
cargo test -p sky-game --test it mare_real:: -- --ignored --nocapture --test-threads 1
cargo test -p sky-records --test it idle_data:: -- --ignored --nocapture
```

`whiterun_interiors_reach_their_furniture_from_a_side_they_can_walk_to`
(`ai_real`) runs every Whiterun interior's actors for a day, with the entry
side restricted to the first one (the old rule) and with the nearest
walkable one, and counts the markers whose entry is on the navmesh and the
actors with a sleep, sit, eat or idle marker package that hold a furniture
pose.

`mare_real` checks the furniture idles of every Bannered Mare marker. It also
checks that a seated actor's pelvis is at seat height inside the chair and
that Hulda walks from the ground floor to an upstairs bed, opening the inner
door on the way. `a_walking_capsule_climbs_steep_stairs` (in `sky-ai`) checks
the stair step on a synthetic staircase.

## Who fights whom

How one actor regards another ([`regard`](../crates/runtime/src/regard.rs))
is their relationship when there is one (a script's rank, else a `RELA`),
else their factions (CK wiki
[Relationship](https://ck.uesp.net/wiki/Relationship)): lover and ally are
an ally, confidant and friend a friend, acquaintance, rival and foe neutral,
enemy and archnemesis an enemy. A quest alias's truce still holds over an
unfriendly relationship (`TODO(unverified)`). `Aggression` picks whom it
attacks on sight (frenzied: anyone), `Assistance` whom it helps.

On sight means seen: another than the player is taken on only when a ray from
the eyes to its chest meets nothing of the world (CK wiki "AI Data Tab": "Will
attack Enemies on sight"; TODO(unverified): the original's sight angle, light
and hearing between actors). The rays are the frame's eight for everyone's
senses, four a look, nearest enemy first; a look that leaves enemies unasked
goes on with them at the next.

A friend or ally of the player takes its blows as CK wiki
[Friendly Fire](https://ck.uesp.net/wiki/Friendly_Fire) says, by the load
order's six settings: in the masters an ally any number in a fight and 3
outside one, a friend 4 in a fight (the page's default is 3) and none
outside one, each blow forgotten after 10 s and at most one counted in
0.5 s. Of the blows a fight lets an ally take only the last counts, during
the fight and after it. `IgnoreFriendlyHits` takes them all, `GetFriendHit`
reads the count, and the count is not saved. A neutral one that would not have
attacked the player turns on it at once, even from another foe.

## Followers

A follower is an actor the player's quest made a teammate
(`Actor.SetPlayerTeammate`, saved) and put in an alias whose package
follows the player: vanilla's `DialogueFollower` and its
`PlayerFollowerPackage` (follow with radii 256 and 384, else wait).

- The `Follow` procedure stays inside the package's minimum radius, walks
  beyond it and runs beyond the maximum (CK wiki "Follow (Procedure)"),
  or when the followed one is running.
- A teammate sneaks when the player does (CK wiki "SetPlayerTeammate -
  Actor").
- One whose package chosen now runs `Follow` on the player and that is in
  another space than the player (a load door, fast travel, a script's
  move) is put on the navmesh next to the player, and so is one left more
  than a cell behind outdoors. One told to wait (`WaitingForPlayer`)
  stays, and so does a teammate that does not follow (quests make some of
  escorts and stand-ins).
- It takes on whoever fights the player or another teammate and never
  starts on them (an ally of the player: CK wiki "SetPlayerTeammate"), and
  takes the player's blows as an ally does ([above](#who-fights-whom)).
- Conditions `GetPlayerTeammate` and `GetPlayerTeammateCount` tell, which
  offers the follower's own topics.
- **Trading.** "I need to trade some things with you" calls
  `Actor.OpenInventory`, which opens the container menu on a teammate's
  things (and on anyone's when forced, as a container). Nothing of a
  teammate's is theft. It keeps its default outfit, is not given a second
  of a piece of it, and is not given what would take it over its
  `CarryWeight`, which starts at its race's starting carry weight; the
  words are the game settings `sTeammate*`. Once traded it wears and
  fights with the best of what it carries, over cell changes and saves
  ([`follower_trade`](../crates/game/src/follower_trade.rs)).
- `Actor.SetRelationshipRank` (`SetFollower` makes an ally, 3) is saved
  and read before `RELA` by `GetRelationshipRank`.

- **Favours.** "I need you to do something" calls `Actor.SetDoingFavor`
  on a teammate that takes orders (`SetPlayerTeammate`'s `abCanDoFavor`,
  saved). While it awaits an order the activate key on an item sends it to
  pick the thing up (theft as if the player took it; refused on what a
  script barred with `SetNoFavorAllowed`), and on a place to go
  there and wait; on anything else the key does what it always does. It
  says its own line when it sets out, cannot, or leaves. Tab or Escape, a
  fight, a load door, distance, time, death, dismissal and a load end it
  ([`favor`](../crates/game/src/session/favor.rs)). Not yet: containers,
  doors, people, furniture and beds as targets, holding the activate key
  on the follower.

TODO(unverified): that the original brings teammates this way (no public
page gives the rule), the distance to catch up, where the follower is put,
the speed that counts as running, that a blow on a teammate is no crime,
what counts as starting armor, how the original shows a forced inventory
of one who is no teammate, and that its trade menu is the pickpocket
menu's mode without chances. A script's `EquipItem` does not change what a
traded follower wears, and a dead one's corpse is drawn as its record has
it again after its cell is reloaded. For favours, from players' accounts
only (the wiki pages refused the fetch): what the `fFavorRequest*`
settings do, when a line is said, the item prompt, and that a save does
not keep the state. Not done: a follower drawing its weapon with the
player, sprinting.
