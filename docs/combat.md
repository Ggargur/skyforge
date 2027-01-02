# Combat

Combat so far: actor values, weapons and armor, melee, blocking with weapon
or shield, bashes, bows and crossbows, dual wielding, the player's gear and
death, difficulty, a brain shaped by each NPC's combat style, killmoves and
ragdolls. Spells, enchantments and staves are in [Magic](magic.md).
Perks, detection, sneak attacks and crime are in
[Perks, stealth and crime](perks-and-crime.md).

Sources: UESP (Combat, Armor, Block, Archery, Difficulty, Health, Stamina,
Magicka, Classes, Leveling), the xEdit record definitions, the Papyrus `.psc`
files and the game settings in the load order (`GMST`).

## In the viewer

| Key | Action |
|---|---|
| Left button | Attack the actor in front; held for `fInitialPowerAttackDelay`, a power attack. With a bow: hold to draw, let go to shoot |
| Right button | Block (shield, two-handed weapon, or nothing in the left hand); with a weapon in the left hand, swing it; beside a spell or staff in the right hand, punch with the empty left. The left button while blocking is a bash |
| Both buttons | With a weapon in each hand: swing both, or held, the dual power attack |
| R | Draw the weapons or put them away |
| F3 | Change to the next weapon carried, then bare hands |
| F4 | Put the next spell known in the right hand. See [Magic](magic.md) |
| F6, F7, F8 | The viewer's own: a power attack, a dual swing, a dual power attack |
| Left Ctrl | Start or stop sneaking. See [Perks, stealth and crime](perks-and-crime.md) |
| E on a body | Take back the arrows stuck in it |

`sky_game::buttons` chooses what a button sends by what the hands hold; the
fight (`sky_game::combat`) decides what that does. The buttons are let go when
a menu opens or the window loses the focus (a swing not thrown yet is
dropped), and forgotten when a save loads.

