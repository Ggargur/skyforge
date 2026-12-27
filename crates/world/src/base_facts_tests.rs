use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::actors::{ActorBase, AiData, template_flags};

use super::*;
use crate::actor_stats::{ACBS_PC_LEVEL_MULT, base_stats};
use crate::actors::{Form, LeveledInfo, NpcInfo, template_source};

/// The forms, and the pick level.
struct Db(HashMap<GlobalFormId, Form>, u16);

impl ActorRecords for Db {
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        self.0.get(&id).cloned()
    }
    fn exists(&self, _path: &str) -> bool {
        true
    }
    fn pick_level(&self, _seed: u64) -> u16 {
        self.1
    }
}

fn id(n: u64) -> GlobalFormId {
    GlobalFormId(n)
}

/// An `NPC_` whose every fact is told apart by `n`.
fn npc(n: u8, flags: u16, template: Option<u64>) -> NpcInfo {
    NpcInfo {
        template: template.map(id),
        template_flags: flags,
        female: n % 2 == 1,
        race: Some(id(0x1000 + u64::from(n))),
        voice: Some(id(0x2000 + u64::from(n))),
        combat_style: Some(id(0x3000 + u64::from(n))),
        ai: Some(AiData {
            aggression: n,
            ..AiData::default()
        }),
        acbs: Some(ActorBase {
            level: u16::from(n) + 10,
            ..ActorBase::default()
        }),
        ..NpcInfo::default()
    }
}

fn facts_of(n: u8) -> BaseFacts {
    let n_ = npc(n, 0, None);
    BaseFacts {
        level: u16::from(n) + 10,
        race: n_.race,
        female: n_.female,
        voice: n_.voice,
        combat_style: n_.combat_style,
        ai: n_.ai,
        essential: false,
        protected: false,
        comes_back: false,
        off_stealth_meter: false,
        data_from: id(u64::from(n)),
        keywords_from: id(u64::from(n)),
        ghost: false,
        invulnerable: false,
        bleeds: true,
        unique: false,
    }
}

/// `npc(n, ..)` with the `ACBS` flags `acbs`.
fn marked(n: u8, acbs: u32, flags: u16, template: Option<u64>) -> NpcInfo {
    let mut info = npc(n, flags, template);
    info.acbs.as_mut().unwrap().flags = acbs;
    info
}

// Essential, Respawn, stealth meter, Protected (UESP "NPC").
const BASE_MARKS: u32 = 0x2 | 0x8 | 0x40 | 0x800;
// Unique, no blood, ghost, invulnerable.
const OWN_MARKS: u32 = 0x20 | 0x0001_0000 | 0x2000_0000 | 0x8000_0000;

fn db(forms: Vec<(u64, NpcInfo)>) -> Db {
    Db(
        forms
            .into_iter()
            .map(|(i, n)| (id(i), Form::Npc(n)))
            .collect(),
        10,
    )
}

#[test]
fn each_fact_comes_from_the_record_its_flag_names() {
    let (own, theirs) = (facts_of(1), facts_of(2));
    let cases = [
        (0, own),
        (
            template_flags::STATS,
            BaseFacts {
                level: theirs.level,
                ..own
            },
        ),
        (
            template_flags::TRAITS,
            BaseFacts {
                race: theirs.race,
                female: theirs.female,
                voice: theirs.voice,
                ..own
            },
        ),
        (
            template_flags::AI_DATA,
            BaseFacts {
                combat_style: theirs.combat_style,
                ai: theirs.ai,
                ..own
            },
        ),
        (
            template_flags::BASE_DATA,
            BaseFacts {
                essential: true,
                protected: true,
                comes_back: true,
                off_stealth_meter: true,
                data_from: id(2),
                ..own
            },
        ),
        (
            template_flags::KEYWORDS,
            BaseFacts {
                keywords_from: id(2),
                ..own
            },
        ),
        (template_flags::FACTIONS, own),
    ];
    for (flag, want) in cases {
        let db = db(vec![
            (1, npc(1, flag, Some(2))),
            (2, marked(2, BASE_MARKS, 0, None)),
        ]);
        assert_eq!(base_facts(&db, id(1), 7), Some(want), "{flag:#x}");
    }
}

