//! Dialogue: which response (`INFO`) an actor says for a topic (`DIAL`),
//! the player's topic list, and what was said so far.
//!
//! # Selection
//!
//! As the CK wiki ("Topic", "Topic Info", "Dialogue Branch") and UESP
//! describe it:
//!
//! - A topic belongs to a quest. It is only used while the quest runs and
//!   the quest's dialogue conditions pass for the speaker.
//! - The responses of a topic are tried top to bottom; the first whose
//!   conditions pass is said. Conditions run on the speaker (subject) with
//!   the player as target.
//! - Consecutive responses flagged Random form a group, closed by the one
//!   flagged Random End (or by the first response without Random). One of
//!   the group's passing responses is said, picked at random.
//! - A response with "Hours Until Reset" is not said again by that
//!   speaker for that time, with or without Say Once; a Say Once response
//!   without them is never said again by that speaker (CK wiki "Topic
//!   Info"; [`crate::said_by`]).
//! - Topics of several quests are tried by quest priority, highest first,
//!   then by topic priority.
//! - The greeting is the first valid response among the `HELO` topics, the
//!   goodbye among the `GBYE` ones.
//! - The player's list holds the starting topics of the top-level
//!   branches (`DLBR`) that have a valid response; after a response with
//!   links (`TCLT`), the linked topics with a valid response instead.
//!   The line shown is the response's prompt (`RNAM`), else the topic's
//!   text.
//! - An exclusive branch is a top-level one like another until the speaker
//!   says a line of it, then a blocking one until it says a line of
//!   another branch (same page).
//! - A blocking branch with a valid response is said in place of the
//!   greeting, whether or not it is also top-level (CK wiki "Dialogue
//!   Branch", <https://ck.uesp.net/wiki/Dialogue_Branch>). When that
//!   response has a prompt, no links and no goodbye, its topic is the
//!   whole list (same page).
//!
//! # Lines without the menu
//!
//! An activated actor with nothing to discuss says its line and leaves the
//! player free ([`crate::Runtime::dialogue_opens_menu`]). A blocking
//! response flagged goodbye does so by the CK wiki page above. That a
//! plain hello does is what players report of the original, matched to
//! the records (UESP "Skyrim_talk:Delivery", "Skyrim_talk:Enmon",
//! "Skyrim:With Friends Like These"), and of a hello flagged goodbye
//! ("Skyrim_talk:Trainers").
//!
//! # Unverified choices
//!
//! - A blocking line is called out as the hello only when that uses
//!   nothing up: the page does not say what a hello does to a Say Once
//!   greeting, or one with reset hours or an invisible continue, and 42
//!   Say Once ones with choices and no script have no condition that keeps
//!   them to the menu; heard from afar they would close those choices.
//!   For the same reason not one with choices and a script, which often
//!   sets the stage that ends the line (Farengar asking for his book).
//! - An exclusive branch with no valid starting line leaves the ordinary
//!   dialogue, though the page says the speaker may then say nothing: a
//!   condition not answered yet would leave it mute.
//! - Among a random group, responses not said yet are preferred (then the
//!   ones said longest ago), which is also how "do all before repeating"
//!   is met.
//! - An invisible-continue response is followed at once by the first
//!   linked topic with a valid response; with none yet, and an end
//!   fragment, by the first one valid after the fragment ran.
//! - A topic without a quest is never said; a quest's dialogue conditions
//!   see no aliases other than its own.
//! - A condition function the evaluator does not know fails the response
//!   (elsewhere such a condition passes): a line nobody should say is
//!   worse than a missing one.
//! - Rumours: the top-level `RUMO` topics of every quest make one line
//!   of the list. The valid one of highest priority answers; the line's
//!   text is that of the first valid one that has any (quest rumours
//!   have none, an innkeeper's own has "Heard any rumors lately?").
//! - A top-level topic without text is left out of the list.
//! - A blocking greeting with no prompt, no links and no goodbye opens no
//!   menu unless there are topics.
//! - A spent blocking greeting (said once, or within its reset hours) is
//!   no longer listed: the ordinary list shows.
//! - A response both Say Once and with reset hours is said again when they
//!   are over: the page says both "never again" and "until the time".
//!
//! # Voice files
//!
//! `sound/voice/<plugin>/<voice type>/<quest>_<topic>_<FormID>_<n>.fuz`:
//! the EditorIDs of the topic's quest and of the topic, the FormID of the
//! `INFO` that owns the responses (the shared one with `DNAM`) without
//! its load-order byte, and the response number. When the two EditorIDs
//! together are longer than 25 characters the quest's is cut to 10 and
//! the topic's to what is left. Worked out from the file names in the
//! voice archive (`tests/it/dialogue_real.rs` checks every one of a voice
//! type).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use sky_conditions::{Cond, Subjects};
use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, NativeResult, ObjRef, StackId, Value, Vm};
use sky_records::dialogue::{
    BRANCH_BLOCKING, BRANCH_EXCLUSIVE, BRANCH_TOP_LEVEL, CATEGORY_PLAYER, INFO_FORCE_SUBTITLE,
    INFO_GOODBYE, INFO_INVISIBLE_CONTINUE, INFO_RANDOM, INFO_RANDOM_END, INFO_SAY_ONCE,
    INFO_WALK_AWAY, INFO_WALK_AWAY_INVISIBLE, SUBTYPE_FORCE_GREET, SUBTYPE_GOODBYE, SUBTYPE_HELLO,
    SUBTYPE_RUMORS,
};
use sky_records::vmad::Fragments;
use sky_records::{Dial, Dlbr, Info, LString, RecordView, StringTable};

use crate::handle::form_handle;
use crate::natives::{Shared, form_arg, lock, this_form};
use crate::quest::QuestDef;
use crate::said_by::SaidBy;
use crate::snapshot::RuntimeSnapshot;
use crate::state::State;

/// Script instructions an end fragment gets before its follow-up is chosen.
const FOLLOW_OPS: u64 = 100_000;
/// Follow-ups (invisible continue) chained after one response, at most.
const MAX_CHAIN: usize = 8;
/// Voice file names: the quest and topic EditorIDs together, at most.
const VOICE_NAME_LEN: usize = 25;
/// What a quest's EditorID is cut to when the two are longer.
const VOICE_QUEST_LEN: usize = 10;
/// `Say` calls kept until the host takes them, at most.
pub const MAX_SAY_REQUESTS: usize = 256;

/// Text of a topic or response: inline, or an id into the string tables
/// of the plugin at load-order position `plugin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogueText {
    Inline(String),
    Table {
        plugin: usize,
        id: u32,
        table: StringTable,
    },
}

impl DialogueText {
    fn new(s: &LString<'_>, plugin: usize) -> DialogueText {
        match s {
            LString::Inline(t) => DialogueText::Inline(t.to_string()),
            LString::Id { id, table } => DialogueText::Table {
                plugin,
                id: *id,
                table: *table,
            },
        }
    }
}

/// One response line of an `INFO`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponseDef {
    /// The response number in the voice file name.
    pub number: u8,
    pub text: Option<DialogueText>,
    pub emotion_type: u32,
    pub emotion_value: u32,
}

/// An `INFO`, FormIDs resolved.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InfoDef {
    pub flags: u16,
    pub reset_hours: f32,
    pub conditions: Vec<Cond>,
    pub responses: Vec<ResponseDef>,
    pub links: Vec<GlobalFormId>,
    pub walk_away: Option<WalkAway>,
    pub shared: Option<GlobalFormId>,
    /// `ONAM`: the output model the response is heard through, not the
    /// default dialogue one.
    pub output: Option<GlobalFormId>,
    pub prompt: Option<DialogueText>,
    /// `ANAM`: the `NPC_` the response is said as.
    pub speaker: Option<GlobalFormId>,
    /// Begin and end fragments as (script, function).
    pub begin: Option<(String, String)>,
    pub end: Option<(String, String)>,
}

/// The topic said when the player backs out of the list a response opens
/// (`TWAT` of a response flagged Walk Away; CK wiki, "Topic Info").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WalkAway {
    topic: GlobalFormId,
    /// Not listed among the choices (Walk Away Invisible in Menu).
    hidden: bool,
}

impl InfoDef {
    fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}

/// A `DIAL`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TopicDef {
    pub edid: String,
    pub text: Option<DialogueText>,
    pub priority: f32,
    pub quest: Option<GlobalFormId>,
    pub subtype: [u8; 4],
    pub category: u8,
    /// `BNAM`.
    pub branch: Option<GlobalFormId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BranchDef {
    flags: u32,
    start: GlobalFormId,
}

/// Every topic and branch of the load order, read once.
#[derive(Debug, Default)]
pub(crate) struct DialogueIndex {
    topics: HashMap<GlobalFormId, TopicDef>,
    /// Topics by subtype (`HELO`, `GBYE`, ...), in FormID order.
    by_subtype: HashMap<[u8; 4], Vec<GlobalFormId>>,
    /// Top-level and blocking player branches, in FormID order.
    top_level: Vec<BranchDef>,
    /// The starting topic of each exclusive branch.
    exclusive: HashMap<GlobalFormId, GlobalFormId>,
    /// The topic of each `INFO`.
    info_topic: HashMap<GlobalFormId, GlobalFormId>,
}

