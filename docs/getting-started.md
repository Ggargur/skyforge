# Getting started

## Requirements

- **Skyrim Special Edition**, installed. Skyforge reads its `Data` directory
  and never modifies it.
- **Rust**, stable. The UI crate's dependency (Ruffle) needs Rust 1.100 or
  newer.
- **A GPU with Vulkan** (Linux, Windows) or **DX12** (Windows).
- **Linux only: ALSA headers**, because the sound output (cpal) links ALSA:

  | Distribution | Package |
  |---|---|
  | Debian, Ubuntu | `libasound2-dev` |
  | Arch | `alsa-lib` |
  | Fedora | `alsa-lib-devel` |

## Building

```sh
cargo build --release -p sky-game
```

The first build takes a few minutes; Ruffle alone is about one.

To build without a sound device at all (no ALSA needed):

```sh
cargo build --release -p sky-game --no-default-features
```

The viewer then mixes sound into a null backend, as it does with `--no-audio`
or when the device fails to open.

## Running the viewer

Every command below starts with:

```sh
cargo run --release -p sky-game --bin skyforge-viewer -- --data "<Skyrim>/Data"
```

Add one of these to choose what to load:

| You want | Add |
|---|---|
| An exterior | `--worldspace Tamriel --at 4 -3` |
| An interior | `--cell WhiterunBanneredMare` |
| One mesh | `--mesh meshes/clutter/barrel01.nif` (repeatable) |
| A list of placed meshes | `--instances placed.txt` (one `model-path m0..m15` per line, column-major) |

`--cell` and `--worldspace` load the five masters and the Creation Club plugins of `Skyrim.ccc`, mount archives and loose
files like the game does, and run scripts, AI, physics, sound and the HUD. The
window opens at once; the log prints the time to the first frame and to
everything being resident.

To load mods, pass `--plugins plugins.txt`. Lines starting with `*` are
active, as in the game's own file.

## Controls

| Key | Action |
|---|---|
| W A S D | Move |
| Mouse button (hold) | Look around |
| Space | Jump (flying: go up) |
| C or Left Ctrl | Flying: go down |
| Left Ctrl | Walking: start or stop sneaking |
| Shift | Sprint (flying: faster) |
| N | Toggle flying |
| F | First or third person |
| H | Draw the weapons or put them away |
| Caps Lock | Walk instead of running, or run again |
| E | Activate the reference under the crosshair: pick up an item, open a container or search a body |
| I | Open or close the inventory menu (see [Items](items.md)) |
| K | Open the skills menu directly: the skill ring and the perk trees, and the level-up menu when a level waits (see [Progression](progression.md)) |
| Tab | Open the tween menu: Skills, Magic, Items, Map (Magic opens the inventory and Map is not done) |
| R | Attack the actor in front. With a bow: hold to draw, let go to shoot |
| T | Power attack |
| Q (hold) | Block. R while blocking is a bash |
| X | Change to the next weapon carried (then bare hands) |
| P | Put the next spell known in the right hand; R then casts it (hold to charge, let go to cast) |
| Z | Shout the shout in the voice slot: tap for one word, hold for more |
| L | Toggle a torch light |
| F5 | Quicksave |
| F9 | Quickload |
| Esc | Quit |

When a message box is open it takes Enter, Space, Escape, Tab, the arrows and
the mouse.

## Flags

### What to load

| Flag | Meaning |
|---|---|
| `--data <DIR>` | Skyrim `Data` directory (required). Every `Skyrim - *.bsa` in it is mounted |
| `--cell <EditorID>` | Interior cell to load |
| `--worldspace <EditorID>` | Exterior worldspace to stream |
| `--at <X> <Y>` | Start cell for `--worldspace` |
| `--pos <X> <Y> <Z>` | Start camera position for `--worldspace`, in game units. Its cell is the start cell unless `--at` is given. With `--cell`, where in the cell the player starts |
| `--mesh <PATH>` | Mesh to show at the origin (repeatable) |
| `--instances <FILE>` | Instance list |
| `--plugins <FILE>` | `plugins.txt` with extra plugins |
| `--ini <FILE>` | `Skyrim.ini` whose `sResourceArchiveList` gives the archive order. Default: the SSE order |

