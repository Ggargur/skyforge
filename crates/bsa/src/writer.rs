//! BSA archive writer (feature `writer`).
//!
//! Produces archives with the canonical layout: header, folder records
//! sorted by folder hash, file record blocks (files sorted by name hash),
//! file name block, then file data in record order.

use std::collections::HashSet;

use crate::archive::{ArchiveFlags, COMPRESSION_TOGGLE, FileFlags, HEADER_SIZE, MAGIC, Version};
use crate::codec;
use crate::error::{Error, Result};
use crate::hash::{hash_file, hash_folder};
use crate::path::split_path;

struct PendingFile {
    folder: String,
    name: String,
    data: Vec<u8>,
    compress: bool,
}

struct FolderGroup<'a> {
    hash: u64,
    name: &'a str,
    files: Vec<(u64, &'a PendingFile)>,
}

/// Builder for a BSA archive held in memory.
pub struct ArchiveWriter {
    version: Version,
    compressed_by_default: bool,
    embed_file_names: bool,
    include_directory_names: bool,
    include_file_names: bool,
    file_flags: FileFlags,
    files: Vec<PendingFile>,
}

impl ArchiveWriter {
    /// New writer; names are included, nothing is compressed or embedded.
    pub fn new(version: Version) -> Self {
        ArchiveWriter {
            version,
            compressed_by_default: false,
            embed_file_names: false,
            include_directory_names: true,
            include_file_names: true,
            file_flags: FileFlags::default(),
            files: Vec::new(),
        }
    }

    /// Set the archive-wide default compression (header flag 0x4).
    pub fn compressed_by_default(mut self, on: bool) -> Self {
        self.compressed_by_default = on;
        self
    }

    /// Prefix each file's data with its full path (header flag 0x100).
    pub fn embed_file_names(mut self, on: bool) -> Self {
        self.embed_file_names = on;
        self
    }

    /// Whether folder names (flag 0x1) and file names (flag 0x2) are stored.
    pub fn include_names(mut self, directories: bool, files: bool) -> Self {
        self.include_directory_names = directories;
        self.include_file_names = files;
        self
    }

    /// Content-type hint flags written to the header.
    pub fn file_flags(mut self, flags: FileFlags) -> Self {
        self.file_flags = flags;
        self
    }

    /// Add a file using the archive's default compression.
    pub fn add(&mut self, path: &str, data: impl Into<Vec<u8>>) -> Result<()> {
        let compress = self.compressed_by_default;
        self.add_with_compression(path, data, compress)
    }

    /// Add a file, choosing compression explicitly. Files whose choice differs
    /// from the archive default get the per-file toggle bit.
    pub fn add_with_compression(
        &mut self,
        path: &str,
        data: impl Into<Vec<u8>>,
        compress: bool,
    ) -> Result<()> {
        let (folder, name) = split_path(path);
        let folder = folder.replace('/', "\\").to_ascii_lowercase();
        let name = name.to_ascii_lowercase();
        if name.is_empty() || name.contains('\0') || folder.contains('\0') {
            return Err(Error::InvalidName(path.to_owned()));
        }
        if folder.len() > 254 || name.len() > 254 {
            return Err(Error::InvalidName(path.to_owned()));
        }
        self.files.push(PendingFile {
            folder,
            name,
            data: data.into(),
            compress,
        });
        Ok(())
    }

