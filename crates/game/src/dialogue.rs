//! A conversation with an actor, between the runtime's dialogue
//! (`sky_runtime::dialogue`), the dialogue menu (`sky_ui::DialogueMenu`)
//! and the voice (`audio`).
//!
//! [`Conversation`] is the timing of it and nothing else: the runtime
//! picks the responses, the caller resolves their texts and carries out
//! the [`Step`]s (show a subtitle and play a voice file, run a response's
//! end fragment, show the topic list, close the menu).
//!
//! A response is one or more spoken lines. A line lasts as long as its
//! voice file plays plus a pause ([`line_pause`]); a line without a voice file (or
//! whose file is missing) lasts by the length of its text
//! ([`text_seconds`]). The player may skip a line. After the last line of
//! a response its end fragment runs; when nothing is left to say the
//! topic list shows, or the conversation closes after a goodbye.
//!
//! The speaker's face (lips, emotion, the head toward the player), the
//! speaker standing and turning to the player, and walking away ending the
//! conversation are the session's ([`crate::session`], `talk`).
//!
//! Not modelled: the camera closing in, and the player's own lines being
//! voiced (they are silent in the game too).

use std::collections::VecDeque;

use sky_loadorder::GlobalFormId;
use sky_runtime::{DialogueLine, DialogueText, ObjectNames, Runtime, TopicChoice};
use sky_ui::DialogueTopic;

use crate::names::Names;

/// Silence after a voiced line, seconds, when the load order sets none:
/// `Skyrim.esm`'s `fGameplayVoiceFilePadding` (the CK wiki's list of
/// settings, "Category:Settings", gives 0.25; the game's own data wins).
pub const LINE_PAUSE: f32 = 0.5;
/// The longest pause taken from a load order.
const MAX_LINE_PAUSE: f32 = 10.0;

/// The pause after a voiced line: the game setting
/// `fGameplayVoiceFilePadding` as read, [`LINE_PAUSE`] for one that is
/// missing or no pause at all.
pub fn line_pause(setting: Option<f32>) -> f32 {
    setting
        .filter(|s| (0.0..=MAX_LINE_PAUSE).contains(s))
        .unwrap_or(LINE_PAUSE)
}
/// A voiced line whose end was never reported is given up on after this
/// many seconds.
pub const VOICE_TIMEOUT: f32 = 60.0;

/// Seconds a line without voice stays up: reading time, within bounds.
pub fn text_seconds(text: &str) -> f32 {
    (text.chars().count() as f32 * 0.065).clamp(2.0, 12.0)
}

/// One spoken line of a response, ready to show and play.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// The subtitle (empty: none).
    pub text: String,
    /// The voice file, when the speaker has a voice.
    pub voice: Option<String>,
    /// The response's emotion: its kind and value (see
    /// [`crate::speech_face`]).
    pub emotion: Option<(u32, u32)>,
}

/// A response with its lines resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken {
    pub line: DialogueLine,
    pub said: Vec<Said>,
}

/// What the caller does next.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Show the subtitle and play the voice file at the speaker.
    Say {
        speaker: GlobalFormId,
        text: String,
        voice: Option<String>,
        emotion: Option<(u32, u32)>,
        /// The response's subtitle shows at any distance.
        forced: bool,
        /// The output model it is heard through, when not the default.
        output: Option<GlobalFormId>,
    },
    /// Stop the voice playing and hide the subtitle.
    Silence,
    /// The response was said to the end: its end fragment runs.
    Ended(DialogueLine),
    /// Nothing left to say: show the player's topics.
    Topics,
    /// The conversation is over: close the menu.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Wait {
    /// For the voice to end (seconds left before giving up).
    Voice(f32),
    /// For this many seconds.
    Timer(f32),
}

#[derive(Debug)]
struct Current {
    line: DialogueLine,
    rest: VecDeque<Said>,
    wait: Wait,
    /// The text of the line being said, for when its voice fails.
    text: String,
    /// Its end fragment has run already ([`Conversation::settle`]).
    done: bool,
}

