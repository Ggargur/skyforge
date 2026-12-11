//! Starting Skyforge on an instance.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::instance::Instance;

/// Environment variable naming the Skyforge binary to launch when the
/// instance does not set one.
pub const VIEWER_ENV: &str = "SKYFORGE_VIEWER";
/// The Skyforge binary's name without the platform suffix.
pub const VIEWER_NAME: &str = "skyforge-viewer";

/// The program `launch` runs: the instance's `launch.executable`; else
/// [`VIEWER_ENV`]; else `skyforge-viewer` next to `launcher_dir` if it is
/// there; else `skyforge-viewer` from `PATH`.
pub fn viewer_program(instance: &Instance, launcher_dir: Option<&Path>) -> PathBuf {
    if let Some(exe) = &instance.config().launch.executable {
        return exe.clone();
    }
    if let Some(exe) = std::env::var_os(VIEWER_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(exe);
    }
    let file = format!("{VIEWER_NAME}{}", std::env::consts::EXE_SUFFIX);
    launcher_dir
        .map(|d| d.join(&file))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(file))
}

/// The command that starts `program` on `instance` and profile `profile`:
/// `--instance <folder> --profile <profile>`, the instance's launch
/// arguments, then `extra`; the instance's environment variables; run in
/// the instance folder.
pub fn launch_command(
    instance: &Instance,
    profile: &str,
    program: &Path,
    extra: &[String],
) -> Command {
    let opts = &instance.config().launch;
    let mut cmd = Command::new(program);
    cmd.arg("--instance")
        .arg(instance.dir())
        .arg("--profile")
        .arg(profile)
        .args(&opts.args)
        .args(extra)
        .envs(&opts.env)
        .current_dir(instance.dir());
    cmd
}

/// A command as one line, for `--dry-run` and logs.
pub fn describe(cmd: &Command) -> String {
    let quote = |s: &std::ffi::OsStr| {
        let s = s.to_string_lossy();
        if s.is_empty() || s.contains([' ', '"', '\'']) {
            format!("{s:?}")
        } else {
            s.into_owned()
        }
    };
    let mut parts: Vec<String> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some(format!("{}={}", k.to_string_lossy(), quote(v?))))
        .collect();
    parts.push(quote(cmd.get_program()));
    parts.extend(cmd.get_args().map(quote));
    parts.join(" ")
}