/// The dialogue state.
#[derive(Default)]
pub(crate) struct Dialogue {
    index: Option<Arc<DialogueIndex>>,
    infos: HashMap<GlobalFormId, Option<Arc<InfoDef>>>,
    /// The `VTCK` of a race for a male or (true) a female: references of
    /// one leveled base differ in race and sex.
    voices: HashMap<(GlobalFormId, bool), Option<GlobalFormId>>,
    /// Globals by lowercase EditorID, for text tags.
    globals: Option<HashMap<String, GlobalFormId>>,
    /// Responses said, with the game hour of the last time.
    pub said: BTreeMap<GlobalFormId, f64>,
    /// Who may not say what again, and until when.
    said_by: SaidBy,
    /// The exclusive branch each speaker is in.
    entered: BTreeMap<GlobalFormId, GlobalFormId>,
    /// Actors the player talked with (`GetTalkedToPC`).
    pub talked: BTreeSet<GlobalFormId>,
    /// Topics scripts added (`Topic.Add`).
    pub added: BTreeSet<GlobalFormId>,
    /// The actor the player talks with.
    pub with: Option<GlobalFormId>,
    /// The actor that comes to open a conversation, and with what
    /// ([`crate::greet`]). Not saved.
    pub(crate) opening: Option<(GlobalFormId, crate::greet::OpeningTopic)>,
    /// The topics the player's partner spoke in the conversation that is
    /// on or last was, each once. Not saved.
    pub(crate) conversation: Vec<GlobalFormId>,
    /// The topics the last response linked to.
    links: Vec<GlobalFormId>,
    /// What backing out of them says; over with them. Not saved: a load
    /// ends the conversation.
    walk_away: Option<WalkAway>,
    /// The invisible-continue response being said to the player whose link
    /// had nothing to say yet: followed once its end fragment has run.
    /// Not saved.
    follow_on_end: Option<GlobalFormId>,
    /// `Say` calls the host has not taken yet, by request number.
    pub say_requests: Vec<SayRequest>,
    /// The stack of each `Say` call that waits for its line to end, by
    /// request number.
    pub say_waiting: BTreeMap<u32, StackId>,
    next_say: u32,
    /// Who asked for the lines that are not scripts': by request number.
    pub(crate) say_for: BTreeMap<u32, SayFor>,
    /// Who says each line the host has not finished (scripted, scene's or
    /// own), by request number: a bark does not cut one of these off.
    say_speakers: BTreeMap<u32, GlobalFormId>,
    /// Who the line of each unfinished request is said to, when it is a
    /// scene's line with a target.
    say_targets: BTreeMap<u32, GlobalFormId>,
    /// Speaker and target of each line whose fragment has not finished
    /// running: a goodbye's end fragment asks after the conversation is
    /// over. Not saved.
    pub(crate) fragment_targets: Vec<(StackId, GlobalFormId, GlobalFormId)>,
    /// Requests whose speaker is the victim of the crime it speaks of.
    pub(crate) victim_requests: BTreeSet<u32>,
    /// The victim of the crime whose lines are being chosen
    /// (`IsActorAVictim`).
    pub(crate) crime_victim: Option<GlobalFormId>,
    /// The shout of each request for its words.
    pub(crate) shout_requests: BTreeMap<u32, GlobalFormId>,
    /// The shouter and shout whose words are being chosen
    /// (`GetEquippedShout`).
    pub(crate) shouting: Option<(GlobalFormId, GlobalFormId)>,
    /// The corpse each request for a line about one speaks of.
    pub(crate) body_requests: BTreeMap<u32, GlobalFormId>,
    /// The target of the line being chosen, when it is not the player.
    pub(crate) about: Option<GlobalFormId>,
    /// What is known of the speakers without the game's state, by
    /// reference (the cache is per speaker, `SpeakerCache`).
    speakers: HashMap<GlobalFormId, SpeakerCache>,
}

/// What a save keeps of [`Dialogue`]; the fields are
/// [`RuntimeSnapshot`]'s `dialogue_` ones.
pub(crate) struct DialogueSnapshot {
    pub added: Vec<GlobalFormId>,
    pub entered: Vec<(GlobalFormId, GlobalFormId)>,
    pub said: Vec<(GlobalFormId, f64)>,
    pub said_by: Vec<(GlobalFormId, GlobalFormId, f64)>,
    pub said_by_all: Vec<GlobalFormId>,
    pub talked: Vec<GlobalFormId>,
}

/// Who asked for a line the game says that no script's `Say` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SayFor {
    /// A scene's dialogue action.
    Scene,
    /// An actor's own line (hello, idle chatter, a bark).
    Ambient(GlobalFormId),
    /// A package's `Say` procedure.
    Package,
    /// The words of a shout.
    Shout,
}

/// How the host stages a line a scene has an actor say (all off for a
/// script's `Say` and the actors' own lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SayStage {
    /// Who the speaker talks to (the action's target alias): its head
    /// turns that way. Never the speaker itself.
    pub target: Option<GlobalFormId>,
    /// The speaker turns its body to the target too (the action flag
    /// "Face Target"). Only with a target.
    pub face_target: bool,
    /// `Say`'s `abSpeakInPlayersHead`: the voice is heard wherever the
    /// speaker is.
    pub in_head: bool,
    /// A shout's words: the host says them after those of the same
    /// shout already sounding, and over anything else the speaker says.
    pub shout: bool,
    /// The speaker has just died and this is its last line: the host does
    /// not cut it for the speaker being dead.
    pub dying: bool,
    /// The request of a scene's looping line of this speaker, over with
    /// its phase: the host cuts it where it still sounds, or the speaker
    /// would say two lines at once.
    pub cuts: Option<u32>,
}

/// A `ObjectReference.Say` call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SayRequest {
    pub id: u32,
    pub speaker: GlobalFormId,
    pub topic: GlobalFormId,
    /// The response chosen when it was asked for; None: the first valid
    /// one when it is taken.
    pub info: Option<GlobalFormId>,
    pub stage: SayStage,
}

/// What is known of one speaker before a conversation starts, built when
/// the player looks at it ([`crate::Runtime::dialogue_prepare`]) and read
/// by the greeting and the topic list: the answers that do not depend on
/// quest stages, factions or time. The speaker's own fixed traits (its ID,
/// sex and voice type; see [`State::fails_for_speaker`]) rule most of the
/// responses of the game out, and those conditions are evaluated once
/// here instead of on every greeting and every list. Sex and voice are
/// fixed only as long as the speaker's level is: another may pick another
/// entry of a leveled list, and the cache starts over.
#[derive(Debug, Default)]
struct SpeakerCache {
    /// The level ([`State::leveled_at`]) it was built at.
    level: u16,
    /// The responses of a topic in order, each flagged when its conditions
    /// fail for this speaker whatever else is true.
    topics: HashMap<GlobalFormId, Arc<[(GlobalFormId, bool)]>>,
    /// The quests whose dialogue conditions fail for this speaker.
    quests: HashMap<GlobalFormId, bool>,
}

/// Speakers kept in [`Dialogue::speakers`]; past it the cache starts over.
const MAX_SPEAKERS: usize = 64;

impl Dialogue {
    /// What a save keeps of it at game hour `now`, sorted.
    pub(crate) fn snapshot(&self, now: f64) -> DialogueSnapshot {
        let Dialogue {
            // Read from the records again.
            index: _,
            infos: _,
            voices: _,
            globals: _,
            said,
            said_by,
            entered,
            talked,
            added,
            // A load ends the conversation.
            with: _,
            links: _,
            walk_away: _,
            follow_on_end: _,
            say_requests: _,
            say_waiting: _,
            next_say: _,
            say_for: _,
            say_speakers: _,
            say_targets: _,
            fragment_targets: _,
            victim_requests: _,
            crime_victim: _,
            shout_requests: _,
            shouting: _,
            body_requests: _,
            about: _,
            // The host's, asked again from what runs.
            opening: _,
            conversation: _,
            // Read from the records again.
            speakers: _,
        } = self;
        let (said_by, said_by_all) = said_by.snapshot(now);
        DialogueSnapshot {
            added: added.iter().copied().collect(),
            entered: entered.iter().map(|(&s, &b)| (s, b)).collect(),
            said: said.iter().map(|(&i, &t)| (i, t)).collect(),
            said_by,
            said_by_all,
            talked: talked.iter().copied().collect(),
        }
    }

    pub(crate) fn restore(&mut self, saved: &RuntimeSnapshot) {
        self.talked = saved.dialogue_talked.iter().copied().collect();
        self.said = saved.dialogue_said.iter().copied().collect();
        self.said_by
            .restore(&saved.dialogue_said_by, &saved.dialogue_said_by_all);
        self.added = saved.dialogue_added.iter().copied().collect();
        self.entered = saved.dialogue_entered.iter().copied().collect();
        self.with = None;
        self.links.clear();
        self.walk_away = None;
        self.follow_on_end = None;
        self.opening = None;
        self.conversation.clear();
        self.say_requests.clear();
        // The stacks of a load are the snapshot's ([`crate::snapshot`]
        // ends the waits).
        self.say_waiting.clear();
        self.say_for.clear();
        self.say_speakers.clear();
        self.say_targets.clear();
        self.fragment_targets.clear();
        self.victim_requests.clear();
        self.crime_victim = None;
        self.shout_requests.clear();
        self.shouting = None;
        self.body_requests.clear();
        self.about = None;
        self.speakers.clear();
    }

    /// `actor` has another race or sex: what is kept of its voice goes.
    pub(crate) fn forget_speaker(&mut self, actor: GlobalFormId) {
        self.speakers.remove(&actor);
    }

    /// The number of the last request queued.
    pub(crate) fn last_request(&self) -> u32 {
        self.next_say
    }

    /// Takes back the lines `actor` was to say on its own that the host
    /// has not taken yet.
    pub(crate) fn drop_own_requests(&mut self, actor: GlobalFormId) {
        let own = SayFor::Ambient(actor);
        let dropped: Vec<u32> = self
            .say_requests
            .iter()
            .map(|r| r.id)
            .filter(|id| self.say_for.get(id) == Some(&own))
            .collect();
        self.say_requests.retain(|r| !dropped.contains(&r.id));
        for id in dropped {
            self.say_for.remove(&id);
            self.say_speakers.remove(&id);
            self.say_targets.remove(&id);
            self.victim_requests.remove(&id);
            self.body_requests.remove(&id);
        }
    }

    /// `actor` is saying the words of a shout.
    pub(crate) fn speaks_a_shout(&self, actor: GlobalFormId) -> bool {
        self.say_speakers
            .iter()
            .any(|(id, &s)| s == actor && self.say_for.get(id) == Some(&SayFor::Shout))
    }

    /// The line of `request` is no more said to anyone.
    pub(crate) fn drop_say_target(&mut self, request: u32) {
        self.say_targets.remove(&request);
    }

    /// Who `speaker` talks to: in the conversation with the player, else
    /// in the line it has not finished, else in the line whose fragment
    /// still runs.
    fn target_of(&self, speaker: GlobalFormId, player: GlobalFormId) -> Option<GlobalFormId> {
        if self.with == Some(speaker) {
            return Some(player);
        }
        let said = self.say_targets.iter().rev();
        said.filter(|(id, _)| self.say_speakers.get(id) == Some(&speaker))
            .map(|(_, &t)| t)
            .next()
            .or_else(|| {
                let run = self.fragment_targets.iter().rev();
                run.filter(|f| f.1 == speaker).map(|f| f.2).next()
            })
    }

