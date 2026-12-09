# UI

Skyrim's menus are Flash movies (`Interface/*.swf`) that the original plays
with Scaleform. Skyforge plays the same files with
[Ruffle](https://ruffle.rs), an open-source Flash player (MIT OR Apache-2.0).

So far five menus run: the HUD, the message box, the dialogue menu (see
[Dialogue](dialogue.md)), and the inventory and container menus (see
[Items](items.md)). The map, the magic menu and the rest are not done.

No Scaleform or Bethesda code is used. The menus' ActionScript interface names
come from public sources: SkyUI's open-source AS2, the SKSE Scaleform docs,
and mods' `UI.Invoke` calls.

## What works

**HUD**

- Compass heading, from the camera yaw.
- Health, magicka and stamina meters, from the runtime's actor values.
- Crosshair and activate prompt.
- `Debug.Notification` lines, and "Iron Sword added" when the player gets
  an item.

**Message box**

- `Debug.MessageBox`, with further boxes queued.
- Answer with the mouse, or with keys: Enter or Space click the focused
  button, Escape the last one, Tab and the arrows move focus.

## Item menus

`inventorymenu.swf` and `containermenu.swf` (`sky_ui::item_menu`). The game
fills them as the original does, through the movies' own functions:

- `SetCategoriesList` with the categories (the container menu's first is the
  container, named after it);
- the item list's `entryList`, then `InvalidateListData`;
- `UpdatePlayerInfo` for the bar and `UpdateItemCardInfo` for the card.

The movies call back with `ItemSelect`, `ItemDrop`, `ItemTransfer`,
`TakeAllItems`, `RequestItemCardInfo` and `CloseMenu`. Keys go to the movie,
so its lists, focus and quantity slider work as in the original. R (drop,
take all) and F (favourite) are the game's.

For these movies `sky-ui` waits for their imports before running them,
defines the imported components' fonts in place of their `gfxfontlib`
imports, and gives `Selection` Scaleform's controller focus groups.

An open item menu takes the input over the dialogue menu. Opening one takes
about 3 ms.

`--no-ui` turns the menus off; notifications and message boxes are then
logged.

## Input routing

An open message box takes the keys it knows and the mouse, then an open item
menu, then the dialogue menu. Other keys are dropped, and movement and look
input are reset.

A key a menu took stays out of the game until it is released, so holding
Escape on the last box does not quit.

## Modded menus

**A menu that a mod replaces does not run by default.** The base game's movie
from `Skyrim - Interface.bsa` runs instead, with a warning.

The reason: some mods' menus rely on Scaleform behaviour Ruffle lacks, and
can hang or exhaust memory. One tested mod's message box allocates gigabytes
within one tick, and Ruffle cannot cap memory or interrupt a running script
from outside.

`--modded-menus` runs them. Even then, a mod's menu that fails to load, or
whose script hits the 50 ms time limit, is swapped for the base game's.

Making modded menus safe by default is tracked in #117.

## How it works

`sky-ui` has no game↔movie API from Ruffle to build on, so it bridges the gap
itself.

- **The bridge.** A small hand-assembled AVM1 action (built from the public
  SWF spec) is injected as the first tag of frame 1, so it runs before the
  movie's own code. It registers callbacks to invoke, get, set and measure
  movie members. Calls from the movie to the game come back through Ruffle's
  ExternalInterface and FSCommand providers.
- **Scaleform extensions.** The menus rely on `_global.gfxExtensions`,
  `Stage.visibleRect` and `safeRect`, and `TextField.numLines` and
  `getLineMetrics`. The bridge sets or polyfills them before frame 1.
- **Fonts.** The menus import fonts from `gfxfontlib.swf`, which the game
  assembles from `Interface/fontconfig.txt`. `sky-ui` builds that stand-in
  from fontconfig and the `fonts_*.swf` libraries, and serves each movie only
  the subset it imports.
- **Drawing.** Ruffle uses the same wgpu version as the renderer and shares
  its device. Each menu is drawn into its own texture and blended over the
  frame with premultiplied alpha.

Menus load independently, so one failing leaves the others up. The crate also
runs headless on Ruffle's null renderer, which is how CI tests it.

Ruffle is not on crates.io. It is pinned to a git revision in
`crates/ui/Cargo.toml`.

## Not done

- The other menus (map, magic, skills, journal, barter, lockpicking, books).
- Button art for the activate prompt.
- `$` translation strings (`Interface/Translations`).
- Returning `Message.Show` answers to Papyrus.
- Measured safe-zone values (the current ones are a guess).

## Tests

```sh
cargo test -p sky-ui --release --test real_data -- --ignored --nocapture
```
