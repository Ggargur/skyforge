//! Dialogue: the conversation the player is in, the speaker's lines shown
//! and voiced, the player's choices answered, and the lines scripts make
//! actors say.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_ui::{DialogueEvent, UiLayer};

use super::Session;
use crate::audio::AudioOut;
use crate::dialogue::{self, Conversation, Step};

/// A conversation and what the menu shows of it.
pub(super) struct Talk {
    pub(super) conversation: Conversation,
    /// The topics listed, in the menu's order.
    pub(super) choices: Vec<sky_runtime::TopicChoice>,
    /// The voice of the line being said.
    pub(super) voice: Option<sky_audio::VoiceId>,
}

/// Height of a speaker's mouth over its feet, for where its voice comes
/// from (the head node's own position is not used yet).
pub(super) const SPEAKER_MOUTH_HEIGHT: f32 = 110.0;

impl<A: AudioOut> Session<A> {
    /// The player starts talking to `speaker`: its greeting, then the
    /// topics. Without the dialogue menu there is no conversation.
    pub(super) fn start_dialogue(&mut self, speaker: GlobalFormId) {
        let (Some(sc), Some(ui)) = (self.scripts.as_mut(), self.ui.as_mut()) else {
            return;
        };
        if self.talk.is_some() {
            return;
        }
        let name = match (&self.names, sc.host.base_of(speaker)) {
            (Some(n), Some(base)) => n.full(&self.world, base),
            _ => None,
        }
        .unwrap_or_default();
        let (Some(rt), Some(menu)) = (sc.host.runtime_mut(), ui.dialogue()) else {
            eprintln!("dialogue: no dialogue menu; {name:?} stays silent");
            return;
        };
        let lines = rt.dialogue_start(speaker);
        let lines = dialogue::spoken(rt, self.names.as_ref(), lines);
        eprintln!(
            "dialogue: talking to {name:?} ({:08x}), {} greeting responses",
            speaker.local_id(),
            lines.len()
        );
        menu.open(&name);
        self.talk = Some(Talk {
            conversation: Conversation::new(speaker, lines),
            choices: Vec::new(),
            voice: None,
        });
    }

