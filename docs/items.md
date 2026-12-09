# Items and inventory

Items lie in the world, sit in containers and bodies, and fill the player's
inventory. The player picks them up, takes and stores them through the
container menu, uses and drops them through the inventory menu. Taking what
someone owns is theft.

Sources: UESP (Inventory, Carry Weight, Containers, Crime, Leveled Lists, the
`CONT`, `LVLI`, `KEYM`, `SLGM`, `REFR` record formats), the Creation Kit wiki
(the Papyrus `ObjectReference` and `Actor` item functions and events), the
xEdit record definitions and the Papyrus `.psc` files. What the public
sources leave open is marked `TODO(unverified)` in the code and listed at the
end of this page.

## In the viewer

| Key or flag | Action |
|---|---|
| E on an item | Pick it up ("Iron Sword added" on the HUD) |
| E on a container or a body | Open the container menu |
| I | Open or close the inventory menu |
| E (in a menu) | Equip, take off, drink or eat; take or store in a container |
| R (in a menu) | Drop (inventory), take all (container) |
| F (in a menu) | Mark or unmark a favourite |
| Tab, Escape | Close the menu |
| `--give <EDID[:N]>` | Start with an item, e.g. `--give IronArrow:40` |
| `--inventory-at <FRAME>` | Open the inventory menu at a frame, on its item list |
| `--open-container <ID>` | Open the container menu on a reference once the menus are up |

The log has `items:` lines for pickups, menus opening (with the time it took),
drops and thefts.

## Records

`sky-records` decodes `CONT` (its items, flags and weight), `KEYM`, `SLGM`,
and on placed references the owner (`XOWN`), the owner's faction rank
(`XRNK`) and the count (`XCNT`). `sky-world` reduces any item record (`WEAP`,
`ARMO`, `AMMO`, `ALCH`, `INGR`, `BOOK`, `SCRL`, `MISC`, `KEYM`, `SLGM`, a
carried `LIGH`) to an `ItemInfo`: kind, value, weight, damage, armor and
whether the player may carry it.

## Leveled lists

A container's `CNTO` and an NPC's inventory and outfit name items or leveled
lists (`LVLI`). A list is resolved when the container is first filled:

- entries at or below the level (the player's for containers);
- "use all" takes every one, else one is rolled;
- "each item" rolls each count of an entry on its own;
- chance none skips the list.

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

Locked containers stay locked: there is no lockpicking yet, and the activate
prompt says what lock it has.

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

## Carry weight

What the player carries weighs the sum of its items' weights. It may carry
its `CarryWeight` actor value (300 without one). Past that it is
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
- `EquipItem` on a potion or food from a script drinks or eats it;
- potions and food are drunk or eaten: their effects go on the player;
- a poison goes on the weapon in hand.

The container menu lists the container's items (red when taking them is
stealing) above the player's.

Opening a menu lists the inventories once: about 2.5 ms for the inventory
menu and 4 ms for a container in the Bannered Mare, well inside a frame.

## Scripts

Natives:

- `ObjectReference`: `AddItem` (forms, form lists and leveled lists),
  `RemoveItem` (into another container), `RemoveAllItems`, `GetItemCount`,
  `DropObject`, `PlaceAtMe`;
- `Actor`: `EquipItem`, `UnequipItem`, `IsEquipped`, `GetEquippedWeapon`,
  `GetEquippedArmorInSlot`, `GetEquippedShield`.

Events: `OnItemAdded` and `OnItemRemoved` to the container's scripts and its
aliases' (through `AddInventoryEventFilter`), `OnContainerChanged` to the
item's reference, `OnEquipped`/`OnUnequipped` to the item and
`OnObjectEquipped`/`OnObjectUnequipped` to the actor.

`AddItem` and `RemoveItem` on the player say so on the HUD unless silent.

## Saves

Section `INVT` (version 2) holds every inventory with its equipped and
stolen items, the containers already filled, the roll seed, the held
references and the dropped stacks ([Saves](saves.md)).

## Not done

- Barter. The container menu would need the vendor's gold, prices from the
  speech and barter settings, and the buy and sell events.
- Lockpicking and pickpocketing.
- Crafting.
- The book menu: reading a book picks it up.
- Torches, ingredients and scrolls from the menu.
- Favourites are not saved: a load forgets them.
- A picked-up reference goes back into the world only when that single
  item is dropped. When its items leave another way (moved to a container,
  removed by a script, eaten, dropped as part of a stack) the reference
  stays with its old holder, hidden, and scripts are not told it moved.
- Respawning containers: cells have no reset timer yet, so a container is
  filled once and stays as the player left it.
- Dropped references show where they fell, but not again after their cell
  unloads and loads.
- `$` strings in the menus are not translated yet.

## Unverified

- The HUD's "added" lines and the over-encumbered line are written out, not
  read from their game settings.
- The item card's "Light Armor" and "Heavy Armor" are not read from the
  skills.
- A leveled list with no entry at or below the level gives its lowest
  entries; `LVLG` is not read.
- An item in an owned cell is the cell owner's even outdoors; followers' and
  spouses' things are not told apart.
- A faction owner that keeps no bounty gives the crime to a witness's crime
  faction, not the location's.
- `PlaceAtMe` places one reference standing for a stack of items.
- `RemoveAllItems` ignores ownership and quest items; the left hand's
  `GetEquippedWeapon` is always None.
- The container menu's categories: the container's side as one category
  named after it.

## Tests

```sh
cargo test -p sky-runtime --test items
cargo test -p sky-world items
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --release --test items_real -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-ui --release --test item_menus -- --ignored --nocapture
```

The real-data tests roll the Embershard Mine boss chest (the same in one game,
different in another), steal in the Bannered Mare with Hulda watching (a
bounty with `CrimeFactionWhiterun`), and run Hulda's rent-a-room fragment,
whose `RemoveItem` takes 10 gold.
