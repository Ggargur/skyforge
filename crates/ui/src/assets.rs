//! The files menus load: movies, sub-movies and fonts, from the VFS.

use std::sync::{Arc, OnceLock};

use sky_vfs::Vfs;

use crate::fonts::{FontConfig, FontLibrary};

type Reader = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

/// The `interface/` files and the font library built from them (once).
pub struct UiAssets {
    read: Box<Reader>,
    fonts: OnceLock<Arc<FontLibrary>>,
}

impl UiAssets {
    /// Files from any reader of VFS-style paths (`interface/hudmenu.swf`).
    pub fn new(read: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Arc<UiAssets> {
        Arc::new(UiAssets {
            read: Box::new(read),
            fonts: OnceLock::new(),
        })
    }

    /// Files from the game's VFS (archives and loose files, so mods'
    /// replacement menus win).
    pub fn from_vfs(vfs: Arc<Vfs>) -> Arc<UiAssets> {
        UiAssets::new(move |p| vfs.read(p).ok().map(|d| d.into_owned()))
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        (self.read)(path)
    }

    /// `gfxfontlib.swf`'s stand-in from `interface/fontconfig.txt`; empty
    /// (no fonts) when the file is missing.
    pub fn font_library(&self) -> Arc<FontLibrary> {
        Arc::clone(self.fonts.get_or_init(|| {
            let cfg = self
                .read("interface/fontconfig.txt")
                .map(|b| FontConfig::parse(&decode_text(&b)))
                .unwrap_or_default();
            let lib = FontLibrary::build(&cfg, |p| self.read(p)).unwrap_or_else(|e| {
                eprintln!("ui: font library: {e}");
                FontLibrary::build(&FontConfig::default(), |_| None).expect("empty library")
            });
            if !lib.missing.is_empty() {
                eprintln!("ui: fonts not found for {}", lib.missing.join(", "));
            }
            Arc::new(lib)
        }))
    }
}

/// UTF-8 (with or without BOM) or UTF-16LE with BOM, as the game's text
/// files come.
pub fn decode_text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf8_and_utf16_text() {
        assert_eq!(decode_text(b"\xef\xbb\xbfab"), "ab");
        assert_eq!(decode_text(&[0xff, 0xfe, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode_text(b"plain"), "plain");
    }
}
