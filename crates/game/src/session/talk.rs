//! Dialogue: the conversation the player is in, the speaker's lines shown
//! and voiced, the player's choices answered, and the lines scripts make
//! actors say.
//!
//! # The speaker
//!
//! While the player talks to an actor it stands, turns to the player and
//! its package waits ([`sky_ai::Ai::talk`]); its head turns to the
//! player ([`crate::head_track`]) and its face moves with the
//! voice file's lip data and the response's emotion
//! ([`crate::speech_face::expression`]). Walking away, or leaving the space
//! the conversation began in, ends it without a goodbye ([`TALK_RANGE`]).
//!
//! # Without the menu
//!
//! An activated actor with nothing to discuss
//! ([`sky_runtime::Runtime::dialogue_opens_menu`]) says its greeting as a
//! line of the other kind (below), turned to the player, and no goodbye
//! line. While it lasts, activating that actor again does nothing, unless
//! it is arresting the player: then the line is cut for the menu. Leaving
//! the space cuts it too, and a save runs its end fragment first.
//!
//! TODO(unverified): that the player moves and looks about during it (it
//! follows from no menu opening, and matches players' reports); that the
//! actor stands and turns to the player; what activating it again does;
//! that its subtitle follows General Subtitles, as other lines said outside
//! the menu do.
//!
//! # Lines scripts make actors say
//!
//! `ObjectReference.Say` lines are voiced where the speaker stands, move its
//! lips, and show their subtitle at the bottom of the HUD for the nearest
//! speaker in range ([`SUBTITLE_RANGE`], or any distance for a response
//! that forces its subtitle). A line of a speaker in another interior or
//! worldspace is neither heard nor read, unless it has no place: its
//! output model does not attenuate, or `Say` asked for the player's head
//! ([`Reach`]). A scene's line also says who the speaker talks to: its
//! head turns that way, and with the action's "Face Target" flag its body
//! too ([`turns_to_target`]). The script that called `Say` waits
//! until the line ends ([`sky_runtime::Runtime::say_finished`]); when it
//! ends, is cut off (a load, the speaker leaving, a scene's looping line by
//! its speaker's next one) or the host is over its
//! limit ([`MAX_SCRIPTED`]), the script goes on at once.
//!
//! # Under menus
//!
//! A menu that stops the world holds the lines of both kinds: this is not
//! run, and the voices wait ([`GameAudio::hold_voices`]).

use std::collections::HashSet;

use glam::Vec3;
use sky_audio::{Lip, VoiceId};
use sky_loadorder::GlobalFormId;
use sky_render::FaceExpression;
use sky_runtime::{Runtime, SayStage, ScriptedSay};
use sky_ui::{DialogueEvent, UiLayer};
use sky_vfs::Vfs;

use super::Session;
use crate::adapt::{EYE_HEIGHT, actor_key};
use crate::audio::{AudioOut, GameAudio};
use crate::dialogue::{self, Conversation, Step};
use crate::settings::{DIALOGUE_SUBTITLES, GENERAL_SUBTITLES};
use crate::sink::SceneSink;
use crate::speech_face;
use crate::travel::SpaceKey;

/// How far the player may walk from the speaker before the conversation
/// ends (game units, between feet).
/// TODO(unverified): the original's distance is not documented.
pub const TALK_RANGE: f32 = 400.0;
/// Subtitles of scripted lines show for speakers within this distance of
/// the player. TODO(unverified): the original's distance. No game setting
/// holds one, and the number passed round for the 2011 game's INI, another
/// one, was not checked against Special Edition: ours stays.
pub const SUBTITLE_RANGE: f32 = 1500.0;

/// Where a scripted line is heard and read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// It has no place: its output model does not attenuate, or it speaks
    /// in the player's head.
    Anywhere,
    /// Around its speaker, who is in the player's interior or worldspace.
    Near,
    /// Its speaker is elsewhere.
    Nowhere,
}

/// The reach of a line: `placed` when its output model attenuates with
/// distance, `elsewhere` when its speaker is not in the player's space.
/// TODO(unverified): that a line is not heard or read from another
/// interior or worldspace (the maintainer's knowledge of the game; no
/// source says it).
pub fn reach(placed: bool, in_head: bool, elsewhere: bool) -> Reach {
    match (in_head || !placed, elsewhere) {
        (true, _) => Reach::Anywhere,
        (false, false) => Reach::Near,
        (false, true) => Reach::Nowhere,
    }
}

