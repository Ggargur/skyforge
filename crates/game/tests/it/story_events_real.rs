//! The story manager told of a kill, in the running game.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use super::common::Headless;
use super::common::real::{Place, start};

/// `MGSuspensionQuest`: a `KILL` quest for the player's killing one of
/// the College. Its aliases are the criminal (`R2`) and the victim (`R1`).
const SUSPENSION: GlobalFormId = GlobalFormId(0x0005_B5DC);
const COLLEGE: GlobalFormId = GlobalFormId(0x0001_F259);
/// `OrgnarREF`.
const ORGNAR: GlobalFormId = GlobalFormId(0x0001_3486);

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
}
