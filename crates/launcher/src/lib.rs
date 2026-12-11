//! `sky-launcher`: instances, profiles and mods for Skyforge.
//!
//! An [`Instance`] is one isolated setup (Prism Launcher style): the
//! game's Data folder (only read), its own mods folder, an Overwrite
//! folder, profiles, saves, INIs and launch options. A [`Profile`] orders
//! and enables mods and plugins (Mod Organizer 2 style).
//!
//! Mods are never copied or linked into Data. [`Instance::resolve`] turns
//! an instance and profile into a [`Resolved`] view, and the game mounts
//! exactly the [`VfsBuilder`](sky_vfs::VfsBuilder) that
//! [`Resolved::vfs_builder`] returns, so what [`conflicts`] reports is what
//! the game loads.
//!
//! Instances live in a [`Home`]: the folder named by
//! `SKYFORGE_LAUNCHER_HOME`, the launcher's own folder in portable mode, or
//! the per-user data folder. The on-disk format is in [`config`] and
//! `docs/launcher.md`.

pub mod config;
mod conflicts;
mod error;
mod fsutil;
#[cfg(feature = "gui")]
pub mod gui;
mod home;
mod install;
mod instance;
mod launch;
mod mo2;
mod resolve;

pub use conflicts::{Conflicts, FileConflict, OriginConflicts, Provider, conflicts};
pub use error::{Error, Result};
pub use fsutil::{MAX_NAME_LEN, atomic_write, validate_name};
pub use home::{APP_DIR, HOME_ENV, Home, Listed, PORTABLE_MARKER, platform_dir};
pub use install::{
    InstallOptions, InstallProgress, InstallStep, Installed, add_to_profiles, default_name,
    extract_zip, find_data_root, install, install_with_progress, uninstall,
};
pub use instance::{Instance, Profile};
pub use launch::{
    GameRun, LogLine, MAX_LINE_BYTES, MAX_LOG_LINES, RunLog, Stream, VIEWER_ENV, VIEWER_NAME,
    describe, game_command, launch_command, lock_log, viewer_program,
};
pub use mo2::{Mo2Mod, Mo2Options, Mo2Report, import_mo2, parse_modlist};
pub use resolve::{Origin, PluginReport, PluginRow, Resolved, Root, plugin_report};

/// Name of the profile a new instance starts with.
pub const DEFAULT_PROFILE: &str = "Default";

/// Opens an instance given by the path of its folder, or by name in the
/// launcher's [`Home`] (as the game's `--instance` does).
pub fn find_instance(name_or_path: &str) -> Result<Instance> {
    let p = std::path::Path::new(name_or_path);
    if p.join(config::INSTANCE_FILE).is_file() {
        return Instance::open(p);
    }
    Home::locate()?.instance(name_or_path)
}
