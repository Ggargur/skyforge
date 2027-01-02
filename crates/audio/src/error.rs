#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("bad audio data: {0}")]
    Format(&'static str),
    #[error("unsupported audio format: {0}")]
    Unsupported(String),
    #[error("decoder error: {0}")]
    Decode(String),
}

pub type Result<T, E = AudioError> = std::result::Result<T, E>;
