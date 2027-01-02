//! A recording [`AudioOut`] for tests: what the game asked of the output,
//! and voices that end when the test says so. A [`FakeAudio::timed`] one
//! also ends each spoken line after its file's length, in the frames'
//! time, so that a scene takes as long as its lines.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sky_audio::{Event, Listener, PlayParams, VoiceId};
use sky_vfs::Vfs;

use super::AudioOut;
use super::bank::VOICE_CATEGORY;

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
    /// How far every voice has played ([`AudioOut::played_seconds`]),
    /// except the timed lines.
    pub seconds: f32,
    /// Where the lengths of the spoken lines are read from.
    lines: Option<Arc<Vfs>>,
    /// The lines being timed: seconds played and length.
    timed: BTreeMap<VoiceId, (f32, f32)>,
}

impl FakeAudio {
    /// One whose spoken lines last as long as their files in `vfs`. A line
    /// without a readable file fails, as with the real output, and lasts
    /// by its text.
    pub fn timed(vfs: &Arc<Vfs>) -> FakeAudio {
        FakeAudio {
            lines: Some(Arc::clone(vfs)),
            ..FakeAudio::default()
        }
    }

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
        self.timed.remove(&id);
        self.events.push(Event::Finished(id));
    }
}

impl AudioOut for FakeAudio {
    fn play(&mut self, path: &str, params: PlayParams) -> VoiceId {
        self.next += 1;
        self.playing
            .insert(self.next, (path.to_owned(), params.clone()));
        self.played.push((self.next, path.to_owned()));
        if params.category == VOICE_CATEGORY
            && let Some(vfs) = &self.lines
        {
            let file = vfs.read(path).map_err(|e| e.to_string());
            let info = file.and_then(|b| sky_audio::probe(&b).map_err(|e| e.to_string()));
            match info {
                Ok(info) => {
                    self.timed.insert(self.next, (0.0, info.seconds() as f32));
                }
                Err(e) => {
                    self.playing.remove(&self.next);
                    self.events.push(Event::Failed(self.next, e));
                }
            }
        }
        self.next
    }
    fn stop(&mut self, id: VoiceId, _: f32) {
        self.stopped.push(id);
        self.timed.remove(&id);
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
        let at = self.timed.get(&id).map_or(self.seconds, |t| t.0);
        self.playing.contains_key(&id).then_some(at)
    }
    fn advance(&mut self, seconds: f32) {
        if self.categories.get(&VOICE_CATEGORY).is_some_and(|c| c.1) {
            return;
        }
        let mut over = Vec::new();
        for (&id, (played, length)) in &mut self.timed {
            *played += seconds;
            if *played >= *length {
                over.push(id);
            }
        }
        for id in over {
            self.finish(id);
        }
    }
    fn update(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    fn set_reverb(&mut self, reverb: Option<sky_audio::ReverbParams>) {
        self.reverb = reverb;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mono 16-bit WAV of `frames` frames at 1000 Hz.
    fn wav(frames: u32) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend((36 + frames * 2).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1000u32.to_le_bytes());
        b.extend(2000u32.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((frames * 2).to_le_bytes());
        b.resize(b.len() + frames as usize * 2, 0);
        b
    }

    #[test]
    fn a_timed_line_ends_after_its_files_length() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("line.wav"), wav(1500)).expect("written");
        let vfs = Arc::new(Vfs::builder().loose_dir(dir.path()).build().expect("vfs"));
        let mut a = FakeAudio::timed(&vfs);
        let speech = PlayParams {
            category: VOICE_CATEGORY,
            ..PlayParams::default()
        };
        let line = a.play("line.wav", speech.clone());
        let other = a.play("line.wav", PlayParams::default());
        let gone = a.play("none.wav", speech);
        // No file: it fails, as with the real output.
        assert!(matches!(a.update()[..], [Event::Failed(id, _)] if id == gone));
        a.advance(1.0);
        assert_eq!(a.played_seconds(line), Some(1.0));
        assert!(a.update().is_empty());
        // Held voices do not move.
        a.set_category(VOICE_CATEGORY, 1.0, true);
        a.advance(9.0);
        a.set_category(VOICE_CATEGORY, 1.0, false);
        a.advance(0.6);
        assert_eq!(a.update(), [Event::Finished(line)]);
        // Only spoken lines are timed.
        assert!(a.is_active(other) && !a.is_active(line));
    }
}
