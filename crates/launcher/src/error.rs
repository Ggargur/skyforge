use std::path::PathBuf;

/// Errors of the launcher library. None of them panic: malformed or
/// future files are reported with the file they came from.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file or directory could not be read or written.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A launcher file is not valid TOML or lacks required fields.
    #[error("{path}: malformed: {message}")]
    Malformed { path: PathBuf, message: String },
    /// A launcher file was written by a newer launcher.
    #[error(
        "{path}: format version {found} is newer than this launcher supports ({supported}); \
         update Skyforge to open it"
    )]
    FutureVersion {
        path: PathBuf,
        found: i64,
        supported: u32,
    },
    /// A name that cannot be a folder name on every platform.
    #[error("invalid name {name:?}: {reason}")]
    InvalidName { name: String, reason: &'static str },
    /// No instance of that name or path.
    #[error("no instance {0:?}")]
    NoInstance(String),
    /// An instance of that name already exists.
    #[error("instance {0:?} already exists")]
    InstanceExists(String),
    /// No profile of that name in the instance.
    #[error("no profile {0:?}")]
    NoProfile(String),
    /// A profile of that name already exists.
    #[error("profile {0:?} already exists")]
    ProfileExists(String),
    /// No mod of that name in the instance or profile.
    #[error("no mod {0:?}")]
    NoMod(String),
    /// A mod of that name is already installed.
    #[error("mod {0:?} is already installed (use replace to overwrite it)")]
    ModExists(String),
    /// No plugin of that name in the profile.
    #[error("no plugin {0:?} in the profile")]
    NoPlugin(String),
    /// Installing a mod failed.
    #[error("install: {0}")]
    Install(String),
    /// Importing an MO2 profile failed.
    #[error("MO2 import: {0}")]
    Mo2(String),
    /// A command was used wrongly.
    #[error("{0}")]
    Usage(String),
    /// Building the merged view failed.
    #[error(transparent)]
    Vfs(#[from] sky_vfs::VfsError),
}

/// Result alias for launcher operations.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Wraps an I/O error with the path it happened on.
pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}
