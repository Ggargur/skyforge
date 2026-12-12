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
| P | Put the next spell known in the right hand (the weapon goes away) |
| R | Cast the right hand's spell, or the staff: hold to charge, let go to cast. A concentration spell goes on while held |
| Q | The same for the left hand's spell, when there is one (otherwise the block) |
| Z | Shout the shout in the voice slot: tap for one word, hold for more |

`--spell EDID` and `--spell-left EDID` put a spell in a hand at the start; the
player learns it if it has to. A scroll given with `--give` goes in the hand
the same way (`--give ConjureFlameAtronachScroll --spell
ConjureFlameAtronachScroll`). `--shout EDID` puts a shout in the voice slot
with its words learned and unlocked. For smoke runs `--act` takes `cast`,
`release`, `castleft`, `releaseleft`, `spell`, `shout` and `shoutrelease`.
The magicka bar is the HUD's. A scroll used from the inventory goes to the
right hand and is read like a spell; each read uses one up.

A spell in flight is drawn with its projectile's model and lit with the
colour of the projectile's `LIGH`; a spell held in a hand shows its effect's
casting art (`ARTO`) at the hand and is lit with its casting light. A light
spell (Candlelight) is a point light. Spells play their `MGEF` sounds
(`SNDD`): the release sound when they go and the hit sound on whom they
reach. Effect shaders (`EFSH`), hit art and particles are not drawn.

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
the caster. Areas are in feet (64/3 units).

A fire-and-forget spell is charged for its charge time and goes when let go;
the magicka is taken then. A concentration spell is paid by the second and
ends when the magicka does.

## Effects on actors

Each effect of an item is checked before it goes on a target: its conditions
and its `MGEF`'s, the level cap of calm, fear and frenzy, and resistance.

| Archetype | What it does |
|---|---|
| Value Modifier, Dual Value Modifier | With the "recover" flag: changes the actor value while it lasts (fortify, resist, weakness). Without: deals or restores the magnitude once, or every second of its duration |
| Peak Value Modifier | Like a recovering modifier, but only the largest on a value counts (Oakflesh under Stoneflesh) |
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

The same effect of the same item from the same caster replaces the one there.
An actor that dies loses its effects. Abilities, such as a Nord's frost
resistance, are on the actor from the first time magic touches it or a script
asks for its actor values or effects, and come back when it is resurrected.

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

## Shouts

`SHOU` has up to three words (`SNAM`): the word of power (`WOOP`), the spell
shouting up to it casts and the seconds the voice then needs. The player uses
a word once it has learned it (`TeachWord`) and unlocked it (`UnlockWord`),
and only the leading words of a shout in order. An NPC uses every word.

The shout key held for less than `fShoutTime1` (0.2 s) shouts one word, for
that long two, for `fShoutTime2` (0.9 s) three, as far as the shouter's words
go; the shout goes when the key is let go, or as soon as the hold reaches the
last word. After it the voice needs the last word's recovery time ×
`ShoutRecoveryMult` and shouts nothing before.

The spell goes from the shouter's mouth along its aim like any other and costs
nothing. A cone `PROJ` (Unrelenting Force) reaches everyone within its range
and spread. Unrelenting Force's words stagger with magnitudes 0.75, 1.25 and
1.5; the last word's effect script calls `PushActorAway` with a force of 15:
the actor slides away from the shouter and is staggered until it stops. The
player is pushed the same way.

An NPC with a shout in its spell list (dragons, Draugr) and a recovered voice
shouts all its words at a foe within the spell's reach, half the times it
would cast: it aims for `fAIShoutMinAimSeconds` (2 s), its graph gets
`shoutStart`, then `shoutRelease` as the shout goes.

## Wards

A ward's effect (Accumulate Magnitude on `WardPower`) builds from 0 to its
magnitude over a second while the ward is held, and does not build again
until it is let go. A hostile spell, a scroll, a staff or a shout that reaches
the warded actor loses as much damage as the ward has left; the ward loses
it. A spell that takes the ward below 0 breaks it: the rest gets through, the
ward ends and the hand holding it lets go. Weapon enchantments and poisons go
around wards.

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
- a caster has one summon at a time: the next sends the first away.

Summons are not saved: a loaded game has none.

## Enchanted weapons, staves and poisons

A weapon's enchantment lands with each of its hits. The player's weapon pays
the enchantment's cost from its charge and stops burning when it is empty;
NPC weapons do not run out, like their arrows.

A staff casts its enchantment like a spell in the right hand, from its
charge.

A poison put on a weapon lands with its next hit, once.

Potions and poisons made by alchemy, and enchantments and enchanted items made
at the enchanter, are made forms. They are cast, worn, drunk and charged like
any other. The player can recharge a weapon with a soul gem, and trap a soul
with Soul Trap, including through the vanilla `magicSoulTrapFXScript` and the
`TrapSoul` native. See [Crafting](crafting.md#enchanting).

## NPCs

An NPC that casts starts its graph's right hand by the spell
(`MRh_SpellAimedStart`, `MRh_SpellSelfStart`, the concentration starts,
`MRh_WardStart`), and lets go with `MRh_SpellRelease_Event`. An NPC that knows a spell
restoring its own health casts it below half its health. One that knows hostile spells (or holds a staff) and has the magicka
casts the costliest it can pay for that reaches its target; within reach of
its weapon it swings half the time. A combat style whose magic weight is 0
never casts. A staggered or paralysed caster loses its cast.

## Scripts

An effect whose `MGEF` has scripts gets an `ActiveMagicEffect` object with
`OnEffectStart(target, caster)` and `OnEffectFinish`; the target's scripts get
`OnMagicEffectApply`, and `OnHit` for a hostile item. An effect that ended
gets no more updates. See
[Scripting](scripting.md#natives) for the natives.

## Saves

Section `MAGI`: the effects on actors with their time left, the abilities
applied, the spells in hands, the charge weapons have used and the poisons
on weapons. Section `SHOU`: the words learned and unlocked, the shout in each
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
cargo test -p sky-runtime --test magic
cargo test -p sky-save
cargo test -p sky-game --test magic
cargo test -p sky-runtime --test shouts
cargo test -p sky-records --release --test magic_data -- --ignored --nocapture
cargo test -p sky-records --release --test shout_data -- --ignored --nocapture
cargo test -p sky-runtime --release --test magic_real -- --ignored --nocapture
cargo test -p sky-game --release --test combat_real cast_firebolt -- --ignored --nocapture
cargo test -p sky-game --release --test combat_real unrelenting_force -- --ignored --nocapture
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

The casting art of Flames or Healing is in the hand while it is held, but it
is effect-shader geometry, drawn only with `--draw-effects` (as untextured
debug shapes) until effect shaders are rendered (#197).

## Not done

Dual casting; effect shaders, hit art and particles; the art on the hand
nodes of the skeleton (it is placed near the hands); a ragdoll for a hard
push; saving summons; the Twin Souls perk; the casting and shouting events of
the player's own graph; and the guesses marked `TODO(unverified)` in
`sky_runtime::magic`, `sky_game::combat::magic`, `shout` and `summon`.
They are tracked in #197.
