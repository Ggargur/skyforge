# Launcher

`skyforge-launcher` manages instances, profiles and mods, and starts
Skyforge on them. Mod handling follows Mod Organizer 2; instances follow
Prism Launcher. No code from either is used (see
[clean-room policy](clean-room.md)); behaviour comes from their public
documentation.

Mods are never copied or linked into the game's `Data` folder. Skyforge owns
its virtual filesystem, so the game mounts the instance's merged view
directly and switching instance or profile needs no deploy step.

`skyforge-launcher` with no command opens the launcher window; with a
command it is a command-line tool. Both work on the same files through the
same library, so either can be used at any time.

## Concepts

| Term | Meaning |
|---|---|
| Instance | One isolated setup: the game's Data folder (only read), a mods folder, an Overwrite folder, profiles, saves, INIs and launch options |
| Profile | Inside an instance: the mod list (order and enabled flags), the plugin list, and whether saves and INIs are the profile's own |
| Mod | A folder in the mods folder, laid out like `Data` |
| Overwrite | A folder above every mod for files that tools write |

## Where instances live

The launcher's data folder holds `instances/<name>/`. It is, in order:

1. `--home <dir>` on the command line;
2. the `SKYFORGE_LAUNCHER_HOME` environment variable;
3. the folder of the launcher binary, when a file named `portable.txt` is
   next to it (portable mode);
4. the per-user data folder: `$XDG_DATA_HOME/skyforge-launcher` (default
   `~/.local/share/skyforge-launcher`) on Linux, `%LOCALAPPDATA%\skyforge-launcher`
   on Windows, `~/Library/Application Support/skyforge-launcher` on macOS.

Instance, profile and mod names are folder names, so they must be valid on
Linux and Windows alike: no `< > : " / \ | ? *`, no leading or trailing
space, no trailing dot, not starting with `.`, not a Windows device name
such as `CON` or `COM1`, at most 128 characters. Names are unique ignoring
case.

## Instance folder

```text
instances/<name>/
  instance.toml
  mods/<mod>/...              mods (unless mods_dir points elsewhere)
  overwrite/
  profiles/<profile>/profile.toml
  profiles/<profile>/saves/   saves, when the profile has local saves
  profiles/<profile>/ini/     INIs, when the profile has local INIs
  saves/                      saves otherwise
  ini/                        INIs otherwise
```

## File format

Both files are TOML. Every file starts with `format_version`.

- The launcher writes version 1.
- A file with a newer version is refused with an error naming the file and
  both versions. It is never misread or rewritten.
- A missing or non-integer version, invalid TOML, or a missing required key
  is reported as a malformed file. Nothing panics.
- Unknown keys of a known version are ignored, so a newer launcher can add
  optional keys without breaking older ones.
- Writes are atomic: a temporary file in the same folder is written, synced
  and renamed over the old one.

### `instance.toml`

```toml
format_version = 1
game_data = "/home/me/.local/share/Steam/steamapps/common/Skyrim Special Edition/Data"
default_profile = "Default"
# Optional. Relative paths are relative to the instance folder. Folders
# given on the command line (--data, --home, the MO2 profile) are made
# absolute before they are saved, so they work from any folder.
# mods_dir = "mods"
# overwrite_dir = "overwrite"

[launch]
# Optional: the program to run. Default: skyforge-viewer next to the
# launcher, or the SKYFORGE_VIEWER environment variable, or PATH.
# executable = "/opt/skyforge/skyforge-viewer"
args = ["--worldspace", "Tamriel", "--at", "4", "-3", "--no-lod"]

[launch.env]
RUST_LOG = "info"
```

| Key | Required | Meaning |
|---|---|---|
| `format_version` | yes | Format version, 1 |
| `game_data` | yes | The game's `Data` folder. Only read |
| `default_profile` | no, `Default` | Profile used when none is named |
| `mods_dir` | no, `mods` | Mods folder |
| `overwrite_dir` | no, `overwrite` | Overwrite folder |
| `launch.executable` | no | Program `launch` runs |
| `launch.args` | no, empty | Arguments after `--instance` and `--profile` |
| `launch.env` | no, empty | Environment variables for the run |

