//! Quest definitions read from `QUST` (static) and quest state (mutable).

use std::collections::{BTreeMap, BTreeSet};

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::quest::{
    AliasFillType, AliasKind, LOG_COMPLETE_QUEST, LOG_FAIL_QUEST, QuestData, Qust,
    TARGET_IGNORES_LOCKS,
};
use sky_world::World;

use crate::error::Result;
use crate::scripts::{ScriptAttach, attachable, resolve};

/// How an alias is filled when its quest starts (see the crate docs). A
/// form that does not resolve is None and fails the fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasFill {
    /// `ALFR`: a specific reference.
    Forced(Option<GlobalFormId>),
    /// `ALUA`: the placed reference of a unique actor (an `NPC_`).
    UniqueActor(Option<GlobalFormId>),
    /// `ALFL`: a specific location.
    Location(Option<GlobalFormId>),
    /// `ALFA`/`ALRT`: the special reference of a ref type in the location
    /// of a location alias.
    LocationAliasRef {
        alias: i32,
        ref_type: Option<GlobalFormId>,
    },
    /// `ALFA`/`KNAM`: the location of a reference alias's reference (the
    /// nearest one with the keyword).
    RefAliasLocation {
        alias: i32,
        keyword: Option<GlobalFormId>,
    },
    /// `ALEQ`/`ALEA`: another quest's alias.
    External {
        quest: Option<GlobalFormId>,
        alias: i32,
    },
    /// `ALCO`/`ALCA`: a new reference to an object, at or in an alias.
    Create {
        object: Option<GlobalFormId>,
        at_alias: i16,
        inside: bool,
    },
    /// Find matching reference or location by the match conditions; with
    /// `near_alias`, only linked-ref children of that alias's reference.
    FindMatching { near_alias: Option<i32> },
    /// `ALFE`/`ALFD`: filled from a story manager event: the event's
    /// code and the member of its data (`R1`, `L1`, ...). `None` when the
    /// record names no member.
    FromEvent {
        event: [u8; 4],
        member: Option<[u8; 2]>,
    },
}

impl AliasFill {
    /// A short name for reports.
    pub fn name(&self) -> &'static str {
        match self {
            AliasFill::Forced(_) => "specific reference",
            AliasFill::UniqueActor(_) => "unique actor",
            AliasFill::Location(_) => "specific location",
            AliasFill::LocationAliasRef { .. } => "location alias reference",
            AliasFill::RefAliasLocation { .. } => "reference alias location",
            AliasFill::External { .. } => "external alias",
            AliasFill::Create { .. } => "created reference",
            AliasFill::FindMatching { .. } => "find matching",
            AliasFill::FromEvent { .. } => "from event",
        }
    }
}

/// The most `CNTO` entries read of one alias (the masters' most is 7).
const MAX_ALIAS_ITEMS: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct AliasDef {
    pub id: u32,
    pub kind: AliasKind,
    pub name: String,
    pub flags: u32,
    pub fill: AliasFill,
    /// `ALFI`: the alias the filling reference is also forced into.
    pub force_into: Option<i32>,
    /// `ALFC`: factions the alias's reference is in while it holds it.
    pub factions: Vec<GlobalFormId>,
    /// `ALSP`: spells its actor has while it holds it.
    pub spells: Vec<GlobalFormId>,
    /// `ALPC`: the packages the alias gives its actor, in order.
    pub packages: Vec<GlobalFormId>,
    /// `CNTO`: what the reference placed in the alias is given
    /// ([`crate::alias_items`]), item or leveled list and count.
    pub items: Vec<(GlobalFormId, i32)>,
    /// Match conditions.
    pub conditions: Vec<Cond>,
}

/// One log entry of a stage: its flags and conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct LogEntryDef {
    pub flags: u8,
    /// Whether it has a `CNAM` text for the journal.
    pub has_text: bool,
    pub conditions: Vec<Cond>,
}

