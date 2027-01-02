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
| The main menu: continue, new game, load, quit | nothing but `--data` |
| The opening of a new game | `--new-game` (no cell or worldspace) |
| One mesh | `--mesh meshes/clutter/barrel01.nif` (repeatable) |
| A list of placed meshes | `--instances placed.txt` (one `model-path m0..m15` per line, column-major) |

`--cell` and `--worldspace` load the five masters and the Creation Club plugins of `Skyrim.ccc`, mount archives and loose
files like the game does, and run scripts, AI, physics, sound and the HUD. The
window opens at once; the log prints the time to the first frame and to
everything being resident.

To load mods, pass `--plugins plugins.txt`. Lines starting with `*` are
active, as in the game's own file.

## Controls

The keys are the game's. With `--cell` or `--worldspace` the mouse looks
around: the window takes the pointer while no menu is open, and gives it back
when a menu opens, when the window loses the focus and on exit. Smoke runs
(`--max-frames`, `--screenshot-at`) never take it.

| Key | Action |
|---|---|
| Mouse | Look around |
| Left button | Right hand: attack (held: power attack); a bow draws and a spell or staff charges while held. With the weapons away, draw them |
| Right button | Left hand: block with a shield, a two-handed weapon, or a one-handed weapon and nothing in the left hand; the left weapon or spell otherwise; the left fist with bare hands or beside a spell or staff in the right hand. Block then the left button bashes |
| W A S D | Move |
| Left Shift (hold) | Walk instead of run (run instead of walk with Caps Lock on) |
| Caps Lock | Always run on or off |
| Left Alt (hold) | Sprint |
| C | Auto-move (a forward or back key stops it) |
| Space | Jump |
| Left Ctrl | Start or stop sneaking |
| R | Draw the weapons or put them away |
| E | Activate the reference under the crosshair: pick up an item, open a container or search a body |
| Z | Shout the shout in the voice slot: tap for one word, hold for more |
| F, wheel | First or third person, zoom |
| Tab | Tween menu: Skills, Magic, Items, Map (Map is not done) |
| P | Magic menu: spells, shouts, powers and active effects (see [UI](ui.md#magic-menu)) |
| I | Inventory menu (see [Items](items.md)) |
| Q | Favorites menu (see [UI](ui.md#favourites-menu)); F marks a favorite in the inventory and magic menus |
| 1 to 8 | Hotkeys: equip or use the favorite given that key in the favorites menu |
| / | Skills menu: the skill ring and the perk trees, and the level-up menu when a level waits (see [Progression](progression.md)) |
| F5, F9 | Quicksave, quickload |
| J | Journal, on its quests page (see [UI](ui.md#journal)) |
| Esc | Journal, on its system page: save, load, quit. It waits while a door or a load is under way. Without the menus, twice within 3 seconds quits |
| T | Wait; activating a bed or bedroll sleeps (see [UI](ui.md#sleep-and-wait-menu)) |
| M | Map: read, and does nothing until its menu exists |

What only the viewer has:

| Key | Action |
|---|---|
| F1 | Toggle flying (flying: Space up, Left Ctrl down, Shift or Alt faster) |
| F2 | Toggle a torch light |
| F3 | Change to the next weapon carried, then bare hands |
| F4 | Put the next spell known in the right hand |
| F6 | Power attack at once |
| F7, F8 | With a weapon in each hand: swing both, the dual power attack |
| F10 | Write a playtest report of the last minutes (below) |

### When something goes wrong

The viewer keeps the last few minutes of play by itself. Press **F10** when
you see a bug or a slow place: a report is written and a message says its
name. It works in menus and on the death screen. To add a line of your own,
open the console (~) and type `report the door did not open`.

Reports are folders in `reports`, beside the saves' folder, a few MiB each.
They stay on your machine: nothing is sent anywhere. The newest 20 are kept;
one with your words, or one you renamed, is never removed. Loading a save
starts the recording again, so press F10 before you load.
`skyforge-ctl report <folder>` reads one as text.

### The bindings file

The bindings are read from `interface/controls/pc/controlmap.txt` through the
data and archives, so a mod's loose file wins. Without it, or if it binds
nothing in the game, the built-in defaults (the same as the game's) are used.
The player's own `ControlMap_Custom.txt`, which the game writes beside its
executable, is not read: its format is not documented. The gamepad column is
read and not used.

Menus read the same file: Accept is Activate's key, Cancel the tween menu's
and pause's, the directions the movement keys'; Enter, Space, Escape, Tab,
the arrows and the mouse work as well. In the item menus R and F are the
file's XButton and YButton; in the lockpicking menu the mouse turns the pick
and W, A, S or D the lock.

The `[Controls]` section of the `--ini` file (or of the launcher profile's
INI) gives `fMouseHeadingSensitivity`, `bInvertYValues`,
`bAlwaysRunByDefault` and `fInitialPowerAttackDelay` (the hold that makes a
power attack, 0.3 s).
The game keeps the mouse settings in `SkyrimPrefs.ini`, but only that one file
is read: put the lines in it.

What is changed in the journal's [settings](ui.md#settings) is kept in the
port's own `preferences.txt`, in the folder the launcher keeps
(`~/.local/share/skyforge-launcher` on Linux, `%LOCALAPPDATA%` on Windows);
`--preferences <FILE>` names another. The game's folder and ini files are
never written; `#` lines you add to the file are kept. A run with `--max-frames` or `--screenshot-at` uses no file
unless one is named. The command line wins over the file, the file over the
ini.

## Flags

### What to load

| Flag | Meaning |
|---|---|
| `--data <DIR>` | Skyrim `Data` directory (required). Every `Skyrim - *.bsa` in it is mounted |
| `--new-game` | Start the opening quest (`MQ101`) and go where its script puts the player. Not with `--cell` or `--worldspace` |
| `--cell <EditorID>` | Interior cell to load |
| `--worldspace <EditorID>` | Exterior worldspace to stream |
| `--at <X> <Y>` | Start cell for `--worldspace` |
| `--pos <X> <Y> <Z>` | Start camera position for `--worldspace`, in game units. Its cell is the start cell unless `--at` is given. With `--cell`, where in the cell the player starts |
| `--mesh <PATH>` | Mesh to show at the origin (repeatable) |
| `--instances <FILE>` | Instance list |
| `--plugins <FILE>` | `plugins.txt` with extra plugins |
| `--ini <FILE>` | `Skyrim.ini` whose `sResourceArchiveList` gives the archive order (default: the SSE order), whose `[Controls]` sets the mouse (see [Controls](#controls)), and whose view distances, with those of the `SkyrimPrefs.ini` beside it, set how far LOD, trees and grass are drawn (see [rendering](rendering.md)) |

### World

| Flag | Default | Meaning |
|---|---|---|
| `--grids-to-load <N>` | 5 | Cells per side around the camera (the original's `uGridsToLoad`, odd) |
| `--hour <0-24>` | 8 | Start hour (the original's `GameHour`) |
| `--time-scale <N>` | 20 | Game seconds per real second (the original's `TimeScale`). 0 freezes the clock |
| `--weather <EditorID>` | by chance | Hold this weather, e.g. `SkyrimClear`. Without it the region and climate pick, and it changes over time |
| `--weather-to <EditorID> --weather-at <frame>` | off | Debug: fade to a weather at a frame (`--weather-fast` accelerates it) |
| `--grass-fade-distance <units>` | the ini's, else 7000 | Where grass starts to fade (`fGrassStartFadeDistance`) |
| `--grass-size <units>` | 20 | Grass grid spacing (`iMinGrassSize`) |
| `--fly` | off | Start flying (F1 toggles) |
| `--third-person` | off | Start in third person: the player's body is drawn and the camera sits behind it (F and the mouse wheel switch). First person, with the arms and what they hold drawn, is the default |
| `--race-menu` | off | Open character creation (race, sex, body, head, name) once the world is up ([Character creation](ui.md#character-creation)) |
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
| `--no-shadows` | No shadows of the sun |
| `--no-audio` | No sound device. Sound is still mixed, into nothing |
| `--no-ui` | No HUD or menus. Notifications and message boxes are logged |
| `--no-prefetch` | Load doors fade to black while the destination loads |
| `--no-autosave` | No autosave on load doors |
| `--no-record` | The last minutes of play are not kept; F10 and the console's `report` write nothing |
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
| `--difficulty <LEVEL>` | the settings', else `adept` | `novice`, `apprentice`, `adept`, `expert`, `master` or `legendary` |
| `--give <EDID[:N]>` | none | Put a weapon, armor, ammunition or other item in the inventory (repeatable), e.g. `--give IronArrow:40` or `--give Gold001:100` |
| `--equip <EDID>` | none | Equip it at the start (repeatable). Given first when not carried |
| `--equip-left <EDID>` | none | Equip this one-handed weapon in the left hand at the start. Given first when not carried |
| `--spell <EDID>` | none | Put a spell in the right hand at the start, e.g. `--spell Firebolt`. Learned first when not known. A scroll the player carries (`--give`) works too |
| `--spell-left <EDID>` | none | The same for the left hand |
| `--shout <EDID>` | none | Put a shout in the voice slot at the start with all its words learned and unlocked, e.g. `--shout UnrelentingForceShout` |
| `--perk <EDID>` | none | Give the player a perk at the start (repeatable), e.g. `--perk Backstab` |
| `--bounty <FACTION:GOLD>` | none | Start with a bounty (repeatable), e.g. `--bounty CrimeFactionWhiterun:40` |

`--give`, `--equip` and `--spell` give the player gear and spells at the start;
F3, F4, the inventory menu and the magic menu change them. See [Magic](magic.md). Left Ctrl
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
| `--journal-at <N>`, `--pause-at <N>` | Open the journal (J) on its quests page, or (Escape) on its system page, at frame N |
| `--train-with <FORM ID>` | Open the training menu with this trainer (an actor reference, e.g. Faendal `0001348c`) once scripts and menus are up |
| `--player-xp <XP>` | Give the player this much experience at the start |
| `--player-level <N>` | Start the player at level N |
| `--open-container <FORM ID>` | Open the container menu on this reference (a chest or a body) once scripts and menus are up |
| `--lockpick <FORM ID>` | Activate this locked door or container once scripts and menus are up: its key opens it, or the lockpicking menu (`--give Lockpick:5` gives picks) |
| `--fast-travel <FORM ID>` | [Fast travel](ui.md#fast-travel) to this map marker once scripts are up and the player stands, discovering it first (Riverwood's is `000162a4`) |
| `--pickpocket <FORM ID>` | Pickpocket this actor reference once scripts and menus are up |
| `--barter-with <FORM ID>` | Open the barter menu with this vendor (an actor reference, e.g. Belethor `0001a672`) once scripts and menus are up |
| `--act <FRAME:ACT>` | Have the player act at a frame (repeatable): `attack`, `power`, `left`, `dual` and `dualpower` (with a weapon in each hand), `block`, `unblock`, `draw`, `loose`, `weapon`, `face` (turn to the nearest actor fighting the player, else to `--meet-ref`), `provoke` (the nearest armed actor attacks the player), `meet` (the player is put `--meet-distance` units, 200 by default, from the nearest armed actor), `torch` (F2), `cast` and `release` (the right hand's spell or the staff), `castleft` and `releaseleft`, `spell` (the next spell known), `sneak` (the left Ctrl key), `behind` (the player is put `--meet-distance` units behind the nearest armed actor), `ready` (R), `walk` (Caps Lock), `forward` and `sprint` (hold W, with left Alt), `stop` (let go of the movement keys), `jump`, `view` (F), `shout` and `shoutrelease` (Z), or the attack buttons `right`, `rightup`, `lefthand`, `lefthandup` and `letgo` (let go of both without swinging) |
| `--meet-ref <FORM ID>` | Have `meet`, `provoke` and `behind` pick this actor reference (hex) instead of the nearest armed one; `meet` finds its corpse too |
| `--fly-actor <FORM ID>` | Have this placed actor (hex) take off and circle over where it stands, once the AI runs it; its race must fly (a dragon). `--cell aaaMarkers --fly-actor 10fe97` is the vanilla test cell's dragon, see [AI](ai.md#flying) |
| `--fly-fight` | With `--fly-actor`: the actor fights the player instead of circling; its fight flies it (it circles, hovers, dives and lands to fight on foot, by its combat style's flight data), see [AI](ai.md#flying) |
| `--favorites-at <FRAME>` | Open the favorites menu at a frame, as Q does |
| `--wait-at <FRAME>` | Open the wait menu at a frame, as T does |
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

#### Where a frame goes

A run that ends at `--max-frames` prints, for its last 300 frames, the mean, median and worst of each part of the
frame in milliseconds: AI walking (moving bodies), the rest of the AI (packages, paths, graphs, senses), scripts,
animation (posing and the player's body), scene upload, draw planning, recording, the HUD, the display wait (the
swap chain, the present, the time between frames under vsync and, with `--no-vsync`, the wait for the GPU) and
`other`, what none of these covers. The worst of each part is its own frame, so the worst row does not add up.

Under vsync on Wayland the window asks for the compositor's frame callback with each present, and the next picture is
presented when it comes; a window the compositor does not show is asked nothing, and the game ticks without presenting.
A frame's work starts with the callback, and a light one is done well before the next refresh. Work that takes 80 % of
a refresh or more (70 % once it has; ours, from timings on a test compositor) would miss that refresh and cost two:
then the next frame is drawn right after a present and its picture kept for the callback
(`crates/game/src/frame_pace.rs`). The frame rate then follows the work; work of between 70 % of a refresh and the
whole of it is shown a refresh later than it could be if the compositor would still have taken it in time. Where the
compositor does not say which screen the window is on, the rate all screens share counts, and with screens of different
rates nothing is drawn ahead. Only the frame thread's work counts: a frame that is heavy on the GPU alone is not
drawn ahead. `--no-vsync` draws nothing ahead, and on Wayland is still held to the frame callbacks.

To time a change, build both binaries, run with `--no-vsync` on X11 (`WAYLAND_DISPLAY=`), close any box that
pauses the game (in a new exterior game the Survival box comes up once the scripts are running, at no fixed frame: repeat
`--ui-key-at <N>:enter` until one press lands, and look at the screenshot), and run the two
alternately, three times each, noting the machine's load beside each run:

```sh
skyforge-viewer --data "$SKYRIM_DATA" --worldspace Tamriel --at 4 -4 --look 90 0 --no-vsync \
  --ui-key-at 800:enter --ui-key-at 1600:enter --ui-key-at 2400:enter \
  --no-audio --save-dir /some/empty/folder --max-frames 3200
```
