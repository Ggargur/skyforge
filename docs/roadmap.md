# Roadmap

Issue numbers refer to the
[issue tracker](https://github.com/Ggargur/skyforge/issues), which is the
source of truth. This page is the overview.
Each pull request updates the lines it changes.

## Phases

| Phase | State |
|---|---|
| 1. Data layer | Done |
| 2. Asset formats | Done |
| 3. Renderer and world streaming | Mostly done |
| 4. Simulation: scripts, AI, physics, combat | In progress; the main quest cannot be played through yet (#514) |
| 5. Audio, UI, saves | In progress; most menus are in |
| 6. Asset optimiser, SKSE compatibility | Textures only; SKSE not started |

## 1. Data layer — done

Plugins (ESM/ESP/ESL), BSA archives, load order without plugin limits, the
virtual filesystem.

## 2. Asset formats — done

NIF meshes, DDS textures, typed records, Havok animation and behavior files,
FaceGen tri files, Papyrus PEX.

Open: tighter checks for skinned shapes (#16), animation leftovers (#70).

## 3. Renderer and world streaming — mostly done

### Cells, terrain and distant land

Done:
- Interior and exterior cells, streaming, grass, terrain, landscape skirts and decals
- Distant LOD (terrain, objects, water, trees, noise, fades)
- Trees to `fTreeLoadDistance`, view distances from the game's inis, a cell's LOD kept until its models are in (#602)
- The world is seen 65 degrees wide at 4:3 as in the original's settings, and the ini's fields of view are honoured

Open:
- Grass placement checks (#122); placed decals (#187); in-game check of skirts and decals (#204)
- The fields of view of the first person arms, the world map and character creation are unverified (#668)
- Large references, fades at the loaded grid, generated-LOD run (#160); strong popping, to compare with the original (#602)
- Snow and moss over objects, shadows, trees in the wind (#516)
- Frame rate in the open world: walking no longer leads where it was timed, only what the view holds is drawn, the HUD only when it changes and a scene at rest is looked over for its assets only in turns, so recording the passes is the largest part of the renderer's left; under vsync on Wayland a heavy frame is drawn ahead, not yet seen on a real screen (#602)
- Hitches on new land: the scene's uploads have a time a frame, far cells come one a frame, and alias fills and the AI's ways through doors are cheap; quest starts (up to about 15 ms), the AI's tick over a new cell's actors, the crosshair's pick and the walk over instances while loading can still hitch (#602)

### Sky, weather and water

Done:
- Sky, weather changes and transitions, rain, snow, fog
- Water: reflections, refraction, the view from under water, flow of streams

Open:
- Moons, lightning, aurora (#32); weather checks (#123); fog edge cases (#23)
- Sun sparkle, off-screen reflections, water meshes as under-water volumes (#204, #226, #293)

### Lighting, materials and effects

Done:
- Alternate textures, environment maps, parallax, skinned actors, faces and skinned banners
- Interior lighting templates, directional ambient, image spaces and the screen effects scripts ask for
- Placed lights with their own radius and fade, flicker and pulse, and emittance colours
- Effect shaders, particles, hit art, glows of weapons, placed effects resting as their behavior graph starts

Open:
- Tint layers on built heads (#92); multilayer parallax and eye reflections (#194); refraction (#40)
- Contrast, HDR, depth of field, exterior cells' image spaces (#421)
- Placed lights' flicker movement, spotlights' field of view (#516)
- Particle colliders, enchant particles over weapons, other effect leftovers (#208, #251)
- Skinned placed models that move (#392); some effect shapes with no texture (#461)

## 4. Simulation — in progress

### Quests and story

Done:
- Quests, stages, aliases (their items and packages), scenes and the story manager
- Main quest mechanics: walk-through doors, force-greets, packages that shout, cast or use weapons, things that break
- Word walls, claw doors, levers, gates, traps, explosions, burning oil
- Bleak Falls Barrow from Farengar's errand to the Dragonstone, tried room by room by console; a learnt word's music (#288)
- Movable statics that animate at a script's word, as the hall that falls in on Helgen's keep (#642)
- The story manager's change of location, sent for the player (#514)
- The story manager hears of kills, assaults, crafting, levels, skills, items, casts, arrests and jail (#516)
- Quest variables in the conditions of perks, spells and story nodes; six more condition functions; random "find matching" aliases (#516)
- Scripts run on items that never lay in the world: crafted, bought, given, as a Hearthfire house part (#516)
- Remarks of bystanders are theirs, not the player's, and not always the same person's (#659)
- A quest's shut-down stage runs whenever it stops, and its registered updates end with it
- Opening: a new game plays to Helgen's keep, by itself as far as the dragon's attack
- Hadvar's side plays from the keep to Riverwood and to Alvor's errand to the Jarl; Ralof's to Gerdur's errand and into her house
- The errand in Whiterun: the news from Helgen opens the gate, Irileth comes with her sword out and the Jarl hears of Riverwood (`MQ102` 110)
- In Dragonsreach the Jarl's reward and Farengar's errand play, from a start set by the console (#288)
- `MQ104` plays from the Jarl's hall to the dragon's soul and the first shout, from a start set by the console; the walk to the tower was not watched (#288)
- `MQ104` ends and `MQ105` plays up High Hrothgar's trials to the horn's objective, from a start set by the console; the etched tablets can be read (#288)
- From the tomb of Ustengrav through the Riverwood inn and Kynesgrove's dragon to `MQ201`'s errand, from starts set by the console (#288)
- The horn's ceremony at High Hrothgar plays to `MQ105`'s end, and `MQ201` from Malborn through the party to the larder, from starts set by the console (#288)

Open:
- `MQ201`'s embassy rooms, dossiers, prisoner and way out are not played; Ustengrav before the tomb is not walked in one run (#288)
- The Greybeards leave High Hrothgar's courtyard only after a minute, unseen: the navmesh does not reach the load door they head for (#288)
- In Helgen's keep Ralof may lose to the archers by the water without end when the player does not fight (#288)
- Main quest after Helgen: package procedures, events and natives still missing (#514)
- Quest item and script rules: line of sight in conditions (#516)
- `SetRace` on actors other than the player; the vampire lord; a beast's howl, power attacks and camera height; vampire feeding and the vampire's own face (#516)
- Story events not sent yet (hellos) (#516)
- `SetStage` does not wait for the stage's fragments to run (#516)
- Restarted quests and run-twice leftovers (#368, #503)
- Changes of location of other actors; story manager quests that start but were not seen to play (#514)
- Bleak Falls Barrow not walked in one run; its boss once slept on after a death reload, not reproduced (#288)

### Papyrus VM and natives

Done:
- All opcodes, scheduler, snapshots
- Actors, references, actor values, outfits, resets, line of sight, camera shake, effects, scripted controls
- What a script places has its scripts at once; `Delete` takes away what was made in game
- Critters appear, fly and swim, and can be caught
- `TranslateTo`, `SplineTranslateTo` and `StopTranslation`, saved, with their events
- Perks add their choices to an activation (#516, #131)
- `OnHit` and `OnMagicEffectApply` for objects that do not break (#516)
- The player's werewolf change by its quest: body, claws, feeding once on a body, the time running out and back; `SetRace` on the player, and deferred kill (#516)

Open:
- Remaining natives, fill types, fragments, condition functions (#47, #55, #274, #448); VM review follow-ups (#45)
- Critters have no wing or fin animation, and fish do not school (#696)
- Actors are not translated, and a water activator that moves (Blindsighted's flood) is not water to swim in (#516)

### Physics

Done:
- Static collision, player, swimming and drowning, clutter, joints, triggers, ragdolls, dropped items, creature hulls, falling damage
- A character the controller holds for good gets out; a person sent elsewhere offstage goes back

Open:
- Skinned constraints and motors (#95); spiders and a few other ragdolls never come to rest, friction combining and top speeds unverified (#602); killmove and ragdoll leftovers (#190)
- Dropped items (#442), falling damage leftovers (#491), collision that is not waited for (#324), player movement (#311)

### Actor animation

Done:
- Behavior graphs for every race, creatures included; first and third person player; furniture and crafting benches
- Root motion for furniture and attacks, walking at the clips' pace, additive clips, head tracking, legs under a guard
- The props of idles in hand: axe, broom, tankard, lute, pickaxe (`ANIO` records)
- Actors on an idle marker play its idles: sweeping, warming hands, reading (#516)
- The view in the opening: the seat turns with the cart, and the executioner's block is seen from the first person camera, Alduin on his tower
- The opening's prisoners stand and walk with their hands bound once off the carts (#642)
- A load on the opening's cart, in any session, rides on to Helgen (#642)

Open:
- Turn and stop root motion, other graph modifiers (#254); flying leftovers (#267); additive and blend checks (#269, #307)
- Small idles while standing and talking, children and the markers they may not use (#516); the 13 props the human `mt_behavior.hkx` does not name (#602); lips of some NPCs, legs when attacking on the move (#602)
- Behavior graphs are not saved: after any load the bound prisoners' hands hang free (#642)

### AI

Done:
- Packages (own, default and quest alias), procedures, sandboxing, followers and their first orders
- Travel through doors and load doors, jumping down ledges, flying dragons, animals that warn or attack
- Roads kept to, and walks to places beyond the loaded cells planned over the navmesh info map
- People of places never visited are where their packages put them; guides wait for the player
- Whoever activates furniture uses it, levers and pull chains apart; sandboxes keep off special furniture when told
- Sandboxes that let sleep send their actor to bed at night, in no one else's bed

Open:
- Lock-door packages, hours, owned beds, saved open doors (#249, #256); actors walk through open door leaves, and what the original does with someone in a swinging door's way is unverified (#602)
- Follower follow-ups (#336); actors swimming (#260, #477); preferred speed (#494)
- Sandboxes take others' chairs and idle markers; one "in cell" uses only those within 128 units (#514)

### Combat

Done:
- Melee, blocking, bows with arrows and quiver, dual wielding, combat styles, killmoves, difficulty, perks
- Two-handed weapons swing at their speed, the dual power attack is three blows, and the inventory fills either hand (#659, #668)
- Detection and sneaking, crime, arrests and jail, death, bleedout, blood on screen, actors and ground
- Sprinting and blocking cost stamina, with a pause when it runs short
- Worn weight and `SpeedMult` slow everybody; the player is staggered as others are
- Fighters turn and face their foe; creatures use the attack that reaches; blows and arrows hit the world
- Arrows stuck in the world are taken back with the activate key
- Weapon skill adds far more to others' blows and arrows than to the player's, and the player's Sneak counts as 10 + 0.4 x skill, by the game's settings
- A fight on sight asks for a free line to the enemy
- The player's critical hits by the weapon and the perks; maces ignore armor, axes cause bleeding, bash perks cast their spell
- A race's attacks put their spells on whoever they hit: diseases and poisons; the power bash
- The player's attacks out of a sprint, with Critical Charge and Great Critical Charge
- Disarm, by the shout and the Disarming Bash: the weapon falls, and its owner takes another
- Block Runner and other perks' graph booleans; Shield Charge's ability and sprint bash
- People on chairs, beds and leaning get up before they draw, by the quick exit where there is one (#659)
- A fighter finds the way between floors whose navmeshes only touch (#659)
- A walk waits for navmesh still being read, as after a load (#459)
- The two of a killmove stay together, and on a house's stairs the victim is set on its step (#659)
- The camera paths film the melee killmoves the player does and those done on it, looking at the body with each shot's own angle, and in first person the view follows the camera bone; `killmove` in the console starts one
- The killmove shots' origin height and the body part they look at are unverified; some face and side shots still cut a head or leave one actor out (#659)
- The dead player falls as a dead actor does, seen from behind, until the load

Open:
- Guards opening the cell door, jail details (#263); blood follow-ups (#351)
- Crime edge cases (#306, #369); detection rules (#131, #493)
- A disarmed NPC does not walk back for its weapon; Shield Charge's knocking down is not checked in play (#516)
- The stamina bar's blink and poise from armor when staggered (#516)
- Ranged, magic, dragon and creature killing blows are not filmed; the death has no slow motion (#642)
- A killmove's victim placed beside a narrow stair still keeps the killer's height (#659)

### Items

Done:
- Pickups, containers, looted bodies, leveled lists, drops, theft, carry weight, quest items
- Barter and vendor lists, lockpicking, pickpocketing, books, item charge and improvement
- Crafting at every bench (smithing, improving, alchemy, enchanting, soul trap)
- Harvesting plants, nests, egg sacs and coin purses, with its look, theft and regrowth
- The player holds a torch: flame, light, sound, and it burns down
- Others take torches out at night outdoors, and a torch bash burns and lights oil
- Scripts give, take and count the very item a reference names

Open:
- Crafting menu 3D preview, smithing confirmations (#173, #264); book and barter follow-ups (#276, #278)
- Others' torches indoors in the dark, weapon racks, harvesting by followers and scripts (#516); lockpicking leftovers (#150)

### Magic

Done:
- Spells, enchantments, staves, poisons, scrolls, potions, resistances, effect scripts, NPC casters
- Shouts (with Whirlwind Sprint), wards, summons, dual casting, ragdoll pushes, projectiles, impacts
- Bound weapons, for their time, gone when put away
- Reanimation: a corpse fights for its caster, then turns to ash
- Invisibility and muffle against detection
- Banishing and commanding summoned creatures
- The player's cast animations in both views; a spell's area spares its caster; the hand beside a spell strikes
- NPCs' and creatures' casts are played by their graphs; casters choose wards, conjurations, cloaks, healing and range by records and style
- Diseases are caught once, resisted and cured; the standing stones' perks, armor spells and Spell Absorption count
- Runes laid by the player and by NPCs: set off by enemies and spells, one a caster, saved
- Runes placed in dungeons (`PGRE`) are drawn, set off once and saved
- Slow Time slows the world, the player less; Spawn Hazard effects leave their hazard

Open:
- Get-up pose matcher, creatures' get-up (#236); detect life and other effects (#129)
- Magic menu follow-ups (#313)
- The Ritual Stone's power, and `IsHostileToActor` in perks and effects (#516)
- Ritual spells' animation, explosions scripts place around their caster (#602)

### Progression

Done:
- Skill experience, levels and level-up, perk trees and their sky, legendary skills, trainers, the tween menu
- Encounter zones, leveled content at the player's level, cells and references resetting with their scripts
- Placed leveled items; a reset puts taken items and locks back; a location is cleared when its bosses are dead

Open:
- Sky's skill order, trainers and zone follow-ups (#200); view inside a perk tree unchecked (#525)
- Cell reset rules (#228); a cell without a marked location still counts as cleared when its hostiles are dead (#516)

### Dialogue

Done:
- Topics, voice lines, lip sync, emotion, subtitles, services, persuade, bribes and intimidate
- Lines heard and read around their speaker, at the reach of their output model
- Backing out of a conversation says its walk-away topic: an arrest left unanswered is resisted
- Greetings, idle chatter, combat and detection barks, scenes (looping lines, repeats, turned heads)
- Which line is said: reset hours and Say Once for each speaker, blocking lines as hellos, exclusive branches
- Talking activators are talked to; objects and markers speak in scenes
- Shout words spoken; remarks on shouts, bumps, drawn bows, swings and shots; fresh bodies found and searched

Open:
- Social conversations, other barks (#234); scene starters and repeat conditions, yield lines (#240, #279)
- A blocking line that saying would use up, or whose script may close its choices, is not called out as a hello (#516)
- `Say` on an object as another actor; hellos of talking activators (#516)
- Remarks on things knocked about, held or stolen from; noises made; bodies dead before a load are not found (#516)

### Survival Mode

Done:
- Needs and their penalties on the HUD, the settings switch, abilities, carry weight, warmth of clothes and fires

Open:
- Warmth in the inventory, levelling only while asleep, other leftovers (#464)

## 5. Audio, UI, saves — in progress

### Audio

Done:
- Decoders, mixer, reverb, ambience, weather, combat music, footsteps, water sounds, voices that wait under menus, doors, containers, fires and other placed loops, weapons drawn, sheathed and swung, the sounds animations name, items picked up, put down, worn, eaten and read, activators, load doors others go through

Open:
- Speaker matrices, HRTF, sound conditions (#163); world sounds still unheard: ingredients eaten, buying and selling, containers others open, loops of things scripts place or move (#516)

### Menus and HUD

Done:
- HUD with compass, message boxes, dialogue, inventory, container and barter with item models
- Magic, favourites, skills, training, sleep and wait menus
- Main menu, loading screens, character creation
- Journal: quests, stats, save and load, settings, controls, help
- Quest and objective messages on the HUD; a first quest is followed by itself
- Console commands on a session: help, state, prid, quest stages and variables, position, actor values, inventory
- Console commands that change the game: additem, equipitem, addspell, setstage, coc, player.moveto, setav, kill, resurrect, unlock, fw
- Console commands for driving a session: set (hour, time scale, days, globals), player.setangle, lookat, activate, ai
- Console commands for playtests: tgm and tcl for the player, near, frames (the last frames' cost and rate), slowdisk
- Playtest recorder: the last minutes of play kept, F10 or `report` writes them with a picture, `skyforge-ctl report` reads them and `skyforge-ctl replay` plays them again; the play before the last death is kept too
- Console: a free camera for pictures (tfc, cam) and a killing blow dealt as the fight's (strike)
- Console socket (`--console-socket`): a program runs console lines, holds keys and mouse buttons, takes pictures and ends the game
- The console in the game (the ~ key): the game's own movie, typed lines run, history, over play, menus and loading
- `skyforge-ctl`: starts the game, drives it over the socket, plays a file of requests and compares pictures
- Mouse wheel, interface translations, mods' menus under a script budget

Open:
- Limited character menu and its sounds, loading screen models (#288); journal leftovers (#284, #320)
- Playtest recorder: keeping it after a crash, a cheaper base save (#657)
- Menu pause leftovers (#322); CLIK keys (#177); controls (#297)
- Console: tai, hud and cull, and the rest of the original's commands; clicking a reference to select it; goals to play toward, replays and rebuilding in place for `skyforge-ctl` (#607)

### Map and travel

Done:
- Map markers and discovery, world and local map, quest targets, the player's marker, fast travel with followers

Open:
- Map clouds and other leftovers (#286, #336); camera tilt differs from the original (#602)

### Saves

Done:
- Own format, quicksave, autosave; AI, physics, ragdolls and sounds restored; fast load swap
- A picture and a card (name, race, level, time played, date) for each save

Open:
- Reading the original's `.ess` (#183); VM snapshot cost and other gaps (#184, #310, #412)

## 6. Optimiser and SKSE

- **Optimiser:** texture recompression works (not checked against popular
  texture mods). Mesh
  optimisation and archive deduplication are not started.
- **SKSE compatibility layer:** not started. Native SKSE plugins are built
  against the original executable's memory layout, so they need a translation
  layer.

## 7. Launcher

`skyforge-launcher` manages instances and mods. Mods are never copied into
Data: the game mounts the instance's merged view directly.

Done:
- Instances, profiles, versioned on-disk format, portable mode
- Mod folders and zip installs, mod and plugin order, Overwrite, MO2 profile import
- Window: instance list, mod and plugin panes with drag-and-drop, conflict view, installs, live game log
- `skyforge-viewer --instance` and `launch`

Open:
- Separators, categories, instance groups and icons, past-run logs (#179)
- Archive lists and encoding (#372); a missing mods folder wipes the mod list (#359)
- Not started: 7z and rar, FOMOD, downloads and Nexus, instance export and import, external tools
