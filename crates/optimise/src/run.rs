//! Whole-VFS optimisation into a cache archive.

use std::fmt::Write as _;
use std::path::Path;

use rayon::prelude::*;
use sky_bsa::{ArchiveWriter, FileFlags, Version};
use sky_vfs::Vfs;

use crate::texture::{Decision, Options, SkipReason, optimise_texture};

/// Errors from a whole-VFS run.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("archive: {0}")]
    Bsa(#[from] sky_bsa::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Decision for one path.
#[derive(Debug, Clone)]
pub struct FileResult {
    pub path: String,
    pub decision: Decision,
}

/// Per-file decisions of a run plus aggregate statistics.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub files: Vec<FileResult>,
}

/// Aggregate numbers of a [`Report`].
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub converted: usize,
    pub already_compressed: usize,
    pub skipped_quality: usize,
    pub skipped_other: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// PSNR (dB) quantiles of converted files, infinities clamped to 99: min, p10, median, mean.
    pub psnr_min: f64,
    pub psnr_p10: f64,
    pub psnr_median: f64,
    pub psnr_mean: f64,
}

impl Report {
    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            converted: 0,
            already_compressed: 0,
            skipped_quality: 0,
            skipped_other: 0,
            bytes_before: 0,
            bytes_after: 0,
            psnr_min: 0.0,
            psnr_p10: 0.0,
            psnr_median: 0.0,
            psnr_mean: 0.0,
        };
        let mut psnrs = Vec::new();
        for f in &self.files {
            match &f.decision {
                Decision::Converted {
                    psnr,
                    before,
                    after,
                    ..
                } => {
                    s.converted += 1;
                    s.bytes_before += before;
                    s.bytes_after += after;
                    psnrs.push(psnr.min(99.0));
                }
                Decision::Skipped(SkipReason::NotUncompressedColour(_)) => {
                    s.already_compressed += 1;
                }
                Decision::Skipped(SkipReason::BelowThreshold { .. }) => s.skipped_quality += 1,
                Decision::Skipped(_) => s.skipped_other += 1,
            }
        }
        psnrs.sort_by(f64::total_cmp);
        if !psnrs.is_empty() {
            s.psnr_min = psnrs[0];
            s.psnr_p10 = psnrs[psnrs.len() / 10];
            s.psnr_median = psnrs[psnrs.len() / 2];
            s.psnr_mean = psnrs.iter().sum::<f64>() / psnrs.len() as f64;
        }
        s
    }

    /// Tab-separated per-file decisions.
    pub fn to_tsv(&self) -> String {
        let mut out = String::from("path\tdecision\tdetail\n");
        for f in &self.files {
            let (d, detail) = match &f.decision {
                Decision::Converted {
                    from,
                    to,
                    psnr,
                    before,
                    after,
                } => (
                    "converted",
                    format!("{from:?}->{to:?} psnr={psnr:.2} {before}->{after}"),
                ),
                Decision::Skipped(r) => ("skipped", format!("{r:?}")),
            };
            let _ = writeln!(out, "{}\t{d}\t{detail}", f.path);
        }
        out
    }
}

/// Cache archive under construction.
pub struct Run {
    pub report: Report,
    archive: ArchiveWriter,
}

impl Run {
    /// Number of files that will be stored in the cache archive.
    pub fn converted_count(&self) -> usize {
        self.report
            .files
            .iter()
            .filter(|f| matches!(f.decision, Decision::Converted { .. }))
            .count()
    }

    /// Serialise the archive.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        Ok(self.archive.write_to_vec()?)
    }

    /// Write the archive to `path`.
    pub fn write(&self, path: &Path) -> Result<(), Error> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }
}

/// Optimise every `textures/**.dds` reachable through `vfs` (at most `limit` files when given).
/// Paths are stored as the VFS reports them (lowercase, `/`); BSA lookup is case-insensitive,
/// so the engine still resolves them.
/// Source files are never touched; converted files are collected into a new BSA v105.
pub fn optimise_vfs(vfs: &Vfs, opts: &Options, limit: Option<usize>) -> Result<Run, Error> {
    let mut paths: Vec<&str> = vfs
        .list("textures/")
        .filter(|p| p.ends_with(".dds"))
        .collect();
    paths.sort_unstable();
    if let Some(n) = limit {
        paths.truncate(n);
    }
    let results: Vec<(String, Decision, Option<Vec<u8>>)> = paths
        .par_iter()
        .map(|&p| match vfs.read(p) {
            Ok(bytes) => {
                let o = optimise_texture(&bytes, p, opts);
                (p.to_owned(), o.decision, o.data)
            }
            Err(e) => (
                p.to_owned(),
                Decision::Skipped(SkipReason::Unreadable(e.to_string())),
                None,
            ),
        })
        .collect();

    let mut archive = ArchiveWriter::new(Version::V105)
        .compressed_by_default(false)
        .file_flags(FileFlags(FileFlags::TEXTURES));
    let mut report = Report::default();
    for (path, decision, data) in results {
        if let Some(d) = data {
            archive.add(&path, d)?;
        }
        report.files.push(FileResult { path, decision });
    }
    Ok(Run { report, archive })
}
