//! Fonts: `Interface/fontconfig.txt` and the font libraries it names.
//!
//! The game's menus do not embed most of their fonts. They import them by
//! alias (`$EverywhereFont`) from `gfxfontlib.swf`; `fontconfig.txt` says
//! which SWFs hold the real fonts (`fontlib "Interface\fonts_en.swf"`) and
//! which font each alias means (`map "$EverywhereFont" = "Futura
//! CondensedLight" Normal`). The format is the one documented for
//! Scaleform GFx font configuration; mods (SkyUI, font replacers) edit it.
//!
//! [`FontLibrary::build`] turns that into one plain SWF whose `ExportAssets`
//! carry every alias, which the player loads whenever a movie imports
//! from `gfxfontlib.swf`.

use crate::patch::{SwfFile, build_movie, tag};

const TAG_DEFINE_FONT2: u16 = 48;
const TAG_DEFINE_FONT3: u16 = 75;
const TAG_DEFINE_FONT_ALIGN_ZONES: u16 = 73;
const TAG_DEFINE_FONT_NAME: u16 = 88;
const TAG_EXPORT_ASSETS: u16 = 56;

/// One `map` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontMap {
    pub alias: String,
    pub font: String,
    pub bold: bool,
    pub italic: bool,
}

/// A parsed `fontconfig.txt` (the first configuration in the file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontConfig {
    /// VFS paths of the font libraries, in file order.
    pub libs: Vec<String>,
    pub maps: Vec<FontMap>,
}

/// Quoted strings and bare words of a line, in order.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == '=' {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                s.push(c);
            }
            out.push(s);
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '=' || c == '"' {
                    break;
                }
                s.push(c);
                chars.next();
            }
            out.push(s);
        }
    }
    out
}

/// `Interface\fonts_en.swf` → `interface/fonts_en.swf`.
pub fn vfs_path(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

impl FontConfig {
    pub fn parse(text: &str) -> FontConfig {
        let mut cfg = FontConfig::default();
        let mut sections = 0;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                // A later `[FontConfig "…"]` section is another language.
                sections += 1;
                if sections > 1 {
                    break;
                }
                continue;
            }
            let w = words(line);
            match w.first().map(String::as_str) {
                Some("fontlib") if w.len() >= 2 => cfg.libs.push(vfs_path(&w[1])),
                Some("map") if w.len() >= 3 => {
                    let style = w.get(3).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                    cfg.maps.push(FontMap {
                        alias: w[1].clone(),
                        font: w[2].clone(),
                        bold: style.contains("bold") || style == "demi",
                        italic: style.contains("italic"),
                    });
                }
                _ => {}
            }
        }
        cfg
    }
}

/// A font definition found in a library.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FoundFont {
    /// Its id in the built library.
    id: u16,
    name: String,
    bold: bool,
    italic: bool,
}

/// The `gfxfontlib.swf` stand-in: every library's fonts plus an export
/// per alias.
#[derive(Debug, Clone)]
pub struct FontLibrary {
    /// The SWF the player loads.
    pub swf: Vec<u8>,
    /// Alias (or font name) → exported font, as `(alias, font name)`.
    pub exports: Vec<(String, String)>,
    /// Aliases whose font no library has.
    pub missing: Vec<String>,
    /// Libraries that are not readable SWFs (skipped).
    pub broken: Vec<String>,
    /// Each font's tags (definition, align zones, name), by id.
    font_tags: Vec<(u16, Vec<u8>)>,
    /// `(id, alias)` of every export.
    export_ids: Vec<(u16, String)>,
}

/// `DefineFont2/3` header: id, flags, language, name.
fn font_header(data: &[u8]) -> Option<(u16, bool, bool, String)> {
    let id = u16::from_le_bytes([*data.first()?, *data.get(1)?]);
    let flags = *data.get(2)?;
    let len = usize::from(*data.get(4)?);
    let name = data.get(5..5 + len)?;
    let name = String::from_utf8_lossy(name)
        .trim_end_matches('\0')
        .to_string();
    Some((id, flags & 1 != 0, flags & 2 != 0, name))
}