### World

| Flag | Default | Meaning |
|---|---|---|
| `--grids-to-load <N>` | 5 | Cells per side around the camera (the original's `uGridsToLoad`, odd) |
| `--hour <0-24>` | 8 | Start hour (the original's `GameHour`) |
| `--time-scale <N>` | 20 | Game seconds per real second (the original's `TimeScale`). 0 freezes the clock |
| `--weather <EditorID>` | by chance | Hold this weather, e.g. `SkyrimClear`. Without it the region and climate pick, and it changes over time |
| `--weather-to <EditorID> --weather-at <frame>` | off | Debug: fade to a weather at a frame (`--weather-fast` accelerates it) |
| `--grass-fade-distance <units>` | 7000 | Where grass starts to fade (`fGrassStartFadeDistance`) |
| `--grass-size <units>` | 20 | Grass grid spacing (`iMinGrassSize`) |
| `--fly` | off | Start flying |
| `--third-person` | off | Start in third person: the player's body is drawn and the camera sits behind it (F and the mouse wheel switch). First person, with the arms and what they hold drawn, is the default |
| `--camera-zoom <Z>` | 0.5 | The third-person camera's zoom at the start: 0 nearest, 1 farthest (the mouse wheel changes it) |
| `--sit <FORMID>` | none | Take a marker of this furniture reference (a chair, a bed, a woodchopping block; 0: the nearest chair) once its cell's furniture is known; moving gets up |
| `--threads <N>` | 4 | Loader threads per asset kind |

### Turning systems off

| Flag | Effect |
|---|---|
| `--no-scripts` | No Papyrus. References show by their record flags only |
| `--no-ai` | NPCs stand where their records place them |
| `--no-lod` | Nothing is drawn beyond the loaded cells |
| `--no-grass` | No grass on the landscape |
| `--no-audio` | No sound device. Sound is still mixed, into nothing |
| `--no-ui` | No HUD or menus. Notifications and message boxes are logged |
| `--no-prefetch` | Load doors fade to black while the destination loads |
| `--no-autosave` | No autosave on load doors |
| `--no-nif-water` | Hide stream and pool meshes |

### Opt-in

| Flag | Effect |
|---|---|
| `--linear-lighting` | Shade in linear space. Not how the original looks |
| `--no-modded-menus` | Run the base game's menus where mods replace them (mods' menus run by default, under a script budget; see [UI](ui.md#modded-menus)) |
| `--interior-water-planes` | Draw the flagged interiors' water plane. See [Rendering](rendering.md#water) |
| `--draw-effects` | Debug: draw the effect shapes of placed references and actors still, and turn off their playback (fires, torches and glows play as effects by default; spell art is drawn either way) |

### Fights

| Flag | Default | Meaning |
|---|---|---|
| `--difficulty <LEVEL>` | `adept` | `novice`, `apprentice`, `adept`, `expert`, `master` or `legendary` |
| `--give <EDID[:N]>` | none | Put a weapon, armor, ammunition or other item in the inventory (repeatable), e.g. `--give IronArrow:40` or `--give Gold001:100` |
| `--equip <EDID>` | none | Equip it at the start (repeatable). Given first when not carried |
| `--equip-left <EDID>` | none | Equip this one-handed weapon in the left hand at the start. Given first when not carried |
| `--spell <EDID>` | none | Put a spell in the right hand at the start, e.g. `--spell Firebolt`. Learned first when not known. A scroll the player carries (`--give`) works too |
| `--spell-left <EDID>` | none | The same for the left hand |
| `--shout <EDID>` | none | Put a shout in the voice slot at the start with all its words learned and unlocked, e.g. `--shout UnrelentingForceShout` |
| `--perk <EDID>` | none | Give the player a perk at the start (repeatable), e.g. `--perk Backstab` |
| `--bounty <FACTION:GOLD>` | none | Start with a bounty (repeatable), e.g. `--bounty CrimeFactionWhiterun:40` |

There is no inventory menu yet: `--give`, `--equip`, `--spell`, X and P are how
the player gets and changes gear and spells. See [Magic](magic.md). Left Ctrl
sneaks. See [Perks, stealth and crime](perks-and-crime.md). E on a body takes back the arrows stuck in it.

### Saves

| Flag | Default | Meaning |
|---|---|---|
| `--save-dir <DIR>` | `saves` | Where quicksaves and autosaves go |

### Timing and smoke runs

| Flag | Meaning |
|---|---|
| `--max-frames <N>` | Exit after N presented frames |
| `--papyrus-log <FILE>` | Write every Papyrus log entry to a file |
| `--quicksave-at <N>` | Press F5 at frame N |
| `--quickload-at <N>` | Press F9 at frame N |
| `--door-at <N>` | Go through the nearest load door at frame N |
| `--ui-message <TEXT>` | Show a message box once the menus are up |
| `--talk-to <FORM ID>` | Talk to this actor reference (hex, as the log's `activate` lines show it) once scripts and menus are up |
| `--talk-topic <N>` | With `--talk-to`: choose topic N (from 0) the first time the list shows |
| `--inventory-at <N>` | Open the inventory menu at frame N, on its item list |
| `--skills-at <N>` | Open the skills menu at frame N (the level-up menu first when one waits) |
| `--tween-at <N>` | Open the tween menu (Tab) at frame N |
| `--train-with <FORM ID>` | Open the training menu with this trainer (an actor reference, e.g. Faendal `0001348c`) once scripts and menus are up |
| `--player-xp <XP>` | Give the player this much experience at the start |
| `--player-level <N>` | Start the player at level N |
| `--open-container <FORM ID>` | Open the container menu on this reference (a chest or a body) once scripts and menus are up |
| `--lockpick <FORM ID>` | Activate this locked door or container once scripts and menus are up: its key opens it, or the lockpicking menu (`--give Lockpick:5` gives picks) |
| `--pickpocket <FORM ID>` | Pickpocket this actor reference once scripts and menus are up |
| `--barter-with <FORM ID>` | Open the barter menu with this vendor (an actor reference, e.g. Belethor `0001a672`) once scripts and menus are up |
| `--act <FRAME:ACT>` | Have the player act at a frame (repeatable): `attack`, `power`, `left`, `dual` and `dualpower` (with a weapon in each hand), `block`, `unblock`, `draw`, `loose`, `weapon`, `face` (turn to the nearest actor fighting the player, else to `--meet-ref`), `provoke` (the nearest armed actor attacks the player), `meet` (the player is put `--meet-distance` units, 200 by default, from the nearest armed actor), `torch` (the L key), `cast` and `release` (the right hand's spell or the staff), `castleft` and `releaseleft`, `spell` (the next spell known), `sneak` (the left Ctrl key), `behind` (the player is put `--meet-distance` units behind the nearest armed actor), `ready` (H), `walk` (Caps Lock), `forward` and `sprint` (hold W, with Shift), `stop` (let go of the movement keys), `jump`, `view` (F), or `shout` and `shoutrelease` (Z) |
| `--meet-ref <FORM ID>` | Have `meet`, `provoke` and `behind` pick this actor reference (hex) instead of the nearest armed one; `meet` finds its corpse too |
| `--fly-actor <FORM ID>` | Have this placed actor (hex) take off and circle over where it stands, once the AI runs it; its race must fly (a dragon). `--cell aaaMarkers --fly-actor 10fe97` is the vanilla test cell's dragon, see [AI](ai.md#flying) |
| `--fly-fight` | With `--fly-actor`: the actor fights the player instead of circling; its fight flies it (it circles, hovers, dives and lands to fight on foot, by its combat style's flight data), see [AI](ai.md#flying) |
| `--screenshot-at <N>` | Write frame N to `--screenshot` |
| `--screenshot <FILE>` | PNG file for `--screenshot-at` |

These flags play the player: a scripted input presses the keys (F5, F9, I, K,
the acts, menu keys) at the frame numbers, counted as `--screenshot-at` and
`--max-frames` count them, and does the rest (`--give`, `--open-container`,
`--talk-to`) once the scripts and the menus it needs are up. A flag that needs
them waits for them; a frame number reached earlier fires on the first frame
that can.

On exit the viewer prints a summary: script time per frame, cells and
references handled, Papyrus errors, unbound natives that scripts called, and
the audio, AI and UI cost.

`skyforge-viewer --help` always has the current list.
