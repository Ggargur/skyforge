//! Actor state: faction membership and reactions, spells, perks, level and
//! relationships. Starting values come from the `NPC_` base (`SNAM`,
//! `SPLO`, `ACBS`), `FACT` (`XNAM`) and `RELA`; scripts change them at
//! runtime.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::actors::ActorBase;
use sky_records::actors::RACE_CANT_OPEN_DOORS;

/// `RACE` `DATA` flag "No Rotating to Head-Track" (xEdit's TES5
/// definitions, bit 12; no race of the five masters carries it).
const RACE_NO_HEAD_TRACK_TURN: u32 = 0x1000;
/// `ManakinRace` (`Skyrim.esm`): the mannequins carry `ActorTypeNPC`, and
/// their script turns their AI off, which is not run here.
const RACE_MANNEQUIN: u32 = 0x0010_760A;
use sky_records::quest::{ALIAS_ESSENTIAL, ALIAS_PROTECTED, AliasKind};
use sky_records::social::{REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL};
use sky_records::{Fact, Npc, Race, RecordView, Rela};

use crate::state::State;

/// `ACBS` flag: the level field is a multiplier of the player's level,
/// times 1000.
const ACBS_PC_LEVEL_MULT: u32 = 0x80;
/// `ACBS` flag: ghost.
const ACBS_IS_GHOST: u32 = 0x2000_0000;
/// `ACBS` flag: nothing harms the actor (UESP "Mod File Format/NPC_",
/// read from a web search's excerpt).
const ACBS_INVULNERABLE: u32 = 0x8000_0000;
/// `ACBS` flag: the actor does not bleed (no blood where it is struck).
const ACBS_DOESNT_BLEED: u32 = 0x0001_0000;
/// `ACBS` flag: the actor is essential (it does not die, it bleeds out).
const ACBS_ESSENTIAL: u32 = 0x2;
/// `ACBS` flag: protected (only the player can kill it).
const ACBS_PROTECTED: u32 = 0x800;
/// `ACBS` flag "Doesn't affect stealth meter": the meter does not react
/// when the actor detects the player (CK wiki "Actor"; UESP "Mod File
/// Format/NPC"; the bit is xEdit's too).
const ACBS_OFF_STEALTH_METER: u32 = 0x40;
/// `ACBS` flag: unique.
const ACBS_UNIQUE: u32 = 0x20;
/// `ACBS` flag: the actor respawns when its cell resets (CK "Actor
/// Data", UESP "Mod File Format/NPC_").
const ACBS_RESPAWN: u32 = 0x8;
/// `ACBS` flag: female.
const ACBS_FEMALE: u32 = 0x1;
/// `RACE` `DATA` flag: child (xEdit).
const RACE_CHILD: u32 = 0x4;
/// "Not Pushable" and "No Knockdowns" (CK wiki "Race"; the bits are
/// xEdit's).
const RACE_NOT_PUSHABLE: u32 = 0x400;
const RACE_NO_KNOCKDOWNS: u32 = 0x40_0000;
/// `RACE` `DATA` flags "Allow PC Dialogue" and "Allow Pickpocket"
/// (xEdit's TES5 definitions).
const RACE_ALLOW_PC_DIALOGUE: u32 = 0x0020_0000;
const RACE_ALLOW_PICKPOCKET: u32 = 0x0080_0000;

/// What the player may do with a living actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approach {
    Talk,
    Pickpocket,
}
/// Spells and perks an actor can gain at runtime, and form list entries,
/// at most; further additions are ignored.
pub const MAX_ENTRIES: usize = 65_536;

/// What an `NPC_` base gives its actors.
#[derive(Debug, Default)]
pub(crate) struct NpcInfo {
    factions: Vec<(GlobalFormId, i8)>,
    spells: Vec<GlobalFormId>,
    acbs: Option<ActorBase>,
    /// `RNAM`.
    race: Option<GlobalFormId>,
}

/// One actor's mutable state, created from its base on first use.
#[derive(Debug, Default)]
pub(crate) struct ActorState {
    /// Faction to rank. A negative rank means "not in the faction".
    pub factions: BTreeMap<GlobalFormId, i8>,
    pub spells: BTreeSet<GlobalFormId>,
    /// Its base's perks, then those added, in order (`perks.rs`).
    pub perks: Vec<GlobalFormId>,
    /// The perks its records give (`State::base_perks`), kept so that a
    /// save, which holds only the changes against them, need not read the
    /// records again.
    pub base_perks: Arc<[GlobalFormId]>,
}

/// Who an actor is by its traits, and the level its reference had when
/// they were read (another level may pick another entry of a list).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Traits {
    level: u16,
    race: Option<GlobalFormId>,
    female: bool,
}