/// The timing of a conversation (see the module docs).
#[derive(Debug)]
pub struct Conversation {
    speaker: GlobalFormId,
    queue: VecDeque<Spoken>,
    current: Option<Current>,
    /// The topic list is up.
    listening: bool,
    /// Close once nothing is left to say.
    leaving: bool,
    closed: bool,
    /// The end fragments were handed out ([`Conversation::settle`]).
    settled: bool,
    /// Silence after a voiced line, seconds.
    pause: f32,
}

impl Conversation {
    /// A conversation with `speaker` that opens with `lines` (its
    /// greeting; none: straight to the topics).
    pub fn new(speaker: GlobalFormId, lines: Vec<Spoken>) -> Conversation {
        let mut c = Conversation {
            speaker,
            queue: VecDeque::new(),
            current: None,
            listening: false,
            leaving: false,
            closed: false,
            settled: false,
            pause: LINE_PAUSE,
        };
        c.say(lines);
        c
    }

    /// `speaker` says `lines` and nothing else (a line a script asked
    /// for): the conversation closes after the last, without topics.
    pub fn lines(speaker: GlobalFormId, lines: Vec<Spoken>) -> Conversation {
        let mut c = Conversation::new(speaker, lines);
        c.leaving = true;
        c
    }

    /// The same with `pause` seconds after each voiced line ([`line_pause`]).
    pub fn with_pause(mut self, pause: f32) -> Conversation {
        self.pause = pause;
        self
    }

    pub fn speaker(&self) -> GlobalFormId {
        self.speaker
    }

    /// The topic list is up and the speaker silent.
    pub fn is_listening(&self) -> bool {
        self.listening
    }

    /// The player left or the speaker said goodbye: the menu closes once
    /// nothing is left to say, and leaving again changes nothing.
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    /// The menu was told to close.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The speaker says `lines` next (the answer to a topic), in place of
    /// what it was saying.
    pub fn say(&mut self, lines: Vec<Spoken>) {
        self.queue = lines.into();
        self.listening = false;
        // What was settled is only the line being said and those it
        // replaces: the new ones end as any.
        let settled = std::mem::take(&mut self.settled);
        if let Some(c) = self.current.as_mut() {
            c.done |= settled;
            // The line being said is cut by the next update.
            c.rest.clear();
            c.wait = Wait::Timer(0.0);
        }
    }

    /// `lines` are said after what is being said and waits to be.
    pub fn append(&mut self, lines: Vec<Spoken>) {
        self.queue.extend(lines);
    }

    /// The player leaves: `lines` (the goodbye) are said, then the menu
    /// closes. Ignored when already leaving: the goodbye being said is
    /// not started over.
    pub fn leave(&mut self, lines: Vec<Spoken>) {
        if self.leaving {
            return;
        }
        self.say(lines);
        self.leaving = true;
    }

    /// Nothing more is said and the conversation closes (the player walked
    /// away, or the speaker is gone): the line being said is cut, its end
    /// fragment runs, no goodbye is said. Doing it again changes nothing.
    pub fn abort(&mut self) {
        self.say(Vec::new());
        self.leaving = true;
    }

    /// The player skips the line being said.
    pub fn skip(&mut self) {
        if let Some(c) = self.current.as_mut() {
            c.wait = Wait::Timer(0.0);
        }
    }

    /// The voice of the line being said ended.
    pub fn voice_ended(&mut self) {
        if let Some(c) = self.current.as_mut()
            && matches!(c.wait, Wait::Voice(_))
        {
            c.wait = Wait::Timer(self.pause);
        }
    }

    /// The voice file of the line being said could not be played: the
    /// line lasts by its text.
    pub fn voice_failed(&mut self) {
        if let Some(c) = self.current.as_mut()
            && matches!(c.wait, Wait::Voice(_))
        {
            c.wait = Wait::Timer(text_seconds(&c.text));
        }
    }

