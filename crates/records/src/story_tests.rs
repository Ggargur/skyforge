//! Synthetic story manager nodes laid out like the vanilla ones.

use sky_esp::Record;

use super::*;
use crate::story::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn u(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn ctda(function: u16, value: f32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d
}

#[test]
fn an_event_node_has_its_code_and_the_root_as_parent() {
    let b = body(&rec(
        b"SMEN",
        0x1604e,
        &[
            sub(b"PNAM", &u(0x5b)),
            sub(b"SNAM", &u(0)),
            sub(b"CITC", &u(0)),
            sub(b"DNAM", &u(0)),
            sub(b"XNAM", &u(0)),
            sub(b"ENAM", b"ADIA"),
        ],
    ));
    let n = StoryNode::decode_node(b, *b"SMEN").unwrap();
    assert_eq!(n.kind, StoryNodeKind::Event);
    assert_eq!(n.event, Some(*b"ADIA"));
    assert_eq!(n.parent, Some(FormRef(0x5b)));
    assert_eq!(n.previous, None, "a first child has no sibling before it");
    assert!(n.unknown.is_empty());
}

#[test]
fn a_quest_node_reads_its_flags_limits_and_quests_with_their_own_conditions() {
    let b = body(&rec(
        b"SMQN",
        0x18955,
        &[
            sub(b"EDID", b"Scenes\0"),
            sub(b"PNAM", &u(0x18958)),
            sub(b"SNAM", &u(0x7ec95)),
            sub(b"CITC", &u(1)),
            sub(b"CTDA", &ctda(359, 1.0)),
            // Random, do all before repeating, shares the event, runs two.
            sub(b"DNAM", &u(NODE_RANDOM | 0x1_0000 | 0x2_0000 | 0x4_0000)),
            sub(b"XNAM", &u(3)),
            sub(b"MNAM", &u(2)),
            sub(b"QNAM", &u(2)),
            sub(b"NNAM", &u(0x7f32)),
            sub(b"RNAM", &576.0f32.to_le_bytes()),
            sub(b"NNAM", &u(0x7ec81)),
            sub(b"FNAM", &u(2)),
            sub(b"CTDA", &ctda(56, 1.0)),
        ],
    ));
    let n = StoryNode::decode_node(b, *b"SMQN").unwrap();
    assert_eq!(n.kind, StoryNodeKind::Quest);
    assert_eq!(n.edid, "Scenes");
    assert_eq!(n.previous, Some(FormRef(0x7ec95)));
    assert!(n.is_random() && n.shares_event() && n.do_all_before_repeating());
    assert_eq!((n.max_concurrent, n.quests_to_run()), (3, 2));
    assert_eq!(n.conditions.len(), 1, "the node's, not the quest's");
    assert_eq!(n.quests.len(), 2);
    assert_eq!(n.quests[0].quest, Some(FormRef(0x7f32)));
    assert_eq!(n.quests[0].reset_hours, 576.0);
    assert_eq!(n.quests[1].flags, 2);
    assert_eq!(n.quests[1].conditions.len(), 1, "after a quest: its own");
    assert!(n.unknown.is_empty());
}

#[test]
fn without_the_num_quests_flag_a_quest_node_runs_one_quest() {
    let b = body(&rec(
        b"SMQN",
        1,
        &[
            sub(b"DNAM", &u(0)),
            sub(b"MNAM", &u(5)),
            sub(b"QNAM", &u(0)),
        ],
    ));
    let n = StoryNode::decode_node(b, *b"SMQN").unwrap();
    assert_eq!(n.quests_to_run(), 1);
    assert!(!n.is_random() && !n.shares_event());
}

#[test]
fn hostile_nodes_are_errors_or_ignored_not_panics() {
    // A short flags field.
    let b = body(&rec(b"SMBN", 1, &[sub(b"DNAM", &[1, 2])]));
    assert!(StoryNode::decode_node(b, *b"SMBN").is_err());
    // A wrong record.
    let b = body(&rec(b"QUST", 1, &[]));
    assert!(StoryNode::decode_node(b, *b"SMBN").is_err());
    // A reset time with no quest before it is left unread.
    let b = body(&rec(b"SMQN", 1, &[sub(b"RNAM", &u(1))]));
    let n = StoryNode::decode_node(b, *b"SMQN").unwrap();
    assert!(n.quests.is_empty());
    assert_eq!(n.unknown.len(), 1);
    assert!(StoryNode::is_node(*b"SMEN") && !StoryNode::is_node(*b"QUST"));
}
