//! What a save may hold, as each snapshot type says it (`check`): the one
//! place a decoder (`sky-save`) takes the rules from. Needs no game data.

use sky_loadorder::GlobalFormId;
use sky_runtime::barter::{BarterSnapshot, MAX_RESTOCKS, MAX_SKILLS};
use sky_runtime::books::{BooksSnapshot, MAX_READ};
use sky_runtime::lockpicking::{LockpickSnapshot, MAX_PICKED};
use sky_runtime::pickpocket::{MAX_CAUGHT, PickpocketSnapshot};
use sky_runtime::progression::{
    LevelLocks, MAX_LEVEL, MAX_LOCKS, MAX_PERK_POINTS, ProgressionSnapshot,
};

fn id(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, 0x800 + n)
}

#[test]
fn progression_check_refuses_what_restore_would_clamp() {
    let mut fine = ProgressionSnapshot {
        level: 7,
        xp: 12.5,
        perk_points: 2,
        ..Default::default()
    };
    fine.locks.zones.insert(id(1), 9);
    fine.locks.references.insert(id(2), MAX_LEVEL);
    assert_eq!(ProgressionSnapshot::default().check(), Ok(()));
    assert_eq!(fine.check(), Ok(()));
    let with = |f: &dyn Fn(&mut ProgressionSnapshot)| {
        let mut p = fine.clone();
        f(&mut p);
        p.check()
    };
    assert!(with(&|p| p.level = 0).is_err());
    assert!(with(&|p| p.level = MAX_LEVEL + 1).is_err());
    assert!(with(&|p| p.xp = f32::NAN).is_err());
    assert!(with(&|p| p.xp = f32::INFINITY).is_err());
    assert!(with(&|p| p.xp = -0.5).is_err());
    assert!(with(&|p| p.perk_points = MAX_PERK_POINTS + 1).is_err());
    assert!(with(&|p| p.perk_points = MAX_PERK_POINTS).is_ok());
    assert!(
        with(&|p| {
            p.locks.zones.insert(id(3), 0);
        })
        .is_err()
    );
    assert!(
        with(&|p| {
            p.locks.references.insert(id(3), MAX_LEVEL + 1);
        })
        .is_err(),
        "a kept level past the last"
    );
    let many = LevelLocks {
        zones: (0..=MAX_LOCKS as u32).map(|n| (id(n), 1)).collect(),
        ..Default::default()
    };
    assert!(
        ProgressionSnapshot {
            locks: many,
            ..Default::default()
        }
        .check()
        .is_err()
    );
    assert!(ProgressionSnapshot::saved_level("level", 0).is_err());
    assert!(ProgressionSnapshot::saved_level("level", 65_536).is_err());
    assert_eq!(ProgressionSnapshot::saved_level("level", 1), Ok(1));
    assert!(ProgressionSnapshot::check_counts(MAX_LOCKS, MAX_LOCKS).is_ok());
    assert!(ProgressionSnapshot::check_counts(0, MAX_LOCKS + 1).is_err());
}

#[test]
fn barter_check() {
    let fine = BarterSnapshot {
        restocked: vec![(id(1), 0.0), (id(2), 4.5)],
        skill_xp: vec![("alteration".into(), 1.0), ("speechcraft".into(), 12.5)],
    };
    assert_eq!(BarterSnapshot::default().check(), Ok(()));
    assert_eq!(fine.check(), Ok(()));
    let with = |f: &dyn Fn(&mut BarterSnapshot)| {
        let mut b = fine.clone();
        f(&mut b);
        b.check()
    };
    assert!(with(&|b| b.restocked[1].1 = f64::NAN).is_err());
    assert!(with(&|b| b.restocked[1].1 = -1.0).is_err());
    assert!(with(&|b| b.restocked.push((id(2), 5.0))).is_err(), "twice");
    assert!(with(&|b| b.restocked.reverse()).is_err(), "not in order");
    assert!(with(&|b| b.skill_xp[0].1 = -1.0).is_err());
    assert!(with(&|b| b.skill_xp[0].1 = f32::INFINITY).is_err());
    assert!(with(&|b| b.skill_xp.push(("speechcraft".into(), 1.0))).is_err());
    let many = BarterSnapshot {
        restocked: (0..=MAX_RESTOCKS as u32).map(|n| (id(n), 1.0)).collect(),
        ..Default::default()
    };
    assert!(many.check().is_err());
    let many = BarterSnapshot {
        skill_xp: (0..=MAX_SKILLS)
            .map(|n| (format!("skill{n:03}"), 1.0))
            .collect(),
        ..Default::default()
    };
    assert!(many.check().is_err());
}

#[test]
fn thievery_checks() {
    let pick = LockpickSnapshot {
        health: 0.5,
        picked: vec![id(1), id(2)],
    };
    assert_eq!(pick.check(), Ok(()));
    assert_eq!(
        LockpickSnapshot {
            health: 1.0,
            picked: vec![]
        }
        .check(),
        Ok(())
    );
    for health in [f32::NAN, -0.1, 1.5, f32::INFINITY] {
        assert!(
            LockpickSnapshot {
                health,
                ..pick.clone()
            }
            .check()
            .is_err()
        );
    }
    assert!(
        LockpickSnapshot {
            picked: vec![id(1), id(1)],
            ..pick.clone()
        }
        .check()
        .is_err()
    );
    assert!(
        LockpickSnapshot {
            picked: (0..=MAX_PICKED as u32).map(id).collect(),
            ..pick
        }
        .check()
        .is_err()
    );
    let caught = PickpocketSnapshot {
        caught: vec![(id(1), 3.5), (id(2), -1.0)],
    };
    assert_eq!(caught.check(), Ok(()), "a day before the first is a number");
    assert!(
        PickpocketSnapshot {
            caught: vec![(id(1), f64::NAN)]
        }
        .check()
        .is_err()
    );
    assert!(
        PickpocketSnapshot {
            caught: vec![(id(1), 1.0), (id(1), 2.0)]
        }
        .check()
        .is_err()
    );
    assert!(
        PickpocketSnapshot {
            caught: (0..=MAX_CAUGHT as u32).map(|n| (id(n), 1.0)).collect()
        }
        .check()
        .is_err()
    );
}

#[test]
fn books_check() {
    assert_eq!(BooksSnapshot::default().check(), Ok(()));
    assert_eq!(
        BooksSnapshot {
            read: vec![id(1), id(2)]
        }
        .check(),
        Ok(())
    );
    assert!(
        BooksSnapshot {
            read: vec![id(1), id(1)]
        }
        .check()
        .is_err()
    );
    assert!(
        BooksSnapshot {
            read: vec![id(2), id(1)]
        }
        .check()
        .is_err()
    );
    assert!(
        BooksSnapshot {
            read: (0..=MAX_READ as u32).map(id).collect()
        }
        .check()
        .is_err()
    );
}