/// Whether the subtitle of a scripted line shows for a speaker `distance`
/// away. A `forced` one does however far (CK wiki "Topic Info", "Force
/// Subtitle"), within the player's space.
pub fn subtitle_shows(reach: Reach, distance: f32, forced: bool) -> bool {
    match reach {
        Reach::Anywhere => true,
        Reach::Near => forced || distance <= SUBTITLE_RANGE,
        Reach::Nowhere => false,
    }
}

/// Whether a scripted line turns its speaker's body to its target: the
/// line asks for it and has a target, the speaker is not in the player's
/// conversation (that turns it to the player) and does not run a scene
/// package (its package says where it stands).
pub fn turns_to_target(stage: &SayStage, with_player: bool, holds_package: bool) -> bool {
    stage.face_target && stage.target.is_some() && !with_player && !holds_package
}

/// Scripted lines said at once at most; a request past it is not said and
/// its script goes on.
pub const MAX_SCRIPTED: usize = 16;

/// Height of an actor's mouth over its feet, for where its voice comes
/// from (the head node's own position is not used yet). An object's voice
/// comes from where it lies ([`voice_at`]).
pub(super) const SPEAKER_MOUTH_HEIGHT: f32 = 110.0;

/// What a speaker's face is driven by while a line is said.
pub(super) struct Speech {
    /// The voice playing the line (the clock of its lips).
    voice: VoiceId,
    lip: Option<Lip>,
    emotion: Option<(u32, u32)>,
}

/// A conversation and what the menu shows of it.
pub(super) struct Talk {
    pub(super) conversation: Conversation,
    /// The topics listed, in the menu's order.
    pub(super) choices: Vec<sky_runtime::TopicChoice>,
    /// The voice of the line being said.
    pub(super) voice: Option<VoiceId>,
    /// The face of the line being said.
    speech: Option<Speech>,
    /// Where the conversation began: leaving it ends the conversation.
    space: SpaceKey,
    /// How far an actor that came to greet may speak from
    /// ([`super::greeting::Greeting::reach`]); else 0.
    reach: f32,
    /// The speaker's face files were asked for.
    warmed: bool,
    /// The speaker was fighting already when it began.
    fought: bool,
}

/// A line a script asked an actor to say ([`ScriptedSay`]).
pub(super) struct Scripted {
    id: u32,
    speaker: GlobalFormId,
    name: String,
    conversation: Conversation,
    voice: Option<VoiceId>,
    speech: Option<Speech>,
    /// The text being said, for the HUD's subtitle.
    subtitle: Option<String>,
    /// The response being said forces its subtitle.
    forced: bool,
    /// The output model it is heard through, when not the default.
    output: Option<GlobalFormId>,
    /// Where the response being said is heard.
    reach: Reach,
    /// How a scene stages the line.
    stage: SayStage,
    /// The speaker's body was turned to the target ([`Ai::talk`]).
    facing: bool,
    /// The speaker's face files were asked for.
    warmed: bool,
    /// Said for an activation without the menu, begun in this space.
    pub(super) free: Option<SpaceKey>,
}

impl Scripted {
    fn new(
        id: u32,
        speaker: GlobalFormId,
        name: String,
        lines: Vec<dialogue::Spoken>,
        stage: SayStage,
        pause: f32,
    ) -> Scripted {
        Scripted {
            id,
            speaker,
            name,
            conversation: Conversation::lines(speaker, lines).with_pause(pause),
            voice: None,
            speech: None,
            subtitle: None,
            forced: false,
            output: None,
            reach: Reach::Near,
            stage,
            facing: false,
            warmed: false,
            free: None,
        }
    }
}

impl Scripted {
    /// The line `text` is being said.
    fn show(&mut self, text: &str, forced: bool, output: Option<GlobalFormId>) {
        self.subtitle = (!text.is_empty()).then(|| subtitle_text(&self.name, text));
        self.forced = forced;
        self.output = output;
    }

    /// The subtitle of the line being said, for a speaker `distance` away.
    fn subtitle_at(&self, distance: f32) -> Option<&str> {
        self.subtitle
            .as_deref()
            .filter(|_| subtitle_shows(self.reach, distance, self.forced))
    }
}

