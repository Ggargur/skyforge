//! The console's place in the layer. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;

use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_console_is_there_before_the_other_menus_are_loaded() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder().archive(dir.join("Skyrim - Interface.bsa"));
    let assets = UiAssets::from_vfs(Arc::new(vfs.build().expect("vfs")));
    let mut layer = UiLayer::stepped(assets, None, (1280, 720), UiOptions::default());
    assert!(!layer.complete());
    layer.console().expect("the console").open();
    assert!(layer.console_open() && layer.pauses_game() && layer.wants_input());
}
