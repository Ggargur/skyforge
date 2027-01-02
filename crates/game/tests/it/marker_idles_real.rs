//! Idle markers play their idles (issue #516), on the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it marker_idles_real:: -- --ignored --nocapture
//! ```

use crate::common::Headless;
use crate::common::real::{Place, start};

/// Two of those who sandbox in Markarth's keep, which has sweeping
/// markers among its others.
const SWEEPERS: [&str; 2] = ["0001990A", "0001990B"];

/// Steps beside each of [`SWEEPERS`] in turn until `done` says yes to
/// what `ai` tells of one of them.
fn watch(r: &mut Headless, what: &str, done: impl Fn(&str, &str) -> bool) -> &'static str {
    for step in 0..120 {
        let who = SWEEPERS[step / 10 % SWEEPERS.len()];
        r.console(&format!("player.moveto {who}"));
        r.wait(120);
        for a in SWEEPERS {
            if done(a, &r.console(&format!("ai {a}"))) {
                return a;
            }
        }
    }
    panic!("{what}");
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn one_on_a_sweeping_marker_sweeps_with_a_broom_and_leaves_it_there() {
    let Some(mut r) = start(Place::Cell("MarkarthUnderStoneKeep"), |_| {}) else {
        return;
    };
    let sweeps = |t: &str| t.contains("holds AnimObjectSweeping");
    let who = watch(&mut r, "nobody swept", |_, t| {
        t.contains("SweepIdleMarker") && t.contains("animobjectsweeping") && sweeps(t)
    });
    // Once gone to something else, no broom and no sweeping.
    for _ in 0..60 {
        r.console(&format!("player.moveto {who}"));
        r.wait(120);
        let t = r.console(&format!("ai {who}"));
        if !t.contains("in use SweepIdleMarker") && t.contains("mt_walkforward") {
            assert!(!sweeps(&t) && !t.contains("animobjectsweeping"), "{t}");
            return;
        }
    }
    panic!("{who} never left the marker");
}