    /// The responses not said to the end, for a caller that runs their end
    /// fragments now (the line is cut, or the game is saved under it): no
    /// [`Step::Ended`] follows, and asking again gives none.
    pub fn settle(&mut self) -> Vec<DialogueLine> {
        if std::mem::replace(&mut self.settled, true) {
            return Vec::new();
        }
        let done = self.current.as_ref().is_some_and(|c| c.done);
        let mut lines = self.unsaid();
        lines.drain(..usize::from(done));
        lines
    }

    /// The responses not said to the end, the one being said first.
    pub fn unsaid(&self) -> Vec<DialogueLine> {
        let current = self.current.iter().map(|c| c.line.clone());
        current
            .chain(self.queue.iter().map(|s| s.line.clone()))
            .collect()
    }

    /// `dt` seconds pass.
    pub fn update(&mut self, dt: f32) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.closed || self.listening {
            return steps;
        }
        if let Some(c) = self.current.as_mut() {
            let left = match &mut c.wait {
                Wait::Voice(t) | Wait::Timer(t) => {
                    *t -= dt;
                    *t
                }
            };
            if left > 0.0 {
                return steps;
            }
            steps.push(Step::Silence);
        }
        loop {
            // The next line of the response being said.
            if let Some(mut c) = self.current.take() {
                if let Some(s) = c.rest.pop_front() {
                    c.wait = wait_for(&s);
                    c.text.clone_from(&s.text);
                    steps.push(Step::Say {
                        speaker: c.line.speaker,
                        text: s.text,
                        voice: s.voice,
                        emotion: s.emotion,
                        forced: c.line.force_subtitle,
                        output: c.line.output,
                    });
                    self.current = Some(c);
                    return steps;
                }
                // A response cut short (the queue was replaced under it)
                // has ended all the same: its fragment sets quest stages.
                let goodbye = c.line.goodbye;
                if !self.settled && !c.done {
                    steps.push(Step::Ended(c.line));
                }
                if goodbye {
                    self.queue.clear();
                    self.leaving = true;
                }
            }
            match self.queue.pop_front() {
                Some(s) => {
                    self.current = Some(Current {
                        line: s.line,
                        rest: s.said.into(),
                        wait: Wait::Timer(0.0),
                        text: String::new(),
                        done: false,
                    });
                }
                None if self.leaving => {
                    self.closed = true;
                    steps.push(Step::Close);
                    return steps;
                }
                None => {
                    self.listening = true;
                    steps.push(Step::Topics);
                    return steps;
                }
            }
        }
    }
}

fn wait_for(s: &Said) -> Wait {
    match s.voice {
        Some(_) => Wait::Voice(VOICE_TIMEOUT),
        None => Wait::Timer(text_seconds(&s.text)),
    }
}

/// The text of `t` from the string tables, with its tags expanded
/// ([`Runtime::expand_text_in`]; `topic` names the quest whose aliases the
/// alias tags mean). Empty when there is none.
pub fn resolve_text(
    rt: &mut Runtime,
    names: Option<&Names>,
    topic: GlobalFormId,
    t: Option<&DialogueText>,
) -> String {
    let raw = match t {
        None => return String::new(),
        Some(DialogueText::Inline(s)) => s.clone(),
        Some(DialogueText::Table { plugin, id, table }) => names
            .and_then(|n| n.table_text(*plugin, *id, *table))
            .unwrap_or_default(),
    };
    let quest = rt.dialogue_topic_quest(topic);
    let world = rt.world();
    rt.expand_text_in(raw.trim(), quest, &mut |base, form| {
        let n = names?;
        Some(ObjectNames {
            full: n.name_of(&world, base, form)?,
            short: n.short_of(&world, base, form),
        })
    })
}

