# Character progression

Skills that improve with use, the player's level and level-ups, perk
points and perk trees, and the level that leveled things are made at.
Sources: UESP ("Skyrim:Leveling", "Skyrim:Skills", "Skyrim:Perks",
"Skyrim:Speech", "Skyrim Mod:Mod File Format/AVIF" and "/ECZN") and the
Creation Kit wiki ("Encounter Zone", "Leveled Actor"). The menus' names,
and where the skills ring puts its names, come from the movies in
`Skyrim - Interface.bsa`, whose compiled ActionScript was read
([Sources of the menus](ui.md#sources-of-the-menus)).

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
game draws it in 3D behind the menu, and so does this one
([below](#the-3d-constellation)). The perk names are the movie's own
(`PerkNamesA`, `UpdatePerkText`). In the game the menu is under the tween
menu's "Skills" (**Tab**, [below](#the-tween-menu)) and also opens
directly with **K** ("Quick Stats").

- Left and right turn the ring. Up or Enter opens the faced skill's tree.
- In a tree, the arrows move to the nearest star that way and Enter
  asks to take the selected perk. Escape (or down from the bottom) goes back to
  the ring, and Escape on the ring closes the menu.
- A perk can be taken when the player has a point, a perk leading to it
  (or the tree's root) is taken, and the next rank's conditions hold
  (`GetBaseActorValue Smithing >= 30`, the rank before it). The card
  shows the skill level needed.
- Before a perk is taken the game asks (`sStatsPerkConfirm`): Yes (Enter)
  takes it, No (Tab, or Escape) does not (UESP,
  [Skyrim:Leveling](https://en.uesp.net/wiki/Skyrim:Leveling)). A perk that
  cannot be taken asks nothing.

- The mouse: on the ring a click on another skill's name turns to it and
  a click on the faced one's opens its tree; so does a click among a
  neighbour's or the faced skill's stars (the same page: one goes through
  the skills by clicking with the mouse; the areas are ours, unverified).
  In a tree the pointer over a star selects it without moving the camera,
  a click on a star moves it there and asks to take its perk and a click
  on the skill's name leaves the tree. A click is a press and a release in
  the same place. The movie itself answers the mouse with nothing to the game
  (tried over the whole ring), so these rules are the menu's own
  (`sky_ui::stats_menu`; the names' places are the movie's layout, 67%
  down the window and 230, then 140, of 1280 stage pixels apart).
  `TODO(unverified)`: whether the original selects by hover or by click;
  the wheel is not read.

Smoke runs use `--skills-at FRAME`, `--player-xp XP` (a level-up then
waits) and `--player-level N`, with `--ui-key-at` for the keys.

### The 3D constellation

`sky_game::constellation` draws what the movie leaves out, from the
masters' own meshes, in a scene of its own with the world left out
(`Renderer::set_world_hidden`: no sky, landscape, grass, rain or water; the
frame's plan is the sky scene's alone):

- `Interface\INTPerkSkydome.nif`: the nested star and nebula domes (the
  blended effect shapes, with their `INTStarsTile` and `INTfullNebula`
  textures and `GradNebulas` gradients) and the eighteen constellation
  images (`cImage00`..`17`, `INTConstellationImages.dds`) on a ring of
  eighteen slots (`Point00`..`17`, 99.34 units from the middle, 20
  degrees apart, clockwise from +Y).
- `Interface\INTPerkStars01.nif` (a perk star: a billboarded flare and
  two glows) and `Interface\INTPerkLine01.nif` (the beam between two
  stars) for the trees, drawn in a second scene over the dome: the blended
  domes would sort nearer than the stars.

All eighteen trees stand in the sky at once, each beyond its slot's
`Point`, and only the faced skill's picture is drawn (UESP's
[picture of the menu](https://en.uesp.net/wiki/File:SR-menu-Skills_Menu.jpg)).
A perk's star is at the `Point`, plus 5 units to the viewer's left per
column of its grid place (counted from half the tree's greatest column),
15 outward and 9 up per row, and 5 up. A grid place is the `AVIF` node's
cell plus its offset. The numbers are the game settings
`fStatsStarXIncrement`, `Y`, `Z` (5, 15, -9) and `fStatsStarZInitialOffset`
(Creation Kit wiki, [Category:Settings](https://ck.uesp.net/wiki/Category:Settings));
which way they count was fitted to 41 stars of that picture, which a
real-data test holds to within a pixel.

The camera stands in the middle of the ring at height 0 and looks at the
height 5 (`fStatsSkillsLookAtZ`) over the faced `Point`, 52.3 degrees high
(fitted; `fStatsCameraFOV` says 50). Turning to another skill swings it
round by the shorter way, easing out. In a tree it stands 8 units before
the chosen star (`fStatsStarCameraOffsetY`) and looks 1 above it
(`fStatsStarLookAtZ`). Stars are drawn at `fStatsStarScale` (0.15) and
beams `fStatsLineScale` (0.1175) wide, each playing one of its model's own
sequences: `Owned` for a taken perk, `Unlocked` for one that may be taken,
`Locked` otherwise, `Selected` for the one marked in a tree; a beam is
`Unlocked` between two taken perks. The menu is told where the stars show,
so that the perk names sit on them and the mouse reads them. A scene plays
512 effects at most and the game's trees need 352; when a mod's need more,
the trees farthest round the ring from the faced one are not drawn. Without the
models in the data the movie draws the open tree flat.
`TODO(unverified)`: the view inside a tree (no picture of it was measured),
the easing, and which sequence the game plays for which state.

The image on slot `NN` is the quad `cImageNN`, and the menu gives the
movie the skills in that order (`sky_ui::stats_menu::RING`: enchanting,
smithing, heavy armor, block, two-handed, one-handed, archery, light
armor, sneak, lockpicking, pickpocket, speech, alchemy, illusion,
conjuration, destruction, restoration, alteration), so a step to the right
on the ring turns the camera one slot to the right, all the way round. The
movie takes whatever order `StatsMenu.SkillStatsA` has. Which skill each
picture is was read off the picture (the anvil is Smithing, two hands on
a sword Two-Handed, one arm with a sword One-Handed); a real-data test
pins which part of `INTConstellationImages.dds` each slot shows.
`TODO(unverified)`: that the original hands the movie this order and opens
on Enchanting the first time.

### Legendary skills

A skill at 100 shows the movie's "Legendary" button in place of the perk
count (`ShowLegendaryButtonHint`) and its card shows how many times it
was made legendary. Space on the faced skill asks twice (the game
settings `sLegendaryResetConfirm` and `sLegendaryResetSecondConfirm`,
Yes or No each). On the second Yes the skill goes back to 15, every perk
the player took in its tree is removed and each rank's perk point comes
back, the skill's experience towards its next level starts again, and its
legendary count goes up (at most 100). The player's level and experience
are untouched. The count is saved (section `PROG`). The 15 is UESP
"Skyrim:Skills"'s: the game settings have no value for it.

## Trainers

A trainer is an actor whose class (`CLAS` `DATA`) names a skill it
teaches and the most it takes the skill to (50, 75 or 90 for the vanilla
Journeyman, Expert and Master classes). Its training topic's fragment runs
`Game.ShowTrainingMenu` on it (the topic is already behind
`GetOffersServicesNow`, [Dialogue](dialogue.md#service-topics)), which
opens `trainingmenu.swf` (`sky_ui::training_menu`): the skill, the
trainer's rank, the player's way to the next level, the trainings taken
this level out of the allowed, the cost and the player's gold. E, Enter
or Space train and Escape or Tab leave.

A training takes the gold and raises the skill by one level, which counts
for the player's level like any other skill-up. It is refused (with the
game settings' texts `sCanNotTrainHigher`, `sCanNotTrainAnymore`,
`sInsufficientGoldToTrain`) at the trainer's most or at 100, after
`iTrainingNumAllowedPerLevel` (5 without the setting) at this level, or
without the gold. Each training adds one to the misc stat "Training
Sessions". The count goes back to 0 at each
level-up and is saved (section `PROG`). `--train-with FORM_ID` opens the
menu with a placed trainer for smoke runs (`--give Gold001:500` gives the
gold).

The cost is `fTrainingMultCost` (10) times the skill's current level,
plus 50, times 1 up to level 50, `iTrainingExpertCost` (3) above 50 and
`iTrainingMasterCost` (5) above 75: 10, 30 or 50 times the level plus 50
(UESP "Skyrim:Trainers": 20 to 50 costs 250 + 260 + ... + 540, Faendal at
15 asks 200). The 50 added is a constant here (no setting names it).
`TODO(unverified)`: that the cost follows the skill and not the trainer,
and the rank names (Apprentice to 25, Journeyman to 50, Expert to 75,
Master above).
Gold goes to no one: the trainer's own gold does not grow (#235).

## The tween menu

**Tab** opens `tweenmenu.swf` (`sky_ui::tween_menu`): Skills above, Magic
to the left, Items to the right and Map below, with the level and its
meter and the date over a bar below. The arrows pick an entry and Enter
opens it, or the pointer over an entry highlights it and a press opens it
([UI](ui.md#how-it-works)); Escape or Tab close the menu. Skills, Magic and
Items open their menus over it (it stands hidden and shows again when they
close; see [UI](ui.md#magic-menu)). The map is not done: Map says "The map
is not available." and leaves the menu up (#200). The date counts from the
start the `GameDay`, `GameMonth` and `GameYear` globals name (the 17th
of Last Seed, 4E 201 in Skyrim.esm; `TODO(unverified)`: its weekday
Morndas and the text's order).

## Leveled things

`sky_world::leveling` holds the player's level and the levels kept:

- **Encounter zones (`ECZN`):** a zone's level is set when the player
  enters it: a cell in it is shown, or a reference in it is loaded
  (Creation Kit wiki "Encounter Zone", read as a web search's summary
  only; `TODO(unverified)` that the exterior cells loaded around the
  player count). It is the player's level, at least the
  zone's minimum (unless "match PC below minimum" is set) and at most
  its maximum (0 means none). Then the zone keeps that level. A
  reference is in the zone its `XEZN` names, else its cell's, else the
  zone of its cell's location or that location's nearest parent.
- **References:** a leveled actor, an NPC that scales with the player
  (PC level multiplier with its minimum and maximum), and their leveled
  inventory and outfit are made at their zone's level (the player's
  outside any zone). A vendor's chest is leveled again when it
  restocks. When the level is kept is said below.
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

### Looking and deciding

Reading who a leveled actor is decides nothing. A condition (race, sex,
level, factions, spells, perks, actor values), an alias search, a name,
`GetItemCount` and the appearance of a cell being assembled are **looks**:
they keep no level and fix no zone. A look is worked out from the kept
levels and the player's level, so it is the same for as long as they are,
and it agrees with what is decided later at the same levels. If the player
levels up in between, a leveled list may give another entry when the actor
is decided, so an actor an alias picked by its race may then be of another
race. `TODO(unverified)`: whether the original keeps a pick from an alias
search. What a look reads is cached by level and never saved.

A prefetched cell's actors are drawn before the player enters it. If the
player levels up in between, each keeps the level its body was picked at
(`Runtime::actor_drawn_at`, when the cell loads), so what is shown is what
fights; its zone is fixed at the level of the entry. Loading a save drops the
prefetched spaces and the one left behind (`Travel::discard_staged`).

A level is **decided** (kept for the reference and saved):

- when the reference is loaded near the player
  (`Runtime::reference_loaded`), which also enters its zone;
- when something about an actor is changed and so stored, which fixes no
  zone: the natives that give or take items or equip them (`AddItem`,
  `RemoveItem`, `RemoveAllItems`, `DropObject`, `EquipItem`, and the other
  callers of the inventory fill, a container's included), those that change
  actor values (`SetActorValue`, `ModActorValue`, `ForceActorValue`,
  `RestoreActorValue`, `DamageActorValue`, `Kill`, `Resurrect`, the bleedout
  natives), factions (`AddToFaction`, `SetFactionRank`,
  `RemoveFromFaction`), spells, shouts and perks, and an ability or other
  magic effect applied to it. `TODO(unverified)`: the original's moment for
  an actor a script changes while it is not loaded.

`GetActorValue`, `HasMagicEffect` and `HasMagicEffectKeyword` apply an
actor's abilities first; an actor with one to apply is decided by it.

A save from before this keeps the levels and zones it holds, including
those a search had fixed.

### Resets

A cell resets when the player has been away from it for
`iHoursToRespawnCell` game hours (240), or `iHoursToRespawnCellCleared`
(720) when it was cleared (UESP "Skyrim:Leveling", the Creation Kit wiki
"Encounter Zone"; the values are `Skyrim.esm`'s). A cell is cleared here
when every placed actor that would attack the player on sight (its
aggression and how it regards the player, as combat has it; in the vanilla
data the draugr and the bandits do so by aggression, not by an enemy
faction) was dead as the player left; there is at least one.
`TODO(unverified)`: the original flags the location as cleared by its own
rules.

#### Clearing

A location is cleared when all its bosses are dead (CK wiki "Cell Reset";
the special references of type `Boss` in `LCTN` `LCSR`/`ACSR`), or when a
script sets it. `IsCleared` and `GetLocationCleared` then answer yes, its
cells wait the longer time, the world map adds `sCleared` to its marker's
name and, for a location with `LocTypeClearable`, "Dungeons Cleared" goes
up. It stays cleared after a reset (UESP "Skyrim:Dungeons").
`TODO(unverified)`: a disabled boss is not waited for, and the wording on
the map.

#### Placed objects

A reset also puts back the placed objects of the cell: an item the player
or a script took lies there again (what was taken stays in the inventory),
an item moved goes back (other objects are moved back by their own
scripts, if at all), a lock is locked again and a leveled item is rolled
anew. What stays: what the player dropped, those a quest alias holds and
those flagged "No Respawn" (CK wiki "Cell Reset"), and persistent items
(`TODO(unverified)`: that page exempts none).
A taken reference with a script of its own or of its base does not lie
there again (`TODO(unverified)`: the original makes a new copy).
Enable states do not change.

The game tells the world when it assembles, shows and hides a cell. A
cell assembled when it is due resets then, before its actors are made:

- the levels kept for its references are dropped, so they level anew at
  the player's level then (and their spells, factions, perks, actor
  values and effects are worked out again), except the references whose
  encounter zone has "never resets";
- a cell whose zone never resets does not reset by itself;
- the zone's locked level is dropped, unless another shown cell is in
  the zone, so the zone locks again at the player's level then.
  `TODO(unverified)`: the original resets a zone when all its cells have
  reset.

A cell the player never left, or is in, does not reset by itself. A cell
shown when the game is saved counts as left at the save.

`Cell.Reset` (CK wiki "Reset - Cell",
<https://ck.uesp.net/wiki/Reset_-_Cell>) flags a cell: it resets the next
time it is assembled, whatever its timer, also in a zone that never
resets (a reference of another such zone stays). A cell the player is in
waits until he has left it; an exterior cell is not flagged (CK wiki
"Cell Reset", <https://ck.uesp.net/wiki/Cell_Reset>). The flags, each
with whether the player was in the cell, are at the end of `RSET`. The 21
shipped calls are quests readying a dungeon as they are taken up.
`TODO(unverified)`: "Cell Reset" says a scripted reset also cleans up what
the player dropped in the cell, which is not done.

What a quest alias holds in a container or on an actor stays through a
reset, with `ObjectReference.Reset` too (CK wiki "Cell Reset"): four of
those quests put a quest item in a chest and flag its cell, or flag it and
then put the item in. Only the references an alias holds are spared, not
what an alias gives through its own inventory.

A persistent reference resets with the cell it stands in. Those in an
interior's persistent group are part of that cell's references already.
A worldspace's persistent cell is never assembled, so its references
stand in the grid cell their record's position falls in (the one that
loads them with it): that cell's reset takes them along, their zone is
that cell's (or their own `XEZN`), and they count when deciding whether
the cell is cleared. One that stands where no plugin defines a cell has no
cell to reset it. `TODO(unverified)`: the original's rule for where a
persistent reference belongs for resets and zones; no public source
found.

What else comes back, for the references of the cell the runtime has
seen (`sky_runtime::cell_resets`; the world lists the cell's references
with the reset, and a reference whose own encounter zone never resets is
left alone):

- A dead actor whose `NPC_` has the Respawn flag (`ACBS` 0x08) and is
  neither unique (0x20) nor essential (0x02, or an alias with the
  Essential flag, or a script that made it so) stands alive again where
  its record placed it, with its actor values, effects and inventory as
  new (CK "Actor Data", UESP "Mod File Format/NPC_"). An actor of a
  leveled list is the `NPC_` the list gives. One that starts dead, is
  disabled or is flagged "No Respawn" stays as it is (the flag keeps a
  container's contents too). The flags are the base data's: an NPC that
  uses a template's base data has the template's (UESP "Mod File
  Format/NPC" lists Respawn under "Use Base Data"; of the masters'
  2,988 records with that flag and a template, 3 differ in it).
- A living actor that levels anew rolls its inventory again at the new
  level (`TODO(unverified)`: that the original does it for the living),
  unless it is out of the cell its record places it in (a follower away
  from home). One the AI walked out and back, or moved to the cell it
  stands in, is not out of it; for a persistent actor of a worldspace
  the cell it stands in counts as well as the persistent cell.
- A container with the Respawn flag (`CONT` `DATA` 0x02) that was filled
  empties and rolls its contents again, at the player's level and with a
  new seed; one without the flag keeps what the player left in it.

Scripts start over too (CK wiki "Cell Reset", "OnReset -
ObjectReference"): every script on a reference of the cell gets its
variables and properties as the plugin gives them, what it was doing ends
(a wait, a latent call, an event queued for it), what it registered for is
gone, and `OnInit` runs again. `OnReset` follows the reference's next
`OnCellAttach`, also to the aliases holding it; where it stands among
`OnLoad` and `OnCellLoad` is not said (here: before them,
`TODO(unverified)`). A script of another object that was inside a call to
one of these goes on, the call giving None (`TODO(unverified)`).

What a mistake here would break, and what the pages say of each:

- **Persistent references** reset like the others, but for where an item
  lies ([Placed objects](#placed-objects)): no page exempts them,
  and `OnInit` is "called again when an object is reset" (CK wiki
  "OnInit").
- **Quest and alias scripts** keep their variables: "Quests and their
  state information" do not reset. A reference an alias holds has its own
  scripts reset, and the alias gets `OnReset` with it. "Cell Reset" says
  such objects are protected from "some features"; the shipped
  `defaultOnResetTestAndDisable` expects the event and the start over
  (`TODO(unverified)` that nothing more of them is spared).
- **Left as they are**: a reference flagged "No Respawn" or in a zone
  that never resets ("Any scripts on that object will also not reset"),
  an actor that would not come back from the dead (unique, essential, no
  Respawn flag, a teammate, out of its record's cell;
  `TODO(unverified)` for all but the flag), what the player took or
  dropped, what is loaded elsewhere, and references made at play
  (`PlaceAtMe` ones "never reset").

In the masters 31261 placed references carry scripts, 21233 of them in
cells that reset (7017 persistent, 239 forced into an alias). 692 scripts
are on those, 367 of which keep a variable or a state (14534 references)
and 68 of which have `OnReset` (6809 references).

#### `ObjectReference.Reset`

A script asks for one reference's reset (`sky_runtime::reset_natives`; CK
wiki "Reset - ObjectReference",
<https://ck.uesp.net/wiki/Reset_-_ObjectReference>): back to its editor
place, or to the target when the reference is loaded; its inventory as
new, whatever a container's Respawn flag; an actor alive again, with full
values and no effects but its abilities', its factions kept. A door or
container gets its record's lock and open state back. The enable state
stays. A reference made at play has no editor place and stays where it
is.

It does not start the reference's scripts over or send `OnReset`: shipped
traps call `self.Reset()` in `OnReset` and go on (`TODO(unverified)` for
the native; CK wiki "ResetReference" says the console command leaves
script variables).

`ObjectReference.Reset` has no save section of its own: the dead flag, the
actor's place, the inventories and the scripts' variables are in the
sections they are saved in, and when a cell resets follows from `RSET`,
which also lists the references still waiting for their `OnReset`. Saves
from before load as they did.

The player's level, its experience, the perk points and the kept levels
are saved in the `PROG` section. Saves made before it load at level 1.
When the player left each cell (the game hour and whether it was cleared)
is saved in the `RSET` section, with the cells `Cell.Reset` flagged; a save
without it loads with no cell left,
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

- The tween menu's Map entry (the map is not done).
- What a cell reset leaves out (#224, #228): the open rules for
  resetting a zone, for a cleared location, for where the level modifier
  applies and for where a persistent reference belongs.
- The sky's skill order, and the view inside a tree (see the 3D
  constellation above).
- Experience for Alteration, Illusion and Conjuration spells with no
  target is given like any other spell; UESP notes some exceptions
  (`TODO(unverified)` in `sky_runtime::magic`).
