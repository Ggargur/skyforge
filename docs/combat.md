# Combat

Combat so far: actor values, weapons and armor, melee, blocking with weapon
or shield, bashes, bows and crossbows, the player's gear and death, difficulty
and a simple brain. Spells, enchantments and staves are in [Magic](magic.md).
Perks, detection, sneak attacks and crime are in
[Perks, stealth and crime](perks-and-crime.md).

Sources: UESP (Combat, Armor, Block, Archery, Difficulty, Health, Stamina,
Magicka, Classes, Leveling), the xEdit record definitions, the Papyrus `.psc`
files and the game settings in the load order (`GMST`).

## In the viewer

| Key | Action |
|---|---|
| R | Attack the actor in front. With a bow: hold to draw, let go to shoot |
| T | Power attack |
| Q (hold) | Block. R while blocking is a bash |
| X | Change to the next weapon carried, then bare hands |
| Z | Put the next spell known in the right hand. See [Magic](magic.md) |
| Left Ctrl | Start or stop sneaking. See [Perks, stealth and crime](perks-and-crime.md) |
| E on a body | Take back the arrows stuck in it |

There is no inventory menu yet. `--give EDID[:N]` and `--equip EDID` put gear
on the player at the start, and `--difficulty` sets the difficulty. See
[Getting started](getting-started.md#fights).

## Base stats

`sky-world` works out an actor's base stats from its `NPC_`, `RACE` and `CLAS`
records, following the template flags.

- **Auto-calculated NPCs** get attributes from the class weights (10 points a
  level, plus 5 health a level) and skills of `15 + race boost + level share`.
- **The others** take the values in their `DNAM`.

An NPC fights with the best melee weapon in its inventory, and carries the
best bow or crossbow with the best ammunition that fits it. Worn armor carries
its rating, type and biped slots; a shield is the armor on slot 39.

The player starts at 100 health, magicka and stamina, and is fixed at level 1.

## Actor values

Actor values live in `sky-runtime` as plain data per actor: base, permanent,
temporary and damage. They are created on first use and saved with the game.

- **Natives:** `GetActorValue`, `GetBaseActorValue`, `SetActorValue`,
  `ModActorValue`, `ForceActorValue`, `RestoreActorValue`, `DamageActorValue`,
  `GetActorValuePercentage`, `IsBleedingOut`, `IsInCombat`, `GetCombatState`,
  `GetCombatTarget`, `StartCombat`, `StopCombat`.
- **Regeneration** uses the UESP rates and their in-combat multipliers.
- **Health at 0** goes through the `Kill` path. Essential actors bleed out,
  and so do protected ones unless the player killed them.
- **Events:** hits send `OnHit`; combat changes send `OnCombatStateChanged`.

Game settings are read once from the `GMST` records.

## The player's gear

The runtime keeps an inventory per holder: item counts and the set of
equipped forms. It is saved with the game (see [Saves](saves.md)). What an
item is, and what equipping it takes off, comes from the records:

- a weapon replaces the weapon in hand; one held in both hands (two-handed,
  bow, crossbow) also takes off the shield;
- a shield takes off a weapon held in both hands;
- armor takes off whatever covers one of its biped slots;
- ammunition replaces the ammunition equipped.

The gear the player fights with is worked out from the equipped forms, again
after every load. The Papyrus item natives (`AddItem`, `EquipItem`, ...) are
not bound to it yet.

## Damage

| Quantity | Formula |
|---|---|
| Weapon damage | `base × (1 + skill/200)`, ×2 for a power attack |
| Bow damage | `(bow + arrow) × (1 + Archery/200)`, × the draw |
| NPC armor rating | `ceil(rating × (1 + 1.5 × skill/100))` a piece |
| Player armor rating | `ceil(rating × (1 + 0.4 × skill/100))` a piece |
| Armor reduction | 0.12% per point of rating plus 3% per piece, capped at 80% |
| Weapon block | `30 + 0.2 × weapon damage × (1 + Block × 2/100)` percent |
| Shield block | `45 + 0.2 × shield rating × (1 + Block × 2/100)` percent |
| Block against a power attack | × 0.66 |
| Block cap | 70% |
| Bash damage | `base × (min + Block/100 × (max − min))`; base is half the shield's rating, or the weapon's damage |
| Power attack stamina | `40 + 2 × weapon weight` |
| Bash stamina | 35 |
| Difficulty | damage the player deals ×2, 1.5, 1, 0.75, 0.5, 0.25 and takes ×0.5, 0.75, 1, 1.5, 2, 3 from Novice to Legendary |

The numbers are the game settings (`fArmorRatingMax`, `fArmorRatingPCMax`,
`fBlockWeaponBase`, `fShieldBaseFactor`, `fBlockMax`, `fStaminaBashBase`, `fDiffMultHPByPC*`, `fDiffMultHPToPC*`, ...);
a load order that changes them changes the result. The bash range is 5% to
25% for NPCs and 10% to 25% for the player.

The shield block's Block term is a guess: it is taken as the weapon block's
(`fBlockSkillMult`, 0.02 a point). Tests reported on UESP's Block talk page
suggest 0.015 a point and a cap of 85% instead of `fBlockMax` (#127).

A swing lands on the behavior graph's `HitFrame`, if the target is within the
weapon's reach × `fCombatDistance` and inside a cone in front. A block only
counts against what comes from the front. A bash staggers, reaches
`fCombatBashReach` (141 units) and is not blocked.

## Bows

- **Draw.** The arrow is nocked after 0.4 s and the bow is fully drawn after a
  further `1.66 s / bow speed`. Let go earlier, the shot is weaker and slower.
  Before the arrow is nocked there is no shot. A crossbow has to be loaded
  for as long and always shoots at full power.
- **Ammunition.** Bows shoot arrows and crossbows shoot bolts (`AMMO`). The
  player uses one up per shot; NPCs do not (UESP).
- **Flight.** The arrow flies as its `PROJ` record says: its speed at full
  draw (3600 units a second for the vanilla arrows) and its gravity factor
  (0.35), up to its range. It hits the first living actor or the first solid
  thing on its way.
- **After the hit.** An arrow that hits the world stays stuck there for
  `fAttachedArrowAgeMax` (10 s). One that hits an actor goes to that actor's
  inventory `iArrowInventoryChance` percent of the time (33) and can be taken
  back from the body.

## The brain

1. **Who fights.** Aggressive actors fight the nearest enemy by faction
   reaction. The player counts once the actor has detected it: by sight,
   light, sound and Sneak skill, not by distance alone (see
   [Detection](perks-and-crime.md#detection-and-sneaking)). Anyone who is hit
   fights back. Allies assist. A guard arrests a player with a bounty.
2. **Fighting.** A fighter draws its weapon, runs within reach, faces its
   target and swings. Sometimes it blocks, or bashes instead. Power attacks
   and bashes stagger.
3. **Shooting.** A fighter with a bow and arrows for it shoots from afar: it
   draws for the bow's full draw time and looses at the target's chest,
   allowing for the drop, off by up to `fBowNPCSpreadAngle` (4°). It holds
   the shot while something stands between it and the target. When the
   target comes close it puts the bow away and takes its melee weapon, and
   the other way round.
4. **Fleeing.** A fighter flees below a health share that depends on its
   Confidence.
5. **After.** The weapon is sheathed.

While an actor fights, a combat order (approach, face or flee) replaces its
package procedure.

The animations are the behavior graph's own: `blockStart`/`blockStop` and
`bashStart` with a shield in the left hand, `bowAttackStart` and
`attackRelease` for a bow. The bow hangs from the back and is held in the
left hand.

## The player's death

The player is not essential: at 0 health it dies. It can no longer move, act
or save, the actors fighting it stop, and after `fPlayerDeathReloadTime` (5 s)
the newer of the quicksave and the autosave loads. Without a save the player
stays dead. A dead player cannot activate anything, and a conversation it was
in ends.

A load ends the conversation, the player's block and draw, and removes the
arrows in the air.

## Checked against real data

A Falkreath guard placed in Embershard Mine fights a bandit, and the player
fights the bandit with gear given to it. Every hit matches the formula, worked
out independently in the test. The actors' own perks count: the bandit's
`crNerfDamage05` halves its weapon damage, and the guard's
`CWGuardExtraDamageToPlayer` adds a quarter against the player.

| Hit | Raw | Dealt |
|---|---|---|
| Guard on bandit | 10 | 8.96 |
| Bandit on guard | 4.5 | 3.50 |
| Guard power attack | 20 | 17.91 |
| Bandit on guard, blocked with a shield | 4.5 | 1.68 |
| Guard bash | 1.28 | 1.14 |
| Player punch on bandit | 4 | 3.58 |
| Player iron sword on bandit | 7.7 | 6.90 |
| Bandit on player's iron shield | 4.5 | 2.10 |
| Bandit power attack on player's iron shield | 9 | 5.66 |
| Player shield bash | 1.3 | 1.16 |
| Player hunting bow and iron arrow, full draw | 16.13 | 14.44 |
| Guard Imperial bow and steel arrow on player | 29.09 | 29.09 |
| Bandit on player, Legendary | 4.5 | 13.5 |
| Bandit power attack on player, Legendary | 9 | 27 |

The player's arrow covers 3006 units in 0.82 s. The guard's graph plays
`bow_drawlight`, `bow_idledrawn` and `bow_release`; its shield block plays
`shd_blockidle` and its bash `shd_blockbash`. On Legendary the bandit kills
the player in three blows and then leaves combat.

All 54 `AMMO` and 236 `PROJ` records of the vanilla masters decode.

Cost: two melee fighters take 0.004 ms per AI tick on average, an archer and
its arrows 0.002 ms. Game settings are read once, never in a frame.

## Tests

```sh
cargo test -p sky-game --test combat
cargo test -p sky-game --release --test combat_real -- --ignored --nocapture
```

The first runs fights in a synthetic world. The second needs `SKYRIM_DATA`.

The damage of vanilla actors includes their perks: a bandit's blows are
halved by `crNerfDamage05`, and a guard's are a quarter harder on the player.
