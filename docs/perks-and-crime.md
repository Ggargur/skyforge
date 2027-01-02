# Perks, stealth and crime

Perks change the numbers of [Combat](combat.md) and [Magic](magic.md).
Detection decides who notices the player. Crime keeps the bounty and sends
the guards.

Sources: UESP (Perks and the skill pages, Sneak, Crime, the `PERK` and `FACT`
record formats), the Creation Kit wiki (perk entry points, the detection
category, `IsGuard`), the xEdit record definitions, the Papyrus `.psc` files
and the game settings in the load order. What the public sources leave open
is marked `TODO(unverified)` in the code and listed at the end of this page.

## In the viewer

| Key or flag | Action |
|---|---|
| Left Ctrl (on foot) | Start or stop sneaking |
| `--perk <EDID>` | Give the player a perk at the start (repeatable), e.g. `--perk Backstab` |
| `--bounty <FACTION:GOLD>` | Start with a bounty, e.g. `--bounty CrimeFactionWhiterun:40` |
| `--act <FRAME>:sneak` | Press the sneak key at a frame |
| `--act <FRAME>:behind` | Put the player `--meet-distance` behind the nearest armed actor |

Perks are taken in the skills menu ([Progression](progression.md)). There
is no stealth eye yet. The log says `stealth: hidden`
or `stealth: detected` while the player sneaks, and `crime:` lines for
bounties, arrests and jail. A sneak attack shows "Sneak attack for 6.0X
damage" on the HUD.

## Perks

`sky-records` decodes `PERK`. `sky-runtime` keeps each perk as its effects
(`sky_runtime::perks`):

- **Ability.** The actor has the spell while it has the perk.
- **Quest stage.** The stage is set when the player gets the perk.
- **Entry point.** The game asks for a value at a fixed place, and every perk
  effect on that entry point whose conditions hold changes it, lowest
  priority first.

An actor has the perks of its `NPC_` record and those that scripts gave it
(`Actor.AddPerk`, `RemovePerk`, `HasPerk`).

Crafting asks these entry points ([Crafting](crafting.md)):

| # | Entry point | Perks |
|---|---|---|
| 49 | Mod Soul Gem Recharge | Soul Squeezer |
| 66 | Mod Alchemy Effectiveness | Alchemist, Physician, Benefactor, Poisoner |
| 72 | Mod Initial Ingredient Effects Learned | Experimenter |
| 73 | Purify Alchemy Ingredients | Purity |
| 76 | Mod Tempering Health | The smithing material perks |
| 77 | Mod Enchantment Power | Enchanter, Fire/Frost/Storm Enchanter, Insightful, Corpus |
| 79 | Mod Soul Gem Enchanting | |
| 80 | Mod Applied Enchantments Allowed | Extra Effect |
| 89 | Mod Potions Created | |

The conditions on them see the crafting context:
- `EPAlchemyGetMakingPoison` and `EPAlchemyEffectHasKeyword` for alchemy;
- `EPTemperingItemIsEnchanted` and `EPTemperingItemHasKeyword` for improving.

Fortify Smithing, Alchemy and Enchanting work through the skill-boost perks'
conditions on the `...Mod` and `...PowerMod` actor values.

Entry points applied:

| Entry point | Where |
|---|---|
| Mod Attack Damage, Mod Power Attack Damage | A melee blow or a shot |
| Mod Incoming Damage | The blow on the one hit |
| Mod Armor Rating | Each armor piece worn |
| Mod Percent Blocked | A blocked blow |
| Mod Bashing Damage | A bash |
| Mod Power Attack Stamina | The cost of a power attack |
| Apply Combat Hit Spell | A spell the weapon's hit adds (bleeding, paralysis) |
| Apply Bashing Spell | A spell a bash adds (Disarming Bash's disarm) |
| Set Boolean Graph Variable | The player's graphs (Block Runner, Quick Shot) |
| Calculate My Critical Hit Chance, Calculate My Critical Hit Damage | A weapon's blow or arrow ([Combat](combat.md#critical-hits)) |
| Mod Target Damage Resistance | The share of the blow the target's armor takes (the mace perks) |
| Mod Spell Cost, Mod Spell Magnitude, Mod Spell Duration | A cast and its effects |
| Mod Incoming Spell Magnitude, Mod Incoming Spell Duration | An effect on the one hit |
| Mod Sneak Attack Mult | A sneak attack |
| Mod Detection Light, Mod Detection Movement, Mod Player Sneak Skill | Detection |
| Mod Buy Prices, Mod Sell Prices | Barter prices, Fortify Barter included ([Items](items.md#barter)) |
| Mod Lockpick Sweet Spot, Mod Lockpicking Crime Chance, Mod Lockpicking Key Reward Chance, Set Lockpick Starting Arc, Make Lockpicks Unbreakable | Lockpicking ([Items](items.md#lockpicking)) |
| Mod Pickpocket Chance, Can Pickpocket Equipped Item, Should Apply Placed Item | Pickpocketing ([Items](items.md#pickpocketing)) |

An effect's conditions sit in tabs. Tab 0 runs on the perk's owner. What
tabs 1 and 2 run on depends on the entry point (Creation Kit wiki; the tab
counts are in the records):

| Entry point | Tab 1 | Tab 2 |
|---|---|---|
| Mod Attack Damage, Mod Power Attack Damage, Mod Bashing Damage, Mod Sneak Attack Mult, Apply Combat Hit Spell | Weapon | Target |
| Mod Incoming Damage | Attacker | Attacker's weapon |
| Mod Spell Magnitude, Mod Spell Duration | Spell | Target |
| Mod Spell Cost, Mod Incoming Spell Magnitude and Duration | Spell | |
| Mod Power Attack Stamina | Weapon | |
| Mod Armor Rating | Armor piece | |
| Mod Buy Prices, Mod Sell Prices | Vendor | |

On tab 0 the conditions' target is the entry point's other actor: the target
of an attack, the attacker of a hit taken, or the vendor of a trade (the
vanilla Allure checks the vendor's sex on tab 1 and the player's on tab 0). `HasKeyword` on a spell checks
the keywords of its effects, so Elemental Protection sees fire, frost and
shock spells.

Conditions of an effect are evaluated strictly: when a condition cannot be
evaluated, the effect does nothing.

A magic effect may lend a perk (`MGEF` `DATA`, "Perk to Apply"): the actor
has it while the effect is on it, and it is not saved with the actor's own.
The standing stones work so: the Steed's makes worn armor weigh nothing (to
movement and to carrying, UESP "Skyrim:The Steed Stone"), the Lover's raises
skill experience from use by 15% (UESP "Skyrim:The Lover Stone"), the
Warrior's, Mage's and Thief's by 20% for their own skills (UESP "Skyrim:The
Guardian Stones"). Abilities such a perk would give are not given.

Vanilla NPCs have perks too. Bandits have `crNerfDamage05`, which halves
their weapon damage, and guards have `CWGuardExtraDamageToPlayer`, which adds
a quarter against the player.

### Choices on an activation

The "Activate" entry point with "Add Activate Choice" (12 perks of the
masters: the blood of "Discerning the Transmundane", feeding, eating
bodies, briar hearts) is `crates/runtime/src/activate_choices.rs`, whose
module docs cite the sources. The player's activation asks for the choices
whose conditions hold, script variables among them: "Run Immediately" ones
run at once; a lone choice that replaces the default gives the prompt its
label; several are asked in a message box (`take_choice_box`, answered by
`answer_message`). The box is not saved: a load closes it.

A choice that runs at once from a perk that asks `HasBeenEaten` (the
werewolf's feeding) marks the body as eaten. Cannibalism and vampire feeding
mark none, and `GetVampireFeed` answers 0 (#516).

## Detection and sneaking

Every running actor senses the player on its own timer
(`sky_game::combat::detection`). It detects the player when this sum is
above zero:

- `fSneakBaseValue` (−15);
- the detector's perception less the player's Sneak, times
  `fSneakSkillMult`. The player's Sneak counts only while it sneaks, and as
  `fPlayerDetectionSneakBase + fPlayerDetectionSneakMult × skill` (10 and
  0.4 in Skyrim.esm: 50 at skill 100), before the perks. TODO(unverified):
  the CK wiki's Settings category names the two and no page says how they are
  used; the sum is read from their names, and the order with the perks is
  this build's (the Stealth perks add 20 to 40 points after it);
- **seen**, with a line of sight inside the view cone: the light on the
  player, more when it moves or runs, less outdoors;
- **heard**, when the player moves: `fSneakEquippedWeightBase` (12) plus
  `fSneakEquippedWeightMult` (0.5) times the weight of the armor it wears,
  more when it runs, less without a line of sight, sneaking or not.

Both fade with distance up to `fSneakMaxDistance`. A player who does not
sneak is detected whenever it is seen.

The terms, and the defaults of the settings the masters do not set, are those
of the CK wiki's [Detection](https://ck.uesp.net/wiki/Category:Detection) and
Settings categories and of
[UESP, Sneak](https://en.uesp.net/wiki/Skyrim:Sneak). Their sum also has the
detector's skill a second time, fading with distance; that term is not done
(#493).

The line of sight is a ray against the collision world from the actor's eyes
to the player's. At most 8 rays are cast a frame; an actor that got none
senses a frame later. An archer also needs a clear line to its target before
it shoots (#127).

The light on the player is a stand-in: daylight by the hour outdoors, a fixed
level indoors, more with the torch out.

An actor that fights a sneaking player and has not sensed it for 30 seconds
gives up.

**What the player sees.** Sneaking, the HUD shows an eye in the
crosshair's place (`hudmenu.swf`'s `StealthMode`, which hides the
crosshair): a flat line while nobody notices (each detector at its rest
level), opening with the stealth meter (the most any actor notices, from
its rest level to detection) to an open eye once detected, with
`sSneakDetected` or `sSneakHidden` flashed under it when that changes
([UESP, Sneak](https://en.uesp.net/wiki/Skyrim:Sneak)). It fades in on
crouching and out on rising. A save keeps no crouch: the player stands
after a load.

Some actors detect, witness and count for sneak attacks and experience
without moving the eye or its word:

- those whose base has "Doesn't affect stealth meter" (`ACBS` 0x40, base
  data: foxes, rabbits, deer; CK wiki "Actor");
- those a script set so with `Actor.SetNotShowOnStealthMeter`, while not
  hostile to the player (neither fighting it nor attacking it on sight;
  CK wiki "SetNotShowOnStealthMeter - Actor"). The save keeps the setting;
- the player's teammates (UESP "Skyrim:Sneak", "Followers") and summoned
  creatures.

Unverified: that the original's meter rises evenly from the rest level and
spreads evenly over the eye's 100 frames; what the frames past 100 are
for; that no word shows on crouching itself; that a cell's reset undoes the script's setting; that
every teammate is left out, and the summoned with them.

**Sneak attacks.** A hit by the sneaking player on an actor that has not
detected it is multiplied: 3 for a one-handed weapon, 2 for a two-handed
weapon, a bow or fists. Perks multiply that again: Backstab makes it 6,
Deadly Aim 3 for bows, Assassin's Blade 15 for daggers.

## Crime

A faction with crime data (`FACT`) keeps a bounty on the player
(`sky_runtime::crime`). An actor's crime faction is in its `NPC_` record.

- **Assault.** The player hits an actor that is no enemy of its own: one
  that neither fights the player already nor attacks it on sight (a bandit
  is an enemy whether or not it has noticed the player yet). Once a victim.
  Paying a faction's bounty, or serving it, forgets what the player did to
  its actors.
- **Murder.** The player kills one that was no enemy of its own, once a
  victim. A victim the player attacked first stays its victim however it
  dies by the player's hand: a later blow, an arrow, a spell, or a damage
  effect that runs out its health after the last blow (the mark is saved, so
  also after a load). So does one that joins the fight against the player to
  help such a victim (who also counts as the victim of a crime for
  `GetIsVictim`). One that has since come to attack the player on sight is
  no murder, nor is one that dies where the player no longer is. A kill in
  one blow, with what its enchantment and poison add, is the murder alone,
  without the assault (UESP "Skyrim:Crime").
- **Trespass.** The player came through a locked door into an interior that
  someone else owns and that is not a public area, and someone of a crime
  faction has detected it there for 10 seconds. Walking into a house through
  its open door is no trespass. A door the player picked counts as locked
  for the next entry only, and not once its lock changes again (its owner's
  `Lock(false)`, say). Trespass is not saved: after a load it starts again
  only through a locked door. `Cell.SetPublic` stands in for the record's
  public area flag (saved; a cell reset leaves it, TODO(unverified)), and a
  player inside a cell made public stops trespassing.
- **Lockpicking.** A witness sees the player pick a lock someone else owns
  (5 gold).
- **Pickpocketing.** A pickpocket roll fails: the victim catches the
  player (25 gold).

**Animals.** A creature (its race lacks `ActorTypeNPC`) is a victim only
when it is somebody's: it has a crime faction, or its placed reference has an
owner (`XOWN`) other than the player and the player's factions. Hunting a
deer or a wolf is nothing at all, and nobody remarks on it. Whiterun's cows
and hens carry an owning faction and no crime faction: the crime goes to the
owner faction when it tracks crime, else to the crime faction of a witness, as
a theft does (UESP "Skyrim:Crime" counts domestic animals in murder).

Not done: a kill or blow by a follower or a summon is not charged to the
player, and a guard killed while the player resists arrest is no murder
unless it joined to help a victim.

A crime counts when a witness has detected the player. The one hit by a
blow that is not a sneak attack knows who hit it and is a witness itself. An
assault nobody saw is reported later, once someone has the player detected
(for example the victim, after it turns to fight). A sneak attack that kills
unseen costs nothing. The gold of each
crime is the faction's own or the game settings' (40 for assault, 1000 for
murder, 5 for trespass). When the last witness of a crime dies, its gold
comes off the bounty. A bounty that is paid, or that a script brings to zero,
forgets its crimes and their witnesses.

The HUD announces both with the game settings' words and the crime faction's
name: "5 bounty added to Whiterun" (`sAddCrimeGold`) and "Last witness
killed. 5 bounty removed from Whiterun" (`sWitnessKilled`,
`sRemoveCrimeGold`). The order of the parts is unverified.

**Guards.** A guard that detects a player with a bounty in its crime faction
runs up and starts the arrest dialogue. This is the vanilla dialogue of
`DialogueCrimeGuards`: its scripts pay the fine, send the player to jail or
have it resist.

- **Pay.** The gold leaves the player and the bounty is cleared. The stolen
  goods go to the faction's stolen goods container, unless the script passes
  `abRemoveStolenItems = false`. The player is not moved outside the jail
  (`abGoToJail`, not done).
- **Jail.** The bounty is put aside and the player goes to jail. The
  faction's jail marker (`JAIL`) is the prison marker outside; like a load
  door, it is linked (`XTEL`) to the prison marker in the jail cell, and the
  player travels through that link. A Whiterun arrest ends in the
  Dragonsreach dungeon. A marker without a link, or a script that asks for no
  real jail (`abRealJail = false`), serves the sentence at once (see below).
- **Resist.** The faction's guards attack the player on sight until the
  bounty is settled.

An arrest whose dialogue has not started after 5 seconds is given up, as is
one whose guard dies or is disabled, or whose player dies. A load ends it.
The guard asks again later.

### Jail time

Sources: UESP "Skyrim:Crime" (the sentence, the evidence chest, the loss of
skill progress), the Creation Kit wiki's game settings
(`iCrimeDaysInPrisonMod` 100 and `iCrimeMaxNumberofDaysinJail` 7, which the
masters do not set, so the engine's values stand).

- **The sentence.** The bounty over 100, rounded up, from one day to seven:
  280 gold is 3 days, 700 or more is the week. A load order that sets the two
  settings changes it.
- **Things.** The stolen goods go to the faction's stolen goods container
  (`STOL`). When the guards' script asks for it (`abRemoveInventory`, true
  by default), everything else but the gold goes to the evidence chest
  (`PLCN`). A faction without the container takes nothing (Winterhold has
  none).
- **The jail outfit.** A faction with a jail outfit (`JOUT`, an `OTFT`)
  dresses the player in it once it has taken its things: the outfit's armors
  (its leveled items rolled at the player's level) are given and worn. They
  are taken off, and away, when the sentence ends; the things that were worn
  are worn again (armor and clothes, and what each hand held), whether the
  sentence was slept away or served at once. An escape leaves the clothes
  on, as the gear stays in the chest. A faction with no chest (nothing is
  taken) gives no clothes.
- **Serving.** The first interior the player arrives in is its cell. Lying on
  a bed there serves the sentence: the days pass on the game clock, what is in
  the evidence chest comes back, the progress towards the next level is lost
  in some skills (levels already gained stay: 3 skills for a day, all 18 after
  seven), and the player is put at the faction's jail marker, outside. The
  stolen goods stay where they are.
- **GetDaysInJail.** The condition gives the days of the sentence being
  served, and 0 out of jail, again once it is served or escaped (CK wiki
  "GetDaysInJail").
- **Escaping.** Out of the cell for a second by any other way (a picked door,
  a script) is an escape: the bounty is owed again with the escape gold (100,
  `iCrimeGoldEscape`) on top, announced as "100 bounty added to Whiterun". Its
  things stay in the chest.
- **A jail that goes nowhere.** A marker whose link leads outdoors (a modded
  jail) or to a door that is gone has no cell the player could be found in,
  so it could neither serve nor escape: the sentence is served at once, as at
  a marker without a link.
- **Saves.** The sentence (the bounty put aside, the days, the cell, the
  marker, the chest and what is in it for the player, what of it was worn
  and what each hand held, the jail clothes given) is saved at the
  end of `CRIM`; a save without it serves none and wears nothing again. A load also drops a release or a
  door the game was about to go through that were decided before it. A load
  in the cell goes on serving it; one outside the cell has escaped.

Not verified against a public source: that the sentence rounds up and is at
least a day, how many skills lose their progress and which (the share of the
longest sentence, a pick seeded by the day), that all but the gold goes to the
evidence chest, that the escape gold is added when the cell is left, and
that a jail not linked into a cell is served at once. Also not verified: that
the jail clothes are taken off at the release (and stay on in an escape), and
that they are given only when the guards took the rest.
Not done: the guards opening the cell door (the release is by the marker).

## Scripts and conditions

Natives: the actor's `AddPerk`, `RemovePerk`, `HasPerk`, `IsSneaking`,
`IsDetectedBy`, `IsGuard`, `GetCrimeFaction`, `SetCrimeFaction`,
`IsTrespassing`, `SendAssaultAlarm`, `SendTrespassAlarm` and
`SetPlayerResistingArrest`; the faction's `GetCrimeGold`,
`GetCrimeGoldViolent`, `GetCrimeGoldNonViolent`, `ModCrimeGold`,
`SetCrimeGold`, `SetCrimeGoldViolent`, `CanPayCrimeGold`,
`PlayerPayCrimeGold`, `SendPlayerToJail`, `SendAssaultAlarm` and the
`GetInfamy` functions, and the cell's `SetPublic`. `IsArrested` and `IsArrestingTarget` return false.
`SendPlayerToJail` takes its two arguments.

Conditions: `HasPerk`, `IsSneaking`, `IsBlocking`, `GetDetected`, `IsGuard`
(#120), `GetCrimeGold` and its violent and non-violent forms, `IsTrespassing`,
`GetAlarmed`, `CanPayCrimeGold`, `GetIsCrimeFaction`, and the item checks
that perks use (`IsWeaponSkillType`, `HasKeyword` on the weapon,
`WornHasKeyword`, `WornApparelHasKeywordCount` (the armor, clothing and
jewelry worn with the keyword, as the Thieves Guild and Dark Brotherhood full
sets count them), `EPMagic_SpellHasKeyword`, `EPMagic_SpellHasSkill`).

The `<CrimeGold>` tag in a topic's text is replaced by the bounty.

## Saves

An actor's perks are saved with it, as the changes against the perks of its
`NPC_` record: the perks added and the record's perks removed. The record's
perks are read again on load, so a save made before perks were read from the
records keeps them. Section `CRIM` holds the bounty
with each faction, the crimes with their witnesses, the factions whose arrest
the player resists, the actors it assaulted, the sentence being served and
the cells `SetPublic` changed.
See [Saves](saves.md).

## Checked against real data

With the vanilla masters:

| What | Value |
|---|---|
| Armsman (rank 1, rank 2) | One-handed damage × 1.2, × 1.4 |
| Overdraw (rank 1) | Bow damage × 1.2 |
| Juggernaut (rank 1) | Heavy armor rating × 1.2, light armor unchanged |
| Shield Wall (rank 1) | Blocked share × 1.1 |
| Novice Destruction | Flames costs half |
| Backstab, Deadly Aim, Assassin's Blade | Sneak attacks × 6, × 3, × 15 |
| Stealth (rank 1) | Sneak skill 15 counts as 36 (16, and 20 of the perk) |
| Sneak attack on the Embershard bandit, iron dagger, Backstab and Armsman | 4 × 1.1 × 1.2 × 6 = 31.68, less armor |
| A punch on a Falkreath guard | Assault, 40 bounty with `CrimeFactionFalkreath` |
| The guard's arrest line | "You have committed crimes against Skyrim and her people. What say you in your defense?" |
| Paying through the dialogue | 40 gold gone, bounty 0, the guard stands down |
| Resisting through the dialogue | The guard attacks |
| Fighting Stance | A one-handed power attack with an iron sword costs 43.5 stamina, not 58 |
| Elemental Protection, blocking with an iron shield | Firebolt 25 → 12.5, Ice Spike 12.5 → 6.25, Lightning Bolt 25 → 12.5 |
| `WhiterunBanneredMare` | A public area: never a trespass |
| `WhiterunCarlottaValentiasHouse` | Private; its door is not locked, so walking in is no trespass |
| `WhiterunHouseBattleBorn` | Private behind a locked door: a trespass through it |

Cost: a perk value with conditions takes about 0.8 µs. Perks, crime factions
and cell owners are read once and kept. No game setting is read in a frame.

## Tests

```sh
cargo test -p sky-runtime --test it perks::
cargo test -p sky-game --test it stealth::
cargo test -p sky-game --test it ownership::
cargo test -p sky-game --test it ownership_real:: -- --ignored --nocapture
cargo test -p sky-runtime --test it perks_real:: -- --ignored --nocapture
cargo test -p sky-game --test it combat_real:: -- --ignored --nocapture
```

The first two run in a synthetic world. The others need `SKYRIM_DATA`.

## Not done

- The stealth eye's degrees as the original tells them apart (a target may be
  near, searching, found): the meter is one number.
- The guards opening the cell door; the barred cell inside the jail interior
  is not told apart from the rest of the jail.
- Actors searching for a player they lost, and NPCs that sneak.
- Reactions of actors that are not guards (fleeing, calling the guards).
- Killmoves and dual wielding.

Not verified against a public source:

- the light on the player;
- that a player who does not sneak is detected whenever it is seen, and
  within 150 units whichever way the detector faces;
- that the victim of a blow detects its attacker, and that an assault nobody
  saw is reported once someone detects the player (not kept in saves);
- that membership of `IsGuardFaction` makes a guard;
- that one who joins a fight to help the player's victim counts as attacked
  first by the player;
- that the arrest starts with the `PFGT` topic, and that `GetAlarmed` holds
  only for the arresting guard;
- that a guard the player struck asks for the arrest instead of fighting on
  until the player yields;
- when a trespass is reported, and that only a locked door makes one (not an
  off-limits cell, shop hours or being told to leave);
- that `HasKeyword` on a spell checks all its effects, not only the one being
  applied;
- how long an arrest waits for its dialogue (5 s);
- the speed of sneaking (0.8 of a walk);
- perk ranks, and which float of the "actor value mult" functions names the
  actor value.