The instance's name is its folder name; it is not stored in the file.

### `profile.toml`

```toml
format_version = 1
local_saves = false
local_inis = false

# Lowest priority first: a later mod's files win.
[[mods]]
name = "Unofficial Patch"
enabled = true

[[mods]]
name = "Better Textures"
enabled = false

# Load order. The five official masters always load first.
[[plugins]]
name = "unofficial skyrim special edition patch.esp"
enabled = true
```

| Key | Default | Meaning |
|---|---|---|
| `local_saves` | false | Saves go to the profile's `saves/` instead of the instance's |
| `local_inis` | false | INIs come from the profile's `ini/` instead of the instance's |
| `mods` | empty | Mods, lowest priority first, each with `name` and `enabled` |
| `plugins` | empty | Plugins in load order, each with `name` and `enabled` |

A mod folder that the profile does not list counts as disabled, at the top
priority. A listed mod whose folder is gone is skipped with a warning.

## The merged view

`Instance::resolve` turns an instance and profile into the game's view:

1. **Loose roots**, lowest priority first: the game's Data folder, each
   enabled mod in priority order, Overwrite. A file in a later root wins.
2. **The top level of Data** is merged the same way. Plugins and archives
   are looked up there, ignoring case: a mod that ships `Foo.bsa` replaces
   a lower `Foo.bsa`.
3. **Plugins:** the five official masters, then the Creation Club plugins
   that `Skyrim.ccc` (in the game folder, beside Data) lists and some root
   provides, in its order, then the profile's enabled
   plugins that some root provides, in the profile's order. Masters sort
   before other plugins, as in the original game.
4. **Archives:** the vanilla archive list (from `sResourceArchiveList` and
   `sResourceArchiveList2` of `Skyrim.ini` in the INI folder, or the SSE
   defaults), then each loaded plugin's `<Plugin>.bsa` and
   `<Plugin> - Textures.bsa`, in load order. An archive whose plugin is not
   loaded is not mounted.
5. **Loose files beat archives**, whatever the mod priority, as in the
   original game. Among archives, the later one wins.

The game and the launcher build this view with the same code
(`sky_vfs::DataView` and `VfsBuilder`). The conflict view lists the
providers from the same scan the game's index is built from, so what the
launcher shows is what the game loads.

## Starting the game on an instance

```sh
skyforge-launcher launch Main --profile Survival -- --fly
# runs: skyforge-viewer --instance <instance folder> --profile Survival <launch.args> --fly
```

The viewer can also be started directly:

```sh
skyforge-viewer --instance Main [--profile Survival] --worldspace Tamriel
skyforge-viewer --instance /path/to/instances/Main --cell WhiterunBanneredMare
```

`--instance` takes a name or the instance folder, and replaces `--data` and
`--plugins`. `--ini` still overrides the instance's INI, and `--save-dir`
the instance's saves folder. Without `--instance` nothing changes.

## The window

```sh
skyforge-launcher                    # the instance list
skyforge-launcher --open Main        # straight into instance Main
skyforge-launcher --home ~/skyforge  # another data folder (as for commands)
```

The window is built with egui (eframe, wgpu renderer). It runs on Wayland
and X11 on Linux and on Windows. Builds without it:
`cargo build -p sky-launcher --no-default-features` gives a launcher with
only the commands; starting it without a command then prints the help and
exits with code 2.

### Instance list

Instances are tiles, Prism Launcher style: name, mods enabled of mods
installed, profile count and the Data folder (red when the folder is
missing). A broken instance shows its error. Click selects, double-click
opens. The panel on the right acts on the selected instance:

| Button | What it does |
|---|---|
| Launch | Starts the game on the default profile; see [Running the game](#running-the-game) |
| Mods and plugins | Opens the instance view |
| Settings… | Data folder, default profile, program, arguments (one per line) and environment variables (`KEY=VALUE` per line, `#` comments allowed). A bad line keeps the dialog open with the reason. A bare program name is looked up on `PATH`; anything else is saved absolute |
| Clone…, Rename…, Delete… | As the commands. Names are checked as you type; a running instance cannot be renamed or deleted |
| Open folder | Opens the instance folder in the file manager |

"New instance…" asks for a name and the game's Data folder (typed, or with
"Browse…").

