//! `sky-audio`: the sound engine.
//!
//! - Decoding: WAV ([`wav`]: PCM, IMA and Microsoft ADPCM), xWMA ([`xwm`])
//!   and FUZ voice files ([`fuz`]), through [`clip::decode`] (whole files)
//!   or [`clip::Decoder`] (block by block, for streaming).
//! - Mixing: [`mixer`] resamples, attenuates by distance (a `SOPM`-style
//!   five-point curve), pans and sums voices on the output thread, with a
//!   room [`reverb`] on a send bus.
//! - [`Engine`]: the game-thread API (play, stop, move, categories), with
//!   loading and decoding on worker threads and output to the sound device
//!   (feature `device`), a real-time null output, or manual rendering.

pub mod clip;
#[cfg(feature = "device")]
mod device;
pub mod engine;
pub mod error;
pub mod fuz;
pub mod lip;
pub mod mixer;
pub mod reverb;
pub mod riff;
pub mod wav;
pub mod xwm;

pub use clip::{Clip, Decoder, Info, Kind, decode, probe, sniff};
pub use engine::{Backend, Engine, EngineConfig, EngineStats, Event, Reader};
pub use error::{AudioError, Result};
pub use lip::{Lip, LipFrame};
pub use mixer::{Attenuation, Listener, LoopRegion, MixEvent, PlayParams, VoiceId};
pub use reverb::ReverbParams;
