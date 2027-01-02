use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    World(#[from] sky_world::Error),
    #[error(transparent)]
    Decode(#[from] sky_records::DecodeError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