/// The lip data of the voice file `path`, when it has some (creature
/// files and files without lips have none).
pub(super) fn lip_of(vfs: &Vfs, path: &str) -> Option<Lip> {
    let bytes = vfs.read(path).ok()?;
    let fuz = sky_audio::fuz::Fuz::parse(&bytes).ok()?;
    Lip::parse(fuz.lip).ok()
}

/// What the lips do `seconds` into the line (`None`: before it plays).
fn face_of(speech: &Speech, seconds: Option<f32>) -> FaceExpression {
    let frame = speech
        .lip
        .as_ref()
        .zip(seconds)
        .map(|(lip, t)| lip.sample(t));
    // The emotion shows while the line plays.
    let emotion = seconds.and(speech.emotion);
    speech_face::expression(frame.as_ref(), emotion).unwrap_or_default()
}

/// Whether the player at `player` (feet) is out of the range of a
/// conversation with a speaker at `speaker`.
pub fn out_of_range(player: Vec3, speaker: Vec3) -> bool {
    player.distance(speaker) > TALK_RANGE
}

/// Where the voice of `speaker` comes from.
fn voice_at(rt: &Runtime, speaker: GlobalFormId) -> Option<[f32; 3]> {
    let mouth = match rt.object_gone(speaker) {
        Some(_) => 0.0,
        None => SPEAKER_MOUTH_HEIGHT,
    };
    rt.position(speaker).map(|p| [p[0], p[1], p[2] + mouth])
}

/// Whether a speaker's line is cut: the actor is dead, the runtime no
/// longer places it (its cell went), or the object that speaks was disabled
/// or deleted (TODO(unverified): the original may let the line end).
pub fn speaker_gone(position: Option<[f32; 3]>, dead: bool) -> bool {
    position.is_none() || dead
}

/// The subtitle of a scripted line: the speaker's name, then the text.
/// TODO(unverified): the original's format.
pub fn subtitle_text(name: &str, text: &str) -> String {
    if name.is_empty() {
        text.to_owned()
    } else {
        format!("{name}: {text}")
    }
}

impl<A: AudioOut> Session<A> {
    /// The player starts talking to `speaker`: its greeting, then the
    /// topics, or the greeting alone with the player free (see the module
    /// docs). Without the dialogue menu there is no conversation.
    pub(super) fn start_dialogue(&mut self, speaker: GlobalFormId) {
        if self.talk.is_some() {
            return;
        }
        if self
            .scripted
            .iter()
            .any(|s| s.speaker == speaker && s.free.is_some())
        {
            let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
            if rt.and_then(Runtime::arresting) != Some(speaker) {
                return;
            }
            self.cut_scripted(|s| s.speaker == speaker && s.free.is_some());
        }
        let (Some(sc), Some(ui)) = (self.scripts.as_mut(), self.ui.as_mut()) else {
            return;
        };
        let name = match (&self.names, sc.host.base_of(speaker)) {
            (Some(n), Some(base)) => n.name_of(&self.world, base, speaker),
            _ => None,
        }
        .unwrap_or_default();
        let (Some(rt), Some(_)) = (sc.host.runtime_mut(), ui.dialogue()) else {
            eprintln!("dialogue: no dialogue menu; {name:?} stays silent");
            return;
        };
        let lines = rt.dialogue_start(speaker);
        let opens = rt.dialogue_opens_menu(speaker, &lines);
        let lines = dialogue::spoken(rt, self.names.as_ref(), lines);
        eprintln!(
            "dialogue: talking to {name:?} ({:08x}), {} greeting responses",
            speaker.local_id(),
            lines.len()
        );
        // No greeting either: nothing happens.
        if !opens && lines.is_empty() {
            rt.dialogue_close(speaker);
            return;
        }
        // One mouth: what the speaker was saying, on its own or for a
        // scene or a script, is cut for what it says to the player.
        // TODO(unverified): the original may let the line end first.
        self.cut_scripted(|s| s.speaker == speaker);
        let (Some(sc), Some(ui)) = (self.scripts.as_mut(), self.ui.as_mut()) else {
            return;
        };
        let (Some(rt), Some(menu)) = (sc.host.runtime_mut(), ui.dialogue()) else {
            return;
        };
        if !opens {
            let stage = SayStage {
                target: Some(rt.player()),
                face_target: true,
                ..SayStage::default()
            };
            let id = rt.dialogue_say_free(speaker);
            if self.scripted.len() >= MAX_SCRIPTED {
                for l in &lines {
                    rt.dialogue_line_ended(&l.line);
                }
                rt.say_finished(id);
                return;
            }
            let mut said = Scripted::new(id, speaker, name, lines, stage, self.line_pause);
            said.free = Some(self.travel.current());
            self.scripted.push(said);
            return;
        }
        menu.open(&name);
        // An object can be far larger than a person, and be talked to from
        // farther than the range of a person (a script's `Activate` too):
        // walking away counts from where the player began.
        // TODO(unverified): the original's distance.
        // So does a person a script has talk from beyond the range.
        let object = rt.object_gone(speaker).is_some();
        let from = (rt.position(speaker))
            .map(|p| (self.camera.position - Vec3::Z * EYE_HEIGHT).distance(p.into()))
            .filter(|&d| object || d > TALK_RANGE)
            .map(|d| d + TALK_RANGE);
        let reach = self.play.greeting.reach(speaker);
        let reach = reach.into_iter().chain(from).reduce(f32::max);
        let fought = (self.scripts.as_ref().and_then(|s| s.host.runtime()))
            .is_some_and(|rt| rt.combat_target(speaker).is_some());
        self.talk = Some(Talk {
            fought,
            conversation: Conversation::new(speaker, lines).with_pause(self.line_pause),
            choices: Vec::new(),
            voice: None,
            speech: None,
            space: self.travel.current(),
            reach: reach.unwrap_or(0.0),
            warmed: false,
        });
    }

