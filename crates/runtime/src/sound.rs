//! Sound natives (`Sound`, `MusicType`, `SoundCategory`): scripts ask, the
//! host plays. Requests queue up for [`crate::Runtime::take_sound_requests`];
//! the host reports finished instances with
//! [`crate::Runtime::sound_finished`], which wakes `PlayAndWait`.
//!
//! Semantics from the CK wiki pages of the three scripts: `Sound.Play`
//! returns a playback instance id (0 on failure), `PlayAndWait` is latent
//! and returns once the sound ends, `StopInstance` and `SetInstanceVolume`
//! take an instance id, `MusicType.Add`/`Remove` push and pop a music type
//! on the music stack, and `SoundCategory` mutes, pauses and scales.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, NativeResult, StackId, Value, Vm};

use crate::natives::{Native, Shared, float, form_arg, int, lock, this_form};
use crate::state::State;

/// Requests kept at most; the oldest are dropped past it.
pub const MAX_SOUND_REQUESTS: usize = 1024;

/// What scripts asked of the sound system.
#[derive(Debug, Clone, PartialEq)]
pub enum SoundRequest {
    /// Play the `SOUN` `sound` at `source` (a reference; `None` plays it
    /// unpositioned). `instance` is what the script got back.
    Play {
        instance: i32,
        sound: GlobalFormId,
        source: Option<GlobalFormId>,
    },
    Stop {
        instance: i32,
    },
    /// Linear volume, 0..=1.
    SetVolume {
        instance: i32,
        volume: f32,
    },
    /// `MusicType.Add`: push on the music stack.
    MusicAdd(GlobalFormId),
    /// `MusicType.Remove`.
    MusicRemove(GlobalFormId),
    /// A `SoundCategory` change: only the given parts change.
    Category {
        category: GlobalFormId,
        volume: Option<f32>,
        frequency: Option<f32>,
        muted: Option<bool>,
        paused: Option<bool>,
    },
}

/// A play a `PlayAndWait` waits on: the instance, the `SOUN` and where it
/// plays from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundPlay {
    pub instance: i32,
    pub sound: GlobalFormId,
    pub source: Option<GlobalFormId>,
}

/// The sound side of the shared state.
#[derive(Debug, Default)]
pub(crate) struct Sounds {
    pub(crate) next_instance: i32,
    pub(crate) requests: VecDeque<SoundRequest>,
    /// `PlayAndWait` stacks by instance.
    pub(crate) waiting: HashMap<i32, StackId>,
    /// What each waited-on instance plays: a save keeps it, and a load
    /// plays it again ([`crate::snapshot`]).
    pub(crate) plays: HashMap<i32, SoundPlay>,
    /// Plays dropped at the cap before the host saw them: a
    /// `PlayAndWait` on one returns at the next take.
    pub(crate) dropped_plays: Vec<i32>,
    pub dropped: u64,
}

impl Sounds {
    pub(crate) fn push(&mut self, r: SoundRequest) {
        if self.requests.len() >= MAX_SOUND_REQUESTS {
            if let Some(SoundRequest::Play { instance, .. }) = self.requests.pop_front()
                && self.waiting.contains_key(&instance)
            {
                self.dropped_plays.push(instance);
            }
            self.dropped += 1;
        }
        self.requests.push_back(r);
    }

    pub(crate) fn new_instance(&mut self) -> i32 {
        self.next_instance = self.next_instance.checked_add(1).unwrap_or(1);
        self.next_instance
    }

    pub fn take(&mut self) -> Vec<SoundRequest> {
        self.requests.drain(..).collect()
    }

    /// Waited-on plays that were dropped (see [`Sounds::push`]).
    pub fn take_dropped_plays(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.dropped_plays)
    }

    /// The stack waiting on `instance`, if any (forgotten).
    pub fn finished(&mut self, instance: i32) -> Option<StackId> {
        self.plays.remove(&instance);
        self.waiting.remove(&instance)
    }
}

type Res = Result<Value, String>;

fn this_sound(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    match st.form_type(id) {
        "Sound" => Ok(id),
        _ => Err(format!("{id:?} is not a Sound")),
    }
}

