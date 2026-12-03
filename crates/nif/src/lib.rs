//! Clean-room parser for Skyrim Special Edition NIF meshes.
//!
//! Supports file version 20.2.0.7, user version 12, Bethesda stream
//! version 100 (SSE). The layout follows the public niftools `nif.xml`
//! documentation. Every block carries its size in the header, so block
//! types this crate does not decode are kept as [`Block::Unknown`] and
//! never prevent the rest of the file from loading.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let bytes = std::fs::read("mesh.nif")?;
//! let nif = sky_nif::Nif::parse(&bytes)?;
//! for v in nif.walk() {
//!     println!("{:indent$}{:?}", "", nif.type_name(v.index), indent = v.depth * 2);
//! }
//! for mesh in nif.meshes() {
//!     let mesh = mesh?;
//!     println!("{:?}: {} vertices", mesh.name, mesh.positions.len());
//! }
//! # Ok(()) }
//! ```

pub mod blocks;
mod error;
pub mod half;
mod header;
pub mod math;
mod mesh;
mod reader;
mod scene;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

pub use blocks::*;
pub use error::{NifError, Result, Warning};
pub use header::{BS_VERSION_SSE, Header, VERSION_20_2_0_7};
pub use math::{Matrix33, Transform, Vec3};
pub use mesh::Mesh;
pub use reader::Ref;
pub use scene::{Visit, Walk};

use reader::Reader;

/// `BSXFlags` bit 5: marks editor-only meshes.
pub const BSX_EDITOR_MARKER: u32 = 0x20;

/// A parsed NIF file: header, blocks and root references.
#[derive(Debug, Clone)]
pub struct Nif {
    header: Header,
    blocks: Vec<Block>,
    roots: Vec<Ref>,
    warnings: Vec<Warning>,
    /// Lazily computed by [`Nif::transform_of`].
    first_transforms: std::sync::OnceLock<Vec<Option<Transform>>>,
}

impl Nif {
    /// Parses a complete NIF file from memory.
    pub fn parse(data: &[u8]) -> Result<Nif> {
        let (header, mut off) = Header::parse(data)?;
        let ctx = blocks::Ctx {
            strings: &header.strings,
            bs_version: header.bs_version,
        };
        let mut blocks = Vec::with_capacity(header.num_blocks());
        let mut warnings = Vec::new();
        for (i, &size) in header.block_sizes.iter().enumerate() {
            let type_name = header.block_type(i).unwrap_or_default();
            let size = size as usize;
            let slice = off
                .checked_add(size)
                .and_then(|end| data.get(off..end))
                .ok_or(NifError::Truncated {
                    what: "block data",
                    offset: off,
                })?;
            // A block that fails to decode is kept raw: its size is known,
            // so the rest of the file is still usable. Only the header,
            // the block table and the footer are fatal.
            let block = match blocks::parse_block(type_name, slice, off, &ctx) {
                Ok(b) => b,
                Err(e) => {
                    warnings.push(Warning {
                        block: i as u32,
                        type_name: type_name.to_owned(),
                        error: block_error(i, type_name, e),
                    });
                    Block::Unknown {
                        type_name: type_name.to_owned(),
                        bytes: slice.to_vec(),
                    }
                }
            };
            blocks.push(block);
            off += size;
        }
        let mut r = Reader::new(data.get(off..).unwrap_or(&[]), off);
        let roots = r.ref_list("roots")?;
        Ok(Nif {
            header,
            blocks,
            roots,
            warnings,
            first_transforms: std::sync::OnceLock::new(),
        })
    }

    /// Blocks that failed to decode and were kept as [`Block::Unknown`].
    /// Empty for well-formed files.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// The file header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// All blocks in file order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Block at index `i`.
    pub fn block(&self, i: u32) -> Option<&Block> {
        self.blocks.get(i as usize)
    }

    /// Block at a reference, if the reference is set and in range.
    pub fn resolve(&self, r: Ref) -> Option<&Block> {
        r.and_then(|i| self.block(i))
    }

    /// Typed access: `nif.get::<BSTriShape>(3)`.
    pub fn get<T: BlockKind>(&self, i: u32) -> Option<&T> {
        self.block(i).and_then(T::from_block)
    }

    /// Typed access through a reference.
    pub fn get_ref<T: BlockKind>(&self, r: Ref) -> Option<&T> {
        r.and_then(|i| self.get(i))
    }

    /// Indices of the root blocks listed in the footer.
    pub fn root_refs(&self) -> &[Ref] {
        &self.roots
    }

    /// Root blocks with their indices.
    pub fn roots(&self) -> impl Iterator<Item = (u32, &Block)> {
        self.roots
            .iter()
            .filter_map(|r| r.and_then(|i| Some((i, self.block(i)?))))
    }

    /// `BSXFlags` of the first root that carries them.
    pub fn bsx_flags(&self) -> Option<u32> {
        self.roots().find_map(|(_, b)| {
            b.av_object()?.net.extra_data.iter().find_map(|r| {
                match &self.get_ref::<ExtraData>(*r)?.value {
                    ExtraValue::BSXFlags(f) => Some(*f),
                    _ => None,
                }
            })
        })
    }

    /// Informational only: `BSXFlags` bit 5 (0x20). This is NOT a visibility
    /// rule: vanilla sets it on visible meshes too (traps, effect meshes).
    /// Editor markers are hidden by the base record's "Is Marker" flag.
    pub fn is_editor_marker(&self) -> bool {
        self.bsx_flags().is_some_and(|f| f & BSX_EDITOR_MARKER != 0)
    }

    /// Type name of block `i` as recorded in the header.
    pub fn type_name(&self, i: u32) -> Option<&str> {
        self.header.block_type(i as usize)
    }
}

/// Adds block context to an error raised while decoding block `i`.
fn block_error(i: usize, type_name: &str, e: NifError) -> NifError {
    match e {
        NifError::BlockSizeMismatch {
            declared, parsed, ..
        } => NifError::BlockSizeMismatch {
            block: i,
            type_name: type_name.to_owned(),
            declared,
            parsed,
        },
        other => NifError::InBlock {
            block: i,
            type_name: type_name.to_owned(),
            source: Box::new(other),
        },
    }
}
