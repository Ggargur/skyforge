# Roadmap

Issue numbers refer to the
[issue tracker](https://github.com/Ggargur/skyforge/issues), which is the
source of truth. This page is the overview.

## Phases

| Phase | State |
|---|---|
| 1. Data layer | Done |
| 2. Asset formats | Done |
| 3. Renderer and world streaming | Mostly done |
| 4. Simulation: scripts, AI, physics, combat | In progress |
| 5. Audio, UI, saves | First part of each done |
| 6. Asset optimiser, SKSE compatibility | Textures only; SKSE not started |

## 1. Data layer — done

Plugins (ESM/ESP/ESL), BSA archives, load order without plugin limits, the
virtual filesystem.

## 2. Asset formats — done

NIF meshes, DDS textures, typed records, Havok animation and behavior files,
FaceGen tri files, Papyrus PEX.

Open: tighter checks for skinned shapes (#16), animation leftovers (#70).

## 3. Renderer and world streaming — mostly done

| Done | Open |
|---|---|
| Interior and exterior cells, streaming, grass | Grass placement checks (#122) |
| Alternate textures (`MODS`) on placed models | Placed decals (`TXST` references, #187) |
| Terrain, landscape skirts and decals drawn as the original | In-game check of skirts and decals (#204) |
| Sky, weather changes and transitions, rain and snow | Moons, lightning, aurora (#32); weather checks (#123) |
| Water: screen-space reflections, refraction, weather water multiplier, the under-water view (fog, image space, surface from below), related waters, stream flow along the mesh UVs | Sun sparkle, off-screen reflections, water meshes as under-water volumes, swimming (#204) |
| Distant LOD (terrain, objects, water, trees, noise, fades) | Large references, fades at the loaded grid, generated-LOD run (#160) |
| Fog | Edge cases (#23) |
| Skinned actors, faces | Tint layers on built heads (#92) |
| Environment maps, parallax, BC fallback, distant alpha-tested coverage | Multilayer parallax, eye reflection centres (#194); refraction (#40) |

## 4. Simulation — in progress

| System | Done | Open |
|---|---|---|
| Papyrus VM | All opcodes, scheduler, snapshots | Review follow-ups (#45) |
| Game state and natives | Quests, aliases, references, actors, actor values | Remaining natives, fill types, fragments (#47, #55) |
| Physics | Static collision, player, clutter, joints, triggers, ragdolls | Skinned constraints, motors (#95); saving a ragdoll's pose (#156) |
| Actor animation | Behavior graphs on every race's rig, creatures included, with bone-weighted layers; the player's own graph, its first person view model (own field of view and depth range) and its body wearing its armor; the third-person camera (zoom, walls); the player's furniture; animation events to scripts and footsteps; root motion for furniture enter and exit and for attacks, locomotion at the pace of the clips, the graph modifiers that write variables (expressions, dampers, event-driven lists, interpolators, active flags), additive body clips composed as deltas on the actor's build | Turn and stop root motion, the other modifiers and the events of expressions, the player's locomotion, flying beyond the dragon's take-off, circle, hover and landing (#196, #254) |
| AI | Packages, procedures, movement types per race (the race's own links, the combat, sneaking and swimming types), dragons that take off, fly, hover and land, by their packages (orbit, hover, perch) and in a fight by their combat style's flight data, and that crash when they die in the air and keep their flight in a save, furniture animations from the idle tree, travel through doors, inner doors and stairs, doors that swing with their model's Open and Close sequences | Packages that lock doors, hours, NPCs honouring owned beds, door sounds (#249); furniture and navigation follow-ups: saved open doors, keys for locked doors, enter and exit root motion (#256) |
| Combat | Melee, actor values, blocking, shields and bashes, bows and arrows, dual wielding, combat styles, killmoves, the player's gear and death, difficulty, perks, detection and sneak attacks, crime and arrests, bleedout, kill stats, hit sounds, blood sprays and decals, blood on the screen and on actors, jail time (serving and escaping), the jail outfit and the gear worn again, `GetDaysInJail`, saved beheadings, corpses in their placed pose | The victim's own graph in a killmove, guards opening cells, the head's ball saved across cell unloads, blood on actors that follows bones and stays on corpses, the screen blood flare (#156) |
| Items | Pickups, containers and bodies, leveled lists, drops, theft, carry weight, the item natives and events, barter, lockpicking, pickpocketing, crafting (smithing, improving, alchemy, enchanting, soul trap) with the vanilla crafting menu at each bench, and its saves, books (skill books, spell tomes, notes, the book menu and model), owners given by script and the Steal prompt | Crafting menu follow-ups (the 3D preview, the smithing confirmations, bench animations; #173), book follow-ups (#276), barter follow-ups (the Fence and Investor perks; #278) |
| Magic | Spells, enchantments, staves and poisons, effects on actors, resistances, effect scripts, NPCs that cast, shouts (the player's and NPCs'), Unrelenting Force's push, wards, summons (saved, Twin Souls), dual casting (NPCs' too, the Impact conditions, hand art), ragdoll pushes and get-ups, scrolls and potions for the player, casting art on the hand nodes (first person included), projectiles, impacts and explosions, hit art and effect shader membranes, particles and addon models, enchanted weapons' glow in hand and the enchantment art on weapons on the ground, soft particles, effects of placed references and creatures (fires, torches, glows), spell lights and sounds | The get-up's pose matcher, creatures' get-up (#236); particle colliders (#208); persistent enchant particles over weapons, the glow's strength, weapons dropped at play, addon sound (#251) |
| Progression | Skill experience from use, character levels and the level-up menu, perk trees in the skills menu, legendary skills, trainers and the training menu, the tween menu (Tab), the 3D constellation behind the skills menu and its mouse, encounter zones, leveled lists and spells at the player's level, level modifiers, cells and zones resetting after the respawn hours with dead actors, persistent ones too, and respawning containers coming back, saved | The magic menu (#285) and the map (#286) behind the tween menu's Magic and Map entries, the tree's own sky coordinates and the sky's skill order (#200), the open cell reset rules (#228) |
| Dialogue | Topics, responses, voice lines, the dialogue menu, lip sync and emotion, the speaker turning to the player, latent `Say`, HUD subtitles, service topics behind vendor hours and place, bribe and intimidate (cost, success, the favor scripts' natives, saved marks), the service and speech condition functions, ambient hellos, idle chatter and combat lines, scenes, the story manager (actor dialogue and script events start the town scene quests), text tags, the exit button, weather, health and lock conditions | Detection barks (`ALIL`, `LOTC`...), `BASH`, `FLEE`, repeating scene conditions (#234, #240) |

## 5. Audio, UI, saves — first parts done

| System | Done | Open |
|---|---|---|
| Audio | Decoders, mixer, reverb, ambience, weather, music with combat and conditions, footsteps by ground material | Speaker matrices, HRTF (#163) |
| UI | HUD, notifications (skill increases with the level meter), message boxes, dialogue, inventory, container, barter, skills and level-up menus, interface translations, mods' menus by default under a script budget | Journal (#284), magic menu and favourites (#285), map and fast travel (#286), sleeping and waiting (#287), main menu, loading screens, new game and character menu (#288); CLIK keys and `Message.Show` answers (#177) |
| Saves | Own format, quicksave, autosave; AI procedures, physics, ragdolls and waiting sounds restored; 1 ms load swap | Reading the original's `.ess` (#183), VM snapshot cost and other gaps (#184) |

## 6. Optimiser and SKSE

- **Optimiser:** texture recompression works (#11 for tuning). Mesh
  optimisation and archive deduplication are not started.
- **SKSE compatibility layer:** not started. Native SKSE plugins are built
  against the original executable's memory layout, so they need a translation
  layer.

## 7. Launcher

`skyforge-launcher` manages instances and mods (#162). Mods are never copied
into Data: the game mounts the instance's merged view directly.

| Done | Open |
|---|---|
| Instances, profiles, versioned on-disk format, portable mode | Separators, categories, instance groups and icons (#162) |
| Mod folders and zip installs, mod and plugin order, Overwrite | 7z and rar, FOMOD installers (#162 part 3) |
| Window (egui): instance list, mod and plugin panes with drag-and-drop, conflict view, installs, live game log | |
| Conflicts from the same providers list as the game's VFS | Downloads, Nexus, `nxm://` (#162 part 4) |
| `skyforge-viewer --instance`, `launch` | Instance export and import, modlists (#162 part 5) |
| MO2 profile import (`modlist.txt`, `plugins.txt`) | External tools on the merged view (#162 part 6) |