    /// Serialize the archive.
    pub fn write_to_vec(&self) -> Result<Vec<u8>> {
        // Group files by folder, sorted by hash.
        let mut folders: Vec<FolderGroup> = Vec::new();
        let mut seen = HashSet::new();
        let mut order: Vec<(u64, u64, &PendingFile)> = self
            .files
            .iter()
            .map(|f| (hash_folder(&f.folder), hash_file(&f.name), f))
            .collect();
        order.sort_by_key(|&(fh, nh, _)| (fh, nh));
        for (fh, nh, f) in order {
            if !seen.insert((fh, nh)) {
                return Err(Error::InvalidName(format!(
                    "duplicate or colliding path {}\\{}",
                    f.folder, f.name
                )));
            }
            match folders.last_mut() {
                Some(g) if g.hash == fh => {
                    if g.name != f.folder {
                        return Err(Error::InvalidName(format!(
                            "folder hash collision: {} / {}",
                            g.name, f.folder
                        )));
                    }
                    g.files.push((nh, f));
                }
                _ => folders.push(FolderGroup {
                    hash: fh,
                    name: f.folder.as_str(),
                    files: vec![(nh, f)],
                }),
            }
        }

        let mut flags = 0u32;
        if self.include_directory_names {
            flags |= ArchiveFlags::INCLUDE_DIRECTORY_NAMES;
        }
        if self.include_file_names {
            flags |= ArchiveFlags::INCLUDE_FILE_NAMES;
        }
        if self.compressed_by_default {
            flags |= ArchiveFlags::COMPRESSED;
        }
        if self.embed_file_names {
            flags |= ArchiveFlags::EMBED_FILE_NAMES;
        }

        let folder_record_size = match self.version {
            Version::V104 => 16,
            Version::V105 => 24,
        };
        let total_folder_name_length: usize = if self.include_directory_names {
            folders.iter().map(|g| g.name.len() + 1).sum()
        } else {
            0
        };
        let total_file_name_length: usize = if self.include_file_names {
            self.files.iter().map(|f| f.name.len() + 1).sum()
        } else {
            0
        };
        let dir_name_bytes = if self.include_directory_names {
            total_folder_name_length + folders.len()
        } else {
            0
        };
        let records_start = HEADER_SIZE + folders.len() * folder_record_size;
        let names_start = records_start + dir_name_bytes + self.files.len() * 16;
        let data_start = names_start + total_file_name_length;

        // Encode every file's data blob up front so record sizes are known.
        let mut blobs = Vec::with_capacity(self.files.len());
        for g in &folders {
            for (_, f) in &g.files {
                let mut blob = Vec::new();
                if self.embed_file_names {
                    let full = if f.folder.is_empty() {
                        f.name.clone()
                    } else {
                        format!("{}\\{}", f.folder, f.name)
                    };
                    let len =
                        u8::try_from(full.len()).map_err(|_| Error::InvalidName(full.clone()))?;
                    blob.push(len);
                    blob.extend_from_slice(full.as_bytes());
                }
                if f.compress {
                    let len = u32::try_from(f.data.len()).map_err(|_| too_large())?;
                    blob.extend_from_slice(&len.to_le_bytes());
                    blob.extend_from_slice(&codec::compress(self.version, &f.data)?);
                } else {
                    blob.extend_from_slice(&f.data);
                }
                blobs.push((blob, f.compress != self.compressed_by_default));
            }
        }

        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        let version_num: u32 = match self.version {
            Version::V104 => 104,
            Version::V105 => 105,
        };
        for v in [
            version_num,
            HEADER_SIZE as u32,
            flags,
            to_u32(folders.len())?,
            to_u32(self.files.len())?,
            to_u32(total_folder_name_length)?,
            to_u32(total_file_name_length)?,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.file_flags.0.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        // Folder records. The stored offset points at the folder's file
        // record block *plus* total_file_name_length (format quirk).
        let mut block_pos = records_start;
        for g in &folders {
            let offset = block_pos + total_file_name_length;
            out.extend_from_slice(&g.hash.to_le_bytes());
            out.extend_from_slice(&to_u32(g.files.len())?.to_le_bytes());
            match self.version {
                Version::V104 => out.extend_from_slice(&to_u32(offset)?.to_le_bytes()),
                Version::V105 => {
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(&(offset as u64).to_le_bytes());
                }
            }
            if self.include_directory_names {
                block_pos += g.name.len() + 2;
            }
            block_pos += g.files.len() * 16;
        }

        // File record blocks.
        let mut data_pos = data_start;
        let mut blob_iter = blobs.iter();
        for g in &folders {
            if self.include_directory_names {
                out.push((g.name.len() + 1) as u8);
                out.extend_from_slice(g.name.as_bytes());
                out.push(0);
            }
            for (hash, _) in &g.files {
                let (blob, toggle) = blob_iter
                    .next()
                    .ok_or_else(|| Error::Corrupt("writer blob mismatch".into()))?;
                let mut size = to_u32(blob.len())?;
                if size & 0xC000_0000 != 0 {
                    return Err(too_large());
                }
                if *toggle {
                    size |= COMPRESSION_TOGGLE;
                }
                out.extend_from_slice(&hash.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&to_u32(data_pos)?.to_le_bytes());
                data_pos += blob.len();
            }
        }

        if self.include_file_names {
            for g in &folders {
                for (_, f) in &g.files {
                    out.extend_from_slice(f.name.as_bytes());
                    out.push(0);
                }
            }
        }
        debug_assert_eq!(out.len(), data_start);
        for (blob, _) in &blobs {
            out.extend_from_slice(blob);
        }
        Ok(out)
    }
}

fn too_large() -> Error {
    Error::InvalidName("archive or file exceeds format size limits".into())
}

fn to_u32(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| too_large())
}
