//! Containers, casts and readied shouts heard by the game's own scripts
//! (#514): MQ101's warden chest and MQ104's player alias.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it use_events_real:: -- --ignored --nocapture
//! ```

use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const MQ101: GlobalFormId = GlobalFormId(0x0003_372B);
/// MQ101's alias of the chest in Helgen's keep, and its stage.
const WARDEN_CHEST_ALIAS: u32 = 62;
const CHEST_STAGE: u16 = 257;
const MQ104: GlobalFormId = GlobalFormId(0x0002_610C);

fn done(r: &mut Headless, quest: GlobalFormId, stage: u16) -> bool {
    let rt = r.session.runtime_mut().expect("runtime");
    rt.quest(quest)
        .is_some_and(|q| q.stages_done.contains(&stage))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn opening_the_wardens_chest_sets_mq101s_stage() {
    let Some(mut r) = start(Place::Cell("HelgenKeep01"), |_| {}) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.start_quest(MQ101));
    r.wait(120);
    let rt = r.session.runtime_mut().expect("runtime");
    let chest = rt.alias_ref(MQ101, WARDEN_CHEST_ALIAS).expect("the chest");
    assert!(!done(&mut r, MQ101, CHEST_STAGE));
    assert!(r.session.open_container(chest));
    r.wait(60);
    assert!(done(&mut r, MQ101, CHEST_STAGE));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn mq104_hears_the_shout_taken_up_and_shouted() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.start_quest(MQ104));
    r.wait(120);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.set_stage(MQ104, 90));
    let shout = rt.find_shout("UnrelentingForceShout").expect("the shout");
    let word = shout.words[0].word.expect("a word");
    rt.unlock_word(word);
    r.wait(60);
    assert!(!done(&mut r, MQ104, 92));
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    assert!(rt.equip_shout(me, shout.id));
    r.wait(60);
    assert!(done(&mut r, MQ104, 92), "equipped");
    assert!(!done(&mut r, MQ104, 100));
    r.hold(KeyCode::KeyZ, 5);
    r.wait(120);
    assert!(done(&mut r, MQ104, 100), "shouted");
}
