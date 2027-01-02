//! What the player does, told to the story manager ([`crate::story`]).
//!
//! Each event's data follows the CK wiki's "... Event" pages and the
//! arguments of its `OnStory...` event ("OnStoryKillActor - Quest" and
//! the like); which member (`R1`, `V1`, ...) holds which is read off the
//! aliases and conditions of the masters' quests, and where no master
//! reads one it is TODO(unverified). The values of `V1` (crime status and
//! relationship rank, acquire and remove types) are the CK wiki's.
//!
//! Nothing is gathered for an event the load order has no root node for.
//!
//! - `KILL`: at a death (`R1` victim, which may fill an alias that does not
//!   allow the dead; `R2` killer; `V1` 0 no crime, 1 not
//!   reported, 2 reported; `V2` rank before). A teammate's kill is the
//!   player's ("Kill Actor Event"). `KillSilent` sends none (`Actor.psc`).
//! - `ASSU`: the player's first blow on one who is not an enemy.
//! - `CRFT`: the player made, tempered or mixed an item at a bench
//!   (the masters' tutorial asks for the sharpened dagger). TODO(unverified):
//!   an enchantment sends none here.
//! - `LEVL`, `SKIL`: a level, a skill gained. TODO(unverified): the CK
//!   wiki has `LEVL` come as the perk menu is left.
//! - `AIPL`, `REMP`: the player takes, buys, drops, gives or stores an
//!   item. Not a script's `AddItem` or `RemoveItem`, nor what is
//!   consumed ("OnStoryRemoveFromPlayer - Quest": no event seen for a
//!   potion drunk), harvested or sold: TODO(unverified).
//! - `CAST`: a spell of the player's (no target: "OnStoryCastMagic -
//!   Quest").
//! - `ARRT` as a guard's arrest begins (TODO(unverified): that moment and
//!   the crime type, sent as none), `JAIL`, `ESJA`.
//! - `CHRR`: a relationship rank changed. `NVPE`: a word learned.
//! - `DEAD`: a body is found ([`crate::bodies`]).
//!
//! Not sent: `AHEL`, `AFAV`, `ADCR`,
//! `BRIB`, `FLAT`, `INTM`, `LOCK` (no master has a quest under the last
//! six).

use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;

use crate::Runtime;
use crate::natives::lock;
use crate::state::State;
use crate::story::StoryEvent;

pub const EVENT_KILL: [u8; 4] = *b"KILL";
pub const EVENT_DEAD: [u8; 4] = *b"DEAD";
pub const EVENT_ASSAULT: [u8; 4] = *b"ASSU";
pub const EVENT_CRAFT: [u8; 4] = *b"CRFT";
pub const EVENT_LEVEL: [u8; 4] = *b"LEVL";
pub const EVENT_SKILL: [u8; 4] = *b"SKIL";
pub const EVENT_ADD_ITEM: [u8; 4] = *b"AIPL";
pub const EVENT_REMOVE_ITEM: [u8; 4] = *b"REMP";
pub const EVENT_CAST: [u8; 4] = *b"CAST";
pub const EVENT_ARREST: [u8; 4] = *b"ARRT";
pub const EVENT_JAIL: [u8; 4] = *b"JAIL";
pub const EVENT_ESCAPE_JAIL: [u8; 4] = *b"ESJA";
pub const EVENT_RELATIONSHIP: [u8; 4] = *b"CHRR";
pub const EVENT_VOICE_POWER: [u8; 4] = *b"NVPE";

/// `aiAcquireType` ("Player Add Item").
const STEAL: i32 = 1;
const BUY: i32 = 2;
const PICKPOCKET: i32 = 3;
const PICK_UP: i32 = 4;
const CONTAINER: i32 = 5;
const DEAD_BODY: i32 = 6;
/// `aiRemoveType` ("Player Remove Item").
const DROPPED: i32 = 4;
const GIVEN: i32 = 5;
const STORED: i32 = 6;

impl State {
    /// Sends the event `kind` that `fill` completes, when a node wants it.
    pub(crate) fn tell(&mut self, kind: [u8; 4], fill: impl FnOnce(&mut State, &mut StoryEvent)) {
        if !self.story_wants(kind) {
            return;
        }
        let mut e = StoryEvent::new(kind);
        fill(self, &mut e);
        self.send_story_event(e);
    }

