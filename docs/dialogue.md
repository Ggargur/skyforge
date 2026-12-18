# Dialogue

`sky-runtime` picks what actors say from the `DIAL`/`INFO`/`DLBR` records (UESP "Mod File
Format", CK wiki "Topic Info"): a topic's responses (merged over the plugins, each after the `INFO` its `PNAM` names) are tried top down behind their quest's
state and dialogue conditions and their own, random groups prefer what was said longest
ago, say-once responses are remembered (and saved, section `DLOG`), and the player's list is
the top-level topics of the running quests' branches with a valid response, by quest and
topic priority. Blocking and exclusive branches, links, invisible continues and one folded
rumours line are followed. Dialogue conditions are strict: a response behind a condition
function that is not implemented is not said. Response fragments run at the start and end
of a response; `Topic.Add`, `ObjectReference.Say` and `Actor.IsInDialogueWithPlayer` are
bound. The choices not confirmed by a public source are listed in
`crates/runtime/src/dialogue.rs`.

In the viewer, activating an actor opens the base game's `dialoguemenu.swf` (`sky-ui`):
the greeting and answers are subtitled and voiced from the speaker's `sound/voice/<plugin>/
<voice type>/<quest>_<topic>_<form id>_<n>.fuz` at where it stands, arrow keys and Enter (or
the mouse) pick a topic, Enter skips a line and Tab leaves with the goodbye. `--talk-to
<reference form id>` and `--talk-topic <n>` start a conversation without input, for smoke
runs. A vendor's barter line (`ShowBarterMenu` in its fragment) opens the barter menu
([Items](items.md#barter)).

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
- **Leaving.** Walking more than `TALK_RANGE` away, or into another space, cuts the line
  and ends the conversation without a goodbye. The speaker's death does the same (its
  line is cut, its end fragment runs, the menu closes and its face and head are let go);
  a scripted line of a dead speaker ends the same way. The player's death ends both kinds,
  and the scripts waiting for a line go on; a load drops them for its snapshot to wake.
- **`ObjectReference.Say`** is latent: the script waits until the line has been played
  (its end fragment runs, then the call returns). A topic without a valid response
  returns at once. Waiting scripts are saved in the `RUNT` section and go on after a load.
  At most 16 lines are played at a time; the others are skipped.
- **Subtitles.** The conversation's lines show in the dialogue menu; a scripted line shows
  on the HUD's subtitle field (`ShowSubtitle`, "Name: text") for the nearest speaker in
  range.
- **Speaker cache.** When the crosshair rests on an actor, the runtime prepares it
  (`dialogue_prepare`): for each greeting and goodbye topic and each top-level topic of the
  running quests it decides, once, which responses fail on conditions that only depend on
  the speaker (`GetIsSex`, `GetIsID`, `GetIsVoiceType`). Those responses are skipped
  afterwards; everything else is still evaluated live, so a stage change still changes
  the answer. 64 speakers are kept; a load clears them. A greeting only looks at
  the blocking branches (not all 1400 top-level topics of a full load order). Measured
  in a release build over the masters and every Creation Club plugin, 60 speakers:
  greeting and topic list take a median 4.6 ms cold and 2.3 ms once the speaker is
  prepared, preparing a median 0.4 ms (worst 1.5 ms).

Choices not confirmed by a public source (`TODO(unverified)` in the code): the talk range
(400 units), the subtitle range, the "Name: text" format, `bGeneralSubtitles` always on,
the head limits and the signs of the lip file's head angles, and how the emotion value
scales the morph.

Not done: ambient hellos and idle chatter, the other service topics, scenes, persuade,
bribe and intimidate, text tags (#219).
