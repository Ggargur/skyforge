/// Why a save could not be read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("not a Skyforge save")]
    NotASave,
    #[error("save format {found} is newer than this build reads ({supported})")]
    TooNew { found: u32, supported: u32 },
    #[error("section {section} version {found} is newer than this build reads ({supported})")]
    SectionTooNew {
        section: String,
        found: u32,
        supported: u32,
    },
    #[error("save is truncated")]
    Truncated,
    #[error("save is larger than the {limit} byte limit")]
    TooLarge { limit: u64 },
    #[error("checksum mismatch in the {0}")]
    Checksum(&'static str),
    #[error("corrupt save: {0}")]
    Corrupt(String),
    #[error("save has no {0} section")]
    Missing(&'static str),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