    /// `actor` is saying a line of its own (not a scene's or a script's)
    /// that the host has not finished.
    pub(crate) fn speaks_own_line(&self, actor: GlobalFormId) -> bool {
        let own = SayFor::Ambient(actor);
        self.say_speakers
            .keys()
            .any(|id| self.say_for.get(id) == Some(&own))
    }

    /// `actor` is saying a line the host has not finished.
    pub(crate) fn speaks_a_line(&self, actor: GlobalFormId) -> bool {
        self.say_speakers.values().any(|&s| s == actor)
    }

    /// The stacks of the `Say` calls waiting for their lines to end.
    pub(crate) fn say_waiting_stacks(&self) -> Vec<u64> {
        self.say_waiting.values().map(|s| s.0).collect()
    }
}

/// A response an actor says: its lines, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogueLine {
    pub info: GlobalFormId,
    pub topic: GlobalFormId,
    pub speaker: GlobalFormId,
    pub responses: Vec<SpokenResponse>,
    /// The conversation ends after this response.
    pub goodbye: bool,
    /// Who it is said to (`Actor.GetDialogueTarget` in its fragments):
    /// the player in a conversation, a scene line's target.
    pub to: Option<GlobalFormId>,
    /// Its subtitle shows however far the speaker is (the response flag
    /// "Force Subtitle", CK wiki "Topic Info").
    pub force_subtitle: bool,
    /// The response's "Audio Output Override" (`SOPM`).
    pub output: Option<GlobalFormId>,
}

/// One line of a [`DialogueLine`].
#[derive(Debug, Clone, PartialEq)]
pub struct SpokenResponse {
    pub text: Option<DialogueText>,
    /// The voice file (lowercase, forward slashes); None when the
    /// speaker has no voice type.
    pub voice: Option<String>,
    pub emotion_type: u32,
    pub emotion_value: u32,
}

/// A line of the player's topic list.
#[derive(Debug, Clone, PartialEq)]
pub struct TopicChoice {
    pub topic: GlobalFormId,
    /// The response the speaker would give now.
    pub info: GlobalFormId,
    pub text: Option<DialogueText>,
    /// The player chose this topic before (the menu greys it).
    pub said: bool,
}

/// The file name part of a voice file (see the module docs).
pub fn voice_file_name(quest: &str, topic: &str, info_local_id: u32, number: u8) -> String {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let (mut q, mut t) = (quest.to_owned(), topic.to_owned());
    if q.chars().count() + t.chars().count() > VOICE_NAME_LEN {
        q = cut(&q, VOICE_QUEST_LEN);
        t = cut(&t, VOICE_NAME_LEN - q.chars().count());
    }
    format!("{q}_{t}_{:08x}_{number}.fuz", info_local_id & 0x00FF_FFFF).to_ascii_lowercase()
}

impl DialogueIndex {
    fn build(st: &mut State) -> DialogueIndex {
        let world = st.world.clone();
        let order = world.load_order();
        let mut out = DialogueIndex::default();
        let mut ids = world.ids_with_signature(*b"DIAL");
        ids.sort();
        for id in ids {
            let def = world.with_record(id, |info, body| {
                let d = Dial::decode(body, info.localized)?;
                Ok::<_, sky_records::DecodeError>(TopicDef {
                    edid: d.edid.to_string(),
                    text: d.full.as_ref().map(|t| DialogueText::new(t, info.plugin)),
                    priority: d.priority(),
                    quest: d
                        .quest
                        .and_then(|q| q.resolve(order, info.plugin).ok())
                        .filter(|q| *q != GlobalFormId::NULL),
                    subtype: d.subtype(),
                    category: d.category(),
                    branch: d
                        .branch
                        .and_then(|b| b.resolve(order, info.plugin).ok())
                        .filter(|b| *b != GlobalFormId::NULL),
                })
            });
            match def {
                Some(Ok(Ok(t))) => {
                    out.by_subtype.entry(t.subtype).or_default().push(id);
                    out.topics.insert(id, t);
                }
                Some(Ok(Err(e))) => st.data_errors.push(format!("{id:?}: {e}")),
                Some(Err(e)) => st.data_errors.push(format!("{id:?}: {e}")),
                None => {}
            }
            for &info in world.topic_infos(id) {
                out.info_topic.insert(info, id);
            }
        }
        let mut ids = world.ids_with_signature(*b"DLBR");
        ids.sort();
        for id in ids {
            let b = world.with_record(id, |info, body| {
                let b = Dlbr::decode(body, info.localized).ok()?;
                let start = b.start?.resolve(order, info.plugin).ok()?;
                // `TNAM` 0: the player's branches (1: favors).
                (b.category.unwrap_or(0) == 0).then_some(BranchDef {
                    flags: b.flags,
                    start,
                })
            });
            if let Some(Ok(Some(b))) = b {
                if b.flags & BRANCH_EXCLUSIVE != 0 {
                    out.exclusive.insert(id, b.start);
                }
                if b.flags & (BRANCH_TOP_LEVEL | BRANCH_BLOCKING) != 0 {
                    out.top_level.push(b);
                }
            }
        }
        out
    }
}

fn load_info(st: &mut State, id: GlobalFormId) -> Option<InfoDef> {
    let world = st.world.clone();
    let order = world.load_order();
    let def = world.with_record(id, |info, body| {
        // A line a plugin deletes (header flag 0x20) is none.
        if info.signature.0 != *b"INFO" || info.flags & 0x20 != 0 {
            return Ok(None);
        }
        let i = Info::decode(body, info.localized)?;
        let res = |f: sky_records::FormRef| {
            f.resolve(order, info.plugin)
                .ok()
                .filter(|g| *g != GlobalFormId::NULL)
        };
        let (mut begin, mut end) = (None, None);
        if let Some(v) = &i.vmad
            && let Some(Fragments::Info(f)) = &v.fragments
        {
            // Flag bit 0: a begin fragment; bit 1: an end fragment. The
            // fragments follow in that order.
            let mut list = f.fragments.iter().map(|g| {
                (
                    g.script.as_str().into_owned(),
                    g.fragment.as_str().into_owned(),
                )
            });
            if f.flags & 1 != 0 {
                begin = list.next();
            }
            if f.flags & 2 != 0 {
                end = list.next();
            }
        }
        Ok::<_, sky_records::DecodeError>(Some(InfoDef {
            flags: i.flags,
            reset_hours: i.reset_hours(),
            conditions: i.conditions.iter().map(|c| Cond::resolve(c, res)).collect(),
            responses: i
                .responses
                .iter()
                .map(|r| ResponseDef {
                    number: r.number,
                    text: r.text.as_ref().map(|t| DialogueText::new(t, info.plugin)),
                    emotion_type: r.emotion_type,
                    emotion_value: r.emotion_value,
                })
                .collect(),
            links: i.links.iter().filter_map(|l| res(*l)).collect(),
            // A goodbye opens no list to back out of.
            walk_away: (i.has(INFO_WALK_AWAY) && !i.has(INFO_GOODBYE))
                .then(|| i.walk_away_topic.and_then(res))
                .flatten()
                .map(|topic| WalkAway {
                    topic,
                    hidden: i.has(INFO_WALK_AWAY_INVISIBLE),
                }),
            shared: i.shared.and_then(res),
            output: i.audio_output.and_then(res),
            prompt: i.prompt.as_ref().map(|t| DialogueText::new(t, info.plugin)),
            speaker: i.speaker.and_then(res),
            begin,
            end,
        }))
    });
    match def {
        Some(Ok(Ok(d))) => d,
        Some(Ok(Err(e))) => {
            st.data_errors.push(format!("{id:?}: {e}"));
            None
        }
        Some(Err(e)) => {
            st.data_errors.push(format!("{id:?}: {e}"));
            None
        }
        None => None,
    }
}

impl State {
    pub(crate) fn dialogue_index(&mut self) -> Arc<DialogueIndex> {
        if let Some(i) = &self.dialogue.index {
            return i.clone();
        }
        let i = Arc::new(DialogueIndex::build(self));
        self.dialogue.index = Some(i.clone());
        i
    }

    /// Builds what the first conversation would otherwise build in its
    /// frame: the index of every topic and branch, and the globals by
    /// EditorID for text tags (about 0.15 s on the full game).
    pub(crate) fn warm_dialogue(&mut self) {
        self.dialogue_index();
        self.global_by_edid("");
    }

    pub(crate) fn info_def(&mut self, id: GlobalFormId) -> Option<Arc<InfoDef>> {
        if let Some(d) = self.dialogue.infos.get(&id) {
            return d.clone();
        }
        let d = load_info(self, id).map(Arc::new);
        self.dialogue.infos.insert(id, d.clone());
        d
    }

    /// The base of `id` when it is a talking activator (`TACT`), an object
    /// the player talks to (CK wiki "TalkingActivator").
    pub(crate) fn talking_activator(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        if self.npc_base(id).is_some() {
            return None;
        }
        let base = self.reference(id)?.base?;
        (self.form_type(base) == "TalkingActivator").then_some(base)
    }

    /// The voice type of an actor: the `VTCK` of the record its template
    /// chain gives for "Use Traits", else its race's for its sex. A talking
    /// activator's is its base's `VNAM` (UESP "Skyrim Mod:Mod File
    /// Format/TACT").
    pub fn voice_type(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        if self.npc_base(actor).is_none() {
            let base = self.talking_activator(actor)?;
            return self.voice_in(base, *b"VNAM", 0);
        }
        // The player sounds as its race and sex do, whatever its record
        // names (`MaleEvenToned`, for a woman too): the list
        // `VoicesPlayer`, which the shout words are conditioned on, is
        // the playable races' `VTCK`.
        if actor == self.player
            && let Some(race) = self.actor_race(actor)
            && let female = self.actor_is_female(actor).unwrap_or(false)
            && let Some(v) = self.voice_of(race, female)
        {
            return Some(v);
        }
        if let Some(v) = self.actor_facts(actor).and_then(|f| f.voice) {
            return Some(v);
        }
        let race = self.actor_race(actor)?;
        let female = self.actor_is_female(actor).unwrap_or(false);
        self.voice_of(race, female)
    }