    /// `actor` died by `killer`.
    pub(crate) fn story_killed(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) {
        let reported = self.take_reported_murder(actor);
        self.body_fell(actor, killer);
        if self.story.silent.remove(&actor) {
            return;
        }
        self.tell(EVENT_KILL, |st, e| {
            let player = st.player;
            let killer = match killer {
                Some(k) if st.is_teammate(k) => Some(player),
                k => k,
            };
            let crime = killer == Some(player)
                && actor != player
                && st.harm_is_crime(actor)
                && !st.attacks_player_on_sight(actor);
            e.refs = [Some(actor), killer];
            e.locations[0] = st.current_location(actor);
            e.values = [
                if reported { 2 } else { i32::from(crime) },
                killer
                    .and_then(|k| st.relationship_rank(actor, k))
                    .unwrap_or(0),
            ];
        });
    }

    /// The player struck `victim` first; `crime` when hurting it is one.
    pub(crate) fn story_assault(&mut self, victim: GlobalFormId) {
        self.tell(EVENT_ASSAULT, |st, e| {
            e.refs = [Some(victim), Some(st.player)];
            e.locations[0] = st.current_location(victim);
            e.values[0] = i32::from(st.harm_is_crime(victim));
        });
    }

    /// The player made `item` at `bench`.
    pub(crate) fn story_crafted(&mut self, bench: GlobalFormId, item: GlobalFormId) {
        self.tell(EVENT_CRAFT, |st, e| {
            e.refs[0] = Some(bench);
            e.locations[0] = st.current_location(bench);
            e.form = Some(item);
        });
    }

    /// An event about an item of the player's: `refs` as the event has
    /// them, `how` its acquire or remove type.
    fn story_item(
        &mut self,
        kind: [u8; 4],
        refs: [Option<GlobalFormId>; 2],
        form: GlobalFormId,
        how: i32,
    ) {
        self.tell(kind, |st, e| {
            e.refs = refs;
            e.locations[0] = st.current_location(st.player);
            e.form = Some(form);
            e.values[0] = how;
        });
    }

    /// Items went from `from` to `to`, by the player's hand: nothing when
    /// neither is the player.
    pub(crate) fn story_moved(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        stolen: bool,
    ) {
        let player = self.player;
        if from == to || (from != player && to != player) {
            return;
        }
        let other = if to == player { from } else { to };
        let actor = self.is_actor(other).then_some(other);
        let dead = actor.is_some_and(|a| self.is_dead(a) == Some(true));
        if to == player {
            let how = match (actor, dead, stolen) {
                (Some(_), true, _) => DEAD_BODY,
                (Some(_), false, true) => PICKPOCKET,
                (_, _, true) => STEAL,
                _ => CONTAINER,
            };
            self.story_item(EVENT_ADD_ITEM, [actor, Some(from)], form, how);
        } else {
            let how = if actor.is_some() { GIVEN } else { STORED };
            self.story_item(EVENT_REMOVE_ITEM, [Some(player), None], form, how);
        }
    }

    /// The player bought `form` out of `chest`.
    pub(crate) fn story_bought(
        &mut self,
        vendor: GlobalFormId,
        chest: GlobalFormId,
        form: GlobalFormId,
    ) {
        self.story_item(EVENT_ADD_ITEM, [Some(vendor), Some(chest)], form, BUY);
    }

    pub(crate) fn story_picked_up(&mut self, form: GlobalFormId, stolen: bool) {
        let how = if stolen { STEAL } else { PICK_UP };
        self.story_item(EVENT_ADD_ITEM, [None, None], form, how);
    }

    pub(crate) fn story_dropped(&mut self, item: GlobalFormId, form: GlobalFormId) {
        let player = self.player;
        self.story_item(EVENT_REMOVE_ITEM, [Some(player), Some(item)], form, DROPPED);
    }

    pub(crate) fn story_cast(&mut self, caster: GlobalFormId, spell: GlobalFormId) {
        if caster != self.player {
            return;
        }
        self.tell(EVENT_CAST, |st, e| {
            e.refs[0] = Some(caster);
            e.locations[0] = st.current_location(caster);
            e.form = Some(spell);
        });
    }

    pub(crate) fn story_arrest(&mut self, guard: GlobalFormId) {
        self.tell(EVENT_ARREST, |st, e| {
            e.refs = [Some(guard), Some(st.player)];
            e.locations[0] = st.current_location(st.player);
            e.values[0] = -1;
        });
    }

