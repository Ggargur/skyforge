# Character progression

Skills that improve with use, the player's level and level-ups, perk
points and perk trees, and the level that leveled things are made at.
Sources: UESP ("Skyrim:Leveling", "Skyrim:Skills", "Skyrim:Perks",
"Skyrim:Speech", "Skyrim Mod:Mod File Format/AVIF" and "/ECZN") and the
Creation Kit wiki ("Encounter Zone", "Leveled Actor"). The menus' names
come from the movies in `Skyrim - Interface.bsa`.

## Skills

Each skill's `AVIF` record holds its learning values (`AVSK`: use
multiplier, use offset, improve multiplier, improve offset) and its perk
tree. `sky_records::avif` decodes both. The runtime reads the load
order's values and falls back to the masters' values
(`sky_runtime::progression::SKILLS`), which the real-data test checks
against the records.

- **Experience from use:** use multiplier × base + use offset. The base is
  what the action is worth (UESP):
  - Weapon skills: the weapon's base damage per hit.
  - Block: the damage blocked, plus 5 for a bash.
  - Armor: the damage taken, split between light and heavy armor by the
    pieces worn.
  - Magic: the spell's base cost (per second for a concentration spell)
    times the main effect's skill usage multiplier. Wards (concentration,
    Restoration) and summons (Conjuration) learn the same way. Shouts,
    scrolls, staves and potions teach nothing.
  - Sneak: 2.5 for each second hidden within 45 feet of a hostile, 30 for
    a melee sneak attack, 2.5 for a ranged one.
  - Lockpicking: the lock's value. Pickpocket: the item's value.
  - Speech: the gold of a trade. Smithing, Alchemy, Enchanting: from
    crafting.
- **The cost of a level:** improve multiplier × level^`fSkillUseCurve` +
  improve offset. From 15 to 100 with an improve multiplier of 2 that
  comes to 528,804 experience.
- **Skill books, `IncrementSkill`, `IncrementSkillBy`, `AdvanceSkill`:**
  each raises the skill directly and keeps the experience already earned
  towards the next level.

## Level

Each skill level gained gives the player its new level ×
`fXPPerSkillRank` in character experience. The next player level costs
`fXPLevelUpBase` + level × `fXPLevelUpMult` (75 + 25 × level). When the
meter is full, a level-up waits. The game shows the level-up when the
player opens the skills menu: the level-up menu (`levelupmenu.swf`) asks
for Health, Magicka or Stamina. The chosen attribute gains
`iAVDhmsLevelUp` (10), Stamina also adds `fLevelUpCarryWeightMod` (5)
carry weight, and the player gets a perk point.

Each skill level gained adds one to the "Skill Increases" stat, and each
level-up one to "Level Increases" (`Game.QueryStat`, saved with the kill
counters in `STAT`).

Every skill-up shows the HUD's "Skill increased" notification (the
`QuestUpdateBaseInstance.ShowNotification` skill type). Its meter fills
from where the level was to where it is. When it passes the end, the
movie shows "Level up" and plays the sound itself.

## The skills menu

`statsmenu.swf` shows the ring of skills, the player's bottom bar and
the description card. The movie draws none of the constellation: the
game draws it in 3D behind the menu. Here the stars and their lines are
drawn into the movie with the drawing API, flat. The perk names are the
movie's own (`PerkNamesA`, `UpdatePerkText`). In the game the menu is
under the tween menu's "Skills". There is no tween menu here, so
**K** opens it.

- Left and right turn the ring. Up or Enter opens the faced skill's tree.
- In a tree, the arrows move to the nearest star that way and Enter
  takes the selected perk. Escape (or down from the bottom) goes back to
  the ring, and Escape on the ring closes the menu.
- A perk can be taken when the player has a point, a perk leading to it
  (or the tree's root) is taken, and the next rank's conditions hold
  (`GetBaseActorValue Smithing >= 30`, the rank before it). The card
  shows the skill level needed.

Smoke runs use `--skills-at FRAME`, `--player-xp XP` (a level-up then
waits) and `--player-level N`, with `--ui-key-at` for the keys.

## Leveled things

`sky_world::leveling` holds the player's level and the levels kept:

- **Encounter zones (`ECZN`):** a zone's level is set the first time
  something in it is leveled. It is the player's level, at least the
  zone's minimum (unless "match PC below minimum" is set) and at most
  its maximum (0 means none). Then the zone keeps that level. A
  reference is in the zone its `XEZN` names, else its cell's, else the
  zone of its cell's location or that location's nearest parent.
- **References:** a leveled actor, an NPC that scales with the player
  (PC level multiplier with its minimum and maximum), and their leveled
  inventory and outfit are made at their zone's level (the player's
  outside any zone). That level is kept for the reference. A vendor's
  chest is leveled again when it restocks.
- **Leveled lists (`LVLN`, `LVLI`):** the list picks among the entries
  of the highest level not above that level, or among all of them up to
  it when the list has "calculate from all levels".
