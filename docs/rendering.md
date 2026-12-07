# Rendering

`sky-render` uses **wgpu 30.0.2**, **winit 0.30.13** and **glam 0.34.3**.
Vulkan on Linux, DX12 or Vulkan on Windows.

Shading is in gamma space, like the original. `--linear-lighting` shades in
linear space with sRGB texture decoding; it is an enhancement and off by
default.

Meshes and textures load on worker threads and appear when they are ready, so
the frame loop never waits on IO.

For actors, see [Actors](actors.md).

## Interior cells

```sh
skyforge-viewer --data "<Skyrim>/Data" --cell WhiterunBanneredMare
```

The viewer loads the five masters plus the active plugins of `--plugins`, and
mounts archives and loose files like the game does.

The camera spawns at the first `XMarkerHeading` or `COCMarkerHeading`, else at
the centre of the placed references.

Lighting comes from the cell's `XCLL` and its placed `LIGH` references.

## Exterior worldspaces

```sh
skyforge-viewer --data "<Skyrim>/Data" --worldspace Tamriel --at 4 -3
```

- The (2k+1)² cells around the camera stream in on worker threads.
  `--grids-to-load 5` is the original's `uGridsToLoad`.
- The next ring in the direction of travel is prefetched.
- Cells unload with hysteresis.

Landscape is drawn from `LAND`: heights, normals, vertex colours, and the base
and alpha texture layers per quadrant through `LTEX` → `TXST`. Quadrants
without a base texture use `dirt02`.

Grass is not drawn yet (#28).

## Which references show

With scripts running (the default) the script runtime decides whether a
reference shows and where: initially-disabled references, enable parents, and
whatever scripts enable, disable or move.

With `--no-scripts` only the initially-disabled flag hides a reference.

Markers are hidden by their record flag.

## Fog

Cell fog (`XCLL` near and far, colours, power, max) is drawn in every pass.
The clear colour is the far fog colour. The formula is documented on
`sky_render::Fog`.

## Sky and weather

The worldspace's climate (`WRLD` `CNAM` → `CLMT`) picks a weather (`WTHR`):
the first one by chance, or the one named by `--weather <EditorID>`.

The weather's colours per time of day drive:

- the sun, directional ambient (`DALC`) and fog on terrain and objects;
- the sky dome: atmosphere gradient, scrolling cloud layers, stars, sun and
  glare.

`--hour` sets the start hour and `--time-scale` the clock speed.

The time-of-day model is `sky_world::sky`. Its module docs list the parts
that are unverified: the blend shape, sun arc, star visibility, cloud speed
and sun size.

Not done: weather transitions (#31), moons, precipitation, lightning and
aurora (#32).

## Water

**Where water is drawn**

- Every exterior cell with the has-water flag gets a plane at its `XCLW`
  height, else at the worldspace's `DNAM` default. The plane is hidden under
  the land when it is below it.
- The water type is `XCWT`, else the worldspace's `NAM2`, else `DefaultWater`.
- Meshes with `BSWaterShaderProperty` (streams, pools) are drawn with the
  default water type. `--no-nif-water` hides them. Those with `Vertex_Alpha`
  fade by vertex alpha along their banks.
- Interior water planes are off by default. All 137 vanilla interiors with
  the has-water flag have `XCLW` exactly 0, which would flood 46 of them at
  the spawn point. Their real pools are placed water meshes, which do draw.
  `--interior-water-planes` turns the planes on.

**How it is shaded**

The water pass runs after the opaque pass with the depth buffer bound
read-only.

- Fog by the length of the view ray under water, between the `WATR` fog near
  and far distances, capped at the fog amount. Shallow water shows its bed;
  deep water reaches the body colour.
- Three scrolling noise-normal layers from the `WATR` wind directions, speeds
  and UV scales.
- Fresnel between the body colour and the sky's time-of-day colours, tinted
  by the reflection colour.
- Sun specular.
- Reflections and specular fade in over the first 8 units from the shore.

The `WATR` `DNAM` layout follows xEdit's definition (`sky_records::water`).

Not done: screen-space reflections, refraction and the weather water
multiplier (#35). Known issues: #110, #115, #116.

## Distant LOD

Beyond the loaded cells, exteriors draw the game's own LOD files. `--no-lod`
turns this off.

**Files**

| File | Content |
|---|---|
| `lodsettings/<world>.lod` | South-west cell, stride, min and max level |
| `.btr` | Terrain blocks with a model-space normal map, plus per-cell water quads |
| `.bto` | Object blocks |

**Level selection.** A quadtree over the LOD grid with the default ini
distances:

| Level | Up to |
|---|---|
| 4 | 35 000 units (raised to cover the loaded grid) |
| 8 | 70 000 |
| 16 | 250 000 |
| 32 | beyond |

**Streaming.** Blocks load on two worker threads, nearest first, with up to 8
loads in flight and 48 blocks kept in an LRU cache. Overlapping blocks are
swapped only once every arriving block is uploaded and its textures are
resident, so moving never opens a hole or draws two levels on top of each
other.

**Meeting the loaded cells.** LOD hides under the cells drawn at full detail:
objects and water per cell, terrain per pixel through a 32×32 cell mask.
Terrain LOD vertices on loaded cells drop 1000 units so the LOD slopes under
the loaded land's edge.

**Inheritance.** A child worldspace that uses its parent's LOD data draws the
parent's. WhiterunWorld draws Tamriel's.

Cost on an RX 9060 XT at 1280×720: about 0.4 to 0.6 ms more GPU time per
frame and 270 MB more memory at Tamriel 4,-3.

Not done: tree LOD, noise, large references, fades (#86).

## Not done in the renderer

Environment maps, parallax, a fallback for missing BC support (#17);
screen-space refraction (#40); effect shaders and particles (hidden by
default; `--draw-effects` shows them as plain geometry).

## Tests

All need `SKYRIM_DATA` and a GPU. See [Testing](testing.md).

```sh
cargo test -p sky-render --release --test headless -- --ignored
cargo test -p sky-game --release --test cells -- --ignored --nocapture
cargo test -p sky-game --release --test exteriors renders_whiterun_sky -- --ignored --nocapture
cargo test -p sky-game --release --test lod_real -- --ignored --nocapture
```
