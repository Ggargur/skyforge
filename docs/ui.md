# UI

Skyrim's menus are Flash movies (`Interface/*.swf`) that the original plays
with Scaleform. Skyforge plays the same files with
[Ruffle](https://ruffle.rs), an open-source Flash player (MIT OR Apache-2.0).

So far three menus run: the HUD, the message box and the dialogue menu (see
[Dialogue](dialogue.md)). Inventory, map and the rest are not done.

No Scaleform or Bethesda code is used. The menus' ActionScript interface names
come from public sources: SkyUI's open-source AS2, the SKSE Scaleform docs,
and mods' `UI.Invoke` calls.

## What works

**HUD**

- Compass heading, from the camera yaw.
- Health, magicka and stamina meters, from the runtime's actor values.
- Crosshair and activate prompt.
- `Debug.Notification` lines.

**Message box**

- `Debug.MessageBox`, with further boxes queued.
- Answer with the mouse, or with keys: Enter or Space click the focused
  button, Escape the last one, Tab and the arrows move focus.

`--no-ui` turns the menus off; notifications and message boxes are then
logged.

## Input routing

An open message box takes the keys it knows and the mouse. Other keys are
dropped, and movement and look input are reset.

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

- The other menus.
- Button art for the activate prompt.
- `$` translation strings (`Interface/Translations`).
- Returning `Message.Show` answers to Papyrus.
- Measured safe-zone values (the current ones are a guess).

## Tests

```sh
cargo test -p sky-ui --release --test real_data -- --ignored --nocapture
```