    /// The player goes to `faction`'s jail, at `marker`, for `gold`.
    pub(crate) fn story_jailed(
        &mut self,
        faction: GlobalFormId,
        marker: Option<GlobalFormId>,
        gold: u32,
    ) {
        self.tell(EVENT_JAIL, |st, e| {
            e.refs[0] = st.arresting();
            e.locations[0] = marker.and_then(|m| st.current_location(m));
            e.form = Some(faction);
            e.values[0] = i32::try_from(gold).unwrap_or(i32::MAX);
        });
    }

    pub(crate) fn story_escaped(&mut self, faction: GlobalFormId) {
        self.tell(EVENT_ESCAPE_JAIL, |st, e| {
            e.locations[0] = st.current_location(st.player);
            e.form = Some(faction);
        });
    }

    pub(crate) fn story_relationship(&mut self, actors: [GlobalFormId; 2], old: i32, new: i32) {
        if old != new {
            self.tell(EVENT_RELATIONSHIP, |_, e| {
                e.refs = actors.map(Some);
                e.values = [old, new];
            });
        }
    }

    pub(crate) fn story_word(&mut self, word: GlobalFormId) {
        self.tell(EVENT_VOICE_POWER, |st, e| {
            e.refs[0] = Some(st.player);
            e.form = Some(word);
        });
    }
}

impl Runtime {
    /// The player struck `victim` first.
    pub fn story_assault(&mut self, victim: GlobalFormId) {
        lock(&self.shared).story_assault(victim);
    }

    /// The player made, tempered or mixed `item` at `bench`.
    pub fn story_crafted(&mut self, bench: GlobalFormId, item: GlobalFormId) {
        lock(&self.shared).story_crafted(bench, item);
    }

    /// The `OnStory...` event, with the event's data, to the scripts of a
    /// quest the story manager started (CK wiki "OnStory... - Quest"; the
    /// arguments as `Quest.psc` declares them). TODO(unverified): where it
    /// comes among `OnInit` and the start-up stage's fragments.
    pub(crate) fn tell_story(&mut self, q: GlobalFormId) {
        let Some(e) = lock(&self.shared).story.events.get(&q).cloned() else {
            return;
        };
        let [r1, r2] = e.refs.map(|f| self.activator_value(f));
        let [l1, l2] = e.locations.map(|f| self.activator_value(f));
        let [k1, f1] = [e.keyword, e.form].map(|f| self.activator_value(f));
        let mut values = e.values;
        // CK wiki "OnStoryScript - Quest", Notes: a negative value of a
        // script's event is received as 0.
        if e.kind == *b"SCPT" {
            values = values.map(|v| v.max(0));
        }
        let [v1, v2] = values.map(Value::Int);
        let (name, args) = match &e.kind {
            b"CLOC" => ("OnStoryChangeLocation", vec![r1, l1, l2]),
            b"SCPT" => ("OnStoryScript", vec![k1, l1, r1, r2, v1, v2]),
            b"ADIA" => ("OnStoryDialogue", vec![l1, r1, r2]),
            b"DEAD" => ("OnStoryDiscoverDeadBody", vec![r1, r2, l1]),
            b"KILL" => ("OnStoryKillActor", vec![r1, r2, l1, v1, v2]),
            b"ASSU" => ("OnStoryAssaultActor", vec![r1, r2, l1, v1]),
            b"CRFT" => ("OnStoryCraftItem", vec![r1, l1, f1]),
            b"LEVL" => ("OnStoryIncreaseLevel", vec![v1]),
            b"SKIL" => {
                let skill = crate::conditions::actor_value_name(e.values[0]);
                let skill = Value::String(skill.unwrap_or("").into());
                ("OnStoryIncreaseSkill", vec![skill])
            }
            b"AIPL" => ("OnStoryAddToPlayer", vec![r1, r2, l1, f1, v1]),
            b"REMP" => ("OnStoryRemoveFromPlayer", vec![r1, r2, l1, f1, v1]),
            b"CAST" => ("OnStoryCastMagic", vec![r1, r2, l1, f1]),
            b"ARRT" => ("OnStoryArrest", vec![r1, r2, l1, v1]),
            b"JAIL" => ("OnStoryJail", vec![r1, f1, l1, v1]),
            b"ESJA" => ("OnStoryEscapeJail", vec![l1, f1]),
            b"CHRR" => ("OnStoryRelationshipChange", vec![r1, r2, v1, v2]),
            b"NVPE" => ("OnStoryNewVoicePower", vec![r1, f1]),
            _ => return,
        };
        self.vm.send_event(crate::form_handle(q), name, args);
    }
}
