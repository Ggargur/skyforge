//! Quest definitions read from `QUST` (static) and quest state (mutable).

use std::collections::{BTreeMap, BTreeSet};

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::quest::{AliasKind, LogEntry, QuestData, Qust};
use sky_world::World;

use crate::error::Result;
use crate::scripts::{ScriptAttach, attachable, resolve};

/// How an alias is filled when its quest starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasFill {
    /// `ALFR`: a specific reference.
    Forced(GlobalFormId),
    /// `ALUA`: the placed reference of a unique actor (an `NPC_`).
    UniqueActor(GlobalFormId),
    /// `ALFL`: a specific location.
    Location(GlobalFormId),
    /// Fill types not implemented yet (find matching reference, location
    /// alias reference, external alias, created reference, ...).
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AliasDef {
    pub id: u32,
    pub kind: AliasKind,
    pub name: String,
    pub flags: u32,
    pub fill: AliasFill,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StageDef {
    pub index: u16,
    pub flags: u8,
    pub log_entries: Vec<LogEntry<'static>>,
}

/// A stage fragment: `script.fragment()` runs when `stage` is set and
/// `log_entry` is the entry chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct StageFragmentDef {
    pub stage: u16,
    pub log_entry: i32,
    pub script: String,
    pub fragment: String,
}

/// Everything the runtime needs from one `QUST`, FormIDs resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestDef {
    pub id: GlobalFormId,
    pub edid: String,
    pub data: QuestData,
    pub stages: Vec<StageDef>,
    pub objectives: Vec<u16>,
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
            let aliases = q
                .aliases
                .iter()
                .map(|a| AliasDef {
                    id: a.id,
                    kind: a.kind,
                    name: a.name.to_string(),
                    flags: a.flags.unwrap_or(0),
                    fill: match (
                        a.forced_ref.and_then(res),
                        a.unique_actor.and_then(res),
                        a.forced_location.and_then(res),
                    ) {
                        (Some(r), _, _) => AliasFill::Forced(r),
                        (_, Some(n), _) => AliasFill::UniqueActor(n),
                        (_, _, Some(l)) => AliasFill::Location(l),
                        _ => AliasFill::Other,
                    },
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
                data: q.data.unwrap_or_default(),
                stages: q
                    .stages
                    .iter()
                    .map(|s| StageDef {
                        index: s.index,
                        flags: s.flags,
                        log_entries: s.log_entries.iter().map(owned_entry).collect(),
                    })
                    .collect(),
                objectives: q.objectives.iter().map(|o| o.index).collect(),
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

fn owned_entry(e: &LogEntry<'_>) -> LogEntry<'static> {
    LogEntry {
        flags: e.flags,
        conditions: e
            .conditions
            .iter()
            .map(|c| c.clone().into_owned())
            .collect(),
        next_quest: e.next_quest,
    }
}

/// Objective flags as scripts set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectiveState {
    pub displayed: bool,
    pub completed: bool,
    pub failed: bool,
}

/// The mutable state of one quest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestState {
    pub running: bool,
    /// The last stage set (0 before any).
    pub stage: i32,
    pub stages_done: BTreeSet<u16>,
    pub objectives: BTreeMap<u16, ObjectiveState>,
    pub completed: bool,
    pub failed: bool,
    /// The quest the player follows (`SetActive`); only a running quest.
    pub active: bool,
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
        }
    }
}