#[derive(Default)]
pub(crate) struct ActorData {
    pub(crate) npcs: HashMap<GlobalFormId, Option<Arc<NpcInfo>>>,
    pub(crate) states: HashMap<GlobalFormId, ActorState>,
    /// What was read of actors whose level nothing has decided, with the
    /// level it was read at: a cache, never saved (see
    /// [`State::peek_state`] and [`State::peek_values`]).
    pub(crate) looked_states: HashMap<GlobalFormId, (u16, ActorState)>,
    pub(crate) looked_values: HashMap<GlobalFormId, (u16, crate::actor_values::ActorValues)>,
    /// Faction to (other faction to reaction): `XNAM` rows, then runtime
    /// changes.
    pub(crate) reactions: HashMap<GlobalFormId, HashMap<GlobalFormId, u32>>,
    /// `RELA` ranks by (parent, child), built on first use.
    pub(crate) relationships: Option<HashMap<(GlobalFormId, GlobalFormId), u8>>,
    /// The traits each actor was last read with ([`State::actor_traits`]).
    pub(crate) traits: HashMap<GlobalFormId, Traits>,
    /// `RACE` `DATA` flags by race.
    pub(crate) race_flags: HashMap<GlobalFormId, Option<u32>>,
    /// Bases whose essential flag scripts set (`ActorBase.SetEssential`).
    pub(crate) essential: HashMap<GlobalFormId, bool>,
    /// Bases whose protected flag scripts set (`ActorBase.SetProtected`,
    /// or `SetEssential(true)`, which clears it).
    pub(crate) protected: HashMap<GlobalFormId, bool>,
    /// References `Actor.SetGhost` changed: what it said last.
    pub(crate) ghosts: HashMap<GlobalFormId, bool>,
    /// Bases `ActorBase.SetInvulnerable` changed.
    pub(crate) invulnerable: HashMap<GlobalFormId, bool>,
    /// References `Actor.AllowPCDialogue` changed.
    pub(crate) pc_dialogue: HashMap<GlobalFormId, bool>,
    /// References `Actor.SetNotShowOnStealthMeter` last set true.
    pub(crate) off_stealth_meter: BTreeSet<GlobalFormId>,
    /// Locations `Location.SetCleared` changed.
    pub(crate) cleared: HashMap<GlobalFormId, bool>,
    /// References `Actor.SetAllowFlying` changed.
    pub(crate) flying: HashMap<GlobalFormId, bool>,
    /// The reference each base was last asked of
    /// (`Actor.GetLeveledActorBase`): whose race and sex the base answers
    /// with. Not saved: the scripts ask again each time.
    pub(crate) leveled_asked: HashMap<GlobalFormId, GlobalFormId>,
    /// The misc stats (`Game.QueryStat`), by lowercase name (see
    /// `stats.rs`).
    pub(crate) stats: std::collections::BTreeMap<String, i32>,
    /// The actor type keywords the kill stats count, read on the first
    /// kill (see `stats.rs`).
    pub(crate) kill_keywords: Option<Vec<(GlobalFormId, &'static str)>>,
    /// The package each actor runs, as the AI last reported it.
    pub packages: HashMap<GlobalFormId, GlobalFormId>,
    /// Actors scripts asked to re-evaluate their package
    /// (`EvaluatePackage`), oldest first, without repeats.
    pub evaluate: Vec<GlobalFormId>,
    /// Actor values by actor (the player included), made on first use
    /// (`actor_values.rs`).
    pub values: HashMap<GlobalFormId, crate::actor_values::ActorValues>,
    /// Who fights whom, and the scripts' combat requests.
    pub combat: crate::actor_values::CombatData,
    /// Game settings the actor values follow, read by `Runtime::new`.
    pub settings: crate::actor_values::AvSettings,
    /// The player's recent blows on its friends ([`crate::regard`]).
    pub(crate) friend_hits: crate::regard::FriendHits,
}

impl State {
    /// The base `NPC_` of an actor reference; None for anything that is
    /// not a placed actor (the player included as an actor).
    pub fn actor_base(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        let r = self.reference(id)?;
        if r.signature != *b"ACHR" {
            return None;
        }
        r.base
    }

    /// The base `NPC_` of an actor, the player included.
    /// The `AIDT` that counts for `actor`: its base's, or its template's
    /// ("use AI data").
    pub(crate) fn ai_data(&mut self, actor: GlobalFormId) -> Option<sky_records::actors::AiData> {
        use sky_records::actors::template_flags::AI_DATA;
        let base = self.npc_base(actor)?;
        let world = self.world.clone();
        sky_world::actors::template_source(&*world, base, AI_DATA, actor.0)
            .ok()?
            .1
            .ai
    }

    pub(crate) fn npc_base(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        if id == self.player {
            Some(self.player_base)
        } else {
            self.actor_base(id)
        }
    }

