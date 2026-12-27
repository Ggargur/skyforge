//! `skyforge-ctl`, the command line over the viewer's console socket.

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let out = &mut std::io::stdout().lock();
    match sky_ctl::execute(sky_ctl::Cli::parse(), out).and_then(|()| Ok(out.flush()?)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}