### Instance view

Mod Organizer 2 style:

- **Mods** (left): lowest priority at the top, as in MO2; a mod lower in the
  list wins its files. Drag a row by any part of it and drop it between two
  rows to change its priority; the line shows where it lands. The checkbox
  enables it. The filter box narrows the list (every word must match);
  dragging is off while filtering. The right-click menu enables or
  disables, moves to the top or bottom priority, shows conflicts, opens the
  folder, or removes the mod (its folder is deleted and every profile stops
  listing it). The Conflicts column shows files won (`+`) and lost (`-`),
  or `redundant` when every file is overridden. **Overwrite** is the last
  row, above every mod, with its file count.
- **Plugins** (right): the load order with each plugin's index as the
  original game numbers it (`00`… for full plugins, `FE:000`… for light
  ones), type (ESM, ESP, ESL), and the mod that provides it. Plugins that
  are not loaded follow, greyed. A plugin with a missing or misordered
  master, or a header that cannot be read, is shown in the warning colour
  on a tinted row; the tooltip says why. Drag rows to reorder; the five official masters
  and the Creation Club plugins of `Skyrim.ccc` stay first and cannot be
  moved or disabled. Masters always load before other
  plugins, as in the game, so an ESP dropped above an ESM settles below it.
- **Conflicts** (right, second tab): for the selected mod (or `<Data>` and
  `<Overwrite>`, from the list at the top), the files it wins and loses,
  and to or over whom, loose or from which archive. The lists come from the
  same scan the game's file index is built from. Double-clicking a mod opens
  this tab.
- **Profile**: switch profiles in the top bar, or create one (empty or a
  copy of the current one).
- **Install mod…**: a folder or a `.zip` (typed, or with "Archive…" and
  "Folder…"), an optional name, whether to enable it in the current
  profile, replace a mod of the same name, or ignore a FOMOD installer. It
  installs as `mod install` does, with a progress bar.

Every change is saved at once to `profile.toml`, so the CLI and the game
see it.

### Responsiveness

Installs, uninstalls, the plugin view and the conflict scan run on worker
threads; the status bar shows what is running and for how long. The
conflict scan reads every loose file and archive of the merged view (about
170 000 paths for the original game with the Creation Club content, about a
second in a debug build) and is redone after each change. A burst of
changes costs one more scan, not one per change. While an install or
uninstall runs, the mod and plugin lists are locked.

### Running the game

