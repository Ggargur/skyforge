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

The player's level, its experience, the perk points and the kept levels
are saved in the `PROG` section. Saves made before it load at level 1.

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
- Leveled spells (`LVSP`), the leveled actor difficulty
  (`fLeveledActorMult*`, `XLCM`), and cells and zones resetting (a
  reference keeps its first level for good).
- Legendary skills, the 3D constellation, the sky's camera, and the
  perk star textures.
- Experience for Alteration, Illusion and Conjuration spells with no
  target is given like any other spell; UESP notes some exceptions
  (`TODO(unverified)` in `sky_runtime::magic`).
