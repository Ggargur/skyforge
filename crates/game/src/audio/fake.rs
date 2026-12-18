//! A recording [`AudioOut`] for tests: what the game asked of the output,
//! and voices that end when the test says so.

use std::collections::HashMap;

use sky_audio::{Event, Listener, PlayParams, VoiceId};

use super::AudioOut;

/// What the game asked of the output.
#[derive(Default)]
pub struct FakeAudio {
    pub next: VoiceId,
    pub playing: HashMap<VoiceId, (String, PlayParams)>,
    pub played: Vec<(VoiceId, String)>,
    pub stopped: Vec<VoiceId>,
    pub volumes: Vec<(VoiceId, f32)>,
    pub categories: HashMap<u32, (f32, bool)>,
    pub listener: Option<Listener>,
    pub events: Vec<Event>,
    pub reverb: Option<sky_audio::ReverbParams>,
    /// How far every voice has played ([`AudioOut::played_seconds`]).
    pub seconds: f32,
}

impl FakeAudio {
    /// The voice playing `path`.
    pub fn voice(&self, path: &str) -> Option<VoiceId> {
        self.playing
            .iter()
            .find(|(_, (p, _))| p == path)
            .map(|(id, _)| *id)
    }

    /// Ends a voice as if its file ran out.
    pub fn finish(&mut self, id: VoiceId) {
        self.playing.remove(&id);
        self.events.push(Event::Finished(id));
    }
}

impl AudioOut for FakeAudio {
    fn play(&mut self, path: &str, params: PlayParams) -> VoiceId {
        self.next += 1;
        self.playing
            .insert(self.next, (path.to_owned(), params.clone()));
        self.played.push((self.next, path.to_owned()));
        self.next
    }
    fn stop(&mut self, id: VoiceId, _: f32) {
        self.stopped.push(id);
        if self.playing.remove(&id).is_some() {
            self.events.push(Event::Finished(id));
        }
    }
    fn set_position(&mut self, _: VoiceId, _: [f32; 3]) {}
    fn set_volume(&mut self, id: VoiceId, volume: f32) {
        self.volumes.push((id, volume));
    }
    fn set_category(&mut self, category: u32, volume: f32, paused: bool) {
        self.categories.insert(category, (volume, paused));
    }
    fn set_listener(&mut self, listener: Listener) {
        self.listener = Some(listener);
    }
    fn is_active(&self, id: VoiceId) -> bool {
        self.playing.contains_key(&id)
    }
    fn played_seconds(&self, id: VoiceId) -> Option<f32> {
        self.playing.contains_key(&id).then_some(self.seconds)
    }
    fn update(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    fn set_reverb(&mut self, reverb: Option<sky_audio::ReverbParams>) {
        self.reverb = reverb;
    }
}