Launch starts the same command as `skyforge-launcher launch` (the
instance's program and arguments, with `--instance` and `--profile`).
Standard output and error go straight to `logs/latest.log` in the
instance folder (replaced on each run), and the log panel at the bottom
follows that file, live, with errors and warnings coloured. The panel can
copy the whole log, stop the game, and open the log folder. It keeps the
last 100 000 lines, and splits a line longer than 64 KiB; the file keeps
everything as written.

The game does not depend on the launcher: closing the launcher window
leaves a running game running, still writing to `latest.log`. While a game
started from an instance runs, that instance cannot be renamed or deleted
and its mods cannot be installed or removed.

### Screenshots

`skyforge-launcher [--open <instance>] --screenshot shot.png` saves the
window as a PNG once background work has settled, then closes. It is meant
for bug reports and tests.

## Commands

`skyforge-launcher --help` and `<command> --help` list every option.

| Command | What it does |
|---|---|
| `instance create <name> --data <Data>` | New instance over the game's Data folder, with an empty `Default` profile |
| `instance list` | Instances and their Data folders; broken ones are listed with the error |
| `instance show <name>` | Settings |
| `instance clone <from> <to>` | Copy, mods included. An outside `mods_dir` is shared, not copied |
| `instance rename <from> <to>` | Rename |
| `instance delete <name> --yes` | Delete the instance folder. The game's Data and an outside mods folder are not touched |
| `instance set <name> ...` | `--data`, `--default-profile`, `--executable`, `--clear-executable`, `--arg=<a>` (repeatable), `--clear-args`, `--env K=V`, `--unset-env K` |
| `profile create <instance> <name> [--from <p>]` | New profile, empty or a copy |
| `profile list <instance>` | Profiles |
| `mod list <instance>` | Mods by priority, `+` enabled |
| `mod install <instance> <folder or .zip>` | Install; see below |
| `mod remove <instance> <mod> --yes` | Uninstall: delete the mod's folder and drop it from every profile |
| `mod enable` / `mod disable <instance> <mod>` | Toggle a mod |
| `mod order <instance> <mod> <priority>` | Move a mod; 0 is the lowest |
| `plugins <instance>` | Load order with ESM/ESP/ESL flags (`=` loaded whatever the profile says: masters and Creation Club plugins; `*` loaded by the profile), which mod provides each plugin, unloaded plugins, missing and misordered masters (exit code 2 when there are master problems) |
| `plugin enable` / `plugin disable <instance> <plugin>` | Toggle a plugin |
| `plugin order <instance> <plugin> <position>` | Move a plugin in the profile's list |
| `conflicts <instance> [--mod <m>] [--files]` | Per mod: files provided, won and lost. `--files` lists each file with the winner or the losers, and whether a loose file or which archive |
| `launch <instance> [--dry-run] [-- <args>]` | Start Skyforge; `--dry-run` prints the command |
| `import-mo2 <profile folder> --name <n> [--data <Data>] [--copy]` | Import an MO2 profile; see below |

Commands that take a profile accept `--profile <p>`; the default is the
instance's default profile.

## Installing mods

`mod install` takes a folder or a `.zip` archive. The mod's name is the
folder name or the archive's file stem unless `--name` is given.

- The data root is found the way mods are usually packed: the top itself if
  it has `meshes`, `textures`, plugins or archives and the like; else a
  `Data` subfolder; else the only subfolder. Up to four levels deep.
- The mod is staged in a hidden folder in the mods folder and renamed into
  place, so a failed install leaves nothing behind.
- An existing mod of the same name is an error unless `--replace`. If the
  new copy cannot be moved in, the old one is put back.
- Zip entries that would land outside the mod (`..`, absolute paths, drive
  letters) fail the install. `\` and `/` both separate folders. On Windows,
  entries named after devices (`CON`, `aux.txt`) or ending in `.` or a space
  fail it too.
- Entries are streamed to disk, never held in memory whole. An entry that
  decompresses to more than the size the archive declares fails the
  install.
- A mod with a FOMOD installer (`fomod/ModuleConfig.xml`) is refused until
  the FOMOD wizard exists; `--ignore-fomod` installs the files as they are.
- The mod is added to every profile at the top priority. In the chosen
  profile (`--profile`, default the instance's) it is enabled with its
  plugins; elsewhere it is disabled. `--disabled` enables it nowhere.

7z and rar archives come with the FOMOD work.

## Importing from Mod Organizer 2

`import-mo2 <MO2>/profiles/<profile> --name <instance>` creates an instance
with one profile of the same name:

- `modlist.txt` gives the mods. MO2 lists the highest priority first, with
  `+` enabled, `-` disabled and `*` unmanaged (DLC and the like). Unmanaged
  entries and separators (`..._separator`) are skipped. Mods whose folder is
  missing are reported and skipped.
- `loadorder.txt` gives the plugin order and `plugins.txt` the active
  plugins (`*Name`).
- `settings.ini` in the profile: with `LocalSettings=true` the profile's
  `Skyrim.ini`, `SkyrimPrefs.ini` and `SkyrimCustom.ini` are copied into the
  profile's INI folder; with `LocalSaves=true` its `saves/` are copied.
- The game's Data folder comes from `gamePath` in `ModOrganizer.ini` when it
  exists on this machine, else `--data` is needed.
- By default the instance uses MO2's mods and Overwrite folders in place
  (`base_directory`, `mod_directory` and `overwrite_directory` from the
  `[Settings]` section of `ModOrganizer.ini` are honoured; `gamePath` is
  read from `[General]`). `--copy` copies them into the instance instead.

## Not done yet

- In the window: separators, categories and notes for mods; groups and
  icons for instances; a log viewer for past runs (only `latest.log` is
  kept).
- 7z and rar, FOMOD, downloads, Nexus.
- Instance export and import, Wabbajack-style modlists.
- Running external tools on the merged view.
