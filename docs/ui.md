# UI

Skyrim's menus are Flash movies (`Interface/*.swf`) that the original plays
with Scaleform. Skyforge plays the same files with
[Ruffle](https://ruffle.rs), an open-source Flash player (MIT OR Apache-2.0).

So far these menus run: the HUD, the message box, the dialogue menu (see
[Dialogue](dialogue.md)), the inventory, container and barter menus (see
[Items](items.md)), the magic and favourites menus, the book and lockpicking menus, the
crafting menu (see [Crafting](crafting.md)), and the skills, level-up,
training and tween menus (see [Progression](progression.md)), and the
[world map](#world-map). The rest are not done.

Skyforge contains no Scaleform code, and the movies' code is not to be copied.
What the menus' movies call and expect comes from SkyUI's open-source AS2, the
SKSE Scaleform docs, mods' `UI.Invoke` calls, looking at the running movies
and, for some menus, reading the movies' own ActionScript. The
[source policy](clean-room.md#the-interface-movies) has the conditions for
that, and [Sources of the menus](#sources-of-the-menus) says what was read
for each.

## What works

**HUD**

- Compass heading, from the camera yaw, the [map markers](#map-markers)
  near the player and the [quest targets](#quest-targets).
- Health, magicka and stamina meters, from the runtime's actor values.
- While [Survival Mode](scripting.md#survival-mode) runs: each need's dark
  part at the end of its bar and the temperature icon by the compass
  (`ShowSurvivalElements`).
- Crosshair and activate prompt.
- `Debug.Notification` lines, and "Iron Sword added" when the player gets
  an item.
- [Quest news](#quest-news).
- While crafting the HUD is still drawn, over the crafting menu, in the
  movie's `InventoryMode` (`ShowElements`): only the notifications and
  quest updates show, so what crafting tells the player (missing parts,
  skill increases) is seen on top of the menu's panels. The movie has no crafting mode; each of its parts
  carries a flag per mode, and `InventoryMode` is the one that keeps
  just those two.
- While someone talks to the player the HUD is in the movie's
  `DialogueMode`: the compass, the notifications and quest updates show;
  the crosshair and its prompt, which would stand over the speaker's name,
  do not.
- Under the menus that stop the world the subtitle is put away, so that it
  comes back with its line, which [waits](dialogue.md) with its voice. The
  HUD takes the movie's `InventoryMode`, `BarterMode`, `BookMode`,
  `TweenMode` or `WorldMapMode`, none of which shows the subtitle (read
  from the running movie). The container and magic menus take the
  inventory's mode (`TODO(unverified)`: the movie has none for them). Under
  the message box and the favourites the HUD stays as it was
  (`TODO(unverified)`), and under the other menus it is not drawn.
- The movie runs every frame, but its picture is drawn again only when what
  it is made of changed: the renderer (`sky_ui::skipping_unchanged`)
  compares each frame's draw commands with those of the picture the
  texture holds, leaving out shapes of no opacity (the vanilla HUD keeps
  some moving, read from the commands it issues). Each frame it is still
  blended over the world. The HUD is also under no mouse, so it is not
  hit-tested at each step.

**Texts**

Every text the game hands a movie has each CR LF (the data files' line
ends) as one LF, at the one place texts go in (`sky_ui::Menu`): a Flash
player breaks a line at each of the two. TODO(unverified): that Scaleform
breaks once.

**Names**

An actor whose record takes its base data from a template (the guards,
for one) is named by the template, its own name when the template has
none (`sky_game::names::Names::name_of`): in prompts, subtitles, menu
titles, notifications and the alias tags. A notification that starts
with a name is left out when there is none.

**Message box**

- `Debug.MessageBox` and `Message.Show`, with further boxes queued.
- Answer with the mouse, or with keys: one choice is lit, moved by both
  (the mouse moved onto a button, Tab and the arrows), and Enter or Space
  click it; Escape clicks the last one. A new box lights none, and Enter
  then answers the first. The movie is told the platform is keyboard and
  mouse, on which its buttons take no focus. Unverified: what the original
  lights before the mouse or a key is used. Escape does
  nothing on a `Message.Show` box of several buttons, whose last one may be
  the "Yes" (TODO(unverified): what it does there in the original).
- **`Message.Show`** (`sky_runtime`'s `message` module has the sources): a
  `MESG` flagged as a message box keeps the script waiting while the world's
  scripts go on; it returns the button's place among all the record's
  buttons, of which only those whose conditions hold for the player are
  shown. Another message is a notification and returns -1 at once. The text
  is `DESC` with `%.0f` marks set to the arguments and the tags of the
  record's quest replaced.
- A waiting script always gets an answer: a box whose movie stopped, or
  with no menus at all (`--no-ui`), is answered with its last button, which
  is not the refusal in every record (`DLC2AltarSkillName*MSG`). A save
  keeps who waits on which message, and a load asks again, evaluating the
  buttons anew; the box left up by the game before the load answers nobody.

## Map markers

A marker is a persistent `REFR` with `XMRK`: its flags (`FNAM`: on the map,
open to fast travel), type (`TNAM`), name (`FULL`) and radius (`XRDS`). A
worldspace shows its own and its parent's where it shares the parent's
coordinates (the walled cities): `WRLD` `PNAM` has "Use Map Data", `DATA`
"Small World", and the world map offset `ONAM` is scale 1 with no offsets.
They are read once per worldspace, on the thread that loads its first cell.
Deleted references are not listed, and a marker a script moved stays at its
record's position.

- **Discovery:** within the radius (`iMapMarkerRevealDistance` without
  one), the marker is put on the map and opened to travel, "Riverwood
  discovered" is shown, a discovery music type plays and the statistic
  "Locations Discovered" goes up. No experience is given (character
  experience comes from skills alone).
- **Compass:** a discovered marker shows its icon within
  `fHUDCompassLocationMaxDist` (20,000); another its outline within
  `iMapMarkerVisibleDistance` (12,500), fading from
  `iMapMarkerFadeStartDistance` (10,000).
- **Scripts and conditions:** `AddToMap`, `EnableFastTravel`,
  `IsMapMarkerVisible`, `CanFastTravelToMarker`, `GetMapMarkerVisible`.
- **Saves:** changed flags are in the `MARK` section.

Unverified: which distance setting does what, the discovery music per type,
the notification's look, and what the game shows in the children that use map
data but do not pass the test above (Blackreach, the Soul Cairn, Sovngarde,
Apocrypha and others).

## Quest news

A quest is announced "Started" with its first objective, then "Completed" or
"Failed", and each objective as it is displayed, completed or failed
([`sky_runtime::notices`](../crates/runtime/src/notices.rs) has which and
why). Only quests the journal can list are: miscellaneous ones have their
objectives told and no banner. The HUD movie shows one announcement at a
time, the next when `CanShowNotification` says so (skill increases and
discoveries wait in the same line, 32 at most), and asks for the sounds;
none is sent while the HUD is not drawn (a loading screen, the journal), and
a load drops what waits.

The first quest to show an objective while no other is active becomes the
active one.

## Quest targets

The compass, the [world map](#world-map) and the [local map](#local-map) mark
the targets (`QSTA`) of the
objectives of the tracked quests: the quest runs, the objective is displayed and neither completed nor
failed, the alias is filled with a reference that is not disabled, and the
target's conditions pass (run with that reference as subject, the player as
target). The compass points at where the reference is now.

A target in another space: the arrow with a door goes to the load door on
the way there, found from the doors' records on a worker
(`World::door_ways`); no way, no arrow. A door's partner is the way back
through it only where its own `XTEL` leads back. Unless the target "ignores
locks", the way through the fewest locked doors is taken, then the one
through the fewest doors (the Creation Kit wiki: the path avoids locks "if
possible"). A marker behind the player stays at the compass's end, which
the movie does itself. Nothing is saved.

Unverified: the conditions' subject and target, that the markers show at any
distance, which way is shown when every one has a lock, that a key does not
open the way, and that a disabled reference or one in an inventory has no
marker. A lock picked while the player stays in one space is seen at the
next. Not done: the marker floating over a near target (no public source for
where the game puts it) (#286).

## Fast travel

`Session::fast_travel(marker)`, called by a yes on the [world map](#world-map)
(and by `--fast-travel`).

- **Refused**, with the `sNoFastTravel...` settings' messages: indoors or in
  a worldspace with "Can't Fast Travel", turned off by a script, in combat,
  enemies near, health damage over time, an arrest, in the air,
  over-encumbered, a marker not open to travel, a disabled one.
- **Arrival:** where the marker's linked reference (an `XMarkerHeading` in
  vanilla) stands, facing as it does. Then the way's hours pass
  ([below](#time-passing-at-once)), `OnPlayerFastTravelEnd(hours)` goes to
  the player's scripts and aliases, and the game autosaves.
- **Scripts:** `Game.FastTravel` (returns at once; refused only for
  over-encumbrance and an indoor destination),
  `Game.EnableFastTravel` (saved) and `IsFastTravelEnabled`.

Unverified: the hours (the flat distance at the player's walk speed times
`fFastTravelSpeedMult`, at the `TimeScale`), the order of the refusals, and
which of them stop a script's trip. Teammates that follow come along
([AI](ai.md#followers)), and
active magic effects do not get the event (#336).

## World map

M ("Quick Map") and the tween menu's Map entry open `map.swf`
(`sky_ui::map_menu`, which says what the movie expects); M, Tab and Escape
close it. The movie is loaded at each opening and dropped as it closes.

- **The view** is the distant LOD of the worldspace, seen from above without
  sky or fog: a worldspace that shares its parent's coordinates shows the
  parent's map (Whiterun shows Tamriel). The camera takes its heights,
  first pitch and the cells it may look at from `WRLD` `MNAM`
  (`sky_game::world_map`). The left button drags the ground, the right one
  turns (dragged sideways) and tilts (up and down), the wheel zooms and the
  movement keys pan. The window holds no pointer under a menu, so the turn
  is the cursor's movement, 0.25 degrees a pixel (unverified).
- The blood on the player's screen is not drawn over the world map
  (TODO(unverified): no source says what the game does).
- **Markers:** found ones with their icon, those only visible as their
  outline, the name of the one under the cursor at its icon, and the player's
  arrow. The movie is drawn in the frame its icons or the name moved, so they
  stay on the land; otherwise at its own frame rate.
- **Indoors** the world map shows the world outside the nearest load door
  that leads there. Without one there is only the [local map](#local-map).
- **Quest targets:** the [targets](#quest-targets) of the tracked quests,
  with the movie's icons: at their place, or at the door on the way there,
  one icon for several objectives at one place. Pointing at one names the
  quest, with its objectives under it. A click takes the marker under it.
- **The journal:** "Show on Map" on the quests page opens the map centred on
  the objective's target, its quest tracked or not; an objective with no
  target only gets the movie's cancel sound. The map's Journal button (J)
  opens the journal over it, and closing that goes back to the map.
- **Travel:** a click on a marker asks `sFastTravelConfirm` ("Fast travel to
  %s?", `sYes`, `sNo`) in the message box. Yes travels there and closes the
  map and the tween menu under it; no goes back to the map. A trip that is
  [refused](#fast-travel) (a marker not found, indoors, in combat...) says why
  in the box instead, since the HUD is not drawn under the map.

- **The player's marker** (one, saved): a click away from every marker, or
  P (`controlmap.txt` `PlacePlayerMarker`), puts it on the land under the
  cursor, found on a worker. With one up, the box asks
  `sMoveMarkerQuestion`: `sMoveMarker`, `sRemoveMarker`, `sLeaveMarker`
  (Escape leaves it). A click on a map marker that is not found asks
  `sPlaceMarkerUndiscovered`. It is drawn with icon 65, named
  `sPlayerSetMarkerName`, and the compass points at it with the marker
  clip's `PlayerSet` frame: from another space, at the door on the way, as
  for a quest target (no frame for the door, and the movie does not hold it
  at the compass's ends).
- **E** (`PlayerPosition`, the bar's "Current Location") looks at the player.

Not done: clouds (#286).
Unverified: the camera's units and pitch, the zoom it opens at, how near the
cursor must be, that the first marker is placed without a question, the
order of the move question's buttons, how the game shows a refusal and whether it comes before the
question, when the several-targets icon is used, what the box says of a
target, and that a journal opened by J does not come back after its "Show on
Map". The game locks terrain LOD at 32 and object LOD at 16, and both are
drawn at 16 here.

### Local map

L (`controlmap.txt` `LocalMap`) and the bar's button switch between the two
(`ToggleMapCallback`); indoors the map opens on the local one, as the pages
of the mods that stop this say. The movie asks for its picture's place
(`SetLocalMapExtents`), and the game draws there, under the movie, the
loaded cells from above: the land and what is placed, no actors and no
effects, in two sepia tones, into a texture that is drawn anew only when the
view moves. The movie's dark backdrop would cover it and is hidden, its
frame with it; a line round the picture stands for the frame.

- **North** is the cell's `NorthMarker` (the static `0x3`) indoors, +Y
  elsewhere.
- **Markers:** the player's arrow, the load doors with where they lead, the
  [map markers](#map-markers-compass-and-discovery) of the loaded cells (out
  of doors), the tracked quests' [targets](#quest-targets) and the player's
  marker. A target or the player's marker in another space is at the door on
  the way from here. With no door out, the journal's "Show on Map" centres
  this map on the target.
- **Clicks:** a map marker asks for fast travel as on the world map; one not
  found is only refused. No click or P places the player's marker here: the
  movie hides the bar's "Set Destination" while the local map is up.
- **Pan and zoom:** drag, the movement keys and the wheel, within the loaded
  cells; E looks at the player. It does not turn.
- A movie without the local map's clip (a mod's) only has the world map.

Not done (#286): the fog over what was not yet seen, "Cleared" under the
title (the port does not know when a location is cleared) and the movie's
frame. Unverified: that the game places no marker here either, that a marker
or target past the loaded cells is not shown, the look, the zoom it opens at
and its steps, the pan speed, that roofs need no cut (their faces point
inwards), and that the map does not remember which of the two was up.

## Item menus

`inventorymenu.swf` and `containermenu.swf` (`sky_ui::item_menu`). The game
fills them as the original does, through the movies' own functions:

- `SetCategoriesList` with the categories (the container menu's first is the
  container, named after it);
- the item list's `entryList`, then `InvalidateListData`;
- `UpdatePlayerInfo` for the bar and `UpdateItemCardInfo` for the card.

What an item does goes on its card (`sky_game::items`), in the fields
`interface/inventorymenu.swf` reads (its compiled ActionScript): `effects`
for potions, poisons, food, ammunition, weapons and apparel (the item's own
`DESC`, else its effects' `DNAM` filled in, as the magic menu says them:
Creation Kit wiki, "Weapons", "Armor", "Ammo", "Magic Effect"; one enchanted at
play keeps its base's `DESC`: UESP, "Skyrim:Silver"); `itemEffect0` to
`itemEffect3` and `numItemEffects` for ingredients, an empty name showing as
`$UNKNOWN`; `usedCharge` and `charge`, both the percent left, for a weapon's
meter (none when every effect of its enchantment is `Hide in UI`: "Magic
Effect"); `poisoned` on the weapon in hand. TODO(unverified): a scroll's card
(its text goes in `description`, the movie's book layout being its type); a
potion's `skillName` and books' descriptions are left empty.

A movie stays loaded between openings. A later opening puts it back as a
first one is (`HideItemsList`, the bar's first frame, no item on the card),
so that an empty chest, body or pocket shows no card, model or buttons of the
last item looked at. The magic menu shares that way back.

The movies call back with `ItemSelect`, `ItemDrop`, `ItemTransfer`,
`TakeAllItems`, `RequestItemCardInfo` and `CloseMenu`. Keys go to the movie,
so its lists, focus and quantity slider work as in the original. R (drop,
take all) and F (favourite) are the game's. "Take All" sends only `TakeAllItems`: the
game takes what the menu lists and closes the container menu, as its
`CloseMenu` would (UESP, Skyrim talk:Glitches/Archive 1, a talk page).

In the inventory and on the player's side of a container the right button (the
key bound to "LeftEquip") calls the movie's `AttemptEquip` with the left
hand's slot, which answers with `ItemSelect` or `EquipItem` and that slot; a
click or E sends none, the right hand. The movie only answers with the cursor
over the list.

Tab, Escape and I leave a menu. The inventory movie fades itself out
(`StartMenuFade`, then `CloseMenu`). The container and barter movies have no
fade-out of their own, so they close at once. The barter menu's bar shows a
Tab "Exit" button; the vanilla container menu has none. The movies set the
bar's labels and buttons (`$Take`, `$Carry Weight`) at run time, and those are
translated like the rest ([Translations](#translations)).

For these movies `sky-ui` waits for their imports before running them,
defines the imported components' fonts in place of their `gfxfontlib`
imports, and gives `Selection` Scaleform's controller focus groups.

An open item menu takes the input over the dialogue menu. Opening one takes
about 3 ms.

Once closing has begun the menu takes no keys and waits for the movie's
`CloseMenu`, for 3 seconds at most: a mod's movie that never sends it is
taken down then, so it cannot stop the world for good. A Tab or Escape
pressed in the first 0.2 seconds, which the movie ignores while it fades
in, is remembered and closes the menu when the fade is over.

`--no-ui` turns the menus off; notifications and message boxes are then
logged.

### The item's model

The inventory, container and barter menus show the highlighted item's world
model beside the list, standing still, while the movie asks for it
(`UpdateItem3D` with true or false, read in `interface/inventorymenu.swf`'s
compiled ActionScript). The model is the record's `MODL`, armour's ground
model (`MOD2`), with the record's alternate textures; an item made at play
shows its base's. A weapon is shown without its scabbard, the shapes under
its model's `Scb` node (of the game's item records only `WEAP`'s models have
one, 1167 records', and each keeps other shapes). That is the
maintainer's report of the original; TODO(unverified): no written source says
so, nor what a weapon lying in the world or on a rack shows, which is drawn
with its scabbard. It is drawn over the finished frame, under the movie, in a
view of its own with its own light (`sky_render::item_view`): the place and
the light are the INI defaults the STEP guide lists, the pose the model's
`BSInvMarker`. TODO(unverified): the view's direction and field of view, the
size models are brought to, the ambient light, the order of the marker's
turns, and what a model without a marker does (ours: as modelled, but one
that would be seen end on is stood up). Not yet: turning and zooming it, the
magic menu's models, a potion made at play (it has no record).

## Pausing

`UiLayer::pauses_game` is the one place that says which menus stop the world;
`Session::step` asks it. The set comes from what players and public guides say,
and from which menus the mod Skyrim Souls RE offers to unpause (a public page
of its settings, not its source): a menu it has a switch for is one the game
pauses for, and with the switch off it "will remain paused, like in vanilla
Skyrim" ([Gate to Sovngarde wiki, Pausing][gts]).

| Menu | Stops the world | Sources |
|---|---|---|
| Console | yes | [UESP, "Skyrim:Console"](https://en.uesp.net/wiki/Skyrim:Console) (it pauses scenes and dialogue) |
| Inventory | yes | [Souls RE switches][souls] (`bInventoryMenu`) |
| Container, also pickpocketing | yes | [Souls RE switches][souls] (`bContainerMenu`). Pickpocketing is the same menu |
| Barter | yes | [Souls RE switches][souls] (`bBarterMenu`) |
| Magic | yes | [Souls RE switches][souls] (`bMagicMenu`) |
| Favourites | yes | [Souls RE switches][souls] (`bFavoritesMenu`) |
| Book | yes | [Souls RE switches][souls] (`bBookMenu`); [players][books] |
| Lockpicking | yes | [Souls RE switches][souls] (`bLockpickingMenu`); [players][books] |
| Message box | yes | [Souls RE switches][souls] (`bMessageBoxMenu`); [CK wiki, Message][message]: a message box pauses the game and waits for the answer |
| Tween | yes | [Souls RE switches][souls] (`bTweenMenu`) |
| Skills | yes | [Souls RE switches][souls] (Stats) |
| Level up | yes | [Souls RE switches][souls] (`bLevelUpMenu`) |
| Training | yes | [Souls RE switches][souls] (`bTrainingMenu`) |
| Sleep and wait | yes | [Souls RE switches][souls] |
| Race and sex | yes | TODO(unverified): no public source read; the opening waits behind it |
| Journal | yes | [Souls RE switches][souls] (the journal) |
| World map | yes | [Souls RE switches][souls] (the map menu) |
| HUD | no | It is up during play |
| Dialogue | no | [Papyrus `Utility` docs][utility]: "Dialogue does not pause the game" |
| Crafting | no | [CK wiki, IsInMenuMode][menumode]: not menu mode; Souls RE has no switch for it |

The same Papyrus docs give what stopping means to scripts: menu mode "is
basically defined as whenever the game is paused, usually because some menu is
showing", `Utility.Wait` does not count the time in a menu and
`Utility.WaitMenuMode` does.

The CK wiki and Nexus Mods refuse automated fetches: those pages were read
through a search engine's summaries of them.

[gts]: https://gatetosovngarde.wiki.gg/wiki/Pausing
[souls]: https://www.nexusmods.com/skyrimspecialedition/mods/156769
[books]: https://forums.nexusmods.com/topic/862137-no-pause-when-reading-books/
[message]: https://ck.uesp.net/wiki/Message
[utility]: https://papyrus.bellcube.dev/skyrimse/script/utility/
[menumode]: https://ck.uesp.net/wiki/IsInMenuMode_-_Utility

Stopped under such a menu: the player's movement and physics, actors' AI,
combat, projectiles, magic effects and regeneration, animation, footsteps,
scenes and conversations, doors, the game clock, weather, water, grass, screen
blood, `Utility.Wait`, `WaitGameTime` and update registrations.
`Utility.IsInMenuMode` is true.

Going on: the menu's movie, the music and the menus' sounds, loading on
workers and cells streaming in, the skills menu's sky, the lock and the book
being read, and the scripts themselves. `Utility.WaitMenuMode` counts on, and
the events a menu raises (`OnItemAdded` from a container, `OnEquipped`, a
book's `OnRead`) run while it is up, up to their first `Utility.Wait`, as the
documented clocks of the two waits imply for the original
(`TODO(unverified)`: no source says when each event is delivered). What the
game's side of a script's request needs (a `Spell.Cast`) is done when the menu
closes. What is already playing plays on; `TODO(unverified)`: which world
sounds the original holds or mutes.

A menu opened before the AI has placed a cell's actors (a message box at the
start of a game) leaves them unshown until it closes. A save loading takes the
menus down, message boxes included.

## Magic menu

`magicmenu.swf`, an item menu like the others (`sky_ui::item_menu`), filled by
`sky_game::magic_menu`. P (`controlmap.txt`'s "Quick Magic") and the tween
menu's Magic open it; Tab, Escape and P leave it, as does the movie's own
Right from the categories (it is the inventory's mirror image: Left goes into
the list). It [stops the world](#pausing), so the list and the time left are
rebuilt on opening and after a choice.

It lists the player's spells by school, powers, the shouts with a learned word
and the effects on the player. The card has a spell's cost at the player's
skill and perks, its level and school, the description with its magnitudes and
durations after the same perks as a cast's (resistances apart); a shout's learned words, which of them are unlocked, and the
recharge; an effect's time left. An effect with no description of its own shows
its ability's `DESC`.

Every description (item cards, this menu, active effects, crafting, books and
perks) shows Survival Mode's own text, `[SURV=words]` in the data
(`[生存模式=words]` in the Chinese tables), as `words`
while the mode runs and not at all while it does not
(`sky_runtime::text_tags::survival`; TODO(unverified), inferred from the data).

A greater power already used is dimmed: its entry is not `enabled`, the
movie's own flag for a line that cannot be had. The movie answers a choice of
such a line with `ShowShoutFail`, and the power is chosen all the same
(TODO(unverified): that the original marks a used power at all; read from
`magicmenu.swf`, which has no other place for it).

| Input | Action |
|---|---|
| Click, E, Enter | Equip to the right hand, or the voice slot |
| Right click, the key bound to "LeftEquip" (none by default) | Equip to the left hand |
| R | Unlock a shout's next learned word with a dragon soul |
| F | Mark or unmark a spell, power or shout as a [favourite](#favourites-menu) |

A spell's record (`ETYP`) says which hands it takes: a two-handed spell takes
both whatever was pressed. Choosing the spell a hand already holds empties the
hand. A weapon or shield in that hand is put away, and equipping one puts the
spell away. A lesser or greater power goes in the voice slot and the shout key
uses it. What cannot be equipped says so (`sCantEquipGeneric`), and unlocking
without a soul says `sFailSpendSoul`. The hands and the voice slot are saved
with the rest of the magic.

TODO(unverified): the categories' order, the cards of powers, that choosing a
held spell empties the hand, and that the keyboard has no left-hand key.

## Favourites menu

`favoritesmenu.swf` (`sky_ui::item_menu`, the menu with a list alone). Q
(`controlmap.txt`'s "Favorites") opens it in the world; Tab, Escape and Q
close it. It [stops the world](#pausing). The interface was read from the
movie at run time (its instance names and what it calls back), not from
published source (its ActionScript was read
[later](#sources-of-the-menus)), so the names are TODO(unverified) against
other versions:
the list `MenuHolder.Menu_mc.List_mc` with `EntriesA` (`text`, `equipState`,
`hotkey`), `ItemSelect` for the chosen entry and `FadeDone` when it has faded
out.

F marks and unmarks the selected entry of the inventory or magic menu. What
may be marked is the player's weapons, apparel, ammunition, potions, poisons,
food, scrolls and torches, and its spells, powers and shouts
(TODO(unverified): ingredients are left out with books, keys, soul gems and
miscellaneous items). A favourite is a base form, as SKSE's
`Game.IsObjectFavorited` has it: a stack is one favourite, an enchanted copy
made at play another. A torch goes to the left hand or out of it
([Items](items.md#torches)). A favourite goes, with its hotkey, when the last of the item
leaves the player (dropped, sold, stored, used up or taken) or a script
removes the spell or shout. Community sources say the original does so;
there is no official one. The marks and hotkeys are saved (`FAVS`).

| Input | Action |
|---|---|
| Up, Down (W, S) | Select |
| Click, E, Enter | Equip to the right hand or the voice slot, or use |
| Right click | Equip to the left hand |
| F | Take the entry off the favourites |
| 1 to 8 | Give the entry that hotkey (again: take it away) |

The list is by name, with a count for a stack, the equip mark of each hand
and the hotkey before the name.

In the world 1 to 8 (`Hotkey1` to `Hotkey8`) equip what has that key: a
weapon or spell to the right hand, put away when pressed again; a shield,
apparel or ammunition on and off; a power or shout into the voice slot and
out; a potion or food is drunk or eaten. Nothing happens while a menu takes
the input, or while the player is dead, paralysed, thrown down, sitting or
held by a paired animation. TODO(unverified): the hand a hotkey picks, the
second press for a shout or a spell (player reports say a spell goes to the
other hand too), the order of the list, and the count.

## Sleep and wait menu

`sleepwaitmenu.swf` (`sky_ui::sleep_wait_menu`). T (`controlmap.txt`'s
"Wait") asks how long to wait; activating a bed or bedroll asks how long to
sleep (in jail, lying on the bed serves the sentence instead). It [stops the
world](#pausing). The movie's names were read from the running movie (its
ActionScript [later](#sources-of-the-menus)), so they are TODO(unverified)
against other versions: `SleepWaitMenu_mc` with
`SetSleeping`, `SetCurrentTime`, `HoursSlider` (1 to 24) and `HoursText`;
it calls back `OK` with the hours and `Cancel`. The hours then pass one at a
time, the date, time and hours left counting down; Tab or Escape stops at the
hour reached.

The game refuses with its own `sNoSleep...` and `sNoWait...` settings in the
air, while an effect is taking the player's health, with an enemy within 4096
units, during an arrest and while trespassing. An enemy or harm during an hour
breaks the rest off there. Someone else's bed is refused at activation
([Items](items.md#theft)). TODO(unverified): the radius, the order of the
checks, 0.4 seconds an hour, and that a rest cancelled part way counts as
interrupted.

Sleeping sends `OnSleepStart` and `OnSleepStop` to what registered
(`RegisterForSleep`), which is how the game's `PlayerSleepQuestScript` gives
the Rested and Well Rested bonuses.

### Time passing at once

`Session::pass_time` (also a jail sentence and fast travel) moves
the game clock hour by hour: `GameHour` and the days, the weather, cell and
vendor resets, and for each hour's seconds at the `TimeScale` the effects,
shout recovery and regeneration (TODO(unverified): how the original treats
those in a skip). Game-time update registrations are held to the end and
fire once each. Then the actors the AI knows are put where their packages
have them at the new hour. An actor whose cell was never loaded is known
only when a package of its own sends it into a shown cell
([AI](ai.md#people-of-places-not-visited)).

## Book menu

The book menu is two vanilla movies (`sky_ui::book_menu`). The book itself
is the game's model, with the pages drawn on it ([Items](items.md#books)).

- `bookmenu.swf` is the bottom bar: "Turn Pages", and Take (`$Take`, or
  `$Steal` when taking is a theft) when the book can be taken. It stands in
  for the HUD while the book is open. The left and right arrows (and A, D)
  turn the pages, and so do the mouse buttons the bar shows (M1 back, M2
  forward), E takes the book, and Tab or Escape close it.
- `book.swf` (a 300×475 stage) lays one page out. The game gives it the
  book's `DESC` (`SetBookText`), turns its pages (`TurnPage`) and shows one
  page at a time to draw it. The movie is drawn 1:1 from its top left into
  a 475-pixel square: the left 0.632 of the book's page shapes, and most of
  the note's.

The text is the record's, from the language's `DLSTRINGS`. The movie keeps
its markup: `<p>`, `<font>`, and `[pagebreak]` at the start of a line,
which ends the page.

**Why `book.swf` showed no text under Ruffle.** The movie paginates on an
interval with Scaleform's line extensions to `TextField`: `numLines`,
`getLineOffset`, `getLineIndexAtPoint`, `getCharBoundaries` and
`getLineMetrics(i).leading`. Ruffle has none of them, so the movie found no
lines and every page came out empty. `BookPages` stops that interval and
lays the pages out itself. The movie's reference field, held at a page's
height, judges whether a stretch of text fits: it fits when the field does
not scroll (`maxscroll` 1). A page ends after the last word that fits, or
where a line starts with `[pagebreak]`. The search for that word starts
at as many words as the last page took, and the field gets only a window
of the text a few pages long (cut from larger windows, the largest from
the whole book), not the whole book for every try. So laying out a book
takes time in proportion to its length: The Real Barenziah, v5 (40K
characters) opens in well under a second, and 160K characters take about
one. The page tops it gives the movie
are line numbers into a table of the pages' character offsets. The
bridge's `getLineOffset` and `getLineIndexAtPoint` read that table, so the
movie's own `UpdatePages`, `CreateDisplayPage`, `TurnPage` and
`ShowPageAtOffset` run unchanged.

**Pictures.** Ruffle lays an `<img>` out as one space of size 2, so the text
ran over the place of a picture and nothing was drawn (and every copy of the
HTML read back from a field gained a space per `<IMG>`, which the bridge's
`htmlText` getter drops, `bridge::without_image_spaces`). `sky_ui::book_pictures`
does both halves on the host:

- Before the text goes to the movie, each `<img src='img://…png'>` becomes a
  *spacer*: a plain space and runs of no-break spaces (the only blank
  characters Ruffle gives a width) in a font size whose line is as tall as
  the picture (the largest whole size whose measured line is no taller), a
  run of small ones filling out the width. The movie's own layout and
  pagination then leave the room, and a line or a page never ends inside a
  spacer. The sizes are measured in the reference field, which also tells
  the movie's font metrics. The plain space first is needed: Ruffle starts a
  wrapped line at the height of the font the previous line's *first* span
  had, and a paragraph's end takes the first span's format, so a spacer
  first would make every line after it as tall as the picture.
- Once the pages are laid out, the host finds each spacer in the text, lays
  its page out again as far as the spacer (the height so far, less the
  spacer's own line, is the picture's top; the width of the text before it
  on its line is its left) and keeps the box. `UiLayer::book_page_rgba`
  draws the pictures over what the movie drew of the page, scaling the
  decoded PNG into its box (each pixel the average of the pixels it covers).
  A picture is as big as its `width` and `height`; without them it is the
  image's own size, a third of it, with one the other keeps the image's
  proportions; one larger than a page's text area (296×471) is cut by the
  page, as the Creation Kit tutorials say. A picture that would run off
  the right edge is moved in to fit, one that starts its line sits at the
  line's start.
- Sources that are not `img://` (Tolfdir's Book has a `.dds` path in an
  old-style `<IMG>`), unreadable or unknown images get their room when
  they say a size and are not drawn. A book has at most 128 pictures,
  decodes 32 images of at most 4096 pixels a side (4M pixels, 16M in all);
  the rest stay as they were.
- TODO(unverified): the scale of a picture with no size (the vanilla
  illuminated letters are 234×196 and 145×197 and have none; a third matches
  Tolfdir's 80×61 letter) and that a picture's bottom sits on the bottom of
  its line, not the baseline.

## Crafting menu

`craftingmenu.swf` (`sky_ui::crafting_menu`) is the one menu of the forge,
the grindstone and workbench, the arcane enchanter and the alchemy lab. Its
root clip `Menu` has a frame per kind: `ConstructibleObject`, `Smithing`,
`EnchantConstruct` and `Alchemy`. The game goes to the bench's frame, then
fills the menu through the movie's own functions:

- `Initialize` and `SetPlatform` once;
- `SetPartitionedFilterMode` (alchemy: an ingredient is in up to four
  effect categories, a byte each of its `filterFlag`);
- `InventoryLists.SetCategoriesList` with the categories (the forge's
  materials, alchemy's known effects, the enchanter's Disenchant, Item,
  Enchantment and Soul Gem);
- the item list's `entryList`, then `UpdateItemList`;
- the card through `ItemInfo.itemInfo` and `FadeInfoCard`, and the
  requirements line through `UpdateIngredients`. The game passes each
  part's name, the count needed and the count carried; the movie writes
  each as `N Name (carried)`, leaving out N when one is needed and the
  brackets when none is carried, and greys the parts the player has too
  few of. So "Requirements: 4 Iron Ingot (4), Leather Strips (2), 2
  Corundum Ingot" means 4 ingots needed and 4 carried, one strip needed
  and 2 carried, and 2 corundum ingots needed and none carried. The
  movie sets the line's `textAutoSize` to "shrink", which Scaleform
  honours and a Flash player ignores, so after each `UpdateIngredients`
  the host lowers the font size until the line fits
  (`Menu::fit_text`, a size-only `setTextFormat` that keeps the grey);
- `ButtonText` and `bCanCraft` for the bar's buttons, and
  `BottomBarInfo.UpdateCraftingInfo` for the skill meter.

The movie calls back with `SetSelectedItem`, `ChooseItem`,
`CraftSelectedItem`, `CraftButtonPress`, `AuxButtonPress` and `CloseMenu`.
E chooses (makes, improves, picks an ingredient or a part of an
enchantment), R crafts the picks (alchemy, enchanting), and Tab or Escape
close the menu. After each choice the game sends the lists again; when the
categories changed (a new effect or enchantment learned) it rebuilds them
between `PreRebuildList` and `PostRebuildList`.

**The slider, the name and the confirmations.** Enchanting a weapon shows
the strength slider on the card, then every enchantment asks for the item's
name (`CraftingMenu::show_slider`, `edit_name`, `Sub`):

- `ShowSlider(max, min, current, snap)` shows the card's slider and gives it
  the focus. Each change calls `CalculateCharge(value)`. The movie names a
  callback for the answer, `SetChargeValues`, that the movie does not define,
  so the game answers by sending the card again (`ICT_CRAFT_ENCHANTING` with
  `sliderShown`, `usedCharge`, `totalCharges` and `effects`; the card's own
  `onSliderChange` first writes the slider's value into the charges label,
  which the game's card then replaces). Enter keeps it and Tab leaves it,
  with `SliderClose(kept, value)`. The card's event carries no value, so the
  menu reports the last one the slider sent.
- `EditItemName(text, maxChars)` turns the card's name into an input field in
  focus, with the text selected. Typed characters reach it as Ruffle text
  input events (`Menu::text_input`), not as keys: the viewer passes the text
  of a key press (`KeyEvent::text`) to the menu that wants it
  (`UiLayer::wants_text`), before the key's meaning in the menu, so E is a
  letter there. Backspace, Delete and the arrows are keys, which the menu
  also sends to the field as text controls. Enter ends it with
  `EndItemRename(use, name)` and Tab (Escape, as in the slider) without.
- The movie listens to no `messageConfirm`: its `ConfirmMessage` frame has
  no one to answer to. The game asks its confirmations through the message
  box, as the skills menu does. `CraftingMenu::set_confirm_leave` makes Tab,
  Escape and the exit button send `CraftingEvent::Leave` instead of closing.

While the slider or the name box is up the lists are disabled by the movie and
every key but E and Escape goes to it; a movie swapped in under it (the base
game's replacing a mod's) answers both as left.

**Why it "did not start".** The movie runs under Ruffle: its
`DoInitAction` defines `CraftingMenu`, `_root.Menu` is one and `Initialize`
runs. What showed only the placeholder layout was the host: nothing went
to the bench's frame or filled the lists. One shim was needed. The title
(`MenuName`) is an instance of the item menus' `CategoryLabel` clip, not a
text field, and the movie never sets its text (the original's engine
does), so the host writes it to `MenuName.textField.text`.

## Skills and level-up menus

`statsmenu.swf` (`sky_ui::stats_menu`) and `levelupmenu.swf`
(`sky_ui::level_up_menu`) run under Ruffle as they are. The game fills the
skills menu through its `GameDelegate` callbacks (`SetStatsMode`,
`SetPlayerInfo`, `UpdateSkillList` over the static `SkillStatsA`,
`SetDirection`, `SetDescriptionCard`) and the perk names through
`PerkNamesA` and `UpdatePerkText`, called each frame. The constellation is
a 3D scene the viewer draws behind the movie with the world left out
([Progression](progression.md#the-3d-constellation)), and it tells the
menu where the stars show; without its meshes
the open tree is drawn into the movie with the drawing API. The movie does
nothing with the mouse, so the menu reads it itself (names on the ring,
stars in a tree). The level-up menu's buttons
call `addHealth`, `addMagicka` or `addStamina`; the arrows move the focus
and Enter presses the focused button. The rules are in
[Progression](progression.md).

`trainingmenu.swf` (`sky_ui::training_menu`) is filled through the text fields of its
card and `SkillMeter.SetPercent`; its buttons call `Train` and `Exit`. The movie reads no
keys, so the game presses its buttons for E and Escape. `tweenmenu.swf`
(`sky_ui::tween_menu`) takes the arrow keys itself; the game starts it with
`StartOpenMenuAnim`, hides and shows it (`HideMenu`, `ShowMenu`) around the menu an entry
opens and reads `HighlightMenu`, `OpenHighlightedMenu` and `CloseMenu`.
The movie is written for one opening (Tab sets its `bClosing`, which nothing
in it clears), and it is kept loaded here, so each opening clears `bClosing`,
the highlight and the "LEVEL UP" label (`ResetStatsButton`). A kept movie
gets a test that opens it many times (`sky-ui`'s `reopening`).

**Clicks.** On the game's own movies a test clicks each of these: the
tween menu's four entries, the message box's buttons, the level-up and
training buttons, a dialogue topic and the exit button, a row of the
inventory, container, barter and crafting lists. All take the click. The
book turns its pages on the mouse buttons and the skills menu answers the
mouse, each by rules of its own.

The item menus' movies also answer clicks outside their lists, by their
own rules (clips made for the purpose, so taken as the original's):

- the left margin closes the inventory, container and barter menus
  (`ExitMenuRect`);
- the 3D item's area sends `StartMouseRotation` (these three and
  crafting), and in the inventory and container `CheckForMouseEquip`,
  which nothing answers yet;
- in barter, a click anywhere right of the list and above the bottom bar
  counts as one on the list (`ItemsListInputCatcher`): **it buys or sells
  the selected item**.

**Releases.** A press can open or close a menu. The release goes to the
movie that took the press, hidden or closed as it may be by then
(`UiLayer::mouse`): a movie that never gets it holds the button down, and
its next hover and click do nothing.

The HUD's skill-increase notification goes through
`QuestUpdateBaseInstance.ShowNotification` with the skill type and the
level meter's start and end, as the game sends it.

## Character creation

`Game.ShowRaceMenu` (the opening calls it at stage 75), or the viewer's
`--race-menu`, opens `racesex_menu.swf` (`sky_ui::race_sex_menu`) over the
standing world: the playable races with their descriptions on the race tab,
the sex, weight and preset on the body tab, hair, hair colour, facial hair, eyes,
brows, scars, complexion, war paint, dirt, make-up and the face sliders on the head tab (skin
tone on the body tab), and on Done (R) the name in the
movie's own field.
The tabs are switched with the arrows beside them (the movie names no PC key
for that). The camera stands before the player, at the face on the race tab
and further off on the body tab, short of any wall. Dragging with the right
button turns the figure (TODO(unverified): the movie has no call for it).
The name asked stands for the player in the save lists and in the alias tags
of the vanilla texts (`<Alias=Player>`). Vanilla's scripts have no `GetName`
or `GetDisplayName` (they are SKSE's), so none is bound. The choice is
the runtime's ([`sky_runtime::character`](../crates/runtime/src/character.rs)):
`GetRace`, `GetIsRace` and `GetSex`, the race's attributes, skills and
spells, the body in both views, saved in `CHAR`. A race or sex other than the
record's takes the race's default head, hair colour and skin.

A head part is offered when it is playable, not an extra, flagged for the sex
and lists the race (`HDPT` `DATA` and `RNAM`, xEdit's definitions); hair
colours and complexions are the race's `AHCM`/`AHCF` and `FTSM`/`FTSF`. A
choice the race or sex does not offer, or whose plugin is gone, leaves the
race's own; it is kept and shows again where it fits (TODO(unverified)). Once
something of the head is chosen the player is drawn from head parts, not from a
FaceGen file. The old body stays drawn until the new one's models and face
tint map are loaded.

The tint sliders ([actors.md](actors.md)) walk the colours the race offers;
the movie has no colour picker. War paint and dirt have a slider for which one
(the first place is none) and one for its colour. The start is the `Player`
record's layers for its own race and sex, else the race's default colours
(`TIND`). Another race or sex drops the tint choices: a layer's index is that
race's and sex's own (TODO(unverified): what the original keeps).

The face sliders shape the head ([actors.md](actors.md)): the 18 `NAM9`
morphs, each from -1 to 1 in tenths (`ChangeDoubleMorph`), and the nose, eyes
and mouth types of `NAMA` (`ChangePreset`): type 0, which is the plain face,
those the race lists (`RACE` `MPAI`/`MPAV`) and, while it is worn, one it does
not list. Their texts are
the game's `sRSM*` settings. They start at the `Player` record's values for
its own race and sex (vanilla sets none), and another race or sex starts
plain. A slider not moved keeps the record's exact value. TODO(unverified):
the original's step and order, and which text it puts on which value.

The preset slider (`ChangeHeadPreset`) walks the `NPC_`s the race lists for
the sex (`RACE` head data `RPRM`/`RPRF`, ten for each of the ten playable
races and sexes). A preset replaces everything chosen of the body and head
with that `NPC_`'s head parts, hair colour, complexion, weight, tint layers
and `NAM9`/`NAMA`: the head is the one built for the `NPC_` from its parts,
with its exact values. What is moved afterwards goes over it, and the other
sliders stand where it put them (a morph slider at the nearest tenth). Two
presets wear more than one war paint (an Orc woman two, a Khajiit woman
three): a new paint colour changes the first and leaves the others; the paint
slider takes them all off for none or another paint, and back on the first
one's place they show again (TODO(unverified)). The preset slider's first
place is the head the race starts with, which is where another race or sex
puts it. TODO(unverified): which preset, if any, the original starts a race
with, whether it has that first place, and the slider's tab.

Not there: the limited menu (`ShowLimitedRaceMenu`; the masters call it from
`DLC1SurgeryScript` only, the face sculptor) and the menu's sounds.

## Journal

`quest_journal.swf` (`sky_ui::journal_menu`) opens on J at its quests page
and on the pause key (Esc) at its system page. The world stands still under
it and the HUD is hidden. J, Tab and Esc close it (Tab and Esc leave a
sub-page first).

- **Quests**: those with a name and a displayed objective (the dev-text log
  entry some quests start with does not list them), by type, completed ones
  after a divider, miscellaneous objectives in their own entry. The
  description is the latest log entry reached (of a stage's entries that
  pass, the last with a text), the objectives are those displayed, with
  their done and failed marks. The movie puts the objectives under the
  whole description, and long names shrink to their fields. Enter tracks
  or untracks a quest (saved). A quest done again is listed twice: its
  finished run among the completed, until the new one is over
  ([Scripting](scripting.md)); only the new one can be tracked, and the
  journal comes back to it. M shows the selected objective's target on
  the [world map](#world-map).
- **General stats**: the movie's six categories (general, quest, combat,
  magic, crafting, crime) and the lines the game gives them, each the
  number `Game.QueryStat` answers ([what is counted](#general-stats)).
  Up and down change the category, the wheel scrolls the lines. The
  favourite weapon, spell, school and shout show blank.
- **System**: quicksave, save, load and quit, through the same paths as F5
  and F9; a refused save or load says why. A load replaces the game, the
  menu included. A save's row is what it is or where it was made (the movie
  cuts it at 20 characters), and the card of the selected one gives the
  game's day and hour under its [picture](saves.md#the-header-what-a-list-shows). X or the bar's button
  deletes. Saving over the autosave's or the quicksave's row makes a new
  file. [Settings](#settings) is below; [controls](#controls) and
  [help](#help) too; installed content is greyed out. Quit, then "Main Menu", puts the game
  down (once a save being written is done) and opens the [main menu](#main-menu).

Sources: the compiled ActionScript of the game's `quest_journal.swf`, read
for how the movie behaves and what it expects of the engine (no listing of
it is kept); SkyUI's open AS2 (`src/PauseMenu`) for the same menu; and what
the running movie asks for. At most 1000 quests are listed (running ones
first): the movie's work grows with the square of the list. TODO(unverified): the order of the quest list
(by type, then name), whether a quicksave closes the menu, and the wording
of a save's line.

Not done: an alias tag of an empty alias stays as written, as in dialogue.

### Settings

The movie's three lists, with the rows something in the port answers to (it
drops the rest). A change works at once; T asks to reset the list to the
ini's values and the defaults, which forgets the player's (Survival Mode goes
back to what it was as the journal opened; TODO(unverified): what the original
does to it). The values are
written a moment after the list is left, or as the journal closes
([where](getting-started.md)).

| Row (ini key) | What it changes | Offered |
|---|---|---|
| Invert Y, Look Sensitivity (`[Controls]`) | the mouse | yes |
| Difficulty (`iDifficulty`) | damage dealt and taken | yes |
| Save on Travel (`bSaveOnTravel`) | the autosave after a load door or fast travel | yes |
| Survival Mode (no ini key: the global `Survival_ModeToggle`) | [the mode](scripting.md#survival-mode), kept by the save | when `Survival_ModeCanBeEnabled` is 1 |
| Save on Wait, Rest, Pause | the port does not save then | no |
| Show Floating Markers, Vibration, 360 Controller, Kinect, missing Creations check | nothing in the port | no |
| Brightness | the colour grade's brightness, half to one and a half | yes |
| HUD Opacity (`fHUDOpacity`) | the HUD's `_alpha` | yes |
| Crosshair (`bCrosshairEnabled`) | the HUD's `SetCrosshairEnabled` | yes |
| Dialogue Subtitles, General Subtitles (`[Interface]`) | the conversation's line, the lines said in the world; on unless turned off | yes |
| Tree, Specularity, Light, Shadow, Grass, Object, Item and Actor Fade, depth of field | nothing in the port | no |
| Master and the `SNCT` categories with the menu flag (vanilla: effects, footsteps, voice, music) | their volume; the default is the record's `UNAM`, or the `[AudioMenu]` value | yes |

A category's slider multiplies its record's volume and its children's. Music
and spoken lines are under no record's category in the port and take the
music and voice sliders directly: with the records' defaults, music plays at
half and voices and footsteps at 0.8 of what a full slider gives.
TODO(unverified): the sliders' ranges for brightness and look sensitivity
(here up to twice the ini's default).

The movie finds what a click hit by asking `Mouse.getTopMostEntity`. It
compares a stepper's arrow with the answer itself and a slider's arrow with
the answer's parent, which one rule serves: what is drawn on top answers, a
clip's own shape for the clip
([Mouse](#the-mouse)). A held arrow repeats.

### Help

The topics are the messages (`MESG`) of the form list `HelpManualPC`
(`0x163` of `Skyrim.esm`; 43 with `Update.esm` and `Dawnguard.esm` over it;
the gamepad's is `HelpManualXBox`), by title, their text the record's `DESC`
with its `[Activate]` tags replaced by the names of the keys bound, taken
from the gameplay context or, for a menu's event, the first context binding
it. The original draws the keys' button art there; here they are named.
The movie asks for the list and opens it at once, so it is filled as the
system page is set up. TODO(unverified): that the lists of installed
Creations and mods (`HelpManualInstalledContent`, `HelpManualMods`) are not
part of this page.

### Controls

The rows are the gameplay events of `controlmap.txt` (the one in force, a
mod's too) that have the keyboard or mouse "can be remapped" flag set, in
the file's order, each with the movie's art of its first key, or of its
mouse button. **They are only shown**: pressing a row asks for no new key
and changes nothing (#297). The movie fills and sorts its list while the
request is still unanswered, so it is filled ahead, as the help list is.
TODO(unverified): that the original lists these events, in this order.

### General stats

The names of the 104 lines are those of `interface/translate_english.txt`
and of the Creation Kit wiki's `QueryStat` list (read through
papyrus.bellcube.dev). TODO(unverified): which category each line is in
(web search excerpts place only some), and the rules below: what the
original counts as one of each is not known.

| Counted by the port | When |
|---|---|
| People, Animals, Creatures, Undead, Daedra, Automatons Killed | the player's kill, by the actor's type keyword |
| Locations Discovered | a map marker found |
| Days Passed | whole days of the game clock |
| Hours Slept, Hours Waiting | each hour of the menu |
| Skill Increases, Training Sessions | a skill goes up, a trainer's lesson |
| Books Read, Skill Books Read, Spells Learned | a book read for the first time, a tome learned from |
| Food Eaten, Potions Used, Poisons Used, Ingredients Eaten | used from the inventory or a hotkey |
| Potions Mixed, Poisons Mixed, Magic Items Made, Soul Gems Used, Souls Trapped | the alchemy lab, the enchanter, a recharge, a soul taken |
| Weapons and Armor Made and Improved | each craft or improvement, not each item of one |
| Words Of Power Learned and Unlocked, Times Shouted | the player's |
| Quests Completed and the line of its type | once, a quest with objectives of type main, college, thieves, brotherhood, companions, daedric, side, civil war, Dawnguard or Dragonborn (the side quests' line is left to the scripts) |
| Locks Picked, Pockets Picked, Items Pickpocketed, Items Stolen | each lock opened by the pick, each take |
| Assaults, Murders, Trespasses, Total Lifetime Bounty, Largest Bounty | a witnessed crime that adds gold (Largest: the most owed to one hold) |
| Times Jailed, Days Jailed, Jail Escapes | sent to jail, a sentence served, an escape |

The game's own scripts count, through `IncrementStat`, among others: Horses
and Houses Owned, Side Quests Completed, Persuasions, Bribes,
Intimidations, Necks Bitten, Vampirism Cures, Werewolf Transformations,
Standing Stones Found, Nirnroots Found, Wings Plucked, Stores Invested In,
Questlines Completed and Brawls Won, as far as the port runs those scripts.

Stay at 0 (nothing counts them): Dungeons Cleared, Gold Found, Most Gold
Carried, Chests Looted, Barters, Diseases Contracted, Days as a Vampire
and as a Werewolf, Mauls, Misc Objectives Completed, Critical Strikes, Sneak
Attacks, Backstabs, Weapons Disarmed, Bunnies Slaughtered, Dragon Souls
Collected, Shouts Learned, Unlocked and Mastered, Ingredients Harvested,
Fines Paid, Horses Stolen and the bounties by hold (the Tribal Orcs' too). A save from before
this counted only kills, locations, skills, levels, training and what
scripts counted; the rest starts at 0.

## Main menu

Started with no `--cell`, `--worldspace`, `--new-game`, `--mesh` or
`--instances`, the viewer opens `startmenu.swf` over the logo
(`meshes/interface/logo/logo.nif`) with the main theme. Continue loads the
newest save, New starts the opening as `--new-game` does, Load lists the
saves (the card gives the save's picture, name, race, level, time played and date, see
[saves](saves.md)) and Quit asks, then leaves. With no save Continue is not listed
and Load is greyed. Credits is taken off the list, and the movie's sounds
are not played.

The menu needs only the files mounted; the plugins are read behind it, and
an entry chosen early waits, the menu going on. A save is read and decoded
on a worker before the menu is left: one that cannot be says so in a
message box. Each game is a new session over a fresh read of the plugins,
so nothing of the last one reaches it.

TODO(unverified): the camera, light and any mist behind the menu, the
theme's volume, and whether New and Continue ask first. The original lists
characters before their saves; saves here hold no character.

## Loading screens

A wait for the world (a save being loaded, a destination not resident, a new
game starting, the menus still loading) shows `loadingmenu.swf` once it has
lasted three quarters of a second (`sky_game::loading`; the delay is the engine's own). It
goes the frame the wait ends. A trip or a load that is ready sooner keeps the
short fade.
An arrival far off in the worldspace shown (fast travel) is black until the
cells around it are there, and counts as a wait.

The screen has the level bar and the text of one `LSCR` record, picked by the
game's generator among those whose conditions hold on the player; when there
is none, among those without conditions. Under it the
world stands still, input does nothing and the ambience stops; music goes on.
To keep the picture moving, a session loads its menus one a frame.

Not done: the record's model, its scale, turning and camera path, and the
screens kept for the first load after the main menu (#288).

## Console

The control map's `Console` key (the place left of 1, whatever it types)
opens `console.swf` over everything: play, the other menus, the main menu,
death and the loading screen. The key again closes it, and so does Escape
(TODO(unverified): no source says what Escape does there). The movie
keeps the history; a line entered runs in the command layer
(`Session::console`) and the answer goes under it. Up and Down walk the
lines entered, PageUp and PageDown scroll
([UESP, "Skyrim:Console"](https://en.uesp.net/wiki/Skyrim:Console)). Behind
the main menu no game runs: only `help` answers.

Open, it has every key: typed characters follow the keyboard's layout, and
a dead console key leaves no accent on the next one. A menu's text field
(a name) keeps the key for its character while the console is closed
(TODO(unverified): what the original does there).

Not done: clicking a reference to select it, and the line that names it
(#607).

## Sources of the menus

The movies are the game's own, in `interface/`. "Running" is what a movie
answers and calls in our player. "ActionScript" is its compiled code, read
under the [source policy](clean-room.md#the-interface-movies). When the
menus were checked against the policy
([#342](https://github.com/Ggargur/skyforge/issues/342)), every movie below
was read that way and compared with our code, except `quest_journal.swf`,
which already had been. No logic of a movie was found copied into ours.

| Movie | The module was written from |
|---|---|
| `hudmenu.swf` | HUD write-ups, running, ActionScript (the modes, Survival Mode's parts) |
| `messagebox.swf` | SkyUI, SKSE docs, running |
| `dialoguemenu.swf` | running |
| `inventorymenu.swf`, `containermenu.swf`, `bartermenu.swf` | SkyUI, running, the movies' code (clicks) |
| `magicmenu.swf` | SkyUI, SKSE docs, running |
| `favoritesmenu.swf`, `sleepwaitmenu.swf` | running |
| `lockpickingmenu.swf`, `levelupmenu.swf`, `trainingmenu.swf`, `statsmenu.swf` | the data file and running; whether their code was read then is not recorded |
| `craftingmenu.swf` | running, ActionScript |
| `book.swf`, `bookmenu.swf` | running, the movies' code (how it was read then is not recorded) |
| `quest_journal.swf` | ActionScript, SkyUI, running ([Journal](#journal)) |
| `tweenmenu.swf` | ActionScript, running (`sky_ui::tween_menu`) |
| `map.swf` | ActionScript, running (`sky_ui::map_menu`) |
| `startmenu.swf` | ActionScript, running (`sky_ui::main_menu`) |
| `racesex_menu.swf` | ActionScript, running (`sky_ui::race_sex_menu`) |
| `loadingmenu.swf` | ActionScript, running (`sky_ui::loading_menu`) |
| `console.swf` | ActionScript, running (`sky_ui::console_menu`) |

## Input routing

The [console](#console), when open, comes before all of these.

An open message box takes the keys it knows and the mouse (Tab goes to the
next button, but answers No to the question before a perk), then the
journal, the level-up menu, the skills menu, the training menu, the sleep and
wait menu, an open book
(the keys only), the lockpicking menu, the crafting menu, an open item menu
(the favourites menu is one),
the tween menu, then the dialogue menu. Other keys are dropped, and movement and look
input are reset.

A key a menu took stays out of the game until it is released, so holding
Escape on the last box does not quit. A key the menu does not use (W),
still held when the menu closes, is the game's again at once: the player
walks on without pressing it again.

## Translations

The menus' texts that start with `$` (`$Gold`, `$Equip`) are keys into the
interface translation tables, as in the original:

- `interface/translate_<language>.txt` in `Skyrim - Interface.bsa` (the
  base game's, 792 entries in English), then the plugins'
  `interface/translations/<plugin>_<language>.txt` in load order, then any
  other `interface/translations/*_<language>.txt` (SkyUI-style mods). A
  later file's entry wins.
- The language is `sLanguage` of the `--ini` file, `ENGLISH` without one;
  the plugins' string tables use the same language.
- The files are UTF-16 LE with a byte-order mark, one `key<TAB>text` entry
  per line. SkyUI's parameters work: `$Key{a}{b}` looks up `$Key{}{}` and
  fills the braces in order.
- Sizes are bounded: 4 MiB a file, 512 files, 200 000 entries, 1 KiB keys,
  8 KiB texts, 16 KiB after filling parameters (four levels deep at most).

Two places translate:

- **Text fields as the movie defines them.** A `DefineEditText` tag whose
  initial text is a `$` key gets the translation when the movie (or one
  it imports) is served; an HTML field is translated between its tags.
- **Text the scripts set.** The bridge wraps `TextField.prototype.text` and
  `htmlText` in getters and setters (`addProperty`) that call the native
  ones; a setter given a string that starts with `$` asks the game for the
  translation first. A field whose `noTranslate` is true is left alone.

A key without a translation shows as the key, as in the original.

As a movie is served, every `DefineEditText` that cannot be typed in
(`ReadOnly`) also gets `NoSelect`: Ruffle lets the mouse mark the text of a
field without it, and a number of the game's read-only fields lack it.
TODO(unverified): that a drag marks nothing in the original is a player's
report; no source says so.

## Modded menus

**A menu that a mod replaces runs by default, under a script budget.**
`--no-modded-menus` runs the base game's movies from
`Skyrim - Interface.bsa` instead.

**Why a budget.** Some mods' menus rely on Scaleform behaviour Ruffle
lacks, and their scripts can run away. Better MessageBox Controls'
message box, once used, starts a `setInterval` callback that allocated
gigabytes within one frame (in the review of #113 it hit a 4 GB
`ulimit -v` in under a second). Ruffle by itself stops a script only by
wall-clock time, and looks at the clock only every 2000 AVM1 actions
(10 000 AVM2).
Between two looks a loop can allocate without bound: a string doubled in
a loop reaches a gigabyte in about 150 actions. And a clock limit also
trips on a system hitch, swapping a menu that works.

**How a mod's menu is held.** Our Ruffle carries one patch,
`Player::set_script_guard`: a check the player runs before every AVM1
action and AVM2 instruction. When it says stop, the running script stops
as at a timeout, and the player runs no more of the movie's AVM1. Every
menu, a mod's and the base game's, gets a check that enforces its
[`ScriptBudget`](#script-limits) for each call into the player (an update,
an invoke, a key). Scripts the game did not call run as
calls of their own, with the budget whole: the callbacks of loads that
finish between frames (`MovieClipLoader.onLoadInit`, `LoadVars.onData`,
`XML.onLoad`) and `Stage.onResize` when the window is resized.

The base game's figures come from running every base game movie as if a
mod's, used as the game uses it (`tests/it/modded_menus.rs`), and none of them
is stopped. Per menu, at these sizes (the longest favourites list is under
[Script limits](#script-limits)):

| Menu | Actions | Heap |
|---|---|---|
| `hudmenu.swf` | 7 123 | 2.42 MiB |
| `messagebox.swf` | 1 942 | 0.35 MiB |
| `dialoguemenu.swf` | 5 486 | 0.85 MiB |
| `inventorymenu.swf` (400 items) | 277 771 | 15.82 MiB |
| `containermenu.swf`, `bartermenu.swf` (400 items) | 292 379 | 16.64 MiB |
| `lockpickingmenu.swf` | 7 493 | 0.85 MiB |
| `craftingmenu.swf` (each bench, 200 recipes) | 66 811 | 3.14 MiB |
| `bookmenu.swf` | 5 582 | 0.56 MiB |
| `quest_journal.swf` (50 quests) | 151 185 | 20.83 MiB |

- **The heap.** `sky_ui::CountingAlloc`, the viewer's global allocator,
  is the system allocator with a count per thread of bytes allocated less
  bytes freed. A menu's scripts run on the thread that calls into its
  player, and Ruffle collects garbage only between calls, so the count's
  growth over a call is what the scripts allocated in it, garbage
  included. Each call is measured from its own start, so what the game
  allocates or frees between calls (a cell loading) does not count, nor
  give a script more room. Each menu has its own count, call by call.
- **On a stop**, the base game's movie takes the mod's place, and what the
  menu showed shows again: the open message and the queued ones, the
  speaker and topics, the item list, the lockpicking bar, the crafting
  menu at its bench, the book bar. The HUD keeps its mode (the one it has
  under the crafting menu).
  The log says why: `ui: a script in the mod's interface/messagebox.swf
  grew the heap by 256 MiB in one call, past its cap; stopped, using the
  base game's`.
- **At load** the same: a mod's menu that fails to load, or runs past its
  budget while loading, is not used.
- A movie that is stopped with nothing to swap to (the base game's own,
  or a mod's whose base game's movie does not load) is
  [left](#a-menu-whose-script-was-stopped).

Measured on the base game's message box with a runaway added before its
own code (a click starts an interval that keeps 30 KB a step): the click
is answered, the runaway is stopped at the cap about 100 ms later, and
the base game's box shows the queued message and answers it. The heap
peaked at 256 MiB, the cap, against gigabytes without the budget. The
check before every action cost the HUD's update about 20 µs a frame (520
against 500, measured when only mods' menus had it).

What the budget does not cover:

- One native call can allocate more than the cap at once, since the check
  runs between actions: a string doubled at the cap ends at twice the cap,
  and joining a huge array could go further. Loops, which is how scripts
  run away, are stopped within one step.
- A leak spread over many calls, each within the cap, is not stopped.
  Adding up each call's growth per menu does not measure what a menu
  holds: allocations that cross a call's bounds (values the game takes
  out, frees outside a call) make the sum creep, by about 0.5 MiB per
  opening of a 400-item inventory while the heap itself stays flat (#177).
- Without `CountingAlloc` as the global allocator (another program using
  `sky-ui`), only the action budget holds.
- The patch lives on the `skyforge/script-guard` branch of
  [Ggargur/ruffle](https://github.com/Ggargur/ruffle), one commit over the
  pinned nightly (MIT OR Apache-2.0, as Ruffle), tagged
  `skyforge-script-guard-1`. It is small and could go
  upstream.

### Script limits

One call into a menu may spend:

| Limit | Mods' menus | The base game's | Most the base game's menus take |
|---|---|---|---|
| Script actions | 10 000 000 | 50 000 000 | 13 810 970 (journal, 1000 quests) |
| Heap growth | 256 MiB | 1 GiB | 129 MiB (the same) |
| Wall clock | 5 s | 5 s | under 1 s |

- **Counted, not timed.** Actions and bytes are counted, so a slow or busy
  machine does not stop a script, and the figures are the same in every
  build. (A 50 ms wall-clock limit on the base game's movies used to stop
  honest scripts, and a stopped movie stays broken.)
- **The wall clock** is only for actions that are each slow (a native call
  on a huge array). It is read every 1024 actions and when the call returns,
  so a call of few slow actions is stopped too, though only once it is over.
  A call that runs no script action is not stopped. Ruffle's own clock limit
  is off.
- **A runaway** costs a hitch: an empty loop runs the base game's 50 000 000
  actions in about 0.9 s here (dev profile), a mod's 10 000 000 in 0.3 s.
- The journal and the favourites menu are by far the heaviest at their
  longest (the item menus with 400 items take 292 379 actions and 16.6 MiB).
  The favourites (1024 entries: 4 940 767 actions, 114 MiB) are about a tenth
  of the base game's limits and half a mod's. The journal at 1000 quests is
  over a quarter of the base game's actions and past a mod's, so a mod's
  journal listing that many would be swapped for the base game's.

### A menu whose script was stopped

A movie that was stopped answers nothing, so its menu is not left up (it
would keep the input, and most of them stop the world):

- the menu is closed, and the game is told as if the player had left it
  (a message box is answered with its last button, the one that declines in
  the questions the game itself asks; the queued messages still show);
- the base game's movie is loaded afresh, so the menu opens again. A movie
  that was stopped while not up (the HUD, a movie stopped as it loaded) is
  loaded afresh only once, so that one that always runs away does not cost a
  load every frame. Where there is no base game movie to load, the menu stays
  stopped;
- a message waiting to be shown brings one more load of the box. When that
  movie is stopped as it loads too, or there is none, the waiting messages are
  answered with their last button, unseen, so that no script waits for good;
- a book whose page movie is stopped is left;
- the log says why.

`UiAssets::is_modded` compares a menu with the base game's once per path
and keeps the answer: the files are fixed for the session.

## How it works

`sky-ui` has no game↔movie API from Ruffle to build on, so it bridges the gap
itself.

- **The bridge.** A small hand-assembled AVM1 action (built from the public
  SWF spec) is injected as the first tag of frame 1, so it runs before the
  movie's own code. It registers callbacks to invoke, get, set and measure
  movie members. Calls from the movie to the game come back through Ruffle's
  ExternalInterface and FSCommand providers.
- **Scaleform extensions.** The menus rely on `_global.gfxExtensions`,
  `Stage.visibleRect` and `safeRect`, and `TextField.numLines`,
  `getLineMetrics`, `getLineOffset` and `getLineIndexAtPoint`. The bridge
  sets or polyfills them before frame 1 (the last two from a table the host
  lays out, see [Book menu](#book-menu)).
  `Mouse.getTopMostEntity`, which every menu movie calls, is a walk down
  the display list by `hitTest`, depth and `_visible` (buttons and text
  fields by their box), bounded in characters and levels
  (`mouse_extensions`). A clip's own shape over an unnamed child of it
  answers for the clip, as the journal's stepper arrows need. Without it the tween menu's entries could not be
  clicked, and the CLIK lists could not tell that the wheel was over them.
- **The mouse wheel** goes to the menu in front (`UiLayer::wheel`), whose
  lists move one row a notch: a movie moves one row per `onMouseWheel`,
  whatever its delta. A touchpad's fractions of a notch add up, a frame
  moves 8 rows at most (our own limit) and what is left of a turn is
  forgotten when another menu comes in front. The camera does not zoom
  under a menu. The world and local maps zoom by the turn itself; books and
  the skills menu take no wheel.
- **Fonts.** The menus import fonts from `gfxfontlib.swf`, which the game
  assembles from `Interface/fontconfig.txt`. `sky-ui` builds that stand-in
  from fontconfig and the `fonts_*.swf` libraries, and serves each movie only
  the subset it imports. In Scaleform every movie can use every alias of the
  library, imported or not: the container menu imports only
  `$EverywhereMediumFont` and `$EverywhereFont` but writes the steal chance
  in `$EverywhereBoldFont`, and a book's text names `$HandwrittenFont` or
  `$DaedricFont`, which `book.swf` itself never does. So every alias a movie
  does not import is given to the player as a font under that name, which a
  text run falls back to (#150).
- **Script limits.** Every movie runs under a budget of actions and heap
  ([Script limits](#script-limits)).
- **Drawing.** Ruffle uses the same wgpu version as the renderer and shares
  its device. Each menu is drawn into its own texture and blended over the
  frame with premultiplied alpha.

Menus load independently, so one failing leaves the others up. The crate also
runs headless on Ruffle's null renderer, which is how CI tests it.

Ruffle is not on crates.io. It is pinned to a git revision in
`crates/ui/Cargo.toml`: the nightly of 2026-12-07 (a13674d2) plus our
script-guard commit, from a fork ([Modded menus](#modded-menus)).

## Not done

- In the journal: remapping on the controls page (#297), help's button art,
  Save on Rest and Save on Wait, and the settings above that change nothing
  yet (#284). The main menu has no settings entry (`startmenu.swf` asks for
  none); its theme does not follow the volumes yet (#284).
- The other menus: the local map
  menu and fast travel (#286), the loading screens' models and the character
  menu (#288).
- In the crafting menu: the 3D item preview (`ShowItem3D`,
  `StartMouseRotation`), the smithing and constructible confirmations.
- In books: pictures centred by `<p align='center'>`, text wrapping
  around a picture, the book DESCs Ruffle's HTML parser drops (#276).
- Button art for the activate prompt.
- Translation of text a movie builds from parts after a `$` key (a key
  must start the string set).
- Returning `Message.Show` answers to Papyrus, and CLIK keyboard input for
  mods' menus (#177).
- Measured safe-zone values (the current ones are a guess).

## Tests

One file at a time or the whole binary. Two tests assert timings (a long
book's layout, the frame time) and can fail on a very loaded machine.

```sh
cargo test -p sky-ui --test it -- --ignored --nocapture
cargo test -p sky-ui --test it real_data:: -- --ignored --nocapture
cargo test -p sky-ui --test it books:: -- --ignored --nocapture
cargo test -p sky-ui --test it crafting_menu:: -- --ignored --nocapture
cargo test -p sky-ui --test it favorites_menu:: -- --ignored --nocapture
cargo test -p sky-ui --test it magic_menu:: -- --ignored --nocapture
cargo test -p sky-ui --test it modded_menus:: -- --ignored --nocapture
cargo test -p sky-ui --test it menu_clicks:: -- --ignored --nocapture
cargo test -p sky-ui --test it sleep_wait_menu:: -- --ignored --nocapture
cargo test -p sky-ui --lib real_data -- --ignored --nocapture
```

The runaway scripts the budget is tested against (`src/runaway.rs`: an
endless loop, a hoarding loop, a doubling string) are hand-assembled AVM1 and run in the ordinary tests.