#[test]
fn facts_that_stop_at_different_depths_come_from_one_walk() {
    use template_flags::{AI_DATA, STATS, TRAITS};
    let db = db(vec![
        (1, npc(1, STATS | TRAITS | AI_DATA, Some(2))),
        (2, npc(2, TRAITS | AI_DATA, Some(3))),
        (3, npc(3, AI_DATA, Some(4))),
        (4, npc(4, 0, None)),
    ]);
    let got = base_facts(&db, id(1), 7).unwrap();
    assert_eq!(got.level, facts_of(2).level);
    assert_eq!(got.voice, facts_of(3).voice);
    assert_eq!(got.combat_style, facts_of(4).combat_style);
    // The same records as `template_source` gives, one flag at a time.
    for (flag, at) in [(STATS, 2), (TRAITS, 3), (AI_DATA, 4)] {
        assert_eq!(template_source(&db, id(1), flag, 7).unwrap().0, id(at));
    }
}

/// A base of each kind of level, and one that takes its stats through a
/// list whose entry changes with the pick level.
#[test]
fn the_level_is_the_one_the_stats_are_computed_at() {
    let scaled = NpcInfo {
        acbs: Some(ActorBase {
            flags: ACBS_PC_LEVEL_MULT,
            level: 1500,
            calc_min_level: 3,
            calc_max_level: 20,
            ..ActorBase::default()
        }),
        ..npc(2, 0, None)
    };
    let mut db = db(vec![
        (1, npc(1, 0, None)),
        (2, scaled),
        (3, npc(3, template_flags::STATS, Some(9))),
        (5, npc(5, 0, None)),
        (6, npc(6, 0, None)),
    ]);
    db.0.insert(
        id(9),
        Form::LeveledNpc(LeveledInfo {
            entries: vec![(1, id(5)), (20, id(6))],
            ..LeveledInfo::default()
        }),
    );
    for level in [1, 10, 20, 60] {
        db.1 = level;
        for base in [1, 2, 3] {
            let facts = base_facts(&db, id(base), 7).unwrap();
            let stats = base_stats(&db, id(base), 7, level).unwrap();
            assert_eq!(facts.level, stats.level, "{base} at {level}");
        }
    }
    assert_eq!(base_facts(&db, id(3), 7).unwrap().level, 16);
}

#[test]
fn one_reference_gets_one_pick() {
    let mut db = db(vec![(5, npc(5, 0, None)), (6, npc(6, 0, None))]);
    db.0.insert(
        id(9),
        Form::LeveledNpc(LeveledInfo {
            entries: vec![(1, id(5)), (1, id(6))],
            ..LeveledInfo::default()
        }),
    );
    db.0.insert(
        id(1),
        Form::Npc(npc(
            1,
            template_flags::STATS | template_flags::TRAITS | template_flags::AI_DATA,
            Some(9),
        )),
    );
    let mut seen = std::collections::HashSet::new();
    for seed in 0..32 {
        let got = base_facts(&db, id(1), seed).unwrap();
        // It keeps its own base data.
        let picked = |n| BaseFacts {
            data_from: id(1),
            keywords_from: id(1),
            ..facts_of(n)
        };
        assert!(got == picked(5) || got == picked(6), "{got:?}");
        assert_eq!(Some(got), base_facts(&db, id(1), seed));
        seen.insert(got.level);
    }
    assert_eq!(seen.len(), 2);
}

#[test]
fn a_broken_chain_answers_from_the_own_record() {
    let all = template_flags::STATS | template_flags::TRAITS | template_flags::AI_DATA;
    let looped = db(vec![(1, npc(1, all, Some(2))), (2, npc(2, all, Some(1)))]);
    assert_eq!(base_facts(&looped, id(1), 7), Some(facts_of(1)));
    let long = db((1..=40)
        .map(|i| (i, npc(i as u8, all, Some(i + 1))))
        .collect());
    assert_eq!(base_facts(&long, id(1), 7), Some(facts_of(1)));
    let missing = db(vec![(1, npc(1, all, Some(2)))]);
    assert_eq!(base_facts(&missing, id(1), 7), Some(facts_of(1)));
    // What was settled before the break stays.
    let half = db(vec![
        (1, npc(1, all, Some(2))),
        (2, npc(2, template_flags::AI_DATA, Some(3))),
    ]);
    let got = base_facts(&half, id(1), 7).unwrap();
    assert_eq!(got.voice, facts_of(2).voice);
    assert_eq!(got.combat_style, facts_of(1).combat_style);
    // No `NPC_` at all.
    let mut none = db(Vec::new());
    none.0
        .insert(id(3), Form::LeveledNpc(LeveledInfo::default()));
    none.0.insert(id(4), Form::Outfit(Vec::new()));
    for base in [2, 3, 4] {
        assert_eq!(base_facts(&none, id(base), 7), None, "{base}");
    }
}

