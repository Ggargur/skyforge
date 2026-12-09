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
([Items](items.md#barter)). Lip sync, ambient hellos and idle chatter, the other service
topics, scenes and the speaker turning to the player are not done.
