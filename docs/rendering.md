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

The viewer loads the five masters, then the Creation Club plugins that
`Skyrim.ccc` (in the game folder, beside Data) lists and Data has, then the
active plugins of `--plugins`, and mounts archives and loose files like the
game does: each loaded plugin's `<Plugin>.bsa` and `<Plugin> - Textures.bsa`
after the vanilla archives, in load order.

The camera spawns at the first `XMarkerHeading` or `COCMarkerHeading`, else at
the centre of the placed references.

Lighting comes from the cell's `XCLL`, its lighting template and its placed
`LIGH` references ([Interior lighting](#interior-lighting)).

## Exterior worldspaces

```sh
skyforge-viewer --data "<Skyrim>/Data" --worldspace Tamriel --at 4 -3
```

- The (2k+1)² cells around the camera stream in on worker threads.
  `--grids-to-load 5` is the original's `uGridsToLoad`.
- The next ring in the direction of travel is prefetched.
- Cells unload with hysteresis.
- Intake is spread over frames (ours). Once the cells next to the camera's are
  in, one finished cell is taken a frame. While the player sees the world, the
  scene gets 3 ms a frame to upload ready models and textures, in the order
  they were asked for, one of each at least; under a fade or a loading screen
  there is no limit. A model may so appear some frames after its cell; its
  collision does not wait for the upload.

Landscape is drawn from `LAND`: heights, normals, vertex colours, and the base
and alpha texture layers per quadrant through `LTEX` → `TXST`. Quadrants
without a base texture use `dirt02`.

A child worldspace that uses its parent's land data (`WRLD` `PNAM` bit 0)
takes the parent's `LAND` for cells that have none of their own. A cell can
hide quadrants of the land it shows: the low byte of its `XCLC` flags is
xEdit's `Force Hide Land` (bit n hides quadrant n; the three bytes after it
are unused and hold garbage in vanilla). A hidden quadrant is not drawn, has
no collision and grows no grass, and its heights neither set where the
player spawns in the cell nor hide the cell's water. This is honoured in
every worldspace: vanilla hides quadrants in WhiterunWorld (7 cells),
WindhelmWorld (8), MarkarthWorld (8), WhiterunDragonsreachWorld (6),
DLC01FalmerValley (3), DLC2ApocryphaWorld (25) and LabyrinthianMazeWorld
(2). Whiterun uses it under its city: the
Plains District cell by the Drunken Huntsman shows Tamriel's land and hides
all four quadrants of it, because the `wrterrain` ground meshes replace it
(#148). Most of the hidden land lies under the city's ground; where it does
not (west of the smithy, up to almost 1000 units, and by Arcadia's
Cauldron, under 100) it is now gone, and it no longer collides. No Tamriel
cell hides land. The cell under
Dragonsreach hides none, so Tamriel's land stays inside the castle's
foundations, as in the original.

Grass grows where the landscape textures say (`LTEX` `GNAM` → `GRAS`):
density, slope and water limits, height and colour range, fit to slope. A
cell's grass is placed with the cell on the loader threads, the same every
time (a hash of the cell and grid point), and drawn instanced: one buffer per
cell and model, culled per cell, fading out from `--grass-fade-distance`
(`fGrassStartFadeDistance`). Blades sway with the weather's wind.
`--no-grass` turns it off and `--grass-size` is `iMinGrassSize`. Worldspaces
flagged "No Grass" (`WRLD` `DATA`, the walled cities) grow none.

The record fields are documented; the placement rule, sway and fade are
not, and are marked unverified in `sky_world::grass` (#122).

## Which references show

With scripts running (the default) the script runtime decides whether a
reference shows and where: initially-disabled references, enable parents, and
whatever scripts enable, disable or move.

With `--no-scripts` only the initially-disabled flag hides a reference.

Markers are hidden by their record flag.

A shape of a model with no shader property is not drawn (#461): nothing can
texture it (none of the game's has texture coordinates), and drawn with the
default material it is a flat white solid, such as the sheets across the
waterfalls. The crosshair still meets such shapes, and they count in the
model's box, as before: some activators have nothing else. Particle mesh
emitters read their meshes from the NIF, so they keep theirs.
TODO(unverified): that the original draws none of them.

A primitive reference (`XPRM`: a trigger box or sphere, a collision box)
has collision and nothing to draw. It goes to the collision world only, both
when its cell is shown and when the cell is prefetched behind a load door;
the scene never tries to load it as a model. Before #171 a prefetched
interior or city cell handed its primitives to the scene, which counted each
one as a failed model: that was the `+N failed` in the viewer's title around
Whiterun (Breezehome alone has 25 distinct ones).

`--test it models_real::` (`sky-game`) loads every model the viewer can ask for
around Whiterun through the scene's own loader (`sky_render::ModelLoader`):
the Tamriel cells around the city, every WhiterunWorld cell, the Bannered
Mare and the 32 interiors their load doors lead to. That is 2582 model keys;
2489 of them go to the scene once the primitives are dropped. None fails,
and nothing is on its allow-list of models that vanilla lacks.

`--test it textures_real::` (`sky-game`) does the same for textures: those of
the same models, the texture sets actor parts and the bases' alternate
textures (`MODS`) swap in, the landscape's (`LTEX` → `TXST`), and the sky's
(the climates' dome, sun and glare, and every cloud layer and precipitation
of every weather the climates and regions there can pick), about 1900
paths. Each one must resolve and decode. A miss is put down to a path
normalisation slip, an archive the load order does not mount, or a file
vanilla never shipped. None misses (#175, #178).

## Glow and external emittance

A glow shape (`Glow_Map` with a `_g` map, or `Own_Emit`) adds its emissive
colour times the emissive multiple. When the shape also has the
`External_Emittance` flag, the emissive colour is multiplied by the
emittance colour of the reference that places the model (`XEMI`, the
Creation Kit's Emittance tab):

- a light (`LIGH`) gives its colour;
- a region (`REGN`) gives the Effect Lighting colour (`NAM0` slot 9) of its
  own weather (the most likely one) at the game hour. The CK wiki: Effect
  Lighting is "the color used for object reference External Emittance".

Whiterun's windows are such shapes: their references name
`FXLightRegionInvertWindowWhiterun`, whose weather is black by day and amber
at night, so the windows are dark by day and glow at night. Before #178
they glowed the NIF's white at every hour, which looked like a
missing-texture checkerboard through the lattice. A reference without
`XEMI` keeps the NIF's colour. Unverified: that the colours multiply rather
than replace (vanilla's windows store white), and which weather a region
with several gives (no vanilla emittance region has more than one).

## Alternate textures

A base record can dress its model in other texture sets than the NIF's: its
`MODS` (`MO2S`/`MO4S` for an armor's ground models) lists entries of a shape
name ("3D name", the shape's NIF name, `:n` suffix included), a shape index
("3D index") and a texture set (`TXST`). The 3D index is the shape's place
among the model's geometry in the order the scene graph first reaches it,
particle systems included: the campfires' `MODS` give
`L1_RocksBottomLogsLand:5`, the fifth shape of `campfire01landburning.nif`
but its eighth geometry after three particle systems, index 7. Vanilla makes many bases from one mesh this way:
`MountainTrim01RiverbedEdge01` and `MountainTrim01CoastOceanFloor01` draw
`mountaintrim01.nif`, whose `RockSkirt` names `SnowRocks01`, with
`LandscapeRocks01` on the skirt and the riverbed or ocean floor on
`MountainTrim01:4`; the `...Snow`, `..._LightSN` and `..._HeavySN` rock piles
and roads put snow on plain rocks.

Every placed reference draws its base's alternate textures. Skyrim's `REFR`
has no texture override of its own (no `REFR` subrecord of the masters
names a texture set; `XATO` and the material swaps are Fallout 4's).

- An entry takes the shapes of its name, compared without case; when no
  shape has the name, the shapes under the node of that name (the
  Dawnguard wayshrine portals name the node `PORTAL` over the shape
  `Portal:0`). When it takes several, the 3D index picks one (all of them
  if none is at it). An entry whose name nothing in the model has changes
  nothing: the index alone does not pick a shape. In vanilla 9 entries
  name nothing (meshes re-exported after their records were made, such as
  `rockshelf01.nif`, whose `RockShelf01:8` is now `RockShelf01:9`); taking
  the index there would put rock textures on whatever shape now sits at
  it.
- The texture set replaces the shape's whole `BSShaderTextureSet`: `TX00`
  diffuse, `TX01` normal, `TX03` glow, `TX04` height, `TX05` environment,
  `TX02` environment mask, `TX06` inner layer, `TX07` backlight; a slot the
  set leaves empty is empty. The shape keeps its shader type, flags, alpha
  and colours, so the set's environment, mask and height maps reflect and
  offset as that type does ([Materials](#materials)); a set without them on
  an `EnvironmentMap` or `Parallax` shape turns the effect off.
- `TXST` flag "No Specular Map" turns the shape's specular off. "Has Model
  Space Normal Map" and "Facegen Textures" are not applied: vanilla sets the
  first on `LandscapeWRDirt`, whose normal map is in tangent space, and the
  second on rock, armor and creature sets alike. Unverified: what the
  original does with either here.
- Decal data (`DODT`) only matters to a `TXST` placed as a decal; placed
  decals (a `REFR` whose base is a `TXST`) are not drawn yet (#187).

The scene draws such a reference from a variant of its model: the model's
meshes with the swapped materials, one variant per model and distinct set,
built once the model is resident and dropped with it.

The pale blue-grey patches with hard outlines in the Lake Ilinalta shallows
(near -20000, -53000) and off the Dawnstar coast (#114) were these trims:
without their alternate textures their `RockSkirt`, a decal with vertex
alpha that fades into the lake and sea floor, drew the snow rocks. With
`LandscapeRocks01` they blend into the floor like the rocks beside them.

`--test it alternate_textures_real::` (`sky-game`) reads the alternate textures
of every base of the five masters: 2138 bases, 2758 entries (1779 of
them on `STAT`s). Every `TXST` resolves and its textures exist; every entry
names a shape of its model, or a node (the 11 wayshrine portals), except
the 9 listed in the test; and the scene's model gives each entry the shape
it names. 16 entries carry a 3D index that disagrees with their shape's
place (re-exported rubble meshes, `rockcaveentrance01.nif`); the name
decides.

Screenshots before and after, checked by eye: the pale patches in the
Ilinalta shallows (-20000, -53000) and off the Dawnstar coast (18300,
110300) are gone; the planter on Windhelm's bridge is snow instead of
green grass; the banner at the Whiterun stables shows the city's horse
instead of a plain brown cloth.

## Placing references

A reference's model matrix is `T * R * S` from its `DATA` position and
angles and its `XSCL` scale; the drawn model and its collision use the same
matrix. The stored angles are clockwise-positive radians, and the heading is
applied first: `R = Rx(-x) * Ry(-y) * Rz(-z)` (Z, then Y, then X about the
world axes), the transpose of the counter-clockwise `Rz(z) * Ry(y) * Rx(x)`.
The order was checked on vanilla ground pieces (roads, tundra land, rocks),
which are authored to sit on the landscape: around Whiterun this order brings
their vertices closest to the land heights, while the opposite order
(`Rz * Ry * Rx`, used before #148 and #161) did no better than dropping the
tilt altogether, and lifted whole slabs of tundra land and
rocks hundreds of units off the ground. `--pos X Y Z` puts the camera at an
exact spot to look at one.

A NIF root's own transform is not applied: the reference's placement
replaces it (several hundred vanilla wall and floor pieces store a stray
turn there).

### Switch nodes

Under a `NiSwitchNode` only the active child (`Index`) is drawn (nif.xml).
The masters' meshes all have child 0 active.

### Harvested plants

A harvested plant is drawn under its own model key (`<model>|picked` for a
`FLOR`, `<model>|gone` for a `TREE`, `sky_render::harvested_key`), so
harvested ones share one loaded model. There a switch node shows its second
child, which in the plants' meshes is the picked-over one. A mesh with no
switch keeps its look for a `FLOR` (egg sacs, dead animals) and draws
nothing for a `TREE` (snowberry and other bushes). Collision is the whole
model's. Unverified: that this is what the original does with a mesh that
has no switch, and whether what a harvest takes away still collides.

### Skinned models that are placed

A placed reference draws its skinned shapes still. A skinned shape's
place comes from its bones (`bone node * NiSkinData`), not from its own
node, so when the bones each skinned shape of the model weighs on agree
on one transform (within 1 unit over the shape's box, our tolerance) the
loaded shapes take theirs. The hanging banners need this: their bones lean
37 degrees from the frame of their vertices. A model with a skinned shape
whose bones differ, or that is bound to an actor's skeleton (`NPC ...`
bones), keeps the nodes' transforms for all its shapes, so that its pieces
stay together; neither is posed vertex by vertex yet, and the banners' own
`SpecialIdle` sequence is not played on them.

## Placed lights

A cell's `LIGH` references are point lights. The shader takes sixteen: those
whose sphere is nearest the camera, with hysteresis (`LightSelector`); a
light that is black takes no place.

- Radius: the `LIGH` radius plus the reference's `XRDS`, at least 20. xEdit
  shows the field as base plus value (`wbREFRRadiusToStr`). 13,582 placed
  lights of the five masters have one, 3,295 of them negative.
- Fade: the `LIGH` `FNAM` plus the fade offset of the reference's `XLIG`
  (UESP, the REFR format). 12,461 have the field.
- Flicker and pulse (`LIGH` `DATA` flags): the light dims below its fade by up
  to the intensity amplitude, over a cycle of 1 / the stored period seconds (CK
  wiki "Light"; UESP's LIGH format calls the field "1/Period", while xEdit
  shows it times 0.01, which is not explained). The clock stops while the world
  is paused. TODO(unverified): the amplitude's unit (read as the fade's) and the
  waveforms: a raised cosine for a pulse, smooth noise repeating each cycle
  for a flicker.
- Emittance (`XEMI`, 1,575 lights, 1,551 of them a region): the light takes
  the source's colour at the hour, times its fade, as windows do ([Glow and
  external emittance](#glow-and-external-emittance)). TODO(unverified): that
  the colour replaces the light's own rather than tinting it.

Not done: the movement amplitude (the CK wiki scales it by the ini setting
`fFlickerMovement`, whose value no source used here gives), spotlights and their
field of view (`XLIG`'s offset is not read), the lamps' shadows.

## The sun's shadows

The scene is drawn as the sun sees it into depth maps, and a surface gets the
sun where nothing in the map lies nearer to it (`shadow.rs`, `shadow_gpu.rs`,
`sun_shadow` in `shader.wgsl`): cascaded shadow maps, as in Microsoft's
"Cascaded Shadow Maps" and "Common Techniques to Improve Shadow Depth Maps".

- **How far and how fine** are the game's settings, `[Display]` in the inis:
  `fShadowDistance`, `iShadowMapResolution`, `iNumSplits` (the number of maps)
  and `fFirstSliceDistance` (how far the first reaches). Without an ini, the
  High preset's: 2 maps of 2048 texels, to 2000 and 8000 units.
  `--no-shadows` turns them off. A size under 256 is taken for the default, and
  the maps together take at most 512 MB: more or larger ones are halved.
- **What casts**: lit shapes with `Cast_Shadows` (nif.xml
  `SkyrimShaderPropertyFlags1` bit 9; 97 to 100% of the solid shapes of the
  buildings, clutter, trees, rocks, armor and bodies have it), with the holes of
  their alpha test. Not decals, effects, water, grass, what is blended without
  a test, or what has faded to less than half (an invisible actor). The
  landscape casts none: the ini the game writes says `bDrawLandShadows=0`. Both
  sides of a face cast, since many walls and rocks are open at the back.
- **What receives**: the landscape, lit shapes and grass; the sun's light and
  gloss are dimmed, the ambient and the lamps are not. Distant LOD receives
  what the loaded cells throw on it (they end 8192 units from an eye at a cell's
  border, short of the Ultra preset's distance) and casts none. By night the
  moon casts them. Under a sky only.
- **Still edges**: a map covers the ball around all the camera sees up to its
  distance, with the eye well inside, so its texels keep their size as the
  camera turns and what is close stays in the finest map; it moves by whole
  texels; and the sun it is drawn for moves in steps of 0.1 degrees.
- **Culling**: a map takes what lies over the ground it covers, open toward the
  sun, so a wall behind the eye still shades what is before it. The wider map
  leaves out what shades only ground the finer one answers for.
- The maps are the 17th texture of the landscape's shader. A device with room
  for 16 draws no shadows.

Cost on an RX 9070 XT at 1920×1080, recording and drawing together, High
preset, off and on: Riverwood's street 3.7 and 6.1 ms, over its houses 4.1 and
6.8, below Whiterun's walls 3.2 and 4.5.

TODO(unverified): the fade over the last tenth of the distance, the softness of
the edges, the blend between the maps, the sun's step, `Cast_Shadows` on blended
and faded shapes. Not done: lamps' shadows, indoor ones (`fInteriorShadowDistance`), the
focus maps (`iNumFocusShadow`), the sun's glint on shaded water.

## Interior lighting

A cell names a lighting template (`LTMP` → `LGTM`), and the inherit flags of
its `XCLL` say which fields it takes from it (xEdit's definition): ambient
colour, directional colour, fog colour, near, far, power and max,
directional rotation and fade, clip distance and light fade distances. The
directional ambient (six colours: `XCLL`'s own, or the template's `DALC`)
has no flag and goes with the ambient colour: TODO(unverified). 436 of
Skyrim.esm's 590 interiors inherit the ambient.

The six colours are what lights a surface no lamp reaches ([The directional
ambient](#the-directional-ambient)); the flat ambient colour only fills them in
the Creation Kit (CK wiki, "Lighting Template"). Actors are lit by the same
shader and the same values as the room.

Before #376 the flags and the six colours were ignored. The Bannered Mare
inherits from `WhiteRunIntLightingTemplate`: its own ambient (14, 13, 12) gave
the side of a person away from the fire a quarter of the template's
(57, 50, 49).

## The directional ambient

A weather's `DALC` (one per time of day), an interior's `XCLL` and a lighting
template's `DALC` hold six colours in the order X+, X-, Y+, Y-, Z+, Z-
(xEdit's definitions). Each is named for the way its light travels: a face
takes the colour opposite its normal, so `Z-` lights floors and the ground and
`X-` lights faces turned to +X (east). The three that a normal faces are
blended by its squared components. One function does this for everything,
`ambient_light` in `shader.wgsl`: objects, actors, terrain, grass, distant
LOD, water and precipitation. The water's body colour and the view under it
take the upward face (`Lighting::ambient_up`). The world map is drawn in the
default daylight, which has a flat ambient and no six colours.

- Z: the STEP wiki's "SkyrimSE:Weather Reference" says "Z- is the light that
  travels from top to bottom (sky to ground)".
- X and Y: TODO(unverified). No source found names them. They are read as Z is,
  and the data agrees. Measured by luminance on the `WTHR` records of the five
  shipped masters (overrides counted), over the 81 flagged pleasant in `DATA`:
  - `Y+` (travelling north, so from the south) is brighter than `Y-` on the day's
    average in 74, darker in 6: the sun is to the south.
  - `X-` (travelling west, so from the east) exceeds `X+` by more at sunrise
    than at sunset in 63, by less in 11: the sun rises in the east (+X) and
    sets in the west. The difference is small, 3.5 of 255 at sunrise and -2.5
    at sunset on average.

  For Z the same data agrees with STEP: of all 177 weather records, no `DALC`
  has `Z+` brighter than `Z-` (163 have `Z-` brighter at each time of day), and
  885 cells' `XCLL` have `Z-` brighter against 3 the other way.

Until #379 each axis was read the other way round, which lit floors with the
upward light.

## Fog

Cell fog (`XCLL` near and far, colours, power, max) is drawn in every pass.
The clear colour is the far fog colour. The formula is documented on
`sky_render::Fog`.

## Sky and weather

The weather (`WTHR`) comes from the place: the weather list of the region
the camera's cell is in (`XCLR` → `REGN` weather data, highest priority),
else the worldspace's climate (`WRLD` `CNAM` → `CLMT`). One is picked by
chance on arrival and again every few game hours, or when the camera walks
into a region that does not list the current one. `--weather <EditorID>`
holds one weather instead.

A change is a transition: colours, light, ambient and fog blend from the
outgoing weather to the new one, and cloud layers cross-fade, over the
weather's transition time (about 32 s for vanilla weathers). The new
weather's records and cloud textures are read on a worker, and the
transition waits for them. Scripts steer the same state (`Weather.SetActive`,
`ForceActive`, `ReleaseOverride`, ...), and saves keep the current and
outgoing weather, the transition and the override.

Rain and snow are the weather's `SPGD` particles in a box around the camera,
fading in and out with the transition.

The weather's colours per time of day drive:

- the sun, directional ambient (`DALC`) and fog on terrain and objects;
- the sky dome: atmosphere gradient, scrolling cloud layers, stars, sun and
  glare.

A weather's `NAM1` bits turn its cloud layers off (bit n, layer n; UESP
and xEdit's "Disabled Cloud Layers"): a disabled layer is not drawn and its
texture is never read. Vanilla weathers name textures that were never
shipped (`skyrimclouds04.dds`, `oblivioncloudcloudyupper01.dds`,
`wastelandcloudhorizon01.dds` and six more) only in disabled layers, apart
from the unused `TESTCloudyRain` (#175).

`--hour` sets the start hour and `--time-scale` the clock speed.

The time-of-day model is `sky_world::sky`. Its module docs list the parts
that are unverified: the blend shape, sun arc, star visibility, cloud speed
and sun size.

The state machine is `sky_world::weather_state`. The transition speed, the
blend, when the weather changes and the look of the particles are unverified
(#123).

Not done: moons, lightning and aurora (#32); weather sounds (#98).

## Water

**Where water is drawn**

- Every exterior cell with the has-water flag gets a plane at its `XCLW`
  height, else at the worldspace's `DNAM` default. The plane is hidden under
  the land when it is below it.
- The water type is `XCWT`, else the worldspace's `NAM2`, else `DefaultWater`.
- Meshes with `BSWaterShaderProperty` (streams, pools) are placed as water
  activators: they are drawn with their `ACTI`'s water type (`WNAM`, #110),
  else with `DefaultWater`. `--no-nif-water` hides them. Those with
  `Vertex_Alpha` fade by vertex alpha along their banks.
- Interior water planes are off by default. All 137 vanilla interiors with
  the has-water flag have `XCLW` exactly 0, which would flood 46 of them at
  the spawn point. Their real pools are placed water meshes, which do draw.
  `--interior-water-planes` turns the planes on.

**How it is shaded**

When water shows, the opaque pass draws into a scene texture; the water
pass copies it into the target and draws the water over it, with the depth
buffer bound read-only. Then the water's depth is written and the blended
surfaces and precipitation are drawn over it, so glass, foliage cards,
waterfalls and particles in front of the water stay in front (#115). Blended
surfaces under the water are hidden by it: the refraction reads the opaque
scene only. With the eye under the water the depth write skips the surface
seen from below, so what lies above it (fire, rain, glass) stays in front
of it in depth; how much of it shows is decided in its own shader (#281).
The static blended surfaces, effects and particles above the surface's
height, and the precipitation, keep only the share the surface does not
mirror (`through_surface` in `shader.wgsl`, the `from_below` of a level
surface): all of it straight up, none past the critical angle. A multiplying
blend has no opacity to lower and fades toward white instead. Blended
skinned shapes (hair, beards) are drawn before the water, so its copy has
them and they are mirrored once; the view model is not mirrored at all.
Not refracted through the surface: TODO.

Whether the water is seen from below is decided per pixel by the surface
normal (turned to face up): the eye behind the surface's plane there. The
parts of sloped or stepped water meshes above eye height still show from
the front (#116). The `WATR` fields' meanings come from the Creation
Kit wiki's `WaterType` page; how the original combines them is not public,
so the maths (in `sky_render::water`) is a reading of those descriptions.

- **Fog.** By the length of the view ray under water, between the `WATR`
  fog near and far distances, capped at the fog amount. Shallow water shows
  its bed; deep water reaches the body colour (shallow to deep by depth).
- **Ripples.** Three scrolling noise-normal layers, each with its own
  `WATR` noise texture (`NNAM`, or `NAM2..NAM4`), wind direction, speed,
  UV scale and amplitude.
- **Refraction.** What lies under the surface is read from the scene
  texture at a pixel moved by the ripples, scaled by the refraction
  magnitude (9 for creeks, 40 for rivers and lakes) and shrinking with
  distance. Where the moved pixel shows something above the water, the
  unmoved one is used, so banks and legs do not leak into it.
- **Reflection.** A screen-space reflection of the scene toward the view
  ray mirrored about the ripples (scaled by the reflection magnitude),
  falling back to the sky's time-of-day colours where the ray leaves the
  screen or finds nothing; indoors the fallback is the reflection colour.
  The reflectivity blends from the solid reflection colour to that
  rendered reflection, as the CK wiki describes it. Schlick fresnel with
  the fresnel amount as the reflectance at normal incidence.
- **Depth properties** (reflections, refraction, normals, specular): the
  share of each effect left at the shore line, full from the far fog plane
  down. Unverified: the CK wiki names the fields but does not describe
  them.
- **Weather.** The weather's water multiplier (`WTHR` `NAM0` slot 14, by
  time of day, blended through transitions) multiplies the shallow, deep
  and reflection colours: SkyrimClear's is (175, 237, 214) by day and
  (31, 63, 75) at night. A weather without the slot leaves them white.
- Sun specular; reflections and specular fade in over the first 8 units
  from the shore.
- **Streams.** A mesh with a water direction (`BSWaterShaderProperty`
  "Water Direction", 1 or 3 on every vanilla stream, creek and fall pool,
  0 on the flat sheets) scrolls its noise along its own UVs, scaled to
  world units so a repeat is as long as on a plane, along V at the layer's
  speed, instead of along the wind heading over world XY (#209). The loader
  marks such shapes with vertex colour red 0 (`WATER_FLOW_RED`).
  Unverified: #209 named bit 8 of the water shader flags ("Vertex_UV"),
  which no vanilla water shape sets (checked over every
  `BSWaterShaderProperty` of the five masters), so the gate is the water
  direction; which way along V is downstream; and the noise slope is not
  turned to the flow.

**Under water**

When the eye is below a water plane (inside its rectangle and under its
surface; with several, the lowest one over the eye):

- **Fog.** The frame's fog becomes the water's under-water fog, the `WATR`
  `DNAM` fields at 140 (amount), 144 (near plane) and 148 (far plane), from
  xEdit's definition. The colour runs from the shallow colour at the near
  plane to the deep at the far plane under the weather's water multiplier,
  lit like the water's body from above (ambient on an upward face plus half
  the sun), so the depths are dark at night. The distance counts only the
  part of each view ray below the surface (`Frame::counts.w`,
  `apply_fog`), so what lies above the water is fogged by its way through
  the water alone. Vanilla near planes are often negative (-1400 for
  rivers): the view is already misty at the eye. The frame clears to the far
  colour.
- **Image space modifiers.** While scripts run some (`IMAD`), their
  saturation, brightness, contrast, tint and fade colour change the same
  grade pass, above the water and under it, over the world only: not the
  world map nor a menu's own scene, and under the menus and the scripts'
  fade. Their blur, radial blur, double vision, depth of field, motion blur
  and HDR values are not drawn. They work on top of the grade of the place
  (below). With no modifier and an image space that changes nothing there is
  no extra pass.
- **Image space.** The water's `INAM` (Update.esm's
  `UnderwaterImageSpace` on the vanilla waters: saturation 0.8, a 10% teal
  tint) grades the finished frame through a copy pass
  (`sky_render::ColorGrade`, saturation, tint, contrast, brightness; the
  HDR and depth of field fields are not modelled). `IMGS` is a typed view
  (`sky_records::imagespace`; `CNAM` saturation, brightness, contrast and
  `TNAM` tint amount and colour from xEdit's definition).
- **The surface from below.** What is above shows through the circle of
  refraction (Snell's window, index 1.33), the fogged depths are mirrored
  outside it (total internal reflection past 48.75 degrees), Schlick's
  approximation between (`sky_render::water::from_below`, a CPU twin of the
  shader).
- **Related waters** (`GNAM`: daytime, nighttime, underwater). A style
  names the styles to draw it with at night (the sky shows no sun), by day
  and when the eye is under it; the underwater one gives the under-water
  fog and image space. One step only: a related water's own `GNAM` is
  ignored. Every `GNAM` of the vanilla masters and of the Creation Club
  plugins is null, so this is checked by unit and headless GPU tests
  (`tests/it/water_gpu.rs`), not against the game's data.

The fog's colour and its use of the lighting, the cinematic order
(brightness against contrast), the grade's maths, the hour of the related
waters (no sun up) and which related water applies when are readings, not
documented: TODO(unverified). Water meshes (ponds, stream pools) do not
submerge the eye yet: only planes do. Sun light under water is not dimmed.

The `WATR` `DNAM` layout follows xEdit's definition (`sky_records::water`).

The original renders its reflections from a mirrored camera into a
texture (the `bReflect*` ini settings pick what it holds); screen-space
reflections cannot show what is off screen or hidden, so banks close to
the camera reflect the sky instead.

**Image spaces of places**

The grade pass also draws the image space of the place the eye is in; under
water the water's own goes first.

- **Which.** Interiors: the cell's `XCIM` (the CK wiki's "ImageSpace" page,
  a search excerpt: set per cell); 33 of the 759 vanilla interior cells have
  none and are drawn plain (TODO(unverified): what the original shows
  there). Outdoors: the weather's `IMSP` for sunrise, day, sunset and night
  (UESP `WTHR`; all 108 vanilla weathers have it), blended with the weights
  and the weather transition of its colours. The `XCIM` of exterior cells
  (cave worldspaces mostly) is not read (TODO(unverified): which of the two
  holds there).
- **How.** Saturation; then the tint, mixed in as the pixel's luminance in
  the tint's colour (the same wiki excerpt: at full amount the picture is
  shades of the colour); then brightness.
- **Contrast is not drawn** for places. No public source says what the
  original scales it around (TODO(unverified), #421), and around the 0.5
  the pass uses for water and modifiers the vanilla contrasts (1 to 2)
  turn nights outdoors black.
- **Not drawn.** The `HNAM` HDR values (eye adaptation, bloom, white,
  sunlight and sky scale) and depth of field. The world map and a menu's own
  scene are drawn without any of it. `--no-image-space` leaves the places'
  out, to compare.

Screenshots before and after (`--test it renders_water_and_terrain_views`,
`WEATHERS=SkyrimClear,SkyrimOvercastRain,SkyrimFog`, `HOUR=21` for night),
checked by eye: the Riverwood bridge's arches now show in the river under
them and the stones of the bed waver through the surface; the White River
by the bridge east of Whiterun shows its bank and bed through clear,
green-tinted water where the sky colour lay before; Lake Ilinalta turns
grey under rain and fog and dark blue at night. What still differs from
the original, as remembered rather than compared: its reflections are
crisper and reach objects off screen, its rivers are bluer by day, and sun
sparkle and foam are missing (#204).

Screenshots of the under-water view (`--test it
renders_riverwood_river_from_under_water`, checked by eye): from just under
Riverwood's river the surface was invisible (the bridge and the sky shown
as from above); now the view is fogged to the dark teal of the deep colour,
the river bed fades into it, and looking up the sky shows through a circle
of refracted light with total internal reflection of the fogged depths
around it. The stream bend of #111 shows a changed ripple pattern along
its mesh (a static frame hardly shows the flow).

Unverified for #115: the original's order of water and blended surfaces is
not documented; the order here is chosen so that neither covers the other
where it should not.

## Landscape skirts and decals

Landscape meshes are textured with the landscape's own textures
(`FieldGrass01`, `Dirt02`, `TundraRocks01`) so they meet the land without
a seam where the land is painted the same. Two kinds of shapes do this:

- **Skirts** (`RockPileM01Tundra:2`, `TundraStreamBend01:0`, the
  `Dirt02` layer of `rockcliff08.nif`; 127 shapes under
  `meshes/landscape`): `Vertex_Alpha` and `Vertex_Colors` but no
  `NiAlphaProperty`. They draw opaque: their vertex alpha does nothing.
- **Skirt decals** (`TundraRockDecal`, `DirtDecal`, `RocksDecal`):
  `Decal | Dynamic_Decal | Vertex_Alpha` with an `NiAlphaProperty` that
  tests (0x12EC, `Greater` than a threshold of 25 to 85) and does not
  blend. They are alpha-tested on texture alpha times vertex alpha, with a
  depth bias and no depth write, so their edges are cut, not faded. The
  distant-coverage alpha raise of foliage (see
  [Materials](#materials)) does not apply to decals: their alpha is a mask
  and keeps its threshold at any distance.

Why skirts draw opaque (#111). nif.xml describes `Vertex_Alpha` only as
"enables using alpha component of vertex colors", and every public
modding source that sets up blending skirts adds an alpha property for it:
the Beyond Skyrim wiki's "Hiding Texture Seams with Blended Decals" adds
an `NiAlphaProperty` with blending on and testing off to the decal shape,
and its NetImmerse format page says transparency "is enabled for each
NiTriShape by adding a NiAlphaProperty node". Tools and shader
mods that exist to soften these joins describe the base game as cutting
hard lines: Community Shaders' Terrain Blending (and its ENB port, which
"stops decals leaving a sharp seam against the terrain"), and patchers
that switch landscape decals from alpha testing to blending. The data
agrees that the skirts' alpha is not an opacity: it is only ever {0, 107,
127, 140, 255}, and the same values sit on shapes without `Vertex_Alpha`
(the `MountainSlab02` layer of `rockpilem01tundra.nif`,
`TundraStreamBend01:10`). Not compared against an in-game capture.

So where the land under a skirt is painted differently, the skirt's edge
shows, as in the original. The pale patches of #114 were wrong textures,
not missing blending. Placed decals (`TXST` references) are #187.

Screenshots (`renders_water_and_terrain_views`): the `RockPileM01Tundra`
skirt at (16771, -11943) disappears into the tundra grass; the road at
(14802, -13257) meets the land along its `Dirt02` edge; at the stream bend
in cell (3, -2) the pale `RiverbedEdge` decals along the banks end in
cut edges.

## Field of view

The world is drawn with `fDefaultWorldFOV`, 65 by default (STEP,
[Guide:Skyrim INI/Display](https://stepmodifications.org/wiki/Guide:Skyrim_INI/Display)),
taken as degrees across a 4:3 screen: 51.1 high, the frustum of the
killing blows' camera models (`meshes/cameras/killcam*.nif`). A wider
screen keeps the height and sees more at the sides (about 81 degrees at
16:9). TODO(unverified): that the original reads the number and the wider
screen so. It and `fDefault1stPersonFOV` are read from the `[Display]`
section of `Skyrim.ini` (`--ini`, or the instance's) and the
`SkyrimPrefs.ini` beside it. The world map, character creation, the main
menu's logo and the lock being picked keep the 65 degrees *high* they
were composed with, whatever the ini says (TODO(unverified): the
original's).

## The view model

The first person view model (an actor whose recipe has `view_model`; see
[Actors](actors.md#first-and-third-person)) is planned apart from the
world (`FramePlan::view_model`) and drawn last, in its own pass: the
depth buffer is cleared, and a second frame uniform carries the same eye
with the view model's field of view (`Renderer::set_view_model_fov`). Its
weapon and skinned shapes are drawn there only, so the world never covers
the arms and they never go into a wall. One actor at a time is the view
model.

## A menu's own scene

A menu with a 3D scene of its own (the skills menu's constellations,
[Progression](progression.md#the-3d-constellation)) has the viewer draw
that scene's `FramePlan` alone: `Renderer::set_world_hidden(true)` leaves
out the sky, the landscape and its LOD, the grass, the precipitation and the
water, and the eye is never under water. A second scene's instanced draws
come over the first's with `FramePlan::append_over` (in the same pass,
after the first's blended shapes, which sort by their centre's distance).

## Distant LOD

Beyond the loaded cells, exteriors draw the game's own LOD files. `--no-lod`
turns this off.

**Files**

| File | Content |
|---|---|
| `lodsettings/<world>.lod` | South-west cell, stride, min and max level |
| `.btr` | Terrain blocks with a model-space normal map, plus per-cell water quads |
| `.bto` | Object blocks |
| `trees/<world>.lst` | Tree types: size and rectangle in the tree atlas |
| `trees/<world>.4.<x>.<y>.btt` | The trees of a level-4 block: type, position, scale, reference |
| `textures/terrain/<world>/trees/<world>treelod.dds` | Tree LOD atlas |
| `textures/terrain/noise.dds` | Landscape noise for terrain LOD |

The `.lst` and `.btt` layouts are in `sky_render::lod_trees`. In vanilla
Tamriel the trees of the 329 `.btt` files (40 839 trees) are the cells' tree
references at the same position and scale.

**Level selection.** A quadtree over the LOD grid with the distances of
`[TerrainManager]`:

| Level | Up to | Setting (High preset) |
|---|---|---|
| 4 | 35 000 units (raised to cover the loaded grid) | `fBlockLevel0Distance` |
| 8 | 70 000 | `fBlockLevel1Distance` |
| 16 | 250 000 | `fBlockMaximumDistance` |
| 32 | beyond | |

These, `fTreeLoadDistance` (75 000) and `[Grass] fGrassStartFadeDistance`
(7000; `--grass-fade-distance` goes over it) are read from the ini the game
is started with (`--ini`, or the instance's `Skyrim.ini`) and the
`SkyrimPrefs.ini` beside it, which wins; without them the High preset's
hold (the values of the game's `High.ini`; `Ultra.ini` has 60 000 and 90 000
for the first two). They are clamped, by bounds of our own. A run with
`--data` alone reads no ini. TODO(unverified): what `fSplitDistanceMult`
multiplies; it is not read.

**Streaming.** Blocks load on two worker threads, nearest first, with up to 8
loads in flight and 48 blocks kept in an LRU cache. Overlapping blocks are
swapped only once every arriving block is uploaded and its textures are
resident, so moving never opens a hole. Dropping the stream (leaving the
worldspace) does not wait for loads in progress.

**Fades.** A block shown or hidden dissolves over 30 frames (half a second at
60 fps) with a screen-door dither. Blocks swapped together use complementary
patterns, so a level change never draws both levels on one pixel and never
leaves a pixel empty.

**Trees.** Tree LOD files exist only for level-4 blocks, and the game
draws them to `fTreeLoadDistance` whatever the ground's level there
([dyndolod.info, Tree LOD](https://dyndolod.info/Help/Tree-LOD)). Ours are a
second stream: level 4 within that distance (with its siblings, as the
ground's levels are picked), nothing coarser; the world map draws none.
Each tree is a quad standing on its position,
`width × scale` by `height × scale`, turned about z to face the camera and
cut out of the atlas with an alpha test. The alpha is raised with the mip
level so distant trees keep their outline. A level-4 block's trees are one
instanced draw (28 bytes per tree, no vertex buffer). A tree is hidden in
the vertex shader when the cell under it is loaded, where the model is drawn
instead.

**Noise.** Terrain LOD multiplies its colour by the noise texture, repeated
once per cell. The texture is divided by its own mean (its smallest mip), so
any replacement is neutral on average. The strength (0.35) was set by eye.

**Culling.** LOD shapes and tree blocks outside the view frustum are not
drawn. `Renderer::lod_stats` reports what the last frame drew.

**Meeting the loaded cells.** LOD hides under the cells drawn at full detail:
objects and water per cell, terrain per pixel through a 32×32 cell mask,
trees per tree. Terrain and water go as soon as the cell's landscape is in;
objects and trees only once every model of the cell's statics has arrived
or failed, so that nothing is gone meanwhile (a cell complete once stays
so, whatever is enabled in it later). Terrain LOD vertices on loaded cells drop 1000 units so the
LOD slopes under the loaded land's edge. Object shapes without one segment
per cell (vanilla's above level 4, and generated LOD may write any so) have
their triangles regrouped by the cell under their centre when they load, so
they hide per cell too. A coarse block is under loaded cells only while the
finer ones load, after a long jump. A triangle that reaches into a loaded
cell from outside it is still drawn, and the LOD water of levels above 4 is
not cut by cell.

**The world map.** The map draws the same stream at its own distances (all
level 16, nothing hidden). What the world wanted stays loaded while the map
is up, and what the map wanted stays loaded after it closes, past the cache
of 48; closing the map and opening it again swap in the same frame. The
first opening reads the map's blocks, and the world's land stays drawn until
each group of them is ready. These switches do not dissolve: an old block
goes as the new one comes. A change of worldspace LOD (an interior too)
drops the stream and both sets.

**Generated LOD.** xLODGen and DynDOLOD write the same files as loose files,
and the VFS lets loose files override the archives. A broken file is
reported as a failure of its block and skipped. A tree of a type missing
from the `.lst` is left out.

**Inheritance.** A child worldspace that uses its parent's LOD data draws the
parent's. WhiterunWorld draws Tamriel's.

Cost on an RX 9060 XT at 1280×720: about 0.4 to 0.6 ms more GPU time per
frame and 270 MB more memory at Tamriel 4,-3. Tree LOD adds well under 1 MB
of instances near Whiterun. With frustum culling, the viewer's render time
over the Whiterun plains went from 3.4 to 2.1 ms with trees on.

Not done: large references (`uLargeRefLODGridSize`), fades between LOD and
the loaded cells, and a run against real DynDOLOD output (#160).

## What is drawn

The frame holds only what the camera can see
(`Scene::frame_plan_seen`, `view_cull.rs`): a shape whose box is wholly
outside one side of the view, or behind the eye, gives no pixel and is left
out before the draws are sorted, uploaded and recorded.

- Placed, moving and hung shapes (weapons, helmets): the mesh's box under
  the draw's own transform, so a swinging door or a dropped object is
  tested where it is.
- Actors' skinned shapes: each bone keeps the box of the vertices it
  weighs on, and the shape's box is those boxes moved by the pose's
  matrices, which holds it in any pose, a ragdoll's or a clip's. It is
  padded for the moving faces.
- Kept whole: the first person view model, what is held close up, the item
  menus' item, effect art, particles, the sky, terrain and water cells.
  Grass and LOD have their own culling. The local map is drawn whole.
- The sun's shadow maps are each culled by their own volume, not by the
  view ([The sun's shadows](#the-suns-shadows)).
- Interiors: the cells' room markers and portals are not used (#602).

What the scene's assets use is marked for the GPU budget, and what they
lack is asked for, in one look over every instance, actor, effect and
prefetched model and the textures of the landscape, water and distant
land (`Scene::residency_due_now`). It hashes and copies each name, so a
scene at rest does it only every 32 frames. It is done every frame while
anything loads and while over the budget, and in the next frame after
something that can leave a drawn thing unasked for (instances added, an
eviction, a new prefetch set). The grass's few textures are marked every
frame.

## Materials

Lit shapes (`BSLightingShaderProperty`) are drawn by one shader; the
shader type picks the technique, as in the original, and the flags and
texture slots feed it (slot names from nif.xml's `BSShaderTextureSet`).

**Environment maps.** The `EnvironmentMap` (1) and `EyeEnvmap` (16) types
reflect the cube map of slot 4: the view direction reflected about the
shading normal, in world space with Z up, scaled by the type's strength
(the envmap scale, or the eye cube map scale) and masked by slot 5's red
channel. Without a mask the normal map's alpha (the specular mask) masks
it, as NifSkope does. The reflection is added to the lit colour.
Unverified against the original: the additive blend, the fallback mask,
and the Z-up lookup (vanilla's `quicksky_e` holds its sky on the +Z face,
which fits it). The `Environment_Mapping` flag alone picks nothing: around
Whiterun every type-1 shape has it and no other shape does. The eye type's
reflection centres are not used (#194).

**Parallax.** The `Parallax` (3) type moves the texture coordinates along
the tangent-space view direction by `height × 0.08 − 0.04`, one sample of
slot 3's height map (the classic offset parallax; the constants are
unverified). `ParallaxOcc` (7) marches the height field instead, in up to
its `max passes` steps (4 to 32), its depth scaled by its `scale`.
Vanilla barely uses either: 11 shapes in 10 meshes have the parallax type
(Markarth's Dwemer buildings and two rune effects), none the occlusion
type, and none near Whiterun. `MultiLayerParallax` (11, 683 shapes: frost
atronachs, Riften's glass, ice) is not drawn as such (#194).

**Census.** `materials_real` counts the lit shapes the references around
Whiterun place (the cells `textures_real` checks, with the Creation Club
plugins): Default 5960 unique shapes (43 563 placed), EnvironmentMap 231
(3087), GlowShader 97 (365), SparkleSnow 3 (5). 230 of the 231 environment
shapes name a cube map (26 different ones, all six-face cubes); 138 have a
mask. The steel weapons in Warmaiden's, Irileth's armour, glass, glazed
pottery and Markarth's Dwemer metal (golden only with its reflection;
before, its panels were nearly black) are such shapes.

**BC fallback.** On an adapter without `TEXTURE_COMPRESSION_BC` the
texture loaders decode BC1 to BC7 to RGBA8 on the worker threads
(`TextureUpload::decompressed`), with the same channels the shaders read
(BC4 as grey, BC5 as red and green). Uploads still compressed (a texture
asked for before the renderer was known) are decoded at upload. It costs
four to eight times the memory of the compressed texture.

**Alpha-tested coverage at distance.** Mips average the alpha of foliage
cards toward the test threshold, so trees, plants and grass thinned out
and vanished with distance. The lighting and grass shaders raise the alpha
of a minified texture by `1 + mip × 0.25` before the test, as the tree LOD
shader already did. Decals (`Decal`, `Dynamic_Decal`) are left
out: their alpha is a mask whose threshold is the decal's edge, and
raising it would move that edge outward with distance. Unverified: the factor was set by eye.

## Effects

Effect geometry is `BSEffectShaderProperty` shapes and particle systems.
Models played as effects (`Scene::set_effect`: spell art, projectiles,
impacts, explosions; see [Magic](magic.md#spell-effects)) are drawn with all
of it moving. So are those of placed references and actors (below): fires,
torches, braziers, glowing ore and magic anomalies, and creature glows.
`--draw-effects` is only a debug switch now: it draws the still effect shapes
from the instances and turns that playback off.

**Placed effects.** A placed reference whose model has an effect shape or a
particle system, and an actor's part with one, plays it as an effect of
its own (`scene_effects.rs`): its sequences, billboards, animated shaders,
particles and addon nodes, the reference's own shapes still drawn by the
reference. The cost is bounded: the candidates are found when instances,
actors or models arrive or go (not per frame), the 96 nearest within 4096
units of the camera play (kept on 512 units past it; chosen again only after
the camera moved 256), and they start only while fewer than 256 effects play,
so spell art always has room. An effect goes with its reference at the next
update: a cell unloading, a save loading or an actor removed ends it; an
actor's follows the node its part hangs from ([Actors](actors.md#weapons))
each frame, in first person in the view model's pass. Each plays at its own
point of its loop (an offset by the reference, up to 8 s), so a row of
torches does not flicker in step. TODO(unverified): the original fades by the
object's fade distance, not a fixed one.

An actor's parts are what it wears, holds and carries. A worn part's effect
shapes are drawn unskinned (those skinned to the actor's bones are not
drawn). A weapon's and a quiver's are drawn as the rest of their model is,
skinned shapes at rest, but for a scabbard's and the single arrow's: the
glow is on the sheath node until the weapon is drawn, then in the hand (the
left hand's weapon has none sheathed, and the first person's quiver none).
The distance is taken from where the actor is now, and a see-through actor's
glows fade with it (their particles do not).

**Effect shader.** The shape is unlit: its texture times the emissive colour
and multiple, alpha from the texture, vertex alpha and the material alpha,
blended as its `NiAlphaProperty` says. With *greyscale to palette colour*
(`SLSF1` bit 4) the colour is the palette texture's at (texel green, vertex
red × emissive red); with *greyscale to palette alpha* (bit 5) the alpha is
the palette's at (texel alpha, vertex alpha). The palette is read at its top
mip between its outer texel centres. With *use falloff* (bit 6) the alpha is
scaled from the start to the stop opacity as the cosine of the view angle
goes from the start to the stop angle (smoothstep). Unverified: which vertex
channel picks the palette row.

A heat-warp shape (a refraction shape textured with a normal map, such as
the `warp` of `healfxhand01.nif`) only distorts the screen behind it and is
not drawn: there is no distortion pass for shapes (#40).

**Sequences.** An effect model's `NiControllerManager` sequences play by
name (`mCharge`, `mReady`, `mCastCon`, ...; the model's `mIdle`, `Idle`,
`Loop`, `mReady` or `Forward` when none is asked for), looping or clamped as
each says: node transforms (scale included: vanilla hand art starts at
scale 0.0001), visibility, effect shader floats and colours (alpha,
emissive, UV offset and scale, falloff) and the emitters' birth rate and
active flag. Shader controllers outside the sequences play on their own.
`NiBillboardNode`s turn to the camera: always face, about their long (+Y) axis (mode 1, the ribbons), or about their up (+Z) axis (mode 5, the Z-up cards lying with their face along +Y); `tests/it/billboards_real.rs` checks the modes against the vanilla meshes.

**Placed references at rest.** A model that names a behavior graph
(`BSBehaviorGraphExtraData`) plays, on a placed reference, what that graph
plays when nothing was sent to it: the sequences of the
`BGSGamebryoSequenceGenerator`s under its start states, none, one or several
at once. The sharpening wheel starts in a state that plays only a Havok clip,
so its `Sparks` stay still; a forge plays `Wait`, not the 14 s of `Bellows`.
Where the state the graph is in takes the event `end`, what it leads to
follows once the first of the sequences has run (`mIntro`, then `mIdle`;
`mBegin`, then `mLoop`). The loader thread reads the graph with the model
(`Project::rest_sequences`). Models without a graph, or with one that does
not load, and art attached to a reference or worn by an actor keep the
sequence above. A name the model has no sequence for plays nothing (two
vanilla models). TODO(unverified): that a sequence's `end` text key is the
event the graph takes, and what the original plays for a missing name.
A bench that was used plays what its graph's state says instead
(`Scene::set_playing`; [scripting](scripting.md), Benches): on its effect, and
on the nodes of the reference itself where a sequence moves them.
Activating a reference does not move its effects on to another state yet.

An activator sent an event plays what its graph's state plays from then on,
each sequence from when the state took it up (`Scene::set_playing`,
[Scripting](scripting.md)).

**Particles.** `NiParticleSystem`s are simulated on the CPU, at most 512 a
system and 8192 a frame, and 512 effects playing at most (addon children and
lingering ones included; a new one is refused when full), a particle living
at most 120 seconds: box, cylinder, sphere and mesh-less point emitters
with speed, declination, planar angle, size and life (each with variation),
birth rate and active flag from their controllers; gravity (planar and
spherical) and drag forces; the simple colour modifier (fade in and out,
three colours); the scale and rotation modifiers; atlas cells (subtexture
offsets, left, width, top, height) and the subtexture animation. Particles
are camera-facing quads drawn after the blended geometry, sorted back to
front by system, with the system's effect material. Strip systems
(`BSStripParticleSystem`) are drawn as plain particles; colliders and mesh
emitters' meshes are not done (#208).
A system with no shader property is not drawn (black squares otherwise,
#461); one with a shader and no texture plays on the white fallback, as
the two rune projectiles' additive sparks do. TODO(unverified): what the
original shows for either.

The materials effects bind for themselves (particle systems, animated
shapes, membranes) keep their textures while the effect plays, whatever the
streaming budget, and ask for them again when they are gone; a particle
system is not drawn while a texture of its is on the way (on the white
fallback each quad would be a flat square, #449). A texture that fails to
load leaves the white fallback.

**Add-on models.** A model with a `BSMasterParticleSystem` root is played
on the `BSValueNode`s that name it (`ADDN`), and sends its particles by the
naming node: rotations inside its own file do not count, its translations
do. No public page says how the original composes the two (the Creation
Kit's [AddOnNode](https://ck.uesp.net/wiki/AddOnNode) page only says the
model is put where the node is); the game's models show it. 13 of the 92
turn an emitter inside: the flame, frost, firebolt, spit and dart smoke ones
by a quarter turn that the naming node already holds (on spell projectiles
its +Z lies along the flight axis), so that applying both drops a flame straight
down, and the take-off dust so that both together send four nodes of a ring
straight up. The drain and whisper auras' emitters point down inside and now
go along the naming node too. The street mist's emitter is tilted 2 degrees
and a small dust puff's 4, which is dropped with the rest.
TODO(unverified): that the original does the same, and what it does with a
turned gravity or drag node inside such a file (kept).

**Soft particles.** A material with the `Soft_Effect` flag
(`SkyrimShaderPropertyFlags1` bit 30, nif.xml) fades out where it meets
the geometry behind it, over its `BSEffectShaderProperty`'s *Soft Falloff
Depth* (units): the world's particles are drawn in a pass of their own
(`soft_gpu.rs`) over the scene's depth buffer, bound read-only, and
`fs_soft` scales the alpha (and the colour of additive blends, which do not
read it) by `clamp((scene depth − particle depth) / falloff)`, the depths
being view distances (`near / depth`, reverse infinite Z). Particles without
the flag draw as before. TODO(unverified): the original's exact fade curve
(this one is linear); the `EFSH` particle shader has no soft data, so its
particles are hard.

**Skin particles.** The `EFSH` particle shader (`Scene::set_skin_particles`,
`skin_particles.rs`) births particles over an actor's skin for as long as a
hit shader shows: the shader's texture (and palette), blend, life, speed
along the normal, velocity and acceleration, size and colour keys over the
life, rotation and atlas cells, at the birth rate its ramp-up, full,
ramp-down and persistent counts give (read as births per second over the
whole body; 15 to 250 in vanilla). The emitter is the actor's skinned
bones: a particle is born beside a random point of a random bone segment
(longer ones more often), 24 points chosen a frame, and leaves along the
direction away from the bone. At most 32 systems play and they go with
their actor. TODO(unverified): the original births them over the skin's
triangles, and the units of the ratios, the scale keys (taken as a
half-size) and the variations (taken as full ranges) are not confirmed.

**First person art.** `Scene::set_view_model_effect` is `set_effect` for art
hung from the first person view model's hand nodes: its shapes and particles
are drawn in the view model pass (its projection, over a cleared depth
buffer), so the art sits on the hands as drawn.

**Close up.** `Scene::set_moving_close_up` draws a moving instance in a pass
of its own, over the world and under the view model, with the camera of
`CloseUp`: drawn back along its view and narrowed, so a thing `focus` units
ahead keeps its size on screen and what reaches toward the eye grows little.
The lights and the fog stay those of where it is. The lockpicking view uses
it.

**Addon nodes.** A `BSValueNode` named `AddOnNode##` in an effect model
plays, as an effect of its own following the node, the model of the `ADDN`
record whose node index is the node's value (`Scene::set_addon_models`,
read from the load order once). They are mostly master particle systems
(`BSMasterParticleSystem`, walked like a node): spell impacts, torch and
candle flames. Those of placed references and actors play too.

**Membranes.** An `EFSH` membrane over an actor (`Scene::set_membrane`) is
the actor's skinned shapes drawn again, blended, with a membrane material:
the fill texture (scrolled) tinted by the fill colour and alpha, plus a rim
(`(1 − |n·v|)^falloff`) in the edge colour and alpha, inverted by *edge
effect inverse*; the palette colours the fill with *membrane greyscale
colour*; the holes texture discards where it is below the holes value.

**Model membranes.** `Scene::set_model_membrane` draws a model's shapes
(not its scabbard or effect shapes) again at a transform with a membrane
material: an enchanted weapon's glow. **Skin addons.**
`Scene::set_skin_addons` hangs models over an actor's body, each at a
fixed anchor of its skin ([`skin_samples`], seeded by the piece) that
follows the pose, at a scale and an opacity the caller moves (an opaque
model is blended to fade). Both are asked for every frame and end the
update after the last ask, and with their actor: nothing outlives its
caller. A model attached to a placed instance (`AlternateTextures::attach`:
enchantment art on a weapon on the ground) plays as a placed effect and
goes with the instance.

## Not done in the renderer

Multilayer parallax and the eye type's reflection centres (#194);
screen-space refraction of shapes (#40; water refracts, see
[Water](#water)); particle colliders and effect shapes skinned to an
actor's bones (#208).

## Tests

All need `SKYRIM_DATA` and a GPU. See [Testing](testing.md).

```sh
cargo test -p sky-render --test it headless:: -- --ignored
cargo test -p sky-game --test it cells:: -- --ignored --nocapture
cargo test -p sky-game --test it renders_whiterun_sky -- --ignored --nocapture
cargo test -p sky-game --test it lod_real:: -- --ignored --nocapture
cargo test -p sky-game --test it placement_real:: -- --ignored --nocapture
cargo test -p sky-game --test it models_real:: -- --ignored --nocapture
cargo test -p sky-game --test it textures_real:: -- --ignored --nocapture
cargo test -p sky-game --test it alternate_textures_real:: -- --ignored --nocapture
cargo test -p sky-game --test it materials_real:: -- --ignored --nocapture
cargo test -p sky-render --test it materials_gpu:: -- --ignored --nocapture
```