impl LogEntryDef {
    pub fn completes_quest(&self) -> bool {
        self.flags & LOG_COMPLETE_QUEST != 0
    }
    pub fn fails_quest(&self) -> bool {
        self.flags & LOG_FAIL_QUEST != 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StageDef {
    pub index: u16,
    pub flags: u8,
    pub log_entries: Vec<LogEntryDef>,
}

pub(crate) fn is_shut_down(stage: &StageDef) -> bool {
    stage.flags & sky_records::quest::STAGE_SHUT_DOWN != 0
}

/// A stage fragment: `script.fragment()` runs when `stage` is set and
/// the conditions of its `log_entry` pass.
#[derive(Debug, Clone, PartialEq)]
pub struct StageFragmentDef {
    pub stage: u16,
    pub log_entry: i32,
    pub script: String,
    pub fragment: String,
}

/// A target of objective `objective`: an alias and its conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetDef {
    pub objective: u16,
    pub alias: u32,
    pub ignores_locks: bool,
    pub conditions: Vec<Cond>,
}

/// Everything the runtime needs from one `QUST`, FormIDs resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestDef {
    pub id: GlobalFormId,
    pub edid: String,
    /// Has a name (`FULL`).
    pub named: bool,
    pub data: QuestData,
    /// The quest's dialogue conditions (run on the speaker).
    pub dialogue_conditions: Vec<Cond>,
    /// What the story manager asks of the event before it starts the quest.
    pub story_conditions: Vec<Cond>,
    pub stages: Vec<StageDef>,
    pub objectives: Vec<u16>,
    /// The objectives' targets (`QSTA`), in record order.
    pub targets: Vec<TargetDef>,
    pub aliases: Vec<AliasDef>,
    pub scripts: Vec<ScriptAttach>,
    pub fragments: Vec<StageFragmentDef>,
    /// Scripts per alias id.
    pub alias_scripts: Vec<(u32, Vec<ScriptAttach>)>,
}

