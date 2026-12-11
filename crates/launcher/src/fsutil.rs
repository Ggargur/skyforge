//! File helpers: atomic writes, recursive copies, names that are valid
//! folder names everywhere.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result, io};

/// Longest name accepted for instances, profiles and mods.
pub const MAX_NAME_LEN: usize = 128;

/// Checks that `name` can be a folder name on Linux and Windows alike:
/// not empty, no path separators or characters Windows rejects, no
/// leading or trailing space, no trailing dot, not a reserved device name,
/// and not starting with `.` (hidden and temporary folders).
pub fn validate_name(name: &str) -> Result<()> {
    let bad = |reason| {
        Err(Error::InvalidName {
            name: name.to_owned(),
            reason,
        })
    };
    if name.is_empty() {
        return bad("empty");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return bad("longer than 128 characters");
    }
    if name.starts_with('.') {
        return bad("starts with '.'");
    }
    if name.starts_with(' ') || name.ends_with(' ') || name.ends_with('.') {
        return bad("leading or trailing space, or trailing '.'");
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }) {
        return bad("contains one of < > : \" / \\ | ? * or a control character");
    }
    if is_device_name(name) {
        return bad("reserved device name on Windows");
    }
    Ok(())
}

/// Whether Windows opens a device for a file of this name (`CON`,
/// `aux.txt`, `com1`, ...) instead of a file.
pub(crate) fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

/// A name for a temporary sibling of `path`, unique in this process.
pub fn temp_sibling(path: &Path, tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{tag}-{}-{n}", std::process::id()))
}

/// Writes `bytes` to `path` atomically: a temporary file in the same
/// folder is written, flushed to disk and renamed over `path`, so readers
/// see the old or the new contents, never a partial file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let tmp = temp_sibling(path, "tmp");
    let result = (|| {
        let mut f = fs::File::create(&tmp).map_err(io(&tmp))?;
        f.write_all(bytes).map_err(io(&tmp))?;
        f.sync_all().map_err(io(&tmp))?;
        drop(f);
        fs::rename(&tmp, path).map_err(io(path))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Copies the tree at `from` into `to` (created). Links to files are
/// copied as files; links to directories are skipped (they could loop).
/// Returns the number of files copied.
pub fn copy_dir(from: &Path, to: &Path) -> Result<usize> {
    copy_dir_with(from, to, &mut || {})
}

/// [`copy_dir`], calling `copied` after each file.
pub fn copy_dir_with(from: &Path, to: &Path, copied: &mut dyn FnMut()) -> Result<usize> {
    fs::create_dir_all(to).map_err(io(to))?;
    let mut count = 0;
    for e in fs::read_dir(from).map_err(io(from))? {
        let e = e.map_err(io(from))?;
        let src = e.path();
        let dst = to.join(e.file_name());
        let ft = e.file_type().map_err(io(&src))?;
        if ft.is_dir() {
            count += copy_dir_with(&src, &dst, copied)?;
        } else if ft.is_file() || fs::metadata(&src).is_ok_and(|m| m.is_file()) {
            fs::copy(&src, &dst).map_err(io(&src))?;
            count += 1;
            copied();
        }
    }
    Ok(count)
}

/// Files in the tree at `dir`, counted as [`copy_dir`] copies them
/// (links to directories are not followed). An unreadable folder counts
/// as empty.
pub fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(std::result::Result::ok)
                .map(|e| match e.file_type() {
                    Ok(ft) if ft.is_dir() => count_files(&e.path()),
                    Ok(ft) if ft.is_file() => 1,
                    _ => usize::from(fs::metadata(e.path()).is_ok_and(|m| m.is_file())),
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Whether `dir` holds an entry named `name`, ignoring ASCII case (folder
/// names must not collide on case-insensitive file systems). Returns the
/// real name. ASCII case, as profiles match mod and plugin names, so the
/// two never disagree on whether names are the same.
pub fn find_ignoring_case(dir: &Path, name: &str) -> Option<String> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(std::result::Result::ok)
        .find_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.eq_ignore_ascii_case(name).then_some(n)
        })
}

/// `path` made absolute against the current folder, so a path typed
/// relative to where a command ran still names the same place when it is
/// saved or used from elsewhere. Left as it is if the current folder is
/// unknown.
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Sorted names of the visible subfolders of `dir` (names starting with
/// `.` are temporary or hidden). A missing `dir` has none.
pub fn subdirs(dir: &Path) -> Result<Vec<String>> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(dir)(e)),
    };
    let mut out: Vec<String> = rd
        .filter_map(std::result::Result::ok)
        .filter(|e| fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_valid_everywhere_pass() {
        for n in [
            "Main",
            "My Modlist 2",
            "SkyUI_5_2_SE",
            "Läns (beta)",
            "con2",
            "COM",
        ] {
            assert!(validate_name(n).is_ok(), "{n}");
        }
    }

    #[test]
    fn names_that_break_a_platform_fail() {
        for n in [
            "", ".hidden", "a/b", "a\\b", "C:", "what?", "a*", "end.", " lead", "trail ", "CON",
            "nul.txt", "com1", "LPT9", "tab\t",
        ] {
            assert!(validate_name(n).is_err(), "{n:?}");
        }
        assert!(validate_name(&"x".repeat(129)).is_err());
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temporaries() {
        let t = tempfile::tempdir().expect("tmp");
        let p = t.path().join("sub/f.toml");
        atomic_write(&p, b"one").expect("write");
        atomic_write(&p, b"two").expect("write");
        assert_eq!(fs::read(&p).expect("read"), b"two");
        let names: Vec<_> = fs::read_dir(p.parent().expect("parent"))
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["f.toml"]);
    }

    #[test]
    fn copy_dir_copies_the_tree() {
        let t = tempfile::tempdir().expect("tmp");
        let a = t.path().join("a");
        fs::create_dir_all(a.join("x/y")).expect("mkdir");
        fs::write(a.join("x/y/f"), b"f").expect("write");
        fs::write(a.join("g"), b"g").expect("write");
        assert_eq!(copy_dir(&a, &t.path().join("b")).expect("copy"), 2);
        assert_eq!(fs::read(t.path().join("b/x/y/f")).expect("read"), b"f");
    }
}
