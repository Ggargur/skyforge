//! `OnHit` on an object that does not break: Faralda's test at the College,
//! a Firebolt at the seal on the ground, which the quest's alias script
//! hears.
//! Needs SKYRIM_DATA.

use glam::Vec3;
use sky_game::player::Act;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_RIGHT;

use sky_game::session::Input;
use crate::common::real::{Place, start};

const MG01: GlobalFormId = GlobalFormId(0x0001_F251);
const FIREBOLT: GlobalFormId = GlobalFormId(0x0001_2FD0);
/// `MG01GateStoneRef`, the seal before the bridge.
const SEAL: Vec3 = Vec3::new(109_884.6, 105_811.2, -8509.1);

#[test]
#[ignore]
fn a_firebolt_at_the_seal_passes_faralda_s_test() {
    // `MG05FaraldaMarker2`, where a Faralda stands by the seal.
    let feet = Vec3::new(110_081.5, 106_450.9, -8500.0);
    let Some(mut r) = start(Place::Spot("Tamriel", feet), |_| {}) else {
        return;
    };
    eprintln!("{}", r.console("setstage mg01 22"));
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.add_spell(me, FIREBOLT);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(FIREBOLT)));
    r.wait(120);
    let passed = |rt: &sky_runtime::Runtime| {
        rt.quest_variables(MG01)
            .iter()
            .any(|(_, var, value)| {
                var.eq_ignore_ascii_case("::NiryaSpellSuccess_var") && value == "1"
            })
    };
    eprintln!("DBG camera {:?}", r.session.camera().position);
    assert!(!passed(r.session.runtime().expect("runtime")));
    let to = SEAL - r.session.camera().position;
    r.session
        .look(to.y.atan2(to.x), (to.z / to.truncate().length()).atan());
    r.step(&Input::act(Act::Cast));
    r.wait(60);
    r.step(&Input::act(Act::Release));
    r.wait(90);
    assert!(passed(r.session.runtime().expect("runtime")));
}
