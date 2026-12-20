//! Story manager nodes: `SMEN` (an event's root), `SMBN` (a branch) and
//! `SMQN` (a node that starts quests).
//!
//! Layout from UESP ("Skyrim Mod:Mod File Format/SMEN", `/SMBN`, `/SMQN`),
//! xEdit's TES5 definitions and what the 657 nodes of the five masters
//! hold; what the flags mean is the CK wiki's "SM Event Node" page. A node
//! is `EDID`, its parent `PNAM` and the sibling before it `SNAM` (0 for
//! the first child: the children of a node are a linked list read from
//! the last one back), the conditions (`CITC` count, `CTDA`s), the flags
//! `DNAM` and the maximum of quests running at once `XNAM`. An `SMEN` has
//! the event's code in `ENAM`. An `SMQN` goes on with the number of quests
//! to run `MNAM`, `QNAM` (their count) and a run of `NNAM` quests, each
//! optionally followed by `FNAM`, `RNAM` (the hours until it may start
//! again) and its own conditions.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::{ErrorKind, Result};
use crate::field::*;

/// `DNAM`: a random node picks its children in random order instead of
/// top to bottom ("Random/Stacked").
pub const NODE_RANDOM: u32 = 0x1;
/// `DNAM`: "Warn if no child quest started".
pub const NODE_WARN_NO_QUEST: u32 = 0x2;
/// `DNAM` of a quest node: "Do all before repeating".
pub const NODE_DO_ALL_BEFORE_REPEATING: u32 = 0x1_0000;
/// `DNAM` of a quest node: "Shares Event".
pub const NODE_SHARES_EVENT: u32 = 0x2_0000;
/// `DNAM` of a quest node: "Num quests to run" (`MNAM` quests).
pub const NODE_NUM_QUESTS: u32 = 0x4_0000;

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StoryNodeKind {
    /// `SMEN`: the root of an event's tree.
    Event,
    /// `SMBN`.
    #[default]
    Branch,
    /// `SMQN`.
    Quest,
}

/// A quest of a quest node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoryQuest<'a> {
    /// `NNAM`.
    pub quest: Option<FormRef>,
    /// `FNAM`.
    pub flags: u32,
    /// `RNAM`: the time until the quest may start again (0: no limit), as
    /// stored: the Creation Kit's hours times 24.
    pub reset_hours: f32,
    /// The quest's own conditions.
    pub conditions: Vec<Condition<'a>>,
}

/// A story manager node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoryNode<'a> {
    pub form_id: u32,
    pub kind: StoryNodeKind,
    pub edid: Cow<'a, str>,
    /// `PNAM`.
    pub parent: Option<FormRef>,
    /// `SNAM`: the sibling before this node (None: the first child).
    pub previous: Option<FormRef>,
    /// What must pass for the node to be processed.
    pub conditions: Vec<Condition<'a>>,
    /// `DNAM`.
    pub flags: u32,
    /// `XNAM`: most quests of the node that run at once (0: no limit).
    pub max_concurrent: u32,
    /// `MNAM`: quests a quest node starts in one go.
    pub num_quests: u32,
    /// `ENAM` of an event node: the event's code (`ADIA`, `CLOC`, ...).
    pub event: Option<[u8; 4]>,
    pub quests: Vec<StoryQuest<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl StoryNode<'_> {
    pub fn is_random(&self) -> bool {
        self.flags & NODE_RANDOM != 0
    }
    pub fn shares_event(&self) -> bool {
        self.flags & NODE_SHARES_EVENT != 0
    }
    pub fn do_all_before_repeating(&self) -> bool {
        self.flags & NODE_DO_ALL_BEFORE_REPEATING != 0
    }
    /// How many quests a quest node starts at most per event.
    pub fn quests_to_run(&self) -> u32 {
        if self.flags & NODE_NUM_QUESTS != 0 {
            self.num_quests
        } else {
            1
        }
    }
}

impl<'a> StoryNode<'a> {
    /// Whether `signature` is a node record.
    pub fn is_node(signature: [u8; 4]) -> bool {
        matches!(&signature, b"SMEN" | b"SMBN" | b"SMQN")
    }

    /// Decodes an `SMEN`, `SMBN` or `SMQN` (`signature` is the record's).
    pub fn decode_node(body: &'a RecordBody<'_>, signature: [u8; 4]) -> Result<StoryNode<'a>> {
        let kind = match &signature {
            b"SMEN" => StoryNodeKind::Event,
            b"SMQN" => StoryNodeKind::Quest,
            _ => StoryNodeKind::Branch,
        };
        // The conditions are the node's until the first quest, then the
        // last quest's.
        let mut in_quest = false;
        let sig: &'static [u8; 4] = match kind {
            StoryNodeKind::Event => b"SMEN",
            StoryNodeKind::Branch => b"SMBN",
            StoryNodeKind::Quest => b"SMQN",
        };
        let mut node = decode_with_kind(body, sig, kind, |v, sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"PNAM" => v.parent = nonnull(parse(d, |c| c.form())?),
                b"SNAM" => v.previous = nonnull(parse(d, |c| c.form())?),
                b"CITC" | b"QNAM" => {
                    parse(d, |c| c.u32())?;
                }
                b"CTDA" | b"CIS1" | b"CIS2" => {
                    let list = if in_quest {
                        match v.quests.last_mut() {
                            Some(q) => &mut q.conditions,
                            None => return Ok(false),
                        }
                    } else {
                        &mut v.conditions
                    };
                    return condition_field(list, sig, d);
                }
                b"DNAM" => v.flags = parse(d, |c| c.u32())?,
                b"XNAM" => v.max_concurrent = parse(d, |c| c.u32())?,
                b"MNAM" => v.num_quests = parse(d, |c| c.u32())?,
                b"ENAM" => {
                    v.event = Some(parse(d, |c| c.u32())?.to_le_bytes());
                }
                b"NNAM" => {
                    in_quest = true;
                    v.quests.push(StoryQuest {
                        quest: nonnull(parse(d, |c| c.form())?),
                        ..Default::default()
                    });
                }
                b"FNAM" | b"RNAM" => {
                    let Some(q) = v.quests.last_mut() else {
                        return Ok(false);
                    };
                    if sig == b"FNAM" {
                        q.flags = parse(d, |c| c.u32())?;
                    } else {
                        q.reset_hours = parse(d, |c| c.f32())?;
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        node.kind = kind;
        Ok(node)
    }
}

fn nonnull(f: FormRef) -> Option<FormRef> {
    (!f.is_null()).then_some(f)
}

fn decode_with_kind<'a>(
    body: &'a RecordBody<'_>,
    sig: &'static [u8; 4],
    kind: StoryNodeKind,
    mut f: impl FnMut(&mut StoryNode<'a>, &[u8; 4], &'a [u8]) -> Result<bool, ErrorKind>,
) -> Result<StoryNode<'a>> {
    let mut v = StoryNode {
        form_id: body.form_id,
        kind,
        ..Default::default()
    };
    let (all, unknown) = walk(body, sig, |s, d| f(&mut v, s, d))?;
    v.subrecords = all;
    v.unknown = unknown;
    Ok(v)
}
