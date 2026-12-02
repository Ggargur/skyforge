use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::Parser;
use sky_optimise::{Options, optimise_vfs};
use sky_vfs::Vfs;

/// Recompress uncompressed textures into a cache BSA. Inputs are never modified.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Archive to mount (repeat; later ones override earlier ones).
    #[arg(short, long = "archive")]
    archives: Vec<PathBuf>,
    /// Loose-file directory to mount above the archives (repeat).
    #[arg(short, long = "loose")]
    loose: Vec<PathBuf>,
    /// Output cache archive.
    #[arg(short, long, default_value = "Skyforge - Optimised.bsa")]
    out: PathBuf,
    /// Write per-file decisions to this TSV file.
    #[arg(long)]
    report: Option<PathBuf>,
    /// Only process the first N textures (sorted by path).
    #[arg(long)]
    limit: Option<usize>,
    /// Minimum PSNR in dB for BC1 results.
    #[arg(long, default_value_t = 36.0)]
    bc1_psnr: f64,
    /// Minimum PSNR in dB for BC7 results.
    #[arg(long, default_value_t = 40.0)]
    bc7_psnr: f64,
    /// BC7 effort, 0 (fast) to 6 (slow).
    #[arg(long, default_value_t = 1)]
    bc7_level: u32,
    /// Use BC7 for opaque colour maps instead of trying BC1 first.
    #[arg(long)]
    prefer_bc7: bool,
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let mut b = Vfs::builder().archives(&cli.archives);
    for l in &cli.loose {
        b = b.loose_dir(l);
    }
    let vfs = b.build()?;
    let opts = Options {
        bc1_psnr: cli.bc1_psnr,
        bc7_psnr: cli.bc7_psnr,
        bc7_level: cli.bc7_level,
        prefer_bc7: cli.prefer_bc7,
        ..Options::default()
    };
    let t = Instant::now();
    let run = optimise_vfs(&vfs, &opts, cli.limit)?;
    let s = run.report.summary();
    if run.converted_count() > 0 {
        run.write(&cli.out)?;
    }
    if let Some(p) = &cli.report {
        std::fs::write(p, run.report.to_tsv())?;
    }
    let saved = s.bytes_before.saturating_sub(s.bytes_after);
    println!(
        "converted {} | already compressed {} | kept (quality) {} | kept (other) {}",
        s.converted, s.already_compressed, s.skipped_quality, s.skipped_other
    );
    println!(
        "bytes {} -> {} (saved {} = {:.1}%)",
        s.bytes_before,
        s.bytes_after,
        saved,
        100.0 * saved as f64 / s.bytes_before.max(1) as f64
    );
    println!(
        "PSNR dB: min {:.1} p10 {:.1} median {:.1} mean {:.1}",
        s.psnr_min, s.psnr_p10, s.psnr_median, s.psnr_mean
    );
    println!("time {:.1}s", t.elapsed().as_secs_f64());
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