    /// Ends the conversation the player is in, if any: closed in the
    /// runtime and in the menu (the player died, or a save loads).
    pub(super) fn end_talk(&mut self) {
        let Some(talk) = self.talk.take() else {
            return;
        };
        let speaker = talk.conversation.speaker();
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.dialogue_close(speaker);
        }
        if let Some(menu) = self.ui.as_mut().and_then(UiLayer::dialogue) {
            menu.close();
        }
        eprintln!("dialogue: over");
    }

    /// The conversation goes on: the speaker's lines are shown and
    /// voiced, the player's choices answered. Lines scripts make actors
    /// say (`Say`) are voiced where they stand.
    pub(super) fn update_dialogue(&mut self, dt: f32) {
        if let Some(speaker) = self.smoke.talk_to
            && self.names.is_some()
            && self.ui.as_mut().is_some_and(|u| u.dialogue().is_some())
            && self
                .scripts
                .as_ref()
                .is_some_and(|s| s.host.runtime().is_some() && s.host.base_of(speaker).is_some())
        {
            self.smoke.talk_to = None;
            self.start_dialogue(speaker);
        }
        if let Some(speaker) = self.talk_request.take() {
            self.start_dialogue(speaker);
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let names = self.names.as_ref();
        let mouth = |rt: &Runtime, speaker| {
            rt.position(speaker)
                .map(|p| [p[0], p[1], p[2] + SPEAKER_MOUTH_HEIGHT])
        };
        // Lines said outside a conversation: voiced, their fragments run
        // at once (nothing waits on them yet), subtitles to the log.
        for line in rt.take_say_requests() {
            let said = dialogue::spoken(rt, names, vec![line]);
            for s in said {
                for l in &s.said {
                    eprintln!("say {:08x}: {:?}", s.line.speaker.local_id(), l.text);
                }
                if let (Some(audio), Some(at), Some(l)) = (
                    self.audio.as_mut(),
                    mouth(rt, s.line.speaker),
                    s.said.first(),
                ) && let Some(v) = &l.voice
                {
                    audio.speak(v, at);
                }
                rt.dialogue_line_ended(&s.line);
            }
        }
        let Some(talk) = self.talk.as_mut() else {
            return;
        };
        let speaker = talk.conversation.speaker();
        let Some(menu) = self.ui.as_mut().and_then(UiLayer::dialogue) else {
            // The menus went away under the conversation.
            rt.dialogue_close(speaker);
            self.talk = None;
            return;
        };
        for e in menu.take_events() {
            match e {
                DialogueEvent::Topic(_) if talk.conversation.is_leaving() => {}
                DialogueEvent::Topic(i) => {
                    let Some(choice) = talk.choices.get(i) else {
                        continue;
                    };
                    let lines = rt.dialogue_choose(speaker, choice.topic);
                    eprintln!(
                        "dialogue: topic {i} ({:08x}), {} responses",
                        choice.topic.local_id(),
                        lines.len()
                    );
                    talk.choices.clear();
                    menu.set_topics(&[]);
                    talk.conversation.say(dialogue::spoken(rt, names, lines));
                }
                // Leaving again does not pick another goodbye.
                DialogueEvent::Leave if talk.conversation.is_leaving() => {}
                DialogueEvent::Leave => {
                    let lines = rt.dialogue_end(speaker);
                    talk.choices.clear();
                    menu.set_topics(&[]);
                    talk.conversation.leave(dialogue::spoken(rt, names, lines));
                }
                DialogueEvent::Skip => talk.conversation.skip(),
            }
        }
        if let Some(audio) = self.audio.as_mut() {
            for (id, played) in audio.take_speech_ended() {
                if talk.voice == Some(id) {
                    talk.voice = None;
                    if played {
                        talk.conversation.voice_ended();
                    } else {
                        talk.conversation.voice_failed();
                    }
                }
            }
        }
        for step in talk.conversation.update(dt) {
            match step {
                Step::Say {
                    speaker,
                    text,
                    voice,
                } => {
                    eprintln!(
                        "dialogue: {text:?} ({})",
                        voice.as_deref().unwrap_or("no voice")
                    );
                    menu.subtitle(&text);
                    talk.voice = match (self.audio.as_mut(), voice, mouth(rt, speaker)) {
                        (Some(audio), Some(v), Some(at)) => Some(audio.speak(&v, at)),
                        _ => None,
                    };
                    if talk.voice.is_none() {
                        talk.conversation.voice_failed();
                    }
                }
                Step::Silence => {
                    menu.subtitle("");
                    if let (Some(audio), Some(v)) = (self.audio.as_mut(), talk.voice.take()) {
                        audio.stop_speech(v);
                    }
                }
                Step::Ended(line) => rt.dialogue_line_ended(&line),
                Step::Topics => {
                    talk.choices = rt.dialogue_topics(speaker);
                    let topics = dialogue::menu_topics(rt, names, &talk.choices);
                    eprintln!(
                        "dialogue: topics {:?}",
                        topics.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()
                    );
                    if topics.is_empty() {
                        // Nothing to ask: the conversation is over.
                        let lines = rt.dialogue_end(speaker);
                        talk.conversation.leave(dialogue::spoken(rt, names, lines));
                    } else {
                        menu.set_topics(&topics);
                        if let Some(i) = self.smoke.talk_topic.take() {
                            menu.choose(i.min(topics.len() - 1));
                        }
                    }
                }
                Step::Close => {
                    // After a response flagged goodbye the conversation
                    // is still on in the runtime; no goodbye is picked.
                    rt.dialogue_close(speaker);
                    menu.close();
                    eprintln!("dialogue: over");
                }
            }
        }
        if talk.conversation.is_closed() {
            self.talk = None;
        }
    }
}
