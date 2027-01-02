# Dialogue

`sky-runtime` picks what actors say from the `DIAL`/`INFO`/`DLBR` records (UESP "Mod File
Format", CK wiki "Topic Info"): a topic's responses (merged over the plugins, each after the `INFO` its `PNAM` names) are tried top down behind their quest's
state and dialogue conditions and their own, random groups prefer what was said longest
ago, and the player's list is
the top-level topics of the running quests' branches with a valid response, by quest and
topic priority. Links, invisible continues and one folded
rumours line are followed. An invisible continue whose linked topic has nothing to say
yet waits for the line's end fragment and is chosen then (`MQ201`'s Malborn: the
fragment sets the stage the next response asks for).

A response with "Hours Until Reset" is not said again by that speaker for that time, and a
Say Once one without them never again by that speaker; another speaker may (saved, section
`DLOG`; a save from before the speaker was kept holds its Say Once lines against
everybody). A scene's looping line that is under its reset hours is silent between
them: the loop goes on and says it again once they are over (unverified). Record versions up to 31 keep the flags and the reset time, in days, in `DATA`.

A blocking branch's line is the greeting, and also the hello unless saying it would use it
up (Say Once, reset hours), lead on by itself, or run a script while it has choices, which
the script may close. An exclusive branch is like any top-level
one until the speaker says a line of it, then blocks until the speaker says a line of
another branch (saved). Dialogue conditions are strict: a response behind a condition
function that is not implemented is not said. Response fragments run at the start and end
of a response; `Topic.Add`, `ObjectReference.Say` and `ObjectReference.IsInDialogueWithPlayer` are
bound. The choices not confirmed by a public source are listed in
`crates/runtime/src/dialogue.rs`.

