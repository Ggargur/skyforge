//! A lever with the keyword of the default object `AFNP` ("furniture the
//! player does not animate on"): the pillar puzzle's in Bleak Falls Barrow.
//! The player pulls it, its script runs, and he stays as he is.

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};

/// The lever of the pillar room (`LeverPushAnimatingNoPlayer`).
const LEVER: GlobalFormId = GlobalFormId(0x000A_A8C3);
const AT: Vec3 = Vec3::new(5002.4, -902.8, -753.5);
/// Clear floor out of its wall (the lever is turned about Z by 3.163 rad).
/// At 90 units the player can start wedged against what stands there and
/// never walk, lever or none.
const FRONT: Vec3 = Vec3::new(0.0, -150.0, 10.0);
const SCRIPT: &str = "defaultPillarPuzzleLever";
const PLAYER: GlobalFormId = GlobalFormId(0x14);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_pulls_a_lever_without_sitting_on_it() {
    for third in [false, true] {
        let Some(mut r) = real::start(Place::Cell("BleakFallsBarrow01"), |c| {
            c.start_pos = Some(AT + FRONT + Vec3::Z * EYE_HEIGHT);
        }) else {
            return;
        };
        r.wait(600);
        if third {
            r.tap(KeyCode::KeyF);
            r.wait(30);
        }
        let rt = r.session.runtime_mut().expect("scripts");
        assert!(rt.vm_mut().set_property(
            form_handle(LEVER),
            SCRIPT,
            "numPillarsSolved",
            Value::Int(3),
        ));
        // Aims about the handle until one press pulls it; in third person
        // the crosshair's ray passes beside the eye.
        let aims = [-10.0, 0.0, 10.0, -20.0, 20.0, -35.0, 35.0]
            .into_iter()
            .flat_map(|x| {
                [-45.0, -20.0, -65.0]
                    .into_iter()
                    .flat_map(move |y| [20.0, 0.0, 40.0, 60.0].map(|z| Vec3::new(x, y, z)))
            });
        let pulled = |r: &mut Headless| {
            let rt = r.session.runtime_mut().expect("scripts");
            let var = "::puzzleSolved_var";
            let value = rt.vm_mut().get_variable(form_handle(LEVER), SCRIPT, var);
            matches!(value, Some(Value::Bool(true)))
        };
        for aim in aims {
            r.face(AT + aim);
            r.tap(KeyCode::KeyE);
            r.wait(30);
            if pulled(&mut r) {
                eprintln!("pulled at {aim}");
                break;
            }
        }
        r.wait(200);
        assert!(pulled(&mut r), "not pulled");
        let seat = r
            .session
            .ai()
            .and_then(|a| a.driver.ai.furniture.seat_of(PLAYER));
        assert!(seat.is_none(), "seated, third {third}");
        // Free: he walks away.
        let before = r.feet();
        r.hold(KeyCode::KeyS, 40);
        r.step(&Input::default());
        assert!(before.distance(r.feet()) > 30.0, "held at {before}");
    }
}
