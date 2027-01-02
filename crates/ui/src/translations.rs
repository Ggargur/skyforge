//! The game's `$` strings: the menus' text keys (`$Carry Weight`) and
//! what they read in the player's language.
//!
//! Scaleform hands any text that starts with `$` to the game's
//! translator before showing it; the game looks the text up in its
//! translation tables. A table is a UTF-16 LE text file (with a byte
//! order mark), one entry a line: the key (with its `$`), a tab, the
//! text.
//!
//! # Files
//!
//! - The base game's `Interface/Translate_<LANGUAGE>.txt` (where SSE
//!   keeps it, in `Skyrim - Interface.bsa`).
//! - Mods' `Interface/Translations/<name>_<LANGUAGE>.txt` (SkyUI and the
//!   menus built on it): first those named after a plugin, in load order,
//!   then the others by name.
//!
//! A later file's entry replaces an earlier one's. TODO(unverified): the
//! order the original reads the mods' files in. The language is the game
//! INI's `sLanguage` ([`language_from_ini`]), `ENGLISH` without one.
//!
//! # Parameters
//!
//! SkyUI's files hold keys with `{}` in them: `$SKI_INFO2{}` reads
//! `Version {}`. A text `$SKI_INFO2{5.2}` is looked up as `$SKI_INFO2{}`
//! and its `{}` filled with `5.2`, in order; a parameter that is itself a
//! `$` key is translated first. TODO(unverified): nesting deeper than
//! one parameter level is read the same way.
//!
//! # Bounds
//!
//! The files are mods' and so untrusted: a file is read up to
//! [`MAX_FILE`] bytes, at most [`MAX_FILES`] files and [`MAX_ENTRIES`]
//! entries in all, keys up to [`MAX_KEY`] and texts up to [`MAX_TEXT`]
//! characters; a translated text is at most [`MAX_OUTPUT`] characters.

use std::collections::HashMap;

use crate::assets::decode_text;

/// The largest translation file read, in bytes (vanilla's are under
/// 100 KiB).
pub const MAX_FILE: usize = 4 << 20;
/// Translation files read at most.
pub const MAX_FILES: usize = 512;
/// Entries kept at most, all files together.
pub const MAX_ENTRIES: usize = 200_000;
/// The longest key, in characters.
pub const MAX_KEY: usize = 1024;
/// The longest text of an entry, in characters.
pub const MAX_TEXT: usize = 8192;
/// The longest translated text, in characters.
pub const MAX_OUTPUT: usize = 16_384;
/// Parameters of one text at most.
const MAX_PARAMS: usize = 32;
/// How deep parameters are translated.
const MAX_DEPTH: usize = 4;

/// The language without an INI that names one.
pub const DEFAULT_LANGUAGE: &str = "ENGLISH";

/// The translation tables in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Translations {
    map: HashMap<String, String>,
}

impl Translations {
    /// Tables from one file's bytes.
    pub fn parse(bytes: &[u8]) -> Translations {
        let mut t = Translations::default();
        t.add_file(bytes);
        t
    }

