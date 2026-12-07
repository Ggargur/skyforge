# Combat

Combat so far is melee: actor values, weapons, damage, blocking and a simple
brain. Magic, archery, perks, sneak attacks and crime are not done (#103).

Sources: UESP (Combat, Armor, Block, Health, Stamina, Magicka, Classes,
Leveling), the xEdit record definitions and the Papyrus `.psc` files.

In the viewer, R attacks the actor in front and T is a power attack.

## Base stats

`sky-world` works out an actor's base stats from its `NPC_`, `RACE` and `CLAS`
records, following the template flags.

- **Auto-calculated NPCs** get attributes from the class weights (10 points a
  level, plus 5 health a level) and skills of `15 + race boost + level share`.
- **The others** take the values in their `DNAM`.

The equipped weapon is the best melee weapon in the inventory. Worn armor
carries its rating and type.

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

## Damage

| Quantity | Formula |
|---|---|
| Weapon damage | `base × (1 + skill/200)`, ×2 for a power attack |
| NPC armor rating | `ceil(rating × (1 + 1.5 × skill/100))` |
| Armor reduction | 0.12% per point of rating plus 3% per piece, capped at 80% |
| Weapon block | `30 + 0.2 × base × (1 + Block × 1.5/100)` percent, ×0.66 against power attacks, capped at 85% |
| Power attack stamina | `40 + 2 × weapon weight` |

A hit lands on the behavior graph's `HitFrame`, if the target is within the
weapon's reach × `fCombatDistance` and inside a cone in front.

## The brain

1. **Who fights.** Aggressive actors fight the nearest enemy by faction
   reaction. Anyone who is hit fights back. Allies assist.
2. **Fighting.** A fighter draws its weapon, runs within reach, faces its
   target and swings. Sometimes it blocks. Power attacks stagger.
3. **Fleeing.** A fighter flees below a health share that depends on its
   Confidence.
4. **After.** The weapon is sheathed.

While an actor fights, a combat order (approach, face or flee) replaces its
package procedure.

## Checked against real data

A Falkreath guard placed in Embershard Mine fights a bandit. Every hit matches
the formula, worked out independently in the test:

| Hit | Raw | After armor |
|---|---|---|
| Guard on bandit | 10 | 8.96 |
| Bandit on guard | 9 | 6.99 |
| Guard power attack | 20 | 17.91 |
| Player punch on bandit | 4 | 3.58 |

After the kill the guard leaves combat.

Cost: two fighters take 0.003 ms per AI tick on average.

## Tests

```sh
cargo test -p sky-game --release --test combat_real -- --ignored --nocapture
```