/// `lines` with their texts resolved.
pub fn spoken(rt: &mut Runtime, names: Option<&Names>, lines: Vec<DialogueLine>) -> Vec<Spoken> {
    lines
        .into_iter()
        .map(|line| {
            let said = line
                .responses
                .iter()
                .map(|r| Said {
                    text: resolve_text(rt, names, line.topic, r.text.as_ref()),
                    voice: r.voice.clone(),
                    emotion: Some((r.emotion_type, r.emotion_value)),
                })
                .collect();
            Spoken { line, said }
        })
        .collect()
}

/// The menu's topic list for the runtime's `choices`.
pub fn menu_topics(
    rt: &mut Runtime,
    names: Option<&Names>,
    choices: &[TopicChoice],
) -> Vec<DialogueTopic> {
    choices
        .iter()
        .map(|c| DialogueTopic {
            text: resolve_text(rt, names, c.topic, c.text.as_ref()),
            new: !c.said,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_runtime::SpokenResponse;

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    fn line(info: u32, goodbye: bool) -> DialogueLine {
        DialogueLine {
            to: None,
            info: gid(info),
            topic: gid(0x100),
            speaker: gid(0x14),
            responses: Vec::<SpokenResponse>::new(),
            goodbye,
            force_subtitle: false,
            output: None,
        }
    }

    fn spoken(info: u32, goodbye: bool, said: &[(&str, Option<&str>)]) -> Spoken {
        Spoken {
            line: line(info, goodbye),
            said: said
                .iter()
                .map(|(t, v)| Said {
                    text: (*t).to_owned(),
                    voice: v.map(str::to_owned),
                    emotion: None,
                })
                .collect(),
        }
    }

    fn say(text: &str, voice: Option<&str>) -> Step {
        Step::Say {
            speaker: gid(0x14),
            text: text.to_owned(),
            voice: voice.map(str::to_owned),
            emotion: None,
            forced: false,
            output: None,
        }
    }

    #[test]
    fn the_pause_after_a_voice_is_the_load_order_s_own() {
        assert_eq!(line_pause(Some(1.25)), 1.25);
        assert_eq!(line_pause(Some(0.0)), 0.0);
        let bad = [
            None,
            Some(-1.0),
            Some(1e30),
            Some(f32::NAN),
            Some(f32::INFINITY),
        ];
        for bad in bad {
            assert_eq!(line_pause(bad), LINE_PAUSE, "{bad:?}");
        }
        let lines = vec![spoken(1, false, &[("Hm.", Some("a.fuz"))])];
        let mut c = Conversation::new(gid(0x14), lines).with_pause(2.0);
        c.update(0.0);
        c.voice_ended();
        assert_eq!(c.update(1.9), vec![]);
        assert_eq!(c.update(0.2).first(), Some(&Step::Silence));
    }

    #[test]
    fn a_settled_line_is_said_out_and_ends_once() {
        let one = || vec![spoken(1, false, &[("Hm.", None)])];
        // Before it was said at all, and in the middle of it.
        for said_first in [false, true] {
            let mut c = Conversation::lines(gid(0x14), one());
            if said_first {
                assert_eq!(c.update(0.0), vec![say("Hm.", None)]);
            }
            assert_eq!(c.settle(), [line(1, false)]);
            assert!(c.settle().is_empty());
            let mut steps = c.update(0.0);
            steps.extend(c.update(60.0));
            assert!(!steps.iter().any(|s| matches!(s, Step::Ended(_))));
            assert!(c.is_closed());
        }
    }

    /// A save settles the line being said; the answers after it still end.
    #[test]
    fn what_is_said_after_a_settled_line_ends_too() {
        let one = |n| vec![spoken(n, false, &[("Hm.", None)])];
        let mut c = Conversation::new(gid(0x14), one(1));
        c.update(0.0);
        assert_eq!(c.settle(), [line(1, false)]);
        c.say(one(2));
        assert_eq!(c.settle(), [line(2, false)]);
        c.say(one(3));
        let mut steps = c.update(0.0);
        steps.extend(c.update(60.0));
        let ended = |s: &Step| matches!(s, Step::Ended(l) if *l == line(3, false));
        assert!(steps.iter().any(ended), "{steps:?}");
        assert_eq!(
            steps.iter().filter(|s| matches!(s, Step::Ended(_))).count(),
            1
        );
    }

    #[test]
    fn a_greeting_is_said_line_by_line_then_the_topics_show() {
        let mut c = Conversation::new(
            gid(0x14),
            vec![spoken(
                1,
                false,
                &[("Hello.", Some("a.fuz")), ("Sit.", Some("b.fuz"))],
            )],
        );
        assert_eq!(c.update(0.0), vec![say("Hello.", Some("a.fuz"))]);
        // The voice plays: nothing happens however long it takes.
        assert_eq!(c.update(5.0), vec![]);
        c.voice_ended();
        assert_eq!(c.update(LINE_PAUSE * 0.5), vec![]);
        assert_eq!(
            c.update(LINE_PAUSE),
            vec![Step::Silence, say("Sit.", Some("b.fuz"))]
        );
        c.voice_ended();
        assert!(!c.is_listening());
        assert_eq!(
            c.update(LINE_PAUSE + 0.01),
            vec![Step::Silence, Step::Ended(line(1, false)), Step::Topics]
        );
        assert!(c.is_listening());
        assert_eq!(c.update(10.0), vec![]);
    }

    #[test]
    fn a_line_without_voice_lasts_by_its_text() {
        let text = "A sentence of some length, to be read at leisure by the player.";
        let mut c = Conversation::new(gid(0x14), vec![spoken(1, false, &[(text, None)])]);
        assert_eq!(c.update(0.0), vec![say(text, None)]);
        let t = text_seconds(text);
        assert!(t > 2.0 && t < 12.0);
        assert_eq!(c.update(t - 0.1), vec![]);
        assert_eq!(c.update(0.2).last(), Some(&Step::Topics));
        assert_eq!(text_seconds("Hm."), 2.0);
        assert_eq!(text_seconds(&"x".repeat(1000)), 12.0);
    }

    #[test]
    fn a_missing_voice_file_falls_back_to_the_text_timer() {
        let mut c = Conversation::new(gid(0x14), vec![spoken(1, false, &[("Hm.", Some("a.fuz"))])]);
        c.update(0.0);
        c.voice_failed();
        assert_eq!(c.update(1.9), vec![]);
        assert_eq!(c.update(0.2).last(), Some(&Step::Topics));
    }

    #[test]
    fn a_voice_that_never_ends_is_given_up_on() {
        let mut c = Conversation::new(gid(0x14), vec![spoken(1, false, &[("Hm.", Some("a.fuz"))])]);
        c.update(0.0);
        assert_eq!(c.update(VOICE_TIMEOUT - 1.0), vec![]);
        assert_eq!(c.update(1.5).last(), Some(&Step::Topics));
    }

    #[test]
    fn no_greeting_goes_straight_to_the_topics() {
        let mut c = Conversation::new(gid(0x14), Vec::new());
        assert_eq!(c.update(0.0), vec![Step::Topics]);
    }

    #[test]
    fn skipping_cuts_the_line_being_said() {
        let mut c = Conversation::new(
            gid(0x14),
            vec![spoken(1, false, &[("One.", Some("a.fuz")), ("Two.", None)])],
        );
        c.update(0.0);
        c.skip();
        assert_eq!(c.update(0.0), vec![Step::Silence, say("Two.", None)]);
        c.skip();
        assert_eq!(
            c.update(0.0),
            vec![Step::Silence, Step::Ended(line(1, false)), Step::Topics]
        );
    }

    #[test]
    fn choosing_a_topic_says_its_answer_then_lists_again() {
        let mut c = Conversation::new(gid(0x14), Vec::new());
        c.update(0.0);
        c.say(vec![spoken(2, false, &[("Answer.", None)])]);
        assert!(!c.is_listening());
        assert_eq!(c.update(0.0), vec![say("Answer.", None)]);
        assert_eq!(
            c.update(3.0),
            vec![Step::Silence, Step::Ended(line(2, false)), Step::Topics]
        );
    }

    #[test]
    fn leaving_says_the_goodbye_and_closes() {
        let mut c = Conversation::new(gid(0x14), Vec::new());
        c.update(0.0);
        c.leave(vec![spoken(3, false, &[("Bye.", None)])]);
        assert_eq!(c.update(0.0), vec![say("Bye.", None)]);
        assert_eq!(
            c.update(3.0),
            vec![Step::Silence, Step::Ended(line(3, false)), Step::Close]
        );
        assert!(c.is_closed());
        assert_eq!(c.update(1.0), vec![]);
    }

    #[test]
    fn leaving_again_does_not_restart_the_goodbye() {
        let mut c = Conversation::new(gid(0x14), Vec::new());
        c.update(0.0);
        assert!(!c.is_leaving());
        c.leave(vec![spoken(3, false, &[("Bye.", None)])]);
        assert!(c.is_leaving());
        assert_eq!(c.update(0.0), vec![say("Bye.", None)]);
        c.leave(vec![spoken(4, false, &[("Bye again.", None)])]);
        assert_eq!(c.update(1.0), vec![]);
        assert_eq!(
            c.update(2.0),
            vec![Step::Silence, Step::Ended(line(3, false)), Step::Close]
        );
        // A goodbye response leaves too.
        let mut c = Conversation::new(gid(0x14), vec![spoken(5, true, &[("Go.", None)])]);
        c.update(0.0);
        c.skip();
        c.update(0.0);
        assert!(c.is_leaving());
    }

    #[test]
    fn leaving_mid_line_cuts_it_and_still_ends_its_response() {
        let mut c = Conversation::new(
            gid(0x14),
            vec![spoken(
                1,
                false,
                &[("Long.", Some("a.fuz")), ("More.", None)],
            )],
        );
        c.update(0.0);
        c.leave(Vec::new());
        assert_eq!(
            c.update(0.0),
            vec![Step::Silence, Step::Ended(line(1, false)), Step::Close]
        );
    }

    #[test]
    fn a_goodbye_response_closes_the_conversation() {
        let mut c = Conversation::new(gid(0x14), Vec::new());
        c.update(0.0);
        c.say(vec![
            spoken(4, true, &[("Off with you.", None)]),
            spoken(5, false, &[("Never said.", None)]),
        ]);
        assert_eq!(c.update(0.0), vec![say("Off with you.", None)]);
        assert_eq!(
            c.update(3.0),
            vec![Step::Silence, Step::Ended(line(4, true)), Step::Close]
        );
    }

    #[test]
    fn lines_a_script_asked_for_close_after_the_last_without_topics() {
        let mut c = Conversation::lines(
            gid(0x14),
            vec![spoken(
                1,
                false,
                &[("Shh.", Some("a.fuz")), ("Hush.", None)],
            )],
        );
        assert_eq!(c.update(0.0), vec![say("Shh.", Some("a.fuz"))]);
        c.voice_ended();
        assert_eq!(
            c.update(LINE_PAUSE + 0.01),
            vec![Step::Silence, say("Hush.", None)]
        );
        let steps = c.update(text_seconds("Hush.") + 0.1);
        assert_eq!(
            steps,
            vec![Step::Silence, Step::Ended(line(1, false)), Step::Close]
        );
        assert!(c.is_closed() && !c.is_listening());
    }

    #[test]
    fn the_player_walking_away_cuts_the_line_and_ends_it_without_a_goodbye() {
        let mut c = Conversation::new(
            gid(0x14),
            vec![spoken(1, false, &[("Hello.", Some("a.fuz"))])],
        );
        c.update(0.0);
        c.abort();
        c.abort();
        assert_eq!(
            c.update(0.0),
            vec![Step::Silence, Step::Ended(line(1, false)), Step::Close]
        );
        assert!(c.is_closed());
    }
}
