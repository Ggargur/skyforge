//! The story manager: events start quests.
//!
//! Sources: the CK wiki's "Story Manager", "SM Event Node", "Actor Dialogue
//! Event", "Script Event", "Keyword.SendStoryEvent" and "GetEventData"
//! pages, UESP's `SMEN`, `SMBN` and `SMQN` record pages, and what the 657
//! nodes of the masters hold ([`sky_records::story`]). What the pages leave
//! open is marked TODO(unverified).
//!
//! # Why
//!
//! Most scene quests of the masters (the `Dialogue...Scene...` quests of
//! the towns: 886 of their aliases) are not start-game-enabled and have
//! aliases that are filled "from an event" (`ALFE`, `ALFD`): the quest
//! can only be started by the story manager, with the data of the event
//! that started it. Without it no alias fills and the quest refuses to
//! start ([`crate::quest::AliasFill::FromEvent`]).
//!
//! # Model
//!
//! An event is a kind (`ADIA` the actor dialogue, `CLOC`, `SCPT` the script
//! event of `Keyword.SendStoryEvent`, ...) with data: two references (`R1`,
//! `R2`), two locations (`L1`, `L2`), a keyword (`K1`), a form (`F1`) and
//! two numbers (`V1`, `V2`). Every kind has an `SMEN` node, the root of a
//! tree of `SMBN` branches and `SMQN` quest nodes.
//!
//! What the player does is told by [`crate::story_events`].
//!
//! - A node is processed when its conditions pass (run on the player;
//!   `GetEventData` and "run on event data" read the event). A branch or
//!   event node processes its children top to bottom, or in random order
//!   when it is random, until one consumes the event.
//! - A quest node starts at most "num quests to run" of its quests (one
//!   without that flag): in its order, or random. It skips a quest that
//!   runs, one whose node conditions or own event conditions (`QUST`, after
//!   `NEXT`) fail, one that was started less than
//!   its "hours until reset" ago, and, with "do all before repeating", one
//!   that has run in this round (once all have, the round starts over).
//!   It starts nothing while "max concurrent" of its quests run.
//!   A quest whose aliases cannot be filled with the event does not start
//!   and the next is tried.
//! - An event is consumed when a quest node starts a quest, unless the
//!   node "shares the event": then the next node is processed too.
//!
//! The data of the event stays with the quest while it runs, for
//! `GetEventData` in its conditions.
//!
//! The hours until reset are stored as the Creation Kit's hours times 24
//! (the masters hold 576 for the town scene quests the CK shows as 24);
//! they are divided by 24 and compared with the game clock in hours.
//!
//! The `O1` event member is answered for `CRFT` only: the 42 `SCEN` and
//! 5 `QUST` conditions of the masters that read it all belong to `CRFT`
//! quests.
//!
//! TODO(unverified): `XNAM` is the maximum of running quests when it is not
//! 0 (the flag that turns it on is not known).
//!
//! # Actor dialogue
//!
//! The `ADIA` event ("an NPC initiates a random conversation with another
//! NPC") is sent from the actors the host lists around the player
//! ([`crate::ambient::Nearby`]): every `fAISocialTimerForConversationsMin`
//! to `...Max` seconds (10 and 30), with a chance of
//! `fAISocialchanceForConversation` percent (10), a calm actor within
//! `fAISocialRadiusToTriggerConversation` (500) of the player and its
//! nearest calm neighbour within `iAISocialDistanceToTriggerEvent` (200)
//! of it start a conversation: `R1`, `R2` and `L1`, the location of the
//! first. The settings' names are the game's; what each of them counts is
//! TODO(unverified) (no page says), as is that interiors use the same
//! chance.
//!
//! # Change of location
//!
//! `CLOC` goes with each change of the player's location that
//! `OnLocationChange` hears of ([`crate::location_events`]): `R1` the
//! player, `L1` the old location, `L2` the new one (CK wiki "Change
//! Location Event"), and the quests it starts get `OnStoryChangeLocation`.
//! Either location may be none. TODO(unverified): that the original sends
//! it with no new location (the page says "enters a new Location"), where
//! it comes beside `OnLocationChange`, and whether another actor's change
//! is ever sent (the page: "almost always the player").
//!
//! # Saves
//!
//! The story manager's memory is saved (section `STMG`): when it started
//! each quest, the quests of each node's round, and the event of each
//! running quest. The social timer is per session.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::package::interrupt;
use sky_records::story::{StoryNode, StoryNodeKind};