    /// The voice type of `race` for the sex ([`Dialogue::voices`]).
    fn voice_of(&mut self, race: GlobalFormId, female: bool) -> Option<GlobalFormId> {
        self.voice_in(race, *b"VTCK", usize::from(female))
    }

    /// The `nth` voice type in the `field` of `record`, read once.
    fn voice_in(
        &mut self,
        record: GlobalFormId,
        field: [u8; 4],
        nth: usize,
    ) -> Option<GlobalFormId> {
        if let Some(v) = self.dialogue.voices.get(&(record, nth == 1)) {
            return *v;
        }
        let world = self.world.clone();
        let order = world.load_order();
        let voice = world
            .with_record(record, |info, body| {
                let d = Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| s.signature.0 == field)?
                    .data;
                let raw = d.get(nth * 4..nth * 4 + 4)?;
                let raw = u32::from_le_bytes(raw.try_into().ok()?);
                sky_records::FormRef(raw)
                    .resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            })
            .and_then(Result::ok)
            .flatten();
        self.dialogue.voices.insert((record, nth == 1), voice);
        voice
    }

    /// The voice type of the `NPC_` `npc`, for a line said as it (`ANAM`).
    fn voice_of_npc(&mut self, npc: GlobalFormId) -> Option<GlobalFormId> {
        let facts = sky_world::base_facts::base_facts(&*self.world, npc, npc.0)?;
        match facts.voice {
            Some(v) => Some(v),
            None => self.voice_of(facts.race?, facts.female),
        }
    }

    /// The global with EditorID `name` (case-insensitive).
    fn global_by_edid(&mut self, name: &str) -> Option<GlobalFormId> {
        if self.dialogue.globals.is_none() {
            let map = self
                .world
                .ids_with_signature(*b"GLOB")
                .into_iter()
                .filter_map(|id| Some((self.edid(id)?.to_ascii_lowercase(), id)))
                .collect();
            self.dialogue.globals = Some(map);
        }
        self.dialogue
            .globals
            .as_ref()?
            .get(&name.to_ascii_lowercase())
            .copied()
    }

    fn edid(&self, id: GlobalFormId) -> Option<String> {
        self.world
            .with_record(id, |_, body| {
                Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| s.signature.0 == *b"EDID")
                    .map(|s| sky_records::field::text(s.data).into_owned())
            })
            .and_then(Result::ok)
            .flatten()
    }

    /// The voice file of response `number` of `info` said by `speaker`.
    pub fn voice_file(
        &mut self,
        info: GlobalFormId,
        number: u8,
        speaker: GlobalFormId,
    ) -> Option<String> {
        self.voice_file_as(info, number, speaker, None)
    }

    /// [`State::voice_file`] of a response another's `ANAM` names the voice
    /// of (`said_as`; else `info`'s own).
    fn voice_file_as(
        &mut self,
        info: GlobalFormId,
        number: u8,
        speaker: GlobalFormId,
        said_as: Option<GlobalFormId>,
    ) -> Option<String> {
        let index = self.dialogue_index();
        let topic = index.info_topic.get(&info)?;
        let t = index.topics.get(topic)?;
        let quest = t.quest.and_then(|q| self.quest_def(q))?;
        // A response said as someone else, whatever says it: that one's
        // voice (CK wiki "Topic Info", "Speaker").
        let said_as = said_as.or_else(|| self.info_def(info)?.speaker);
        let voice = match said_as {
            Some(npc) => self.voice_of_npc(npc),
            None => self.voice_type(speaker),
        }?;
        let voice = self.edid(voice)?;
        let plugin = self
            .world
            .load_order()
            .get(info.plugin_index() as usize)?
            .name
            .clone();
        Some(
            format!(
                "sound/voice/{plugin}/{voice}/{}",
                voice_file_name(&quest.edid, &t.edid, info.local_id(), number)
            )
            .to_ascii_lowercase(),
        )
    }

    /// Whether `topic`'s quest runs and its dialogue conditions pass.
    fn topic_open(&mut self, t: &TopicDef, speaker: GlobalFormId, vm: Option<&Vm>) -> bool {
        let Some(quest) = t.quest else {
            return false;
        };
        if !self.quests.get(&quest).is_some_and(|q| q.running) {
            return false;
        }
        let Some(def) = self.quest_def(quest) else {
            return false;
        };
        if self.quest_fails_for(quest, &def, speaker) {
            return false;
        }
        self.evaluate_dialogue(quest, &def.dialogue_conditions, speaker, vm)
    }

    /// The cache of `speaker`, started when it has none.
    fn speaker_cache(&mut self, speaker: GlobalFormId) -> &mut SpeakerCache {
        let level = self.leveled_at(speaker);
        let speakers = &mut self.dialogue.speakers;
        if !speakers.contains_key(&speaker) && speakers.len() >= MAX_SPEAKERS {
            speakers.clear();
        }
        let cache = speakers.entry(speaker).or_default();
        if cache.level != level {
            *cache = SpeakerCache {
                level,
                ..SpeakerCache::default()
            };
        }
        cache
    }

    /// Whether the dialogue conditions of `quest` fail for `speaker` on
    /// its fixed traits alone (cached).
    fn quest_fails_for(
        &mut self,
        quest: GlobalFormId,
        def: &QuestDef,
        speaker: GlobalFormId,
    ) -> bool {
        if let Some(&f) = self.speaker_cache(speaker).quests.get(&quest) {
            return f;
        }
        let f = self.fails_for_speaker(quest, &def.dialogue_conditions, speaker);
        self.speaker_cache(speaker).quests.insert(quest, f);
        f
    }

    /// The responses of `topic` (of `quest`) in order, each flagged when
    /// it fails for `speaker` on its fixed traits alone (cached).
    fn candidates(
        &mut self,
        topic: GlobalFormId,
        quest: GlobalFormId,
        speaker: GlobalFormId,
    ) -> Arc<[(GlobalFormId, bool)]> {
        if let Some(c) = self.speaker_cache(speaker).topics.get(&topic) {
            return Arc::clone(c);
        }
        let world = self.world.clone();
        let list: Arc<[(GlobalFormId, bool)]> = world
            .topic_infos(topic)
            .iter()
            .map(|&id| {
                let fails = match self.info_def(id) {
                    Some(d) => self.fails_for_speaker(quest, &d.conditions, speaker),
                    None => true,
                };
                (id, fails)
            })
            .collect();
        self.speaker_cache(speaker)
            .topics
            .insert(topic, Arc::clone(&list));
        list
    }

    /// Builds what a conversation with `speaker` reads from its cache: its
    /// responses to every greeting, farewell, forced greeting and
    /// top-level topic (of the quests that run now). Cheap once built.
    pub(crate) fn prepare_speaker(&mut self, speaker: GlobalFormId) {
        let index = self.dialogue_index();
        let mut topics: Vec<GlobalFormId> = [SUBTYPE_HELLO, SUBTYPE_GOODBYE, SUBTYPE_FORCE_GREET]
            .iter()
            .filter_map(|s| index.by_subtype.get(s))
            .flatten()
            .copied()
            .collect();
        topics.extend(index.top_level.iter().map(|b| b.start));
        for t in topics {
            let Some(quest) = index.topics.get(&t).and_then(|t| t.quest) else {
                continue;
            };
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            let Some(def) = self.quest_def(quest) else {
                continue;
            };
            if !self.quest_fails_for(quest, &def, speaker) {
                self.candidates(t, quest, speaker);
            }
        }
    }

    fn evaluate_dialogue(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> bool {
        let who = Subjects {
            subject: Some(speaker),
            target: Some(self.dialogue.about.unwrap_or(self.player)),
        };
        self.evaluate_strict(quest, conditions, who, vm)
    }

    /// Whether `speaker` may not say the response `id` now.
    fn spent(&self, id: GlobalFormId, info: &InfoDef, speaker: GlobalFormId) -> bool {
        let now = self.clock_game;
        if self.dialogue.said_by.blocks(id, speaker, now) {
            return true;
        }
        if !info.has(INFO_SAY_ONCE) || !self.dialogue.said_by.by_all(id) {
            return false;
        }
        let reset = f64::from(info.reset_hours);
        let said = self.dialogue.said.get(&id);
        said.is_some_and(|at| reset <= 0.0 || now - at < reset)
    }

    /// The response `speaker` gives for `topic` now (see the module docs).
    pub fn valid_info(
        &mut self,
        topic: GlobalFormId,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<GlobalFormId> {
        let index = self.dialogue_index();
        let t = index.topics.get(&topic)?;
        if !self.topic_open(t, speaker, vm) {
            return None;
        }
        let quest = t.quest?;
        let infos = self.candidates(topic, quest, speaker);
        let mut i = 0;
        while i < infos.len() {
            let (id, fails) = infos[i];
            let Some(def) = self.info_def(id) else {
                i += 1;
                continue;
            };
            if !def.has(INFO_RANDOM) {
                if !fails
                    && !self.spent(id, &def, speaker)
                    && self.evaluate_dialogue(quest, &def.conditions, speaker, vm)
                {
                    return Some(id);
                }
                i += 1;
                continue;
            }
            // A random group: up to the response flagged Random End, or
            // the last Random one.
            let mut group = Vec::new();
            while i < infos.len() {
                let (id, fails) = infos[i];
                let Some(def) = self.info_def(id) else {
                    i += 1;
                    continue;
                };
                if !def.has(INFO_RANDOM) {
                    break;
                }
                i += 1;
                if !fails
                    && !self.spent(id, &def, speaker)
                    && self.evaluate_dialogue(quest, &def.conditions, speaker, vm)
                {
                    group.push(id);
                }
                if def.has(INFO_RANDOM_END) {
                    break;
                }
            }
            if group.is_empty() {
                continue;
            }
            // Those not said yet first, then the ones said longest ago.
            let age = |id: &GlobalFormId| self.dialogue.said.get(id).copied();
            let oldest = group
                .iter()
                .map(age)
                .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))?;
            let pool: Vec<_> = group.iter().copied().filter(|g| age(g) == oldest).collect();
            // A hour that is not a number equals nothing, itself included.
            let pool = if pool.is_empty() { group } else { pool };
            let pick = (self.next_random() % pool.len() as u64) as usize;
            return Some(pool[pick]);
        }
        None
    }

    /// `topics` by quest priority, then topic priority (highest first),
    /// then FormID.
    fn by_priority(&mut self, topics: &mut [GlobalFormId]) {
        let index = self.dialogue_index();
        let mut key = |id: &GlobalFormId| {
            let t = index.topics.get(id);
            let quest = t
                .and_then(|t| t.quest)
                .and_then(|q| self.quest_def(q))
                .map_or(0, |q| q.data.priority);
            (quest, t.map_or(0.0, |t| t.priority))
        };
        let keys: HashMap<GlobalFormId, (u8, f32)> = topics.iter().map(|t| (*t, key(t))).collect();
        topics.sort_by(|a, b| {
            let (ka, kb) = (keys[a], keys[b]);
            kb.0.cmp(&ka.0).then(kb.1.total_cmp(&ka.1)).then(a.cmp(b))
        });
    }

    /// The first valid response among the topics of `subtype`.
    pub fn subtype_info(
        &mut self,
        subtype: [u8; 4],
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        let index = self.dialogue_index();
        let mut topics = index.by_subtype.get(&subtype).cloned().unwrap_or_default();
        topics.retain(|t| {
            index.topics.get(t).is_some_and(|t| {
                t.quest
                    .is_some_and(|q| self.quests.get(&q).is_some_and(|q| q.running))
            })
        });
        self.by_priority(&mut topics);
        topics
            .into_iter()
            .find_map(|t| self.valid_info(t, speaker, vm).map(|i| (t, i)))
    }

    /// The starting topics of the branches `speaker` may be answered
    /// from, with their flags.
    ///
    /// `blocking_only` keeps just the blocking branches: a greeting needs
    /// no others, and answering for the 1400 of a full load order costs
    /// a few milliseconds on the frame.
    fn branch_topics(
        &mut self,
        speaker: GlobalFormId,
        blocking_only: bool,
    ) -> HashMap<GlobalFormId, u32> {
        let index = self.dialogue_index();
        let mut flags: HashMap<GlobalFormId, u32> = HashMap::new();
        let open = |st: &State, start: &GlobalFormId| {
            index.topics.get(start).is_some_and(|t| {
                t.category == CATEGORY_PLAYER
                    && t.quest
                        .is_some_and(|q| st.quests.get(&q).is_some_and(|q| q.running))
            })
        };
        for b in &index.top_level {
            if blocking_only && b.flags & BRANCH_BLOCKING == 0 {
                continue;
            }
            if open(self, &b.start) {
                flags.insert(b.start, b.flags);
            }
        }
        // The exclusive branch the speaker is in is a blocking one.
        let entered = self.dialogue.entered.get(&speaker);
        if let Some(start) = entered.and_then(|b| index.exclusive.get(b))
            && open(self, start)
        {
            *flags.entry(*start).or_default() |= BRANCH_BLOCKING;
        }
        if !blocking_only {
            for t in &self.dialogue.added {
                flags.entry(*t).or_insert(BRANCH_TOP_LEVEL);
            }
        }
        flags
    }

    /// The top-level branches with a valid response for `speaker`, as
    /// (flags, topic, response), by priority.
    fn top_level(
        &mut self,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Vec<(u32, GlobalFormId, GlobalFormId)> {
        let flags = self.branch_topics(speaker, false);
        let mut topics: Vec<_> = flags.keys().copied().collect();
        self.by_priority(&mut topics);
        topics
            .into_iter()
            .filter_map(|t| self.valid_info(t, speaker, vm).map(|i| (flags[&t], t, i)))
            .collect()
    }

    fn choice(&mut self, topic: GlobalFormId, info: GlobalFormId) -> TopicChoice {
        let index = self.dialogue_index();
        let text = self
            .info_def(info)
            .and_then(|i| i.prompt.clone())
            .or_else(|| index.topics.get(&topic).and_then(|t| t.text.clone()));
        let said = self
            .world
            .topic_infos(topic)
            .iter()
            .any(|i| self.dialogue.said.contains_key(i));
        TopicChoice {
            topic,
            info,
            text,
            said,
        }
    }

    /// The response of the winning blocking branch of `speaker`.
    pub(crate) fn blocking(
        &mut self,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        let flags = self.branch_topics(speaker, true);
        let mut topics: Vec<_> = flags.keys().copied().collect();
        self.by_priority(&mut topics);
        // The first with a response: the others need no answer.
        topics
            .into_iter()
            .find_map(|t| self.valid_info(t, speaker, vm).map(|i| (t, i)))
    }

    /// The blocking line `speaker` calls out as its hello (CK wiki
    /// "Dialogue Branch"): none when saying it would use it up, lead on by
    /// itself or run a script that may close its choices (see the module
    /// docs).
    pub(crate) fn blocking_hello(
        &mut self,
        speaker: GlobalFormId,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        let (topic, info) = self.blocking(speaker, None)?;
        let def = self.info_def(info)?;
        let uses = def.has(INFO_SAY_ONCE | INFO_INVISIBLE_CONTINUE) || def.reset_hours > 0.0;
        let scripted = def.begin.is_some() || def.end.is_some();
        let closes = scripted && !def.links.is_empty();
        (!uses && !closes).then_some((topic, info))
    }

    /// The winning blocking branch of `speaker` as the whole list: its
    /// response has a prompt, and neither links nor a goodbye.
    fn blocking_single(&mut self, speaker: GlobalFormId, vm: Option<&Vm>) -> Option<TopicChoice> {
        let (topic, info) = self.blocking(speaker, vm)?;
        let def = self.info_def(info)?;
        if !def.links.is_empty() || def.has(INFO_GOODBYE) {
            return None;
        }
        Some(self.choice(topic, info)).filter(|c| c.text.is_some())
    }

    /// The player's topic list with `speaker`.
    pub fn dialogue_topics(&mut self, speaker: GlobalFormId, vm: Option<&Vm>) -> Vec<TopicChoice> {
        let links = self.dialogue.links.clone();
        let linked: Vec<_> = links
            .into_iter()
            .filter_map(|t| self.valid_info(t, speaker, vm).map(|i| (t, i)))
            .collect();
        if !linked.is_empty() {
            let hidden = self.dialogue.walk_away.filter(|w| w.hidden);
            return linked
                .into_iter()
                .filter(|(t, _)| hidden.is_none_or(|w| w.topic != *t))
                .map(|(t, i)| self.choice(t, i))
                .collect();
        }
        if let Some(only) = self.blocking_single(speaker, vm) {
            return vec![only];
        }
        let mut top = self.top_level(speaker, vm);
        top.retain(|(f, ..)| f & BRANCH_BLOCKING == 0);
        let index = self.dialogue_index();
        let mut out: Vec<TopicChoice> = Vec::new();
        // The rumours line, once it has a response and once it has text.
        let mut rumours: Option<usize> = None;
        for (_, t, i) in top {
            let c = self.choice(t, i);
            let rumour = index
                .topics
                .get(&t)
                .is_some_and(|t| t.subtype == SUBTYPE_RUMORS);
            match (rumour, rumours) {
                (true, Some(at)) => {
                    if out[at].text.is_none() {
                        out[at].text = c.text;
                    }
                }
                (true, None) => {
                    rumours = Some(out.len());
                    out.push(c);
                }
                (false, _) => out.push(c),
            }
        }
        out.retain(|c| c.text.is_some());
        out
    }

    /// Marks `info` said by `speaker` and gives its lines.
    fn speak(
        &mut self,
        topic: GlobalFormId,
        info: GlobalFormId,
        speaker: GlobalFormId,
    ) -> Option<DialogueLine> {
        let def = self.info_def(info)?;
        let now = self.clock_game;
        self.dialogue.said.insert(info, now);
        let once = def.has(INFO_SAY_ONCE);
        let said_by = &mut self.dialogue.said_by;
        said_by.record(info, speaker, once, def.reset_hours, now);
        // A line of an exclusive branch leads into it, one of another
        // branch out; a line of no branch (a goodbye, a bark) neither.
        let index = self.dialogue_index();
        if let Some(branch) = index.topics.get(&topic).and_then(|t| t.branch) {
            if index.exclusive.contains_key(&branch) {
                self.dialogue.entered.insert(speaker, branch);
            } else {
                self.dialogue.entered.remove(&speaker);
            }
        }
        // A shared response's lines (and voice files) are the other's.
        let (owner, lines) = match def.shared.and_then(|s| Some((s, self.info_def(s)?))) {
            Some((s, d)) => (s, d),
            None => (info, def.clone()),
        };
        let responses = lines
            .responses
            .iter()
            .map(|r| SpokenResponse {
                text: r.text.clone(),
                voice: self.voice_file_as(owner, r.number, speaker, def.speaker),
                emotion_type: r.emotion_type,
                emotion_value: r.emotion_value,
            })
            .collect();
        let to = (self.dialogue.with == Some(speaker)).then_some(self.player);
        if to.is_some() && !self.dialogue.conversation.contains(&topic) {
            self.dialogue.conversation.push(topic);
        }
        Some(DialogueLine {
            to,
            info,
            topic,
            speaker,
            responses,
            goodbye: def.has(INFO_GOODBYE),
            force_subtitle: def.has(INFO_FORCE_SUBTITLE),
            output: def.output,
        })
    }

    /// `speaker` says `info` of `topic`, and what follows it without the
    /// player choosing (invisible continue). The links of the last
    /// response become the player's list.
    pub fn say_info(
        &mut self,
        mut topic: GlobalFormId,
        mut info: GlobalFormId,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Vec<DialogueLine> {
        let mut out = Vec::new();
        for _ in 0..MAX_CHAIN {
            let Some(line) = self.speak(topic, info, speaker) else {
                break;
            };
            out.push(line);
            let Some(def) = self.info_def(info) else {
                break;
            };
            self.dialogue.links = def.links.clone();
            self.dialogue.walk_away = def.walk_away;
            if !def.has(INFO_INVISIBLE_CONTINUE) || def.has(INFO_GOODBYE) {
                break;
            }
            let next = def
                .links
                .iter()
                .find_map(|t| self.valid_info(*t, speaker, vm).map(|i| (*t, i)));
            match next {
                Some((t, i)) => (topic, info) = (t, i),
                None => {
                    if def.end.is_some() && self.dialogue.with == Some(speaker) {
                        self.dialogue.follow_on_end = Some(info);
                    }
                    break;
                }
            }
        }
        out
    }

    /// What `speaker` says when the player starts talking: a blocking
    /// branch's response, else the greeting. A guard that is arresting
    /// the player ([`State::arresting`]) says its force-greet topic
    /// (`PFGT`), whose links are the player's ways out; an actor whose
    /// package has it greet ([`crate::greet`]) says the package's topic.
    /// TODO(unverified): the original names an arrest's topic by the
    /// guard's package too.
    pub fn greeting(
        &mut self,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        if self.arresting() == Some(speaker)
            && let Some(found) = self.subtype_info(SUBTYPE_FORCE_GREET, speaker, vm)
        {
            return Some(found);
        }
        if let Some((who, topic)) = self.dialogue.opening
            && who == speaker
            && let Some(found) = self.opening_info(topic, speaker, vm)
        {
            return Some(found);
        }
        self.blocking(speaker, vm)
            .or_else(|| self.subtype_info(SUBTYPE_HELLO, speaker, vm))
    }

    pub fn goodbye(
        &mut self,
        speaker: GlobalFormId,
        vm: Option<&Vm>,
    ) -> Option<(GlobalFormId, GlobalFormId)> {
        self.subtype_info(SUBTYPE_GOODBYE, speaker, vm)
    }

    pub(crate) fn clear_links(&mut self) {
        self.dialogue.links.clear();
        self.dialogue.walk_away = None;
        self.dialogue.follow_on_end = None;
    }
}

/// The host's names for the alias tags: of the `base` record of a
/// reference, which may take its name from a template it picks by the
/// `reference`; of a location, which is both.
pub type NamesOf<'a> = dyn FnMut(GlobalFormId, GlobalFormId) -> Option<ObjectNames> + 'a;

/// A form's names, for the alias tags of a text
/// ([`crate::Runtime::expand_text_in`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectNames {
    /// `FULL`.
    pub full: String,
    /// `SHRT` (an actor's short name), when it has one.
    pub short: Option<String>,
}