In the viewer, activating an actor opens the base game's `dialoguemenu.swf` (`sky-ui`):
the greeting and answers are subtitled and voiced from the speaker's `sound/voice/<plugin>/
<voice type>/<quest>_<topic>_<form id>_<n>.fuz` (the voice type of its base, or of the
template under "Use Traits", else its race's: [actors](actors.md#who-governs-what)) at where it stands, arrow keys and Enter (or
the mouse) pick a topic, Enter skips a line and Tab leaves with the goodbye
(or the walk-away topic, below). `--talk-to
<reference form id>` and `--talk-topic <n>` start a conversation without input, for smoke
runs. A vendor's barter line (`ShowBarterMenu` in its fragment) opens the barter menu
([Items](items.md#barter)).

The menu opens only when there is something to discuss
(`Runtime::dialogue_opens_menu`): the speaker arrests the player or came to greet it
([a `ForceGreet`](ai.md#actors-that-come-up-and-talk)), or its greeting is not
flagged goodbye and has links, is a blocking branch's starting topic with a prompt, or
there are topics. Otherwise the greeting is said as a line of the actor's own, turned to
the player: the player keeps movement and look, no goodbye line follows, and activating
the actor again does nothing until the line ends (an arrest cuts it). The activation counts
as the approach hello. Leaving the space
cuts it; a save runs its end fragment first. A blocking greeting with a prompt, no links
and no goodbye lists that one topic (CK wiki "Dialogue Branch"). That a plain hello opens
no menu is from players' reports matched to the records (the UESP pages are named in
`dialogue.rs`); the rest of its staging is `TODO(unverified)`.

The movie's own exit button ("Tab Exit", bottom right) shows with the topic list. Its `$Exit`
label is translated like every `$` text of the movie ([UI](ui.md)), and the key art comes from
the movie once the platform is set (`SetPlatform(0, false)`, keyboard and mouse). The movie has
no click handler for it (any press chooses the selected topic), so the menu hit-tests the
button itself: a press and release on it leaves, as Tab does. With the keyboard platform set
the list starts with nothing selected; the menu selects the first topic so Enter keeps
choosing it. A fade-out the movie never ends (it never calls `CloseMenu`) closes the menu after
3 seconds (`TODO(unverified)`: the number; the vanilla fade lasts about half a second).

## Talking objects

A talking activator (`TACT`; CK wiki "TalkingActivator") is talked to like a person when it
has a name: the crosshair says "Talk" and the name (the verb is `TODO(unverified)`), and
activating it, by the key or by a script's `Activate` with the player (CK wiki "Activate -
ObjectReference"; the Whispering Door's script does that), opens the conversation. Its voice
type is its base's `VNAM` (UESP "Skyrim Mod:Mod File Format/TACT") and its lines are heard
from where it lies. Conditions such as `GetIsID` hold for it. No face, head or body moves, and
walking away ends the talk 400 units beyond where it began (`TODO(unverified)`). A disabled
one's line is cut. A response with an `ANAM` speaker takes that NPC's voice, whatever says it
(CK wiki "Topic Info", "Speaker"), which is how the markers of the masters speak.

A static's surface hides what lies behind it from the crosshair, except what
is built into that static: a reference placed at its place and turn (give or
take 4 units and 0.05 radians), no deeper than 32 units under its surface, as
the etched tablets on the way to High Hrothgar (`sky_game::pick`; the numbers
and the rule are TODO(unverified)).

The Augur of Dunlain's model draws only effect shapes, which the crosshair's ray passes. A
talking activator with nothing to meet is met on the shapes its model hides
(`TODO(unverified)`: what the original's pick meets there).

## Faces, turning, scripted lines

- **Lip sync.** The `.lip` section of the FUZ file is parsed by `sky-audio` (`Lip`): a
  30 fps grid of 33 slots, 16 phonemes, 14 modifiers and the head's pitch, roll and yaw
  (UESP "FUZ", CK wiki "Lip Sync"). The game samples it at the voice's played time
  (`AudioOut::played_seconds`) and `speech_face` turns the values into morph weights by
  name (`Aah`, `BMP`, `BlinkLeft`, ...). The renderer gives the speaker's head its own
  copy of the skinned meshes and adds the weighted `.tri` morphs (`set_actor_face`). The
  `.tri` files are loaded on a thread when the crosshair first rests on the actor.
- **Emotion.** The response's emotion type and value (`TRDT`) pick the `Dialogue*` morph
  of the head, weighted by value / 100.
- **Turning.** For the whole conversation the speaker stands with its package paused
  (`Ai::talk`), turns to the player, and its head follows the player's eyes (limited in
  yaw and pitch, plus the lip file's head angles).
- **Heads** (`head_track`). What a line directs comes first; else a person (race keyword
  `ActorTypeNPC`, not a mannequin) who is awake, on its feet or seated, neither fighting
  nor running, looks at the player within `fAIBestHeadTrackDistance` (500, halved
  indoors) and in front of it, else at someone speaking within
  `fAIMaxHeadTrackDistance` (400, halved). It turns at `fHeadTrackSpeedMin`..`Max` degrees
  a second, holds a target for `fAIHoldDefaultHeadTrackTimer` (5 s) once out of reach,
  and lets go at once when asleep, knocked or bled down, dead or in a killmove. A sneaking
  player it has not detected is not looked at. Nothing of it is saved.
- **Backing out.** A response flagged Walk Away names a topic (`TWAT`) among its links. Tab,
  Escape or the exit button while its choices are up, or while its line is still said, has the
  speaker say that topic in place of the goodbye, fragments and all; with "Walk Away Invisible in
  Menu" the topic is not listed among the choices (CK wiki "Topic Info"; "Bethesda Tutorial Quest
  Loose Ends" for backing out during the line). While lines follow each other without a choice
  it is the topic of the one being said. So leaving an arrest resists it
  (`DGCrimeResistArrest`). A response flagged goodbye opens no list and has no walk-away.
  TODO(unverified): that a walk-away topic with no valid response leaves the goodbye. A load, the
  speaker's death and walking out of range say neither.
- **Leaving.** Walking more than `TALK_RANGE` away, or into another space, cuts the line
  and ends the conversation without a goodbye. The speaker's death does the same (its
  line is cut, its end fragment runs, the menu closes and its face and head are let go);
  a scripted line of a dead speaker ends the same way. So does a speaker drawn into a fight
  it was not in when the talk began, the arresting guard aside (`TODO(unverified)`). A save
  runs the end fragments of the lines being said, as it keeps no line, except a scene's
  or a package's that is said again after the load (neither Say Once nor with "Hours Until
  Reset"), which runs its own then. A talk a
  script opens from beyond `TALK_RANGE` counts walking away from where it began. The
  player's death ends both kinds,
  and the scripts waiting for a line go on; a load drops them for its snapshot to wake.
- **`ObjectReference.Say`** is latent: the script waits until the line has been played
  (its end fragment runs, then the call returns). A topic without a valid response
  returns at once. Waiting scripts are saved in the `RUNT` section and go on after a load.
  At most 16 lines are played at a time; the others are skipped.
- **Subtitles.** The conversation's lines show in the dialogue menu; a scripted line shows
  on the HUD's subtitle field (`ShowSubtitle`, "Name: text") for the nearest speaker in
  range. A response flagged "Force Subtitle" (`ENAM` 0x0200, CK wiki "Topic Info"; 328
  lines of the masters) shows however far its speaker is, within the player's space
  ([where a line is heard](#where-a-line-is-heard)).
- **Length of a line.** A line lasts as long as its voice, then the pause of the game
  setting `fGameplayVoiceFilePadding` (0.5 s in `Skyrim.esm`).
- **Menus.** Under a menu that stops the world, and under the loading screen, a line waits:
  its voice pauses where it is (in the data `AudioCategoryVOCGeneral` lies under
  `AudioCategoryPausedDuringMenu`), the lips' clock and the line's own timing stand, and
  the HUD [puts the subtitle away](ui.md). Under the dialogue and crafting menus, which
  stop nothing, voices go on. A scene's action ends with its line, so it waits too.
- **Speaker cache.** When the crosshair rests on an actor, the runtime prepares it
  (`dialogue_prepare`): for each greeting and goodbye topic and each top-level or blocking
  branch's topic of the
  running quests it decides, once, which responses fail on conditions that only depend on
  the speaker (`GetIsSex`, `GetIsID`, `GetIsVoiceType`). Those responses are skipped
  afterwards; everything else is still evaluated live, so a stage change still changes
  the answer. 64 speakers are kept; a load clears them, and a speaker at another level
  than before starts over, as a leveled list may then pick another sex and voice. A greeting only looks at
  the blocking branches (not all 1400 top-level topics of a full load order). Measured
  in a release build over the masters and every Creation Club plugin, 60 speakers:
  greeting and topic list take a median 4.6 ms cold and 2.3 ms once the speaker is
  prepared, preparing a median 0.4 ms (worst 1.5 ms).

Choices not confirmed by a public source (`TODO(unverified)` in the code): the talk range
(400 units), the subtitle range, the "Name: text" format, `bGeneralSubtitles` always on,
the head limits and the signs of the lip file's head angles, how the two head-track
distances share the work, what the hold and the speed angles mean, the angle at which a
head gives up (90 degrees), and how the emotion value
scales the morph.

`Actor.GetDialogueTarget` is the player for the actor in the conversation,
a line said without the menu included, and a scene line's target for its speaker, while the line is said and its
fragments run (a goodbye's end fragment runs after the conversation closed).
It is None on the player (CK wiki "GetDialogueTarget - Actor"). Who an
actor's own unprompted lines (approach hellos, idle chatter) are said to is not kept.

## Service topics

A vendor's barter line, a trainer's, a smith's: each is a topic whose response is behind
`GetOffersServicesNow`, which is true while the speaker is in a vendor faction that is open
(its hours and its place; [Items](items.md#barter)). The barter line's fragment runs
`ShowBarterMenu`, which opens the barter menu with the vendor's merchant chest. Outside the
hours, or away from the shop, the topic is not in the list. The training, repair and recharge
topics are the same condition. A trainer's fragment runs `Game.ShowTrainingMenu`, which opens
the training menu ([Progression](progression.md#trainers)); the repair and recharge menus are
not done (the topic is listed and its fragment runs, nothing opens).

## Speech attempts

Persuading is data, not an engine function (UESP "Skyrim:Speech"): the persuade responses are
behind `GetActorValue Speechcraft >= <global>` with the globals `SpeechVeryEasy` ...
`SpeechVeryHard` (10, 25, 50, 75, 100), the Persuasion perk's quest stage lowers them (10, 18,
35, 53, 70) and the Amulet of Articulation passes any (`GetEquipped`). They are evaluated like
every condition. A check that vanilla runs on the speaker instead of the player (the Nelacar
bug on the UESP page) fails here as it does there.

Bribing and intimidating are decided by the engine and read by the response conditions
`GetBribeSuccess` and `GetIntimidateSuccess` (and `IsBribedbyPlayer`, `IsIntimidatedbyPlayer`) and
by the favor scripts, through the `Actor` natives `GetBribeAmount`, `WillIntimidateSucceed`,
`SetBribed`, `SetIntimidated`, `IsBribed` and `IsIntimidated`. The skill experience of a passed
check is the script's (`Game.AdvanceSkill`).

```text
bribe = (NPC level × fBribeNPCLevelMult + player level
         − (player Speech − NPC Speech − 100) × fBribeSpeechcraftMult) ^ fBribeCostCurve
        × fBribeScale × (Morality × fBribeMoralityMult + 1)
