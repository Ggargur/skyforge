# Magic

Spells, shouts, enchantments, scrolls and potions: the records, what a cast
costs, how a spell reaches its target, the effects it leaves on actors,
resistances, wards, summons, enchanted weapons and staves, and NPCs that cast
and shout. Part of combat (#103); see
[Combat](combat.md) for weapons and the brain.

Sources: UESP (Magic, Magic Resistance, Magicka, Spells, the effect pages),
the xEdit record definitions (`MGEF`, `SPEL`, `ENCH`, `SCRL`, `ALCH`, `PROJ`,
`CSTY`, `SHOU`, `WOOP`, `ARTO`, `EFSH`), the Papyrus `.psc` files and the
game settings in the load order. UESP's Shouts, Ward and Conjuration pages
give the shout key's timing, what a ward absorbs and how summons behave.

## In the viewer

| Key | Action |
|---|---|
| P | The magic menu: spells and powers to the hands and the voice slot, words unlocked (see [UI](ui.md#magic-menu)) |
| F4 | Put the next spell known in the right hand (the weapon goes away) |
| R | Cast the right hand's spell, or the staff: hold to charge, let go to cast. A concentration spell goes on while held |
| Q | The same for the left hand's spell, when there is one (otherwise the block). Both hands holding one spell, with the school's Dual Casting perk, cast it once as a dual cast (see [Dual casting](#dual-casting)) |
| Z | Shout the shout in the voice slot: tap for one word, hold for more. A power there is cast once per press, a greater one once a day |

`--spell EDID` and `--spell-left EDID` put a spell in a hand at the start; the
player learns it if it has to. A scroll given with `--give` goes in the hand
the same way (`--give ConjureFlameAtronachScroll --spell
ConjureFlameAtronachScroll`). `--shout EDID` puts a shout in the voice slot
with its words learned and unlocked, or
a power by its spell's editor id. For smoke runs `--act` takes `cast`,
`release`, `castleft`, `releaseleft`, `spell`, `shout` and `shoutrelease`.
The magicka bar is the HUD's. A scroll used from the inventory goes to the
right hand and is read like a spell; each read uses one up.

A spell in flight is drawn with its projectile's model and lit with the
colour of the projectile's `LIGH`; a spell held in a hand shows its effect's
casting art (`ARTO`) on the hand and is lit with its casting light. A light
spell (Candlelight) is a point light. Spells play their `MGEF` sounds
(`SNDD`): the release sound when they go and the hit sound on whom they
reach. How the art is drawn is under [Spell effects](#spell-effects).

## Spell effects

What a spell shows is played by the scene as an effect
(`sky_render::Scene::set_effect`, in `sky_game::spell_fx`): the model's
controller sequences, billboards, animated effect shaders and particles
(see [Rendering](rendering.md#effects)).

- **Casting art.** While a spell is charged the `ARTO` of its first effect
  with one plays its `mCharge` sequence on the hand; charged, `mReady`; a
  concentration spell held, `mCastCon`. It hangs from the hand's magic node
  of the caster's posed skeleton (`NPC R MagicNode [RMag]`, `NPC L MagicNode
  [LMag]`, else `NPC R Hand [RHnd]`, `NPC L Hand [LHnd]`), so it follows the
  animation, for NPCs and for the player in third person. In first person
  it hangs from the same nodes of the view model's skeleton and is drawn in
  the view model pass, with the hands' projection. Without either drawn it
  falls back to a spot before the camera. NPCs show their art on the
  right hand, charged. The hand's light is at the art.
- **Streams.** A flame, beam or barrier (`PROJ` type flame, beam or
  barrier: a ward's disc) held goes from the hand along the aim as its
  projectile's model, an NPC's at its foe's chest. The model is turned by a
  heading and a pitch alone, so that its +Z stays on top: the dragon's fire
  rises along it, the poison spray falls against it. `TODO(unverified)`:
  that the original never tilts one.
- **Missiles.** A spell in flight is its projectile's model played as an
  effect; when it lands its particles die out where they are.
- **Impacts.** Where a fire-and-forget spell lands (a target or a wall), its
  effect's explosion (`MGEF` explosion, else the projectile's, `EXPL`; what
  it does there: [explosions](combat.md#explosions)) plays
  for 3 s and lights the spot with the explosion's `LIGH`. Without one, the
  impact data set (`IPDS`) of the effect plays its impact's (`IPCT`) model:
  Firebolt's `FireballImpact01.nif`, whose addon node 9 plays the `ADDN`
  model `MPS\MPSFireBoltImpact01.nif` (a master particle system). The
  material hit is not known, so the impact with a model named for the most
  materials is used.
- **Hit shaders and hit art.** On whom a spell reaches, each effect's hit
  shader (`EFSH`) is drawn over the actor's skinned shapes as a membrane, and
  its hit art (`ARTO`) hangs from the node its model names (`AttachT`,
  `MagicEffectsNode`). They last as long as the effect is on the actor (the
  runtime's active effects); an effect without a duration shows for 2 s, a
  concentration spell 0.5 s past its last reach. The membrane's fill and edge
  alpha follow the shader's curves (fade in, full, fade out to the persistent
  ratio, pulse), the fill colour its three keys, the fill texture scrolls,
  the edge is a rim by the edge falloff, and the holes texture cuts the skin
  away between the holes times. Blending is the record's source and
  destination modes.

`EFSH` `DATA` is read whole (400 bytes, the xEdit layout): fill and edge
colours and alpha curves, blend modes, the particle shader's settings, the
addon model, the holes, the colour keys and the flags. Unverified: that a
membrane fades over the fill's fade-out time when its effect ends, and that
the pulse adds to the alpha rather than scaling it.

The particle shader (Flames' burning embers, frost mist) is born over the
target's skin while the hit shader shows, at the birth rate of its ramp
([`spell_art::particle_def`](../crates/game/src/spell_art.rs)); see
[Rendering](rendering.md#effects).

**Addon models.** The `EFSH` addon models name a debris record (`DEBR`, read
by `sky_records::Debr`): its models (vanilla: Ice Form's ice chunks
`Magic\ActorMeshesMag\IceFormChunk01.nif`, the Dragonborn tentacle debris)
are hung over the target's body as pieces, one per entry (an entry with a
chance under 100 is used by a fixed draw per target), each at a fixed place
on the skin that follows the pose. They scale from the shader's *scale
start* to their own size over *scale in*, shrink to *scale end* over the
last *scale out* seconds, and fade in over *fade in* and out over the last
*fade out* ([`spell_art::addon_scale`, `addon_fade`]). All of that is
`TODO(unverified)` (the CK names the fields, it does not say how they act),
as is the chance reading of the debris percentage. The shader's ambient
sound is not played.

**Enchanted weapons.** The weapon of an actor that carries an enchantment
shows what its first effects' magic effects name ("Enchant Shader", an `EFSH`,
and "Enchant Art", an `ARTO` of the enchantment type): the shader is drawn
over the weapon's blade as a membrane (`Scene::set_model_membrane`: the
weapon model's shapes, minus its scabbard, drawn again with the membrane
material, at the hand's node when the weapon is drawn and its sheath's
else) and the art hangs from the same node as an effect
([`enchant_fx`](../crates/game/src/enchant_fx.rs)). Both name the actor and
the node, and the scene reads the node's place after the frame's poses
(`Scene::hang_model_membrane`, `Scene::hang_effect`), so the glow is on the
weapon of the same frame while its holder walks or turns. The player's first
person view model shows them in its pass. Those near the player
(3000 units, the 32 nearest) show; staves do not. A weapon lying on the
ground plays the art where it lies (the placed instance carries it,
`AlternateTextures::attach`); its glow is not drawn there yet. Weapons
dropped at play do not yet play the art. The shader goes on for as long
as the weapon is enchanted; where its curves fade to nothing (a persistent
ratio of 0, as on the fire enchantment: what lasts in the original is its
particles, not yet born over a weapon) the glow starts over each cycle
(TODO(unverified)). On the iron sword it is a faint tint (frost bluish,
shock whiter), not flames. TODO(unverified): which effect gives the look
when an enchantment has several.

Not drawn yet (#208): the hand art while a spell is only
equipped (`mIdle`) and its `mIntro` and `mCast`; impact decals; the
enchantment shader over weapons on the ground.

## Records

`sky-records` reads `MGEF` (archetype, actor values, school, flags,
projectile, delivery, conditions, scripts), `SPEL`, `ENCH`, `SCRL` and the
effects of `ALCH`, and the general numbers of a combat style (`CSTY`). `WEAP`
gives its enchantment and charge; an NPC's and its race's spell lists are in
its base stats.

The runtime keeps each decoded once. All of them (2604 in the vanilla masters
and this load order) are read at the start of a game and after a load, in
about 26 ms, so the first cast decodes nothing: finding Firebolt by name then
takes 24 µs.

## Cost

An auto-calculated spell costs the sum over its effects of
`floor(base cost × (magnitude × duration / 10)^1.1)`, a magnitude or duration
of 0 counting as 1. A concentration spell leaves the duration out and costs
that per second. A spell with a manual cost costs what its record says.

The player pays `base × (1 − (skill × fMagicCasterPCSkillCostBase)^fMagicPCSkillCostScale)`:
with the vanilla settings `1 − (skill / 400)^0.65`. The skill is the school of
the costliest effect.

An area adds nothing: `fMagicAreaBaseCostMult` is 0 in the masters.

This gives the cost stored in the record for 22 of 25 vanilla spells checked.
Flames comes to 24 against a stored 14 because `Dragonborn.esm` raises its
effect's base cost. Incinerate (298 against 171) and Chain Lightning (156
against 124) have no such override: the cost `Skyrim.esm` stores for them is
stale. Fireball comes to 133, which `Dawnguard.esm` stores; `Skyrim.esm`
still says 86.

Magicka regenerates as [Combat](combat.md#actor-values) describes, and waits
after a cast.

## Casting

By the spell's delivery:

| Delivery | Reaches |
|---|---|
| Self | The caster |
| Touch | The nearest actor in front, within 160 units |
| Aimed | The first actor or wall along the aim |
| Target actor | The actor aimed at, within the spell's range |
| Target location | Where the aim meets the world |

An aimed fire-and-forget spell whose effect names a missile `PROJ` flies as
one, with the arrows of [Combat](combat.md#bows), at the `PROJ`'s speed and
gravity. It does not stick where it lands. A concentration spell, and one
whose `PROJ` is a beam, flame or cone, reaches its target at once within the
`PROJ`'s range (Flames: 768 units).

Where a spell lands, effects with an area also reach everyone within it but
the caster. Areas are in feet (64/3 units). A spell, scroll or staff never
puts an effect with an area on its caster, not even one cast on oneself (CK
wiki "Spell" and "Effect Item"): Fire Storm burns those around, and Grand
Healing heals its caster once, by its effect without an area. Two
exceptions, TODO(unverified): a summon (the werewolf's howl has an area) and
a hazard (Blizzard's, whose script places it) are still the caster's. A
spell on oneself that is all area teaches its school once, for the first it
reaches. Not spared: explosions a script places (Blizzard's `000B7A05`).

A fire-and-forget spell is charged for its charge time and goes when let go;
the magicka is taken then. A concentration spell is paid by the second and
ends when the magicka does.

## Dual casting

Both hands holding the same spell (in the viewer, `--spell` and
`--spell-left` with the same name) and held together cast it once, as
a dual cast, when either lets go: the other hand's cast is part of it.
This needs the perk of the spell's school (Destruction Dual Casting and
the others: the "Can Dual Cast Spell" entry point, which each of them
sets for the spells of its school); without it, two hands holding one
spell cast it twice, each paid for. A spell marked "no dual cast" (`SPIT`
flag), a power, a scroll or a staff is never dual cast.

A dual cast is the spell with:

- its effects' magnitudes times `fMagicDualCastingEffectivenessBase`
  (2.2 in the masters; the duration instead for an effect without
  magnitude; a calm, fear or frenzy effect's magnitude is the level it
  reaches, so it rises too);
- its cost times `fMagicDualCastingCostMult` (2.8), on the spell's own
  cost (not the cost of the stronger effects), for a stream per second;
- its charge time times `fMagicDualCastingTimeMult` (1);
- what its effects' dual cast data (`DUAL`, named by the `MGEF`'s dual
  casting art) replaces: the projectile, explosion, hit shader, hit art
  and impact data set, and the `MGEF`'s dual casting scale on the
  projectile and the explosion when the data says they inherit it. Frost
  Storm's flies as its own, larger projectile; no other vanilla spell
  has dual cast data but the Doom Serpent's.

A concentration spell held in both hands is one stream from the right
hand, paid at the dual cost; when it cannot be paid both hands let go.
The spell's variant is kept per spell
([`State::dual_cast_item`](../crates/runtime/src/magic.rs)).

### NPCs, the conditions and the hand art

An NPC that knows a spell and has the Dual Casting perk of its school
casts it as a dual cast whenever it can pay the dual cost
(`TODO(unverified)`: that it always does when it can; the original's
choice is not public). It is the same item the player's two hands make
([`State::dual_cast_item`](../crates/runtime/src/magic.rs)); the graph
gets the casting events of both hands (`MRh_` and `MLh_`), and the
spell's art shows in both hands until it is let go. A healing spell is
never dual cast, and an NPC without the perk or the magicka casts one
handed.

`EffectWasDualCast` (724, true inside the effect of a dual cast: the
Impact perk's stagger, `PerkImpactStaggerPushFFAimed`, uses it) and
`IsDualCasting` (627, on the caster, true while it holds a dual cast)
are kept by the runtime: the first per effect (and saved with the
effects, in an appended tail of the magic section), the second per
caster, for the cast that is held. A load or the caster's death ends the
second.

The dual hand art: `DUAL` has no casting art of its own (it names the
projectile, explosion, shader, hit art and impact data; only two vanilla
`DUAL` records exist, Frost Storm's and the Doom Serpent's), so a dual
cast draws the spell's casting art in both hands, and its hit art takes
the dual casting scale when the data's "inherit scale" flag for hit art
(`1`) is set (the projectile and explosion already do with `2` and `4`).

Not done: two rules are guesses (`TODO(unverified)` in
`State::dual_cast_item`, the original's rules are not public). One is that
the effectiveness scales the magnitude, the duration of an effect without
one and the time mult the charge time (a guess from the setting names).
The other is that one hand's early let go, with the other still held, casts
both. An NPC dual casts whenever it has the perk and the magicka: that is
a guess too.

## Effects on actors

Each effect of an item is checked before it goes on a target: its conditions
and its `MGEF`'s, the level cap of calm, fear and frenzy, and resistance.

| Archetype | What it does |
|---|---|
| Value Modifier, Dual Value Modifier | With the "recover" flag: changes the actor value while it lasts (fortify, resist, weakness). Without: deals or restores the magnitude once, or every second of its duration |
| Peak Value Modifier | Like a recovering modifier, but of those of one keyword on a value only the largest counts (Oakflesh under Stoneflesh); the others add up (CK wiki "Magic Effect") |
| Absorb | Damage that the caster receives |
| Paralysis | The actor stands still and does nothing. A paralysed player cannot move, attack or cast |
| Calm | The actor stops fighting |
| Demoralize (fear) | The actor flees |
| Frenzy | The actor attacks whoever is near |
| Light | A light on the actor |
| Cloak | Casts its spell on everyone near, once a second |
| Script | Only its scripts run |
| Accumulate Magnitude | A ward: builds `WardPower` up to its magnitude (see Wards) |
| Stagger | Staggers the actor, as strong as the magnitude (the graph's `staggerMagnitude`) |
| Summon Creature | Brings its creature for the effect's duration (see Summons) |
| Slow Time | Slows the world, the player less (see Slow Time) |
| Spawn Hazard | Leaves its hazard where the target stands, the caster's own: only those it fights or that fight it are touched (TODO(unverified): the scaling by magnitude, not done) |
| Bound Weapon | Puts its weapon in the hand for the effect's duration (see Bound weapons) |

The same effect of the same item from the same caster replaces the one there.
An actor that dies loses its effects. Abilities, such as a Nord's frost
resistance, are on the player from the start of a game (and after a load), and
on any other actor from the first time magic touches it or a script asks for
its actor values or effects. They come back when it is resurrected.

Conditions are checked again every second. An effect whose conditions no
longer hold ends, and an ability's effect comes back when they hold again.
The interval is a guess, and the original suspends such an effect where this
ends it.

A hostile spell that reaches an actor starts a fight like a blow does.

### Resistance

A hostile effect is multiplied by `1 − resistance / 100` of the actor value
its `MGEF` names (fire, frost, shock, poison, magic), and for the elements
again by `1 − MagicResist / 100`. The player's resistances count for at most
`fPlayerMaxResistance` (85). A negative resistance is a weakness and raises
the effect. Difficulty scales spell damage like weapon damage.

### Spell absorption

`AbsorbChance` (the Atronach Stone, Dragonskin, the Atronach perk) is the
chance that a hostile or detrimental item from someone else does nothing, a
disease or a poison too; a spell absorbed gives its base cost in magicka
(UESP "Skyrim:Spell Absorption").

### Diseases and poisons

A race's attack may carry a spell (`RACE` `ATKD`; CK wiki "Race"), put on
whoever the attack hits: a wolf's Rockjoint, a frostbite spider's poison, a
dragon's tail. The chance to catch a disease is the record's own
(`GetRandomPercent` on its `MGEF`; CK wiki "Creating a Disease Spell"), and
`DiseaseResist` is the chance of not catching it at all (UESP "Skyrim:Resist
Disease"). One already had is not caught again, and its conditions are not
asked again. The player is told (`sContractedDisease`). The Cure Disease and
Cure Poison archetypes end every disease or poison on their target.

## Shouts

A word wall (`WordWallTriggerScript` and its `DLC1`, `DLC2` and Dark
Brotherhood variants) teaches the word its shout's global names while the
player, inside its trigger and near enough, has line of sight to the word's
marker ([Scripting](scripting.md)). The dragon soul is spent in the magic
menu. All 55 walls of the masters that stand in a place the player reaches
taught their word when the player was put on a spot before them, in a run
over the game's data with scripts on (the one in the `DLC2KolbjornBarrow01`
cell behind its enable parent, loaded after that was enabled). The cell
`LabyrinthianMaze` holds a second copy of the maze's wall with its markers
behind the collision; no load door leads there. The word lights up as the
player comes near and goes dark once learned: its graph plays the model's
own sequences ([Scripting](scripting.md)). Not done: any message on screen
(no source for one was found).

`SHOU` has up to three words (`SNAM`): the word of power (`WOOP`), the spell
shouting up to it casts and the seconds the voice then needs. The player uses
a word once it has learned it (`TeachWord`) and unlocked it (`UnlockWord`),
and only the leading words of a shout in order. An NPC uses every word.
Learning a word also gives the player its shout. The scripts that teach the
words of the dragon shouts (the word walls, `MQ104`) add none, only the
werewolf's add his howl, yet a word unlocked can be shouted (UESP
"Skyrim:Dragon Shouts"). A word of more than one `SHOU` brings the first in
load order: the words of Marked for Death are also in shouts of Dawnguard's
dragons, which come after it (TODO(unverified): the original's choice).

The shout key held for less than `fShoutTime1` (0.2 s) shouts one word, for
that long two, for `fShoutTime2` (0.9 s) three, as far as the shouter's words
go; the shout goes when the key is let go, or as soon as the hold reaches the
last word. After it the voice needs the last word's recovery time ×
`ShoutRecoveryMult` and shouts nothing before.

The voice slot holds a shout or a power. A power is cast on the key without
words or recovery ([Casting a power](#casting-a-power)). A lesser power (`SPIT` type 3, such as Night Eye) is not
limited. A greater one (type 2, such as Battle Cry) is used once in 24 game
hours from the moment it goes, and pressed again before that says
`sMagicCastPowerUsed`; the uses are saved (`PWRS`; a save without it has
every power ready). The clock the hours count on only goes forward, and a
use later than it does not count. Sources: UESP "Skyrim:Powers" (a greater
power once per game day) and an excerpt from a web search of the Fextralife
wiki (24 in-game hours). TODO(unverified): that the day counts from the use
and not from midnight. A dragon soul unlocks a learned word from the magic menu.

The spell goes from the shouter's mouth along its aim like any other and costs
nothing. A cone `PROJ` (Unrelenting Force) reaches everyone within its range
and spread. Unrelenting Force's words stagger with magnitudes 0.75, 1.25 and
1.5; the last word's effect script calls `PushActorAway` with a force of 15:
the actor is thrown to the ground (see [Ragdoll pushes](#ragdoll-pushes)),
staggered if it cannot be. The player is pushed the same way (it slides).

An NPC with a shout in its spell list (dragons, Draugr) and a recovered voice
shouts all its words at a foe within the spell's reach, half the times it
would cast: it aims for `fAIShoutMinAimSeconds` (2 s) and then the shout goes.

A shout's graph gets `shoutStart`, the inhale, and an exhale as it goes, the
player's graphs (third and first person) and an NPC's alike. The dragon and
draugr graphs exhale on `shoutRelease`. The human graphs take one of six events
of their own (`shout_behavior.hkx`): `MT_BreathExhaleShort`,
`MT_BreathExhaleMedium` and `MT_BreathExhaleLong` with the weapons away,
`CombatReady_BreathExhaleShort`, `CombatReady_ShoutExhaleMedium` and
`CombatReady_BreathExhaleLong` with them out, for one, two and three words.
TODO(unverified): that the engine sends these, and which for what (read from
their names and the clips they lead to). A shout broken off (a push, a
stagger, paralysis, a load) sends `shoutStop`, as does a graph that takes
no exhale where it is. A push on the player also ends its casting hands and
its bow's draw in the graph, and so does a load.

### Whirlwind Sprint

Its three spells (`VoiceWhirlwindSprint1` to `3`, `0002F7BE` to `C0`) have an
effect of the script archetype with no script, so the movement is the
engine's. The `IDLE` records `VoiceWhirlwindSprintShort`, `Medium` and `Long`
(conditions `GetCurrentShoutVariation` 0, 1, 2) send `ShoutSprintMediumStart`,
`ShoutSprintLongStart` and `ShoutSprintLongestStart`, and the human graphs
play `whirlwindsprint_medium`, `_long` and `_longest.hkx` on them. The clips
carry root motion: 1000, 1500 and 2000 units in 0.567 s, in proportion to the
50, 75 and 100 feet of UESP
[Skyrim:Whirlwind Sprint](https://en.uesp.net/wiki/Skyrim:Whirlwind_Sprint).

The player is carried along that motion (the third person project's) the way
it faces as the shout goes: level, without gravity, climbing what it can walk,
and off a ledge it stays in the air until the dash ends and falls from there.
It is swept: walls, shut gates and actors are in its way as in a walk's (it
slides along or round them), triggers on the way are entered and left (UESP
[Skyrim:Traps](https://en.uesp.net/wiki/Skyrim:Traps), on flame spout tiles).
The walk keys and the jump do nothing meanwhile. A push,
paralysis, death, a door, a script's move and a load end it; nothing of it is
saved. Water deep enough to swim in ends it too; one shouted while swimming
waits, and goes once the shouter is out, the way it faces by then (UESP
"Skyrim:Whirlwind Sprint").
There is none out of a seat or a saddle. TODO(unverified): the sliding along walls and round actors,
what water does, and that the variation and not the spell gives the distance
(`MQ105WhirlwindSprintShout` casts the first word's spell for all three).

An NPC is moved by the clip its graph plays, swept like a lunge; it shouts it
by a package ([Shouts by order](ai.md#shouts-by-order): Wulfgar's
demonstration), since in a fight it shouts only what is hostile.

### Casting a power

The human graphs have no state, event or clip of their own for a power (third
and first person: `0_master.hkx` and the behaviors it refers to, event, state
and animation names searched). The voice slot's animations are the shout's
inhale and exhales, and the exhale clips raise `Voice_SpellFire_Event`. So the
player's power is cast as a one-word shout: `shoutStart`, the short exhale at
once, and on that mark the power's effect, sound and art, once; only then is a
greater power used. With the weapons out they come back as after a shout.
Broken off before the mark (paralysis, death, ragdoll, a push, a killmove, a
menu that pauses, a door, a load) it does nothing and is not used up; nothing
of a cast is saved. Without a graph, or with one that does not take
`shoutStart`, the effect goes at once; with one that gives no mark it goes when
the clip raises `shoutStop`, when the graph leaves the voice's states (no state
takes `shoutStop` any more: a jump, the weapons drawn or put away), or after 4
seconds. The voice is busy until the clip is over or left. Nothing in the data
tells a power on self from an aimed one.

TODO(unverified): that the original animates a power, and with these events. A
web search's excerpt of a mod's description ("Powers Have Animations", Nexus
Mods) says vanilla powers have no animation; the page itself was not read.

NPCs cast no power: an NPC's spell book takes spells and shouts only. In the
five masters 8 of 6362 `NPC_` records list a power themselves (spriggans'
healing, a vampire's mist form) and 3693 more have one through their race.

## Knocks around a reference

`ObjectReference.KnockAreaEffect(magnitude, radius)` (CK wiki
"KnockAreaEffect - ObjectReference": a knock effect on the actors within
`radius`, magnitude 0 to 1) staggers with that magnitude every running actor
within the radius, the player among them, but not the reference itself or the
dead, and as a stagger effect does: not one down, paralysed, fleeing, drawing
a weapon or in a killmove. The
game's scripts call it a stagger (`dragonActorSCRIPT`,
`HelgenHallCollapseScript`). The player reels as the others do
([Combat](combat.md#the-player-staggered)). `TODO(unverified)`: whether the
original also throws them back or down or moves loose things, which this does
not. The
dragons' and giants' calls take their radius from `GetLength`, which is not
bound, so they knock nobody.

## Ragdoll pushes

A push of force 5 or more (`PushActorAway`: Unrelenting Force's last word
pushes with 15) throws a living actor to the ground, the way a dead one
falls. A stagger effect never does, whatever its magnitude: the masters
give magnitudes of 1 to 100 to effects that only stagger (Turn and Repel
Undead, Banish Daedra and the Stagger enchantment are at 100; Fire and
Frost Breath, Firebolt Storm and the gargoyles' hits at 1; Mora's Agony at
1.75; an NPC's dual cast Impact over 1), and only
`VoiceUnrelentingForceEffect03` calls `PushActorAway`. The threshold and
how long the actor lies are `TODO(unverified)`: the original's are not
public. A weaker push still slides the actor. The player is never thrown: a
push slides it and staggers it.

How it runs:

- The combat asks for a `Knockdown` (the actor, the push's velocity away
  from the pusher and the foe it fought). The player, the dead, the
  disabled, those bleeding out, killmove victims, an actor already down
  and any beyond 128 down at once are never thrown down.
- The runtime keeps who is down (`sky_runtime::ragdoll`, with the foe and
  the seconds). `Runtime::is_fallen` (down or dead) makes the script host
  draw it as the dead are drawn, so the physics makes its ragdoll (the
  push waits for it as a killing blow does), and the AI stops running it
  ([`LiveAi`](../crates/game/src/live.rs): the fight is forgotten, the
  foe is kept by the runtime).
- Once its ragdoll has come to rest for two seconds (twelve at most: one
  that never settles gets up anyway; two when it has no ragdoll) it gets
  up where its feet are: the runtime has it standing there, the AI runs it
  again, its graph gets `RagdollInstant` then `GetUpStart` (state
  `GetUpFromRagdoll`) with `iGetUpType` 1, holds it still until the
  graph's `GetUpExit` (or eight seconds), and it fights its foe again if
  that is alive. A graph without those events (some creatures') stands
  the actor up at once. Death while down leaves a corpse; a disabled
  or deleted actor, or one whose cell resets, is no longer down.
- A save is made with the fallen standing where their ragdoll lies: who is
  down is not saved, and the ragdoll of any living actor is left out (it
  would be applied to a standing one, also when it got up on the frame of
  the save). They get up from where they lay. The live runtime is not
  moved for it: only the saved places are.

`TODO(unverified)`: the original picks the get-up clip by the pose it lies
in (the pose matcher); the front clip (`MT_GetUpFromFront`) and the back
clip blend here.

## Runes

A rune spell is one whose `PROJ` is a lobber with an alternate trigger and a
proximity (in the masters: nine rune projectiles, 150 units, and no other).
It lies where the aim meets what never moves, a floor or a wall, within its
`SPIT` range in feet (20: UESP "Skyrim:Fire Rune"); with no surface there
the player casts and pays nothing. It is drawn as the `PROJ`'s model and, on
the surface, the decal of its texture set (`DecalRuneFire`, 169 units). One rune a caster: a new one replaces it.

It goes off as the `PROJ`'s `EXPL` (radius 320 units) when an enemy comes
within the proximity, or when a spell flies into it. Those the explosion
reaches also get the spell's effects, its caster excepted
(TODO(unverified)). The caster's summons and, for the player's, its
followers do not set it off (UESP "Skyrim:Rune (effect)"). An enemy is one that fights the caster or is
fought by it, and for the player also one that attacks it on sight
(TODO(unverified): the original's test).

An NPC that knows a rune counts it among its hostile spells and lays it at
its foe's feet.

Runes are saved (section `RUNE`) and left behind by a load door
(TODO(unverified)).

The runes placed in dungeons are `PGRE` references (44 in the masters, all
frost, lightning or fire runes), read with their cell and drawn where they
lie, by their own rotation. Their enable parents hold. They have no caster,
so anyone sets one off (UESP "Skyrim:Traps",
<https://en.uesp.net/wiki/Skyrim:Traps>: "contact of any kind"), as a spell
flying into one does; those of the faction the reference is owned by (`XOWN`,
on 5) pass (TODO(unverified)). It goes as the `PROJ`'s `EXPL`, once, and the
save keeps it gone; whether a cell's reset lays it again is not known, here
it does not (TODO(unverified)).

Not done: the Rune Master and Light Foot perks; arrows and shouts set no rune
off.

## Wards

A ward's effect (Accumulate Magnitude on `WardPower`) builds from 0 to its
magnitude over a second while the ward is held, and does not build again
until it is let go. A hostile spell, a scroll, a staff or a shout that reaches
the warded actor loses as much damage as the ward has left; the ward loses
it. A spell that takes the ward below 0 breaks it: the rest gets through, the
ward ends and the hand holding it lets go. Weapon enchantments and poisons go
around wards.

A ward covers only what comes from the front, "around 90 degrees"
([UESP, Ward](https://en.uesp.net/wiki/Skyrim:Ward)): a spell from outside
that arc goes past it, and the ward keeps what it had. TODO(unverified): that
the 90 is the whole arc (45 to each side, as taken here), not 90 to each side;
neither the page, its talk page nor the ward spells' page says, and no game
setting of `Skyrim.esm` is named for it. The direction is where the caster
stands, not the path of a projectile or the middle of a blast. A spell with
nobody to blame, or from the holder's own spot, is taken by the ward.

## Bound weapons

A Bound Weapon effect puts its associated `WEAP` in the caster's hand for
the effect's duration (UESP
[Skyrim:Bound Weapon](https://en.uesp.net/wiki/Skyrim:Bound_Weapon)): the
hand that cast it (the left for a dual cast), or both for the bow and the
battleaxe. One-handed ones can be cast into each hand. The bow's 100 arrows
come and go by the effect's script (`BoundBowEffectScript`); one that was
shot is neither picked up nor found on a body. The weapons' records are not
playable, so no menu lists them.

- **Its end.** The time runs out, the effect is dispelled, the holder dies,
  the player puts the weapons away (the key, a swim, a seat), another
  weapon or spell takes its hand, or everything is taken from the holder
  (jail, `RemoveAllItems`). The weapon is taken out of the inventory. A
  bound weapon cast into a hand another one has ends that one first.
- **What was held.** What the hands held at the cast (the spell itself, a
  shield, the arrows in place of the bound ones) comes back, unless something
  else took the hand or other arrows were put on since. TODO(unverified): that the original does.
- **Saves, cells.** The entry is saved with the effect (a tail of `MAGI`) and
  the weapon with the inventory. Both go with the holder through a change of
  cell; a deleted or reset actor loses them.

NPCs' brains cast no bound weapon; one a script casts on them lasts its time.

## Summons

A summon spell lands where the aim meets the world. Its creature (the
effect's `NPC_`) appears there, as a new reference in the caster's cell, and
stays for the effect's duration:

- it fights its caster's foe, or whoever fights its caster or it, and never
  its caster;
- out of a fight it follows: past `fSummonedCreatureMaxFollowDist` (400) it
  runs back to within `fSummonedCreatureMinFollowDist` (250);
- it goes when its time is up, when its caster dies, or
  `fSummonedCreatureFadeOutSeconds` (1.5) after it dies;
- a caster has one summon (or raised corpse) at a time, or as many as its "Mod Commanded
  Actor Limit" perks make of that (Twin Souls adds one for conjuration
  spells: two); the next beyond the limit sends the oldest away.

The player's summons and raised corpses, and a teammate's, come along to
another space, and catch up when left more than a cell's width behind
outdoors, as followers do (UESP
[Skyrim:Reanimate](https://en.uesp.net/wiki/Skyrim:Reanimate): a thrall is
taken by fast travel;
[Skyrim:Conjure](https://en.uesp.net/wiki/Skyrim:Conjure): a summon stays
behind only when left before it appeared). Anyone else's summon torn down
with its cell goes. TODO(unverified): load doors walked on foot, and what
becomes of another caster's.

Summons are saved. The creature is a reference made at play, saved with
the rest of them (where it stands, its health, what it carries), and
section `SUMN` lists it with its caster and the seconds it has left. A
load brings each back at its caster's side once its cell is shown,
drawn again and following and fighting as before, for the time it had
left. One that was dead (a save in the 1.5 s of its fade), whose
reference or caster is gone, or whose cell is not shown within 10 s is
taken out of the game; a save written right after a load, before they are
back, keeps them. The summons of the game left behind go before a load
puts the loaded one's in. A save from before the section has no
summons.

## Reanimation

A Reanimate effect reaches only a corpse, up to the level of its magnitude
(UESP [Skyrim:Reanimate](https://en.uesp.net/wiki/Skyrim:Reanimate)); the
`MGEF`'s conditions (`MagicNoReanimate`) apply, and a beheaded body or one
with an ash pile stays down. The spell goes to the corpse the aim passes
within 40 units of, at once (TODO(unverified): the original flies its
projectile).

- The raised one stands where it lay, with full health (TODO(unverified)),
  and is the caster's summon: it counts against the same limit, follows
  and fights as one, and `IsCommandedActor` is true of it.
- It dies again when the effect ends: its time is up, it is dispelled, the
  caster raises or summons beyond the limit, or the caster dies. The
  spells' second effect runs `ReanimateAshPile`, which turns it to ash
  then; Dead Thrall has none and leaves a body.
- All of it is the effect on the corpse, saved in `MAGI`: a load takes the
  raised up again from there. `SUMN` leaves them out. A deleted or reset
  actor loses the effect.

It does not follow its caster through a load door. NPCs' brains raise none.
The Ritual Stone's power raises only the corpse aimed at, under the usual
limit; the original raises every one around the caster, with no limit (UESP
[Skyrim:The Ritual Stone](https://en.uesp.net/wiki/Skyrim:The_Ritual_Stone)).
One that raises itself (the `dunReanimateSelf` skeletons) only wakes.

**Banish** sends back a summoned creature, and **Command** gives one to its
caster for the time it has left, both up to the level of the magnitude
(UESP [Skyrim:Banish](https://en.uesp.net/wiki/Skyrim:Banish),
[Skyrim:Command Daedra](https://en.uesp.net/wiki/Skyrim:Command_Daedra)).
Neither touches one that lives in the world.

## Invisibility and muffle

Under an Invisibility effect the player is not seen, only heard: standing
still past arm's length nothing of him is noticed, moving his footsteps
count as before (UESP
[Skyrim:Invisibility (effect)](https://en.uesp.net/wiki/Skyrim:Invisibility_(effect))).
It ends on an activation, a swing or a shot, any cast that is not
invisibility, and another potion (the same page). The player's body and
arms are drawn faint and other actors not at all (TODO(unverified): the
original draws a shimmer). Nothing new is saved: the effect is the state.

Muffle's `MovementNoiseMult` takes that share of the worn weight out of
the noise (UESP
[Skyrim:Muffle (effect)](https://en.uesp.net/wiki/Skyrim:Muffle_(effect))).

Detection is of the player only, so an invisible actor is still fought by
others as if seen.

## Enchanted weapons, staves and poisons

A weapon's enchantment lands with each of its hits. The player's weapon pays
the enchantment's cost from its charge and stops burning when it is empty
(the used charge belongs to the copy, as its improvement does, and each hand
uses its own: see [Crafting](crafting.md#smithing));
NPC weapons do not run out, like their arrows.

A staff casts its enchantment like a spell in the right hand, from its
charge.

A poison put on a weapon lands with its next hit, once.

Potions and poisons made by alchemy, and enchantments and enchanted items made
at the enchanter, are made forms. They are cast, worn, drunk and charged like
any other. The player can recharge a weapon with a soul gem, and trap a soul
with Soul Trap, including through the vanilla `magicSoulTrapFXScript` and the
`TrapSoul` native. See [Crafting](crafting.md#enchanting).

## The player's casting animation

The player's graphs, in both views, are told the start of the spell's kind,
its charge and its release as the fight holds them
([actors](actors.md)). Rituals are not animated (issue #602).

## Slow Time

A Slow Time effect (`MGEF` archetype 37) on the player sets how fast the
world's clock runs: its magnitude (0.3, 0.2, 0.1 for the shout's words).
Nothing of it is saved or set: each frame reads it from the player's effects,
so a load, a death or the effect's end put the clock right by themselves.
The player keeps `fVATSPlayerMagicTimeSlowdownMult` (0.6) of the time the
world loses, as perks change it ("Mod Player Magic Slowdown"): 0.72 at the
first word. Who runs on which clock:

| Clock | What |
|---|---|
| The world's | Physics, ragdolls, arrows and spells in flight, NPCs' AI, animation and fights, magic effects' durations (potions too), game time |
| The player's | Its movement, its graphs in both views, its swings, casts, shouts and powers |
| Real seconds | Scripts' `Wait` and update registrations (CK wiki "Wait - Utility"), the Slow Time effect's own duration, the mouse, the menus that pause the game |

The effect's loop (`VOCShoutFXSlowTimeActiveLPSD`) plays while it lasts and
`...OutSD` as it ends; no other sound changes. The image space modifiers' blur
is not drawn. TODO(unverified): the formula of the player's share, which
effects' durations the original runs on the world's clock, and the sounds.

## NPCs

An NPC's cast is played by its graph
([`cast_graph`](../crates/game/src/combat/cast_graph.rs)). A human graph is
driven by the same hands as the player's third person body: the spell's
hands are readied (the weapon goes away), charged and let go, and the spell
leaves at the graph's `..._SpellFire_Event`. A draugr's graph hears casts of
its left hand only. Creatures have events of their own (`Spell_FireForget_*`,
`Spell_Concentration_*`, `Spell_Ready`, `Spell_Release`; the dragon priest's
`MLh_SpellFireForget*`), read from their graphs; a fight's `weapEquip` comes
first. A stagger, a death or paralysis ends the cast (`CastStop`,
`InterruptCast`). A graph that never fires is waited for 1.5 s past the
charge. A staff holder's graph keeps hand type 8, by which its casting
states pick the staff's clips (`StfMagicRight_*`, `magicbehavior.hkx`), and
casts a spell of its own with the left hand beside the staff, never both at
once. Back to a weapon after a cast, it swings only once the graph takes an
attack again.

What it casts goes by the spell's records, and its combat style (`CSTY`):

1. A spell that restores health, below half health.
2. A ward, while a hostile spell of its foe's is on its way.
3. With no summon at its side: a conjuration, or a reanimation of a corpse
   within 1500 units that the spell would raise (its level and conditions;
   no ash).
4. A cloak that is not up.
5. The costliest hostile spell it can pay for that reaches. Within its
   weapon's reach only when the spell's damage times the style's magic
   weight is more than the weapon's damage times its weight (CK wiki
   "Combat Style"); while such a spell reaches, it does not close in.

The order, the corpse distance and holding its ground are
TODO(unverified). A style has no field for a caster's distance.

## Scripts

An effect whose `MGEF` has scripts gets an `ActiveMagicEffect` object with
`OnEffectStart(target, caster)` and `OnEffectFinish`; the target's scripts get
`OnMagicEffectApply`, and `OnHit` for a hostile item. An effect that ended
gets no more updates. See
[Scripting](scripting.md#natives) for the natives.

## Saves

Section `MAGI`: the effects on actors with their time left, the bound weapons in
hands, the abilities
applied, the spells in hands, the charge weapons have used and the poisons
on weapons. Section `SUMN`: the summoned creatures, their casters and
their time left (see Summons). Section `SHOU`: the words learned and unlocked, the shout in each
voice slot and the time each voice still needs; a save without it has no
words and every voice ready. `ActiveMagicEffect` script objects are saved with the VM and find
their effect again. See [Saves](saves.md).

## Checked against real data

| Check | Result |
|---|---|
| Player's Firebolt on a bandit | 25 damage, 36.1 magicka at Destruction 15 (41 base) |
| Firebolt's flight | 3006 units in 1.20 s (`PROJ`: 2500 units/s) |
| A bandit taught Firebolt casts it at the player | 25 damage |
| Lydia's frost resistance (Nord ability) | 50% |
| Magic records decoded | 2604, in 26 ms |

In the viewer a Fellglow Keep mage burns the player with a concentration
spell and comes on with its dagger; the game side of a frame stays at
0.7 ms (p50) and 1.9 ms (p99) with 17 actors.

## Tests

```sh
cargo test -p sky-records magic
cargo test -p sky-runtime --test it magic::
cargo test -p sky-save
cargo test -p sky-game --test it magic::
cargo test -p sky-game --test it summon
cargo test -p sky-runtime --test it shouts::
cargo test -p sky-runtime --test it dual
cargo test -p sky-runtime --test it ragdoll::
cargo test -p sky-game --test it thrown_down
cargo test -p sky-records --test it magic_data:: -- --ignored --nocapture
cargo test -p sky-records --test it shout_data:: -- --ignored --nocapture
cargo test -p sky-runtime --test it magic_real:: -- --ignored --nocapture
cargo test -p sky-game --test it cast_firebolt -- --ignored --nocapture
cargo test -p sky-game --test it unrelenting_force -- --ignored --nocapture
```

The last five need `SKYRIM_DATA`.

### In the viewer

In the Drunken Huntsman, Unrelenting Force shouted with the key held pushes
Jenassa out of her chair, staggering, into the corner behind it:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --meet-ref e1ba9 --meet-distance 250 --shout UnrelentingForceShout \
  --act 200:meet --act 270:shout --screenshot uf.png --screenshot-at 345 370
```

A Flame Atronach read from its scroll appears where the spell met the floor:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --give ConjureFlameAtronachScroll --spell ConjureFlameAtronachScroll \
  --act 200:cast --act 250:release --screenshot atronach.png --screenshot-at 420
```

Firebolt cast at Jenassa: the fire in the hand, the bolt in flight, its
impact and the fire shader on her:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --meet-ref e1ba9 --meet-distance 400 --spell Firebolt --act 200:meet \
  --act 240:cast --act 300:release --screenshot fb.png \
  --screenshot-at 280 303 309 318
```

Sparks in both hands, with the Destruction Dual Casting perk, held together
streams as one: the lightning is dearer (2.8 times) and the stream stronger.
The player's magicka does not reach a dual Firebolt (36 times 2.8) at the
start, nor Ice Storm (127 times 2.8):

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --meet-ref e1ba9 --meet-distance 400 --perk DestructionDualCasting \
  --spell Sparks --spell-left Sparks --act 200:meet --act 240:cast \
  --act 240:castleft --act 300:release --screenshot dual.png \
  --screenshot-at 285 303
```

## Not done

The casting and shouting events of
the player's own graph; the pose matcher for the get-up and the get-up of
creatures whose graph has no ragdoll events; and the guesses marked
`TODO(unverified)` in `sky_runtime::magic`, `sky_game::combat::magic`,
`shout` and `summon`. They are tracked in #197 and #236.
