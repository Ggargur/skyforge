//! `sky-loadorder`: `plugins.txt` parsing, load-order construction, master
//! validation and FormID mapping into an unlimited global id space.

mod error;
mod formid;
mod order;
mod text;

pub use error::{Error, Result};
pub use formid::GlobalFormId;
pub use order::{Issue, LoadOrder, PluginInfo, Report};
pub use text::{
    IMPLICIT_PLUGINS, PluginEntry, implicit_plugins, merge_order, parse_loadorder_txt,
    parse_plugins_txt, read_ccc,
};
