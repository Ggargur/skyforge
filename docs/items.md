# Items and inventory

Items lie in the world, sit in containers and bodies, and fill the player's
inventory. The player picks them up, takes and stores them through the
container menu, uses and drops them through the inventory menu, and buys and
sells them through the barter menu. Taking what someone owns is theft.

Sources: UESP (Inventory, Carry Weight, Containers, Crime, Leveled Lists,
Merchants, Speech, Leveling, the `CONT`, `LVLI`, `KEYM`, `SLGM`, `REFR`,
`FACT` record formats), the Creation Kit wiki
(the Papyrus `ObjectReference` and `Actor` item functions and events), the
xEdit record definitions and the Papyrus `.psc` files. The item menus also
rest on the game's own movies
([Sources of the menus](ui.md#sources-of-the-menus)). What the public
sources leave open is marked `TODO(unverified)` in the code and listed at the
end of this page.

## In the viewer

| Key or flag | Action |
|---|---|
| E on an item | Pick it up ("Iron Sword added" on the HUD) |
| E on a container or a body | Open the container menu |
| I | Open or close the inventory menu |
| E (in a menu) | Equip, take off, drink or eat; take or store in a container. A one-handed weapon goes to the right hand |
| Right button (inventory, the player's side of a container) | A one-handed weapon to the left hand, or out of it; anything else as E does. On the container's side the movie takes the thing |
| R (in a menu) | Drop (inventory), take all (container; the menu closes) |
| F (in a menu) | Mark or unmark a [favourite](ui.md#favourites-menu) |
| Tab, Escape, I | Close the menu |
| `--ui-key-at <FRAME:KEY>` | Press a menu key at a frame (smoke runs), e.g. `--ui-key-at 400:tab` |
| `--give <EDID[:N]>` | Start with an item, e.g. `--give IronArrow:40` |
| `--inventory-at <FRAME>` | Open the inventory menu at a frame, on its item list |
| `--open-container <ID>` | Open the container menu on a reference once the menus are up |
| E (in the barter menu) | Buy the vendor's item, or sell the player's |
| `--barter-with <ID>` | Open the barter menu with a vendor once the menus are up |
| E on a book | Read it where it lies |
| Left, Right (A, D) (reading) | Turn the pages |
| M1, M2 (reading) | Turn the pages back, forward |
| E (reading) | Take the book (or steal it) |
| Tab, Escape (reading) | Close the book |
| `--read <ID>` | Read a book (a `BOOK`, given if the player has none) from the inventory once the menus are up |

The log has `items:` lines for pickups, menus opening (with the time it took),
drops and thefts.

## Records

`sky-records` decodes `CONT` (its items, flags and weight), `KEYM`, `SLGM`,
and on placed references the owner (`XOWN`), the owner's faction rank
(`XRNK`) and the count (`XCNT`). `sky-world` reduces any item record (`WEAP`,
`ARMO`, `AMMO`, `ALCH`, `INGR`, `BOOK`, `SCRL`, `MISC`, `KEYM`, `SLGM`, a
carried `LIGH`) to an `ItemInfo`: kind, value, weight, damage, armor and
whether the player may carry it.

## Placed leveled items

A placed reference with `XLIB` has a dummy base and is the item its list
gives (CK wiki "LeveledItem"), `XCNT` times asked. It is rolled the first
time it is asked for, at its encounter zone's level, and kept in `PROG`
until its cell resets (`sky_world::placed_rolls`). `TODO(unverified)`: the
use of `XCNT`, and which form is taken when the list gives several.

## Leveled lists

A container's `CNTO` and an NPC's inventory and outfit name items or leveled
lists (`LVLI`). A list is resolved when the container is first filled:

- entries at or below the level: the level of the container's or NPC's
  encounter zone, or the player's outside any, kept from the first fill
  (see [Progression](progression.md#looking-and-deciding); `GetItemCount`
  only looks and moves nothing in);
- "use all" takes every one, else one is rolled;
- "each item" rolls each count of an entry on its own;
- chance none skips the list; a list with an `LVLG` global takes the
  global's value as its percent (the Master Trader perk's vendor gold),
  read when the list is rolled (NPC inventories, rolled in the world
  crate, keep the list's own number).

The roll is seeded by a number kept per game and the container's id, so the
same game always rolls the same chest, and another game rolls it differently.
A list met again in one container (named twice, or under a "use all" list)
rolls anew each time.
An NPC's own items roll as its worn gear does, so a body holds what the actor
was drawn with.

Rolls are bounded whatever the lists hold: a list met again inside itself,
directly or through others, gives nothing there; one roll looks at no more
than 10,000 lists and forms, and gives no more than 100,000 items.

## Containers and bodies

A container is filled from its record the first time it is opened (or a
script asks for its items), once. A body is searched the same way: its record
items and what the runtime holds for it (arrows stuck in it).

A body wears what is left on it (UESP "Skyrim talk:Waking Nightmare" speaks
of one stripped naked). The runtime notes the armor, weapons and ammunition
an actor had the last of taken from it (`Runtime::taken_gear`), by the menu
or a script; the dead one is drawn with what it wore less those, its race's
skin beneath, where it lies ([`dress`](../crates/game/src/live/dress.rs)).
A living actor that gets a piece back is rid of the note; a body keeps it, as
a thrall wears its own armor again only once raised (UESP "Skyrim:Dead
Thrall"). One a trade or a script's outfit dressed wears what it carries, so
nothing is noted of it while it lives, and being dressed forgets the notes. So
does a reset or a respawn. The quiver goes with the last of the arrows taken
([Weapons](actors.md#weapons)), and the bow stays without them.
TODO(unverified): that nothing put back shows on a body, and that the
original takes the quiver off one.

A locked container opens with its key or a lockpick
([Lockpicking](#lockpicking)); the activate prompt says what lock it has.

## Pickups and drops

Picking up a placed item hides its reference and keeps it with the taker. The
item and its count (`XCNT`) go to the inventory. A save keeps which
references are held and by whom.

Dropping an item puts a reference where the player stands: the one it picked
up for a single item, or a new one standing for the stack. Dropped and moved
references are saved.

A dropped item is no one's where it lies, so picking it up again is no
theft, even in an owned cell; an item that was stolen and dropped stays its
owner's. Items a script moves (`AddItem` of a reference) are never stolen on
the way.

A dropped item appears in front of the player, above the ground, and short
of a wall (the distances are TODO(unverified)). Its Havok body falls and
rests; a model without one stays where it appears. Its record's drop sound
(`ZNAM`) plays. A thin body that others land on is put back on the floor the
solver pushed it through. A brewed potion or poison has no record and lies
there as `RestoreHealth01` (TODO(unverified)).

What was dropped and is not held, and anything but an actor made at play
(`PlaceAtMe`, a quest alias that creates its object), is *loose*
(`Runtime::loose_item`): the script host shows it in the loaded cell it lies
in when that cell or a save loads, and when it appears or a script moves it
there (`crates/game/src/loose.rs`). A picked-up reference dropped elsewhere
no longer shows in its record's cell, whichever of the two loads first.

## What scripts place

An item is drawn as its world model. Anything else is drawn as a cell would
assemble a reference of its base: model, texture swap, collision, the light of
a `LIGH`, its name under the crosshair; a container opens with its record's
contents, and the base's scripts run on it. `PlaceAtMe` at the player, and
`MoveTo` to him, put the thing at his feet, turned as he faces
(TODO(unverified): the original's rotation).

An explosion (`EXPL`) goes off where it was placed, hurting whom it reaches
([explosions](combat.md#explosions)) and drawn as a spell's is
(model and light). One placed disabled waits for
`Enable`. It is not saved, and only the newest 64 are kept (the port's bound).

Not done: trigger volumes (a primitive belongs to a placed record, not to a
base), hazards and projectiles (not drawn), sitting on placed furniture,
`PlayAnimation` on an activator, an activator's sounds, `DeleteWhenAble`
(`Delete` only disables), `SetScale`, `TranslateTo`.

## Theft

A placed item or a container is owned by its `XOWN`, else by its cell's
owner. Taking it is stealing, unless the owner is the player or a faction the
player belongs to (at the rank asked).

Stolen items keep a stolen count in the inventory, also across moves between
containers and saves. A theft goes to the crime system
([Perks, stealth and crime](perks-and-crime.md)):

- an NPC owner: its crime faction;
- an owning faction that tracks crime: that faction;
- an owning faction that does not (an inn): the crime faction of who saw it.

The bounty follows the faction's crime gold for theft. Nobody saw it: no
crime. Taking from a body is never theft.

The crosshair says so before the player takes it: an item (a weapon, armor,
ammo, potion, ingredient, key, soul gem, scroll or misc item) says "Steal"
(the game's `sSteal`, which carries its own red markup; the HUD movie takes
the prompt as `htmlText`) where it said "Take". A container says
`sStealFrom` where it said "Search". Flora and trees keep "Harvest" (or
their own verb), and a bed and other furniture keep theirs. Unverified:
that the original shows `sStealFrom` over an owned container.

Scripts can change a reference's owner: `SetActorOwner` and
`SetFactionOwner` give it (a rented room's bed goes to the player), and
`GetActorOwner` and `GetFactionOwner` return the reference's own owner. A
script's owner outranks the record's and the cell's, and is saved.

A bed that is someone else's (or a faction's the player is not in, at the
rank) is refused: the player does not lie down, the HUD says the game's
`sNoSleepInOwnedBed` ("You cannot sleep in an owned bed.") and no bounty is
added, seen or not. A chair someone owns is sat on freely. A bed the player
rents is the player's, as a script gave it (`SetActorOwner`). Unverified:
the owner telling the player off by voice.

## Harvesting

Activating a plant (`FLOR`, or a `TREE` with an ingredient: mushrooms,
flowers, bushes, nests, egg sacs, hung food and coin purses) harvests it
(`sky_runtime::harvest`; CK wiki "Flora" and "Tree"):

- its ingredient (`PFIG`), or what a leveled list gives at the player's
  level, goes to the player, with the HUD's "added" line and the plant's
  sound (`SNAM`), if the season's chance (`PFPC`) comes up;
- "Mod Ingredients Harvested" perks change the count (Green Thumb: two), not
  that of what a leveled list gave (a purse's gold; unverified);
- an owned one is [theft](#theft);
- it runs `OnActivate` as any activation does;
- it shows the harvested look of its model
  ([Rendering](rendering.md#harvested-plants)) and has no crosshair prompt,
  until its cell resets or a script calls `Reset` on it. It is saved
  (section `HARV`).

Nothing is done per frame for it: the model changes when the plant does.

Only the player's activate key harvests. A script's `Activate` on a plant,
and an actor's, give nothing. Unverified: the seasons are the months by
threes from First Seed; a plant with all four chances 0 gives anyway; a
failed chance leaves it harvested with nothing; "Ingredients Harvested"
counts harvests, not ingredients.

## Lockpicking

A door or container with a lock (`XLOC`: level, key, flags) is locked until
its key or a pick opens it, or a script unlocks it (`sky_runtime::lockpicking`,
`sky_game::lockpicking`). Activating it:

- with its key in the inventory: it unlocks and opens;
- a lock only its key opens (level over 100): `sImpossibleLock`;
- no lockpicks (`Lockpick`, `MISC` 0x0A): `sOutOfLockpicks`;
- else the vanilla `LockpickingMenu` opens, with the tension wrench
  (`HighPolyShiv`, a whole lock: plate, core and wrench) and the pick
  (`HighPolyLockpick`) drawn before the eye, placed and moved as their
  models say: the models' `Intro` as the view opens, the core and the wrench
  by `Rotate` as far as the lock is round, the pick's `PickDamage` once as
  it starts to strain (its last pose holds) and `PickBreak` when it breaks
  (it takes no input till that has played). They have a projection of their
  own, that of an eye 1300 units from the lock (`fLockPositionYWide` in
  `[Interface]`, [STEP's INI
  guide](https://stepmodifications.org/wiki/Guide:Skyrim_INI/Interface), made
  for the 2011 game), so the pick's handle, which reaches toward the eye,
  is hardly larger than the rest. The lock's size on screen is ours,
  unverified. The `UILockpicking...` sounds play with them. When each sound
  plays, and the lights (the world's), are unverified.

The lock levels are Novice (up to 1), Apprentice (25), Adept (50), Expert
(75) and Master (100). A leveled lock (flag 0x04) rises with the player's
level from its own band.

The mouse or the arrow keys turn the pick; A or D turns the lock. Somewhere
in the pick's 180° is the sweet spot, sized by the lock's level, the
Lockpicking skill and the perks (UESP's formula, with the masters'
`fLockpickSkillSweetSpotMult`, `fPartialPick*` and
`fLockpickSkillPartialPick*` settings). In the sweet spot the lock turns all
the way and opens; near it, partly; beyond, the pick strains and breaks
after a time set by the level and skill. A broken pick costs a lockpick and
gives `fSkillUsageLockPickBroken` experience; a lock picked the first time
gives `fSkillUsageLockPick<level>`.

| Perk | Entry point | Effect |
|---|---|---|
| Novice to Master Locks | Mod Lockpick Sweet Spot | Sweet spot ×2 to ×3 for its band |
| Quick Hands | Mod Lockpicking Crime Chance | Picking is never a crime |
| Wax Key | Mod Lockpicking Key Reward Chance | The lock's key on success |
| Locksmith | Set Lockpick Starting Arc | A new pick starts within 45° of the sweet spot |
| Unbreakable | Make Lockpicks Unbreakable | Picks never break |

Picking a lock someone else owns, seen, is a crime of 5 gold with the
owner's crime faction. An opened container then opens its menu; a door
stays shut but unlocked.

`ObjectReference.Lock`, `IsLocked`, `GetLockLevel` and `SetLockLevel` work,
and `OnLockStateChanged` goes to the reference's scripts when a key, a pick
or a script locks or unlocks it.

## Pickpocketing

Activating a living actor while sneaking (the prompt says "Pickpocket"),
when it is not fighting the player, opens the container menu in its
pickpocket mode (`sky_runtime::pickpocket`). Each item's card shows the
chance to take it:

```text
chance = (fPickPocketActorSkillBase + skill) × fPickPocketActorSkillMult
       + (fPickPocketTargetSkillBase + victim's skill) × fPickPocketTargetSkillMult
       + fPickPocketAmountMult × gold + fPickPocketWeightMult × weight
       − fPickPocketDetected (the victim has detected the player)
```

then the perks, held to 0..90. Success takes the items, stolen from the
victim, and gives Pickpocket experience by their value. Failure closes the
menu and is a crime of 25 gold with the victim's crime faction
(`sPickpocketFail`); with no crime faction to report to, the victim attacks.
A victim that caught the player refuses it for two days
(`sNoPickPocketAgain`).

Items the victim wears are not listed unless a perk lets them be taken.
Items can be placed on the victim the same way (reverse pickpocketing).

| Perk | Entry point | Effect |
|---|---|---|
| Light Fingers (1 to 5) | Mod Pickpocket Chance | +20 to +100 |
| Night Thief | Mod Pickpocket Chance | +25 when the victim sleeps (lies on a bed's or bedroll's marker) |
| Cutpurse | Mod Pickpocket Chance | +50 for gold |
| Keymaster | Mod Pickpocket Chance | 100 for keys |
| Misdirection | Can Pickpocket Equipped Item | Worn weapons |
| Perfect Touch | Can Pickpocket Equipped Item | Any worn item of a victim that is not essential |
| Poisoned | Should Apply Placed Item | A poison placed on the victim takes effect |

A lock's state and level are saved with its reference. The strain on the
pick in hand, the locks picked (for their experience) and the victims that
remember the player are saved in section `THIF` ([Saves](saves.md)).

## Carry weight

What the player carries weighs the sum of its items' weights. It may carry
its `CarryWeight` actor value (300 without one): for the player its race's
starting carry weight (300), 5 more for each level-up into stamina, and what
effects add or take. Past that it is
over-encumbered: it walks, and the HUD says so once. The weight is worked out
again only when an inventory changes (the runtime's inventory revision), never
per frame.

## The menus

The inventory and container menus are the vanilla `inventorymenu.swf` and
`containermenu.swf` through Ruffle ([UI](ui.md#item-menus)).

The inventory menu lists the player's playable items by name, by category,
with the item card and the bar (carry weight, gold, armor rating). Gold is in
the bar, not the list.

Using an item:

- weapons, apparel and ammunition are equipped or taken off, by the slot
  rules of [Combat](combat.md);
- a one-handed weapon goes to the hand asked for, by the favourites menu's
  rules: the right one by E or the left button, the left one by the right
  button. Its row is marked L, R or both;
- a torch is held ([Torches](#torches)), its row marked L, and the
  marks of a follower's own things stay plain (TODO(unverified): what the
  original shows);
- `EquipItem` on a potion or food from a script drinks or eats it;
- potions and food are drunk or eaten: their effects go on the player;
- a poison goes on the weapon in hand;
- an ingredient is eaten: its first effect, and the effects it shows are
  learned ([Crafting](crafting.md#alchemy));
- a book is read ([Books](#books)).

Improved items show their quality ("Iron Sword (Fine)") with the bonus and
value. Potions and items made at play show the names crafting gives them, and
a soul gem holding a trapped soul shows the soul
([Crafting](crafting.md).

The container menu lists the container's items (red when taking them is
stealing) above the player's.

Opening a menu lists the inventories once: about 2.5 ms for the inventory
menu and 4 ms for a container in the Bannered Mare, well inside a frame.

## Torches

A `LIGH` that can be carried is equipped like any other item, from the
inventory, a container's own side, the favourites or a hotkey (either
button). It goes in the left hand: a shield, the left hand's weapon or
spell and a weapon held in both hands give way, and equipping one of those
takes the torch out. `GetEquippedItemType(0)` answers 11 and `IsTorchOut` 1
(CK wiki), and the player's graph is told hand type 11, so it plays the
vanilla behaviors' torch pose (`tor_1hmpose`).

It is in the hand while the weapons are out and not on furniture: its model
with its flame on the skeleton's `SHIELD` node, the record's light
(radius, colour, fade, flicker) at the model's `AttachLight` node, which
also counts for how well the player is seen, and its `SNAM` sound. It burns
the record's time (240 seconds for `Torch01`), starting over when equipped
again (UESP "Skyrim:Torch"); burnt out, there is one fewer. The seconds
burned are saved (`TRCH`). TODO(unverified): that a torch is put away with
the weapons, that the seconds run only while it is in hand, that the next
one of the stack stays in the hand, and any expiry message.

Others take a torch out on their own, looked at every 5 seconds
(`fTorchEvaluationTimer`, CK wiki "Category:Settings"): outdoors in the
climate's full dark, whoever's race may hold one (`RACE` `VNAM` bit 11) and
who carries a light that can be carried; one a script or the console equips
is held at any hour. It is in the left hand with the weapons away too (the
behaviors' `torchEquip`), not on furniture, not in a fight with a shield, a
second weapon, a staff, a bow or a weapon of both hands, and not while a
package has it cast with its hands up. One that casts in a fight keeps it:
its hands do not show the spell yet (#329). It does not burn down (UESP
"Skyrim:Followers"). The nearest 24 are shown; their lights stand in the
frame's 16 with the placed ones, the nearest first, and are heard within
2000 units. Their inventory and what they wear are left alone:
`GetEquippedItemType(0)` answers 11, `IsTorchOut` 1 and `IsShieldOut` 0, and
nothing of it is saved. TODO(unverified): none indoors, where the original
asks the light level (`fTorchLightLevelInterior`, 40), which is not measured
here; what `fTorchLightLevelMorning` and `...Night` count; that a shield on
the arm does not hold a torch back outside a fight.

The player's `TorchBashPerk` puts `TorchBashFireSpell` on whom a bash hits
while the torch is out. Such a bash also meets what has no solid collision
from the chest ahead and down to the floor, with the torch as the source of
its `OnHit`, so oil pools catch (UESP "Skyrim:Torch"; `TrapGasOnHit` lists
`Torch01`).

## Scripts

Natives:

- `ObjectReference`: `AddItem` (forms, form lists and leveled lists),
  `RemoveItem` (into another container), `RemoveAllItems`, `GetItemCount`,
  `DropObject`, `PlaceAtMe`;
- `Actor`: `EquipItem`, `UnequipItem`, `IsEquipped`, `GetEquippedWeapon`,
  `GetEquippedArmorInSlot`, `GetEquippedShield`.

Given a reference, `AddItem`, `RemoveItem` and `GetItemCount` mean that very
object (the CK wiki's pages of the three): `AddItem` takes it from where it
lies or from whoever holds it, `RemoveItem` deletes it or hands it on,
`GetItemCount` answers 1 for its holder. Only a reference a quest alias
names is followed from one inventory to another by trade, containers and the
like; another one stays noted with whoever took it, and counts there while
an item of its form is there. Copies of one form in one inventory are not
told apart, so which improvement or charge goes with a named reference is
the port's rule ([`copies`](../crates/runtime/src/copies.rs)). `AddItem`
does not take an `Initially Disabled` reference lying in the world. Scripts
of the masters that hand one to the player `Enable` it first; six quests
also add one to an NPC without, which gives nothing here (TODO(unverified):
what the original does).

`Actor.SetOutfit` changes an actor's default outfit: the old one's pieces
leave the inventory, the new one's are given and worn, whenever the actor
is loaded and on its body, and they are what a reset or a respawn gives
back. The rest of what it carries stays. The sleep outfit is kept and shows
nothing, and the player is left as it is
([`outfits`](../crates/runtime/src/outfits.rs)).

Events: `OnItemAdded` and `OnItemRemoved` to the container's scripts and its
aliases' (through `AddInventoryEventFilter`), `OnContainerChanged` to the
item's reference, `OnEquipped`/`OnUnequipped` to the item and
`OnObjectEquipped`/`OnObjectUnequipped` to the actor (also for
[shouts and spells](scripting.md#containers-casts-and-readied-spells)).

`AddItem` and `RemoveItem` on the player say so on the HUD unless silent.

## What a quest alias gives

An alias with items (`CNTO`: 157 aliases of 66 quests; keys, gear, notes,
and 160 entries that are leveled lists) adds them to the actor or container
placed in it, and they stay when it leaves (CK wiki "Quest Alias Tab"). That
happens as the quest starts (forced-into aliases too) and on `ForceRefTo`; a
quest that refuses to start gives nothing. A reference is given once while it
stays in the alias, so neither a load nor forcing the same one again adds
anything. Leaving and coming back is a new placement: a follower hired again
gets another hunting bow, as players report of the original (UESP
"Skyrim talk:Aela the Huntress/Archive 1", a talk page). A reset keeps what of it is still there (CK wiki
"Cell Reset"). Leveled lists are rolled at the holder's level, the same for
the same game, alias and reference. Items that are not playable
are given too, and no menu shows them: the follower's bow and arrows are such
(UESP "Skyrim:Followers"). TODO(unverified): that no `OnItemAdded` is sent.

Which aliases have given, and what, is saved (`ALGV`). A save from before it says none:
at its load each filled alias of a running quest gives what its reference
does not have. The player is left out: only `MQ101` gives him anything, the
prisoner's clothes.

An alias that creates from a leveled list (37 aliases) creates the first
item the list rolls, in that number; one that rolls nothing creates nothing.

## What a quest alias makes in a holder

An alias that creates its object "in" another alias (278 aliases of 148
quests in the five masters) puts it into the inventory of that one's actor or
container, once the quest is sure to start: the claw on Arvel, the
Dragonstone on the overlord. It is held there as a picked-up reference is
(`State::put_inside`): the alias still answers with it, its scripts get
`OnContainerChanged` when it changes hands, and dropping it puts that
reference down. A script's `AddItem` of a held reference takes it out of
whoever has it (CK wiki "AddItem - ObjectReference"). Where the holder is
neither (one static), it lies at the holder instead.

## Scripts on a copy that never lay in the world

An item whose record has a script, crafted, bought, taken from a chest or
given by a script, gets a reference of its own as it enters an inventory
(`item_scripts.rs`), so its `OnInit`, `OnContainerChanged`, `OnEquipped` and
`OnRead` run: the parts of a Hearthfire house build that way. One reference
per holder and form. It moves with the last of its form, and goes out of the
game when the last is destroyed. TODO(unverified): whether the original tells
a second copy of a stack, and when it drops the instance. A consumed item's
`OnEquipped` is not sent.

A script that names a held reference reaches the inventory. `RemoveItem`
takes that one item out and deletes it, or moves it to the other container
(CK wiki "RemoveItem - ObjectReference"). 120 of the game's script sources
have a line outside a comment matching
`RemoveItem\([^;]*\.Get(Actor)?(Ref|Reference)\(\)`, mostly an alias's
reference; `MQ103` takes the Dragonstone back so.
`MoveTo` takes it out of the inventory and puts it where it is sent (CK wiki
"DropObject - ObjectReference", notes), and so does
`MoveToMyEditorLocation` for one its record places (TODO(unverified): no page
says it for that one). A spent one is brought back by neither. `Disable` does
nothing to it (CK wiki "Using the Vanilla Courier"). `Delete` takes it out
for good (TODO(unverified): the CK wiki only says a delete waits while an
alias holds the reference).

While an alias holds it, the reference goes with the last item of its form
that leaves an inventory, and with a stack dropped whole (the first such
reference stands for the stack, any other lies beside it). A drop of one out
of several puts the alias's reference down first, unless it is a quest object
(below). A reset holder keeps
it, and a deleted one leaves it lying where it stood (a spent one goes with
it). The marker of a quest
target somebody or something carries is on the carrier, and there is none
while the player carries it.

A save made before this keeps such an item lying where it was.

## Quest objects

An alias with the flag Quest Object (0x4; 625 aliases of 252 quests in the
five masters) makes what it holds a quest object while it holds it (CK wiki
"Quest Alias Tab"). One question answers it (`quest_objects`): which of a
holder's items are, by the references the holder has that such an alias
holds. Nothing is stored: an emptied alias or a stopped quest ends it. Where
the reference is one of several of a form, as many as it stands for are, and
a stolen mark on the stack is taken to be theirs.

- The player cannot drop or sell it, store it in a container or give it to
  a follower, and is told `sDropQuestItemWarning`; he cannot eat it
  (`sNoEatQuestItem`). A container held by a Quest Object alias of the same
  quest takes it (CK wiki "Quest Alias Tab"). The barter menu does not list
  it (TODO(unverified): whether the original lists it and refuses).
- It weighs nothing, though its card says the weight (UESP "Skyrim:Quest
  Items").
- A jail leaves it with him, stolen or not (UESP "Skyrim:Dungeon
  Delving (Jarl - Caves)").
  `RemoveAllItems` leaves it unless `abRemoveQuestItems` (CK wiki
  "RemoveAllItems - ObjectReference"). A script that names it, or its form,
  takes it all the same; destroyed by its form, the last one takes the
  reference with it.
- It can be picked from a pocket, the claw from the living Arvel too, and
  reverse pickpocketed (UESP "Skyrim:The Jagged
  Crown (Imperial)": "even though the Crown
  is marked as a quest item").
- The menus show no mark: the four item movies (`inventorymenu.swf`,
  `containermenu.swf`, `bartermenu.swf`, `favoritesmenu.swf`) name no quest
  field of an item.

Benches use one up, and the reference goes with it. UESP has one
disenchanted ("Skyrim:Quest Items", Neloth's Ring of Tracking) and a soul gem
spent on a recharge ("Skyrim:Hunt and Gather"), both as bugs. TODO(unverified):
whether one can be enchanted (it can here: "Skyrim:Bow to the Master" has a bow
that may lose its quest mark so, "Skyrim:Dungeon Delving (Jarl - Caves)" says it
is not possible), whether one is smithed or mixed with, and whether a poison
that is one can be put on a weapon (it can).
A follower's hidden hunting bow counts in what he carries (no source says).

## Initially Disabled

A reference an alias with this flag creates starts disabled (CK wiki "Quest
Alias Tab"; only created references have the flag) and waits for a script's
`Enable`: `MQ101`'s soldiers and prisoners of the side not chosen stay away,
and Jurgen's horn is not in the tomb. 64 quests of the five masters have 114
such aliases. Made "in" an inventory, the item is there all the same:
disabling does not work in one (CK wiki "Using the Vanilla Courier").

No script of the game enables these, so nobody is there: `MQ101`'s aliases
68, 153 and 154 (torture room), `MQ104`'s soldiers 5 and 6 (their `Enable` is
commented out), `MS06Start`'s note (the same) and `DA13`'s third skeever.

A save made before this keeps them enabled.

## Barter

A vendor's barter line runs `ShowBarterMenu` in its fragment (109 vanilla
info fragments do); the game opens `interface/bartermenu.swf` over the
dialogue.

**Vendors.** An actor trades through the first of its factions that is a
vendor faction with a chest. A `FACT` record's vendor fields (xEdit):

| Field | Meaning |
|---|---|
| `DATA` flag `0x4000` | A vendor faction |
| `VEND` | A form list of the keywords the vendor buys and sells |
| `VENC` | The vendor's chest (a placed container): what it holds for sale, and its gold |
| `VENV` | Hours, radius, then "only buys stolen items" (byte 8, set on the nine Thieves Guild fences) and "not in list" (byte 9: anything without the list's keywords) |

**What is traded.** An item with a keyword of the list (or without one,
inverted), never gold. The same rule says what of the chest is for sale (CK
wiki "Faction": the vendor "will not sell items in this container unless
they also match the vendor's buy/sell list"). "This container" is the chest:
what the vendor carries is not offered. Over the five masters' leveled lists
that leaves out, among others, spell tomes (25 blacksmith factions),
enchanted rings, necklaces and circlets (22), 15 ingredients and potions
without a keyword (apothecaries), Orgnar's recipes, eight master scrolls
(spell vendors) and Elrindir's leather, leather strips, iron ingots and
torches. UESP "Skyrim:Merchants" speaks of bugged chest items the player can
buy only with the Merchant perk, and "Skyrim:Orgnar" of his recipes; its
merchandise tables list what a chest holds, these among it, not what is
offered. A vendor faction with no list, not inverted, sells nothing
(vanilla's second Bannered Mare faction, whose members that are innkeepers
trade through the first).
Stolen items only a fence buys (it buys clean ones too); a merchant is not
offered the player's stolen items. An item bought from a fence stays stolen
here; whether it does in the original is not verified.

**Services** (`GetOffersServicesNow`). The service topics (barter, training,
repair, rent a room...) are behind this condition. It is true for an actor
whose current package has the "Offers Services" flag (`PKDT` 0x1; CK wiki
"GetOffersServicesNow"), and for one in a vendor faction that is open: the
game hour is within the `VENV` start and end hour (the end excluded; start
after end runs through midnight; equal hours mean all day), and the actor is
where the faction's `PLVD` says: in the cell it names, or within the `VENV`
radius of the reference it names. Other location kinds are not checked, and
a dead actor serves no one.

The faction rule is needed: 85 vanilla packages carry the flag, and of the
NPC records in vendor factions (the followers' faction aside) only 30 of 187 list one;
Belethor, Arcadia and Hulda list none, while their "what have you got for
sale" topics ask the condition. The flag is what lets Delphine, in no vendor
faction, rent a room. Stall and forge vendors serve only at their stall (the
faction's reference). Not verified
against a public source: that a flagged package also counts outside a
member's faction hours, the open end, and equal hours as all day.

**Prices** (UESP "Skyrim:Speech"). With the player's Speech `s` (capped at
100) the factor is `fBarterMax − (fBarterMax − fBarterMin) × s / 100`
(3.3 and 2.0 in vanilla). An item costs `value × factor × Mod Buy Prices`,
at least 1.05 × value; it fetches `value × Mod Sell Prices / factor`, at
most its value. The perk entry points run with the vendor on their second
tab ([Perks and crime](perks-and-crime.md)). The menu multiplies the values
itself (`SetBarterMultipliers`), and so does the runtime, rounding to the
nearest gold piece; nothing is free.

**Fortify Barter** ("You haggle for `<mag>`% better prices") needs no code
of its own: the effect raises `SpeechcraftPowerMod`, and the player's
`AlchemySkillBoosts` perk multiplies "Mod Buy Prices" by
`1 + SpeechcraftPowerMod × -0.01` and "Mod Sell Prices" by
`1 + SpeechcraftPowerMod × 0.01` (the game data's own rule, which the
perk entry points run). A test on the vanilla data pins a Potion of
Haggling (10%) at buying 10% cheaper and selling 10% dearer.

**The Merchant perk** ("Can sell any type of item to any kind of
merchant") gives the player an ability whose effect sets the actor value
`BypassVendorKeywordCheck`: while it is above 0 every vendor buys any
playable item, whatever its list says, and its whole chest but the gold is
for sale (UESP "Skyrim:Merchants"). Gold is still not traded, and a vendor
that does not buy stolen goods still refuses them.

**The Fence perk** sets `BypassVendorStolenCheck`: every vendor then buys
stolen goods its list allows. The perk's description says the vendor must be
invested in; UESP "Skyrim:Speech" reports any merchant, as a confirmed bug.

**The Investor perk**'s dialogue moves 500 gold to the vendor itself and sets
a global that makes its chest's lists add 500 at later restocks. The first
counts because a vendor's gold includes what it carries (below). A restock
does not take it away, so until the vendor has paid it out it has both, 1000
more than before, where UESP "Skyrim:Merchants" gives 500.
TODO(unverified): what the original does.

**The Master Trader perk** ("Every merchant in the world gains 1000 gold
for bartering") sets a global (`PerkMasterTrader`) through its quest
stage. The vendor gold in the merchants' chests is a leveled list whose
chance none is that global (`LVLG`), so a chest filled or restocked after
the perk has 1000 gold more. TODO(unverified): a chest filled before the
perk gets it only at its next restock.

**Trades.** Buying takes as many as the player can pay for. Selling pays
what the vendor has when it cannot pay in full (a "raw deal"): the menu asks
first with `sNotEnoughVendorGold`. The vendor's gold is the gold in its
chest and its own (UESP "Skyrim:Merchants": pocket change "is added to the
merchant-specific gold"); it pays its own first. TODO(unverified): the
order.

**Restocking.** A vendor's chest fills from its record when trading first
opens it, and again (emptied first, leveled lists rolled anew) once
`iDaysToRespawnVendor` game days (2 in vanilla) have passed since it was
last filled. What the player sold is gone then.

**Speech experience** (UESP "Skyrim:Leveling"). A trade gives
`UseMult × base value + UseOffset` experience (the `AVSK` values of
`AVSpeechcraft`: 0.36 and 0); Speech goes up from level `L` after
`ImproveMult × L^fSkillUseCurve + ImproveOffset` (2, 1.95 and 0), with the
rest kept. The HUD says so (`sSkillIncreased`). Speech stops at 100.

The days the chests were filled and the experience are saved (section
`BRTR`, [Saves](saves.md)).

## Books

`sky_runtime::books` decides what reading does, `sky_game::books` shows it.
The menus are in [UI](ui.md#book-menu).

Reading a book:

- **Activating one where it lies** opens the book menu on it. The book stays
  where it is.
- **Using one in the inventory** opens it there.
- **Using one of a container's** in the container menu opens it there.
  TODO(unverified): which key the vanilla container menu reads with.
- **A spell tome** cannot be read (CK wiki "Book"): activating one in the
  world picks it up (the prompt says Take, or Steal), and where the menu
  would read a container's, it is taken (TODO(unverified): that too). The
  menu's E takes it as any item.
- **In combat** the player cannot read: `sCanNotReadBook`.

What a read does (UESP "Skyrim:Books", "Skill Books", "Spell Tomes"):

- A **skill book** (`DATA` flag 0x01) raises its skill one level the first
  time it is read; later reads give nothing. The HUD says so
  (`sSkillIncreased`). Picking a skill book up or taking it from a container
  also counts as reading it.
- A **spell tome** (flag 0x04) read from the inventory teaches its spell and
  is used up: `sSpellAdded` ("New Spell Learned: Frostbite"), and no book
  menu opens. If the player already knows the spell, the tome stays and the
  HUD says `sAlreadyKnown`.
- **Notes and other books** only show their text.

The book's and the note's animations and paper are read on a thread started
with the session, so opening one reads no file in the frame.

Every read marks the book as read. The read books are saved in section
`BOOK` ([Saves](saves.md)).

Scripts hear of a read through `OnRead()` on the book's reference. A book
read from the inventory also counts as equipped for the moment:
`OnObjectEquipped` goes to the reader and `OnEquipped` to the reference.

The book menu's **Take** (E) picks the book up, or takes it from the
container. That is a theft when someone owns it, and the bar says `$Steal`.
A carried book has no Take button, and neither does a book flagged "can't
be taken" (`DATA` 0x02).

**The model.** `INAM` names the static drawn while the book is read. A note
is told by its model, one under `clutter/books/note`: every vanilla `BOOK`,
notes included, has `DATA` type 0. The model is drawn as an actor of its
behavior project (`book01project.hkx`, `note01.hkx`), placed before the eye
and lit by a reading light. It opens with `bookopen` and plays
`bookpagef`/`bookpageb` on each turn. Its page shapes are drawn with page
textures made from the paper (`LargeBookPaper01.dds`, `LargeNote01.dds`)
with the menu's page laid over it. The shapes are skinned to different
bones, so each has its own texture: `Base Page1` (the cover's page, left,
it does not move while pages turn), `Base Page2` and `Base Page3` (the
front and back of the turning leaf, `Book TurnPage1`…`10`) and `Base
Page4` (the right page under the leaf). At rest they show the spread the
book is open at. While a leaf turns forward the cover's page and the
leaf's front show the spread turned from and the leaf's back and the page
under the right the new one, so the leaf carries its own page away and
brings the next; turning back is the other way about
(`sky_game::books::slot_faces`; the old spread is kept from the last time
the menu's pages were drawn, and the textures are made again when the turn
has played). TODO(unverified): which shape lies where is read from the
bones in `book02.nif` and the poses seen in the viewer.

## Saves

Section `INVT` (version 3) holds every inventory with its equipped and
stolen items and what each hand holds, the containers already filled,
the roll seed, the held references, the dropped stacks and what actors had
taken from them ([Saves](saves.md)).
Section `BOOK` (version 1) holds the books the player has read.
Section `OWNR` (version 1) holds the owners scripts gave references and the
faction rank, by reference. A save without it has the owners the records
give; one with it loads in a build that does not know the section (it is
skipped).

## Not done

- Barter follow-ups (#278): goods a vendor carries (UESP "Skyrim:Merchants":
  sold with the Merchant perk; hunters and peddlers trade without a filled
  chest), and a message when the player cannot afford an item (UESP
  "Skyrim:Merchants": "You don't have enough gold.", at the top left of the
  screen; here the trade just does not happen).
  Skill experience and the player's level are in
  [Progression](progression.md).
- Lockpicking and pickpocketing follow-ups (#150): the Skeleton Key's model,
  the view's own camera and light, guards' crime alert, the player's level,
  sleeping NPCs.
- Crafting menu follow-ups (#173): naming an enchanted item, the power
  slider, the 3D preview, confirmations, and recharging from the inventory
  ([Crafting](crafting.md)).
- Book follow-ups: pictures in the middle of a wrapped paragraph and
  centred ones, the book texts Ruffle's HTML parser drops (#276).
- Scrolls from the menu; others' torches indoors in the dark (#516).
- A picked-up reference whose form has no script and that no alias holds
  goes back into the world only when that single item is dropped. When its items leave another way (moved to a container,
  removed by a script, eaten, dropped as part of a stack) the reference
  stays with its old holder, hidden, and scripts are not told it moved.
- Respawning containers refill when their cell resets, not by a clock
  of their own (vendor chests have one); see
  [Progression](progression.md#resets).

## Unverified

- The HUD's "added" lines and the over-encumbered line are written out, not
  read from their game settings.
- The item card's "Light Armor" and "Heavy Armor" are not read from the
  skills.
- A leveled list with no entry at or below the level gives its lowest
  entries.
- An item in an owned cell is the cell owner's even outdoors; followers' and
  spouses' things are not told apart.
- A faction owner that keeps no bounty gives the crime to a witness's crime
  faction, not the location's.
- `PlaceAtMe` places one reference standing for a stack of items.
- `RemoveAllItems` moves stolen items as anyone's own unless
  `abKeepOwnership` (CK wiki "RemoveAllItems - ObjectReference").
- The left hand's `GetEquippedWeapon` is always None.
- The container menu's categories: the container's side as one category
  named after it.
- Books: a note is told by its model; a container's tome is taken where a
  book would be read; the equip events of a book read from the
  inventory; the reading light; a skill-up keeps the experience the skill
  had towards its next level; a CR LF in a book's text is one line break;
  which page shape shows which page.

## Tests

```sh
cargo test -p sky-runtime --test it items::
cargo test -p sky-world items
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it items_real:: -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-ui --test it item_menus:: -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it books_real:: -- --ignored --nocapture
cargo test -p sky-runtime --test it taken_gear::
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it looted_real:: -- --ignored --nocapture
```

The real-data tests roll the Embershard Mine boss chest (the same in one game,
different in another), steal in the Bannered Mare with Hulda watching (a
bounty with `CrimeFactionWhiterun`), and run Hulda's rent-a-room fragment,
whose `RemoveItem` takes 10 gold.
