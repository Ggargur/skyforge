//! A dragon killed on the wing (MQ104, issue #288): its reference goes to
//! where the body lands, so that the player standing by it takes the soul.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it dragon_corpse_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{Place, start};

const DRAGON: GlobalFormId = GlobalFormId(0x0005_A6CA);

fn at(r: &mut Headless) -> Vec3 {
    let rt = r.session.runtime_mut().expect("scripts");
    Vec3::from_array(rt.position(DRAGON).expect("placed"))
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_dragon_killed_in_the_air_is_where_its_body_lands() {
    // By the watchtower (`MQ104FortMeetMarker`).
    let meet = Vec3::new(6426.6, -13912.7, -4988.0);
    let Some(mut r) = start(Place::Spot("Tamriel", meet), |_| {}) else {
        return;
    };
    r.console("tgm");
    r.console("setstage MQ104 10");
    r.console("setstage MQ104 60");
    // The dragon flies in from the mountains.
    r.until("the dragon by the tower", 240, |s, _| {
        let rt = s.runtime().expect("scripts");
        rt.position(DRAGON)
            .is_some_and(|p| Vec3::from_array(p).truncate().distance(meet.truncate()) < 2500.0)
    });
    let killed = at(&mut r);
    assert!(killed.z > meet.z + 300.0, "on the wing: {killed}");
    r.console("5a6ca.kill");
    r.until("the body to lie still", 120, |s, _| {
        s.collision().ragdoll_asleep(u64::from(DRAGON.0))
    });
    r.wait(30);
    let body = r.session.collision().ragdoll_places(u64::from(DRAGON.0));
    let pelvis = body.and_then(|p| p.first().copied()).expect("a ragdoll");
    let there = at(&mut r);
    println!("killed {killed}, pelvis {pelvis}, reference {there}");
    assert!(
        there.truncate().distance(pelvis.truncate()) < 150.0,
        "the reference {there} is not at the body {pelvis}"
    );
    r.quicksave();
    r.quickload();
    assert!(at(&mut r).distance(there) < 1.0, "where it lay");
}