use crate::ambient::{Mood, Nearby};
use crate::state::State;

/// Nodes processed and quest starts tried for one event at most (guards a
/// hostile tree).
const MAX_NODES: usize = 4096;
/// The stored reset time of a quest is the Creation Kit's hours times this.
const RESET_UNITS_PER_HOUR: f32 = 24.0;
/// Deepest tree followed.
const MAX_DEPTH: usize = 32;
/// Quests started by one event at most.
const MAX_STARTED: usize = 32;
/// Most children one node has (the rest are not read).
const MAX_CHILDREN: usize = 4096;
/// Most quests a quest node holds that are read.
const MAX_NODE_QUESTS: usize = 4096;
/// Most nodes, quests, events a save may hold.
pub const MAX_SAVED: usize = 1 << 16;
/// Event code: an actor starts a conversation with another.
pub const EVENT_ACTOR_DIALOGUE: [u8; 4] = *b"ADIA";
/// Event code: a script's `Keyword.SendStoryEvent`.
pub const EVENT_SCRIPT: [u8; 4] = *b"SCPT";

/// Event code: the player is in another location.
pub const EVENT_CHANGE_LOCATION: [u8; 4] = *b"CLOC";

/// One event sent to the story manager.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoryEvent {
    /// The event's code (`ADIA`).
    pub kind: [u8; 4],
    /// `R1`, `R2`.
    pub refs: [Option<GlobalFormId>; 2],
    /// `L1`, `L2`.
    pub locations: [Option<GlobalFormId>; 2],
    /// `K1`: the keyword of a script event.
    pub keyword: Option<GlobalFormId>,
    /// `F1`: the form of an event that has one (an item added).
    pub form: Option<GlobalFormId>,
    /// `V1`, `V2`.
    pub values: [i32; 2],
}

impl StoryEvent {
    pub fn new(kind: [u8; 4]) -> StoryEvent {
        StoryEvent {
            kind,
            ..Default::default()
        }
    }

    /// The form of member `code` (`R1`, `R2`, `L1`, `L2`, `K1`, `F1`).
    pub fn member(&self, code: [u8; 2]) -> Option<GlobalFormId> {
        match &code {
            b"R1" => self.refs[0],
            b"R2" => self.refs[1],
            b"L1" => self.locations[0],
            b"L2" => self.locations[1],
            b"K1" => self.keyword,
            // `O1`, the object made, is `CRFT`'s only form.
            b"F1" => self.form,
            b"O1" if self.kind == *b"CRFT" => self.form,
            _ => None,
        }
    }

    /// The number of member `V1` or `V2`.
    pub fn value(&self, code: [u8; 2]) -> Option<f32> {
        match &code {
            b"V1" => Some(self.values[0] as f32),
            b"V2" => Some(self.values[1] as f32),
            _ => None,
        }
    }
}

struct QuestEntry {
    quest: GlobalFormId,
    reset_hours: f32,
    conditions: Vec<Cond>,
}

struct Node {
    kind: StoryNodeKind,
    flags: u32,
    max_concurrent: u32,
    quests_to_run: u32,
    conditions: Vec<Cond>,
    quests: Vec<QuestEntry>,
    children: Vec<GlobalFormId>,
}

impl Node {
    fn random(&self) -> bool {
        self.flags & sky_records::story::NODE_RANDOM != 0
    }
    fn shares_event(&self) -> bool {
        self.flags & sky_records::story::NODE_SHARES_EVENT != 0
    }
    fn do_all(&self) -> bool {
        self.flags & sky_records::story::NODE_DO_ALL_BEFORE_REPEATING != 0
    }
}

/// Every node, read once.
#[derive(Default)]
pub(crate) struct StoryTree {
    nodes: HashMap<GlobalFormId, Node>,
    /// The event node of each event code.
    events: HashMap<[u8; 4], GlobalFormId>,
}

