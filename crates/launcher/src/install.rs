//! Installing a mod from a folder or a zip archive into an instance.

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result, io};
use crate::fsutil::{
    copy_dir_with, count_files, find_ignoring_case, is_device_name, temp_sibling, validate_name,
};
use crate::instance::Instance;

/// Top-level folders a mod's data has (any of them marks a data root).
const DATA_DIRS: &[&str] = &[
    "meshes",
    "textures",
    "scripts",
    "interface",
    "sound",
    "music",
    "seq",
    "strings",
    "skse",
    "video",
    "shadersfx",
    "lodsettings",
    "grass",
    "materials",
    "lightingtemplates",
    "dialogueviews",
    "facegen",
    "terrain",
    "lod",
    "source",
    "calientetools",
    "netscriptframework",
    "tools",
];

/// Top-level file extensions a mod's data has.
const DATA_EXTS: &[&str] = &["esp", "esm", "esl", "bsa"];

/// How [`install`] behaves.
#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    /// Mod name; default: the folder name or the archive's file stem.
    pub name: Option<String>,
    /// Replace a mod of the same name instead of failing.
    pub replace: bool,
    /// Install a mod that has a FOMOD installer as it is, without running
    /// the installer.
    pub ignore_fomod: bool,
}

/// The step [`install_with_progress`] is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStep {
    /// Extracting the archive's entries.
    Extracting,
    /// Copying a folder's files.
    Copying,
}

/// How far [`install_with_progress`] has got: `done` of `total` entries
/// (archive entries when extracting, files when copying).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallProgress {
    /// What it is doing.
    pub step: InstallStep,
    /// Entries done.
    pub done: usize,
    /// Entries in all.
    pub total: usize,
}

/// What [`install`] did.
#[derive(Debug, Clone)]
pub struct Installed {
    /// The mod's name (its folder in the mods folder).
    pub name: String,
    /// Files installed.
    pub files: usize,
    /// Plugins at the mod's top level.
    pub plugins: Vec<String>,
    /// The mod's data was found below the top of the source (this
    /// relative folder), e.g. `Data` or a single wrapping folder.
    pub data_root: PathBuf,
}

fn looks_like_data(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.filter_map(std::result::Result::ok).any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let p = e.path();
        if p.is_dir() {
            DATA_DIRS.contains(&name.as_str())
        } else {
            Path::new(&name)
                .extension()
                .is_some_and(|x| DATA_EXTS.contains(&x.to_string_lossy().as_ref()))
        }
    })
}

/// Where a mod's data starts below `top`: `top` itself when it looks like
/// a Data folder; else a `Data` subfolder; else the only subfolder (mods
/// are often packed inside one folder). Up to four levels deep.
pub fn find_data_root(top: &Path) -> PathBuf {
    let mut root = top.to_path_buf();
    for _ in 0..4 {
        if looks_like_data(&root) {
            break;
        }
        if let Some(d) = find_ignoring_case(&root, "data").filter(|d| root.join(d).is_dir()) {
            root = root.join(d);
            continue;
        }
        let dirs: Vec<PathBuf> = fs::read_dir(&root)
            .map(|rd| {
                rd.filter_map(std::result::Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        match dirs.as_slice() {
            [only]
                if !only
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("fomod")) =>
            {
                root = only.clone();
            }
            _ => break,
        }
    }
    root
}

fn has_fomod(top: &Path, data_root: &Path) -> bool {
    let mut dir = Some(data_root);
    while let Some(d) = dir {
        if let Some(f) = find_ignoring_case(d, "fomod")
            && find_ignoring_case(&d.join(&f), "ModuleConfig.xml").is_some()
        {
            return true;
        }
        if d == top {
            break;
        }
        dir = d.parent();
    }
    false
}

/// The name a mod installed from `source` gets when none is given: a
/// folder's name, or a file's name without its extension.
pub fn default_name(source: &Path) -> String {
    let n = if source.is_dir() {
        source.file_name()
    } else {
        source.file_stem()
    };
    n.map(|n| n.to_string_lossy().trim().to_owned())
        .unwrap_or_default()
}

/// A zip entry name as a safe relative path: `\` and `/` separate, and
/// absolute paths, drive letters and `..` are refused. With `windows`,
/// parts Windows would not create as named are refused too: device names
/// (`CON`, `aux.txt`), which open the device, and names ending in `.` or a
/// space, which lose that ending and could merge with another entry.
fn safe_relative(name: &str, windows: bool) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains(':') => return None,
            p if windows && (is_device_name(p) || p.ends_with(['.', ' '])) => return None,
            p => out.push(p),
        }
    }
    // Each part must be a plain name on this platform too.
    out.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(out)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Extracts the zip at `archive` into the (new) folder `to`. Returns the