impl State {
    /// Asks the host to have `speaker` say `topic` (see
    /// [`crate::Runtime::take_say_requests`]): the request number, or
    /// None when too many wait.
    pub(crate) fn queue_say(
        &mut self,
        speaker: GlobalFormId,
        topic: GlobalFormId,
        who: SayFor,
    ) -> Option<u32> {
        self.queue_say_staged(speaker, topic, who, SayStage::default())
    }

    /// Like [`State::queue_say`], with how the host stages the line.
    pub(crate) fn queue_say_staged(
        &mut self,
        speaker: GlobalFormId,
        topic: GlobalFormId,
        who: SayFor,
        stage: SayStage,
    ) -> Option<u32> {
        if self.dialogue.say_requests.len() >= MAX_SAY_REQUESTS
            || self.dialogue.say_for.len() >= MAX_SAY_REQUESTS
        {
            return None;
        }
        self.dialogue.next_say = self.dialogue.next_say.wrapping_add(1);
        let id = self.dialogue.next_say;
        self.dialogue.say_requests.push(SayRequest {
            id,
            speaker,
            topic,
            info: None,
            stage,
        });
        self.dialogue.say_for.insert(id, who);
        self.dialogue.say_speakers.insert(id, speaker);
        if let Some(target) = stage.target {
            self.dialogue.say_targets.insert(id, target);
        }
        Some(id)
    }