/// The children of a node in the order the game shows them: the linked
/// list of `SNAM`, from the child with none; what the list does not reach
/// (a mod's node that points elsewhere) goes last, by id.
fn order_children(mut kids: Vec<(GlobalFormId, Option<GlobalFormId>)>) -> Vec<GlobalFormId> {
    kids.sort_unstable_by_key(|k| k.0);
    kids.truncate(MAX_CHILDREN);
    let mut by_prev: HashMap<Option<GlobalFormId>, VecDeque<GlobalFormId>> = HashMap::new();
    for &(id, prev) in &kids {
        by_prev.entry(prev).or_default().push_back(id);
    }
    let mut out = Vec::with_capacity(kids.len());
    let mut placed = HashSet::new();
    let mut cur = None;
    while let Some(id) = by_prev.get_mut(&cur).and_then(|q| {
        while let Some(id) = q.pop_front() {
            if !placed.contains(&id) {
                return Some(id);
            }
        }
        None
    }) {
        placed.insert(id);
        out.push(id);
        cur = Some(id);
    }
    out.extend(kids.iter().map(|k| k.0).filter(|id| !placed.contains(id)));
    out
}

impl StoryTree {
    fn load(st: &mut State) -> StoryTree {
        let world = st.world.clone();
        let order = world.load_order();
        let mut nodes = HashMap::new();
        let mut events: HashMap<[u8; 4], GlobalFormId> = HashMap::new();
        let mut kids: HashMap<GlobalFormId, Vec<(GlobalFormId, Option<GlobalFormId>)>> =
            HashMap::new();
        for sig in [*b"SMEN", *b"SMBN", *b"SMQN"] {
            for id in world.ids_with_signature(sig) {
                let read = world.with_record(id, |info, body| {
                    let n = StoryNode::decode_node(body, sig).ok()?;
                    let res = |f: sky_records::FormRef| {
                        f.resolve(order, info.plugin)
                            .ok()
                            .filter(|g| *g != GlobalFormId::NULL)
                    };
                    let conds = |list: &[sky_records::Condition<'_>]| -> Vec<Cond> {
                        list.iter().map(|c| Cond::resolve(c, res)).collect()
                    };
                    let node = Node {
                        kind: n.kind,
                        flags: n.flags,
                        max_concurrent: n.max_concurrent,
                        quests_to_run: n.quests_to_run().min(MAX_STARTED as u32),
                        conditions: conds(&n.conditions),
                        quests: n
                            .quests
                            .iter()
                            .take(MAX_NODE_QUESTS)
                            .filter_map(|q| {
                                Some(QuestEntry {
                                    quest: res(q.quest?)?,
                                    reset_hours: if q.reset_hours.is_finite() {
                                        q.reset_hours.max(0.0) / RESET_UNITS_PER_HOUR
                                    } else {
                                        0.0
                                    },
                                    conditions: conds(&q.conditions),
                                })
                            })
                            .collect(),
                        children: Vec::new(),
                    };
                    Some((
                        node,
                        n.event,
                        n.parent.and_then(res),
                        n.previous.and_then(res),
                    ))
                });
                let Some(Ok(Some((node, event, parent, previous)))) = read else {
                    continue;
                };
                if node.kind == StoryNodeKind::Event {
                    if let Some(e) = event {
                        // A mod that adds a second root for an event: the
                        // first (lowest id) is the one used.
                        events.entry(e).or_insert(id);
                    }
                } else if let Some(p) = parent {
                    kids.entry(p).or_default().push((id, previous));
                }
                nodes.insert(id, node);
            }
        }
        for (parent, list) in kids {
            if let Some(n) = nodes.get_mut(&parent) {
                n.children = order_children(list);
            }
        }
        StoryTree { nodes, events }
    }
}

