# Audio

`sky-audio` decodes the game's sound files, mixes them and plays them.
Decoding and mixing never run on the main thread.

## Formats

| Format | Used for | Notes |
|---|---|---|
| WAV | Effects | PCM 8/16/24/32, float, extensible, IMA and MS ADPCM |
| xWMA (`.xwm`) | Music, ambience | Through `karbon-audio-lgpl`, a pure Rust port of FFmpeg's WMA decoder (LGPL-2.1+) |
| FUZ | Voice | The audio is decoded; the lip data is parsed (`Lip`) for [dialogue](dialogue.md) |

Every vanilla sound file decodes: 81 606 files. xWMA output matches FFmpeg to
under 1e-9 relative error on the sampled files.

## Engine

- **Decoding** runs on loader threads, with an LRU clip cache. Files over 12 s
  stream from their own decode thread.
- **Mixer:** resampling, pitch, equal-power pan, 3D attenuation on a
  five-point curve, fades, and categories with volume and pause. A voice
  can start part way into its file and replay a loop region (`MUST` `LNAM`).
  A paused category's voices keep their place and their clock
  (`played_seconds`); one stopped meanwhile goes at once. The game pauses
  the spoken lines this way under menus ([Dialogue](dialogue.md)).
- **Reverb:** one send bus. Each voice sends its output model's share
  (`SOPM` reverb send) to it. The reverb has early reflections, then eight
  damped comb filters per side and four allpasses (a Schroeder/Freeverb
  design). It is driven by the I3DL2-style `REVB` fields: decay, HF ratio,
  room, reflections and reverb levels, delays, diffusion and density.
  Switching the reverb off fades its tail out over 0.25 s.
- **Output** runs on its own thread, to one of three backends:

  | Backend | When |
  |---|---|
  | Device (cpal) | Default |
  | Null | `--no-audio`, no `audio-device` feature, or the device fails to open |
  | Manual | Tests |

A device lost while running (unplugged, the sound server gone) is mixed for
without output and the default one is opened again, once a second until it
works. An underrun and the other errors that leave the stream running are
passed over.

## What plays in the viewer

**Ambience**

- Looping sound markers, and the loops of movable statics, activators and
  lights (`MSTT`, `ACTI`, `LIGH` `SNAM`: fires, torches, waterfalls) and
  of doors (`DOOR` `BNAM`, one record in the masters), play
  near the listener, with hysteresis. The mixer has no limit on voices. Outdoors
  the worldspace's persistent cell's markers count too. A marker that is
  disabled (by its record, a script or its enable parent) is silent, and
  plays once enabled: a word wall ends its chant this way.
- The acoustic space plays its ambient loop and sets the reverb: a placed
  box or sphere first, else the cell's `XCAS` (`ASPC` `BNAM` names the
  `REVB`).
- Exterior region sounds: loops play; one-shots roll their chance. Each
  sound plays only in the weather classes its flags name (pleasant,
  cloudy, rainy, snow); a sound without a class plays in any weather.

**Doors and containers.** A door of a shown cell that swings (the
activate key, a person, `SetOpen`, its closing behind whoever opened it)
is heard at its place; so is a load door the player activates or walks into,
placeless.
A container is heard as its menu comes up and as it goes. The record's
sounds are `DOOR` `SNAM`/`ANAM` and `CONT` `SNAM`/`QNAM`; a model whose
`Open` and `Close` sequences name a sound (`Sound: DRScBarrelOpen` in a
text key, a `SOUN` or `SNDR`) has that played instead, and both for a
container flagged "Allow Sounds When Animation"; a load door's too. A
person who goes through a load door near the player, or comes in by one, is
heard as that door opening, and so is a load door a script has the player
activate. Nothing sounds for a cell or a save that loads with a door open.
A thing's sound out of earshot is not started, nor one that loops.

**Activators.** An `ACTI` activated by anyone, by hand or by a script, plays
its `VNAM` at its place (CK wiki "Activator"), unless its activation is
blocked (TODO(unverified)). A container a person or a script activates makes
no sound: the port swings none without the menu.

