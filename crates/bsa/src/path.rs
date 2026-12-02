//! Path normalization helpers.

/// Split `a\b\c.nif` (or `a/b/c.nif`) into (`a\b`, `c.nif`). Leading
/// separators are ignored; a bare name has an empty folder.
pub(crate) fn split_path(path: &str) -> (&str, &str) {
    let path = path.trim_start_matches(['/', '\\']);
    match path.rfind(['/', '\\']) {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

/// Normalize a user-supplied path to the form returned by `FileEntry::path`:
/// lowercase, `/` separators, no leading separator.
pub(crate) fn normalize(path: &str) -> String {
    path.trim_start_matches(['/', '\\'])
        .chars()
        .map(|c| {
            if c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paths() {
        assert_eq!(split_path("a\\b\\c.nif"), ("a\\b", "c.nif"));
        assert_eq!(split_path("/a/b/c.nif"), ("a/b", "c.nif"));
        assert_eq!(split_path("c.nif"), ("", "c.nif"));
    }

    #[test]
    fn normalizes() {
        assert_eq!(normalize("\\Meshes\\Foo/BAR.nif"), "meshes/foo/bar.nif");
    }
}