/// What the story manager remembers.
#[derive(Default)]
pub(crate) struct Story {
    tree: Option<Arc<StoryTree>>,
    /// The event being processed.
    pub current: Option<StoryEvent>,
    /// The event each running quest was started with.
    pub events: BTreeMap<GlobalFormId, StoryEvent>,
    /// The game hour each quest was started from a node at.
    pub started: BTreeMap<GlobalFormId, f64>,
    /// The quests each node ran in its round (do all before repeating).
    pub rounds: BTreeMap<GlobalFormId, BTreeSet<GlobalFormId>>,
    /// Seconds until the next conversation is looked for; None before
    /// the first look.
    pub social_timer: Option<f32>,
    social: Option<Social>,
    /// Killed by `KillSilent` and not yet told: they send no `KILL`.
    pub silent: BTreeSet<GlobalFormId>,
}

impl Story {
    /// What a load starts over from: the session's timer.
    pub fn clear_session(&mut self) {
        self.current = None;
        self.social_timer = None;
        self.silent.clear();
    }
}

/// The settings that make conversations (`GMST`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Social {
    /// `fAISocialRadiusToTriggerConversation`: how near the player.
    pub radius: f32,
    /// `iAISocialDistanceToTriggerEvent`: how near each other.
    pub distance: f32,
    /// `fAISocialTimerForConversationsMin` and `...Max`: seconds.
    pub timer: (f32, f32),
    /// `fAISocialchanceForConversation`: percent per look.
    pub chance: f32,
}

impl Default for Social {
    fn default() -> Self {
        Social {
            radius: 500.0,
            distance: 200.0,
            timer: (10.0, 30.0),
            chance: 10.0,
        }
    }
}

impl Social {
    const NAMES: [&'static str; 5] = [
        "fAISocialRadiusToTriggerConversation",
        "iAISocialDistanceToTriggerEvent",
        "fAISocialTimerForConversationsMin",
        "fAISocialTimerForConversationsMax",
        "fAISocialchanceForConversation",
    ];

    fn from_world(world: &sky_world::World<'_>) -> Social {
        let raw = sky_world::settings::raw_settings(world, &Self::NAMES);
        let d = Social::default();
        let float = |i: usize, default: f32| match raw[i].map(f32::from_le_bytes) {
            Some(x) if x.is_finite() && x > 0.0 => x,
            _ => default,
        };
        let int = |i: usize, default: f32| match raw[i].map(i32::from_le_bytes) {
            Some(x) if x > 0 => x as f32,
            _ => default,
        };
        let (lo, hi) = (float(2, d.timer.0), float(3, d.timer.1));
        Social {
            radius: float(0, d.radius),
            distance: int(1, d.distance),
            timer: (lo.min(hi), lo.max(hi)),
            chance: float(4, d.chance).min(100.0),
        }
    }
}

impl State {
    fn story_tree(&mut self) -> Arc<StoryTree> {
        if let Some(t) = &self.story.tree {
            return t.clone();
        }
        let t = Arc::new(StoryTree::load(self));
        self.story.tree = Some(t.clone());
        t
    }

    /// Reads the nodes and settings, off the frame.
    pub(crate) fn warm_story(&mut self) {
        self.story_tree();
        self.social_settings();
        self.warm_script_values();
        // An alias may ask every placed reference: a new game has read
        // them all by now, a loaded one has not. The index reads each.
        self.ref_index();
        self.warm_actor_factions();
        // A kill's event reads the rank between the two.
        self.ensure_relationships();
    }

    pub(crate) fn social_settings(&mut self) -> Social {
        if let Some(s) = self.story.social {
            return s;
        }
        let s = Social::from_world(&self.world);
        self.story.social = Some(s);
        s
    }

    /// The event data conditions of `quest` read: the event being
    /// processed, else the one the quest was started with.
    pub(crate) fn event_data(&self, quest: GlobalFormId) -> Option<&StoryEvent> {
        self.story
            .current
            .as_ref()
            .or_else(|| self.story.events.get(&quest))
    }

    /// Whether a node wants events of `kind`.
    pub(crate) fn story_wants(&mut self, kind: [u8; 4]) -> bool {
        self.story_tree().events.contains_key(&kind)
    }

    /// Sends `event` to the story manager. Returns the quests it
    /// started (their scripts run on the next update).
    pub fn send_story_event(&mut self, event: StoryEvent) -> Vec<GlobalFormId> {
        let tree = self.story_tree();
        let Some(&root) = tree.events.get(&event.kind) else {
            return Vec::new();
        };
        let mut started = Vec::new();
        let mut budget = MAX_NODES;
        let outer = self.story.current.replace(event);
        self.story_node(&tree, root, 0, &mut budget, &mut started);
        self.story.current = outer;
        started
    }

