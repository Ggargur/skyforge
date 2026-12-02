/// Normalize a resource path: lowercase, `\` -> `/`, repeated and leading
/// separators removed, and a leading `data/` component stripped. A trailing
/// `/` is preserved (folder prefixes).
pub fn normalize_path(path: &str) -> String {
    let lower = path.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut prev_sep = true; // swallows leading separators
    for c in lower.chars() {
        if c == '\\' || c == '/' {
            if !prev_sep {
                out.push('/');
            }
            prev_sep = true;
        } else {
            out.push(c);
            prev_sep = false;
        }
    }
    match out.strip_prefix("data/") {
        Some(rest) => rest.to_owned(),
        None => out,
    }
}