- **Leveled spells (`LVSP`):** an `NPC_` spell list entry (`SPLO`), or
  its race's, may name a leveled spell list. It is picked when the
  actor's spells are first read, at the actor's own level (a fixed-level
  NPC's `ACBS` level; for one that scales with the player, the
  multiplier times the level it was leveled at), by the same rules as
  the other lists: chance none, "calculate from all levels", "use all",
  nested lists, and the entries `LeveledSpell.AddForm` added (Creation
  Kit wiki "Leveled Spell", UESP "Mod File Format/LVSP"). The pick is
  the reference's own (a hash of its id), so it keeps its spells.
- **Level modifier (`XLCM`):** a placed reference may carry Easy, Medium,
  Hard, Very Hard or None (UESP "Mod File Format/REFR"). The level it is
  made at is its zone's (or the player's) times `fLeveledActorMultEasy`
  (0.33), `...Medium` (0.67), `...Hard` (1.0) or `...VeryHard` (1.25),
  at least 1, from `Skyrim.esm`; None, no modifier and a value outside
  0 to 4 leave it alone. `TODO(unverified)`: the modifier is applied to
  the zone's locked level, not before the zone's bounds.

### Resets

A cell resets when the player has been away from it for
`iHoursToRespawnCell` game hours (240), or `iHoursToRespawnCellCleared`
(720) when it was cleared (UESP "Skyrim:Leveling", the Creation Kit wiki
"Encounter Zone"; the values are `Skyrim.esm`'s). A cell is cleared here
when every placed actor that would attack the player on sight (its
aggression and its factions' reaction, as combat has it; in the vanilla
data the draugr and the bandits do so by aggression, not by an enemy
faction) was dead as the player left; there is at least one.
`TODO(unverified)`: the original flags the location as cleared by its own
rules.

The game tells the world when it assembles, shows and hides a cell. A
cell assembled when it is due resets then, before its actors are made:

- the levels kept for its references are dropped, so they level anew at
  the player's level then (and their spells, factions, perks, actor
  values and effects are worked out again), except the references whose
  encounter zone has "never resets";
- a cell whose zone never resets does not reset at all;
- the zone's locked level is dropped, unless another shown cell is in
  the zone, so the zone locks again at the player's level then.
  `TODO(unverified)`: the original resets a zone when all its cells have
  reset.

A cell the player never left, or is in, does not reset. A cell shown
when the game is saved counts as left at the save. References in a
worldspace's persistent cell never reset (#224).

What else comes back, for the references of the cell the runtime has
seen (`sky_runtime::cell_resets`; the world lists the cell's references
with the reset, and a reference whose own encounter zone never resets is
left alone):

- A dead actor whose `NPC_` has the Respawn flag (`ACBS` 0x08) and is
  neither unique (0x20) nor essential (0x02, or an alias with the
  Essential flag, or a script that made it so) stands alive again where
  its record placed it, with its actor values, effects and inventory as
  new (CK "Actor Data", UESP "Mod File Format/NPC_"). An actor of a
  leveled list is the `NPC_` the list gives. One that starts dead, or is
  disabled, stays as it is. The flags are the base data's: an NPC that
  uses a template's base data has the template's (`TODO(unverified)`
  that "Use Base Data" covers them; the vanilla bandits, draugr and
  skeevers respawn read so).
- A living actor that levels anew rolls its inventory again at the new
  level (`TODO(unverified)`: that the original does it for the living).
- A container with the Respawn flag (`CONT` `DATA` 0x02) that was filled
  empties and rolls its contents again, at the player's level and with a
  new seed; one without the flag keeps what the player left in it.

None of this has a save section of its own: the dead flag, the actor's
place and the inventories are in the sections they are saved in, and when
a cell resets follows from `RSET`. Saves from before load as they did.

The player's level, its experience, the perk points and the kept levels
are saved in the `PROG` section. Saves made before it load at level 1.
When the player left each cell (the game hour and whether it was cleared)
is saved in the `RSET` section; a save without it loads with no cell left,
so none resets until the player leaves it.

## Barter

Prices follow only the player's Speech and perks. In the vanilla game a
vendor's own Speech changes nothing (UESP "Skyrim:Speech"). A test
checks this on Belethor.

## Smithing quality

Improving a weapon or armor at a grindstone or workbench already follows
the player's Smithing skill and perks (Fine to Legendary), per hand; see
[Crafting](crafting.md). The skill now goes up from it like any other.

## Not done

Tracked on #200:

- Trainers: the training menu, its costs (`fTrainingMultCost`,
  `iTrainingExpertCost`, `iTrainingMasterCost`) and the five trainings
  per level.
- What a cell reset leaves out (#224): references in a worldspace's
  persistent cell, and the open rules for resetting a zone, for a cleared
  location and for where the level modifier applies.
- Legendary skills, the 3D constellation, the sky's camera, and the
  perk star textures.
- Experience for Alteration, Illusion and Conjuration spells with no
  target is given like any other spell; UESP notes some exceptions
  (`TODO(unverified)` in `sky_runtime::magic`).