    /// Whether `conditions` pass for the story manager: run on the player.
    fn story_passes(&mut self, conditions: &[Cond]) -> bool {
        let player = self.player;
        self.evaluate(GlobalFormId::NULL, conditions, Some(player), None)
    }

    /// Processes node `id`; true when it consumed the event.
    fn story_node(
        &mut self,
        tree: &Arc<StoryTree>,
        id: GlobalFormId,
        depth: usize,
        budget: &mut usize,
        started: &mut Vec<GlobalFormId>,
    ) -> bool {
        let Some(node) = tree.nodes.get(&id) else {
            return false;
        };
        if depth > MAX_DEPTH || *budget == 0 || started.len() >= MAX_STARTED {
            return false;
        }
        *budget -= 1;
        if !self.story_passes(&node.conditions) {
            return false;
        }
        if node.kind == StoryNodeKind::Quest {
            return self.story_quest_node(id, node, budget, started);
        }
        let mut kids = node.children.clone();
        if node.random() {
            self.shuffle(&mut kids);
        }
        kids.into_iter()
            .any(|c| self.story_node(tree, c, depth + 1, budget, started))
    }

    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next_random() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }

    /// Starts the quests of a quest node; true when the event is
    /// consumed (a quest started and the node does not share it).
    fn story_quest_node(
        &mut self,
        id: GlobalFormId,
        node: &Node,
        budget: &mut usize,
        started: &mut Vec<GlobalFormId>,
    ) -> bool {
        let running = |st: &State, q: GlobalFormId| st.quests.get(&q).is_some_and(|s| s.running);
        let mut running_now = node
            .quests
            .iter()
            .filter(|q| running(self, q.quest))
            .count();
        let limit = |n: usize| node.max_concurrent != 0 && n >= node.max_concurrent as usize;
        if limit(running_now) {
            return false;
        }
        let mut order: Vec<usize> = (0..node.quests.len()).collect();
        if node.random() {
            self.shuffle(&mut order);
        }
        let want = node.quests_to_run.max(1) as usize;
        let mut count = 0;
        // Do all before repeating: first the quests not yet run in this
        // round; when none starts, the round is over and starts again.
        let passes = if node.do_all() { 2 } else { 1 };
        for pass in 0..passes {
            let skip: BTreeSet<GlobalFormId> = if node.do_all() && pass == 0 {
                self.story.rounds.get(&id).cloned().unwrap_or_default()
            } else {
                BTreeSet::new()
            };
            if node.do_all() && pass == 1 {
                if count > 0 {
                    break;
                }
                self.story.rounds.remove(&id);
            }
            for &i in &order {
                let q = &node.quests[i];
                if count >= want
                    || limit(running_now)
                    || started.len() >= MAX_STARTED
                    || *budget == 0
                {
                    break;
                }
                if skip.contains(&q.quest) {
                    continue;
                }
                // Every attempt to start a quest counts against the
                // event's budget, as a node does.
                *budget -= 1;
                if !self.story_start(q) {
                    continue;
                }
                started.push(q.quest);
                count += 1;
                running_now += 1;
                if node.do_all() {
                    let round = self.story.rounds.entry(id).or_default();
                    round.insert(q.quest);
                    if round.len() >= node.quests.len() {
                        self.story.rounds.remove(&id);
                    }
                }
            }
        }
        count > 0 && !node.shares_event()
    }

    /// Starts one quest of a node with the event in force; false when it
    /// may not or cannot start.
    fn story_start(&mut self, q: &QuestEntry) -> bool {
        if self.quests.get(&q.quest).is_some_and(|s| s.running) {
            return false;
        }
        let now = self.now(true);
        if q.reset_hours > 0.0
            && self
                .story
                .started
                .get(&q.quest)
                .is_some_and(|&t| now < t + f64::from(q.reset_hours))
        {
            return false;
        }
        let Some(def) = self.quest_def(q.quest) else {
            return false;
        };
        // The node's conditions on the quest, then the quest's own on the
        // event.
        if !self.story_passes(&q.conditions) || !self.story_passes(&def.story_conditions) {
            return false;
        }
        let Some(event) = self.story.current.clone() else {
            return false;
        };
        if !self.start_quest_with_event(q.quest, &event) {
            return false;
        }
        self.story.started.insert(q.quest, now);
        true
    }

    /// Starts `quest` with `event` as the story manager does (without
    /// looking at its nodes): its aliases fill from the event and the
    /// quest keeps it while it runs. False when it does not start.
    pub fn start_quest_with_event(&mut self, quest: GlobalFormId, event: &StoryEvent) -> bool {
        // A quest that already runs keeps the event it started with.
        if self.quests.get(&quest).is_some_and(|s| s.running) {
            return true;
        }
        let outer = self.story.current.replace(event.clone());
        // The scenes of the quest read the event when it starts.
        self.story.events.insert(quest, event.clone());
        let ok = self.start_quest(quest, true);
        if !ok {
            self.story.events.remove(&quest);
        }
        self.story.current = outer;
        ok
    }

    // -------------------------------------------------- change of location

    /// Sends the `CLOC` event of the player's change of location: `R1` the
    /// player, `L1` where he was, `L2` where he is (see the module docs).
    pub(crate) fn story_location_change(
        &mut self,
        actor: GlobalFormId,
        from: Option<GlobalFormId>,
        to: Option<GlobalFormId>,
    ) {
        if actor != self.player {
            return;
        }
        let mut e = StoryEvent::new(EVENT_CHANGE_LOCATION);
        e.refs[0] = Some(actor);
        e.locations = [from, to];
        self.send_story_event(e);
    }

    // ------------------------------------------------------------ social

    /// The social timer runs for the actors around the player; when it is
    /// out a conversation may start (see the module docs).
    pub(crate) fn social_update(&mut self, dt: f32, nearby: &[Nearby]) {
        let s = self.social_settings();
        let timer = match self.story.social_timer {
            Some(t) => t - dt,
            None => {
                let r = self.next_random();
                crate::ambient::between(s.timer, r)
            }
        };
        if timer > 0.0 {
            self.story.social_timer = Some(timer);
            return;
        }
        let r = self.next_random();
        self.story.social_timer = Some(crate::ambient::between(s.timer, r));
        if (self.next_random() % 10_000) as f32 / 100.0 >= s.chance {
            return;
        }
        let mut free: Vec<&Nearby> = nearby
            .iter()
            .take(crate::ambient::MAX_ACTORS)
            .filter(|n| {
                n.mood == Mood::Calm
                    && n.distance.is_finite()
                    && n.distance <= s.radius
                    && n.at.iter().all(|c| c.is_finite())
                    && !self.ambient.speaking.contains(&n.actor)
                    && !self.scenes.packages.contains_key(&n.actor)
            })
            .collect();
        free.retain(|n| {
            self.is_dead(n.actor) != Some(true)
                && self.package_allows(n.actor, interrupt::RANDOM_CONVERSATIONS)
        });
        if free.len() < 2 {
            return;
        }
        let first = free[(self.next_random() % free.len() as u64) as usize];
        let dist = |a: &Nearby, b: &Nearby| {
            (0..3)
                .map(|i| (a.at[i] - b.at[i]).powi(2))
                .sum::<f32>()
                .sqrt()
        };
        let second = free
            .iter()
            .filter(|n| n.actor != first.actor)
            .map(|n| (dist(first, n), *n))
            .filter(|(d, _)| *d <= s.distance)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, second)) = second else {
            return;
        };
        let (a, b) = (first.actor, second.actor);
        let mut e = StoryEvent::new(EVENT_ACTOR_DIALOGUE);
        e.refs = [Some(a), Some(b)];
        e.locations[0] = self.current_location(a);
        self.send_story_event(e);
    }

    /// A quest stopped: its event is forgotten.
    pub(crate) fn story_quest_stopped(&mut self, quest: GlobalFormId) {
        self.story.events.remove(&quest);
    }
}

