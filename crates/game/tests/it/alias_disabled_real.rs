//! `MQ101`'s aliases that are Initially Disabled, in the keep on both
//! sides: who waits and who stands there. Needs SKYRIM_DATA.

use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;
use sky_runtime::{Teleport, form_handle};

use crate::common::real::{Place, start};

const MQ101: GlobalFormId = GlobalFormId(0x3372B);
const KEEP: GlobalFormId = GlobalFormId(0x5DE24);
/// Stormcloaks of the torture room and the hallway, Imperials of the
/// torture room, prisoners of the trophy room, soldiers of the barracks.
const WAITING: [u32; 10] = [68, 155, 156, 157, 153, 154, 152, 170, 173, 174];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_keep_holds_only_the_chosen_sides_people() {
    // Hadvar's way is 1, Ralof's 2; stage 305 is the hallway ahead.
    for (path, side) in [(1, [152, 170]), (2, [173, 174])] {
        // Away from the keep: its triggers would set the stages first.
        let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
            return;
        };
        let rt = r.session.runtime_mut().expect("runtime");
        assert!(rt.start_quest(MQ101));
        // The quest's scripts start before their variables are set.
        r.wait(30);
        let rt = r.session.runtime_mut().expect("runtime");
        let ids = WAITING.map(|a| (a, rt.alias_ref(MQ101, a).expect("filled")));
        for (alias, id) in ids {
            assert!(rt.is_disabled(id), "alias {alias} waits");
        }
        assert!(rt.vm_mut().set_variable(
            form_handle(MQ101),
            "MQ101QuestScript",
            "::FactionPath_var",
            Value::Int(path),
        ));
        for stage in [250, 305] {
            let rt = r.session.runtime_mut().expect("runtime");
            assert!(rt.set_stage(MQ101, stage), "side {path}: stage {stage}");
            r.wait(60);
        }
        let mut expected = vec![155, 156, 157];
        expected.extend(side);
        let rt = r.session.runtime().expect("runtime");
        let standing: Vec<u32> = (ids.iter())
            .filter(|&&(_, id)| !rt.is_disabled(id))
            .map(|&(alias, _)| alias)
            .collect();
        assert_eq!(standing, expected, "side {path}");

        // In the keep, the AI runs them and no other of the ten.
        let marker = ids.iter().find(|a| a.0 == side[0]).expect("one").1;
        let position = rt.placement(marker).expect("placed").position;
        // The stages send the player on his way: that trip ends first.
        r.wait(600);
        r.until("the stages' trip", 60, |s, _| !s.world_paused());
        r.session.take_trip(Teleport {
            door: GlobalFormId::NULL,
            destination: KEEP,
            position,
            rotation: [0.0; 3],
        });
        let runs = |s: &sky_game::session::Session<_>, id| {
            s.ai().is_some_and(|ai| ai.driver.ai.actor(id).is_some())
        };
        r.until("the keep's people", 60, |s, _| {
            ids.iter()
                .all(|&(a, id)| !expected.contains(&a) || runs(s, id))
        });
        for (alias, id) in ids {
            assert_eq!(
                runs(&r.session, id),
                expected.contains(&alias),
                "side {path}: alias {alias}"
            );
        }
    }
}