player's scariness = player level × (1 + max(−1, (player Speech − NPC Speech) / 100)) ^ fIntimidateSpeechcraftCurve
NPC's scariness    = NPC level × fIntimidateConfidenceMult<Cowardly .. Foolhardy>
```

The bribe goes through the "Mod Bribe Amount" perk entry point and is rounded to whole gold; it
succeeds when the player carries it. Intimidating goes through "Mod Player Intimidation" (the
Intimidation perk doubles it in the data) and succeeds when the NPC is not the scarier. The
marks `SetBribed` and `SetIntimidated` leave are saved (section `SPCH`, see [Saves](saves.md))
and go with the actor. Sources: the UESP page and its talk page (the intimidate check as read
from the executable by a contributor). Not verified: the values of `fBribeMoralityMult`,
`fBribeNPCLevelMult`, `fIntimidateSpeechcraftCurve` and the five confidence multipliers (no
master sets them; the load order's records win when a mod does), the rounding, the place of
the entry points, and when the original clears the marks.

## Condition functions

Strict dialogue conditions now know `GetGold`, `GetEquipped`, `GetEquippedShout`,
`GetOffersServicesNow`, `IsActorAVictim` (an actor the player attacked first),
`IsInFriendStateWithPlayer` (always false: nothing befriends the player yet),
`GetVMScriptVariable` (a variable of the scripts on the reference), the speech functions above
and `GetItemCount` (read from the inventories, which it was not). `IsGuard`, `IsTrespassing`,
`IsWeaponOut`, `IsSneaking` and `GetCurrentTime` were already evaluated. Added since: `IsRaining`, `IsSnowing` and
`IsPleasant` (the classification of the current weather, the flags of its `WTHR` `DATA`, as `Weather.GetClassification` reads them; unknown
while no weather shows or it has no class flag), `GetHealthPercentage` (health over its maximum),
`GetPCInFaction` (the player's membership, whoever the subject is), `GetLocked` (a lock that
is shut), `GetFriendHit` ([friendly fire](ai.md#who-fights-whom)) and `GetDeadCount`
([scripting](scripting.md#natives): the dead of an actor base, so the talk about somebody's death
waits for it). Not verified: the original may read the weather the player stands under (indoors
too) instead of the current one. Still unknown to the evaluator (a response behind
them is not said), by the number of `INFO`s of the masters that use them: `GetTrespassWarningLevel`
48 (no trespass warnings are modelled), `GetShouldAttack` 44, `GetInContainer` 39,
`SpellHasKeyword` 37, `GetIsGhost` 33, `HasAssociationType` 31, `IsInFavorState` 26,
`GetGroupMemberCount` 24, `GetIsFlying` 24, `IsScenePlaying` 23,
`IsSmallBump` 22, `IsMoving` 18, `GetFactionRelation` 17, `GetQuestVariable` 12 and about twenty more with a handful each.

## Ambient lines

Actors near the player speak unasked ([`ambient.rs`](../crates/runtime/src/ambient.rs)): the
game looks at who is within 1500 units four times a second (at most 64, nearest first) and the
runtime keeps timers for each. The lines are the subtypes the masters give actors:

| Subtype | When |
| --- | --- |
| `HELO` | once when the player comes near and the actor sees it; again only after the player was away for `fAIGreetingTimer` (5 s) |
| `IDLE` | every `fIdleChatterCommentTimer` to `fIdleChatterCommentTimerMax` (10 to 20 s) while the player is near |
| `NOTC`, `COTN` | the actor turns to fighting the player, and back |
| `ATCK` | `fCombatDialogueAttackMinElapsedTime` to `...Max...` (5 to 10 s) while it fights the player |
| `TAUT` | `fCombatDialogueTauntMinElapsedTime` to `...Max...` (10 to 30 s) while it fights the player |
| `NOTA` | an enemy of the player starts to notice it and does not fight yet |
| `ALIL` | while alert, every `fCombatDetectionDialogueIdleMinElapsedTime` to `...Max...` (10 to 25 s) |
| `ALTC`, `ALTN` | the alert actor starts to fight the player, or stops noticing it |
| `COLO` | an actor fighting the player has not sensed it for 5 s |
| `LOIL` | while it fights what it does not sense, on the same timers as `ALIL` |
| `LOTC`, `LOTN` | it senses the player again, or gives up |

The first valid response of the subtype (priority, conditions, say-once) is said through the
same path as `Say`: voice, lips and a HUD subtitle. An actor says one line at a time, at most
three lines go on at once, nobody speaks while the player talks to someone, and the dead stay
silent. The timers are read from the masters' `GMST`s (the older `fAIMinGreetingDistance` and
friends do not exist in Skyrim); the load order's records win. Sources: the Creation Kit wiki
and UESP pages on dialogue subtypes and the GMST list. Not verified (`TODO(unverified)` in the
code): the hello range (300) and the idle range (500), which of the timers count from the last
line of any kind, and the randomness inside each interval.

The detection lines follow a mood the game works out for each actor
([`Combat::mood`](../crates/game/src/combat.rs), [`detection::mood`](../crates/game/src/combat/detection.rs)):
*alert* is an actor that would fight the player on sight ([ai.md](ai.md#who-fights-whom)), has not
detected it yet, and is given something to notice: what light, noise and line of sight add over
the rest level (`fSneakBaseValue` and the skills) covers half of the way to detection
(`detection::noticing`, so a hidden, motionless player alerts nobody); *lost* is an actor that
fights the player and has not sensed it for `LOST_AFTER` (5 s), whatever the player's stance
(one within 150 units with nothing between still knows where the player is). The fight itself
ends as before, after `LOSE_SIGHT_TIME` of a sneaking player it does not sense, and the actor
says `LOTN`; everything else is calm or in combat as before. A change into combat says `NOTC` when the
voice has no `ALTC` or `LOTC` response, and an actor says the lines of changes between calm and alert at most once
every 10 s (the meter flickers at the edge). The masters' responses for these subtypes are
conditioned on the voice type and a random percent, so the same actor does not always speak (the
responses the Whiterun guards' voice gets for these subtypes are blank: they keep silent; many
bandits' voices have lines).
Nothing here is saved: a load starts the states over. Not verified (`TODO(unverified)`): that
the original's alert and lost states are these, the half-way threshold, the 5 s and the dwell of
the flicker guard. Not done: `ALKL` (ally killed), `AVTH`, `YIEL` and `ACYI` (yielding): their
responses in the masters are mostly empty and the AI has no yielding.

In the viewer, a bandit of Embershard Mine hears the sneaking player and says so ("What was
that?", the HUD subtitle):

```sh
skyforge-viewer --data "$SKYRIM_DATA" --cell EmbershardMine01 --difficulty novice \
  --meet-ref b6fec --meet-distance 500 --act 150:sneak --act 200:meet \
  --screenshot alert.png --screenshot-at 330 --max-frames 350