// ------------------------------------------------------------------ saves

/// What a save keeps of the story manager
/// ([`crate::RuntimeSnapshot::story`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StorySnapshot {
    /// Quest and the game hour a node started it, ascending by quest.
    pub started: Vec<(GlobalFormId, f64)>,
    /// Node and the quests it ran in its round, ascending by node.
    pub rounds: Vec<(GlobalFormId, Vec<GlobalFormId>)>,
    /// Running quest and its event, ascending by quest.
    pub events: Vec<(GlobalFormId, StoryEvent)>,
}

impl StorySnapshot {
    /// Whether a save may hold this: what a decoder refuses. Entries
    /// twice or out of order, too many of them, a start time that is not
    /// finite.
    pub fn check(&self) -> Result<(), String> {
        fn strictly<T>(v: &[(GlobalFormId, T)], what: &str) -> Result<(), String> {
            if v.len() > MAX_SAVED {
                return Err(format!("{} {what}", v.len()));
            }
            if v.windows(2).any(|w| w[0].0 >= w[1].0) {
                return Err(format!("{what} twice or out of order"));
            }
            Ok(())
        }
        strictly(&self.started, "story starts")?;
        strictly(&self.rounds, "story rounds")?;
        strictly(&self.events, "story events")?;
        if self.started.iter().any(|(_, t)| !t.is_finite()) {
            return Err("a story start time that is not a number".into());
        }
        let mut total = 0usize;
        for (_, quests) in &self.rounds {
            total += quests.len();
            if quests.windows(2).any(|w| w[0] >= w[1]) {
                return Err("a round with a quest twice".into());
            }
        }
        if total > MAX_SAVED {
            return Err(format!("{total} quests in rounds"));
        }
        Ok(())
    }
}