impl QuestDef {
    /// Reads quest `id`; `Ok(None)` when it is not a `QUST`.
    pub fn load(world: &World<'_>, id: GlobalFormId) -> Result<Option<QuestDef>> {
        let order = world.load_order();
        let out = world.with_record(id, |info, body| -> Result<Option<QuestDef>> {
            if info.signature.0 != *b"QUST" {
                return Ok(None);
            }
            let q = Qust::decode(body, info.localized)?;
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let conds = |list: &[sky_records::Condition<'_>]| {
                list.iter().map(|c| Cond::resolve(c, res)).collect()
            };
            let aliases = q
                .aliases
                .iter()
                .map(|a| AliasDef {
                    id: a.id,
                    kind: a.kind,
                    name: a.name.to_string(),
                    flags: a.flags(),
                    fill: match a.fill() {
                        AliasFillType::Specific(r) => AliasFill::Forced(res(r)),
                        AliasFillType::UniqueActor(n) => AliasFill::UniqueActor(res(n)),
                        AliasFillType::SpecificLocation(l) => AliasFill::Location(res(l)),
                        AliasFillType::LocationAliasRef { alias, ref_type } => {
                            AliasFill::LocationAliasRef {
                                alias,
                                ref_type: ref_type.and_then(res),
                            }
                        }
                        AliasFillType::RefAliasLocation { alias, keyword } => {
                            AliasFill::RefAliasLocation {
                                alias,
                                keyword: keyword.and_then(res),
                            }
                        }
                        AliasFillType::External { quest, alias } => AliasFill::External {
                            quest: res(quest),
                            alias,
                        },
                        AliasFillType::Create {
                            object,
                            at_alias,
                            inside,
                            ..
                        } => AliasFill::Create {
                            object: res(object),
                            at_alias,
                            inside,
                        },
                        AliasFillType::NearAlias { alias, .. } => AliasFill::FindMatching {
                            near_alias: Some(alias),
                        },
                        AliasFillType::FromEvent { event, data } => AliasFill::FromEvent {
                            event: event.to_le_bytes(),
                            member: data.map(|d| [(d & 0xFF) as u8, ((d >> 8) & 0xFF) as u8]),
                        },
                        AliasFillType::FindMatching => AliasFill::FindMatching { near_alias: None },
                    },
                    force_into: a.force_into,
                    factions: a.factions.iter().filter_map(|f| res(*f)).collect(),
                    packages: a.packages.iter().filter_map(|p| res(*p)).collect(),
                    spells: a.spells.iter().filter_map(|p| res(*p)).collect(),
                    items: a
                        .items
                        .iter()
                        .take(MAX_ALIAS_ITEMS)
                        .filter_map(|&(f, n)| Some((res(f)?, n)))
                        .collect(),
                    conditions: conds(&a.conditions),
                })
                .collect();
            let (scripts, fragments, alias_scripts) = match &q.vmad {
                Some(v) => {
                    let scripts = attachable(resolve(&v.scripts, order, info.plugin));
                    let (frags, alias) = match v.quest() {
                        Some(f) => (
                            f.stages
                                .iter()
                                .map(|s| StageFragmentDef {
                                    stage: s.stage,
                                    log_entry: s.log_entry,
                                    script: s.script.as_str().into_owned(),
                                    fragment: s.fragment.as_str().into_owned(),
                                })
                                .collect(),
                            f.aliases
                                .iter()
                                .filter(|a| a.object.alias >= 0)
                                .map(|a| {
                                    (
                                        a.object.alias as u32,
                                        attachable(resolve(&a.scripts, order, info.plugin)),
                                    )
                                })
                                .collect(),
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    (scripts, frags, alias)
                }
                None => (Vec::new(), Vec::new(), Vec::new()),
            };
            Ok(Some(QuestDef {
                id,
                edid: q.edid.to_string(),
                named: q.full.is_some(),
                data: q.data.unwrap_or_default(),
                dialogue_conditions: conds(&q.dialogue_conditions),
                // TODO(unverified): the story manager has no VM here, so
                // `GetVMQuestVariable` (629) is left out, as if it passed.
                story_conditions: conds(&q.story_conditions)
                    .into_iter()
                    .filter(|c| c.function != 629)
                    .collect(),
                stages: q
                    .stages
                    .iter()
                    .map(|s| StageDef {
                        index: s.index,
                        flags: s.flags,
                        log_entries: s
                            .log_entries
                            .iter()
                            .map(|e| LogEntryDef {
                                flags: e.flags,
                                has_text: e.text.is_some(),
                                conditions: conds(&e.conditions),
                            })
                            .collect(),
                    })
                    .collect(),
                objectives: q.objectives.iter().map(|o| o.index).collect(),
                targets: q
                    .objectives
                    .iter()
                    .flat_map(|o| o.targets.iter().map(move |t| (o.index, t)))
                    .filter_map(|(objective, t)| {
                        Some(TargetDef {
                            objective,
                            alias: u32::try_from(t.alias).ok()?,
                            ignores_locks: t.flags & TARGET_IGNORES_LOCKS != 0,
                            conditions: conds(&t.conditions),
                        })
                    })
                    .collect(),
                aliases,
                scripts,
                fragments,
                alias_scripts,
            }))
        });
        match out {
            Some(r) => r?,
            None => Ok(None),
        }
    }

    pub fn stage(&self, index: u16) -> Option<&StageDef> {
        self.stages.iter().find(|s| s.index == index)
    }

    /// The shut-down stage to run as the quest stops, `done` being the
    /// stages done in this run: none once one of them was (by `SetStage`
    /// or an earlier stop). TODO(unverified): that the game does not run a
    /// stage again which a script set; and which one of three quests of
    /// the masters with more than one gets, here the first flagged.
    pub fn shut_down_stage(&self, done: &BTreeSet<u16>) -> Option<u16> {
        let mut flagged = self.stages.iter().filter(|s| is_shut_down(s));
        if flagged.clone().any(|s| done.contains(&s.index)) {
            return None;
        }
        flagged.next().map(|s| s.index)
    }

    /// The start-up stage, if one is flagged.
    pub fn start_up_stage(&self) -> Option<u16> {
        self.stages
            .iter()
            .find(|s| s.flags & sky_records::quest::STAGE_START_UP != 0)
            .map(|s| s.index)
    }

    pub fn has_scripts(&self) -> bool {
        !self.scripts.is_empty() || !self.alias_scripts.is_empty()
    }
}

/// Objective flags as scripts set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectiveState {
    pub displayed: bool,
    pub completed: bool,
    pub failed: bool,
    /// Displayed at some time of this run, hidden since or not: a quest
    /// that has one was announced as started ([`crate::notices`]).
    pub shown: bool,
}

/// The mutable state of one quest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestState {
    pub running: bool,
    /// The highest stage set (0 before any), counted afresh when a quest
    /// that repeats its stages starts again.
    pub stage: i32,
    pub stages_done: BTreeSet<u16>,
    pub objectives: BTreeMap<u16, ObjectiveState>,
    pub completed: bool,
    pub failed: bool,
    /// The quest the player follows (`SetActive`); only a running quest.
    pub active: bool,
    /// The log entries shown in the journal, as `(stage, entry)`, in the
    /// order their stages were set (the latest last; [`MAX_LOG`] at most).
    pub log: Vec<(u16, u16)>,
}