/// Starts a play; returns the instance id.
fn start(st: &mut State, c: &NativeCall<'_>) -> Result<i32, String> {
    let sound = this_sound(st, c)?;
    let source = form_arg(c, 0);
    let instance = st.sounds.new_instance();
    st.sounds.push(SoundRequest::Play {
        instance,
        sound,
        source,
    });
    Ok(instance)
}

fn play(st: &mut State, c: &NativeCall<'_>) -> Res {
    Ok(Value::Int(start(st, c)?))
}

fn stop_instance(st: &mut State, c: &NativeCall<'_>) -> Res {
    let instance = int(c, 0, 0);
    st.sounds.push(SoundRequest::Stop { instance });
    Ok(Value::None)
}

fn set_instance_volume(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.sounds.push(SoundRequest::SetVolume {
        instance: int(c, 0, 0),
        volume: float(c, 1, 1.0).clamp(0.0, 1.0),
    });
    Ok(Value::None)
}

fn this_typed(st: &mut State, c: &NativeCall<'_>, class: &str) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.form_type(id) == class {
        Ok(id)
    } else {
        Err(format!("{id:?} is not a {class}"))
    }
}

fn music_add(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_typed(st, c, "MusicType")?;
    st.sounds.push(SoundRequest::MusicAdd(id));
    Ok(Value::None)
}

fn music_remove(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_typed(st, c, "MusicType")?;
    st.sounds.push(SoundRequest::MusicRemove(id));
    Ok(Value::None)
}

fn category(st: &mut State, c: &NativeCall<'_>, change: impl FnOnce(&mut SoundRequest)) -> Res {
    let category = this_typed(st, c, "SoundCategory")?;
    let mut r = SoundRequest::Category {
        category,
        volume: None,
        frequency: None,
        muted: None,
        paused: None,
    };
    change(&mut r);
    st.sounds.push(r);
    Ok(Value::None)
}

macro_rules! category_fns {
    ($($name:ident: $field:ident = $value:expr;)*) => {
        $(fn $name(st: &mut State, c: &NativeCall<'_>) -> Res {
            let v = $value(c);
            category(st, c, |r| {
                if let SoundRequest::Category { $field, .. } = r {
                    *$field = Some(v);
                }
            })
        })*
    };
}

category_fns! {
    category_mute: muted = |_| true;
    category_unmute: muted = |_| false;
    category_pause: paused = |_| true;
    category_unpause: paused = |_| false;
    category_set_volume: volume = |c| float(c, 0, 1.0).clamp(0.0, 1.0);
    category_set_frequency: frequency = |c| float(c, 0, 1.0).clamp(0.0, 1.0);
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Sound", "Play") => play,
        ("Sound", "StopInstance") => stop_instance,
        ("Sound", "SetInstanceVolume") => set_instance_volume,
        ("MusicType", "Add") => music_add,
        ("MusicType", "Remove") => music_remove,
        ("SoundCategory", "Mute") => category_mute,
        ("SoundCategory", "UnMute") => category_unmute,
        ("SoundCategory", "Pause") => category_pause,
        ("SoundCategory", "UnPause") => category_unpause,
        ("SoundCategory", "SetVolume") => category_set_volume,
        ("SoundCategory", "SetFrequency") => category_set_frequency,
        _ => return crate::weather::function(class, name),
    })
}

/// Binds the latent `Sound.PlayAndWait`: it starts the play and suspends
/// the stack until the host reports the instance finished.
pub(crate) fn register_latent(vm: &mut Vm, shared: &Shared) {
    let s = Arc::clone(shared);
    vm.register_native("Sound", "PlayAndWait", move |c| {
        let mut st = lock(&s);
        match start(&mut st, c) {
            Ok(instance) => {
                st.sounds.waiting.insert(instance, c.stack);
                if let Some(SoundRequest::Play { sound, source, .. }) = st.sounds.requests.back() {
                    let play = SoundPlay {
                        instance,
                        sound: *sound,
                        source: *source,
                    };
                    st.sounds.plays.insert(instance, play);
                }
                NativeResult::Suspend
            }
            Err(e) => NativeResult::Error(e),
        }
    });
}