    /// What a text tag stands for, or None when it stands for nothing
    /// here (see [`crate::Runtime::expand_text_in`]).
    fn tag_text(
        &mut self,
        tag: &crate::text_tags::Tag<'_>,
        quest: Option<GlobalFormId>,
        names: &mut NamesOf<'_>,
    ) -> Option<String> {
        use crate::text_tags::{Pronoun, capitalise};
        match (tag.name.as_str(), tag.arg) {
            ("global", Some(name)) => {
                let v = self.global_by_edid(name).and_then(|g| self.global(g))?;
                Some(if v.fract() == 0.0 {
                    format!("{}", v as i64)
                } else {
                    format!("{v:.2}")
                })
            }
            ("crimegold", None) => {
                let faction = self.dialogue.with.and_then(|s| self.actor_crime_faction(s));
                let gold = faction.map_or(0, |f| self.crime_gold(f).total());
                Some(gold.to_string())
            }
            ("bribecost", None) => {
                let with = self.dialogue.with?;
                Some(self.bribe_amount(with).to_string())
            }
            (alias, Some(name)) if alias == "alias" || alias.starts_with("alias.") => {
                let form = self.alias_by_name(quest?, name)?;
                // A reference is named by its base; a location by itself.
                let named = |st: &mut State, names: &mut NamesOf<'_>| {
                    let base = st.reference(form).and_then(|r| r.base);
                    // The player goes by the name it was given.
                    let player =
                        form == st.player || form == st.player_base || base == Some(st.player_base);
                    if player && !st.character.name.is_empty() {
                        return Some(ObjectNames {
                            full: st.character.name.clone(),
                            short: None,
                        });
                    }
                    base.and_then(|b| names(b, form))
                        .or_else(|| names(form, form))
                };
                let sub = alias.strip_prefix("alias.").unwrap_or_default();
                // `Cap` ends any subtag, and alone capitalises the name.
                let (sub, cap) = match sub.strip_suffix("cap") {
                    Some(s) => (s, true),
                    None => (sub, false),
                };
                let text = match sub {
                    "" => named(self, names)?.full,
                    "shortname" => {
                        let n = named(self, names)?;
                        n.short.unwrap_or(n.full)
                    }
                    p => {
                        let pronoun = Pronoun::of_tag(p)?;
                        pronoun.word(self.actor_is_female(form)).to_owned()
                    }
                };
                Some(if cap { capitalise(&text) } else { text })
            }
            _ => None,
        }
    }

    /// What fills the alias of `quest` named `name` (case-insensitive).
    fn alias_by_name(&mut self, quest: GlobalFormId, name: &str) -> Option<GlobalFormId> {
        let def = self.quest_def(quest)?;
        let id = def
            .aliases
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))?
            .id;
        let slot = self.alias_slot(quest, id)?;
        self.aliases[slot].filled
    }
}

// ------------------------------------------------------------- runtime

impl crate::Runtime {
    /// The player starts talking with `speaker`: what it says first (a
    /// blocking branch's response, else its greeting; nothing when no
    /// response is valid). [`crate::Runtime::dialogue_with`] is the
    /// speaker until [`crate::Runtime::dialogue_end`].
    pub fn dialogue_start(&mut self, speaker: GlobalFormId) -> Vec<DialogueLine> {
        let lines = {
            let mut st = lock(&self.shared);
            st.dialogue.with = Some(speaker);
            st.dialogue.conversation.clear();
            st.clear_links();
            // A hello not begun yet would be said over the greeting.
            st.dialogue.drop_own_requests(speaker);
            if !st.dialogue.speaks_a_line(speaker) {
                st.ambient.speaking.remove(&speaker);
            }
            let lines = match st.greeting(speaker, Some(&self.vm)) {
                Some((t, i)) => st.say_info(t, i, speaker, Some(&self.vm)),
                None => Vec::new(),
            };
            // `GetTalkedToPC` is still false for the first greeting.
            st.dialogue.talked.insert(speaker);
            lines
        };
        self.begin_fragments(&lines);
        lines
    }

    /// Whether the conversation `speaker` opens with `lines` (of
    /// [`crate::Runtime::dialogue_start`]) shows the dialogue menu; when
    /// not, the lines are said with the player free
    /// ([`crate::Runtime::dialogue_say_free`]). Ask while it is still the
    /// [`crate::Runtime::dialogue_with`]: topics have conditions on that.
    pub fn dialogue_opens_menu(&mut self, speaker: GlobalFormId, lines: &[DialogueLine]) -> bool {
        let mut st = lock(&self.shared);
        if st.arresting() == Some(speaker)
            || st.dialogue.opening.is_some_and(|(who, _)| who == speaker)
        {
            return true;
        }
        if let Some(first) = lines.first() {
            if first.goodbye {
                return false;
            }
            if let Some(def) = st.info_def(first.info) {
                if !def.links.is_empty() {
                    return true;
                }
                let flags = st.branch_topics(speaker, true);
                let blocking = flags.contains_key(&first.topic);
                if blocking && st.choice(first.topic, first.info).text.is_some() {
                    return true;
                }
            }
        }
        !st.dialogue_topics(speaker, Some(&self.vm)).is_empty()
    }

    /// `speaker` says its greeting without the menu: the conversation is
    /// over, and the line is one of the actor's own, so it gets no other
    /// while it lasts. Returns the request the host reports done with
    /// [`crate::Runtime::say_finished`].
    pub fn dialogue_say_free(&mut self, speaker: GlobalFormId) -> u32 {
        let mut st = lock(&self.shared);
        if st.dialogue.with == Some(speaker) {
            st.clear_links();
            st.dialogue.with = None;
        }
        st.dialogue.next_say = st.dialogue.next_say.wrapping_add(1);
        let id = st.dialogue.next_say;
        let player = st.player;
        st.dialogue.say_for.insert(id, SayFor::Ambient(speaker));
        st.dialogue.say_speakers.insert(id, speaker);
        st.dialogue.say_targets.insert(id, player);
        st.ambient.speaking.insert(speaker);
        st.ambient.greeted(speaker);
        id
    }

    /// The player's topic list with `speaker` now.
    pub fn dialogue_topics(&mut self, speaker: GlobalFormId) -> Vec<TopicChoice> {
        lock(&self.shared).dialogue_topics(speaker, Some(&self.vm))
    }

    /// The player chose `topic`: what `speaker` answers (empty when the
    /// topic has no valid response any more).
    pub fn dialogue_choose(
        &mut self,
        speaker: GlobalFormId,
        topic: GlobalFormId,
    ) -> Vec<DialogueLine> {
        let lines = {
            let mut st = lock(&self.shared);
            st.clear_links();
            match st.valid_info(topic, speaker, Some(&self.vm)) {
                Some(i) => st.say_info(topic, i, speaker, Some(&self.vm)),
                None => Vec::new(),
            }
        };
        self.begin_fragments(&lines);
        lines
    }