impl Story {
    pub(crate) fn snapshot(&self) -> StorySnapshot {
        StorySnapshot {
            started: self.started.iter().map(|(&q, &t)| (q, t)).collect(),
            rounds: self
                .rounds
                .iter()
                .map(|(&n, qs)| (n, qs.iter().copied().collect()))
                .collect(),
            events: self.events.iter().map(|(&q, e)| (q, e.clone())).collect(),
        }
    }
}

impl State {
    /// Puts back what a save keeps. The events of quests that do not run
    /// any more are dropped.
    pub(crate) fn restore_story(&mut self, snap: &StorySnapshot) {
        self.story.clear_session();
        self.story.started = snap.started.iter().take(MAX_SAVED).copied().collect();
        self.story.rounds = snap
            .rounds
            .iter()
            .take(MAX_SAVED)
            .map(|(n, qs)| (*n, qs.iter().copied().collect()))
            .collect();
        self.story.events = snap
            .events
            .iter()
            .take(MAX_SAVED)
            .filter(|(q, _)| self.quests.get(q).is_some_and(|s| s.running))
            .map(|(q, e)| (*q, e.clone()))
            .collect();
    }
}

// ---------------------------------------------------------------- runtime

impl crate::Runtime {
    /// Sends `event` to the story manager (see the module docs). Returns
    /// the quests it started; their scripts run on the next update.
    pub fn send_story_event(&mut self, event: StoryEvent) -> Vec<GlobalFormId> {
        crate::natives::lock(&self.shared).send_story_event(event)
    }

    /// Starts `quest` with `event`, as the story manager would, without
    /// looking at its nodes.
    pub fn start_quest_with_event(&mut self, quest: GlobalFormId, event: &StoryEvent) -> bool {
        crate::natives::lock(&self.shared).start_quest_with_event(quest, event)
    }

    /// Engine-side `Stop`: the quest stops, its aliases clear and its
    /// scenes end.
    pub fn stop_quest(&mut self, quest: GlobalFormId) {
        crate::natives::lock(&self.shared).stop_quest(quest);
    }

    /// The event of a running quest, when the story manager started it.
    pub fn quest_story_event(&self, quest: GlobalFormId) -> Option<StoryEvent> {
        crate::natives::lock(&self.shared)
            .story
            .events
            .get(&quest)
            .cloned()
    }

    /// The settings conversations follow (`GMST`).
    pub fn social_settings(&mut self) -> Social {
        crate::natives::lock(&self.shared).social_settings()
    }
}