/// `MQ206Alduin` uses the base data of `AlduinBase`, is invulnerable
/// itself, and `AlduinBase` is not.
#[test]
fn the_marks_are_the_actors_own_whatever_its_template_says() {
    let base = template_flags::BASE_DATA;
    let alduin = db(vec![
        (1, marked(1, OWN_MARKS, base, Some(2))),
        (2, npc(2, 0, None)),
    ]);
    let got = base_facts(&alduin, id(1), 7).unwrap();
    assert!(got.invulnerable && got.ghost && got.unique && !got.bleeds);
    assert_eq!(got.data_from, id(2));
    let other = db(vec![
        (1, npc(1, base, Some(2))),
        (2, marked(2, OWN_MARKS, 0, None)),
    ]);
    let got = base_facts(&other, id(1), 7).unwrap();
    assert!(!got.invulnerable && !got.ghost && !got.unique && got.bleeds);
}

#[test]
fn a_unique_record_does_not_come_back() {
    let db = db(vec![(1, marked(1, 0x8 | 0x20, 0, None))]);
    assert!(!base_facts(&db, id(1), 7).unwrap().comes_back);
}

#[test]
fn record_facts_follow_no_template() {
    let all = u16::MAX;
    let mut db = db(vec![
        (1, marked(1, BASE_MARKS, all, Some(2))),
        (2, npc(2, 0, None)),
    ]);
    db.1 = 30;
    let want = BaseFacts {
        essential: true,
        protected: true,
        comes_back: true,
        off_stealth_meter: true,
        ..facts_of(1)
    };
    assert_eq!(record_facts(&db, id(1)), Some(want));
    assert_eq!(record_facts(&db, id(3)), None);
    db.0.insert(id(3), Form::LeveledNpc(LeveledInfo::default()));
    assert_eq!(record_facts(&db, id(3)), None);
}

#[test]
fn the_script_records_go_from_the_farthest_template_to_its_own() {
    let script = template_flags::SCRIPT;
    let mut db = db(vec![
        (1, npc(1, script, Some(9))),
        (2, npc(2, script, Some(3))),
        (3, npc(3, 0, Some(4))),
        (4, npc(4, 0, None)),
        // A loop, and a template that is missing.
        (5, npc(5, script, Some(6))),
        (6, npc(6, script, Some(5))),
        (7, npc(7, script, Some(99))),
    ]);
    db.0.insert(
        id(9),
        Form::LeveledNpc(LeveledInfo {
            entries: vec![(1, id(2))],
            ..LeveledInfo::default()
        }),
    );
    db.0.insert(id(8), Form::Outfit(Vec::new()));
    let records = |base| script_records(&db, id(base), 7);
    assert_eq!(records(1), [id(3), id(2), id(1)]);
    assert_eq!(records(4), [id(4)]);
    assert_eq!(records(5), [id(6), id(5)]);
    assert_eq!(records(7), [id(7)]);
    assert_eq!(records(9), [id(3), id(2)]);
    assert_eq!(records(8), []);
    assert_eq!(records(99), []);
}

#[test]
fn a_scaled_level_past_16_bits_stays_the_highest() {
    let mut scaled = npc(1, 0, None);
    let acbs = scaled.acbs.as_mut().unwrap();
    acbs.flags = ACBS_PC_LEVEL_MULT;
    acbs.level = u16::MAX;
    let mut db = db(vec![(1, scaled)]);
    db.1 = 1001;
    assert_eq!(base_facts(&db, id(1), 7).unwrap().level, u16::MAX);
}
