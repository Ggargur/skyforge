# Magic

Spells, enchantments, scrolls and potions: the records, what a cast costs,
how a spell reaches its target, the effects it leaves on actors, resistances,
enchanted weapons and staves, and NPCs that cast. Part of combat (#103); see
[Combat](combat.md) for weapons and the brain.

Sources: UESP (Magic, Magic Resistance, Magicka, Spells, the effect pages),
the xEdit record definitions (`MGEF`, `SPEL`, `ENCH`, `SCRL`, `ALCH`, `PROJ`,
`CSTY`), the Papyrus `.psc` files and the game settings in the load order.

## In the viewer

| Key | Action |
|---|---|
| Z | Put the next spell known in the right hand (the weapon goes away) |
| R | Cast the right hand's spell, or the staff: hold to charge, let go to cast. A concentration spell goes on while held |
| Q | The same for the left hand's spell, when there is one (otherwise the block) |

`--spell EDID` and `--spell-left EDID` put a spell in a hand at the start; the
player learns it if it has to. For smoke runs `--act` takes `cast`, `release`,
`castleft`, `releaseleft` and `spell`. The magicka bar is the HUD's.

A spell in flight, a spell being held and a light spell (Candlelight) are
shown as a point light. There are no spell models, particles or shaders yet.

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
| Summon Creature | Not done: counted and ignored |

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

An NPC that knows a spell restoring its own health casts it below half its
health. One that knows hostile spells (or holds a staff) and has the magicka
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
applied, the spells in hands, the charge weapons have used and the poisons on
weapons. `ActiveMagicEffect` script objects are saved with the VM and find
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
cargo test -p sky-records --release --test magic_data -- --ignored --nocapture
cargo test -p sky-runtime --release --test magic_real -- --ignored --nocapture
cargo test -p sky-game --release --test combat_real cast_firebolt -- --ignored --nocapture
```

The last three need `SKYRIM_DATA`.

## Not done

Summons, wards, scrolls and potions for the player, shouts, perks, dual
casting, spell models and shaders, casting animations, and the guesses marked
`TODO(unverified)` in `sky_runtime::magic` and `sky_game::combat::magic`
(#156).
