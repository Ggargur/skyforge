use thiserror::Error;

/// Everything that can go wrong building a [`World`](crate::World) or
/// assembling a cell.
#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Esp(#[from] sky_esp::EspError),
    #[error(transparent)]
    LoadOrder(#[from] sky_loadorder::Error),
    #[error(transparent)]
    Decode(#[from] sky_records::DecodeError),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no interior cell with editor id {0:?}")]
    CellNotFound(String),
    #[error("no {0}")]
    RecordNotFound(String),
    #[error("no worldspace {0}")]
    WorldspaceNotFound(String),
    #[error("{plugins} plugins supplied but the load order has {expected}")]
    PluginCountMismatch { plugins: usize, expected: usize },
    #[error("plugin {0} is larger than 4 GiB")]
    PluginTooLarge(String),
    #[error("load order problems: {0}")]
    BadLoadOrder(String),
}

pub type Result<T> = std::result::Result<T, Error>;