```

### What the package allows

An actor's current package (`PKDT` interrupt flags; xEdit names the bits) says what it may do on
its own (CK wiki [Package Flags](https://ck.uesp.net/wiki/Package_Flags)). "Hellos to player"
gates `HELO`, "Allow Idle Chatter" `IDLE`, "Random conversations" both actors of the `ADIA` story
event, "Friendly fire comments" the `HIT_` line for a friend's blow (a friend
by [relationship](https://ck.uesp.net/wiki/Relationship), else by faction, or a teammate the player
strikes), and "World Interactions" the condition `GetAllowWorldInteractions`
([page](https://ck.uesp.net/wiki/GetAllowWorldInteractions); the player runs no package, so it
is false of him unless he does a favor). The override of the running
procedure (`PFOR`, `PFO2`) wins over the package's flags; the masters override these bits in one
template, `DLC2SleepBuild`. The other lines ask no flag.

A flag that goes off stops the next line, not one being said. What was held back is not said
when it comes on again: the player's arrival is over with, and an idle timer that ran out starts
again. An actor with no package greets and chatters as before. Neither is settled by a page
(`TODO(unverified)`).

Measured on the five masters' 7447 packages: 4470 allow hellos and 3985 idle chatter; sandboxing
(1109 of 1243), eating (424 of 431) and sleeping (351 of 365) mostly allow hellos, travelling
less (1001 of 2488), and of the opening's 209 `MQ101` packages 66 and 3.

### Shout words, remarks and bodies

The words of a shout are dialogue ([`shout_lines.rs`](../crates/runtime/src/shout_lines.rs)): one
word as the shout goes (`VPSS`), or the first at the inhale (`VPSL`) and the rest as it goes (`VPES`,
`VPEL`), said one after the other. The player's voice is its race's for its sex.

[`remarks.rs`](../crates/runtime/src/remarks.rs) has someone near and calm comment on a shout, a
bump, a drawn bow pointed at it, a swing or a shot, then nothing for
`fCommentOnPlayerActionsTimer` seconds.

[`bodies.rs`](../crates/runtime/src/bodies.rs): a person who sees a fresh corpse of a person sends
the story event `DEAD`; with "Greet corpse behavior" it says a `NOTI` line, walks to the body and
looks around for a while. The bodies not found yet and the searches are not saved.

### Barks of events

Lines said because something happened ([`barks.rs`](../crates/runtime/src/barks.rs)), through the
same path: `HIT_` (the actor was hurt), `BLOC` (it blocked the blow), `POAT` (the attacker swings
a power attack), `BLED` (put down bleeding out), `DETH` (killed; the host does not cut the line
for the speaker being dead), and what each witness (three at most) says of a crime the player
committed in sight: `STEA`, `ASSA`, `MURD`, `TRES`, `PICC` (the witnesses are the ones the game
reports to `commit_crime`, so the line comes whether or not the crime costs a bounty, the victim
having a crime faction or not). The "NC" variants (`ASNC`, `MUNC`, `STFN`, `TRAN`, `PICN`) are
tried first when the crime costs no bounty (no crime faction, a faction that keeps none or ignores
that kind of crime), by the witnesses that neither fight the player nor would attack it on sight,
the victim first when it is one of them (its line takes the place of its `HIT_` one, and it counts
as `IsActorAVictim`): nothing public says what "NC" stands for,
and the masters' lines (the victim's "What have I done, Listener?", a follower letting the player
take what is its own) fit a crime that is none; an actor with no `...NC` response says the plain
line. `BASH` and `FLEE` are said as the combat AI starts a bash or turns to run; `FLEE` does not
wait out the pause and takes the place of a `HIT_` line not said yet (after one already being
voiced, it follows). An actor barks at most once every
`fCombatDialogueAttackMinElapsedTime` (5 s), except for its death, and an actor with no valid
response for what happened waits out the pause too; the player never barks, nobody barks while
the player talks to someone, and an actor in the middle of a line (its own, a scene's or a
script's `Say`) is not cut off by a bark. Sources: the names of the
subtypes are the game settings' (`sTopicSubtypeTextCombat...`); UESP and the CK wiki say nothing
of who says what or how often, so who speaks and the pause are `TODO(unverified)`. The pauses are
per session (a load clears them). The masters have 311 `HIT_`, 140 `DETH`, 76 `BLED`, 69 `POAT`,
45 `BLOC`, 30 `STEA`, 91 `TRES`, 29 `MURD`, 24 `ASSA`, 20 `PICC`, 46 `BASH` and 59 `FLEE` responses (and 28 `ASNC`, 27 `MUNC`, 16 `STFN`, 13 `TRAN` and 24 `PICN`).

## Scenes

A `SCEN` record ([`scene.rs`](../crates/records/src/scene.rs),
[`scenes.rs`](../crates/runtime/src/scenes.rs)) is phases, each with start and completion
conditions, and actions inside them: an actor (or an [object](#talking-objects)) says a topic, an actor runs a package, a timer
runs. A scene starts with its quest when its flags say so, or with `Scene.Start` and
`ForceStart` (which skips the scene's conditions), and stops with `Scene.Stop`, with its quest,
or when its last phase ends (stopping its quest too if its flags say so, once the end fragment
has run). With "Repeat Conditions While True" (flag `0x8`, 17 scenes) one that ran to its end
starts again if its conditions hold, a turn an update at the fastest (not while one of its
actors would end it at once). The conditions read the scripts' variables (`GetVMQuestVariable`,
`GetVMScriptVariable`: 80 scenes' phases wait on them, 5 scenes' own conditions). A script's
`Start` of one of those 5 is answered after that call, when the VM is to hand. A phase whose start
conditions fail is skipped, and they are read only once the completion fragment of the phase
before has finished, also across a save. A phase ends when every action that ends in it is
complete, or, if it has completion conditions, when those are true whatever its actions do (CK
wiki "Scenes Tab"; `IsSceneActionComplete` is how most of them name an action). Where one of the
conditions cannot be answered, the actions are waited for as well: also where it names an
action the scene does not have, as four phases of the masters do (TODO(unverified)). A
dialogue action is complete when the line was said (the host's `say_finished`, or after 120 s), a timer when its
seconds ran out, a package action when the actor arrived, or, for a package that shouts, says,
casts, attacks or greets, when that is done (or after 60 s, the time the actor fights not
counted: Helgen's guide pulls the bridge's lever after his fight with the archers, however long
it was; TODO(unverified): that the original has no limit at all). The packages are put
first in the actor's list and taken away when the scene lets go of them
([`scene_host.rs`](../crates/game/src/session/scene_host.rs)), two updates later, so that an
actor picks none of its own between two phases (a phase that ends with a script begins the next
a frame later; TODO(unverified): the original's). Scripts on the scene get
`OnBegin` and `OnEnd`, and the begin, phase and end fragments of its `VMAD` run. Scenes in
progress are saved (`SCNE`). The real-data test runs the Riverwood children's scene
(`RiverwoodDortheFrodnarPlayScene`, seven phases, two speakers).

A **looping** line (action flag `0x10000`, 116 actions) is said again, after a pause between
the action's `DMIN` and `DMAX` seconds (CK wiki "Scenes Tab"), until its phase ends; the response
is chosen anew each time, so a line whose conditions fail is not said and is asked for again
after the pause. Once said it no longer holds its phase (each of the 116 has completion
conditions or another action ending in its end phase). Not verified: that rule, that the pause
counts from the line's end, the floor of 0.5 s for a pause of zero, and that one still being said
when its phase ends is cut by the speaker's next line in the scene (it would else say two at once:
in 32 of the 116 the speaker has a line in the very next phase). Which of a looping line's
pauses was running is not saved: after a load the line is said at once.

A scene line says who it is for (the action's target alias, `HTID`: 6328 of the 11894 lines of
the masters have one): the speaker's head turns to it, and with the action flag `0x8000` ("Face
Target", 2825 lines) its body too, unless the speaker runs a scene package or talks to the
player.

## Where a line is heard

A line a script, a scene or an actor's own AI has said is voiced and subtitled only around its
speaker: in the player's interior or worldspace (TODO(unverified): from the maintainer's
knowledge of the game, no source says it). Elsewhere it still runs for the length of its voice
file, silent and unread, so scenes and waiting scripts go on; walking in mid-line brings it back.

- The voice falls off as its output model says: the response's "Audio Output Override" (`INFO`
  `ONAM`, CK wiki "Topic Info": "audible at a much larger radius than usual"), else the default
  object `DOP2`, `SOMDialogue3DDefault` (full to 70 units, gone at 3000). The overrides of the
  masters reach up to 10000 (dragons, Paarthurnax, Alduin), 8000 (424 responses) and 6000.
- A model that does not attenuate has no place: `SOMDialogue2D` (322 responses, among them the
  Daedric princes' and Potema's) is heard and read anywhere (CK wiki "Sound Output Model",
  "Attenuates With Distance"). So is a `Say` with `abSpeakInPlayersHead` (CK wiki "Say -
  ObjectReference").
- The subtitle shows within 1500 units (TODO(unverified)), and at any distance in the player's
  space for a response flagged "Force Subtitle" (CK wiki "Topic Info").
- The scene flag `0x4`, "Show All Text", changes nothing: UESP's `SCEN` page calls it whether the
  box is selected in the Creation Kit, and 1394 of the masters' 2130 scenes carry it.

When the player talks to an actor, the line that actor was saying (its own, a scene's or a
script's) is cut, its end fragment run and whatever waited for it woken. TODO(unverified): the
original may let it end first. Lines of other actors go on.

The head stays on that target once the line is over, until another action of the actor names
one or the scene ends (CK wiki "Scenes Tab"); the action flag "Headtrack Player" (`0x20000`,
1081 actions, many of them without a topic) names the player. The host turns the head only while
the target is in front and the actor neither fights nor has its head tracking off; a line being
said comes first. It is not saved: after a load it is that of the last such action of the phases
so far (also one of a skipped phase).

The player-dialogue and combat action types (3 and 4) are not played, and the masters have none
(of 16276 actions, 11894 are dialogue, 3496 package and 886 timer). Not done: a scene that
starts later when its conditions become true, and
(#514) a scene's wait for an actor another has, the "Interruptible" flag (55 scenes) and
`ForceStart` stopping the scenes on its actors.

### Actors

Each actor of a scene says how the scene takes its states (CK wiki "Scenes Tab", "Edit Actor
Behavior"; bit names from xEdit's TES5 definitions):

| State | Ends the scene | Holds it until over |
|---|---|---|
| Death (at the start too) | 1866 scenes | - |
| Combat, searching included | 1588 | 202 |
| Talking with the player (the dialogue menu) | 84 | 1729 |
| Observing a fight | not read (49) | not read (74) |

A held scene keeps its phase: no timer or wait runs and no action begins; a line already begun
is said to its end. Nothing about the hold is saved, it is asked again after a load, and the
phase's packages are given again. An actor flagged "Optional" (56 scenes) who is in another
playing scene when this one starts is left out of it. "No Player Activation" (213 scenes) keeps
the actor from being activated while the scene plays; the HUD
says `sSceneBlockingActorActivation`. Not verified: what the flags' words leave open, listed in
the module docs of [`scenes.rs`](../crates/runtime/src/scenes.rs).

## Story manager

Almost every town scene quest (`DialogueWhiterun...`, `DialogueRiverwood...`) is not
"start game enabled": its `ENAM` is an event code (`ADIA`, the actor dialogue event; `SCPT`,
`SendStoryEvent`; `CLOC`...) and only the story manager starts it. Its aliases are filled "from
the event" (`ALFE` the event, `ALFD` the member: `R1`, `R2` the two actors, `L1` the location),
so before the manager existed those aliases never filled and the quest never started (#234).

The manager ([`story.rs`](../crates/runtime/src/story.rs), records in
[`story.rs`](../crates/records/src/story.rs)) is a tree of nodes in the masters: `SMEN` event
nodes (the event code in `ENAM`), `SMBN` branches and `SMQN` quest nodes, each with a parent
(`PNAM`), the sibling before it (`SNAM`, a linked list), conditions (`CITC`, `CTDA`), flags and
a list of quests. The conditions can run on the event data (`RunOn` 7, the member code in the
third parameter, and `GetEventData`). Sending an event walks its tree: a node is entered when
its conditions pass; its children run top to bottom, or in random order when flagged; a quest
node starts up to the number of quests it asks for, skipping those whose aliases do not fill;
a started quest consumes the event unless the node shares it. The event data stays with the
quest, so its aliases fill from it at start.

Events come from `SendStoryEvent` (script event `SCPT`, with its keyword and two forms), and
from the actors: when two of them near the player stand within 200 units and the social timer
(10 to 30 s, from `fAISocialTimerForConversationsMin` and `...Max`) runs out, there is a 10
percent chance (`fAISocialchanceForConversation`) of an `ADIA` event with the pair and their
location. What the original does to pick the pair is not documented
(`TODO(unverified)`). The manager remembers when each quest started (the reset hours of its
node), how many rounds each node did, and the event of each running quest (saved in `STMG`,
see [saves](saves.md)).

### What the player does

Kills, assaults, crafting, levels, skills, items taken and let go, casts, arrests, jail, escapes,
relationship ranks and words learned also go to the manager
([`story_events.rs`](../crates/runtime/src/story_events.rs), whose docs give each event's data,
when it is sent and what is not), and the quests they start get their `OnStory...` event. An
event whose kind has no root node costs nothing. A kill's victim fills an alias that does not
"allow dead": the masters' victim aliases mostly do not (`WIKill02`, `MGSuspensionQuest`).

### Change of location

The player's change of location, the one `OnLocationChange` hears of
([scripting](scripting.md)), also goes to the manager as `CLOC`: `R1` the player, `L1` the
location he left, `L2` the one he is in (CK wiki "Change Location Event": the actor, the old and
the new location). A quest it starts gets `OnStoryChangeLocation`. A load sends none. Only the
player's changes are sent: the page says the actor is "almost always the player", and names no
case of another. TODO(unverified): that it is sent when the new location is none (the page says
"enters a new Location"), and where it comes beside `OnLocationChange`.

An alias that matches among everything placed and needs its reference in a faction (a
`GetInFaction` condition, or an OR group of nothing else) asks only the placed actors of those
factions: asking every persistent reference cost up to half a second in the middle of play.

A stopping quest takes back what its aliases made and nobody can have seen (disabled, in no
inventory, in no other alias), and a quest that does not start leaves none of what it made: a
quest that starts and stops at every change of location would otherwise leave a bounty letter
each time. TODO(unverified): when the original deletes what an alias made.

Sources: the Creation Kit wiki (Story Manager, SM Event Node, Scenes, Actor Dialogue Event,
Change Location Event) and
UESP (`SMEN`, `SMBN`, `SMQN`). Not verified (`TODO(unverified)` in the code): the numbers of
the `XNAM` field,
the events not sent (`DEAD`, `AHEL` and those no master has a quest for), and which conditions are checked again after the
start. The `GetEventData` function numbers follow the masters (1 is only used with a form list,
3 only with a keyword) and the editor's order: `GetIsID`, `IsInList`, `GetValue`, `HasKeyword`.
`O1` is answered for `CRFT` only: the 42 scene and 5 quest conditions of the masters that read
it all belong to `CRFT` quests. The reset time is stored as the editor's hours times 24 (576 is the 24 hours of the town scene
quests).

Measured on the real masters (the ignored test `dialogue_real`; the pairs of actors are picked by
hand and the quests started with `start_quest_with_event`, not found by walking the manager's
tree): of the 86 Whiterun and
Riverwood scene quests, 11 started on a new game before; with the actors their
conditions name, 61 start and 28 scenes run to their end. The other 25 are held by the
reservations of running quests (`MQReserved` holds Alvor, Sigrid, Hod and Gerdur, as in the
original); with those quests stopped, 79 of 86 start and 44 scenes run to their end. Seven stay
blocked by aliases that find actors by package or that need actors not yet in the world.

The scenes the quest does not begin (35 of the 79, flag `0x4` and no `0x1`) were first taken
for scenes with a starter nobody knows (#240). The flag is "Show All Text", not a start flag
(see Scenes), and 670 scenes of the masters carry it as their only flag. A scene without the
begin flag waits for a script (CK wiki, Scenes: otherwise a script has to call `Start()`;
the masters have no start-scene field on a response, `TSCE` is Fallout 4). Of the 45 Whiterun
and Riverwood scenes without the begin flag in the 82 scene quests that start (of 86; the ignored
test `town_scenes_without_the_begin_flag_wait_for_a_script` counts them), a script property names
11, and all 11 play when `Scene.Start` starts them. No record of the masters names the other 34
(the Whiterun stables, Anoriath and Elrindir, Braith and Lars, Olfina and Jon, Vignar and Brill,
the temple and the Sleeping Giant scenes 5 and 6 among them), and 29 of the 34 are the only scene
of their quest. What starts them in the original is open (#240, #257): those quests hang on
story manager nodes (`WhiterunStablesScenes`, `WhiterunBanneredMareScenes`, ...) with an event,
event-filled aliases and no stages, which looks made for an engine start, and nothing here
starts the scenes then. Today 47 scenes begin by flag, 11 by script, and 34 are left without a
starter (`TODO(unverified)`: what the original does with them).

## Text tags

Text in responses, prompts and topic names has tags replaced as it is shown
([`text_tags.rs`](../crates/runtime/src/text_tags.rs)): `<Alias=Name>` (the name of what fills the
alias of the quest), `<Alias.ShortName=Name>`, the pronouns (`<Alias.Pronoun=Name>` he,
`PronounObj` him, `PronounPos` his or hers, `PronounPosObj` his or her,
`PronounRef` and `PronounInt` himself), each with `Cap` on its end for a capital
(`<Alias.Cap=Name>` for the name; CK wiki "Text Replacement"), `<Global=Name>` (the value of the global), `<BribeCost>` (what the
actor talked with wants) and `<CrimeGold>` (the bounty with its faction). Text between angle
brackets that is not a tag (`<giggling>`, `1 < 2`) stays as written, and a text has at most 64
tags of at most 96 characters. The real-data test lists every tag the masters use and fails on
an unknown one. Not done: the page's `Race` and `Relationship` tags and the `Global.` subtags.

The menu's `$` texts (`$Exit` and the rest of the movie) are translated by the UI's translation
tables, not here.
