//! NIF file header (nif.xml `Header`, `BSStreamHeader`, `ExportInfo`).

use crate::error::{NifError, Result};
use crate::reader::Reader;

/// Packed version 20.2.0.7, the only file version Skyrim (LE and SE) uses.
pub const VERSION_20_2_0_7: u32 = 0x1402_0007;
/// Bethesda stream version of Skyrim Special Edition meshes.
pub const BS_VERSION_SSE: u32 = 100;

const MAGIC: &[u8] = b"Gamebryo File Format, Version ";

/// Parsed file header.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    /// Text of the first line without the trailing newline.
    pub header_string: String,
    /// Packed file version (`0x14020007` for 20.2.0.7).
    pub version: u32,
    /// `true` for little-endian files (all Bethesda files are).
    pub little_endian: bool,
    pub user_version: u32,
    /// Bethesda stream version (`100` for Skyrim SE, `83` for Skyrim LE).
    pub bs_version: u32,
    pub author: String,
    pub process_script: String,
    pub export_script: String,
    /// Distinct block type names, indexed by [`Header::block_type_index`].
    pub block_types: Vec<String>,
    /// Type of each block, as an index into `block_types`.
    pub block_type_index: Vec<u16>,
    /// Size in bytes of each block's data.
    pub block_sizes: Vec<u32>,
    /// Shared string table referenced by blocks via string indices.
    pub strings: Vec<String>,
    pub max_string_length: u32,
    pub groups: Vec<u32>,
}

impl Header {
    /// Number of blocks in the file.
    pub fn num_blocks(&self) -> usize {
        self.block_type_index.len()
    }

    /// Type name of block `i`.
    pub fn block_type(&self, i: usize) -> Option<&str> {
        let t = *self.block_type_index.get(i)?;
        self.block_types.get(usize::from(t)).map(String::as_str)
    }

    /// Parses the header; returns it together with the number of bytes it occupies.
    pub(crate) fn parse(data: &[u8]) -> Result<(Header, usize)> {
        let nl = data
            .iter()
            .take(128)
            .position(|&c| c == b'\n')
            .ok_or_else(|| NifError::BadHeader("no header line".into()))?;
        let line = data.get(..nl).unwrap_or(&[]);
        if !line.starts_with(MAGIC) {
            return Err(NifError::BadHeader("not a Gamebryo file".into()));
        }
        let header_string = crate::reader::latin1(line);
        let mut r = Reader::new(data.get(nl + 1..).unwrap_or(&[]), nl + 1);

        let version = r.u32("version")?;
        let endian = r.u8("endian")?;
        let user_version = r.u32("user version")?;
        if version != VERSION_20_2_0_7 || user_version != 12 {
            return Err(NifError::UnsupportedVersion {
                version,
                user_version,
            });
        }
        if endian != 1 {
            return Err(NifError::BadHeader(
                "big-endian files are not supported".into(),
            ));
        }
        let num_blocks = r.u32("num blocks")?;

        let bs_version = r.u32("bs version")?;
        let author = r.export_string("author")?;
        if bs_version > 130 {
            r.u32("unknown int")?;
        }
        let process_script = if bs_version < 131 {
            r.export_string("process script")?
        } else {
            String::new()
        };
        let export_script = r.export_string("export script")?;
        if bs_version >= 103 {
            r.export_string("max filepath")?;
        }

        let num_types = r.u16("num block types")?;
        let block_types = (0..num_types)
            .map(|_| r.sized_string("block type"))
            .collect::<Result<Vec<_>>>()?;

        let nb = r.count(num_blocks, 6, "block type index")?;
        let block_type_index = (0..nb)
            .map(|i| {
                // The high bit marks PhysX blocks in later games; mask it off.
                let t = r.u16("block type index")? & 0x7fff;
                if usize::from(t) >= block_types.len() {
                    return Err(NifError::BadTypeIndex { block: i, index: t });
                }
                Ok(t)
            })
            .collect::<Result<Vec<_>>>()?;
        let block_sizes = (0..nb)
            .map(|_| r.u32("block size"))
            .collect::<Result<Vec<_>>>()?;

        let num_strings = r.u32("num strings")?;
        let max_string_length = r.u32("max string length")?;
        let ns = r.count(num_strings, 4, "strings")?;
        let strings = (0..ns)
            .map(|_| r.sized_string("string"))
            .collect::<Result<Vec<_>>>()?;

        let num_groups = r.u32("num groups")?;
        let ng = r.count(num_groups, 4, "groups")?;
        let groups = (0..ng)
            .map(|_| r.u32("group"))
            .collect::<Result<Vec<_>>>()?;

        let header = Header {
            header_string,
            version,
            little_endian: true,
            user_version,
            bs_version,
            author,
            process_script,
            export_script,
            block_types,
            block_type_index,
            block_sizes,
            strings,
            max_string_length,
            groups,
        };
        Ok((header, nl + 1 + r.pos()))
    }
}