    /// The player leaves the conversation at the choices: what `speaker`
    /// says to that, their walk-away topic, else the goodbye.
    pub fn dialogue_end(&mut self, speaker: GlobalFormId) -> Vec<DialogueLine> {
        self.dialogue_back_out(speaker, &[])
    }

    /// The same while `speaker` still says the first of `unsaid`, the rest
    /// following without a choice: the walk-away topic is that line's own.
    pub fn dialogue_back_out(
        &mut self,
        speaker: GlobalFormId,
        unsaid: &[DialogueLine],
    ) -> Vec<DialogueLine> {
        let lines = {
            let mut st = lock(&self.shared);
            let walk_away = match unsaid.split_first() {
                None => st.dialogue.walk_away,
                Some((now, next)) => {
                    let own = st.info_def(now.info).and_then(|d| d.walk_away);
                    // It follows anyway: its begin fragment has run.
                    if let Some(at) = own.and_then(|w| next.iter().position(|l| l.topic == w.topic))
                    {
                        st.clear_links();
                        st.dialogue.with = None;
                        return next[at..].to_vec();
                    }
                    own
                }
            };
            let away = walk_away.and_then(|w| {
                let info = st.valid_info(w.topic, speaker, Some(&self.vm))?;
                Some((w.topic, info))
            });
            st.clear_links();
            let lines = match away.or_else(|| st.goodbye(speaker, Some(&self.vm))) {
                Some((t, i)) => st.say_info(t, i, speaker, Some(&self.vm)),
                None => Vec::new(),
            };
            st.clear_links();
            st.dialogue.with = None;
            lines
        };
        self.begin_fragments(&lines);
        lines
    }

    /// The conversation with `speaker` is over without a goodbye (the
    /// speaker ended it itself, or the menu went away): nothing is
    /// picked, marked said or run.
    pub fn dialogue_close(&mut self, speaker: GlobalFormId) {
        let mut st = lock(&self.shared);
        if st.dialogue.with == Some(speaker) {
            st.clear_links();
            st.dialogue.with = None;
        }
    }

    /// Why `speaker` has (or lacks) a response for `topic`, for debugging:
    /// the quest's state, then each response with the first condition
    /// that fails.
    pub fn dialogue_explain(&mut self, speaker: GlobalFormId, topic: GlobalFormId) -> String {
        let mut st = lock(&self.shared);
        let index = st.dialogue_index();
        let Some(t) = index.topics.get(&topic) else {
            return "not a topic".into();
        };
        let Some(quest) = t.quest else {
            return "no quest".into();
        };
        let Some(def) = st.quest_def(quest) else {
            return "quest does not load".into();
        };
        let who = Subjects {
            subject: Some(speaker),
            target: Some(st.player),
        };
        let failing = |st: &mut State, conds: &[Cond]| {
            if st.evaluate_strict(quest, conds, who, Some(&self.vm)) {
                return None;
            }
            // The first condition of the first group that fails.
            let mut start = 0;
            for (i, c) in conds.iter().enumerate() {
                if c.or && i + 1 != conds.len() {
                    continue;
                }
                if !st.evaluate_strict(quest, &conds[start..=i], who, Some(&self.vm)) {
                    return Some(format!(
                        "{} {:?}",
                        conds[start].function_name(),
                        conds[start].params
                    ));
                }
                start = i + 1;
            }
            Some("?".into())
        };
        let mut out = format!(
            "quest {} running {}",
            def.edid,
            st.quests.get(&quest).is_some_and(|q| q.running)
        );
        if let Some(f) = failing(&mut st, &def.dialogue_conditions) {
            out += &format!(", quest condition fails: {f}");
        }
        let world = st.world.clone();
        for &i in world.topic_infos(topic) {
            let Some(d) = st.info_def(i) else { continue };
            out += &match failing(&mut st, &d.conditions) {
                Some(f) => format!("\n  {:08X} fails: {f}", i.local_id()),
                None => format!("\n  {:08X} passes", i.local_id()),
            };
        }
        out
    }

    /// Every topic whose EditorID or owning quest's contains `needle`
    /// (case-insensitive), for debugging.
    pub fn dialogue_find_topics(&mut self, needle: &str) -> Vec<(GlobalFormId, String)> {
        let mut st = lock(&self.shared);
        let index = st.dialogue_index();
        let needle = needle.to_ascii_lowercase();
        let mut out: Vec<_> = index
            .topics
            .iter()
            .filter_map(|(id, t)| {
                let quest = t.quest.and_then(|q| st.quest_def(q));
                let name = format!(
                    "{}/{} {} quest priority {} topic priority {}",
                    quest.as_ref().map(|q| q.edid.clone()).unwrap_or_default(),
                    t.edid,
                    String::from_utf8_lossy(&t.subtype),
                    quest.as_ref().map_or(0, |q| q.data.priority),
                    t.priority
                );
                name.to_ascii_lowercase()
                    .contains(&needle)
                    .then_some((*id, name))
            })
            .collect();
        out.sort();
        out
    }

    /// The text of `topic` (the player's line).
    pub fn dialogue_topic_text(&mut self, topic: GlobalFormId) -> Option<DialogueText> {
        let index = lock(&self.shared).dialogue_index();
        index.topics.get(&topic).and_then(|t| t.text.clone())
    }

    /// The voice file of response `number` of `info` in `speaker`'s
    /// voice (see the module docs).
    pub fn dialogue_voice_file(
        &mut self,
        info: GlobalFormId,
        number: u8,
        speaker: GlobalFormId,
    ) -> Option<String> {
        lock(&self.shared).voice_file(info, number, speaker)
    }

    /// `text` with its tags replaced where no name is needed: see
    /// [`crate::Runtime::expand_text_in`].
    pub fn expand_text(&self, text: &str) -> String {
        self.expand_text_in(text, None, &mut |_, _| None)
    }

    /// `text` with its tags replaced (see [`crate::text_tags`]):
    /// `<Global=Name>` by the value of the global with that EditorID
    /// (whole numbers without decimals), `<CrimeGold>` by the player's
    /// bounty with the crime faction of the actor it talks with,
    /// `<BribeCost>` by what that actor wants to be bribed
    /// (`Actor.GetBribeAmount`), and the alias tags (`<Alias=Name>`,
    /// `<Alias.ShortName=Name>`, `<Alias.Cap=Name>`,
    /// `<Alias.PronounObj=Name>` and the other pronouns) by the name or the pronoun of what fills
    /// alias `Name` of `quest` (`names` gives a form's full and short
    /// name: the host reads them from its string tables). A tag that has
    /// nothing to stand for (an unknown global, an alias nothing fills,
    /// no actor talked with) stays as written. Survival Mode's `[SURV=...]`
    /// goes first ([`crate::Runtime::survival_text`]).
    pub fn expand_text_in(
        &self,
        text: &str,
        quest: Option<GlobalFormId>,
        names: &mut NamesOf<'_>,
    ) -> String {
        let text = &self.survival_text(text);
        if !text.contains('<') {
            return text.to_owned();
        }
        let mut st = lock(&self.shared);
        let st = &mut *st;
        crate::text_tags::expand(text, &mut |tag| st.tag_text(tag, quest, names))
    }

    /// The quest `topic` belongs to.
    pub fn dialogue_topic_quest(&mut self, topic: GlobalFormId) -> Option<GlobalFormId> {
        let index = lock(&self.shared).dialogue_index();
        index.topics.get(&topic).and_then(|t| t.quest)
    }

    /// The actor the player talks with.
    pub fn dialogue_with(&self) -> Option<GlobalFormId> {
        lock(&self.shared).dialogue.with
    }

    /// Whether response `info` was said.
    pub fn dialogue_said(&self, info: GlobalFormId) -> bool {
        lock(&self.shared).dialogue.said.contains_key(&info)
    }

    /// The response `speaker` would give for `topic` now.
    pub fn dialogue_response(
        &mut self,
        speaker: GlobalFormId,
        topic: GlobalFormId,
    ) -> Option<GlobalFormId> {
        lock(&self.shared).valid_info(topic, speaker, Some(&self.vm))
    }

    /// `line` is counted as said without being heard to its end (a save
    /// under it): its end fragment runs and nothing follows it by itself.
    /// A link the fragment makes valid is then a topic of the player's.
    pub fn dialogue_line_settled(&mut self, line: &DialogueLine) {
        lock(&self.shared)
            .dialogue
            .follow_on_end
            .take_if(|i| *i == line.info);
        self.info_fragment(line, false);
    }

    /// The speaker finished saying `line`: its end fragment runs.
    ///
    /// The lines to say next, when `line` is an invisible continue whose
    /// link only the fragment made valid (CK wiki "Topic Info": the next
    /// response begins when this one is finished; `MQ201`'s Malborn asks
    /// for the gear once stage 50 is set by this very fragment).
    pub fn dialogue_line_ended(&mut self, line: &DialogueLine) -> Vec<DialogueLine> {
        self.info_fragment(line, false);
        let follows = {
            let mut st = lock(&self.shared);
            st.dialogue.follow_on_end.take_if(|i| *i == line.info)
        };
        if follows.is_none() {
            return Vec::new();
        }
        // The stage the link waits for is set by the fragment just queued.
        self.run_ops(FOLLOW_OPS);
        let lines = {
            let mut st = lock(&self.shared);
            let links = st.dialogue.links.clone();
            let next = links.iter().find_map(|t| {
                st.valid_info(*t, line.speaker, Some(&self.vm))
                    .map(|i| (*t, i))
            });
            match next {
                Some((t, i)) => st.say_info(t, i, line.speaker, Some(&self.vm)),
                None => Vec::new(),
            }
        };
        self.begin_fragments(&lines);
        lines
    }

    /// Whether the line `info`, asked for by `request`, is said again
    /// after a load: a scene's action and a package's `Say` are saved as
    /// not done, and what may be said twice is then said over, end
    /// fragment and all.
    pub fn said_again_after_load(&self, request: u32, info: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        matches!(
            st.dialogue.say_for.get(&request),
            Some(SayFor::Scene | SayFor::Package)
        ) && st
            .info_def(info)
            .is_some_and(|d| !d.has(INFO_SAY_ONCE) && d.reset_hours <= 0.0)
    }