    /// Ends the conversation the player is in, if any, and every line
    /// scripts have actors say: closed in the runtime and in the menu, the
    /// voices cut, the faces and heads let go (the player died, or a save
    /// loads).
    pub(super) fn end_talk(&mut self, scene: &mut dyn SceneSink) {
        if let Some(talk) = self.talk.take() {
            let speaker = talk.conversation.speaker();
            if let (Some(audio), Some(v)) = (self.audio.as_mut(), talk.voice) {
                audio.stop_speech(v);
            }
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                rt.dialogue_close(speaker);
            }
            if let Some(menu) = self.ui.as_mut().and_then(UiLayer::dialogue) {
                menu.close();
            }
            if let Some(ai) = self.ai.as_mut() {
                ai.driver.ai.talk(speaker, None);
            }
            eprintln!("dialogue: over");
        }
        // The lines of the game left behind: the scripts that waited for
        // them are the snapshot's to wake.
        for s in std::mem::take(&mut self.scripted) {
            if let (Some(audio), Some(v)) = (self.audio.as_mut(), s.voice) {
                audio.stop_speech(v);
            }
            if s.facing
                && let Some(ai) = self.ai.as_mut()
            {
                ai.driver.ai.talk(s.speaker, None);
            }
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.subtitle(None);
        }
        for k in std::mem::take(&mut self.face_keys) {
            scene.set_actor_face(&k, None);
        }
    }

    /// Ends every line scripts have actors say, for good: the voices cut,
    /// the end fragments of what was not said to the end run and the scripts
    /// that waited for them woken (the player died; a load leaves them to its
    /// snapshot instead, see `end_talk`).
    pub(super) fn finish_scripted(&mut self) {
        self.cut_scripted(|_| true);
    }

    /// Runs the end fragments of the lines being said (the player's
    /// conversation, a scene's, a script's), ahead of their end: a save
    /// keeps no line to run them after a load. One that is said again
    /// after the load ([`Runtime::said_again_after_load`]) runs its own
    /// then.
    pub(super) fn settle_lines(&mut self) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let talk = self.talk.as_mut().map(|t| &mut t.conversation);
        let scripted = self.scripted.iter_mut().filter_map(|s| {
            let first = s.conversation.unsaid().first().map(|l| l.info);
            let again =
                s.free.is_none() && first.is_some_and(|i| rt.said_again_after_load(s.id, i));
            (!again).then_some(&mut s.conversation)
        });
        let lines: Vec<_> = talk.into_iter().chain(scripted).collect();
        for c in lines {
            for line in c.settle() {
                rt.dialogue_line_settled(&line);
            }
        }
    }

    /// [`Session::finish_scripted`] for the lines `which` picks.
    fn cut_scripted(&mut self, which: impl Fn(&Scripted) -> bool) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let (cut, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.scripted)
            .into_iter()
            .partition(|s| which(s));
        self.scripted = kept;
        for mut s in cut {
            if let (Some(audio), Some(v)) = (self.audio.as_mut(), s.voice.take()) {
                audio.stop_speech(v);
            }
            for line in s.conversation.settle() {
                rt.dialogue_line_ended(&line);
            }
            if s.facing
                && let Some(ai) = self.ai.as_mut()
            {
                ai.driver.ai.talk(s.speaker, None);
            }
            rt.say_finished(s.id);
        }
    }

    /// The conversation goes on: the speaker's lines are shown and
    /// voiced, the player's choices answered. Lines scripts make actors
    /// say (`Say`) are voiced where they stand, and their scripts wait for
    /// them.
    pub(super) fn update_dialogue(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        if let Some(speaker) = self.play.talk_request.take() {
            self.start_dialogue(speaker);
        }
        if let Some(t) = self.talk.as_mut()
            && !std::mem::replace(&mut t.warmed, true)
        {
            // Its face's morph files are read before they are needed.
            scene.warm_actor_face(&actor_key(t.conversation.speaker()));
        }
        let mut active: HashSet<String> = HashSet::new();
        self.heads.begin();
        let ended = self
            .audio
            .as_mut()
            .map(GameAudio::take_speech_ended)
            .unwrap_or_default();
        self.update_scripted(dt, &ended, scene, &mut active);
        self.update_conversation(dt, &ended, scene, &mut active);
        // What had a face and has none now is let go.
        for k in self.face_keys.difference(&active) {
            scene.set_actor_face(k, None);
        }
        self.face_keys = active;
    }

    /// How many lines said outside the dialogue menu had the player as
    /// speaker, its own shouts' words aside.
    pub fn player_lines(&self) -> u32 {
        self.player_lines
    }

    /// Takes the lines scripts asked for and moves the ones being said.
    fn update_scripted(
        &mut self,
        dt: f32,
        ended: &[(VoiceId, bool)],
        scene: &mut dyn SceneSink,
        active: &mut HashSet<String>,
    ) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        for ScriptedSay { id, lines, stage } in rt.take_say_requests() {
            if let Some(old) = stage.cuts {
                self.cut_scripted(|s| s.id == old);
            }
            let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
                return;
            };
            let names = self.names.as_ref();
            let speaker = lines[0].speaker;
            let lines = dialogue::spoken(rt, names, lines);
            if stage.shout {
                // The words of one shout follow each other; one mouth:
                // they cut whatever else the shouter says.
                let sounding = self
                    .scripted
                    .iter_mut()
                    .find(|s| s.speaker == speaker && s.stage.shout);
                if let Some(s) = sounding {
                    s.conversation.append(lines);
                    rt.say_finished(id);
                    continue;
                }
                self.cut_scripted(|s| s.speaker == speaker);
            }
            let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
                return;
            };
            let names = self.names.as_ref();
            if self.scripted.len() >= MAX_SCRIPTED {
                for l in &lines {
                    rt.dialogue_line_ended(&l.line);
                }
                rt.say_finished(id);
                continue;
            }
            let name = match (names, rt.base_of(speaker)) {
                (Some(n), Some(base)) => n.name_of(&self.world, base, speaker),
                _ => None,
            }
            .unwrap_or_default();
            let pause = if stage.shout { 0.0 } else { self.line_pause };
            self.scripted
                .push(Scripted::new(id, speaker, name, lines, stage, pause));
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let player = self.camera.position;
        let space = self.travel.current();
        let me = rt.player();
        let mut finished = Vec::new();
        for s in &mut self.scripted {
            if !std::mem::replace(&mut s.warmed, true) {
                scene.warm_actor_face(&actor_key(s.speaker));
            }
            let mouth = voice_at(rt, s.speaker);
            if let Some(v) = s.voice
                && let Some(&(_, played)) = ended.iter().find(|(id, _)| *id == v)
            {
                s.voice = None;
                if played {
                    s.conversation.voice_ended();
                } else {
                    s.conversation.voice_failed();
                }
            }
            // A speaker the runtime no longer places (its cell went) or
            // that died says no more.
            // (A speaker that just died says its last line.)
            if speaker_gone(
                rt.position(s.speaker),
                rt.is_dead(s.speaker) && !s.stage.dying,
            ) || rt.object_gone(s.speaker) == Some(true)
                || s.free.is_some_and(|began| began != space)
            {
                s.conversation.abort();
            }
            for step in s.conversation.update(dt) {
                match step {
                    Step::Say {
                        text,
                        voice,
                        emotion,
                        forced,
                        output,
                        ..
                    } => {
                        eprintln!("say {:08x}: {text:?}", s.speaker.local_id());
                        self.player_lines += u32::from(s.speaker == me && !s.stage.shout);
                        s.show(&text, forced, output);
                        s.voice = match (self.audio.as_mut(), &voice, mouth) {
                            (Some(audio), Some(v), Some(at)) => {
                                let at = (!s.stage.in_head).then_some(at);
                                Some(audio.speak(v, at, output))
                            }
                            _ => None,
                        };
                        match s.voice {
                            Some(id) => {
                                let lip = voice.as_deref().and_then(|v| lip_of(&self.vfs, v));
                                s.speech = Some(Speech {
                                    voice: id,
                                    lip,
                                    emotion,
                                });
                            }
                            None => {
                                s.speech = None;
                                s.conversation.voice_failed();
                            }
                        }
                    }
                    Step::Silence => {
                        s.subtitle = None;
                        s.speech = None;
                        if let (Some(audio), Some(v)) = (self.audio.as_mut(), s.voice.take()) {
                            audio.stop_speech(v);
                        }
                    }
                    Step::Ended(line) => {
                        rt.dialogue_line_ended(&line);
                    }
                    Step::Topics | Step::Close => {}
                }
            }
            if s.conversation.is_closed() {
                finished.push((s.id, s.speaker, s.facing));
                continue;
            }
            // Asked each frame: the speaker walks and either may change
            // space while it talks.
            let placed = self
                .audio
                .as_mut()
                .is_none_or(|a| a.voice_model(s.output).is_some());
            let elsewhere = rt.distance(s.speaker, me) == Some(f32::MAX);
            s.reach = reach(placed, s.stage.in_head, elsewhere);
            if let (Some(audio), Some(v), Some(at)) = (self.audio.as_mut(), s.voice, mouth) {
                match s.reach {
                    Reach::Anywhere => {}
                    Reach::Near => audio.place_speech(v, at, true),
                    Reach::Nowhere => audio.place_speech(v, at, false),
                }
            }
            // The lips of the line being said (the face stays up between
            // its lines).
            let face = match &s.speech {
                Some(speech) => {
                    let seconds = self
                        .audio
                        .as_ref()
                        .and_then(|a| a.speech_seconds(speech.voice));
                    face_of(speech, seconds)
                }
                None => FaceExpression::default(),
            };
            let key = actor_key(s.speaker);
            scene.set_actor_face(&key, Some(face));
            self.heads.speaks(s.speaker);
            // Who it talks to (a scene's line): the head turns that way
            // and, with "Face Target", the body.
            let target_at = s.stage.target.and_then(|t| {
                if t == rt.player() {
                    Some(player)
                } else {
                    rt.position(t).map(|p| Vec3::from(p) + Vec3::Z * EYE_HEIGHT)
                }
            });
            if let (Some(eye), Some(ai)) = (target_at, self.ai.as_mut()) {
                let body = ai.driver.ai.actor(s.speaker).map(sky_ai::AiActor::feet);
                if let Some(at) = body {
                    let with_player = self
                        .talk
                        .as_ref()
                        .is_some_and(|t| t.conversation.speaker() == s.speaker);
                    let holds = ai.driver.ai.scene_package(s.speaker).is_some();
                    // One that fights does not stand to be polite.
                    let fights = s.free.is_some() && rt.combat_target(s.speaker).is_some();
                    let turn = turns_to_target(&s.stage, with_player, holds) && !fights;
                    if turn {
                        ai.driver
                            .ai
                            .talk(s.speaker, Some(speech_face::heading(at, eye)));
                    } else if s.facing {
                        ai.driver.ai.talk(s.speaker, None);
                    }
                    s.facing = turn;
                    self.heads.direct(s.speaker, eye, None);
                }
            }
            active.insert(key);
        }
        for (id, speaker, facing) in finished {
            if facing && let Some(ai) = self.ai.as_mut() {
                ai.driver.ai.talk(speaker, None);
            }
            self.scripted.retain(|s| s.id != id);
            rt.say_finished(id);
        }
        // The subtitle of the nearest speaker in range (the dialogue menu
        // has its own while the player talks).
        let nearest = self
            .scripted
            .iter()
            .filter_map(|s| {
                let d = match s.reach {
                    Reach::Anywhere => 0.0,
                    _ => Vec3::from(rt.position(s.speaker)?).distance(player),
                };
                Some((d, s.subtitle_at(d)?))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| t)
            .filter(|_| self.talk.is_none() && self.settings.on(GENERAL_SUBTITLES));
        if let Some(ui) = self.ui.as_mut() {
            ui.subtitle(nearest);
        }
    }

    /// The conversation the player is in.
    fn update_conversation(
        &mut self,
        dt: f32,
        ended: &[(VoiceId, bool)],
        scene: &mut dyn SceneSink,
        active: &mut HashSet<String>,
    ) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let names = self.names.as_ref();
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
        // Walking away (or out of the space) ends it without a goodbye.
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        // Dead, or an object that was disabled or deleted.
        let died = rt.is_dead(speaker) || rt.object_gone(speaker) == Some(true);
        let away = self.travel.current() != talk.space
            || rt
                .position(speaker)
                .map(Vec3::from)
                .is_some_and(|at| out_of_range(feet, at) && feet.distance(at) > talk.reach);
        // Drawn into a fight it was not in when the talk began (a guard's
        // arrest is a talk of its own). TODO(unverified): the original.
        let drawn =
            !talk.fought && rt.combat_target(speaker).is_some() && rt.arresting() != Some(speaker);
        if away || died || drawn {
            if !talk.conversation.is_leaving() {
                eprintln!(
                    "dialogue: {}",
                    if died {
                        "the speaker is gone"
                    } else if drawn {
                        "the speaker is drawn into a fight"
                    } else {
                        "the player walked away"
                    }
                );
            }
            talk.choices.clear();
            menu.set_topics(&[]);
            talk.conversation.abort();
        }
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
                    let lines = rt.dialogue_back_out(speaker, &talk.conversation.unsaid());
                    talk.choices.clear();
                    menu.set_topics(&[]);
                    talk.conversation.leave(dialogue::spoken(rt, names, lines));
                }
                DialogueEvent::Skip => talk.conversation.skip(),
            }
        }
        if let Some(v) = talk.voice
            && let Some(&(_, played)) = ended.iter().find(|(id, _)| *id == v)
        {
            talk.voice = None;
            if played {
                talk.conversation.voice_ended();
            } else {
                talk.conversation.voice_failed();
            }
        }
        // A line's end brought more to say: no topics yet.
        let mut followed = false;
        for step in talk.conversation.update(dt) {
            match step {
                Step::Say {
                    speaker,
                    text,
                    voice,
                    emotion,
                    output,
                    ..
                } => {
                    eprintln!(
                        "dialogue: {text:?} ({})",
                        voice.as_deref().unwrap_or("no voice")
                    );
                    let shown = self.settings.on(DIALOGUE_SUBTITLES);
                    menu.subtitle(if shown { &text } else { "" });
                    talk.voice = match (self.audio.as_mut(), &voice, voice_at(rt, speaker)) {
                        (Some(audio), Some(v), Some(at)) => Some(audio.speak(v, Some(at), output)),
                        _ => None,
                    };
                    match talk.voice {
                        Some(id) => {
                            let lip = voice.as_deref().and_then(|v| lip_of(&self.vfs, v));
                            talk.speech = Some(Speech {
                                voice: id,
                                lip,
                                emotion,
                            });
                        }
                        None => {
                            talk.speech = None;
                            talk.conversation.voice_failed();
                        }
                    }
                }
                Step::Silence => {
                    menu.subtitle("");
                    talk.speech = None;
                    if let (Some(audio), Some(v)) = (self.audio.as_mut(), talk.voice.take()) {
                        audio.stop_speech(v);
                    }
                }
                Step::Ended(line) => {
                    let next = rt.dialogue_line_ended(&line);
                    if !next.is_empty() && !talk.conversation.is_leaving() {
                        followed = true;
                        talk.conversation.say(dialogue::spoken(rt, names, next));
                    }
                }
                Step::Topics if followed => {}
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
        // The speaker: stands, turns to the player, its head follows and
        // its face moves with the line.
        if talk.conversation.is_closed() {
            if let Some(ai) = self.ai.as_mut() {
                ai.driver.ai.talk(speaker, None);
            }
            self.talk = None;
            return;
        }
        let key = actor_key(speaker);
        let body = self.ai.as_ref().and_then(|a| a.driver.ai.actor(speaker));
        if let Some(at) = body.map(sky_ai::AiActor::feet) {
            if let Some(ai) = self.ai.as_mut() {
                ai.driver
                    .ai
                    .talk(speaker, Some(speech_face::heading(at, feet)));
            }
            let lip_head = talk.speech.as_ref().and_then(|sp| {
                let seconds = self.audio.as_ref()?.speech_seconds(sp.voice)?;
                Some(sp.lip.as_ref()?.sample(seconds).head)
            });
            self.heads.speaks(speaker);
            self.heads.direct(speaker, self.camera.position, lip_head);
        }
        let face = match &talk.speech {
            Some(sp) => {
                let seconds = self.audio.as_ref().and_then(|a| a.speech_seconds(sp.voice));
                face_of(sp, seconds)
            }
            None => FaceExpression::default(),
        };
        scene.set_actor_face(&key, Some(face));
        active.insert(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_heard_around_its_speaker_in_the_players_space() {
        assert_eq!(reach(true, false, false), Reach::Near);
        assert_eq!(reach(true, false, true), Reach::Nowhere);
        // No place: a model without attenuation, or in the player's head.
        assert_eq!(reach(false, false, true), Reach::Anywhere);
        assert_eq!(reach(true, true, true), Reach::Anywhere);
    }

    #[test]
    fn a_subtitle_shows_near_and_a_forced_one_farther() {
        let far = SUBTITLE_RANGE + 1.0;
        assert!(subtitle_shows(Reach::Near, SUBTITLE_RANGE, false));
        assert!(!subtitle_shows(Reach::Near, far, false));
        assert!(subtitle_shows(Reach::Near, far, true));
        assert!(!subtitle_shows(Reach::Nowhere, 0.0, true));
        assert!(subtitle_shows(Reach::Anywhere, f32::MAX, false));
    }

    #[test]
    fn the_body_turns_only_for_a_flagged_line_with_a_target() {
        let target = Some(GlobalFormId::new(1, 5));
        let face = SayStage {
            target,
            face_target: true,
            in_head: false,
            shout: false,
            dying: false,
            cuts: None,
        };
        assert!(turns_to_target(&face, false, false));
        // Not without the flag, a target, or while the player has it.
        let no_flag = SayStage {
            face_target: false,
            ..face
        };
        assert!(!turns_to_target(&no_flag, false, false));
        let no_target = SayStage {
            target: None,
            ..face
        };
        assert!(!turns_to_target(&no_target, false, false));
        assert!(!turns_to_target(&face, true, false));
        // A scene package decides where the speaker stands.
        assert!(!turns_to_target(&face, false, true));
    }

    #[test]
    fn walking_beyond_the_range_ends_a_conversation() {
        let speaker = Vec3::new(100.0, 0.0, 0.0);
        assert!(!out_of_range(Vec3::new(100.0, 100.0, 0.0), speaker));
        assert!(!out_of_range(
            Vec3::new(100.0 + TALK_RANGE, 0.0, 0.0),
            speaker
        ));
        assert!(out_of_range(
            Vec3::new(100.0 + TALK_RANGE + 1.0, 0.0, 0.0),
            speaker
        ));
        // Up a floor is far too.
        assert!(out_of_range(
            Vec3::new(100.0, 0.0, TALK_RANGE + 1.0),
            speaker
        ));
    }

    #[test]
    fn a_dead_or_unplaced_speaker_is_gone() {
        assert!(!speaker_gone(Some([0.0; 3]), false));
        assert!(speaker_gone(Some([0.0; 3]), true));
        assert!(speaker_gone(None, false));
    }

    #[test]
    fn a_subtitle_names_its_speaker() {
        assert_eq!(subtitle_text("Lydia", "Hello."), "Lydia: Hello.");
        assert_eq!(subtitle_text("", "Hello."), "Hello.");
    }

    #[test]
    fn a_line_has_no_lips_before_it_plays_and_its_emotion_waits_too() {
        let speech = Speech {
            voice: 1,
            lip: None,
            emotion: Some((5, 100)),
        };
        assert!(face_of(&speech, None).morphs.is_empty());
        let f = face_of(&speech, Some(0.5));
        assert_eq!(f.morphs, [("DialogueHappy".to_owned(), 1.0)]);
    }

    #[test]
    fn a_file_without_lips_has_none() {
        let vfs = Vfs::builder().build().unwrap();
        assert!(lip_of(&vfs, "sound/voice/nothing.fuz").is_none());
    }
}
