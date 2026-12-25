//! The arrow on the string: shown from the graph's `arrowAttach` to its
//! `arrowRelease` or `arrowDetach`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::animation::vfs_projects;
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;

fn projects() -> Option<[Arc<sky_hkx::graph::Project>; 2]> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let archives = [
        "Skyrim - Meshes0.bsa",
        "Skyrim - Meshes1.bsa",
        "Skyrim - Animations.bsa",
        "Skyrim - Misc.bsa",
        "Update.bsa",
    ];
    let v = Vfs::builder()
        .archives(archives.map(|n| data.join(n)).into_iter().filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let mut load = vfs_projects(Arc::new(v));
    Some([
        load("meshes/actors/character/defaultmale.hkx").expect("third"),
        load(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first"),
    ])
}

/// Runs `seconds` of standing.
fn stand(g: &mut PlayerGraph, f: &PlayerFrame, seconds: f32) {
    for _ in 0..(seconds / DT) as usize {
        g.update(f, DT);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_is_on_the_string_from_the_draw_to_the_shot() {
    let Some([third, first]) = projects() else {
        return;
    };
    for (view, mut g) in [
        ("third", PlayerGraph::new(third)),
        ("first", PlayerGraph::first_person(first)),
    ] {
        let mut f = PlayerFrame {
            grounded: true,
            drawn: Some(Hands { right: 7, left: 0 }),
            ..PlayerFrame::default()
        };
        stand(&mut g, &f, 2.0);
        assert!(!g.mix().nocked(), "{view}: drawn bow, nothing on the string");
        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 0.1);
        assert!(!g.mix().nocked(), "{view}: not taken from the quiver yet");
        stand(&mut g, &f, 2.0);
        assert!(g.mix().nocked(), "{view}: at full draw");
        g.act(PlayerAct::BowRelease);
        stand(&mut g, &f, 0.3);
        assert!(!g.mix().nocked(), "{view}: shot");
        stand(&mut g, &f, 3.0);

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        assert!(g.mix().nocked());
        g.act(PlayerAct::BowCancel);
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: the draw called off");

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        g.send_event("staggerStart");
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: staggered out of the draw");

        g.act(PlayerAct::BowDraw { crossbow: false });
        stand(&mut g, &f, 2.0);
        f.drawn = None;
        stand(&mut g, &f, 4.0);
        assert!(!g.mix().nocked(), "{view}: put away");

        f.drawn = Some(Hands { right: 12, left: 0 });
        stand(&mut g, &f, 4.0);
        assert!(g.mix().nocked(), "{view}: a crossbow is equipped loaded");
        g.act(PlayerAct::BowDraw { crossbow: true });
        stand(&mut g, &f, 1.0);
        g.act(PlayerAct::BowRelease);
        stand(&mut g, &f, 0.2);
        assert!(!g.mix().nocked(), "{view}: the bolt is shot");
        stand(&mut g, &f, 4.0);
        assert!(g.mix().nocked(), "{view}: reloaded");
    }
}
