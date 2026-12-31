# Skyforge — independent reimplementation of the Skyrim SE engine

[![CI](https://github.com/Ggargur/skyforge/actions/workflows/ci.yml/badge.svg)](https://github.com/Ggargur/skyforge/actions/workflows/ci.yml)

An open-source Rust engine that runs Skyrim Special Edition using the game data
you own, in the spirit of OpenMW. It is **not** a decompilation: no Bethesda
code is copied, and the project does not disassemble the game's executable.
Behaviour is rebuilt from publicly documented file formats (UESP, xEdit,
nif.xml), from the game's data files, from observing the original game and from
facts that modders have published about the engine. See
[the source policy](docs/clean-room.md).

Skyforge ships no game data. You need a legal copy of Skyrim Special Edition.

## Status

Skyforge is not playable yet. The viewer loads the vanilla masters, streams
interiors and exteriors without loading screens, and runs the game's own
Papyrus scripts, NPC packages, physics, sound and HUD. You can walk through
Skyrim, open doors, talk, fight with sword, shield and bow, pick things up,
loot chests and bodies, steal, use the inventory, trade with merchants, die
and save. There is no
main quest progress yet. The [roadmap](docs/roadmap.md)
has the details.

## Goals

| Goal | How |
|---|---|
| Native Linux + Windows | Pure Rust, no platform-specific code outside `std` and portable crates |
| Mod support | Reads ESM/ESP/ESL, BSA and loose files exactly like the original; SKSE plugins need a translation layer (later phase) |
| No plugin limit | FormIDs are remapped into an internal 32-bit-per-plugin global id space; the 254 full / 4096 light caps do not exist |
| Same gameplay | Formats and record semantics follow the original; optimisations never change observable behaviour |
| Faster loading | Memory-mapped archives, parallel plugin parsing, lazy record decoding, asset streaming instead of load screens |
| Leaner assets | Offline optimiser: BC7 textures, mesh optimisation, deduplicated archives |

## Quick start

```sh
# Linux only: ALSA headers for sound output (Debian/Ubuntu shown)
sudo apt-get install libasound2-dev

cargo run --release -p sky-game --bin skyforge-viewer -- \
    --data "<Skyrim>/Data" --worldspace Tamriel --at 4 -3
```

Leave out `--worldspace` and `--at` to start at the game's main menu.

WASD to walk, hold a mouse button to look, E to activate, F to fly, J for the
journal, Esc to save, load or quit. [Getting started](docs/getting-started.md) covers the requirements,
every flag and every key.

## Documentation

| Page | What it covers |
|---|---|
| [Getting started](docs/getting-started.md) | Requirements, building, running the viewer, flags, controls |
| [Architecture](docs/architecture.md) | The crates, how they depend on each other, threading rules |
| [Rendering](docs/rendering.md) | Renderer, cells, terrain, sky and weather, water, distant LOD, fog |
| [Actors](docs/actors.md) | NPC assembly, faces, skinning, behavior graphs, corpses |
| [Physics](docs/physics.md) | Collision, the player controller, clutter, joints, triggers |
| [Scripting](docs/scripting.md) | Papyrus VM, the game-state runtime, scripts in the viewer, activation |
| [Load doors](docs/load-doors.md) | Travelling between spaces without loading screens |
| [AI](docs/ai.md) | Navmeshes, packages, procedures, furniture, travel between cells |
| [Combat](docs/combat.md) | Actor values, weapons, shields, bows, dual wielding, damage, combat styles, killmoves, ragdolls |
| [Perks, stealth and crime](docs/perks-and-crime.md) | Perk entry points, detection, sneak attacks, bounties, guards and arrests |
| [Progression](docs/progression.md) | Skill experience, levels and level-ups, perk trees and the skills menu, encounter zones and leveled things |
| [Magic](docs/magic.md) | Spells, enchantments, staves, effects on actors, resistances, NPCs that cast |
| [Dialogue](docs/dialogue.md) | Topics, responses, voice lines, the dialogue menu |
| [Crafting](docs/crafting.md) | Smithing and improving, alchemy, enchanting, soul trap |
| [Items](docs/items.md) | Pickups, containers, leveled lists, theft, lockpicking, pickpocketing, carry weight, barter, books, the inventory, container, barter, lockpicking and book menus |
| [Audio](docs/audio.md) | Decoders, mixer, reverb, ambience, weather, music, footsteps |
| [Saves](docs/saves.md) | The save format, what is saved, quicksave and autosave |
| [UI](docs/ui.md) | The vanilla Scaleform menus through Ruffle, interface translations |
| [Optimiser](docs/optimiser.md) | The offline texture optimiser |
| [Launcher](docs/launcher.md) | Instances, profiles, mods and conflicts with `skyforge-launcher` (a window, or commands); starting the game on an instance and watching its log |
| [Testing](docs/testing.md) | Test conventions, real-data tests, CI |
| [Source policy](docs/clean-room.md) | What sources are allowed and why |
| [Roadmap](docs/roadmap.md) | What is done, what is in progress, what is next |

To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Skyforge is not affiliated with or endorsed by Bethesda Softworks or ZeniMax
Media. Skyrim is a trademark of its owner.