TODO(unverified): the left hand's own power attack with a weapon in each hand
or in the left only is not done; with a torch in the left hand the left button
blocks and the right one then bashes ([Items](items.md#torches)); a button held
when a menu opens ends a draw by shooting it.

There is no inventory menu yet. `--give EDID[:N]`, `--equip EDID` and
`--equip-left EDID` put gear on the player at the start, and `--difficulty`
sets the difficulty. See
[Getting started](getting-started.md#fights).

## The player's turn

The viewer runs the fight in two steps each frame: the AI's tick
(`LiveAi::update`), then the player's turn
(`sky_game::combat::player_turn::player_turn`). The turn takes the frame's
keys (`Act`) and a `CombatFrame` (the player's `PlayerTurn` state, the AI
driver, the runtime, the world, the collision, where the player is and
looks), and returns a `PlayerTurnOutcome`. It touches no scene, sound or
body: the viewer shows what comes back.

What the turn does, in this order:

1. Takes a shout's push on the player, the lights of the spells in flight
   and in the player's hands, and whether it is paralysed (no act then).
2. Takes the blows that landed since the last frame: it works out the
   corpse push of each killing blow and logs those on or by the player
   (a stream's small blows by the ten points).
3. Steps the player's death: dead for `fPlayerDeathReloadTime`, then the
   reload is asked for once. A dead or paralysed player does no act.
4. Does the acts, in order, each rewritten by what the player holds: with a
   bow the attack key draws, with a weapon in the left hand the block key swings
   it, with a spell in the hand (or a staff) the attack key casts.
5. Reports the sneaking state and runs the law: trespass, alarms, arrests
   and the jail.

The outcome says: the blows since the last turn (`landed`, the player's own
among them), each with where attacker and target stood; the corpse
pushes; the lights; the smoke-run camera moves (`Meet`, `Behind`, `Face`);
the acts that are the viewer's own (`Torch`, `Walk`, `Forward`, `Sprint`,
`Stop`, `Jump`, `View`), in order; the bounty notices; the guard whose
arrest dialogue is to start (`talk`); the teleport into jail (`jail`); and
`reload_after_death`. Its diagnostics (hits, casts, crimes) the turn prints
itself, where they happen.

The viewer applies the outcome in this order: sprays, sounds and blood of
`landed` and the corpse pushes, the sprays flying, the
viewer's acts, the camera moves. A guard's `talk` is read by the dialogue
the next frame. `tests/it/player_turn.rs` runs the turn headlessly (no game data,
no scene): the death sequence, a witnessed assault with its notice, a guard's
arrest request, the bow tap.

## Base stats

`sky-world` works out an actor's base stats from its `NPC_`, `RACE` and `CLAS`
records, following the template flags.

- **Auto-calculated NPCs** get attributes from the class weights (10 points a
  level, plus 5 health a level) and skills of `15 + race boost + level share`.
- **The others** take the values in their `DNAM`.

An NPC fights with the best melee weapon in its inventory, and carries the
best bow or crossbow with the best ammunition that fits it, out of the very
roll its inventory is filled by (each entry's count, "Calculate for each item
in count"). Worn armor carries
its rating, type and biped slots; a shield is the armor on slot 39.

The player starts at 100 health, magicka and stamina, at level 1. Hits,
blocks, bashes, the armor that takes a blow and sneak attacks give skill
experience, and the level goes up from there ([Progression](progression.md)).

## Actor values

Actor values live in `sky-runtime` as plain data per actor: base, permanent,
temporary and damage. They are created on first use and saved with the game.

- **Natives:** `GetActorValue`, `GetBaseActorValue`, `SetActorValue`,
  `ModActorValue`, `ForceActorValue`, `RestoreActorValue`, `DamageActorValue`,
  `GetActorValuePercentage`, `IsBleedingOut`, `IsInCombat`, `GetCombatState`,
  `GetCombatTarget`, `StartCombat`, `StopCombat`.
- **Regeneration** uses the UESP rates and their in-combat multipliers.
- **Health at 0** goes through the `Kill` path. Essential actors bleed out,
  and so do protected ones unless the player killed them (see
  [Bleedout](#bleedout)).
- **Events:** hits send `OnHit`; combat changes send `OnCombatStateChanged`.

Game settings are read once from the `GMST` records.

## The player's gear

The runtime keeps an inventory per holder: item counts and the set of
equipped forms. It is saved with the game (see [Saves](saves.md)). What an
item is, and what equipping it takes off, comes from the records:

- a weapon replaces the weapon in hand; one held in both hands (two-handed,
  bow, crossbow) also takes off the shield and the left hand's weapon;
- a one-handed weapon equipped in the left hand takes the shield's place
  (and a weapon held in both hands); anything else cannot go there. The
  same weapon goes in both hands only when two are carried;
- a shield takes off a weapon held in both hands and the left hand's
  weapon;
- armor takes off whatever covers one of its biped slots;
- ammunition replaces the ammunition equipped.

A bow or crossbow the player equips (menu, favourites, a script, the start
options) takes the weakest ammunition carried that fits it (least damage, then
lowest FormID), unless some that fits is already on: what was chosen stays
(UESP, "Skyrim:Archery"). So it does when the last of a kind is shot, dropped,
stored or sold (the source says it of the bound bow's arrows, UESP
"Skyrim:Conjuration Spells"; bound weapons are not ported), and at the draw
with none on, for arrows picked up with the bow in hand
(TODO(unverified): no source says when the original does that). Ammunition
taken off by hand stays off until the draw. NPCs keep their own choice.

The gear the player fights with is worked out from the equipped forms, again
after every load. Which hand holds what is saved too.

## Dual wielding

With a one-handed weapon in each hand an actor attacks with the right, the
left or both. Each attack is the event the race's attack data (`ATKD`/`ATKE`)
names: `attackStart`, `attackStartLeftHand`, `attackStartDualWield` and the
power attacks `attackPowerStartInPlace`,
`attackPowerStartInPlaceLeftHand` and `attackPowerStartDualWield`. The `ATKD`
gives the damage multiplier (2 for a power attack, 1.5 for each weapon of the
dual power attack), the stamina multiplier and the attack type keyword that
`IsAttackType` tests. Dual Savagery asks for the dual power attack's.
The dual power attack is three blows, two by the left hand and one by the
right (UESP "Skyrim:Combat"; "Skyrim:Weapons" counts the damage so), each a
power attack's stamina at the `ATKD` multiplier. Its clips raise a `HitFrame`
after `weaponLeftSwing`, `weaponSwing` and `weaponSwing`, 0.35 and 0.45 s
apart, and the original raises the same events (seen in a recording of it).
TODO(unverified): that the third is the left hand's. A dual attack's speed is
the left weapon's. The plain dual attack's clip has one `HitFrame` and hits
once with each hand, and the fists' dual power attack is not done.
A swing sets the graph's `weaponSpeedMult` and `leftWeaponSpeedMult` from
the actor values that Dual Flurry raises.

An NPC holds a second weapon when its combat style allows dual wielding (the
`CSTY` `DATA` flag): the best other one-handed weapon it carries, or a second
copy of the first. It swings the right, the left or both (40/40/20, not
documented), and a power attack is the dual power attack.
`GetEquippedItemType` and `GetEquippedWeapon` read the left hand as well.

## Damage

| Quantity | Formula |
|---|---|
| Weapon damage | `base × S`, ×2 for a power attack |
| Bow damage | `(bow + arrow) × S`, × the draw (`S` over Archery) |
| `S`, the skill | `min + (max − min) × skill/100`: the player `1 + skill/200` (`fDamagePCSkillMin`/`Max`, 1.0/1.5), everybody else, followers and summons too, `1 + skill/50` (`fDamageSkillMin`/`Max`, 1.0/3.0) |
| NPC armor rating | `ceil(rating × (1 + 1.5 × skill/100))` a piece |
| Player armor rating | `ceil(rating × (1 + 0.4 × skill/100))` a piece |
| Armor reduction | 0.12% per point of rating plus 3% per piece, capped at 80%; `DamageResist` (armor spells, the Lord Stone) adds to the rating (UESP "Skyrim:Armor") |
| Weapon block | `30 + 0.2 × base damage of the weapon that strikes × (1 + Block × 2/100)` percent: the blocking weapon does not count, and a blow with no weapon leaves 30 (UESP "Skyrim:Block", with tests on its talk page) |
| Shield block | `45 + 0.2 × shield rating × (1 + Block × 2/100)` percent |
| Block against a power attack | × 0.66 |
| Block cap | 70% |
| Bash damage | `base × (min + Block/100 × (max − min))`; base is half the shield's rating, or the weapon's damage |
| Power attack stamina | `40 + 2 × weapon weight` |
| Bash stamina | 35; a power bash (`PowerBashPerk`, the attack key held while blocking) 55 and three times the damage (UESP "Skyrim:Block") |
| Sprint stamina | `7 × (1 + 0.02 × worn weight)` a second (CK wiki "Category:Settings"; UESP "Skyrim:Stamina") |
| Blocked blow stamina | a quarter of the incoming damage (`fStaminaBlockDmgMult`, plus `fStaminaBlockBase`, 0) |
| Difficulty | damage the player deals ×2, 1.5, 1, 0.75, 0.5, 0.25 and takes ×0.5, 0.75, 1, 1.5, 2, 3 from Novice to Legendary |

The numbers are the game settings (`fArmorRatingMax`, `fArmorRatingPCMax`,
`fBlockWeaponBase`, `fShieldBaseFactor`, `fBlockMax`, `fStaminaBashBase`, `fDiffMultHPByPC*`, `fDiffMultHPToPC*`, ...);
a load order that changes them changes the result. The bash range is 5% to
25% for NPCs and 10% to 25% for the player.

Block raises a shield block as it does a weapon block (UESP "Skyrim:Block").
How much is open: the data has 0.02 a point (`fBlockSkillMult`) and a cap of
70% (`fBlockMax`), which are used here; that page has 0.015 and 85% (#127).

## Critical hits

A weapon's blow or arrow may be critical (`sky_game::combat::critical`) when
the player deals it. Others never are, though the masters give many of them the
perks: UESP "Skyrim:Riekling" says only the player can. Bashes, spells and
fists are not.

| | Rule |
|---|---|
| Chance, % | the `CritChance` actor value, through the perks' "Calculate My Critical Hit Chance" (Bladesman, Deep Wounds, Critical Shot: 10, 15, 20; Valdr's Lucky Dagger: 25), times the weapon's `CRDT` "% Mult". Each of these is a "Set Value" in the masters. The tree perks ask for a sword, a greatsword or a bow and the dagger's perk for the dagger itself, which is none of those, so no two of them meet on one weapon. No perk, no chance (CK wiki "Perk Entry Point", "Weapons"). 95 weapons of the masters have a "% Mult" of 0 and never crit, the iron sword among them |
| Damage | the weapon's `CRDT` damage, through "Calculate My Critical Hit Damage" (x1.25, x1.5): an iron sword 3, a daedric war axe 7. Skill, tempering, power and sneak attacks add nothing to it (UESP "Skyrim:Damage") |
| Armor | none taken off it (CK wiki "Weapons"; UESP's page says otherwise since its revision 3709830 of 2026-12-31) |
| Effect | the `CRDT` spell on the target, with "On Death" only on a kill. No weapon of the masters has one |

They are said on the HUD: `sCriticalStrike` ("Critical Strike on")
and the target's name. No record of the masters names a sound or blood for a
critical hit, and none is added.

TODO(unverified): when the original says the message; that block and
difficulty scale the extra damage.

## Stamina

A power attack, a bash, a blocked blow and a sprint spend it; one point is
enough to do any of them, and they take what there is. What an action lacked
comes back as a pause, the time it would take to regenerate and 5 s at most
(`fStaminaRegenDelayMax`); stamina restored by an amount ends the pause (UESP
"Skyrim:Stamina"). That page speaks of the player: that everybody else pauses
alike is TODO(unverified). So are the 0.5 s an emptied bar waits at least
(`fDamagedStaminaRegenDelay`, read from its name), which damage the block's
cost is taken from (here the attack's, after perks and the sneak multiplier,
before armor and block) and that a block still holds with no stamina left.
Against them, case 1 of the same page: an action that costs exactly what is
left starts no pause there, and one waits 0.5 s here. Not used, and its role
not known: `fOutOfBreathStaminaRegenDelay` (3.0, CK wiki "Category:Settings").
A creature without a point of stamina swings no power attack, unless it has no
other attack.
A blocked spell costs nothing. Somebody fighting the player puts its health,
stamina and magicka on their combat rates.

The player sprints forward only (UESP "Skyrim:Transport"), not sneaking,
swimming or over-encumbered, and needs a point to start. Worn weight is the
armor and the weapons equipped, after the perks on each armor piece's weight
(Conditioning, Unhindered, the Steed Stone's). Once out of stamina the
sprint ends and the key is pressed anew (TODO(unverified)). A sprint that
gets nowhere (held against a wall) costs nothing (TODO(unverified)). Nobody else
sprints here, and the player rides no horse of its own.

A raised guard slows the run (UESP "Skyrim:Block") to the graph's blocking
movement (`NPC_Blocking_MT`, 81 units a second) and lets no sprint start; one
raised in a sprint ends it. With the key still held, the sprint starts when
the guard comes down. The perk Shield Charge is about sprinting with a shield
raised (its description; UESP "Skyrim:Block"), so with it and a shield up the
player sprints. TODO(unverified): the rule without the perk and what a guard
does to a sprint under way. No source settles either: on "Skyrim talk:Block"
(Archive 1) a player with the perk found that a two-handed weapon's guard lets
no sprint start, and that a guard can be raised in one. The perk Block Runner,
and Shield Charge's knocking down of what is run into, are not looked at here.

With the game's records 100 stamina lasts 14.3 s in the starting clothes,
7.5 s in iron (weight 46) and 5.5 s in daedric (81).

## Speed: worn weight and `SpeedMult`

Weapons and gear equipped slow a walk, a run and a sprint by 3/23 % a unit
of weight, 15 % at 115 and above (UESP "Skyrim:Transport"), after the armor
weight perks. `SpeedMult` scales the same speeds: a percentage, its base the
`NPC_`'s `ACBS` speed multiplier (xEdit), lowered by the frost and poison
slows. The two multiply (`sky_game::combat::attacks::move_mult`).

The page speaks of the player: that everybody else is slowed alike is
TODO(unverified), as are the multiplying and that swimming slows too. Every
weapon the gear holds counts, a bow an actor carries with its sword drawn too
(TODO(unverified)). The graph is asked for the slowed speed, so a human's
walk and run clips follow it. A creature whose clips have their own speed
keeps the pace within a quarter of the slowed gait, and may slide when slowed
further (frost). The game changes the player's speed only when its carried
weight does (CK wiki "Actor Value"), and an NPC's only then or when it draws or
sheathes a weapon (UESP "Skyrim:Slow", as a bug); here both change at once. Flight, fast
travel's time and the turn rates are not scaled.

## Swings

A swing lasts as long as its clip does, for the player as for the NPCs. It
lands on the behavior graph's `HitFrame`, on the target within the weapon's
reach × `fCombatDistance` and inside a cone in front **at that moment**
(a creature's: inside its attack's arc, below; a
left-hand swing by the left weapon's reach; both hands together by the right's,
TODO(unverified)), and
ends on `attackStop`; a graph that raises neither is timed out. A block only
counts against what comes from the front. A bash staggers, reaches
`fCombatBashReach` (141 units), is not blocked and lands on its clip's
`HitFrame` (or 0.3 s in), at a speed the weapon's does not change.

An NPC's swing follows the player's rules (#305):

- An attack or bash its graph has the event for and does not take is no swing:
  no hit, and its stamina is given back. After two such in a row the next ones
  run on time-outs until the graph takes one again.
- One no graph plays (a creature whose graph has none of its race's attacks,
  or one refused as above) is timed out: it hits after 1.5 s and ends after
  3.0 s at the weapon's speed. Without a graph: 0.4 s and 1.0 s.
  TODO(unverified): all these times.
- The graph picks the stance a stagger or a shout ends in by `bAttached` (the
  weapon in the hand) and `currentDefaultState` (10 weapon, 11 magic; NPCs
  are only ever told 10, their hand types not covering spells and torches,
  #329). The
  equip clears `bAttached` and the engine sets it, so a drawn actor's graph is
  told both until it puts the weapon away. Without it the graph went back to
  the unarmed standing state, which takes no `attackStart`. TODO(unverified):
  when the engine sets them.
- An equip the graph does not take (getting up from a ragdoll) is asked
  again, and its time starts once the actor is up.
- Someone on furniture, or getting off it, is asked for no equip (nor a
  creature for its combat stance) until up: the human graph takes
  `WeapEquip` from a chair's state and then never takes the exit event
  (seen in the game's graph). It only faces the foe, which makes the AI
  leave the marker.
- People who fight or flee leave by the quick exit the idle tree picks under
  `IsExitingInteractionQuick` (chairs, beds; a wall or a counter has none).
  TODO(unverified): that the original calls a fight a hurry, and whether
  creatures leave their furniture so too (ours keep the plain exit). The
  human graph is up before the chair's quick clip is over, so the actor goes
  the rest of the clip's way in a quarter second (TODO(unverified): the
  time), free to draw meanwhile, not left inside the chair. The tree picks the bed's
  quick exit for coffins and altars too, but their states do not take it:
  those leave by the plain one.
- A stagger takes a graph out of its chair: outside a fight the actor lets
  the seat go and looks for one again some seconds later.
  TODO(unverified): what the original does then.
- One found while still sitting down finishes first: the bar counter's
  enter states take no exit event (seen in the game's graph).
- An exit that will not end (its event taken by nothing, or cut off by a
  stagger) ends once the graph stands or has its weapon or hands up, 0.5 s
  after it was asked for: the graph is not started over. TODO(unverified):
  the time, and what the original does with such an exit.
- A fight that ends with the weapon out puts it away at once when the
  actor's seat or bed is waiting, and it walks back only once the clip that
  puts it away is over (other actors keep it out for a while). One that is
  still coming out comes out first. TODO(unverified): that the original does so.
- A shout broken off (its foe gone) ends with `shoutStop`: a graph left
  inhaling takes no attack. One that goes gets its exhale, and the graphs end
  it themselves ([Magic](magic.md#shouts) has the events of each graph). One
  stopped or gone before the graph updated on its `shoutStart` waits for
  that update.

A creature picks its attack among those of its race that its graph takes
from the state it is in: a race lists the attacks of every weapon (a draugr's
greatsword swings among them), and the graph hears only its own.

#### Where an attack goes

An attack's `ATKD` has an attack angle and a strike angle. The CK wiki
["Race"](https://ck.uesp.net/wiki/Race) gives both: the first is the
direction of the attack (180 behind), the second how far to either side of
it the attack hits. Positive is to the right (the vanilla `AttackRight1`s
have +90). A creature:

- picks only among the attacks whose arc covers its foe, and swings as soon
  as one does (the giant's back attack at a foe behind it, a bear's side
  swipe at one beside it), instead of waiting until the foe is ahead. Off
  its front it takes a normal attack to start a swing: the giant's stomp, a
  power attack that hits all round, would otherwise go off each time its foe
  stood off its side. A rolled power attack that does not cover the foe
  gives way to a normal one (TODO(unverified): both);
- hits the foe within that arc, in place of the cone in front;
- swings an attack aside or behind (the Rotating Attack flag, or an angle of
  at least the strike angle) without turning to the foe, judged from where
  it faced as the swing began, and takes the turn of the clips' root motion.
  The same page says the Rotating Attack flag "indicates the attack rotates
  the actor's character controller".
  A mirrored clip (flag 0x4 of the clip generator) turns and steps the
  other way.

TODO(unverified): that the original holds the heading during such a swing;
that the giant's back attack, which lacks the flag, turns the giant (chosen
because its clip turns the pose back as the root turns). Block, bash and
killmove still wait for the foe to be ahead. A mirrored clip's pose is not
mirrored yet (#525).

The push of an NPC's attack or bash (its clips' root motion) ends where the
attacker's capsule would meet its foe's: the character controller would
otherwise slide round the foe and leave the attacker behind it (a giant's
power attack moves 327 units). TODO(unverified): what stops a lunge in the
original.

#### The player staggered

A power attack, a bash, a stagger effect or `KnockAreaEffect`, a shout's push,
a trap that staggers and an explosion that knocks down stagger the player too
(`sky_game::combat::stagger`): its own graphs, in first person and third, get
`staggerStart` (with `staggerMagnitude` when an effect says how strong) and end
it on `staggerStop`, about 1.25 s later with the vanilla graph. The equip
cleared `bAttached` and `currentDefaultState`, so both are told again with the
stagger: without them the graph takes no attack afterwards. Meanwhile its
swing, draw, block, casts and shout end, and it can neither fight, sprint nor
jump; it still walks (UESP "Skyrim:Combat", "Staggering", which wants that
verified). On furniture, on a ride or swimming it is not staggered, as that
would take its graph out of the pose for good (TODO(unverified)). A load ends a stagger: it is not saved.
The console's `stagger` does it by hand.

TODO(unverified): the player follows the others' rule, so a power attack
staggers through a block, and armor's weight counts for nothing. UESP
"Skyrim:Block" says blocking reduces staggering, with no rule given.

#### After a stagger

The human graphs go back to the readied weapon by themselves. The draugr,
skeleton, falmer, Dwarven sphere and centurion, troll and spriggan graphs
end a stagger in their unarmed state, which takes no attack, and offer a
way back by event (#315):

- The draugr, skeleton and falmer stagger states take `weapForceEquip` into
  the equip state, inside an initiate window that the data gives as the
  stagger clip's `initWinBegin` to `staggerStop`. It is sent on
  `initWinBegin`.
- The sphere and centurion take `weapForceEquip`, and the troll and spriggan
  `weapEquip`, from the unarmed state itself. It is sent once the graph has
  raised `staggerStop`, only if the state takes no attack.

An attack here is any of the race's, or, with a bow or crossbow in hand, the
start of a shot (`bowAttackStart`, `crossbowAttackStart`): an archer's graph
takes none of the race's attacks then.

The fighter stays staggered until its graph ends the stagger (at most 4 s),
then waits for the weapon to be out before it swings (at most 6 s; a
two-handed draw takes about 4 s). TODO(unverified): when the original engine
sends these events, and both limits.

### The player's swing

`sky_game::combat::swing` holds it.

- With the weapons away, an attack key only draws them.
- A power attack's stamina, a bash's, and the killmove are settled as the
  swing starts.
- A press while it lasts does not restart it. The vanilla graph
  (`1hm_behavior.hkx`, `1HM_AttackBehavior`) gives its combo transitions a
  trigger interval, `weaponSwing`..`AttackWinEnd`, and an initiate interval,
  `AttackWinStart`..`AttackWinEnd` (the `...Left` events after a backhand or a
  left hand's swing): an attack pressed in the first is heard and starts in the
  second. So does the next swing here; a press before `weaponSwing` or after
  the window is ignored. The dual attacks are heard from any swing and start in
  the window. Power attacks and bashes hear no next swing. Our graph runtime
  does not run transition intervals: the game applies the rule.
- The third-person graph's events count, in first person too: one swing is one
  hit whatever the camera.
- The clips play at the weapon's speed: `weaponSpeedMult` and
  `leftWeaponSpeedMult` are the `WEAP` speed times the actor value, for NPCs
  too. A greatsword, battleaxe or warhammer's is also times
  `fWeaponTwoHandedAnimationSpeedMult` (1.5, CK wiki "Category:Settings"), so
  that hit to hit takes 34/45 s over the speed (13/15 s with one hand; UESP
  "Skyrim:Two-handed" and "Skyrim:One-handed"). TODO(unverified): that bows and
  crossbows are not sped up by it.
- Raising the block or shouting takes the graph out of the attack, so the
  swing ends there, hit or not; a shout ends a bash too.
- The fists' graph states hear no `attackPowerStartInPlace`: their power attack
  is `attackPowerStartForwardH2HRightHand`.
- The empty hand beside a spell or a staff punches (UESP "Skyrim:Unarmed
  Combat"), with `UnarmedDamage`: the right one by `AttackStartH2HRight`
  (power: the event above), the left by `AttackStartH2HLeft`. The left
  fist has no power attack: the graph's magic states hear none. Not done:
  a staff in the left hand beside an empty right.
- An attack the graph does not take (still drawing, say) is no swing, and its
  stamina is given back.
- Ended early, nothing is left to hit: the weapons put away or changed,
  stagger (a shout's push, a stagger effect), paralysis, death, a ragdoll, a
  killmove, a seat taken, a door, a load. A swing is not saved: a save made in
  the middle of one loads with the stamina paid and no hit to come.
- On the move, a normal swing's legs are the data's own (issue #602): a
  blend by `Direction` and `SpeedDamped` of standing, walking and running
  attack clips, entered with no transition. The graph's modifiers move
  `SpeedDamped` only in a few states (`1hm_behavior.hkx`'s attack states,
  `MLh_1HM_Idle` and `1HM_Readied_1stP_State`, and a damper in the casting
  state of `magicbehavior.hkx` and of `magicmountedbehavior.hkx`). An
  attack's gain of 0.1 is the data's; that it is the part of the way taken
  each sixtieth of a second is our reading (TODO(unverified), as in
  [actors](actors.md)). So a sword's first swing on a run begins on the
  standing clip and a later one at the speed the last left.
  TODO(unverified): whether the original's engine also
  writes it. `1HM_AttackRight_BSCyclicBlendTransitionGenerator` and its like
  name `CyclicFreeze` and `CyclicCrossBlend` events and a 0.2 s transition
  that no behavior node raises; here the generator only hands on
  `Direction`, so keys changed in mid-swing change the legs at once.
  TODO(unverified): who raises them. `swing_legs_real` measures the feet.

TODO(unverified): which graph the engine listens to in first person (its
`attackStop` comes some 0.2 s after the body's), that a dual attack whose clip
raises several `HitFrame`s hits once with each hand, that nothing chains out
of a power attack, and which unarmed power attack the engine picks.

TODO(unverified): the graph refuses an attack in the air, and a jump during
the wind-up leaves the attack before its hit, so no attack from a jump lands
here; what the engine does with one is not known.

### Attacks out of a sprint

The races' `ATKD` have sprint attacks, and the idles that send them ask
`IsSprinting` and a perk: `CriticalCharge` for a one-handed weapon,
`GreatCriticalCharge` for a two-handed one. Without the perk the swing is
the usual one. The plain one costs nothing; a power one pays as any power
attack, and its attack type is the forward one, which the two perks' damage
asks for with `IsSprinting`. The human graph hears a sprint's power attack
from the plain sprint attack's state alone, so the plain event opens it
(TODO(unverified): that the original gets there so). `IsSprinting` holds for
the player's sprint that gets somewhere, and for the blows of an attack made
out of one. NPCs do not sprint-attack.

`ShieldCharge` adds a bash out of a sprint behind a raised shield
(`BlockBashSprint`); its knocking down is its ability's cloak, whose
conditions ask `IsSprinting` and `IsBlocking`.

A perk's "Set Boolean Graph Variable" sets that variable of the player's
graphs while the player has the perk: Block Runner's `bPerkShieldCharge`
(the guard then walks at `NPC_Blocking_ShieldCharge_MT`), Quick Shot's
`bPerkQuickdraw`.

### Disarm

The Disarm effect (archetype 9: the shout up to its word's level, the
Disarming Bash at a power bash, half the time by its effect's condition)
takes the drawn weapon (`session/disarm.rs`): it falls into the world, a
dual-wielding player's other one goes back to the inventory, a bound or quest one
stays (UESP "Skyrim:Disarm"; TODO(unverified): the quest one). An NPC takes
its next weapon or fights with its fists (its graph puts the old stance away
and draws again when the hand's type changes), and picks the fallen one up if it
still stands beside it after `fCombatAcquireWeaponDisarmedTime`; it does not
walk back for it.

## Bows

- **Draw.** The arrow is nocked after 0.4 s and the bow is fully drawn after a
  further `1.66 s / bow speed`. Let go earlier, the shot is weaker and slower.
  Before the arrow is nocked there is no shot. A crossbow has to be loaded
  for as long and always shoots at full power. A draw that shoots nothing
  (let go too soon) tells the graph `attackStop`, as a graph left untold stays
  drawn. So does a spell that ends by itself (a stream out of magicka, a ward
  broken, an NPC's cast): its release event is sent.
- **Ammunition.** Bows shoot arrows and crossbows shoot bolts (`AMMO`). The
  player uses one up per shot; NPCs do not (UESP).
- **Flight.** The arrow flies as its `PROJ` record says: its speed at full
  draw (3600 units a second for the vanilla arrows) and its gravity factor
  (0.35), up to its range. It hits the first living actor or the first solid
  thing on its way.
- **After the hit.** An arrow that hits the world stays stuck there and the
  activate key takes it back; the 15 latest at most (UESP "Skyrim:Archery").
  One that hits an actor goes to that actor's inventory
  `iArrowInventoryChance` percent of the time (33) and can be taken back
  from the body. Going to another space or loading drops the arrows and
  missiles in the air or stuck.

## The brain

1. **Who fights.** Aggressive actors fight the nearest enemy, by
   relationship or else faction ([Who fights whom](ai.md#who-fights-whom)).
   The player counts once the actor has detected it: by sight, light, sound
   and Sneak skill, not by distance alone (see
   [Detection](perks-and-crime.md#detection-and-sneaking)). Anyone who is hit
   fights back, [friendly fire](ai.md#who-fights-whom) aside. Allies assist,
   but against the player only when the player struck the friend, or the
   friend or the helper attacks the player on sight (TODO(unverified)): a
   script's fight draws nobody else in. A guard arrests a player with a
   bounty.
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

Within 512 units of a foe that the world does not hide, a fighter keeps its
face to it while it closes in and moves about it (circles, falls back,
flanks, sidesteps, stalks): it walks its way sideways and backwards, at its
movement type's side and back speeds (CK wiki "Movement Type"), and the
graph picks those clips by `Direction`. A movement type with no side speed
(the wolf's, the bear's, the deer's, the mammoth's) stands facing the foe
where a move would take a step aside, and turns to its way unless it backs
off. Whatever the side speed, the body goes the way its path leads (round a
low wall the foe is seen over, too). A move that gets no further for half a
second is over. Farther off, or round a wall that hides the foe, and while
fleeing, it faces the way it goes. An archer makes none of these moves: it
stands to shoot.
TODO(unverified): the 512 units and the half second.

A fighter runs at its foe and walks the last
`fCombatApproachTargetSlowdownDistance` units (96; CK wiki
["Category:Settings"](https://ck.uesp.net/wiki/Category:Settings)) of its
way before where it stops going on, at 0.9 of its reach. It keeps running while the foe
moves faster than it walks. TODO(unverified): where the distance is measured
from, and the rule for a foe on the move.

## Who comes near

Short of a fight, an actor whose AI data has "Aggro Radius Behavior" minds
the player by three radii, whatever its `Aggression`, unless it regards the
player as a friend or an ally, is a teammate or a summon, is calmed, or runs a
package without the "Aggro Radius Behavior" flag (CK wiki
["AI Data Tab"](https://ck.uesp.net/wiki/AI_Data_Tab) and
["Package Flags"](https://ck.uesp.net/wiki/Package_Flags)). The AI data of the
template counts ("use AI data"). The player has to be detected.

- Within **Warn** it stops, faces the player and plays the warning the idle
  tree picks under `ActionIdleWarn` for its graph, again every few seconds,
  until the player leaves. Humans have no such idle: they stand and face.
- Within **Warn/Attack** it warns, and attacks if the player stays
  `fWarningTimer` (5) seconds.
- Within **Attack** it attacks. One struck while warning fights back.
- A cowardly one (Confidence 0) never attacks this way: within Attack or
  Warn/Attack it runs, until it is 1500 units past the larger of the two. A
  way the navmesh does not lead is left for another, up to 92 degrees off
  straight away.

Nothing of it is saved: after a load it starts over from what the actor
senses. TODO(unverified): that the "few seconds" of the CK wiki are
`fWarningTimer`, that they start over once the player steps out, the 5 seconds
between warnings, how far one that runs goes, the ways it tries, and that a
package without the flag keeps the actor from all of it.

## While fighting

While an actor fights, a combat order (approach, face or flee) replaces its
package procedure. A package flagged "Ignore Combat" (CK wiki "Package
Flags") is the exception: its actor keeps its foe and counts as in combat,
but goes on with the package, neither fighting nor fleeing. Overrides of
the flags inside a procedure tree are not read.

The animations are the behavior graph's own: `blockStart`/`blockStop` and
`bashStart` with a shield in the left hand, `bowAttackStart` and
`attackRelease` for a bow. The bow hangs from the back and is held in the
left hand.

## Combat styles

Each NPC fights by the combat style (`CSTY`, `ZNAM`) of its base, or of its
template under "Use AI Data" ([actors](actors.md#who-governs-what)). While
it runs a package that names a combat style (`CNAM`; CK wiki "Package
(Form)": the style it uses while the package is active), that one stands in:
in its attacks, its spells and, for a dragon, its flight, which starts over
under the new one. The actor's own again afterwards. 142 packages of the
masters name a style. Which weapons it carries in two hands still goes by
its own. The fields are documented (CK wiki "CombatStyle", UESP), but how
the engine uses them is not, so each one scales the brain's own rhythm. The
default style (offensive and defensive 0.5, every melee multiplier 1) fights
exactly as an NPC without one.

| Field | What it changes |
|---|---|
| Offensive | The pause between attacks, by 0.5 / offensive. While an ally fights the same foe, group offensive takes its place (CK wiki "Combat Style": it overrides it) |
| Defensive | The chance to block a swing, by defensive / 0.5 |
| Power attack (staggered, blocking) | The power attack chance against such a foe |
| Attack staggered | A staggered foe cuts the pause short |
| Bash, bash attack, bash power attack | The bash chance, for the swing it answers |
| Circle, fallback | Between attacks it circles its foe or falls back |
| Flank distance (flanking flag) | With an ally on the same foe it comes from the side |
| Stalk time | Seconds it stays out of reach before it first closes in |
| Dueling (flag) | Circles twice as often and never flanks |
| Melee, ranged | The distances it changes weapon at |
| Avoid threat | The chance it sidesteps a drawn bow or a charged spell |

An NPC flees by its `Confidence`; the style has no flee field. Every mapping
here is unverified.

## Killmoves

A killmove is not hard-coded. The attack's action (`ActionRightAttack`,
`ActionRightPowerAttack`, `ActionDualAttack`, ...) is the root of the idle
tree, and its killmove nodes name a paired event (`pa_KillMoveShortB`,
`pa_KillMove1HMDecap`, ...). The fight answers the conditions only it knows:

- `ShouldAttackKill`: the blow would kill, and the victim can die: never an
  essential actor, and a protected one only to the player.
- `IsLastHostileActor`: no other living actor fights the attacker within
  2048 units. The vanilla tree asks it only of the player's victims, so the
  player gets no killmove while other enemies are near.
- `GetRelativeAngle` and `GetTargetHeight`: the two face each other on level
  ground.
- `GetPairedAnimation`, `IsWeaponMagicOut`, `GetAttackState`, `IsStaggered`.

The runtime answers the rest: keywords (an actor has its race's, such as
`ActorTypeNPC`), perks, the `KillMove` and `DecapitationChance` globals,
`GetRandomPercent` and the weapon types. A decapitation needs Savage Strike
or Devastating Blow and a roll under `DecapitationChance` (40), as the tree
asks.

A killmove plays a paired animation: one file (`paired_*.hkx`) animates both
actors. Its tracks are named (the file's annotation tracks): `PairedRoot`,
the victim's root `2_` and its bones (`2_NPC Root [Root]`, ...), then the
attacker's root `NPC` and its bones. The victim stands where `2_` is relative
to `NPC`: 48 to 130 units in front of the attacker in the vanilla files,
facing it for most, facing away for the sneak and backstab ones. Each actor's
graph plays its own side: the renderer binds the clip's tracks to the
skeleton by name, the `2_` tracks for the victim and the others for the
attacker, the roots left out. A side is the graph's: the victim keeps the
`2_` tracks once dead and past the killmove, for as long as its graph plays
the pair, and neither actor is moved by its AI until no clip of the pair
plays (the killer's clip ends up to a second after the death).

The victim is placed once, where the clip's first frame puts it from the
killer. When the killer stands on the landscape (within 8 units of it), the
victim is set on the landscape under its place (looked for within 35 units
of the killer's height): the pair's clips are made for flat ground, and on a
14 degree hill the victim stood some 20 units in the ground or over it
(measured here). Off the land, the navmesh says what is floor: where it has
the victim's place more than 10 units over or under the killer's floor (a
stair, a slope of a house), the victim is set on what lies there, if that is
within 24 units of the navmesh and 70 of the killer's height; the killer
stands within 24 units of its floor too (a stair's navmesh runs 17 units off
its steps in Warmaidens). A place up to 22 units off a navmesh's edge counts
as on it. On a level floor, off the navmesh, on a rock, and
where something fixed lies more than 8 units over the land, it keeps the
height the clip gives. TODO(unverified): what the original does on uneven
ground, and these figures; the offsets are not scaled with the actors, and no source
says whether the original scales them.

Most paired events are global wildcards of the behavior graphs: a plain send
leaves all but one human event and the dragon's untaken, whatever the actor
is doing, so the killer's
graph is made to enter the state (`Animator::play`). No killmove starts that
the killer's graph would not play (the swing goes instead). Of the paired
events the attack trees name, 137 are the human graph's, four the werewolf's,
two the vampire lord's and one the dragon's; draugr and the other creatures
have none of their own (measured on the vanilla plugins and graphs).

The paired clip is found in the attacker's behavior project: the event leads
to a state whose generator holds clip generators naming a `paired` file (the
third-person one before the `_1stperson` one; `..` in the path resolves). Its
clip triggers (in the project's animation data, and on the generator) say
when things happen to the victim. Each side has its own clip generator over
the same file, and the victim's (`PairedNPC_1HMKillMoveDecapSlash` beside the
killer's `Paired_1HMKillMoveDecapSlash`) is the one that sends the `2_`
events, so every clip of the file counts: `2_Decapitate` cuts the head (0.765 s into
`pa_KillMove1HMDecapSlash`) and `2_KillActor` kills it with the attacker's
weapon. Every vanilla human-on-human killmove sends `2_KillActor`; a
creature's side sends it from the creature's own project, so there the
victim dies as the killer's side ends (its last end trigger, below; the
werewolf's comes up to a second before the file is over), or at the clip's end
without one; without a paired clip (`pa_KillMove1HMDecapKnife`, `pa_KillMoveH2HNeckBreak` and
`pa_2HWKillMoveA` have none in the vanilla project) the old guesses stand in:
70 units ahead, facing the attacker, dead after 2.5 s. Each actor plays one
killmove at a time. The player, on either side, cannot swing, bash, block,
draw, loose or cast during one; a draw, block or spell it held when it became
the victim is let go. The player does not walk or turn during one of its own.

The killing blow lands only if the killer is still there at the end: alive,
and for an NPC still running (its cell not unloaded). Otherwise a victim
keeps its life, unless its head is off: a victim whose head is off dies at
the end whatever happens meanwhile: if the killer dies or leaves first, or
the killing blow does not kill (the victim was made essential since), it
dies all the same, and that death throws its corpse as a killing blow does.
A victim that can no longer die when `2_Decapitate` comes (made essential
since the pair began) keeps its head.

Not every pair's state is left by itself (`pa_KillMoveDLC02RipHeartOut`, the
werewolf's, the vampire lord's and the dragon's are not). The killer's clip
ends with triggers that carry its side's prefix, `NPCpairedStop` and
`NPCPairEnd` (the dragon's `2_PairEnd`), and its graph is sent the same names
without it: `PairedStop` and `PairEnd`. The human graph's rip of the heart
ends with the weapon sheathed; a weapon that was out before the pair is drawn
again, unless its owner put it away meanwhile. So are spells and staves (by
`MagicForceEquip`), which the other pairs leave in the weapon's stance.
TODO(unverified): that the original passes the prefixed triggers on in this
way, and draws the weapon or the spell again.

A pair breaks, with no blow, when either side dies, is disabled or leaves,
when the killer is staggered, bleeding out or paralyzed, or when its graph
leaves the clip. Both graphs are then sent `PairedStop`, the way out of the
human, werewolf and vampire lord states, and `PairEnd`, the way out of the
dragon's, and the player is let go; a paired event no update has taken yet is
withdrawn, and a pair already broken at its first step never tells the
victim. A load takes every graph out of its pair the same way. (A stagger of
the victim does not break it. TODO(unverified): what the original does about a
third actor's blow on either side.)

The player can be the victim too, as in the original (UESP, "Skyrim:
Combat"): its body is held where the clip puts it, turned as it says, and it
dies when the clip says. Its side plays on the third-person body and on the
first-person arms (the `2_` tracks of the `_1stperson` file), and as the
killer the player's graphs play the other side. A creature's pair on the
player plays on the creature alone: the human graph has no event for the
werewolf's and the vampire lord's, and another file behind the dragon's
(TODO(unverified): how the original plays the player's side of those).

A decapitation draws the victim beheaded: the race's decapitation armor
(`RACE` `DNAM`, `DecapitatedHead` for the humans) has two addons, the neck's
blood cap on slot 51 ("Decapitate", `DecapitatedNeck_1.nif`) and the severed
head's on slot 50 ("DecapitateHead", `DecapitatedHeadGoreHumanoidMale_1.nif`
and the race variants). Each skinned shape is split by its dismemberment
partitions: those from 130 on (the head 130, the hair 131 and 141, the ears
143, a helmet's 142, the head's cap 150) go with the head, the rest (the neck
230, the body, the neck's cap 51) stay. A head part's shapes without
partitions (the eyes, the mouth) go with the head. The head is cut where it
is when the clip says, keeps that pose, and falls as a body of its own (a
ball, thrown away from the attacker).

A save keeps the head with its corpse: the head's ball is saved as one more
body of the corpse's ragdoll, and when the corpse's ragdoll is made again
after a load, the head is made where it lay and the corpse is drawn beheaded.
The runtime marks the actor beheaded when its head is cut (a flag on the
reference, saved with the corpse: bit 6 of the reference flags in `RUNT`),
so the corpse is drawn headless whenever its cell is shown again, with or
without a ragdoll, and after a load. An actor that is brought back to life
has its head again, and a victim still alive when the game is saved (the head
comes off a moment before it dies) is saved whole. A load ends the killmoves
playing, with no blow and no death: the save keeps none. Every actor is
drawn as the save has it, so a save from before a beheading brings the
victim back with its head; the heads the save keeps are made and cut again
with their corpses.

TODO(unverified): both graphs are sent the attacker's event, the victim is
placed once from the clip's first frame, the head's ball and throw are
guesses, and the severed head's ball is lost when its cell is unloaded and
loaded again (the corpse's ragdoll is too; the corpse stays headless).
Whether a helmet goes with the head is not
checked: partitions on its biped slots (30 to 43) stay with the body (#190).

### The camera of killing blows

The melee killmoves the player does, and those done on it, are filmed as
the camera paths say (`CPTH`, `CAMS`; `crates/game/src/killcam.rs`). The paths are a tree with conditions,
walked as the idle tree is; the first node with shots wins. A path's shots
play in turn: the camera stands where the shot's model (`Cameras\*.nif`)
moves it, in the frame of the actor the shot names, with the angle of the
model's camera, looks at its target's posed torso (the body part data's
"VATS Target", `NPC Spine2`), is
stopped by what stands still (where that would bring it within 60 units of
what it looks at, it looks from higher instead), and the game runs at the
shot's global time multiplier. The player's body is drawn in every filmed
frame (the camera waits for its models in first person) and there is no
crosshair or prompt; the view is given back after the last shot, or once the
pair is over and the shot has had its shortest time. When the player is the
victim, the shots' attacker is the killer, and they go on past the death.

Seen in first person, a pair moves the view as the view model's camera
node does: its travel, pitch and roll. The crosshair and the prompt are gone
for as long as the pair lasts.

No source says how the engine plays a shot. Of the readings tried against
every melee shot over the melee paired clips, the model node's rotation
taken as the view holds the pair in under one frame in ten, and an origin at
the feet puts cameras underground (their models go down to 28 under it);
the origin's height (68.9, or nearer the head) and the body part looked at
stay open (#659, TODO(unverified)).

The conditions answered: `GetPairedAnimation`, `IsPC1stPerson`,
`GetRandomPercent`, `GetIsRace`, `HasKeyword`, `GetGraphVariableInt`,
`GetVATSValue` for "Vats Action" (a melee blow is none of magic, ranged or
the player's death; other kinds are not answered) and the four
`GetVATS...AreaFree` (a ray from that side of the actor the condition runs
on, for the melee paths the killer).
One nobody answers fails, and the tree ends at `FailSafeCamera`.

In first person the data itself decides: the leaves `1stPRandom` and
`1stPFailsafeCam` ask `IsPC1stPerson` and `Is3rdPKillOnly == 0`, a variable
the killer's graph sets (to 1 for 36 of the human graph's 137 paired events,
measured; by its name, those to be seen only from outside), so the shots are
picked after the graph has taken the pair. `1stPCam` leaves the view as it
is. A third of first-person blows take it at once; the rest go on to the
outside paths, and `1stPFailsafeCam` catches those none of them films.

A menu, the console and a save give the view back and the pair plays on (a
refused save does not); a load, a loading screen, another space, the death of
the player by anything but the pair filmed, a broken pair and a player moved
by something else (a script's `MoveTo`, however short) end it. While its own
killmove runs the player stands where it began, turned as it was. None of it
is saved. The console's `killmove` ([testing](testing.md#console)) starts one
and can name the path.

TODO(unverified): that the original shows no crosshair then (`hudmenu.swf`
has no HUD mode for a killmove, so compass, meters and messages stay).

TODO(unverified), since no public source describes the playback: the walk of
the tree; the frame a shot's model moves in (x right, y ahead, the origin
68.9 units over the feet) and the rotation its keys also hold, left out; a
hit shot starting as the blow lands; times in real seconds; the player's and
target's time multipliers (1 in every melee shot), left out; that the player
is held; the 60 units and the higher look by a wall; whose side the area conditions look from (the CK wiki says the
target's, but the paths ask for the side of the actor they run on where the
camera is to stand). Not done: the shots' image space modifiers, the camera's own field
of view, and ranged and magic kills (#642).

## Ghosts and the invulnerable

A ghost (`Actor.SetGhost`, or the base's "Is Ghost" flag) is passed by:
swings, arrows and missiles go through it, no `OnHit` comes, and nobody
else's harmful magic takes hold. An invulnerable actor
(`ActorBase.SetInvulnerable`, or the base's flag) is hit, fights back and
loses nothing. Neither is picked for a killmove. Essential and protected
actors are different: they are hurt and only do not die. Its own effects
(a ghost's abilities) stay on a ghost.

One ethereal (Become Ethereal) takes no damage either: blows pass as through
a ghost, hostile spells and poison do nothing, and no killmove picks it (UESP "Skyrim:Become Ethereal").
A swing, a shot, a hostile spell or an activation of the player's ends it
(same page); walking through an automatic door and Shield Charge do not.

Alduin's ability holds him invulnerable while `IsAllowedToFly` is true:
`SetAllowFlying` says so, and no effect on the Dragonrend actor value is
on him. `Actor.SetRace` changes no race yet: it sends the player
`OnRaceSwitchComplete`, so a transformation that does not happen is shut
down by its script and leaves no shield on the player.

## Bleedout

An essential actor (or a protected one brought down by anybody but the
player) does not die at 0 health: it goes down.

- **Going down.** Health is held at 0, its scripts get `OnEnterBleedout`,
  its graph `bleedOutStart`, and it leaves combat. A script's `Kill` on it
  does the same.
- **Recovering.** Down, it regains `fBleedoutRecover` (0.05) of its health a
  second, or its own regeneration rate when that is faster.
- **Getting up.** It gets up (`bleedOutStop`) once it has been down
  `fBleedoutMin` (5 s) and has its threshold back: the base's `ACBS`
  bleedout override when its flag (0x40000) is set, as a percentage; else
  its class's; else `fBleedoutDefault` (0.15). A vanilla NPC is down 5 s.
  An essential actor needs at least `fEssentialHealthPercentReGain` (0.3)
  back, so it is down 6 s.
- **Up again.** An essential actor up and out of combat regenerates health
  `fEssentialNonCombatHealRateBonus` (5) times as fast as its `HealRate`
  says; in combat it regenerates like any NPC (`fCombatHealthRegenRateMult`,
  0 in vanilla: not at all). Before this it stayed at the quarter of health it
  got up with, through the fight and after it. A race's `HealRate` of 0
  (children, most creatures) still regenerates nothing.
- **Held down.** `SetNoBleedoutRecovery(true)` keeps it down until cleared;
  it is saved.
- **Essential and protected.** `SetEssential` and `SetProtected` (both
  default to true) override the base's flags, each clearing the other.
  `IsEssential` and `IsProtected` are bound on both `Actor` and
  `ActorBase`.

TODO(unverified): how `fBleedoutRecover`, `fBleedoutMin` and the threshold
combine is inferred from their names and vanilla values; `fBleedoutRate` and
`fEssentialDeathTime` are not used. The `fEssential*` settings (0.3, 5, and
`fEssentialDownCombatHealthRegenMult` 0.75 and `fEssentialNPCMinimumHealth`
-30, both unused) are not in the masters (the executable supplies them): their
values and roles come from the community's tables and the mods that change
them, not from an official source.

In the viewer, two power attacks of a Daedric battleaxe put Irileth (essential)
down in Dragonsreach: she kneels in the bleedout idle, leaves the fight, and
gets up about 6 s later:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDragonsreach \
  --difficulty novice --equip DaedricBattleaxe --meet-ref 1a67f \
  --act 200:meet --act 202:provoke --act 210:draw --act 258:face \
  --act 260:power --act 298:face --act 300:power --act 380:face ...
```

## Kills and stats

When the player kills an actor, one of the journal's kill counters goes up by
the actor's type keyword, its own or its race's: `Undead Killed`, `Daedra
Killed`, `Automatons Killed`, `People Killed`, `Animals Killed` or `Creatures
Killed`, the first that applies. `Game.QueryStat` reads any stat by name
and `Game.IncrementStat` adds to one. Stats are saved (`STAT`).

## Hit effects

A blow's look and sound come from the impact data set (`IPDS`) of what
struck and the material (`MATT`) of what was struck (`sky_game::impacts`):

- what struck: the weapon's `INAM` (a bow's for its arrows), the shield's or
  weapon's `BIDS` for a bash, the attacker's race's `NAM5` bare-handed;
- what was struck: the shield's or blocking weapon's `BAMT` when blocked,
  else the target's race's `NAM4` (`MaterialSkin` for the humans);
- the set's impact (`IPCT`) for that material, else for its parent
  material, and so on. The iron sword on a Nord is
  `WPNBlade1HandVsFleshImpact`.

The wound is on the struck body as it is posed (`sky_render::body`): the
skinned shapes are posed on the CPU once for the blow, and a ray from the
striker's side toward the torso (the mean of the body's surface, a quarter
of the way up to its top, strayed a little from blow to blow) meets them,
so that someone seated or a wolf is hit where it is, and a tail or a wing
does not pull the aim aside. The first surface past the striker counts: a
large creature's mesh can reach behind the one who struck. No blow reaches
the dead. A blocked blow, an actor not drawn (the player in first person)
and one without a solid skinned shape (in the vanilla data the ice wraith
and the wisp) keep the chest of a standing actor, 90 units over the feet, as
does the blood that lands on the ground and walls.

### Blood on the body

The impact's decal goes on the struck actor too, at the wound. It is held as
a box in the space of the skeleton's rest pose, and each posed shape the box
reaches is drawn a second time with the decal's material, at exactly the
depth of the skin (so cut-out holes stay holes). It follows every pose, the
corpse and its ragdoll, and armour takes it as skin does. Blended shapes,
effects and rigid parts hung from a node (weapons, shields) take none.

At most `uMaxSkinDecals` (100 in `High.ini` and `Ultra.ini`, `[Decals]`; 35
in `Medium.ini`, none in `Low.ini`) lie at once, and `uMaxSkinDecalPerActor`
(60, `Skyrim_Default.ini`) on one actor, the oldest giving way; we use the
High counts. They go after the decals' two minutes, on a load, on a trip to
another space, when their actor leaves the scene and when it is drawn with
another skeleton; they are not saved. The player's body keeps its blood in
first person, where it is not drawn, and takes none there.

TODO(unverified): where on the body the original puts it, how deep the decal
reaches (ours: its mean width), how long it lasts, what else takes it off,
and that the INI counts mean what their names say
(`iMaxSkinDecalsPerFrame` is not used).

The impact's sound (`SNAM`) plays at the wound. Its effect model
(`BloodSprayImpact01.nif`) sprays particles from the wound. The model holds
addon nodes (`AddOnNode41`) that stand for the models of addon records
(`ADDN` 41: `MPS\MPSBloodSplatImpact02.nif`), and those hold the particle
systems. Each system is read from its model: texture and atlas cells,
emitter speed, declination, size, life span, gravity and colour. The
colour is the effect shader's emissive colour times the emitter's, times
the mean colour of the bright half of the shader's greyscale palette
(`sky_game::hit_effects`).

The effect plays for the impact's duration (`IPCT` `DATA`: 0.11 s for a
blade) and each system emits at the birth rate of its emitter controller
(`BSPSysMultiTargetEmitterCtlr`: 60, 30, 300 and 180 a second in the blade's
spray, about 60 particles a blow). A particle grows as the scale modifier
says (the big spray's from 5% to its full size over its life) and fades as
the colour modifier says (in over the first part of its life, out over the
last); the gravity object's rotation turns the gravity down. All the
spray's files (every impact's model, its addon models, the palette
textures) are read by a thread started with the AI and the first blow of a
kind finds them read; one asked for before its turn shows no spray that
once. Before this every system's pool left at once at full size (a dense
cloud), rose instead of falling, and the first blow parsed the files on the
frame. Its decal
(`DODT` size, the texture set's blood texture) lands on the ground past the
target and on a wall behind it, and on the struck body (above); none for a
blocked blow or an actor that does not bleed (`ACBS` 0x10000). The decals and sprites are quads the
renderer builds from model keys (`sky_render::decal`).

TODO(unverified): a sprite takes one colour from its palette rather than
mapping each texel's grey through it; the wound is a point of the body facing
the striker, not where the weapon or arrow met it; decals last two minutes; the colour modifier's
`fade_in` and `fade_out` are read as shares of a particle's life (the
vanilla values fit that or seconds), its colour start and end fields and the
LOD modifier are unused, and the particles' rotation, drag and the
emitter shape's volume are not modelled.

In Embershard Mine the player's iron sword on the bandit logs
`impact: WPNBlade1HandVsFleshImpact (4 spray systems, 2 blood decals)`; the
spray flies from the bandit's chest and the blood lands on the floor and the
wall behind:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell EmbershardMine01 \
  --difficulty novice --equip IronSword --meet-distance 130 \
  --act 200:meet --act 202:provoke --act 210:draw --act 255:face --act 258:attack ...
```

### Blood on the player's screen and in the world

A blow that bloodies the player (its impact has a blood decal, it is not
blocked, the player bleeds) leaves a splat of blood on the screen
(`sky_game::screen_blood`, drawn by `sky_render::screen_blood`). The masters'
settings shape it: a size between `fBloodSplatterMinSize` and `MaxSize`
(0.12 to 0.18), an opacity between `MinOpacity` and `MaxOpacity` (0.5 to 1;
with the chance `OpacityChance`, 0.3, the dimmer range of `MinOpacity2` and
`MaxOpacity2`, 0.3 to 0.6), a life of `fBloodSplatterDuration` (20 s) that
starts to fade at `FadeStart` (0.4) of it, and at most `iBloodSplatterMaxCount`
(25) at once. A splat is a quad over the frame (the view model under it, the
grade over it) cut from the 2 by 2 atlas `Textures\Blood\ScreenBloodColor01OPT.dds`
(the red) with the shape in the alpha channel of `ScreenBloodAlpha01OPT.dds`,
at a random place, turn and picture. They go on a load and when the player
dies and is reloaded; they are not saved.

Blood in the world lands on the ground past the target and on a wall behind
it (`sky_game::hit_effects::blood_surfaces`), only on triangles that are
drawn and do not move: not on collision that draws nothing, not on clutter
that can be pushed away, not on a door that swings open, not on an actor.

TODO(unverified): no public page read here gives these settings' meanings
beyond their names (a splat per bleeding blow, `OpacityChance` choosing the
dimmer range, the size as a share of the screen's width, a random place); the
flare (`fBloodSplatterFlare*`, `FXBloodFlare.dds`) is not drawn; the pictures'
paths are the masters' (they are string settings). A decal on the ground near
an edge can hang over it.

### Blows and arrows on the world

A swing or a bash that neither an actor nor a breakable thing takes is a ray
from the eye along the view, as long as the weapon reaches
(`sky_game::combat::world_blow`). An arrow meets what it sticks in, and the
water it goes down through. The impact is that of the weapon's (the bow's)
set for the material met: the Havok material of the collision shape, of a
loose thing too; on the land the material of its texture; on water
`MaterialWater`. The iron sword gives `WPNBlade1HandVsWoodImpact` on a
barrel or a bucket, `...VsOtherImpact` on stone, `...VsDirtImpact` on earth.
Its sound plays and its effect model sprays there. Sensors, grass and
actors' capsules are not met.

A loose thing met is shoved along the blow: a swing as 20 units of mass at
400 units a second would, an arrow as 1 at up to 600. A 22 kg bucket slides
some 11 units; an arrow hardly stirs it.

TODO(unverified): the ray (the original uses the weapon's own collision),
both shoves, and that a swing does not recoil. No decal is laid. A corpse in
the way is shoved and gives no impact. Invisible collision stops the ray as
it stops arrows.

## Ragdolls

A dead actor becomes a ragdoll. Its bodies and joints come from the
skeleton's collision: the human `skeleton.nif` has 18 `bhkRigidBody` bones
and 17 ragdoll and limited hinge constraints. A skeleton without them gets a
chain of capsules along its spine and limbs. The bodies collide with the
world but not with one another or with the actors' capsules. Each body has
the mass, centre of mass, inertia tensor and damping its skeleton gives it
(at scale s the inertia grows by s², the mass stays: TODO(unverified)). A
severed head is no body of the skeleton's: its ball's angular damping is
0.5. While none
of a ragdoll's bodies is faster than 3 Havok units a second, they and what
they touch get four solver iterations over the world's: with the world's
alone long chains of joints never converged and crept for good, and with
more in flight some were thrown back up as they landed (both measured here;
TODO(unverified): Havok's solver settings are not public). They start from
the pose the actor died in (its bones as last drawn: a killmove's victim
falls from the clip's last frame) and the drawn skeleton follows them until
they sleep.

The killing blow throws the corpse away from the killer:
`fDeathForceDamageMin`/`Max` map the blow's damage onto
`fDeathForceForceMin`/`Max` (`fDeathForceRangedForceMin`/`Max` for a shot;
vanilla: damage 1 to 40 gives a force of 4 to 12, 10 to 30 for a shot),
taken as an impulse on an 8 kg body, one body of the ragdoll
(TODO(unverified): how the engine applies it). That speed is the whole
body's. A weapon's or an arrow's blow lands somewhere: the arrow's meeting
point, or for a swing three quarters up the attacker
(TODO(unverified): the swing is not followed). The body nearest that place
is struck there, so it turns; the body's momentum is its mass times the
blow's speed, half given to every body by its mass and half by how near it
is to the place (TODO(unverified): no public source says how the original
shares a force out). A spell, a shout, a blast and a crash push every body
alike. A push that lands before the
ragdoll exists waits two seconds for it, and a load drops it. A corpse drawn again while it
falls (beheaded at its death) keeps moving as it was.

The living are thrown down the same way by a hard push (Unrelenting Force)
and get up once the ragdoll rests: see [Ragdoll
pushes](magic.md#ragdoll-pushes). One gets up under its pelvis (the centre
of mass of the ragdoll's first body), on the floor there (the navmesh says
which floor, the collision how high). With no navmesh there, a floor is
looked for no more than 64 units under it, so one still falling at the time
limit is not set down far below; with none, it gets up at the height of its
lowest body. Where a capsule has no room there, it gets up at the nearest
free spot of the navmesh within 144 units that has no fixed thing between it
and the body. Loose things and ragdolls, its own among them, take no room:
the capsule pushes them aside. A save made while one is down has it on that
floor too, without the look for room. TODO(unverified): where the original
has one get up is not documented; these rules are ours.

A corpse is picked, looted and named where its ragdoll lies: the crosshair's
ray is cast against the ragdoll's bodies. Only the moving ragdoll's actor is
posed again: the others keep their palette.

A corpse's reference goes with its body: when the ragdoll comes to rest more
than 128 units from it (the threshold is ours), the reference is put on the
floor under the pelvis, so that `GetDistance`, packages and `MoveTo` find the
body. A dragon killed on the wing lands thousands of units from where it died,
and the game's scripts give its soul to a player near it (`dragonActorSCRIPT`,
`MQ104DragonScript`, both asking `GetDistance`).

A save keeps each ragdoll's pose (see [Saves](saves.md)): after a load the
corpse lies as it fell, whatever pose it died in or blow it took.

## The player's death

The player is not essential: at 0 health it dies. It can no longer move, act
or save, the actors fighting it stop, and after `fPlayerDeathReloadTime` (5 s;
CK wiki, "Category:Settings") the newest save that can be read loads: damaged
ones are passed over for older ones. Without one the player stays dead. A dead
player cannot activate anything (no prompt, no crosshair), and a conversation
it was in ends.

Its body falls as any dead actor's does ([Ragdolls](#ragdolls)): from the pose
it was last drawn in, pushed by the killing blow. A killmove it dies by holds
it until the pair is over, and it falls from where the body then is. The view
is third person, about the body, and the arms go (UESP, "Skyrim:First Time
Players": a third person view of the death, then the latest save). One that
died in first person waits up to a second for its body to be drawn, and then
falls from the skeleton's rest pose. While it lies it has no capsule and does
not move; what moves it (the door it was going through as it died, a script)
takes the body along, to fall there again once the collision there is in. A
load stands it up. No save holds its body.

TODO(unverified): that the crosshair goes; where the camera looks from; what
the original does with no save to load; and the slow motion the same UESP page
speaks of, whose rate no source gives, is not done (#642).

A load ends the conversation, the player's block and draw, and the
killmoves playing (the player held as a victim is let go), and removes the
arrows in the air.

## Checked against real data

A Falkreath guard placed in Embershard Mine fights a bandit, and the player
fights the bandit with gear given to it. Every hit matches the formula, worked
out independently in the test. The actors' own perks count: the bandit's
`crNerfDamage05` halves its weapon damage, and the guard's
`CWGuardExtraDamageToPlayer` adds a quarter against the player.

Others' pair is set by no master: it is the engine's default of the CK wiki's
[Settings](https://ck.uesp.net/wiki/Category:Settings), and the 2% a point of
[UESP, One-handed](https://en.uesp.net/wiki/Skyrim:One-handed). The bandit of
Embershard (One-handed 25, iron, `crNerfDamage05`) takes 3, 4.5, 6, 9, 12 and
18 health a blow from Novice to Legendary off a player without armor; a power
attack twice that.

| Hit | Raw | Dealt |
|---|---|---|
| Guard on bandit | 16 | 14.33 |
| Bandit on guard | 6 | 4.66 |
| Guard power attack | 32 | 28.66 |
| Bandit on guard, blocked with a shield | 6 | 2.24 |
| Guard bash | 1.28 | 1.14 |
| Player punch on bandit | 4 | 3.58 |
| Player iron sword on bandit | 7.7 | 6.90 |
| Bandit on player's iron shield | 6 | 2.80 |
| Bandit power attack on player's iron shield | 12 | 7.54 |
| Player shield bash | 1.3 | 1.16 |
| Player hunting bow and iron arrow, full draw | 16.13 | 14.44 |
| Guard Imperial bow and steel arrow on player | 45.13 | 45.13 |
| Bandit on player, Legendary | 6 | 18 |
| Bandit power attack on player, Legendary | 12 | 36 |

The player's arrow covers 3006 units in 0.82 s. The guard's graph plays
`bow_drawlight`, `bow_idledrawn` and `bow_release`; its shield block plays
`shd_blockidle` and its bash `shd_blockbash`. On Legendary the bandit kills
the player (five blows in one run) and then leaves combat.

All 54 `AMMO` and 236 `PROJ` records of the vanilla masters decode.

The guard and the bandit fight by their combat styles. The guard's has
offensive 0.5 and defensive 0.24, the bandit's offensive 0.32 and defensive
0.11. Both circle (0.73) and fall back (0.42), and each style's tactics match
its numbers. In one fight there were 17 blows, both ways, before one of
them died.

The bandit's sword on the guard (an `ActorTypeNPC`) picks from the vanilla
tree only the short-blade killmoves under `KillMoveShortBlade00`:
`pa_KillMoveShortB`, `pa_KillMoveShortD`, `pa_KillMoveD`, `pa_KillMoveI`,
`pa_KillMove1HMStabUpFace` and the others. It never picks a decapitation
without the perk, and picks nothing for a blow that would not kill.

In the viewer, Jenassa (a dual-wielding hireling in the Drunken Huntsman)
fights with a sword and a dagger. The player's battleaxe kills her with
`pa_KillMove2HWChopKick`, and she falls as a ragdoll:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --difficulty novice --equip DaedricBattleaxe --meet-ref e1ba9 \
  --act 60:meet --act 62:provoke --act 70:draw --act 120:power ...
```

With Devastating Blow and `DecapitationChance` at 100 the same battleaxe
picks `pa_KillMove2HWA`, the two-handed beheading: Jenassa is placed where the
clip's `2_` root says, plays her side, the head comes off 1.63 s in with the
blood caps on the neck and the head, and the body and the head fall apart:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell WhiterunDrunkenHuntsman \
  --difficulty novice --equip DaedricBattleaxe --meet-ref e1ba9 \
  --perk DevastatingBlow --global DecapitationChance=100 \
  --act 60:meet --act 62:provoke --act 70:draw --act 120:power --act 145:power ...
```

The decapitation caps' addons carry the older `BODT` (slots, a flags byte,
three unused bytes, the armor type), not `BOD2`; it is read for every addon
and armor without a `BOD2`.

Cost: two melee fighters take 0.004 ms per AI tick on average, an archer and
its arrows 0.002 ms. Game settings are read once, never in a frame.

## Tests

```sh
cargo test -p sky-game --test it combat::
cargo test -p sky-game --test it player_turn::
cargo test -p sky-game --test it combat_real:: -- --ignored --nocapture
cargo test -p sky-game --test it comer_real:: -- --ignored --nocapture
```

The first two run fights and the player's turn in a synthetic world. The
last two need `SKYRIM_DATA`.

The damage of vanilla actors includes their perks: a bandit's blows are
halved by `crNerfDamage05`, and a guard's are a quarter harder on the player.

## Things that break

A base with destruction data (`DEST`: a health and stages at shares of it;
CK wiki "Destructible Objects") takes damage from the player's blows, anyone's
arrows, the script native `DamageObject` and its own damage per second. The
player's blow or arrow takes off the weapon's damage. A stage reached may
change the object's model and its collision, set off an explosion, disable or
destroy it; its scripts get `OnDestructionStageChanged` once, after `OnHit`.
A weapon or an arrow meets only a thing's solid collision, so a gas cloud
or an oil pool without any is met by neither. A spell's missile or stream
meets the solid collision too, and the object bounds of a thing without
any; the thing's scripts get `OnHit` and `OnMagicEffectApply`, once until
the spell has been off it for half a second. An explosion reaches every
thing that breaks within its radius, unless something else stands between:
it takes the explosion's damage and gets `OnHit`. A new character with an iron
sword cuts each passage web of Bleak Falls Barrow and Ustengrav, and the web
that holds Arvel, in three blows (two arrows of a long bow, tried on one).

Which stages ignore outside damage and what a cell reset does:
`sky_runtime::destruction`. How a swing or an arrow meets a thing:
`sky_game::combat`, `objects.rs`. Not done: cone spells and shouts on things,
a spell's own damage to them, explosions on objects without destruction
data, blows of anyone but the player, debris, the stages' alternate
textures.

So Flames on an oil pool of Bleak Falls Barrow lights it, its explosions
light the next, and an arrow or Flames on a lamp close over them does the
same once the lamp has burnt through. The lamp does not fall yet: its
explosion goes off where it hangs and reaches 280 units, which is short of
the oil for 38 of the 75 lamps placed over some.

## Hazards

A hazard (`HAZD`) is what an explosion leaves (burning oil) or a script
places (`PlaceAtMe` of the fire plates). It casts its spell on the actors
within its radius every target interval, never on the caster of the spell
whose explosion left it, and lasts its lifetime; one that is flagged drops
to the ground. A load or a door ends the hazards: they are not saved. Rules
and what is TODO(unverified): `sky_game::combat`, `hazards.rs`, and
`sky_runtime::Hazard`. Not done: hazards placed in cells (`PHZD`), those
spells leave through impacts, their sounds, lights and image space
modifiers, and the flags other than "Drop to Ground".

## Explosions

An explosion (`EXPL`) goes off where a script places it (`PlaceAtMe`), where
a fire-and-forget spell lands, and where an arrow, bolt or shot whose `PROJ`
has the explosion flag lands; such a shot does not stick
(TODO(unverified): UESP "Skyrim:Ammunition" says exploding bolts can be
recovered). By the CK wiki
("Explosion") it reaches who has its location, for an actor the feet, within
its radius, and unless it has "Ignore LOS Check" only who it can see. Its
damage and its enchantment go on those reached. Only one with "Knock Down
Living Actors" moves anyone: its force throws them away from it (the player,
who is not thrown, is shoved), never sideways from its middle, and never a
race "Not Pushable" or with "No Knockdowns" ("Race"; TODO(unverified): that
"Not Pushable" stops the knock down). The others remain standing. Its sounds
play there and its image space modifier shows
to a player within its image space radius. Whoever shot or cast it is
blamed; one placed by a script or fired by an object is nobody's doing. A
spell's explosion spares the caster, a weapon's does not. The opening's three
`dunCGfakeForceBall` explosions do nothing to anyone.

TODO(unverified), in `sky_game::combat`, `blast.rs`: damage does not fall
off with distance; armour and difficulty scale it; the force is taken as a
speed; "Knock Down - By Formula" knocks nobody down; the points looked at
for line of sight (from 16 units over the explosion; for what an actor cast
or shot, half way to what hangs nearer over it).

Not done (issue #478): the push of loose things and corpses, objects an
explosion leaves other than a hazard, chains, the vertical offset.