    /// What scripts asked actors to say (`ObjectReference.Say`) since the
    /// last call, as the responses chosen (their begin fragments run). The
    /// script that called `Say` waits until the host reports the request
    /// done ([`crate::Runtime::say_finished`]); a request that has no
    /// response to give is not listed, and its caller goes on at once.
    pub fn take_say_requests(&mut self) -> Vec<ScriptedSay> {
        let (said, empty): (Vec<ScriptedSay>, Vec<u32>) = {
            let mut st = lock(&self.shared);
            let requests = std::mem::take(&mut st.dialogue.say_requests);
            let links = std::mem::take(&mut st.dialogue.links);
            let walk_away = st.dialogue.walk_away.take();
            let (mut said, mut empty) = (Vec::new(), Vec::new());
            for r in requests {
                st.dialogue.crime_victim = st
                    .dialogue
                    .victim_requests
                    .remove(&r.id)
                    .then_some(r.speaker);
                st.dialogue.shouting = st
                    .dialogue
                    .shout_requests
                    .remove(&r.id)
                    .map(|shout| (r.speaker, shout));
                st.dialogue.about = st.dialogue.body_requests.remove(&r.id);
                let info = r
                    .info
                    .or_else(|| st.valid_info(r.topic, r.speaker, Some(&self.vm)));
                let mut lines = match info {
                    Some(i) => st.say_info(r.topic, i, r.speaker, Some(&self.vm)),
                    None => Vec::new(),
                };
                if let Some(target) = r.stage.target {
                    lines.iter_mut().for_each(|l| l.to = Some(target));
                }
                if lines.is_empty() {
                    empty.push(r.id);
                } else {
                    said.push(ScriptedSay {
                        id: r.id,
                        lines,
                        stage: r.stage,
                    });
                }
            }
            st.dialogue.crime_victim = None;
            st.dialogue.shouting = None;
            st.dialogue.about = None;
            // A scripted line does not change the player's list.
            st.dialogue.links = links;
            st.dialogue.walk_away = walk_away;
            (said, empty)
        };
        for s in &said {
            self.begin_fragments(&s.lines);
        }
        for id in empty {
            self.say_finished(id);
        }
        said
    }

    /// The host finished (or gave up on) the scripted line `id` of
    /// `Runtime::take_say_requests`: the `Say` call waiting on it
    /// returns. False when nothing waited.
    pub fn say_finished(&mut self, id: u32) -> bool {
        let stack = {
            let mut st = lock(&self.shared);
            st.dialogue.say_speakers.remove(&id);
            st.dialogue.drop_say_target(id);
            match st.dialogue.say_for.remove(&id) {
                Some(SayFor::Scene) => st.scene_line_over(id),
                Some(SayFor::Ambient(a)) => st.ambient_line_over(a),
                Some(SayFor::Package | SayFor::Shout) | None => {}
            }
            st.dialogue.say_waiting.remove(&id)
        };
        stack.is_some_and(|s| self.vm.resume(s, Value::None))
    }

    /// A package has `actor` say a line of `topic` to `to` (its `Say`
    /// procedure): queued like a script's `Say`. The request's number, for
    /// [`crate::Runtime::say_pending`]; None when too many lines wait.
    pub fn say_by_order(
        &mut self,
        actor: GlobalFormId,
        topic: GlobalFormId,
        to: Option<GlobalFormId>,
    ) -> Option<u32> {
        let stage = SayStage {
            target: to.filter(|&t| t != actor),
            ..SayStage::default()
        };
        lock(&self.shared).queue_say_staged(actor, topic, SayFor::Package, stage)
    }

    /// Whether the line of `request` is still to be said or being said.
    pub fn say_pending(&self, request: u32) -> bool {
        lock(&self.shared)
            .dialogue
            .say_speakers
            .contains_key(&request)
    }

    /// Whether `actor` is saying a line that is not over, whoever asked
    /// for it.
    pub fn is_saying(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).dialogue.speaks_a_line(actor)
    }

    /// Builds what a conversation with `speaker` would read from its
    /// cache, so the greeting is not what builds it: the host calls this
    /// when the player's crosshair is on an actor (the cache is per speaker, `SpeakerCache`).
    pub fn dialogue_prepare(&mut self, speaker: GlobalFormId) {
        let mut st = lock(&self.shared);
        if st.npc_base(speaker).is_some() {
            st.prepare_speaker(speaker);
        }
    }

    fn begin_fragments(&mut self, lines: &[DialogueLine]) {
        for l in lines {
            self.info_fragment(l, true);
        }
    }

    /// Runs the begin or end fragment of a line's `INFO`, with the
    /// speaker as argument, on the response's own scripts.
    fn info_fragment(&mut self, line: &DialogueLine, begin: bool) {
        let (fragment, speaker) = {
            let mut st = lock(&self.shared);
            let Some(def) = st.info_def(line.info) else {
                return;
            };
            let f = if begin { &def.begin } else { &def.end };
            let Some(f) = f.clone() else {
                return;
            };
            (f, st.form_value(line.speaker))
        };
        self.attach_form(line.info);
        let obj = ObjRef::new(form_handle(line.info), &fragment.0);
        let id = self.vm.call_method(obj, &fragment.1, vec![speaker]);
        self.stats.fragments_run += 1;
        self.fragments.push((id, None));
        if let Some(to) = line.to {
            let mut st = lock(&self.shared);
            st.dialogue.fragment_targets.push((id, line.speaker, to));
        }
    }
}

// ------------------------------------------------------------- natives

/// `Topic.Add()`: the topic joins the player's list.
pub(crate) fn topic_add(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    if st.dialogue_index().topics.contains_key(&id) {
        st.dialogue.added.insert(id);
    }
    Ok(Value::None)
}

/// `TopicInfo.GetOwningQuest()`: the quest of the response's topic.
pub(crate) fn info_owning_quest(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let index = st.dialogue_index();
    let quest = index
        .info_topic
        .get(&id)
        .and_then(|t| index.topics.get(t))
        .and_then(|t| t.quest);
    Ok(match quest {
        Some(q) => st.form_value(q),
        None => Value::None,
    })
}

/// What a script made an actor say: the responses, in order (see
/// [`crate::Runtime::take_say_requests`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedSay {
    /// The request, for [`crate::Runtime::say_finished`].
    pub id: u32,
    pub lines: Vec<DialogueLine>,
    /// How the host stages it (see [`SayStage`]).
    pub stage: SayStage,
}

/// Binds `ObjectReference.Say(topic, speakAs, inPlayersHead)`: queued for
/// the host ([`crate::Runtime::take_say_requests`]), and the calling stack
/// waits until the host says the line is over
/// ([`crate::Runtime::say_finished`]).
pub(crate) fn register_latent(vm: &mut Vm, shared: &Shared) {
    let s = Arc::clone(shared);
    vm.register_native("ObjectReference", "Say", move |c| {
        let mut st = lock(&s);
        let id = match this_form(c) {
            Ok(id) => id,
            Err(e) => return NativeResult::Error(e),
        };
        let speaker = form_arg(c, 1).unwrap_or(id);
        let Some(topic) = form_arg(c, 0) else {
            return NativeResult::Return(Value::None);
        };
        if st.dialogue.say_requests.len() >= MAX_SAY_REQUESTS {
            return NativeResult::Return(Value::None);
        }
        st.dialogue.next_say = st.dialogue.next_say.wrapping_add(1);
        let request = st.dialogue.next_say;
        st.dialogue.say_requests.push(SayRequest {
            id: request,
            speaker,
            topic,
            info: None,
            stage: SayStage {
                in_head: matches!(c.args.get(2), Some(Value::Bool(true))),
                ..SayStage::default()
            },
        });
        st.dialogue.say_waiting.insert(request, c.stack);
        st.dialogue.say_speakers.insert(request, speaker);
        NativeResult::Suspend
    });
}

/// `Actor.GetDialogueTarget()`: "the actor this actor is currently in
/// dialogue with", always None on the player (CK wiki "GetDialogueTarget -
/// Actor", <https://ck.uesp.net/wiki/GetDialogueTarget_-_Actor>). Had for
/// the player's conversation, for a line said to the player without the
/// menu and for a scene's line with a target, on the speaker, while the
/// line and its fragments run. TODO(unverified):
/// whether a scene line's target answers with the speaker, and whom an
/// actor's own lines (hellos, idle chatter) are said to; both None here.
pub(crate) fn get_dialogue_target(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let player = st.player;
    let target = st.dialogue.target_of(id, player).filter(|_| id != player);
    Ok(target.map_or(Value::None, |t| st.form_value(t)))
}

/// `ObjectReference.IsInDialogueWithPlayer()`.
pub(crate) fn is_in_dialogue_with_player(
    st: &mut State,
    c: &NativeCall<'_>,
) -> Result<Value, String> {
    let id = this_form(c)?;
    Ok(Value::Bool(st.dialogue.with == Some(id)))
}

#[cfg(test)]
mod tests {
    use super::voice_file_name;

    /// Names taken from the voice archive's file list.
    #[test]
    fn voice_file_names_cut_long_editor_ids() {
        // Together at most 25 characters: nothing is cut.
        assert_eq!(
            voice_file_name("FavorJobsChopWood", "", 0x0001_A0ED, 1),
            "favorjobschopwood__0001a0ed_1.fuz"
        );
        assert_eq!(
            voice_file_name("MG01", "MG01InitialBranchTopic", 0x0008_EC38, 2),
            "mg01_mg01initialbranchtopi_0008ec38_2.fuz"
        );
        // Longer: the quest's to 10, the topic's to the rest.
        assert_eq!(
            voice_file_name("DialogueGeneric", "RentRoomTopic", 0x0009_CC95, 1),
            "dialoguege_rentroomtopic_0009cc95_1.fuz"
        );
        assert_eq!(
            voice_file_name("DialogueGeneric", "DialogueGenericHello", 0x000D_2C26, 1),
            "dialoguege_dialoguegeneric_000d2c26_1.fuz"
        );
        // The load-order byte is not part of the name.
        assert_eq!(
            voice_file_name("Q", "T", 0x0500_0ABC, 3),
            "q_t_00000abc_3.fuz"
        );
    }
}
