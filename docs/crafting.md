# Crafting

This page covers smithing (making items at the forge, the tanning rack and the
smelter, and improving them at the grindstone and the workbench), alchemy, and
enchanting. Recharging weapons and trapping souls are covered here too.

The rules and their numbers live in the runtime (`sky-runtime`: `crafting`,
`smithing`, `alchemy`, `enchanting`), and are saved in the `CRFT` section. The
game side (`sky-game::crafting`) does four things:

- names what the player made;
- reads made and improved gear when equipping and fighting;
- finds the workbenches;
- tells the player what happened.

At a bench the game opens the vanilla crafting menu (`sky-game::crafting_menu`
fills it, `sky-ui::crafting_menu` plays it; see [UI](ui.md#crafting-menu)).

Sources:

- UESP: "Skyrim:Smithing", "Skyrim:Alchemy", "Skyrim:Alchemy Effects",
  "Skyrim:Enchanting", "Skyrim:Soul Gems" and "Skyrim:Souls".
- UESP mod file formats: `COBJ`, `INGR`, `SLGM`, `ENCH`, `FURN` and `WEAP`.
- The Creation Kit wiki: perk entry points, and `Actor.TrapSoul`.
- The game settings and perk records in the load order.
- For the menu, the game's `craftingmenu.swf`, its compiled ActionScript
  included ([Sources of the menus](ui.md#sources-of-the-menus)).

Where the public sources leave something open, the code marks it
`TODO(unverified)`. Those points are listed at the end of this page.

## In the viewer

| Flag | Action |
|---|---|
| `--give <EDID[:N]>` | Also gives ingredients (`INGR`), soul gems (`SLGM`) and potions (`ALCH`), e.g. `--give Wheat:2` |
| `--craft-smoke` | After `--give`: improve each weapon and armor carried once, and mix the ingredients carried into a potion |
| E on an ingredient in the inventory | Eat it: its first effect, and the effects it shows are learned |

The inventory lists an improved item with its quality ("Iron Sword (Fine)"),
including its damage or armor bonus and the higher value. A made potion is
named after its main effect ("Potion of Fortify Health"). A soul gem that holds
a trapped soul shows the soul ("Grand Soul Gem (Petty)").

Activating a forge, tanning rack, smelter, grindstone, workbench, alchemy lab
or arcane enchanter opens the crafting menu. `--craft <ref>` (a placed bench's
form id in hex) uses one once the scripts and menus are up, after `--give`:

```sh
skyforge-viewer --data <Data> --worldspace WhiterunWorld --at 4 -3 \
  --give IngotIron:4 --give LeatherStrips:2 --craft C430A
skyforge-viewer --data <Data> --cell WhiterunArcadiasCauldron \
  --give Wheat:2 --give MountainFlower01Blue:2 --craft C6E45
```

(`C430A` is the forge outside Warmaiden's, `C6E45` the alchemy lab of
Arcadia's Cauldron.)

The arcane enchanter of Dragonsreach is `C6E44`. With `--ui-key-at` the
strength slider can be reached in one run: disenchant the sword of embers
(right, E, Enter on the box), pick the sword, the fire enchantment and the gem
(left, down, right, E for each), then R:

```sh
skyforge-viewer --data <Data> --cell WhiterunDragonsreach --craft C6E44 \
  --give EnchIronSwordFire01 --give IronSword --give SoulGemGrandFilled \
  --ui-key-at 120:right --ui-key-at 145:e --ui-key-at 170:enter \
  --ui-key-at 195:left --ui-key-at 220:down --ui-key-at 245:right --ui-key-at 270:e \
  --ui-key-at 295:left --ui-key-at 320:down --ui-key-at 345:right --ui-key-at 370:e \
  --ui-key-at 395:left --ui-key-at 420:down --ui-key-at 445:right --ui-key-at 470:e \
  --ui-key-at 495:r --screenshot-at 530 --screenshot slider.png
```

(`--ui-key-at 545:e` then keeps the slider and opens the name box. Typed
text cannot be scripted.)

## The menu

What each bench lists, in the menu's categories:

- **Forge, tanning rack, smelter**: the recipes of the bench's keywords
  whose conditions pass, under their material (IRON, STEEL, LEATHER and so
  on, from the made item's material keyword; the rest under MISC). A
  recipe the player lacks parts for is greyed. The card shows the item
  made, and the line under it the parts and how many the player has.
  E makes it.
- **Grindstone, workbench**: the player's weapons (or armor) the bench
  improves. The card shows the item at the quality it would reach, and the
  line the temper recipe's parts. E improves it; when it cannot be, the HUD
  says why (`sLackRequiredToImprove`, `sLackRequiredSkillToImprove`,
  `sLackRequiredPerkToImproveMagical`).
- **Alchemy lab**: the ingredients carried, under each effect the player
  knows of them (the first category, `sIngredients`, holds all). The card
  shows the effects known, the rest as unknown. E picks up to three, and
  the card shows the potion they make; R mixes it.
- **Arcane enchanter**: four categories, `sDisenchant`, `sItem`,
  `sEnchantment` and `sSoulGem`. E on an item to disenchant destroys it
  and teaches its enchantment; E on an item, a known enchantment (up to
  two with Extra Effect) and a filled gem picks them, and the card shows
  the item they make. R enchants it: a weapon first shows the strength
  slider, then both kinds ask for the item's name (see below).

### Enchanting at the table

E on an item to disenchant asks first (`sConfirmDisenchant`, in the message
box: Yes destroys it and teaches its enchantment). Leaving the menu with picks
made asks too (`sQuitEnchanting` at the enchanter, `sQuitAlchemy` at the lab);
Yes closes it, and what was picked is dropped (nothing was spent).

R with an item, an enchantment and a soul gem picked:

1. A **weapon** shows the movie's slider on the item card. It runs over the
   magnitude of the strongest effect, from 1 to what the skill, perks and soul
   allow (`EnchantPlan::slider`; the other effects scale with it). The card
   follows it: the effects' text at that magnitude, and **Charges**, how many
   hits the gem holds. The gem's charge is fixed by its soul (250 to 3000);
   a hit costs `3 × cost × (magnitude × duration / 10)^1.1 × (1 − √(skill /
   200))` (UESP, "Skyrim:Enchanting Effects"), so a weaker effect costs less per
   hit and the gem pays more of them. Left and right move the slider, E (or
   Enter) keeps the value, Tab or Escape leaves it. Apparel has no slider: its
   strength comes from the soul and the skill.
2. The **name box** opens on the card, with the base item's name selected, so
   typing replaces it. Enter makes the item with that name, Tab or Escape goes
   back to the picks. The name is cleaned (no control characters, no spaces
   at the ends, 32 characters at most: UESP "Skyrim:Enchanting"). Left as the base's own name it is saved
   as empty, so it stays the base's. The name is saved with the made item
   (`CRFT`).

A gem too small to pay one hit at the magnitude chosen says so
(`sSoulGemTooSmall`) when R is pressed; the craft button shows once the three
are picked.

The titles, descriptions and button labels are the game settings
(`sCraft`, `sSmithingMenuDescription`, `sCreate`, `sImprovement`, `sCraft`
and so on); the skill meter on the bar is the bench's skill.

## Records

- `COBJ`: a constructible object. It holds the components (`CNTO`), the
  conditions (`CTDA`, such as `HasPerk SteelSmithing`), the item made
  (`CNAM`) and its count (`NAM1`), and the workbench keyword (`BNAM`).
- `INGR`: an ingredient, with its four effects.
- `SLGM`: a soul gem. It holds the soul it contains (`SOUL`), its capacity
  (`SLCP`) and a linked form (`NAM0`).
- `FURN` `WBDT`: the bench type. 1 is a forge, tanning rack, smelter or cooking
  pot; 2 a grindstone; 3 and 4 an enchanter; 5 and 6 an alchemy lab; 7 a
  workbench.
- `WEAP` `CNAM` and `ARMO` `TNAM`: the template an enchanted variant is made
  from.

A bench offers the recipes whose `BNAM` is one of its keywords.

## Smithing

**Making.** The bench lists a recipe when its conditions pass and the player
carries at least one of its components. It can make the item when the player
carries all of them. Making takes the components and gives `NAM1` of the item.

Experience is `3 × value^0.65 + 25`, where value is the value of everything
made. An iron sword gives 49.3.

**Improving** at the grindstone (weapons) or the workbench (armor) uses the
recipe that names the item in `CNAM`. An enchanted vanilla variant uses its
template's recipe, so the Iron Sword of Embers improves as an Iron Sword. The
quality level the player reaches is:

```text
effective = (skill − 13.29) × Mod Tempering Health + 13.29
quality   = floor((effective + 38) × 3 / 103)
```

- "Mod Tempering Health" (entry point 76) starts at 1.
- The material perks double it, through `HasKeyword WeapMaterialSteel` and
  the like on the item.
- Fortify Smithing multiplies it by `1 + SmithingMod / 100`.
- An item only improves to a higher level than it has.
- An enchanted item needs Arcane Blacksmith.

An improved item gains `(3.6 × quality − 1.6) × f` damage or armor rating. `f`
is 1 for body armor and 0.5 for everything else. Weapons round the bonus to the
nearest whole number; armor rounds it up. The item is worth `1 + quality / 6`
times as much. Its name takes `sHealthDataPrefixWeap1..6` or
`sHealthDataPrefixArmo1..6`: Fine, Superior, Exquisite, Flawless, Epic and
Legendary. Every level past 6 is Legendary.

Experience is `3.8 × √(Δvalue × Δquality)`.

An improved item keeps its form. Its quality is kept per holder and form, with
one entry per improved item, best first:

- The items not improved leave a stack first: when taken, sold, dropped or
  moved to a container.
- After those, the worst improved ones leave, and their quality goes with them.
- Each copy keeps its quality and the used charge of its enchantment
  together, wherever it goes: given, sold, dropped and picked up, taken by the
  guards and given back.
- What is equipped is the best copy at that moment, and it stays that copy
  while equipped, even when a better one arrives. The menus show the copy worn
  or in the right hand, else the best. With the same weapon in both hands, each
  hand has its own copy.
- An inventory emptied by a vendor's restock or a cell reset forgets the
  qualities and used charges of what it held.
- TODO(unverified): the original lists the copies apart and the player picks
  one. The port shows one row per form.

## Alchemy

**Effects known.** Eating an ingredient applies its first effect and teaches
the effects it shows. That is one effect, or more with Experimenter ("Mod
Initial Ingredient Effects Learned", entry point 72). The HUD says
`sDiscoveredIngredientEffectEating` ("Fortify Health discovered from Wheat").
Mixing teaches every effect the ingredients share.

**Mixing** two or three ingredients makes one result for each effect at least
two of them share:

- Each shared effect keeps its strongest version, by cost.
- The costliest effect names the result. A hostile one makes a poison
  (`sCreatedPoisonNamePrefix`), anything else a potion
  (`sCreatedPotionNamePrefix`).
- Purity (entry point 73) drops the effects of the other kind.
- Magnitude and duration are scaled when the effect's "Power Affects" flags
  say so, then rounded. The scale is:

  ```text
  power = fAlchemyIngredientInitMult × (1 + (fAlchemySkillFactor − 1) × skill / 100)
          × Mod Alchemy Effectiveness
  ```

  `fAlchemyIngredientInitMult` is 4 and `fAlchemySkillFactor` is 1.5.

- "Mod Alchemy Effectiveness" (entry point 66) covers the Alchemist,
  Physician, Benefactor and Poisoner perks, and the Fortify Alchemy skill
  boost. It is asked about each effect, and whether the result is a poison.
- "Mod Potions Created" (entry point 89) gives more than one.

Experience is the value of the result. Each result is a new form under the
made-forms plugin. It weighs 0.5, and potions, the menus and barter take it
like any other potion.

## Enchanting

**Disenchanting** destroys the item and teaches its enchantment, or the
enchantment's base (`ENCH` "base enchantment"). It refuses an item that is
not enchanted, one whose enchantment is already known, and one with
`MagicDisallowEnchanting`. Experience is
`fDisenchantSkillUse` (0.0025) × the item's value.

**Enchanting** puts known enchantments on an unenchanted weapon or apparel,
using a filled soul gem:

- An item takes one enchantment, or more with Extra Effect ("Mod Applied
  Enchantments Allowed", entry point 80).
- A weapon takes a weapon enchantment.
- Apparel takes the enchantments whose worn restriction list matches the
  item's keywords.

Each effect's magnitude:

```text
skill mult = 1 + s × (s − 0.14) / 3.4,  s = skill / 100
apparel    = floor(base × soul mult × skill mult × Mod Enchantment Power)
weapon max = floor(base × skill mult × Mod Enchantment Power)
```

- The soul multiplier is 1/12, 1/6, 1/3, 2/3 or 1, from petty to grand.
- A weapon's power share (0 to 1) picks its magnitude up to the maximum.
- "Mod Enchantment Power" (entry point 77) covers the Enchanter perk and the
  Fortify Enchanting skill boost.

A weapon holds its soul's charge: 250, 500, 1000, 2000 or 3000, through "Mod
Soul Gem Enchanting" (entry point 79). Each hit costs:

```text
Σ 3 × (cost × share)^1.1 × (1 − √(min(skill, 199) / 200))
```

The gem is used up. A reusable one (`ReusableSoulGem`, Azura's Star) gives
back its empty form. The new item is a made form named by the player (or its
base's name), and is worth the base's value plus the effects' costs.
Experience is 1 per item.

**Recharging** gives a weapon its soul's charge through "Mod Soul Gem
Recharge" (entry point 49: Soul Squeezer). Of several copies of a weapon
the most used one is filled (TODO(unverified): the original fills the one
chosen). Experience is
`fSkillUsageRechargeMult` (0.0002) × the charge given.

**Worn apparel** with a constant-effect enchantment puts that enchantment on
the wearer while worn. Equipping and unequipping keep this in step, and a load
restores it. Each worn item counts: two with one enchantment give its effects
at the sum of their magnitudes (UESP "Skyrim:Magic Items").

**Soul trap.** Vanilla Soul Trap is a script effect, `magicSoulTrapFXScript`.
When the effect ends on a target that died under it, the script calls
`Caster.TrapSoul(Victim)`. `TrapSoul` is native here, and an effect with the
Soul Trap archetype does the same on death. A weapon's soul-trapping
effect goes on just before a blow that takes the last of the health, so the
killing blow fills the gem (UESP "Skyrim:Soul Trap (effect)").

The soul's size depends on level:

| Level | Soul |
|---|---|
| Below `iLesserSoulActorLevel` (4) | Petty |
| Below 16 | Lesser |
| Below 28 | Common |
| Below 38 | Greater |
| 38 and above | Grand |

People (`ActorTypeNPC`) have grand black souls, which only black soul gems
hold.

The soul goes to the smallest empty gem of the caster's that holds it, and the
HUD says `sSoulCaptured`. Vanilla empty gems do not name a filled form, since
the game keeps the soul on the inventory entry. So the soul is kept on the
gem's stack, by holder and form, in the same list of copies as improvements:

- The soul moves with the gem and is saved.
- A gem's best soul is the one used.
- Empty gems leave the stack first.
- A gem filled in the load order (`SoulGemPettyFilled`) holds its record's
  soul.

## Made items as records

An enchanted item is a form of its own, which no plugin has. Wherever its
record is asked for, `Runtime::base_item` gives the weapon or armor it was
made from: the player's body and view model (`Gear::as_drawn`), a dropped
one's model and crosshair prompt (with the name the player gave it), its
keywords, form type, equipped item type and biped slots, weapon-skill perks,
impacts, the menu's armor rating, and the change-weapon key. `IsEquipped`,
`GetEquipped` and `UnequipItem` of the base count it too (Unverified).

`GetItemCount`, `RemoveItem`, `EquipItem` and `GetEquippedWeapon`, the form
in the inventory events and form-list filters still see the made form.
A brewed potion has no record to draw: dropped, it lies there as another
potion ([items.md](items.md)).

## Experience

Experience goes through each skill's `AVSK` record (use multiplier,
improvement multiplier and offset), as Speech does for barter. Without the
record, the defaults are:

| Skill | Use mult | Improve mult | Improve offset |
|---|---|---|---|
| Smithing | 1 | 0.25 | 300 |
| Alchemy | 0.75 | 1.6 | 65 |
| Enchanting | 900 | 1 | 170 |

## Saves

Section `CRFT` (version 1) holds:

- the effects known of each ingredient;
- the enchantments known;
- the potions, enchantments and items made, each with its effects;
- the copies of each stack that are not plain: quality (or trapped soul) and
  used charge, by place (the hands hold the first places). A save from before
  lists levels only, with the used charge in `MAGI`;
- the enchantments applied by worn apparel.

A save without the section loads knowing nothing. If a plugin is gone, what it
named is dropped: a made form loses its effects or base, and goes if nothing
is left.

## Checked against real data

- The forge has 241 recipes. The Iron Sword's needs 2 iron ingots and a
  leather strip, and the Steel Sword's needs Steel Smithing.
- Smithing 15 makes an iron sword Fine. At smithing 30, Steel Smithing takes
  a steel sword from Fine to Superior.
- The Iron Sword of Embers improves at the grindstone only with Arcane
  Blacksmith.
- The settings read as `fAlchemyIngredientInitMult` 4,
  `fAlchemySkillFactor` 1.5, and soul levels 4, 16, 28 and 38.
- Blue Mountain Flower and Wheat share two effects. They make a Potion of
  Fortify Health worth 70 at Alchemy 15.
- Disenchanting the Iron Sword of Embers teaches its fire enchantment. On an
  iron sword with a grand soul, that gives a charge of 3000.
- Casting the Soul Trap spell on a person and killing them runs
  `magicSoulTrapFXScript`. The grand black soul lands in the black soul gem,
  not the grand one, and then enchants.
- The game settings read: quality names, soul names, prefixes and
  notifications. Every bench type is present in the load order.

## Unverified

- A recipe of which nothing is carried is not listed.
- The game keeps each improved item apart in the inventory. Here a stack
  shows its best.
- A creature's soul goes to a black gem (told by its record flag 0x20000)
  only when no other fits.
- What the enchantment adds to an enchanted item's value.
- That the original has an enchanted item as the same object as its base, so
  that `IsEquipped` and `GetEquipped` of the base count it.
- In the enchanting flow: the name box's default (the base item's name),
  the slider's range (the strongest effect's
  magnitude, from 1), the card's charge meter (`usedCharge`: the share of the
  gem's charge one hit costs), and that the craft button shows with a gem too
  small for the enchantment. The movie's `ConfirmMessage` frame has no one to
  answer to, so the confirmations are message boxes.
- In the crafting menu: the forge's category names and order (the
  materials, then MISC), and the grindstone's E label (`sImprovement`,
  "Improvement").

## Not done (#173)

- In the crafting menu: the 3D preview (`ShowItem3D`), the notifications
  `sEnchantMustChooseItems` and `sIngredientFail` (the craft button is hidden
  when they would apply), and the smithing and constructible confirmations
  (`sSmithingConfirm`, `sConstructibleMenuConfirm`).
- The furniture's animation at a bench: the menu opens at once.
- Recharging from the inventory menu.
- An NPC's improved gear (only the player's is read).
- Barter does not yet value improved items more.

## Tests

```sh
cargo test -p sky-runtime --test it crafting::
cargo test -p sky-save crafting
cargo test -p sky-game crafting
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it crafting_real:: -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it crafting_real:: -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it crafting_menu_real:: -- --ignored --nocapture
SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-ui --test it crafting_menu:: -- --ignored --nocapture
```
