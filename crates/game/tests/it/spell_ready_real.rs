//! Readying spells and staves in the player's own graphs, both views
//! (issue #525, point 27); never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it spell_ready_real:: -- --ignored --nocapture`

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use sky_game::animation::vfs_projects;
use sky_game::player_graph::{HAND_MAGIC, HAND_SHIELD, Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_vfs::Vfs;
use sky_world::actors::FIRST_PERSON_BEHAVIOR;

const DT: f32 = 1.0 / 30.0;

/// The graph's hand types of a sword and a staff.
const SWORD: u8 = 2;
const STAFF: u8 = 8;

/// Spells and staves in the hands, without a weapon.
const CASTERS: [(u8, u8); 5] = [
    (HAND_MAGIC, 0),
    (0, HAND_MAGIC),
    (HAND_MAGIC, HAND_MAGIC),
    (HAND_MAGIC, HAND_SHIELD),
    (STAFF, 0),
];

fn projects() -> Option<[(&'static str, Arc<sky_hkx::graph::Project>); 2]> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let vfs = Arc::new(
        Vfs::builder()
            .archives(
                [
                    "Skyrim - Meshes0.bsa",
                    "Skyrim - Meshes1.bsa",
                    "Skyrim - Animations.bsa",
                    "Skyrim - Misc.bsa",
                    "Update.bsa",
                ]
                .iter()
                .map(|n| data.join(n))
                .filter(|p| p.exists()),
            )
            .build()
            .expect("vfs"),
    );
    let load = vfs_projects(vfs);
    Some([
        (
            "third",
            load("meshes/actors/character/defaultmale.hkx").expect("the male project"),
        ),
        (
            "first",
            load(FIRST_PERSON_BEHAVIOR).expect("the first person project"),
        ),
    ])
}

fn graph(view: &str, p: &Arc<sky_hkx::graph::Project>) -> PlayerGraph {
    if view == "first" {
        PlayerGraph::first_person(Arc::clone(p))
    } else {
        PlayerGraph::new(Arc::clone(p))
    }
}

fn hands(right: u8, left: u8) -> Option<Hands> {
    Some(Hands { right, left })
}

/// Holds `drawn` for `seconds`; the clips played.
fn hold(g: &mut PlayerGraph, drawn: Option<Hands>, seconds: f32) -> BTreeSet<String> {
    let f = PlayerFrame {
        grounded: true,
        drawn,
        ..PlayerFrame::default()
    };
    let mut seen = BTreeSet::new();
    for _ in 0..(seconds / DT).ceil() as usize {
        g.update(&f, DT);
        seen.extend(playing(g));
    }
    seen
}

fn playing(g: &PlayerGraph) -> impl Iterator<Item = String> + '_ {
    g.clips().iter().map(|c| {
        g.project()
            .animation_path(c.animation)
            .unwrap_or_default()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    })
}

fn has(clips: &BTreeSet<String>, what: &str) -> bool {
    clips.iter().any(|c| c.contains(what))
}

fn in_state(g: &PlayerGraph, what: &str) -> bool {
    g.states().iter().any(|s| s == what)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn spells_are_readied_by_the_magic_states_and_lowered_again() {
    let Some(projects) = projects() else { return };
    for (view, p) in &projects {
        for (right, left) in CASTERS {
            let at = format!("{view} {right}/{left}");
            let mut g = graph(view, p);
            hold(&mut g, None, 0.5);
            let drawing = hold(&mut g, hands(right, left), 3.0);
            println!("{at}: {drawing:?} {:?}", g.states());
            assert!(!has(&drawing, "1hm_equip"), "{at}: {drawing:?}");
            assert!(has(&drawing, "_equip"), "{at}: {drawing:?}");
            // The left hand's spell alone goes with the weapon's states,
            // whose right fist strikes beside it.
            let want = if (right, left) == (0, HAND_MAGIC) {
                "Weap_Readied_State"
            } else {
                "Magic_Behavior_State"
            };
            assert!(in_state(&g, want), "{at}: {:?}", g.states());

            // A cast after it works.
            if right != STAFF {
                let cast = right == HAND_MAGIC;
                g.act(PlayerAct::Cast {
                    right: cast,
                    on: true,
                });
                let clips = hold(&mut g, hands(right, left), 1.0);
                assert!(in_state(&g, "CastingState"), "{at}: {:?}", g.states());
                g.act(PlayerAct::Cast {
                    right: cast,
                    on: false,
                });
                hold(&mut g, hands(right, left), 1.0);
                assert!(in_state(&g, "MagicReadyState"), "{at}: {:?}", g.states());
                println!("{at} cast: {clips:?}");
            }

            let lowering = hold(&mut g, None, 3.0);
            println!("{at} lowered: {lowering:?} {:?}", g.states());
            assert!(!has(&lowering, "1hm_unequip"), "{at}: {lowering:?}");
            assert!(has(&lowering, "unequip"), "{at}: {lowering:?}");
            assert!(in_state(&g, "MT_Behavior_State"), "{at}: {:?}", g.states());
        }
    }
}

/// With the hands up, a spell gives way to a sword and back, and to
/// another in one hand or both.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_is_in_the_raised_hands_changes() {
    let Some(projects) = projects() else { return };
    let steps = [
        (HAND_MAGIC, 0),
        (SWORD, 0),
        (HAND_MAGIC, 0),
        (HAND_MAGIC, HAND_MAGIC),
        (SWORD, HAND_MAGIC),
        (0, HAND_MAGIC),
        (SWORD, HAND_SHIELD),
        (HAND_MAGIC, HAND_SHIELD),
        (0, 0),
        (HAND_MAGIC, HAND_MAGIC),
    ];
    for (view, p) in &projects {
        let mut g = graph(view, p);
        hold(&mut g, None, 0.5);
        for (right, left) in steps {
            let at = format!("{view} {right}/{left}");
            let clips = hold(&mut g, hands(right, left), 4.0);
            println!("{at}: {clips:?} {:?}", g.states());
            let magic = right == HAND_MAGIC;
            let want = if magic {
                "Magic_Behavior_State"
            } else {
                "Weap_Readied_State"
            };
            assert!(in_state(&g, want), "{at}: {:?}", g.states());
        }
    }
}