    fn npc_info(&mut self, base: GlobalFormId) -> Arc<NpcInfo> {
        if let Some(Some(n)) = self.actors.npcs.get(&base) {
            return n.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let loaded = world.with_record(base, |info, body| {
            if info.signature.0 != *b"NPC_" {
                return Ok(NpcInfo::default());
            }
            let npc = Npc::decode(body, info.localized)?;
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let spells = Subrecords::new(body.data())
                .filter_map(Result::ok)
                .filter(|s| s.signature.0 == *b"SPLO")
                .filter_map(|s| {
                    <[u8; 4]>::try_from(s.data)
                        .ok()
                        .and_then(|b| res(sky_records::FormRef(u32::from_le_bytes(b))))
                })
                .collect();
            Ok::<_, sky_records::DecodeError>(NpcInfo {
                factions: npc
                    .factions
                    .iter()
                    .filter_map(|m| res(m.faction).map(|f| (f, m.rank)))
                    .collect(),
                spells,
                acbs: npc.base,
                race: npc.race.and_then(res),
            })
        });
        let info = match loaded {
            Some(Ok(Ok(n))) => n,
            Some(Ok(Err(e))) => {
                self.data_errors.push(format!("{base:?}: {e}"));
                NpcInfo::default()
            }
            Some(Err(e)) => {
                self.data_errors.push(format!("{base:?}: {e}"));
                NpcInfo::default()
            }
            None => NpcInfo::default(),
        };
        let info = Arc::new(info);
        self.actors.npcs.insert(base, Some(info.clone()));
        info
    }

    /// Whether `id` is a placed actor whose level nothing has decided:
    /// reading it keeps nothing (see [`sky_world::leveling`]).
    pub(crate) fn is_undecided(&mut self, id: GlobalFormId) -> bool {
        id != self.player && self.is_actor(id) && self.world.leveling().kept(id).is_none()
    }

    /// Decides the level of actor `id`, when something about it is about
    /// to be changed and so stored: its reference keeps the level it is
    /// looked at with. No zone is fixed.
    pub(crate) fn decide_level(&mut self, id: GlobalFormId) {
        if self.is_undecided(id) {
            self.world.keep_level(id);
        }
    }

    /// The state of actor `id` to read; None when it is not an actor. For
    /// an undecided actor nothing is stored or decided.
    pub(crate) fn peek_state(&mut self, id: GlobalFormId) -> Option<&ActorState> {
        if self.actors.states.contains_key(&id) {
            return self.actors.states.get(&id);
        }
        if !self.is_undecided(id) {
            return self.actor_state(id).map(|a| &*a);
        }
        let level = self.world.look_level(id);
        if self
            .actors
            .looked_states
            .get(&id)
            .is_none_or(|l| l.0 != level)
        {
            let state = self.new_actor_state(id)?;
            self.actors.looked_states.insert(id, (level, state));
        }
        self.actors.looked_states.get(&id).map(|l| &l.1)
    }

    /// The state of actor `id` to change (its level is decided); None
    /// when it is not an actor.
    pub(crate) fn actor_state(&mut self, id: GlobalFormId) -> Option<&mut ActorState> {
        self.decide_level(id);
        if !self.actors.states.contains_key(&id) {
            // What a look read at the level now kept is what it has.
            let level = self.world.leveling().kept(id);
            let state = match self.actors.looked_states.remove(&id) {
                Some((at, state)) if Some(at) == level => state,
                _ => self.new_actor_state(id)?,
            };
            self.actors.states.insert(id, state);
        }
        self.actors.states.get_mut(&id)
    }

    /// The state of actor `id` as its records give it.
    fn new_actor_state(&mut self, id: GlobalFormId) -> Option<ActorState> {
        let base = if id == self.player {
            self.player_base
        } else {
            self.actor_base(id)?
        };
        let npc = self.npc_info(base);
        // Factions through the "Use Factions" template chain (leveled
        // lists picked as for the actor's appearance).
        let world = self.world.clone();
        // Spells likewise ("Use Spell List"), with the race's.
        // Perks likewise: the Creation Kit lists them with the spells.
        // Leveled spell lists are picked at the actor's level, with
        // what scripts added to them (`LeveledSpell.AddForm`).
        let leveled = &self.forms.leveled;
        let added = |list: GlobalFormId| -> Vec<(u16, GlobalFormId)> {
            leveled.get(&list).map_or_else(Vec::new, |v| {
                v.iter()
                    .map(|a| (a.level.clamp(0, i32::from(u16::MAX)) as u16, a.form))
                    .collect()
            })
        };
        let (factions, spells, perks) =
            match sky_world::actor_stats::base_stats_with(&*world, base, id.0, 1, &added) {
                Ok(s) => (s.factions, s.spells, s.perks),
                Err(_) => (npc.factions.clone(), npc.spells.clone(), Vec::new()),
            };
        let mut seen = HashSet::new();
        let perks: Vec<GlobalFormId> = perks.into_iter().filter(|p| seen.insert(*p)).collect();
        Some(ActorState {
            factions: factions.into_iter().collect(),
            spells: spells.into_iter().collect(),
            base_perks: perks.as_slice().into(),
            perks,
        })
    }

    /// The perks actor `id` has from its records (`PRKR`, through the
    /// "Use Spell List" template flag), once each, in order. Saves hold
    /// only the changes against these.
    pub(crate) fn base_perks(&mut self, id: GlobalFormId) -> Vec<GlobalFormId> {
        let base = if id == self.player {
            self.player_base
        } else {
            match self.actor_base(id) {
                Some(b) => b,
                None => return Vec::new(),
            }
        };
        let world = self.world.clone();
        let mut seen = HashSet::new();
        sky_world::actor_stats::base_stats(&*world, base, id.0, 1)
            .map(|s| s.perks)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| seen.insert(*p))
            .collect()
    }

    /// Whether `id` is a placed actor.
    pub fn is_actor(&mut self, id: GlobalFormId) -> bool {
        self.actor_base(id).is_some()
    }

    fn is_faction(&mut self, id: GlobalFormId) -> bool {
        self.form_type(id) == "Faction"
    }

    // --------------------------------------------------------- factions