    /// Adds the entries of one file (replacing those with the same key);
    /// returns how many it held. A file past [`MAX_FILE`] is read up to
    /// there.
    pub fn add_file(&mut self, bytes: &[u8]) -> usize {
        let bytes = &bytes[..bytes.len().min(MAX_FILE)];
        let text = decode(bytes);
        let mut n = 0;
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            let Some((key, value)) = line.split_once('\t') else {
                continue;
            };
            if self.insert(key, value) {
                n += 1;
            }
        }
        n
    }

    /// Sets `key` (which starts with `$`) to read `text`; false when the
    /// entry is refused (no `$`, too long, the tables full).
    pub fn insert(&mut self, key: &str, text: &str) -> bool {
        if !key.starts_with('$')
            || key.chars().count() > MAX_KEY
            || text.chars().count() > MAX_TEXT
            || (self.map.len() >= MAX_ENTRIES && !self.map.contains_key(key))
        {
            return false;
        }
        self.map.insert(key.to_string(), text.to_string());
        true
    }

    /// Adds `other`'s entries, replacing those with the same key.
    pub fn extend(&mut self, other: Translations) {
        for (k, v) in other.map {
            self.insert(&k, &v);
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The text of `key` as listed.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(String::as_str)
    }

    /// What `text` reads: None when it is no `$` key the tables have (it
    /// shows as it is). See the module docs for parameters.
    pub fn translate(&self, text: &str) -> Option<String> {
        self.translate_at(text, 0)
    }

    /// [`Translations::translate`], or `text` itself.
    pub fn text(&self, text: &str) -> String {
        self.translate(text).unwrap_or_else(|| text.to_string())
    }

    fn translate_at(&self, text: &str, depth: usize) -> Option<String> {
        if !text.starts_with('$') || depth > MAX_DEPTH {
            return None;
        }
        if let Some(v) = self.map.get(text) {
            return Some(v.clone());
        }
        let (key, params) = split_params(text)?;
        let value = self.map.get(&key)?;
        let mut out = String::new();
        let mut rest = value.as_str();
        let mut params = params.into_iter();
        while let Some(at) = rest.find("{}") {
            out.push_str(&rest[..at]);
            if let Some(p) = params.next() {
                match self.translate_at(p, depth + 1) {
                    Some(t) => out.push_str(&t),
                    None => out.push_str(p),
                }
            }
            rest = &rest[at + 2..];
            if out.chars().count() > MAX_OUTPUT {
                return None;
            }
        }
        out.push_str(rest);
        (out.chars().count() <= MAX_OUTPUT).then_some(out)
    }

    /// Static text of a movie (a text field's text as the movie holds it):
    /// plain text is translated when it starts with `$`, HTML text in each
    /// run between tags that does (the tags' own `$` values, the font
    /// names, are left alone). None when nothing changes.
    /// TODO(unverified): how Scaleform translates HTML text.
    pub fn translate_static(&self, text: &str, html: bool) -> Option<String> {
        if !html {
            return self.translate(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut changed = false;
        let mut rest = text;
        while !rest.is_empty() {
            if rest.starts_with('<') {
                let end = rest.find('>').map_or(rest.len(), |i| i + 1);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            let end = rest.find('<').unwrap_or(rest.len());
            let run = &rest[..end];
            match self.translate(&unescape_html(run)) {
                Some(t) => {
                    out.push_str(&escape_html(&t));
                    changed = true;
                }
                None => out.push_str(run),
            }
            rest = &rest[end..];
        }
        changed.then_some(out)
    }

    /// The tables of `files` (VFS paths, in order: a later one wins),
    /// read with `read`; missing files are skipped. At most
    /// [`MAX_FILES`].
    pub fn load(read: impl Fn(&str) -> Option<Vec<u8>>, files: &[String]) -> Translations {
        let mut t = Translations::default();
        for f in files.iter().take(MAX_FILES) {
            if let Some(b) = read(f) {
                t.add_file(&b);
            }
        }
        t
    }
}

/// Text in a translation file: [`decode_text`], and UTF-16 LE without a
/// byte order mark (a `$` then a zero byte).
fn decode(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == b'$' && b[1] == 0 {
        let mut with_bom = vec![0xff, 0xfe];
        with_bom.extend_from_slice(b);
        return decode_text(&with_bom);
    }
    decode_text(b)
}

/// `$Key{a}{b}` → (`$Key{}{}`, [`a`, `b`]); None without parameters.
fn split_params(text: &str) -> Option<(String, Vec<&str>)> {
    if !text.contains('{') {
        return None;
    }
    let mut key = String::with_capacity(text.len());
    let mut params = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' => {
                if depth == 0 {
                    start = i + 1;
                    key.push_str("{}");
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    params.push(&text[start..i]);
                    if params.len() > MAX_PARAMS {
                        return None;
                    }
                }
            }
            _ if depth == 0 => key.push(c),
            _ => {}
        }
    }
    (depth == 0 && !params.is_empty()).then_some((key, params))
}

