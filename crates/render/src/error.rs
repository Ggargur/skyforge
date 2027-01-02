//! Error type shared by the CPU-side modules.

/// Errors raised while preparing assets for the GPU.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("mesh attribute {attr} has {len} entries, expected {expected}")]
    AttributeLength {
        attr: &'static str,
        len: usize,
        expected: usize,
    },
    #[error("index count {0} is not a multiple of 3")]
    IndexCount(usize),
    #[error("index {index} out of range for {vertices} vertices")]
    IndexOutOfRange { index: u32, vertices: usize },
    #[error("nif: {0}")]
    Nif(#[from] sky_nif::NifError),
    #[error("dds: {0}")]
    Dds(#[from] sky_dds::DdsError),
    #[error("vfs: {0}")]
    Vfs(#[from] sky_vfs::VfsError),
    #[error("unsupported texture: {0}")]
    UnsupportedTexture(String),
    #[error("instance list line {line}: {msg}")]
    InstanceLine { line: usize, msg: String },
    #[error("tree LOD: {0}")]
    TreeLod(String),
    #[error("gpu: {0}")]
    Gpu(String),
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, RenderError>;
