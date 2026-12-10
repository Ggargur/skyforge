//! Crafting's game side over the vanilla masters: the texts it shows
//! (in the game's language) and the workbenches of the load order. Run
//! with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release --test crafting_real -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_game::crafting::{Bench, CraftTexts, bench_of};
use sky_game::names::Names;

/// The quality and soul names, the potion prefixes and the
/// notifications come from the game settings.
#[test]
#[ignore]
fn texts_and_benches_from_the_load_order() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world.clone();
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let t = CraftTexts::read(&world, Some(&names));
    eprintln!("{t:#?}");
    assert_eq!(t, CraftTexts::default(), "the English texts");
    // Read, not defaulted.
    let keys = [
        "sCreatedPotionNamePrefix",
        "sDiscoveredIngredientEffectEating",
        "sEnchantmentsLearned",
        "sSoulCaptured",
        "sHealthDataPrefixWeap6",
        "sHealthDataPrefixArmo1",
        "sSoulLevelNameGrand",
    ];
    assert!(
        names
            .setting_texts(&world, &keys)
            .iter()
            .all(Option::is_some)
    );
    assert_eq!(t.quality(3, true), Some("Exquisite"));
    assert_eq!(t.soul(4), Some("Greater"));

    // Every kind of bench is furniture with a WBDT, and the forge's
    // keyword is the forge recipes'.
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut forge = None;
    for id in world.ids_with_signature(*b"FURN") {
        if let Some((bench, keywords)) = bench_of(&world, id) {
            *kinds.entry(format!("{bench:?}")).or_default() += 1;
            if bench == Bench::CreateObject && forge.is_none() && !keywords.is_empty() {
                forge = Some(keywords);
            }
        }
    }
    eprintln!("{kinds:?}");
    for k in [
        "CreateObject",
        "SmithingWeapon",
        "SmithingArmor",
        "Enchanting",
        "Alchemy",
    ] {
        assert!(kinds.get(k).copied().unwrap_or(0) > 0, "a {k} bench");
    }
    assert!(forge.is_some_and(|k| !k.is_empty()));
}