/// number of files.
///
/// Entries are streamed to disk, never held in memory, and an entry that
/// decompresses to more than its declared size is refused (a zip bomb
/// cannot grow past what the archive's directory says).
pub fn extract_zip(archive: &Path, to: &Path) -> Result<usize> {
    extract_zip_with(archive, to, &mut |_| {})
}

/// [`extract_zip`], calling `progress` after each entry with the
/// entries done and in all.
fn extract_zip_with(
    archive: &Path,
    to: &Path,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<usize> {
    let bad = |m: String| Error::Install(format!("{}: {m}", archive.display()));
    let file = fs::File::open(archive).map_err(io(archive))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
    fs::create_dir_all(to).map_err(io(to))?;
    let mut count = 0;
    let total = zip.len();
    for i in 0..total {
        progress(InstallProgress {
            step: InstallStep::Extracting,
            done: i,
            total,
        });
        let mut entry = zip.by_index(i).map_err(|e| bad(e.to_string()))?;
        let raw = String::from_utf8_lossy(entry.name_raw()).into_owned();
        let name = entry.name().map_or(raw, |n| n.into_owned());
        if entry.is_symlink() {
            continue;
        }
        let Some(rel) = safe_relative(&name, cfg!(windows)) else {
            return Err(bad(format!("unsafe path {name:?} in the archive")));
        };
        let dst = to.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&dst).map_err(io(&dst))?;
            continue;
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let declared = entry.size();
        let mut out = std::io::BufWriter::new(fs::File::create(&dst).map_err(io(&dst))?);
        let mut limited = (&mut entry).take(declared.saturating_add(1));
        let written = std::io::copy(&mut limited, &mut out)
            .map_err(|e| bad(format!("{name} -> {}: {e}", dst.display())))?;
        if written > declared {
            return Err(bad(format!(
                "{name} holds more than its declared {declared} bytes"
            )));
        }
        out.flush().map_err(io(&dst))?;
        count += 1;
    }
    Ok(count)
}

/// Uninstalls mod `name` from `instance`: its folder is deleted and every
/// profile stops listing it. The folder is moved aside first, so a
/// failure midway leaves no half mod under its name.
pub fn uninstall(instance: &Instance, name: &str) -> Result<()> {
    validate_name(name)?;
    let mods = instance.mods_dir();
    let real = find_ignoring_case(&mods, name)
        .filter(|r| mods.join(r).is_dir())
        .ok_or_else(|| Error::NoMod(name.to_owned()))?;
    let dir = mods.join(&real);
    let aside = temp_sibling(&dir, "removed");
    fs::rename(&dir, &aside).map_err(io(&dir))?;
    let removed = fs::remove_dir_all(&aside).map_err(io(&aside));
    for p in instance.profiles()? {
        let mut profile = instance.profile(Some(&p))?;
        let before = profile.config().mods.len();
        profile
            .config_mut()
            .mods
            .retain(|m| !m.name.eq_ignore_ascii_case(&real));
        if profile.config().mods.len() != before {
            profile.save()?;
        }
    }
    removed
}