fn unescape_html(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `sLanguage` of a game INI's text (any section, any case), upper case;
/// None when it sets none. Only letters, digits and `_` are taken, so it
/// is safe in a file name.
pub fn language_from_ini(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case("sLanguage") {
            continue;
        }
        let v: String = v
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(64)
            .collect();
        if !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            found = Some(v.to_ascii_uppercase());
        }
    }
    found
}

/// The translation files for `language`, in reading order (see the
/// module docs): the base game's, those named after `plugins` (load
/// order), then the other files of `listed` (VFS paths) in
/// `interface/translations/` for the language, by name. Lower-case VFS
/// paths.
pub fn translation_files<'a>(
    language: &str,
    plugins: &[&str],
    listed: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let lang = language.to_ascii_lowercase();
    let suffix = format!("_{lang}.txt");
    let mut out = vec![format!("interface/translate_{lang}.txt")];
    let listed: Vec<String> = listed
        .into_iter()
        .map(|p| p.replace('\\', "/").to_ascii_lowercase())
        .filter(|p| {
            p.strip_prefix("interface/translations/")
                .is_some_and(|name| !name.contains('/') && name.ends_with(&suffix))
        })
        .collect();
    for p in plugins {
        let stem = p
            .rsplit_once('.')
            .map_or(*p, |(s, _)| s)
            .to_ascii_lowercase();
        let path = format!("interface/translations/{stem}{suffix}");
        if listed.contains(&path) && !out.contains(&path) {
            out.push(path);
        }
    }
    let mut rest: Vec<String> = listed.into_iter().filter(|p| !out.contains(p)).collect();
    rest.sort();
    rest.dedup();
    out.extend(rest);
    out.truncate(MAX_FILES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as a translation file: UTF-16 LE with a byte order mark.
    fn utf16(text: &str) -> Vec<u8> {
        let mut b = vec![0xff, 0xfe];
        for u in text.encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        b
    }

    #[test]
    fn reads_tab_separated_utf16_entries() {
        let t = Translations::parse(&utf16(
            "$Carry Weight\tCarry Weight\r\n$Gold\tGold\r\nno key\tx\r\n$NoTab\r\n\r\n$Tabs\ta\tb\r\n",
        ));
        assert_eq!(t.len(), 3);
        assert_eq!(t.get("$Carry Weight"), Some("Carry Weight"));
        assert_eq!(t.get("$Tabs"), Some("a\tb"));
        assert_eq!(t.get("no key"), None);
        // Keys are case-sensitive, as vanilla's `$BUY` and `$Buy` are two.
        assert_eq!(t.translate("$gold"), None);
        // UTF-8, and UTF-16 without the byte order mark, read too.
        assert_eq!(
            Translations::parse(b"$A\tB\n").translate("$A").as_deref(),
            Some("B")
        );
        assert_eq!(
            Translations::parse(&utf16("$A\tC")[2..])
                .translate("$A")
                .as_deref(),
            Some("C")
        );
    }

    #[test]
    fn translates_only_known_dollar_keys() {
        let t = Translations::parse(&utf16("$Exit\tLeave\n$Hi {}\tunused\n"));
        assert_eq!(t.translate("$Exit").as_deref(), Some("Leave"));
        assert_eq!(t.translate("Exit"), None);
        assert_eq!(t.translate("$Unknown"), None);
        assert_eq!(t.text("$Unknown"), "$Unknown");
        assert_eq!(t.text("$Exit"), "Leave");
    }

    #[test]
    fn fills_parameters_and_translates_nested_keys() {
        let t = Translations::parse(&utf16(
            "$SKI_INFO2{}\tVersion {}\n$Pair{}{}\t{} and {}\n$Iron\tIron Sword\n",
        ));
        assert_eq!(
            t.translate("$SKI_INFO2{5.2}").as_deref(),
            Some("Version 5.2")
        );
        assert_eq!(
            t.translate("$Pair{$Iron}{3}").as_deref(),
            Some("Iron Sword and 3")
        );
        // An unknown nested key stays as written.
        assert_eq!(
            t.translate("$Pair{$Nope}{x}").as_deref(),
            Some("$Nope and x")
        );
        // Unbalanced or unknown: untouched.
        assert_eq!(t.translate("$SKI_INFO2{5.2"), None);
        assert_eq!(t.translate("$Other{1}"), None);
    }

    #[test]
    fn later_files_win_and_sizes_are_bounded() {
        let mut t = Translations::parse(&utf16("$A\tbase\n$B\tbase\n"));
        t.add_file(&utf16("$A\tmod\n"));
        assert_eq!(t.get("$A"), Some("mod"));
        assert_eq!(t.get("$B"), Some("base"));
        let long_key = format!("${}", "k".repeat(MAX_KEY));
        assert!(!t.insert(&long_key, "x"));
        assert!(!t.insert("$Long", &"v".repeat(MAX_TEXT + 1)));
        // A parameter-filled text cannot blow up past the bound.
        let mut big = Translations::default();
        big.insert("$X{}", &format!("{{}}{}", "x".repeat(MAX_TEXT - 2)));
        assert_eq!(
            big.translate(&format!("$X{{{}}}", "y".repeat(MAX_OUTPUT))),
            None
        );
        assert!(big.translate("$X{y}").is_some());
        // A file past the size bound is read up to it.
        let mut many = String::new();
        for i in 0..(MAX_FILE / 20) {
            many.push_str(&format!("$K{i}\tv\n"));
        }
        let t = Translations::parse(&utf16(&many));
        assert!(t.len() < MAX_FILE / 20);
        assert!(t.len() > 1000);
    }

    #[test]
    fn html_static_text_translates_runs_not_tags() {
        let t = Translations::parse(&utf16("$Carry Weight\tCarry <Weight>\n"));
        let html = r#"<p align="left"><font face="$EverywhereMediumFont" size="20">$Carry Weight</font></p>"#;
        assert_eq!(
            t.translate_static(html, true).as_deref(),
            Some(
                r#"<p align="left"><font face="$EverywhereMediumFont" size="20">Carry &lt;Weight&gt;</font></p>"#
            )
        );
        assert_eq!(t.translate_static("<p>Plain</p>", true), None);
        assert_eq!(
            t.translate_static("$Carry Weight", false).as_deref(),
            Some("Carry <Weight>")
        );
    }

    #[test]
    fn the_language_comes_from_the_ini() {
        let ini = "[General]\nsLanguage=german\n; sLanguage=FRENCH\n";
        assert_eq!(language_from_ini(ini).as_deref(), Some("GERMAN"));
        assert_eq!(language_from_ini("[General]\nsLocalSavePath=x\n"), None);
        assert_eq!(language_from_ini("sLanguage=../evil\n"), None);
        assert_eq!(
            language_from_ini("SLANGUAGE = Polish ; comment\n").as_deref(),
            Some("POLISH")
        );
    }

    #[test]
    fn files_go_base_then_plugins_then_the_rest() {
        let listed = [
            "interface/translations/zmod_english.txt",
            "interface/translations/skyui_se_english.txt",
            "interface/translations/skyui_se_french.txt",
            "Interface/Translations/AMod_ENGLISH.txt",
            "interface/translations/sub/x_english.txt",
            "interface/translate_english.txt",
        ];
        let files = translation_files("ENGLISH", &["Skyrim.esm", "SkyUI_SE.esp"], listed);
        assert_eq!(
            files,
            [
                "interface/translate_english.txt",
                "interface/translations/skyui_se_english.txt",
                "interface/translations/amod_english.txt",
                "interface/translations/zmod_english.txt",
            ]
        );
    }

    #[test]
    fn loading_reads_the_files_in_order() {
        let files = translation_files("ENGLISH", &[], ["interface/translations/m_english.txt"]);
        let t = Translations::load(
            |p| match p {
                "interface/translate_english.txt" => Some(utf16("$A\tbase\n$B\tbase\n")),
                "interface/translations/m_english.txt" => Some(utf16("$B\tmod\n")),
                _ => None,
            },
            &files,
        );
        assert_eq!(t.get("$A"), Some("base"));
        assert_eq!(t.get("$B"), Some("mod"));
    }
}