/// Log entries a quest keeps.
pub const MAX_LOG: usize = 256;

impl QuestState {
    /// Records that `entry` of `stage` was shown (again: it becomes the
    /// latest).
    pub fn log_entry(&mut self, stage: u16, entry: u16) {
        self.log.retain(|&e| e != (stage, entry));
        if self.log.len() >= MAX_LOG {
            self.log.remove(0);
        }
        self.log.push((stage, entry));
    }
}

/// What is kept of a finished run of a quest that was reset since: the
/// journal goes on listing it until a later run is over.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EarlierRun {
    /// Some earlier run was completed: the stats count a quest once.
    pub counted: bool,
    pub completed: bool,
    pub failed: bool,
    pub objectives: BTreeMap<u16, ObjectiveState>,
    pub log: Vec<(u16, u16)>,
}

impl EarlierRun {
    /// What the save's decoder refuses of the runs of all quests.
    pub fn check(runs: &[(GlobalFormId, EarlierRun)]) -> Result<(), String> {
        if runs.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("an earlier run of a quest twice or out of order".into());
        }
        if runs.iter().any(|(_, r)| r.log.len() > MAX_LOG) {
            return Err("an earlier run with too long a log".into());
        }
        Ok(())
    }
}

impl From<&EarlierRun> for QuestStatus {
    fn from(run: &EarlierRun) -> Self {
        QuestStatus::from(&QuestState {
            completed: run.completed,
            failed: run.failed,
            objectives: run.objectives.clone(),
            log: run.log.clone(),
            ..Default::default()
        })
    }
}

/// A copy of a quest's state, for callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestStatus {
    pub running: bool,
    pub stage: i32,
    pub stages_done: Vec<u16>,
    pub objectives: BTreeMap<u16, ObjectiveState>,
    pub completed: bool,
    pub failed: bool,
    pub active: bool,
    pub log: Vec<(u16, u16)>,
}

impl From<&QuestState> for QuestStatus {
    fn from(s: &QuestState) -> Self {
        QuestStatus {
            running: s.running,
            stage: s.stage,
            stages_done: s.stages_done.iter().copied().collect(),
            objectives: s.objectives.clone(),
            completed: s.completed,
            failed: s.failed,
            active: s.active,
            log: s.log.clone(),
        }
    }
}