    /// The factions `actor` (the player or a placed actor) is a member
    /// of, with ranks.
    pub fn actor_factions(&mut self, actor: GlobalFormId) -> Vec<(GlobalFormId, i8)> {
        self.peek_state(actor)
            .map(|a| {
                a.factions
                    .iter()
                    .filter(|(_, r)| **r >= 0)
                    .map(|(f, r)| (*f, *r))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The factions the running quests' aliases holding `actor` give it
    /// (`ALFC`).
    fn alias_factions(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = Vec::new();
        for slot in self.aliases_holding(actor) {
            let (quest, id) = (self.aliases[slot].quest, self.aliases[slot].id);
            if !self.quests.get(&quest).is_some_and(|q| q.running) {
                continue;
            }
            if let Some(d) = self.quest_def(quest)
                && let Some(a) = d.aliases.iter().find(|a| a.id == id)
            {
                out.extend_from_slice(&a.factions);
            }
        }
        out
    }

    /// How `a` regards `b` by their factions, those of their quest aliases
    /// included. A quest's truce comes first ([`State::truce`]). Else
    /// enemy when a faction of `a` holds a faction of `b` as an enemy,
    /// else ally or friend when one holds it so, else neutral; also friend
    /// when they share a faction that is not its own enemy
    /// (`C00JorrvaskrFightingFaction` is). Relationships come before this
    /// ([`State::regard`]).
    /// TODO(unverified): how the original weighs mixed reactions.
    pub fn actor_reaction(&mut self, a: GlobalFormId, b: GlobalFormId) -> u32 {
        if let Some(r) = self.truce(a, b) {
            return r;
        }
        let mut fa: Vec<GlobalFormId> = self.actor_factions(a).iter().map(|f| f.0).collect();
        let mut fb: Vec<GlobalFormId> = self.actor_factions(b).iter().map(|f| f.0).collect();
        fa.extend(self.alias_factions(a));
        fb.extend(self.alias_factions(b));
        let mut best = REACTION_NEUTRAL;
        for &x in &fa {
            for &y in &fb {
                let mut r = self.faction_reaction(x, y).unwrap_or(REACTION_NEUTRAL);
                if x == y && r == REACTION_NEUTRAL {
                    r = REACTION_FRIEND;
                }
                if r == REACTION_ENEMY {
                    return REACTION_ENEMY;
                }
                if r != REACTION_NEUTRAL {
                    best = r;
                }
            }
        }
        best
    }

    /// The truce quest aliases make between `a` and `b`, if any: factions
    /// aliases gave both that hold each other as ally or friend, or one an
    /// alias gave one of them that the other holds too and that is its own
    /// ally or friend (`MQ101TemporaryFriendsFaction` over the civil war's
    /// sides, which the opening's archers hold from their base records).
    /// TODO(unverified): read off the data's intent.
    pub(crate) fn truce(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<u32> {
        let (given_a, given_b) = (self.alias_factions(a), self.alias_factions(b));
        if given_a.is_empty() && given_b.is_empty() {
            return None;
        }
        for &x in &given_a {
            for &y in &given_b {
                if let Some(r @ (REACTION_ALLY | REACTION_FRIEND)) = self.faction_reaction(x, y) {
                    return Some(r);
                }
            }
        }
        // The same truce, one of the two in it on its own.
        for (given, other) in [(&given_a, b), (&given_b, a)] {
            let theirs: Vec<GlobalFormId> =
                self.actor_factions(other).iter().map(|f| f.0).collect();
            for &x in given.iter().filter(|x| theirs.contains(x)) {
                if let Some(r @ (REACTION_ALLY | REACTION_FRIEND)) = self.faction_reaction(x, x) {
                    return Some(r);
                }
            }
        }
        None
    }

    /// The actor's rank in `faction`; -1 when it is not a member. An
    /// actor held by a quest alias is also in the alias's factions
    /// (`ALFC`), at rank 0, while the quest runs.
    pub fn faction_rank(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> Option<i32> {
        let a = self.peek_state(actor)?;
        match a.factions.get(&faction) {
            Some(&r) if r >= 0 => return Some(i32::from(r)),
            _ => {}
        }
        if self.alias_factions(actor).contains(&faction) {
            return Some(0);
        }
        Some(-1)
    }

    /// `AddToFaction`: joins at rank 0; a member keeps its rank. False when
    /// `faction` is not a faction.
    pub fn add_to_faction(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> bool {
        if !self.is_faction(faction) {
            return false;
        }
        let Some(a) = self.actor_state(actor) else {
            return false;
        };
        let r = a.factions.entry(faction).or_insert(0);
        if *r < 0 {
            *r = 0;
        }
        true
    }

    /// `SetFactionRank`: sets the rank, joining the faction if needed. The
    /// rank saturates to a signed byte, as stored in `SNAM`.
    pub fn set_faction_rank(
        &mut self,
        actor: GlobalFormId,
        faction: GlobalFormId,
        rank: i32,
    ) -> bool {
        if !self.is_faction(faction) {
            return false;
        }
        let Some(a) = self.actor_state(actor) else {
            return false;
        };
        a.factions.insert(
            faction,
            rank.clamp(i32::from(i8::MIN), i32::from(i8::MAX)) as i8,
        );
        true
    }

    /// `RemoveFromFaction`: a member's rank becomes -1 ("not in the
    /// faction"); an actor that was never a member is unchanged. False
    /// when `faction` is not a faction.
    pub fn remove_from_faction(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> bool {
        if !self.is_faction(faction) {
            return false;
        }
        let Some(a) = self.actor_state(actor) else {
            return false;
        };
        if let Some(r) = a.factions.get_mut(&faction) {
            *r = -1;
        }
        true
    }

    fn reaction_row(&mut self, faction: GlobalFormId) -> Option<&mut HashMap<GlobalFormId, u32>> {
        if !self.actors.reactions.contains_key(&faction) {
            let world = self.world.clone();
            let order = world.load_order();
            let row = world
                .with_record(faction, |info, body| {
                    (info.signature.0 == *b"FACT")
                        .then(|| Fact::decode(body, info.localized).ok())
                        .flatten()
                        .map(|f| {
                            f.relations
                                .iter()
                                .filter_map(|r| {
                                    r.faction
                                        .resolve(order, info.plugin)
                                        .ok()
                                        .map(|g| (g, r.reaction))
                                })
                                .collect::<HashMap<_, _>>()
                        })
                })
                .and_then(Result::ok)
                .flatten()?;
            self.actors.reactions.insert(faction, row);
        }
        self.actors.reactions.get_mut(&faction)
    }

    /// How `faction` regards `other`: 0 neutral, 1 enemy, 2 ally, 3 friend.
    /// None when `faction` is not a faction.
    pub fn faction_reaction(&mut self, faction: GlobalFormId, other: GlobalFormId) -> Option<u32> {
        let row = self.reaction_row(faction)?;
        Some(row.get(&other).copied().unwrap_or(REACTION_NEUTRAL))
    }

    /// `SetAlly` (`ally`) and `SetEnemy`: both factions' reactions change.
    /// `soften_self` and `soften_other` make the reaction of `faction`
    /// toward `other` (and of `other` toward `faction`) friend instead of
    /// ally, or neutral instead of enemy. False when either is not a faction.
    pub fn set_reactions(
        &mut self,
        faction: GlobalFormId,
        other: GlobalFormId,
        ally: bool,
        soften_self: bool,
        soften_other: bool,
    ) -> bool {
        if !self.is_faction(faction) || !self.is_faction(other) {
            return false;
        }
        let pick = |soften: bool| match (ally, soften) {
            (true, false) => REACTION_ALLY,
            (true, true) => REACTION_FRIEND,
            (false, false) => REACTION_ENEMY,
            (false, true) => REACTION_NEUTRAL,
        };
        let (mine, theirs) = (pick(soften_self), pick(soften_other));
        if let Some(row) = self.reaction_row(faction) {
            row.insert(other, mine);
        }
        if let Some(row) = self.reaction_row(other) {
            row.insert(faction, theirs);
        }
        true
    }

    // ----------------------------------------------------- spells, perks

    /// `HasSpell`: the base's spell list, a runtime addition or an alias's.
    pub fn has_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> Option<bool> {
        let own = self.peek_state(actor)?.spells.contains(&spell);
        Some(own || self.alias_spells(actor).contains(&spell))
    }

    /// `AddSpell`: true when newly added. False for a form that is not a
    /// spell, a spell already known, or when [`MAX_ENTRIES`] are reached.
    pub fn add_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        if self.form_type(spell) != "Spell" {
            return false;
        }
        let added = match self.actor_state(actor) {
            Some(a) if a.spells.len() < MAX_ENTRIES => a.spells.insert(spell),
            _ => false,
        };
        if added {
            // An ability works from the moment it is had.
            self.apply_ability(actor, spell);
        }
        added
    }

    // ------------------------------------------------------ level, flags

    /// `GetLevel`: the player's level ([`crate::progression`]); for
    /// another actor the base's `ACBS` level, or for a base that scales
    /// with the player the multiplier times the level it was leveled at
    /// ([`State::leveled_at`], truncated), raised to the base's minimum
    /// and capped at its maximum when it has one; 1 without `ACBS`.
    pub fn actor_level(&mut self, actor: GlobalFormId) -> Option<i32> {
        if actor == self.player {
            return Some(i32::from(self.player_level()));
        }
        let base = self.actor_base(actor)?;
        let Some(a) = self.npc_info(base).acbs else {
            return Some(1);
        };
        if a.flags & ACBS_PC_LEVEL_MULT == 0 {
            return Some(i32::from(a.level));
        }
        let at = i64::from(self.leveled_at(actor));
        let scaled = (at * i64::from(a.level) / 1000) as i32;
        let mut level = scaled.max(i32::from(a.calc_min_level));
        if a.calc_max_level > 0 {
            level = level.min(i32::from(a.calc_max_level));
        }
        Some(level.max(1))
    }

    /// The level `actor` is leveled at: the player's own, another's kept
    /// one, else its encounter zone's or the player's, which reading it
    /// does not keep (see [`sky_world::leveling`]).
    pub fn leveled_at(&mut self, actor: GlobalFormId) -> u16 {
        if actor == self.player {
            self.player_level()
        } else {
            self.world.look_level(actor)
        }
    }

    /// Whether an actor is a ghost: as `SetGhost` last said of the
    /// reference, else its base's `ACBS` flag. Blows and arrows go
    /// through a ghost and nobody else's harmful magic lands on it
    /// (the Creation Kit wiki's "Is Ghost": no damage, weapons pass
    /// through without hit effects or hit events; read from a web
    /// search's excerpt).
    pub fn is_ghost(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.actor_base(actor)?;
        Some(match self.actors.ghosts.get(&actor) {
            Some(&set) => set,
            None => {
                let base = self.actor_base(actor)?;
                self.base_flag(base, ACBS_IS_GHOST)
            }
        })
    }

    /// Whether an `NPC_` base is invulnerable: as scripts last set it,
    /// else its `ACBS` flag.
    pub fn base_invulnerable(&mut self, base: GlobalFormId) -> bool {
        match self.actors.invulnerable.get(&base) {
            Some(&set) => set,
            None => self.base_flag(base, ACBS_INVULNERABLE),
        }
    }

    /// Whether an actor is invulnerable: it is struck as anyone is, but
    /// takes no damage and no harmful effect (UESP "Creation Kit
    /// Usage", read from a web search's excerpt). `Kill` still kills it
    /// (TODO(unverified); essential and protected are what hold off a
    /// death).
    pub fn is_invulnerable(&mut self, actor: GlobalFormId) -> bool {
        self.actor_base(actor)
            .is_some_and(|base| self.base_invulnerable(base))
    }

    /// Whether nothing harms `actor`: a ghost or invulnerable.
    pub(crate) fn unharmed(&mut self, actor: GlobalFormId) -> bool {
        self.is_ghost(actor).unwrap_or(false) || self.is_invulnerable(actor)
    }

    /// Whether an actor bleeds: its base lacks the `ACBS` "doesn't
    /// bleed" flag (0x10000; the vanilla ghosts have it).
    pub fn bleeds(&mut self, actor: GlobalFormId) -> bool {
        let Some(base) = self.npc_base(actor) else {
            return true;
        };
        self.npc_info(base)
            .acbs
            .is_none_or(|a| a.flags & ACBS_DOESNT_BLEED == 0)
    }

    /// The traits of an actor: those of the `NPC_` its template chain
    /// gives for "Use Traits", with a placed actor's leveled picks, as it
    /// is made ([`sky_world::actors::resolve_appearance`]). A leveled or
    /// templated base's own race is a placeholder. A chain that gives
    /// none leaves the base's own.
    fn actor_traits(&mut self, actor: GlobalFormId) -> Option<Traits> {
        if actor == self.player
            && let Some(look) = self.character.look
        {
            return Some(Traits {
                level: 0,
                race: Some(look.race),
                female: look.female,
            });
        }
        let base = self.npc_base(actor)?;
        let level = if actor == self.player {
            0
        } else {
            self.leveled_at(actor)
        };
        if let Some(t) = self.actors.traits.get(&actor)
            && t.level == level
        {
            return Some(*t);
        }
        let world = self.world.clone();
        let (race, female) = match sky_world::actors::template_source(
            &*world,
            base,
            sky_records::actors::template_flags::TRAITS,
            actor.0,
        ) {
            Ok((_, npc)) => (npc.race, npc.female),
            Err(_) => {
                let own = self.npc_info(base);
                let female = own.acbs.is_some_and(|a| a.flags & ACBS_FEMALE != 0);
                (own.race, female)
            }
        };
        let traits = Traits {
            level,
            race,
            female,
        };
        self.actors.traits.insert(actor, traits);
        Some(traits)
    }

    /// The race an `NPC_` base names (`RNAM`).
    pub(crate) fn base_race(&mut self, base: GlobalFormId) -> Option<GlobalFormId> {
        self.npc_info(base).race
    }

    /// Whether an `NPC_` base is female.
    pub(crate) fn base_female(&mut self, base: GlobalFormId) -> bool {
        self.npc_info(base)
            .acbs
            .is_some_and(|a| a.flags & ACBS_FEMALE != 0)
    }

    /// The race of an actor (its traits' `RNAM`).
    pub fn actor_race(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.actor_traits(actor)?.race
    }

    /// The attacks (`ATKD`/`ATKE`) of an actor's race.
    pub fn race_attacks(&mut self, actor: GlobalFormId) -> Vec<sky_world::actors::RaceAttack> {
        match self
            .actor_race(actor)
            .and_then(|r| sky_world::actors::ActorRecords::form(&*self.world, r))
        {
            Some(sky_world::actors::Form::Race(r)) => r.attacks,
            _ => Vec::new(),
        }
    }

    /// Whether an actor is female (its traits' `ACBS` flag).
    pub fn actor_is_female(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.actor_traits(actor)?.female)
    }

    /// The `DATA` flags of an actor's race; `None` when none can be read.
    fn race_data_flags(&mut self, actor: GlobalFormId) -> Option<u32> {
        let race = self.actor_race(actor)?;
        if let Some(&f) = self.actors.race_flags.get(&race) {
            return f;
        }
        let flags = self
            .world
            .with_record(race, |info, body| {
                (info.signature.0 == *b"RACE")
                    .then(|| Race::decode(body, info.localized).ok())
                    .flatten()
                    .and_then(|r| r.data.map(|d| d.flags))
            })
            .and_then(Result::ok)
            .flatten();
        self.actors.race_flags.insert(race, flags);
        flags
    }

    /// Whether `actor` is one whose head turns to who is near: a person
    /// (its race has `ActorTypeNPC`), not a mannequin, and not of a race
    /// flagged "No Rotating to Head-track" (CK wiki "Race"; xEdit's TES5
    /// definitions name `DATA` bit 12 so). One whose race cannot be read
    /// is not.
    pub(crate) fn actor_turns_head(&mut self, actor: GlobalFormId) -> bool {
        let Some(race) = self.actor_race(actor) else {
            return false;
        };
        let person = GlobalFormId::new(0, crate::crafting::KW_ACTOR_TYPE_NPC);
        race != GlobalFormId::new(0, RACE_MANNEQUIN)
            && self.keywords(race).contains(&person)
            && self
                .race_data_flags(actor)
                .is_some_and(|f| f & RACE_NO_HEAD_TRACK_TURN == 0)
    }

    /// Whether `actor` opens doors: its race lacks "Can't Open Doors". One
    /// whose race cannot be read does.
    pub(crate) fn actor_opens_doors(&mut self, actor: GlobalFormId) -> bool {
        self.race_data_flags(actor)
            .is_none_or(|f| f & RACE_CANT_OPEN_DOORS == 0)
    }

    /// Whether anything may shove `actor`: its race lacks "Not Pushable",
    /// which "prevents the player or other objects from shoving actors of
    /// this race" (CK wiki "Race"). One whose race cannot be read may be.
    pub(crate) fn actor_is_pushable(&mut self, actor: GlobalFormId) -> bool {
        self.race_data_flags(actor)
            .is_none_or(|f| f & RACE_NOT_PUSHABLE == 0)
    }

    /// Whether `actor` may be knocked down or made a ragdoll: its race
    /// lacks "No Knockdowns" (CK wiki "Race").
    pub(crate) fn actor_can_be_knocked_down(&mut self, actor: GlobalFormId) -> bool {
        self.race_data_flags(actor)
            .is_none_or(|f| f & RACE_NO_KNOCKDOWNS == 0)
    }

    /// Whether an actor's race has the child flag.
    pub fn actor_is_child(&mut self, actor: GlobalFormId) -> bool {
        self.race_data_flags(actor)
            .is_some_and(|f| f & RACE_CHILD != 0)
    }

    /// What the player may do with the living actor `actor`; the prompt
    /// and the activate key both ask this. Sneaking, its pocket is picked
    /// when its race allows that and it is not fighting the player;
    /// otherwise it is talked to when it fights no one and its race has
    /// "Allow PC Dialogue" (most creatures' have not), unless
    /// `Actor.AllowPCDialogue` said otherwise. A race that cannot
    /// be read forbids neither.
    ///
    /// TODO(unverified): that the original offers no talk to an actor in
    /// combat.
    pub fn approach(&mut self, actor: GlobalFormId) -> Option<Approach> {
        let flags = self.race_data_flags(actor).unwrap_or(u32::MAX);
        let target = self.combat_target(actor);
        let me = self.player;
        if self.is_sneaking(me) && target != Some(me) && flags & RACE_ALLOW_PICKPOCKET != 0 {
            Some(Approach::Pickpocket)
        } else if target.is_none() && self.may_talk_to_player(actor, flags) {
            Some(Approach::Talk)
        } else {
            None
        }
    }

    /// Whether the player may talk to `actor`: what `AllowPCDialogue`
    /// last said of it, else its race's flag (`race`).
    fn may_talk_to_player(&self, actor: GlobalFormId, race: u32) -> bool {
        let said = self.actors.pc_dialogue.get(&actor).copied();
        said.unwrap_or(race & RACE_ALLOW_PC_DIALOGUE != 0)
    }

    /// `IsAllowedToFly`: unless `SetAllowFlying` said no, or Dragonrend
    /// is on the actor (the vanilla `DragonrendEffectScript`, which no
    /// record of the masters attaches: "Dragonrend actor value now
    /// prevents flying"). The shout's effect on that value has no
    /// magnitude, so an effect on it counts whatever the value reads
    /// (TODO(unverified)). TODO(unverified) too: what an actor that cannot
    /// fly at all answers; here it is allowed to.
    pub fn allowed_to_fly(&mut self, actor: GlobalFormId) -> bool {
        self.actors.flying.get(&actor) != Some(&false)
            && self.av_get(actor, "dragonrend").is_none_or(|v| v <= 0.0)
            && !self.has_effect_on(actor, "dragonrend")
    }

    /// Whether a script marked the location cleared.
    pub fn location_cleared(&self, location: GlobalFormId) -> bool {
        self.actors.cleared.get(&location) == Some(&true)
    }

    /// `IsDead`: started dead or killed by a script (there is no health
    /// or combat yet).
    pub fn is_dead(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.actor_base(actor)?;
        Some(self.reference(actor).is_some_and(|r| r.dead))
    }

    /// Whether an actor is essential: its base's flag (as scripts last set
    /// it), or a reference alias holding it with the Essential flag.
    pub fn is_essential(&mut self, actor: GlobalFormId) -> Option<bool> {
        let base = self.actor_base(actor)?;
        let by_alias = self.base_or_alias_flag(actor, 0, ALIAS_ESSENTIAL)?;
        Some(self.base_essential(base) || by_alias)
    }

    /// Whether an `NPC_` base is essential: as scripts last set it, else
    /// its `ACBS` flag.
    pub fn base_essential(&mut self, base: GlobalFormId) -> bool {
        match self.actors.essential.get(&base) {
            Some(&set) => set,
            None => self.base_flag(base, ACBS_ESSENTIAL),
        }
    }

    /// Whether an `NPC_` base is protected: as scripts last set it, else
    /// its `ACBS` flag.
    pub fn base_protected(&mut self, base: GlobalFormId) -> bool {
        match self.actors.protected.get(&base) {
            Some(&set) => set,
            None => self.base_flag(base, ACBS_PROTECTED),
        }
    }

    fn base_flag(&mut self, base: GlobalFormId, flag: u32) -> bool {
        self.npc_info(base)
            .acbs
            .is_some_and(|a| a.flags & flag != 0)
    }

    /// Whether `actor` comes back from the dead when its cell resets: the
    /// `NPC_` it is (a placed leveled actor stands for the one its list
    /// gives, as it is made) has the Respawn flag, and is neither unique
    /// nor essential (by its flag, as scripts last set it, or by an
    /// alias). The flags are the base data's: an NPC that uses a
    /// template's base data has the template's (TODO(unverified): that
    /// "Use Base Data" covers the Respawn flag; the vanilla bandits
    /// only respawn read so).
    pub fn respawns(&mut self, actor: GlobalFormId) -> bool {
        let Some(base) = self.actor_base(actor) else {
            return false;
        };
        let world = self.world.clone();
        let Ok((npc, _)) = sky_world::actors::template_source(
            &*world,
            base,
            sky_records::actors::template_flags::BASE_DATA,
            actor.0,
        ) else {
            return false;
        };
        self.base_flag(npc, ACBS_RESPAWN)
            && !self.is_unique_base(npc)
            && !self.base_essential(npc)
            && !self.is_essential(actor).unwrap_or(true)
    }

    /// Whether the actor's base has the "Doesn't affect stealth meter"
    /// flag. It is base data: an NPC that uses a template's base data has
    /// the template's (TODO(unverified): that "Use Base Data" covers this
    /// flag, as taken for Respawn).
    pub fn base_off_stealth_meter(&mut self, actor: GlobalFormId) -> bool {
        let Some(base) = self.actor_base(actor) else {
            return false;
        };
        let world = self.world.clone();
        sky_world::actors::template_source(
            &*world,
            base,
            sky_records::actors::template_flags::BASE_DATA,
            actor.0,
        )
        .is_ok_and(|(npc, _)| self.base_flag(npc, ACBS_OFF_STEALTH_METER))
    }

    /// Whether an `NPC_` base has the unique flag.
    pub fn is_unique_base(&mut self, base: GlobalFormId) -> bool {
        self.npc_info(base)
            .acbs
            .is_some_and(|a| a.flags & ACBS_UNIQUE != 0)
    }

    /// Sets an `NPC_` base's essential flag for the rest of the game.
    /// Essential and protected exclude each other (the Creation Kit's
    /// choice of one): making it essential clears protected.
    pub fn set_base_essential(&mut self, base: GlobalFormId, essential: bool) {
        self.actors.essential.insert(base, essential);
        if essential {
            self.actors.protected.insert(base, false);
        }
    }

    /// Sets an `NPC_` base's protected flag for the rest of the game;
    /// making it protected clears essential.
    pub fn set_base_protected(&mut self, base: GlobalFormId, protected: bool) {
        self.actors.protected.insert(base, protected);
        if protected {
            self.actors.essential.insert(base, false);
        }
    }

    /// Whether an actor is protected (only the player can kill it): its
    /// base's flag (as scripts last set it), or a reference alias holding
    /// it with the Protected flag.
    pub fn is_protected(&mut self, actor: GlobalFormId) -> Option<bool> {
        let base = self.actor_base(actor)?;
        let by_alias = self.base_or_alias_flag(actor, 0, ALIAS_PROTECTED)?;
        Some(self.base_protected(base) || by_alias)
    }

    fn base_or_alias_flag(&mut self, actor: GlobalFormId, acbs: u32, alias: u32) -> Option<bool> {
        let base = self.actor_base(actor)?;
        let on_base = self
            .npc_info(base)
            .acbs
            .is_some_and(|a| a.flags & acbs != 0);
        let by_alias = self.aliases_holding(actor).into_iter().any(|i| {
            self.aliases[i].kind == AliasKind::Reference && self.aliases[i].flags & alias != 0
        });
        Some(on_base || by_alias)
    }

    /// `Kill`: an essential actor survives (it bleeds out), and a
    /// protected one unless the player is the killer. Returns whether the
    /// actor died now; `OnDying` and `OnDeath` follow with the killer. A
    /// dead actor leaves combat.
    pub fn kill(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        if self.is_essential(actor).unwrap_or(false) {
            return false;
        }
        if self.is_protected(actor).unwrap_or(false) && killer != Some(self.player) {
            return false;
        }
        self.die(actor, killer)
    }

    /// Kills `actor` whatever its essential and protected flags (its head
    /// is off): as [`Self::kill`] otherwise. Returns whether it died now.
    pub fn die(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        if !self.set_dead(actor, true) {
            return false;
        }
        self.soul_trap(actor);
        // The dead cast nothing and get up no more: one thrown down lies
        // there as the corpse.
        self.magic.dual_casting.remove(&actor);
        self.scene_idles.forget(actor);
        self.ragdoll.forget_actor(actor);
        if killer == Some(self.player) && actor != self.player {
            self.count_kill(actor);
        }
        if let Some(v) = self.actors.values.get_mut(&actor) {
            v.bleeding_out = false;
            v.bleedout_time = 0.0;
        }
        self.commands
            .push_back(crate::state::Command::Died { actor, killer });
        self.set_combat_target(actor, None);
        self.note_murder(actor, killer);
        self.witness_died(actor);
        // Health follows: a killed actor has none left.
        if let Some(s) = self
            .actor_values(actor)
            .and_then(|v| v.entry(crate::actor_values::HEALTH))
        {
            s.damage = -s.maximum().max(0.0);
        }
        true
    }

    /// Sets whether `actor` is dead; returns whether that changed it (the
    /// change is noted for the game, which draws it dead or alive).
    pub fn set_dead(&mut self, actor: GlobalFormId, dead: bool) -> bool {
        if self.actor_base(actor).is_none() {
            return false;
        }
        let changed = match self.reference(actor) {
            Some(r) if r.dead != dead => {
                r.dead = dead;
                true
            }
            _ => false,
        };
        if changed {
            self.note_changed(actor);
            if !dead {
                // Alive again: a soul to trap again, its head back and
                // its body whole.
                self.forget_body(actor);
                self.crafting.souls_taken.remove(&actor);
                if let Some(r) = self.reference(actor) {
                    r.beheaded = false;
                }
            }
        }
        changed
    }

    /// A killmove cut `actor`'s head off: the body is drawn beheaded in
    /// whatever cell it is shown again, and a save keeps it. The victim
    /// may still be alive (the head comes off a moment before it dies);
    /// brought back to life ([`State::set_dead`]) it has its head again.
    /// Returns whether that changed it.
    pub fn note_beheaded(&mut self, actor: GlobalFormId) -> bool {
        if self.actor_base(actor).is_none() {
            return false;
        }
        match self.reference(actor) {
            Some(r) if !r.beheaded => {
                r.beheaded = true;
                true
            }
            _ => false,
        }
    }

    /// Whether `actor`'s head was cut off (and it has not come back to
    /// life since).
    pub fn is_beheaded(&mut self, actor: GlobalFormId) -> bool {
        self.reference(actor).is_some_and(|r| r.beheaded)
    }

    // ---------------------------------------------------- relationships

    /// `GetRelationshipRank`: [`State::relationship`], 0 (acquaintance)
    /// also when nothing relates them. None when either is not an actor.
    pub fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<i32> {
        self.npc_base(a)?;
        self.npc_base(b)?;
        Some(self.relationship(a, b).unwrap_or(0))
    }

    /// The relationship of the two actors, a script's rank or a `RELA` in
    /// either direction: 4 lover, 3 ally, 2 confidant, 1 friend, 0
    /// acquaintance, -1 rival, -2 foe, -3 enemy, -4 archnemesis. None when
    /// there is none.
    pub fn relationship(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<i32> {
        let (ba, bb) = (self.npc_base(a)?, self.npc_base(b)?);
        if let Some(rank) = self.followers.rank(ba, bb) {
            return Some(rank);
        }
        self.ensure_relationships();
        let map = self.actors.relationships.as_ref()?;
        let code = map.get(&(ba, bb)).or_else(|| map.get(&(bb, ba)));
        code.map(|&c| (4 - i32::from(c)).clamp(-4, 4))
    }

    /// Reads every `RELA` once (about 100 ms over the vanilla masters);
    /// the first `GetRelationshipRank` would otherwise stall a frame.
    pub fn ensure_relationships(&mut self) {
        if self.actors.relationships.is_none() {
            let world = self.world.clone();
            let order = world.load_order();
            let mut map = HashMap::new();
            for id in world.ids_with_signature(*b"RELA") {
                let row = world.with_record(id, |info, body| {
                    let r = Rela::decode(body, info.localized).ok()?;
                    let res = |f: Option<sky_records::FormRef>| f?.resolve(order, info.plugin).ok();
                    Some((res(r.parent)?, res(r.child)?, r.rank?))
                });
                if let Some(Ok(Some((p, c, rank)))) = row {
                    map.entry((p, c)).or_insert(rank);
                }
            }
            self.actors.relationships = Some(map);
        }
    }
}