/// Put away and readied again before the hands are down, and put away
/// while they still come up: the hands end where the key says.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn readying_and_putting_away_in_quick_succession() {
    let Some(projects) = projects() else { return };
    for (view, p) in &projects {
        for spell in [hands(SWORD, 0), hands(HAND_MAGIC, 0)] {
            for gap in [0.05, 0.2, 0.5, 1.0] {
                let at = format!("{view} {spell:?} {gap}");
                let want = if spell == hands(SWORD, 0) {
                    "Weap_Readied_State"
                } else {
                    "Magic_Behavior_State"
                };
                let mut g = graph(view, p);
                hold(&mut g, None, 0.5);
                hold(&mut g, spell, gap);
                hold(&mut g, None, 4.0);
                assert!(
                    in_state(&g, "MT_Behavior_State"),
                    "{at} away: {:?}",
                    g.states()
                );
                hold(&mut g, spell, 3.0);
                hold(&mut g, None, gap);
                hold(&mut g, spell, 4.0);
                assert!(in_state(&g, want), "{at} up: {:?}", g.states());
            }
        }
    }
}

/// After a killmove's pair the spell is up again, whether the pair ends with
/// the hands down (the heart's rip) or in the weapon's stance; put away
/// meanwhile, it stays away.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spell_is_up_again_after_a_killmove() {
    let Some(projects) = projects() else { return };
    for (view, p) in &projects {
        for event in ["pa_KillMoveDLC02RipHeartOut", "pa_KillMove1HMBackStab"] {
            for (right, left) in [(HAND_MAGIC, 0), (HAND_MAGIC, SWORD), (STAFF, 0)] {
                for away in [false, true] {
                    let at = format!("{view} {event} {right}/{left} away {away}");
                    let mut g = graph(view, p);
                    hold(&mut g, None, 0.5);
                    hold(&mut g, hands(right, left), 3.0);
                    g.play_pair(event, None);
                    let clips = hold(&mut g, hands(right, left), 0.5);
                    assert!(has(&clips, "paired"), "{at}: {clips:?}");
                    let after = if away { None } else { hands(right, left) };
                    hold(&mut g, after, 15.0);
                    let want = if away {
                        "MT_Behavior_State"
                    } else {
                        "Magic_Behavior_State"
                    };
                    assert!(in_state(&g, want), "{at}: {:?}", g.states());
                }
            }
        }
    }
}

/// Let go, a cast leaves the casting walk; one let go at once too, and
/// beside a sword. With both hands casting, the last one ends it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_cast_let_go_leaves_the_casting_walk() {
    let Some(projects) = projects() else { return };
    let (view, p) = &projects[0];
    let walk = |g: &mut PlayerGraph, drawn: Option<Hands>| {
        let mut f = PlayerFrame {
            grounded: true,
            drawn,
            speed: 370.0,
            ..PlayerFrame::default()
        };
        for _ in 0..60 {
            f.feet.x += f.speed * DT;
            g.update(&f, DT);
        }
        let clips: BTreeSet<String> = playing(g).collect();
        hold(g, drawn, 1.0);
        clips
    };
    let cast = |g: &mut PlayerGraph, right, on| g.act(PlayerAct::Cast { right, on });
    for drawn in [hands(HAND_MAGIC, HAND_MAGIC), hands(SWORD, HAND_MAGIC)] {
        let right = drawn == hands(HAND_MAGIC, HAND_MAGIC);
        let at = format!("{view} {drawn:?}");
        let mut g = graph(view, p);
        hold(&mut g, drawn, 3.0);
        for frames in [60, 0] {
            cast(&mut g, right, true);
            for _ in 0..frames {
                hold(&mut g, drawn, DT);
            }
            cast(&mut g, right, false);
            hold(&mut g, drawn, 1.0);
            let clips = walk(&mut g, drawn);
            assert!(!has(&clips, "magcast"), "{at} {frames}: {clips:?}");
        }
        cast(&mut g, true, true);
        hold(&mut g, drawn, 0.5);
        cast(&mut g, false, true);
        hold(&mut g, drawn, 0.5);
        cast(&mut g, true, false);
        let clips = walk(&mut g, drawn);
        assert!(has(&clips, "magcast"), "{at} one left: {clips:?}");
        cast(&mut g, false, false);
        hold(&mut g, drawn, 1.0);
        let clips = walk(&mut g, drawn);
        assert!(!has(&clips, "magcast"), "{at}: {clips:?}");
    }
}
