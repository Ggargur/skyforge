//! Renderer for Skyrim SE assets.

mod error;
pub mod mesh;

pub use error::{RenderError, Result};
pub use mesh::{Aabb, Indices, PackedMesh, Vertex, pack_mesh};
pub mod material;
pub use material::{Material, PipelineKey};
pub mod texture;
pub use texture::{TextureUpload, gpu_format};
