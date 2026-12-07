# Audio

`sky-audio` decodes the game's sound files, mixes them and plays them.
Decoding and mixing never run on the main thread.

## Formats

| Format | Used for | Notes |
|---|---|---|
| WAV | Effects | PCM 8/16/24/32, float, extensible, IMA and MS ADPCM |
| xWMA (`.xwm`) | Music, ambience | Through `karbon-audio-lgpl`, a pure Rust port of FFmpeg's WMA decoder (LGPL-2.1+) |
| FUZ | Voice | The audio is decoded; the lip data is skipped |

Every vanilla sound file decodes: 81 606 files. xWMA output matches FFmpeg to
under 1e-9 relative error on the sampled files.

## Engine

- **Decoding** runs on loader threads, with an LRU clip cache. Files over 12 s
  stream from their own decode thread.
- **Mixer:** resampling, pitch, equal-power pan, 3D attenuation on a
  five-point curve, fades, and categories with volume and pause.
- **Output** runs on its own thread, to one of three backends:

  | Backend | When |
  |---|---|
  | Device (cpal) | Default |
  | Null | `--no-audio`, no `audio-device` feature, or the device fails to open |
  | Manual | Tests |

## What plays in the viewer

**Ambience**

- Looping sound markers play near the listener, with hysteresis.
- The acoustic space plays its ambient loop: a placed box or sphere first,
  else the cell's `XCAS`.
- Exterior region sounds: loops play; one-shots roll their chance.

**Music.** The first of these that names a track wins:

1. the script stack (`MusicType.Add`);
2. the cell (`XCMO`);
3. the region (`RDMO`);
4. the worldspace (`ZNAM`).

Single, Silent and Palette tracks are handled, with their fades.

**Footsteps.** Actors within 2048 units play a sound on their behavior
graph's foot events, at their feet. The sound is looked up through the armor
addon's footstep set, then the gait, the default material and the impact data.

**Scripts.** `Sound.Play`, `PlayAndWait`, `StopInstance`, `SetInstanceVolume`,
`MusicType.Add` and `Remove`, and the `SoundCategory` functions are bound.

## Cost

Mixing takes about 0.3% of a core, with no underruns in the test runs. The
main thread spends about 0.01 ms a frame on audio.

## Not done

Ground material for footsteps, music conditions and combat music, reverb,
weather-driven sounds, speaker matrices and HRTF, lip sync (#98).

## Tests

```sh
cargo test -p sky-audio --release --test real_data -- --ignored --nocapture
cargo test -p sky-game --release --test audio_real -- --ignored --nocapture
```
