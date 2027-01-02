//! The launcher's window (the `gui` feature): an egui front end over the
//! library. Instances are listed Prism Launcher style; inside one, mods,
//! plugins and conflicts are shown Mod Organizer 2 style. Every change
//! goes through the library, so the GUI and the CLI behave the same.
//!
//! State logic lives in [`model`] and [`task`], apart from drawing, so it
//! is tested without a window.

mod app;
pub mod model;
mod shot;
pub mod task;
mod view;
mod widgets;

pub use app::{GuiOptions, LauncherApp, run};
pub use shot::save_png;
pub use view::{InstanceView, Tab, ViewAction};
