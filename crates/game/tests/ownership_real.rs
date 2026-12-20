//! Ownership on the game data: Whiterun's beds and what the crosshair
//! offers over what is someone else's. Needs the game data; never runs
//! in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test ownership_real -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::boot::GameLog;
use sky_game::names::Names;
use sky_game::player_furniture::owned_bed_text;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

const CELLS: [&str; 4] = [
    "WhiterunBanneredMare",
    "WhiterunJorrvaskr",
    "WhiterunBreezehome",
    "WhiterunDragonsreach",
];

/// A bed that is someone else's in a Whiterun interior is refused with
/// the game's own `sNoSleepInOwnedBed`, whoever sees it and with no
/// bounty; one the player rents is not.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_owned_bed_in_whiterun_is_refused() {
    let Some(data) = data_dir() else { return };
    let mut found = 0;
    for edid in CELLS {
        let setup = sky_game::setup::load_cell(&data, None, None, edid).expect("cell");
        let world = Arc::clone(&setup.world);
        let (names, _) = Names::load(&world, &setup.vfs, "english");
        let mut rt = Runtime::new(
            Arc::clone(&world),
            MemorySource::default(),
            GameLog::new(None).expect("log"),
        );
        rt.start_new_game().expect("startup");
        let me = rt.player();
        let beds: Vec<GlobalFormId> = setup
            .refs
            .iter()
            .filter(|r| {
                r.draw
                    .as_ref()
                    .is_some_and(|d| d.model.to_lowercase().contains("bed"))
            })
            .map(|r| r.id)
            .collect();
        let owned: Vec<(GlobalFormId, GlobalFormId)> = beds
            .iter()
            .filter_map(|&b| Some((b, rt.stolen_from(b, me)?)))
            .collect();
        println!(
            "{edid}: {} beds, {} owned by someone else",
            beds.len(),
            owned.len()
        );
        let text = owned_bed_text(&world, Some(&names));
        assert_eq!(text, "You cannot sleep in an owned bed.");
        for (bed, owner) in owned.iter().take(1) {
            println!("  bed {:08x} is {:08x}'s", bed.0, owner.0);
            found += 1;
            // A bed the player rents is the player's.
            rt.give_reference(*bed, Some(sky_runtime::player_base(world.load_order())));
            assert_eq!(rt.stolen_from(*bed, me), None);
        }
    }
    assert!(found > 0, "no owned bed in Whiterun");
}

/// The prompt over an owned item says "Steal" (the game's `sSteal`) and
/// flags it owned; over a free one it says "Take".
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_game_strings_name_the_steal_prompt() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, CELLS[0]).expect("cell");
    let (names, _) = Names::load(&setup.world, &setup.vfs, "english");
    let pair = setup.refs.iter().find_map(|r| {
        let base = r.base.filter(|b| names.is_ownable(&setup.world, *b))?;
        let take = names.activate_text_for(&setup.world, base, None, false, None, false)?;
        let steal = names.activate_text_for(&setup.world, base, None, false, None, true)?;
        (take != steal).then_some((take, steal))
    });
    let (take, steal) = pair.expect("a take-type item in the inn");
    println!("{take:?} / {steal:?}");
    // The game's string: the verb in red markup.
    assert!(steal.contains("Steal</font>"), "{steal}");
    assert!(!take.contains("Steal"), "{take}");
}

/// What the game's own strings say for the owned prompts (printed; the
/// red of the prompt is in them).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn print_the_owned_strings() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, CELLS[0]).expect("cell");
    let (names, _) = Names::load(&setup.world, &setup.vfs, "english");
    for n in [
        "sSteal",
        "sStealFrom",
        "sStealHorse",
        "sOwned",
        "sPickpocket",
        "sSleep",
        "sActivate",
    ] {
        println!("{n} = {:?}", names.setting_texts(&setup.world, &[n]));
    }
}
