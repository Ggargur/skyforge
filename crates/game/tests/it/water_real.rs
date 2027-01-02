//! The water's sounds and splash in the vanilla data:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it water_real:: -- --ignored --nocapture`

use std::path::PathBuf;

use sky_game::audio::bank::SoundBank;
use sky_game::audio::read::{GAIT_WALK, actor_footstep_set, read_foot_sounds};
use sky_game::impacts::Impacts;
use sky_game::setup::load_cell;
use sky_loadorder::GlobalFormId;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_data_has_what_the_water_plays_and_shows() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let (world, vfs) = (setup.world, setup.vfs);
    let exists = |p: &str| {
        vfs.exists(p)
            || p.strip_suffix(".wav")
                .is_some_and(|s| vfs.exists(&format!("{s}.xwm")))
    };
    let mut bank = SoundBank::new(world.clone());
    let mut plays = |id: GlobalFormId, part: &str| {
        let def = bank.sound(id).unwrap_or_else(|| panic!("{part}: no sound"));
        assert!(
            def.files
                .iter()
                .any(|f| f.to_ascii_lowercase().contains(part)),
            "{def:?}"
        );
        assert!(def.files.iter().all(|f| exists(f)), "{:?}", def.files);
    };
    for (event, part) in [
        ("SoundPlay.FSTSwimSwim", "swim"),
        ("SoundPlay.FSTSwimTread", "tread"),
    ] {
        plays(sky_game::ai::swim_sound(event).expect(event), part);
    }
    plays(GlobalFormId(0x000B_6344), "drowning");

    // The splash: its sound and its effect mesh.
    let mut impacts = Impacts::new(world.clone());
    let splash = impacts
        .impact(GlobalFormId(0x0004_52D6))
        .expect("the splash");
    plays(splash.sound.expect("a sound"), "water");
    let model = splash.model.as_deref().expect("a model");
    assert!(vfs.exists(&format!("meshes\\{model}")), "{model}");

    // Wading: the player's footsteps have their own for water.
    let set = actor_footstep_set(&world, GlobalFormId(7)).expect("footsteps");
    let feet = read_foot_sounds(&world, set, false);
    let step = feet.step("FootLeft", GAIT_WALK).expect("walk");
    let water = GlobalFormId(0x0001_2F40);
    plays(step.on(&[water]).expect("in water"), "water");
}