fn top_level_plugins(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(std::result::Result::ok)
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| {
                    Path::new(n).extension().is_some_and(|x| {
                        let x = x.to_string_lossy().to_lowercase();
                        matches!(x.as_str(), "esp" | "esm" | "esl")
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// Installs the folder or `.zip` archive at `source` as a mod of
/// `instance`. The mod is staged next to the mods folder's entries and
/// renamed into place, so a failed install leaves nothing behind. Profiles
/// are not changed: see [`add_to_profiles`](crate::add_to_profiles).
pub fn install(instance: &Instance, source: &Path, opts: &InstallOptions) -> Result<Installed> {
    install_with_progress(instance, source, opts, &mut |_| {})
}

/// [`install`], reporting how far it has got to `progress` (from the
/// thread it runs on), for a progress bar.
pub fn install_with_progress(
    instance: &Instance,
    source: &Path,
    opts: &InstallOptions,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<Installed> {
    let name = opts.name.clone().unwrap_or_else(|| default_name(source));
    validate_name(&name)?;
    let mods = instance.mods_dir();
    fs::create_dir_all(&mods).map_err(io(&mods))?;
    let existing = find_ignoring_case(&mods, &name);
    if existing.is_some() && !opts.replace {
        return Err(Error::ModExists(name));
    }
    let target = mods.join(existing.as_deref().unwrap_or(&name));
    let staging = temp_sibling(&target, "install");
    let result = (|| {
        let (top, data_root) = if source.is_dir() {
            let root = find_data_root(source);
            (source.to_path_buf(), root)
        } else if source
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            let raw = staging.join("raw");
            extract_zip_with(source, &raw, progress)?;
            let root = find_data_root(&raw);
            (raw, root)
        } else if source.exists() {
            return Err(Error::Install(format!(
                "{}: only folders and .zip archives can be installed so far",
                source.display()
            )));
        } else {
            return Err(Error::Install(format!(
                "{} does not exist",
                source.display()
            )));
        };
        if !opts.ignore_fomod && has_fomod(&top, &data_root) {
            return Err(Error::Install(format!(
                "{} has a FOMOD installer, which is not supported yet; \
                 install a prepared folder, or pass ignore-fomod to install it as it is",
                source.display()
            )));
        }
        let content = staging.join("content");
        let files = if data_root.starts_with(&staging) {
            fs::rename(&data_root, &content).map_err(io(&data_root))?;
            count_files(&content)
        } else {
            let total = count_files(&data_root);
            let mut done = 0;
            progress(InstallProgress {
                step: InstallStep::Copying,
                done,
                total,
            });
            copy_dir_with(&data_root, &content, &mut || {
                done += 1;
                progress(InstallProgress {
                    step: InstallStep::Copying,
                    done,
                    total,
                });
            })?
        };
        let plugins = top_level_plugins(&content);
        if target.exists() {
            let old = temp_sibling(&target, "old");
            fs::rename(&target, &old).map_err(io(&target))?;
            if let Err(e) = fs::rename(&content, &target) {
                // Put the old mod back, or it would vanish from the mods
                // folder and the next profile sync would drop it.
                let _ = fs::rename(&old, &target);
                return Err(io(&target)(e));
            }
            let _ = fs::remove_dir_all(&old);
        } else {
            fs::rename(&content, &target).map_err(io(&target))?;
        }
        Ok(Installed {
            name: name.clone(),
            files,
            plugins,
            data_root: data_root
                .strip_prefix(&top)
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        })
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Lists a newly installed mod in every profile of `instance`, at the top
/// priority: enabled, with its plugins enabled, in profile `enable_in`
/// (if any), disabled in the others. A mod already listed keeps its place.
pub fn add_to_profiles(
    instance: &Instance,
    installed: &Installed,
    enable_in: Option<&str>,
) -> Result<()> {
    let enable_in = match enable_in {
        Some(p) => Some(instance.profile(Some(p))?.name().to_owned()),
        None => None,
    };
    for name in instance.profiles()? {
        let mut profile = instance.profile(Some(&name))?;
        let enable = enable_in.as_deref() == Some(profile.name());
        let listed = profile
            .config()
            .mods
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(&installed.name));
        if !listed || enable {
            profile.add_mod(&installed.name, enable);
        }
        if enable {
            for p in &installed.plugins {
                profile.set_plugin_enabled(p, true);
            }
        }
        profile.save()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_names_outside_the_target_are_refused() {
        assert_eq!(
            safe_relative("meshes\\a.nif", false),
            Some(PathBuf::from("meshes").join("a.nif"))
        );
        assert_eq!(
            safe_relative("./x//y/", false),
            Some(PathBuf::from("x").join("y"))
        );
        for bad in ["../x", "a/../../x", "C:\\x", "/", ""] {
            assert_eq!(safe_relative(bad, false), None, "{bad}");
        }
        // A leading separator is dropped, not followed to the root.
        assert_eq!(
            safe_relative("/etc/passwd", false),
            Some(PathBuf::from("etc").join("passwd"))
        );
    }

    #[test]
    fn names_windows_would_change_are_refused_there() {
        for bad in [
            "CON",
            "meshes/aux.txt",
            "nul/x.dds",
            "COM1.nif",
            "a./b",
            "x/foo.",
            "dir /f",
        ] {
            assert_eq!(safe_relative(bad, true), None, "{bad}");
            assert!(safe_relative(bad, false).is_some(), "{bad}");
        }
        assert_eq!(
            safe_relative("console/con2.nif", true),
            Some(PathBuf::from("console").join("con2.nif"))
        );
    }
}