**Items.** What happens to the player's items is heard placeless: picked up
(from the world, a container's list, a pocket, and once for "Take All"),
put into a container or planted, put on, taken off, eaten, drunk or put on
a weapon. Dropped, it is heard where it falls. The record's sounds are
`YNAM` (up), `ZNAM` (down) and an `ALCH`'s `ENIT` use sound; without its
own, the default object for its kind (`DOBJ` `PUSW`, `PDSW`, `PUSA`...:
weapon records name none). One enchanted at play sounds as its base, a
brewed potion or poison as `RestoreHealth01` (TODO(unverified)). Equipping sounds as picking up, unequipping as
putting down (TODO(unverified)). An ingredient eaten, buying and selling
are silent. Books and notes sound as they open and close, books as a page
turns (`ITMBookOpen` and its kin, by their editor ids). What scripts and
followers do with items is silent.

**Weather.** Outdoors, the weathers shown play their `SNAM` loops: default,
precipitation and wind. Through a transition the old weather's loops fade
out and the new one's fade in. Precipitation follows the weather's
precipitation fade points. Lightning strikes at the weather's thunder
frequency, and only once the thunder has faded in. A strike flashes the
lightning colour on the sky and the ambient light. One of the weather's
thunder sounds follows 0.4 to 3 s later.

**Music.** These music types may play:

- the types scripts added (`MusicType.Add`), and `MUSSpecialWordOfPower`
  when `Game.TeachWord` teaches a new word (three tracks, plays one
  selection; TODO(unverified): that `TeachWord` is what starts it in the
  original);
- the combat type (`DOBJ` `BTMS`, `MUSCombat`), while anyone attacks the
  player;
- the location's: the cell's (`XCMO`), else its region's (`RDMO`), else
  the worldspace's (`ZNAM`).

The type with the lowest `PNAM` priority number plays. On a tie the newer
one wins: a script type, then combat, then the location. The type flags
then decide what happens (while the cell the player
arrived in is still being read, the music of the place left goes on):

| Flag | Effect |
|---|---|
| Ducks current track | Plays over the track, which goes on lowered by the type's ducking (dB); it comes back up when the type is done. A ducking type of higher priority does so to one that itself plays over another |
| Abrupt transition | Takes over at once |
| (neither) | Waits for the playing track's next cue point (`FNAM`); there the track's finale (`BNAM`) plays as it fades |
| Does not queue | Dropped when added while another type wins |
| Plays one selection | Leaves the stack after one track |
| Cycle / maintain order | Tracks in order, else at random |

A track is picked only if its conditions pass on the player. Vanilla
uses this for day and night tracks (`GetCurrentTime`), dragon fights
(`GetCombatTargetHasKeyword ActorTypeDragon`) and the Dawnguard eclipse
(`GetIsCurrentWeather`). Single, Silent and Palette tracks are handled,
with their fades and loop regions.

**Footsteps.** Actors within 2048 units play a sound on their behavior
graph's foot events (`FootLeft`, `FootRight`, `FootSprintLeft`...), at
their feet. So does the player, on its own graph's events, in first and
third person (see [Actors](actors.md#the-players-graph)). The swimming
strokes their graphs name (`SoundPlay.FSTSwimSwim`, `FSTSwimTread`) go the
same way. Each foot event
is one sound, so how often a blend raises them is the graph's matter (see
[Actors](actors.md)): on rough ground they come as often as the walk or run
clip's two a cycle. Only while its
graph's project is still loading, or when it cannot be read, are the
player's footfalls timed from its movement instead: alternate feet, about
two a second walking and three running.

The sound is looked up through the armor addon's footstep set, then the
gait, then the impact data set's entry for the ground's material. To find
the material, a ray is cast down into the collision under the foot:

- On a placed object, the Havok material of the triangle or primitive hit
  names a `MATT`. The id is the CRC-32 of the lowercase `MATT` name, as in
  nif.xml's `SkyrimHavokMaterial`.
- On the landscape, the texture that shows most at that point gives its
  `LTEX` `MNAM`, else the `DOBJ` default land material.

A material with no entry in the set uses its parent's (`MATT` `PNAM`). An
unknown ground uses stone or wood indoors and dirt or grass outdoors.

**Animations.** An actor's behavior graph names its sounds in events:
`SoundPlay.<editor id>` plays that `SNDR` or `SOUN` once per event at the
actor's head height (the player's at the player, from its third-person
graph, which runs in first person too), `SoundStop.` cuts it and
`SoundRelease.` ends its loop (voices, taunts, shields, bows, work at
benches, wing beats). A looping sound plays once per actor, follows it and
goes with it, or stops when the actor dies; a one-shot of one that dies (its
cry) is still heard. A one-shot named so that starts out of earshot is not
started, and one whose record is not read within half a second is dropped.

A weapon's draw, sheathe and swing are its record's (`WEAP` `NAM9`, `NAM8`,
`TNAM`: xEdit's "Equip Sound", "Unequip Sound" and "Attack Fail Sound"),
on the graph's `weaponDraw`, `weaponSheathe`, `weaponSwing` and
`weaponLeftSwing`. A swing of a bare fist has no weapon's sound, whatever the
other hand holds. The same event again within 0.1 s is one.

How often: in 30 s at a spot in Whiterun the graphs asked for 18 sounds, 3
of them in earshot (wood chopping), and in the Bannered Mare for none;
beside a bandit in Embershard Mine for 47, of which 17 named sounds (others'
pickaxes), 12 swings and a draw were heard. The mixer has no limit on voices.

**Scripts.** `Sound.Play`, `PlayAndWait`, `StopInstance`, `SetInstanceVolume`,
`MusicType.Add` and `Remove`, and the `SoundCategory` functions are bound.

## Cost

Mixing takes about 0.3% of a core, with no underruns in the test runs. The
main thread spends about 0.01 ms a frame on audio.

## Guesses

- The thunder frequency is read as tenths of a second between strikes.
- The flash brightness, the thunder delay and the player's cadence.
- Whether a door or container plays its model's sound, its record's or
  both, and when in the swing.
- Whether a placed light plays its `SNAM` (UESP: "Holding Sound") or only
  a torch held in the hand does.
- Where on an actor its sounds come from (head height is used), whether
  the swing's sound plays when the blow lands, and how `SoundRelease` ends
  a loop (it is cut).
- Where in a music track the playing position is: counted from the
  frames it is heard, not read back from the mixer.
- The fade of a track cut at a cue point.

## Not done

See #163: speaker matrices and HRTF, `SNDR` conditions and
alternates, one-shots on sound markers, the boss music type
(`MUSCombatBoss`), checking the attenuation curve against the game.

## Tests

```sh
cargo test -p sky-audio --test it real_data:: -- --ignored --nocapture
cargo test -p sky-game --test it audio_real:: -- --ignored --nocapture
cargo test -p sky-game --test it action_sounds_real:: -- --ignored --nocapture
```
