//! The story manager told of a kill, in the running game.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::story::StoryEvent;

use super::common::Headless;
use super::common::real::{Place, start};

/// `MGSuspensionQuest`: a `KILL` quest for the player's killing one of
/// the College. Its aliases are the criminal (`R2`) and the victim (`R1`).
const SUSPENSION: GlobalFormId = GlobalFormId(0x0005_B5DC);
const COLLEGE: GlobalFormId = GlobalFormId(0x0001_F259);
/// `OrgnarREF`.
const ORGNAR: GlobalFormId = GlobalFormId(0x0001_3486);
/// `JoraREF` and `LortheimRef`, wife and husband, held by no quest.
const JORA: GlobalFormId = GlobalFormId(0x0001_B11F);
const LORTHEIM: GlobalFormId = GlobalFormId(0x0001_B120);
const LUCANS_STORE: GlobalFormId = GlobalFormId(0x0001_CB8D);
/// Dawnguard's "Deceiving the Herd" and its kill monitor: only a death
/// in a place with `DLC1RV03KillLocation` is theirs.
const RV03: GlobalFormId = GlobalFormId(0x0002_0000_50BD);
const RV03_MONITOR: GlobalFormId = GlobalFormId(0x0002_0000_50C1);
/// `WIAssault01`: its `Relative`, who must be family of the one struck.
const ASSAULT: GlobalFormId = GlobalFormId(0x0002_C493);
const RELATIVE: u32 = 4;

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_kill_in_the_college_starts_the_suspension_with_victim_and_killer() {
    let Some(mut r) = start(Place::Cell("RiverwoodRiverwoodTrader"), |c| c.fly = true) else {
        return;
    };
    r.wait(2);
    let player = rt(&mut r).player();
    assert!(rt(&mut r).add_to_faction(player, COLLEGE));
    assert!(rt(&mut r).add_to_faction(ORGNAR, COLLEGE));
    r.wait(1);
    assert!(rt(&mut r).kill(ORGNAR, Some(player)));
    r.until("the suspension", 10, |s, _| {
        s.runtime()
            .is_some_and(|rt| rt.quest_story_event(SUSPENSION).is_some())
    });
    let rt = rt(&mut r);
    assert_eq!(rt.alias_ref(SUSPENSION, 0), Some(player), "the criminal");
    assert_eq!(rt.alias_ref(SUSPENSION, 1), Some(ORGNAR), "the victim");
    let e = rt.quest_story_event(SUSPENSION).expect("the event");
    assert_eq!((e.kind, e.refs), (*b"KILL", [Some(ORGNAR), Some(player)]));
    assert!(e.locations[0].is_some(), "where he died");
    for quest in [RV03_MONITOR, RV03] {
        assert!(!rt.quest(quest).is_some_and(|q| q.running), "{quest:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn only_family_of_the_one_struck_is_taken_for_a_relative() {
    let Some(mut r) = start(Place::Cell("RiverwoodRiverwoodTrader"), |c| c.fly = true) else {
        return;
    };
    r.wait(2);
    let rt = rt(&mut r);
    let player = rt.player();
    let assault = |victim| {
        let mut e = StoryEvent::new(*b"ASSU");
        e.refs = [Some(victim), Some(player)];
        e.locations[0] = Some(LUCANS_STORE);
        e
    };
    // Orgnar has no family there: the alias, and so the quest, stays empty.
    assert!(!rt.start_quest_with_event(ASSAULT, &assault(ORGNAR)));
    assert_eq!(rt.alias_ref(ASSAULT, RELATIVE), None);
    assert!(rt.start_quest_with_event(ASSAULT, &assault(JORA)));
    assert_eq!(rt.alias_ref(ASSAULT, RELATIVE), Some(LORTHEIM));
}