impl FontLibrary {
    /// No fonts at all.
    pub fn empty() -> FontLibrary {
        FontLibrary::build(&FontConfig::default(), |_| None)
    }

    /// Builds the library from `cfg` with `read` giving each library SWF.
    /// Libraries that are missing or not SWFs, and tags too short for
    /// what they hold, are skipped (mods replace these files).
    pub fn build(cfg: &FontConfig, read: impl Fn(&str) -> Option<Vec<u8>>) -> FontLibrary {
        let mut tags: Vec<(u16, Vec<u8>)> = Vec::new();
        let mut fonts: Vec<FoundFont> = Vec::new();
        let mut own_exports: Vec<(u16, String)> = Vec::new();
        let mut broken = Vec::new();
        let mut next_id = 1u16;
        for lib in &cfg.libs {
            let Some(bytes) = read(lib) else { continue };
            let Ok((swf, lib_tags)) = SwfFile::parse(&bytes).and_then(|swf| {
                let t = swf.tags()?;
                Ok((swf, t))
            }) else {
                broken.push(lib.clone());
                continue;
            };
            // Font ids of this library → ids in ours.
            let mut remap = std::collections::HashMap::new();
            for t in lib_tags {
                let data = &swf.body[t.data..t.end];
                match t.code {
                    TAG_DEFINE_FONT2 | TAG_DEFINE_FONT3 => {
                        let Some((id, bold, italic, name)) = font_header(data) else {
                            continue;
                        };
                        let Some(tag) = retag(t.code, next_id, data) else {
                            continue;
                        };
                        let new = next_id;
                        let Some(after) = next_id.checked_add(1) else {
                            break;
                        };
                        next_id = after;
                        remap.insert(id, new);
                        fonts.push(FoundFont {
                            id: new,
                            name,
                            bold,
                            italic,
                        });
                        tags.push((new, tag));
                    }
                    TAG_DEFINE_FONT_ALIGN_ZONES | TAG_DEFINE_FONT_NAME => {
                        let Some(&[a, b]) = data.get(..2) else {
                            continue;
                        };
                        if let Some(&new) = remap.get(&u16::from_le_bytes([a, b]))
                            && let Some(tag) = retag(t.code, new, data)
                        {
                            tags.push((new, tag));
                        }
                    }
                    TAG_EXPORT_ASSETS => {
                        for (id, name) in parse_exports(data) {
                            if let Some(&new) = remap.get(&id) {
                                own_exports.push((new, name));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut exports: Vec<(u16, String)> = Vec::new();
        let mut named = Vec::new();
        let mut missing = Vec::new();
        for m in &cfg.maps {
            let exact = fonts
                .iter()
                .find(|f| f.name == m.font && f.bold == m.bold && f.italic == m.italic);
            let any = fonts.iter().find(|f| f.name == m.font);
            match exact.or(any) {
                Some(f) => {
                    exports.push((f.id, m.alias.clone()));
                    named.push((m.alias.clone(), f.name.clone()));
                }
                None => missing.push(m.alias.clone()),
            }
        }
        for (id, name) in own_exports {
            if !exports.iter().any(|(_, n)| *n == name) {
                let font = fonts.iter().find(|f| f.id == id).map(|f| f.name.clone());
                named.push((name.clone(), font.unwrap_or_default()));
                exports.push((id, name));
            }
        }
        let mut lib = FontLibrary {
            swf: Vec::new(),
            exports: named,
            missing,
            broken,
            font_tags: tags,
            export_ids: exports,
        };
        lib.swf = lib.movie(|_| true);
        lib
    }

    /// A library with only the fonts exported as one of `names` (what a
    /// movie imports): far less for the player to load.
    pub fn subset(&self, names: &[String]) -> Vec<u8> {
        self.movie(|alias| names.iter().any(|n| n == alias))
    }

    /// The tags defining the fonts exported as `assets`' names, each under
    /// the id given with it and exported under that name (text formats
    /// name the alias, `$EverywhereBoldFont`): what a movie importing
    /// them from `gfxfontlib.swf` gets in place of the import. Names no
    /// font has are left out.
    pub fn inline(&self, assets: &[(u16, String)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut exported: Vec<(u16, &str)> = Vec::new();
        for (id, name) in assets {
            let Some((font, _)) = self.export_ids.iter().find(|(_, a)| a == name) else {
                continue;
            };
            exported.push((*id, name));
            for (_, t) in self.font_tags.iter().filter(|(f, _)| f == font) {
                // `t` is a whole tag (long header): code and data.
                let Some(&[a, b]) = t.get(..2) else { continue };
                let code = u16::from_le_bytes([a, b]) >> 6;
                if let Some(data) = t.get(6..)
                    && let Some(retagged) = retag(code, *id, data)
                {
                    out.extend_from_slice(&retagged);
                }
            }
        }
        if !exported.is_empty() {
            let mut export = (exported.len() as u16).to_le_bytes().to_vec();
            for (id, name) in exported {
                export.extend_from_slice(&id.to_le_bytes());
                export.extend_from_slice(name.as_bytes());
                export.push(0);
            }
            out.extend_from_slice(&tag(TAG_EXPORT_ASSETS, &export));
        }
        out
    }

    /// The whole `DefineFont2`/`DefineFont3` tag of the font exported as
    /// `alias`; None when no font is.
    pub fn font_tag(&self, alias: &str) -> Option<&[u8]> {
        let (font, _) = self.export_ids.iter().find(|(_, a)| a == alias)?;
        self.font_tags
            .iter()
            .filter(|(f, _)| f == font)
            .map(|(_, t)| t.as_slice())
            .find(|t| {
                t.get(..2).is_some_and(|c| {
                    let code = u16::from_le_bytes([c[0], c[1]]) >> 6;
                    code == TAG_DEFINE_FONT2 || code == TAG_DEFINE_FONT3
                })
            })
    }

    /// The aliases `movie` (its uncompressed bytes) names without
    /// importing them (`imported`): a script that sets
    /// `<FONT FACE="$EverywhereBoldFont">` in a movie importing only
    /// `$EverywhereMediumFont`, as the container menu's steal chance does.
    /// Scaleform's font library serves every movie every alias; the
    /// player has to be given these ([`crate::Menu`]).
    pub fn named_not_imported(&self, movie: &[u8], imported: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, alias) in &self.export_ids {
            if alias.is_empty()
                || imported.contains(alias)
                || out.contains(alias)
                || !movie.windows(alias.len()).any(|w| w == alias.as_bytes())
            {
                continue;
            }
            out.push(alias.clone());
        }
        out
    }

    fn movie(&self, wanted: impl Fn(&str) -> bool) -> Vec<u8> {
        let exports: Vec<&(u16, String)> =
            self.export_ids.iter().filter(|(_, a)| wanted(a)).collect();
        let mut tags: Vec<Vec<u8>> = self
            .font_tags
            .iter()
            .filter(|(id, _)| exports.iter().any(|(e, _)| e == id))
            .map(|(_, t)| t.clone())
            .collect();
        let mut export = (exports.len() as u16).to_le_bytes().to_vec();
        for (id, name) in &exports {
            export.extend_from_slice(&id.to_le_bytes());
            export.extend_from_slice(name.as_bytes());
            export.push(0);
        }
        tags.push(tag(TAG_EXPORT_ASSETS, &export));
        build_movie(10, 16, 16, &tags)
    }
}

/// `tag` with its leading character id replaced; none when it is too
/// short to have one.
fn retag(code: u16, id: u16, data: &[u8]) -> Option<Vec<u8>> {
    let mut d = data.to_vec();
    d.get_mut(..2)?.copy_from_slice(&id.to_le_bytes());
    Some(tag(code, &d))
}

fn parse_exports(data: &[u8]) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    let Some(count) = data.get(..2).map(|c| u16::from_le_bytes([c[0], c[1]])) else {
        return out;
    };
    let mut pos = 2;
    for _ in 0..count {
        let Some(id) = data.get(pos..pos + 2) else {
            break;
        };
        let id = u16::from_le_bytes([id[0], id[1]]);
        pos += 2;
        let Some(len) = data[pos.min(data.len())..].iter().position(|&b| b == 0) else {
            break;
        };
        out.push((
            id,
            String::from_utf8_lossy(&data[pos..pos + len]).into_owned(),
        ));
        pos += len + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"fontlib "Interface\fonts_console.swf"
fontlib "Interface\fonts_en.swf"
map "$ConsoleFont" = "Consolas" Normal
map "$EverywhereFont" = "Futura CondensedLight" Normal
map "$EverywhereBoldFont" = "Futura Condensed" Bold
map "$EverywhereMediumFont" = "Futura Condensed" Normal
map "$CClub_Font_Bold" = "Eurostile LT Cyr Std" Demi
validNameChars "abc"
"#;

    #[test]
    fn parses_libraries_and_maps() {
        let cfg = FontConfig::parse(CONFIG);
        assert_eq!(
            cfg.libs,
            vec!["interface/fonts_console.swf", "interface/fonts_en.swf"]
        );
        assert_eq!(cfg.maps.len(), 5);
        assert_eq!(
            cfg.maps[2],
            FontMap {
                alias: "$EverywhereBoldFont".into(),
                font: "Futura Condensed".into(),
                bold: true,
                italic: false,
            }
        );
        assert!(!cfg.maps[3].bold);
        assert!(cfg.maps[4].bold, "Demi is the bold weight");
    }

    #[test]
    fn only_the_first_language_section_is_read() {
        let cfg = FontConfig::parse(
            "[FontConfig \"English\"]\nfontlib \"a.swf\"\n[FontConfig \"Other\"]\nfontlib \"b.swf\"\n",
        );
        assert_eq!(cfg.libs, vec!["a.swf"]);
    }

    #[test]
    fn aliases_a_movie_names_without_importing_them_are_found() {
        let cfg = FontConfig::parse(CONFIG);
        let lib_swf = build_movie(
            10,
            16,
            16,
            &[
                font(1, "Futura Condensed", false),
                font(2, "Futura Condensed", true),
            ],
        );
        let lib = FontLibrary::build(&cfg, |p| {
            (p == "interface/fonts_en.swf").then(|| lib_swf.clone())
        });
        let movie = b"..push '<FONT FACE=\"$EverywhereBoldFont\">' ... $EverywhereMediumFont";
        let imported = vec!["$EverywhereMediumFont".to_string()];
        assert_eq!(
            lib.named_not_imported(movie, &imported),
            vec!["$EverywhereBoldFont".to_string()]
        );
        // The bold face's own tag.
        let t = lib.font_tag("$EverywhereBoldFont").expect("tag");
        let code = u16::from_le_bytes([t[0], t[1]]) >> 6;
        assert_eq!(code, TAG_DEFINE_FONT3);
        assert_eq!(font_header(&t[6..]).map(|h| h.1), Some(true), "bold");
        assert!(lib.font_tag("$ConsoleFont").is_none());
    }

    /// A DefineFont3 with no glyphs.
    fn font(id: u16, name: &str, bold: bool) -> Vec<u8> {
        let mut d = id.to_le_bytes().to_vec();
        d.push(u8::from(bold));
        d.push(1); // language
        d.push(name.len() as u8);
        d.extend_from_slice(name.as_bytes());
        d.extend_from_slice(&0u16.to_le_bytes()); // glyph count
        tag(TAG_DEFINE_FONT3, &d)
    }

    #[test]
    fn short_and_truncated_font_tags_are_skipped_not_a_panic() {
        // A modded library: font-name and align-zone tags too short for
        // their character id, a header-only font, a cut export list, and
        // one good font.
        let mut cut_export = 3u16.to_le_bytes().to_vec();
        cut_export.extend_from_slice(&1u16.to_le_bytes());
        cut_export.extend_from_slice(b"$Cut");
        let en = build_movie(
            10,
            1,
            1,
            &[
                tag(TAG_DEFINE_FONT_NAME, &[1]),
                tag(TAG_DEFINE_FONT_ALIGN_ZONES, &[]),
                tag(TAG_DEFINE_FONT3, &[7]),
                tag(TAG_DEFINE_FONT2, &[]),
                font(1, "Futura Condensed", false),
                tag(TAG_DEFINE_FONT_NAME, &[1]),
                tag(TAG_DEFINE_FONT_ALIGN_ZONES, &[1]),
                tag(TAG_EXPORT_ASSETS, &cut_export),
                tag(TAG_EXPORT_ASSETS, &[]),
            ],
        );
        let cfg =
            FontConfig::parse("fontlib \"a.swf\"\nmap \"$M\" = \"Futura Condensed\" Normal\n");
        let lib = FontLibrary::build(&cfg, |_| Some(en.clone()));
        assert_eq!(lib.exports, vec![("$M".into(), "Futura Condensed".into())]);
        assert!(SwfFile::parse(&lib.subset(&["$M".into()])).is_ok());
    }

    #[test]
    fn a_broken_library_is_skipped_and_the_others_still_load() {
        let good = build_movie(10, 1, 1, &[font(1, "Consolas", false)]);
        let cfg = FontConfig::parse(
            "fontlib \"bad.swf\"\nfontlib \"good.swf\"\nmap \"$C\" = \"Consolas\" Normal\n",
        );
        for bad in [
            Vec::new(),
            b"FWS".to_vec(),
            b"CWS\x0a\xff\xff\xff\xffjunk".to_vec(),
        ] {
            let lib = FontLibrary::build(&cfg, |p| {
                Some(if p == "bad.swf" {
                    bad.clone()
                } else {
                    good.clone()
                })
            });
            assert_eq!(lib.broken, vec!["bad.swf".to_string()]);
            assert_eq!(lib.exports, vec![("$C".into(), "Consolas".into())]);
        }
        assert!(FontLibrary::empty().exports.is_empty());
    }

    #[test]
    fn library_exports_each_alias_by_name_and_weight() {
        let console = build_movie(10, 1, 1, &[font(1, "Consolas", false)]);
        let mut export = 1u16.to_le_bytes().to_vec();
        export.extend_from_slice(&2u16.to_le_bytes());
        export.extend_from_slice(b"$Own\0");
        let en = build_movie(
            10,
            1,
            1,
            &[
                font(1, "Futura Condensed", false),
                font(2, "Futura Condensed", true),
                tag(TAG_EXPORT_ASSETS, &export),
            ],
        );
        let cfg = FontConfig::parse(CONFIG);
        let lib = FontLibrary::build(&cfg, |p| match p {
            "interface/fonts_console.swf" => Some(console.clone()),
            "interface/fonts_en.swf" => Some(en.clone()),
            _ => None,
        });
        assert_eq!(
            lib.missing,
            vec![
                "$EverywhereFont".to_string(),
                "$CClub_Font_Bold".to_string()
            ]
        );
        let swf = SwfFile::parse(&lib.swf).unwrap();
        let tags = swf.tags().unwrap();
        let ids: Vec<(u16, String)> = tags
            .iter()
            .filter(|t| t.code == TAG_DEFINE_FONT3)
            .map(|t| {
                let (id, _, _, name) = font_header(&swf.body[t.data..t.end]).unwrap();
                (id, name)
            })
            .collect();
        // Ids are renumbered across libraries.
        assert_eq!(
            ids,
            vec![
                (1, "Consolas".into()),
                (2, "Futura Condensed".into()),
                (3, "Futura Condensed".into())
            ]
        );
        let ex = tags.iter().find(|t| t.code == TAG_EXPORT_ASSETS).unwrap();
        let exports = parse_exports(&swf.body[ex.data..ex.end]);
        assert_eq!(
            exports,
            vec![
                (1, "$ConsoleFont".into()),
                (3, "$EverywhereBoldFont".into()),
                (2, "$EverywhereMediumFont".into()),
                (3, "$Own".into()),
            ]
        );
        // A subset keeps the asked-for aliases and their fonts only.
        let sub = SwfFile::parse(&lib.subset(&["$EverywhereMediumFont".into()])).unwrap();
        let tags = sub.tags().unwrap();
        let fonts = tags.iter().filter(|t| t.code == TAG_DEFINE_FONT3).count();
        assert_eq!(fonts, 1);
        let ex = tags.iter().find(|t| t.code == TAG_EXPORT_ASSETS).unwrap();
        assert_eq!(
            parse_exports(&sub.body[ex.data..ex.end]),
            vec![(2, "$EverywhereMediumFont".into())]
        );
    }
}
