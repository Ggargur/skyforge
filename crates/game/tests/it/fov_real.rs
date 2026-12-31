//! The fields of view over the real data.

use sky_game::load::Sources;
use sky_game::view::{FovSettings, vertical_fov};
use sky_nif::{Block, Nif};

use crate::common::real::{Place, start};

/// The default of the world is the frustum of the killing blows' camera
/// models: 4:3, 65 degrees wide.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_world_s_default_is_the_killcam_models_frustum() {
    let Some(data) = std::env::var_os("SKYRIM_DATA") else {
        return;
    };
    let sources = Sources::from_data(data.as_ref(), None, None).expect("the data");
    let vfs = sources.build_vfs().expect("the archives");
    let paths: Vec<String> = vfs.list("meshes/cameras/").map(str::to_owned).collect();
    let mut seen = 0;
    for path in paths
        .iter()
        .filter(|p| p.ends_with(".nif") && p.starts_with("meshes/cameras/killcam"))
    {
        let nif = Nif::parse(&vfs.read(path).expect("listed")).expect("a model");
        for v in nif.walk_with_roots() {
            let Block::Camera(c) = v.block else { continue };
            let tall = c.frustum_top.atan() - c.frustum_bottom.atan();
            let aspect = c.frustum_right / c.frustum_top;
            assert!((tall - vertical_fov(65.0)).abs() < 1e-3, "{path}: {tall}");
            assert!((aspect - 4.0 / 3.0).abs() < 1e-3, "{path}: {aspect}");
            seen += 1;
        }
    }
    assert!(seen > 5, "{seen}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_game_looks_with_the_ini_s_fields_of_view() {
    let cell = || Place::Cell("WhiterunBanneredMare");
    let Some(mut r) = start(cell(), |_| {}) else {
        return;
    };
    let view = r.step(&Default::default());
    assert_eq!(view.camera.fov_y, vertical_fov(65.0));
    assert_eq!(view.view_model_fov, vertical_fov(80.0));
    let mut r = start(cell(), |c| {
        c.settings.fov =
            FovSettings::from_ini("[Display]\nfDefaultWorldFOV=90\nfDefault1stPersonFOV=70");
    })
    .expect("the data");
    r.wait(5);
    let view = r.step(&Default::default());
    assert_eq!(view.camera.fov_y, vertical_fov(90.0));
    assert_eq!(view.view_model_fov, vertical_fov(70.0));
}

/// A load over the running game keeps the ini's view; the free camera
/// takes it, and a camera of ours that was composed for a wider one keeps
/// its own.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_ini_s_view_lives_through_a_load_and_leaves_the_composed_views() {
    let ini = "[Display]\nfDefaultWorldFOV=120\nfDefault1stPersonFOV=70";
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.settings.fov = FovSettings::from_ini(ini);
        c.ui.on = true;
    }) else {
        return;
    };
    r.wait(5);
    r.quicksave();
    r.quickload();
    let view = r.step(&Default::default());
    assert_eq!(view.camera.fov_y, vertical_fov(120.0));
    assert_eq!(view.view_model_fov, vertical_fov(70.0));
    r.console("tfc");
    let view = r.step(&Default::default());
    assert_eq!(view.camera.fov_y, vertical_fov(120.0));
    r.console("tfc");
    r.session.ask_race_menu();
    r.wait(30);
    let view = r.step(&Default::default());
    assert_eq!(view.camera.fov_y, sky_render::COMPOSED_FOV_Y);
}
