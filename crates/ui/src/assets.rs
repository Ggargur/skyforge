//! The files menus load: movies, sub-movies and fonts, from the VFS.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sky_vfs::Vfs;

use crate::fonts::{FontConfig, FontLibrary};
use crate::translations::{DEFAULT_LANGUAGE, Translations, translation_files};

type Reader = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

/// The `interface/` files and the font library built from them (once).
pub struct UiAssets {
    read: Box<Reader>,
    /// The base game's own files, when known.
    vanilla: Option<Box<Reader>>,
    fonts: OnceLock<Arc<FontLibrary>>,
    translations: OnceLock<Arc<Translations>>,
    /// The scripts' time limit of the menus loaded from now on, in
    /// microseconds; 0 for the default ([`crate::menu`]).
    script_limit: AtomicU64,
    /// [`UiAssets::is_modded`]'s answers by path: the files are taken as
    /// fixed for the assets' life (the VFS is built once per session).
    modded: Mutex<HashMap<String, bool>>,
}

impl UiAssets {
    /// Files from any reader of VFS-style paths (`interface/hudmenu.swf`).
    pub fn new(read: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Arc<UiAssets> {
        Arc::new(UiAssets {
            read: Box::new(read),
            vanilla: None,
            fonts: OnceLock::new(),
            translations: OnceLock::new(),
            script_limit: AtomicU64::new(0),
            modded: Mutex::default(),
        })
    }

    /// Files from `read` (mods included), with `vanilla` giving the base
    /// game's own: a menu a mod replaces can then fall back to it.
    pub fn with_vanilla(
        read: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
        vanilla: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Arc<UiAssets> {
        Arc::new(UiAssets {
            read: Box::new(read),
            vanilla: Some(Box::new(vanilla)),
            fonts: OnceLock::new(),
            translations: OnceLock::new(),
            script_limit: AtomicU64::new(0),
            modded: Mutex::default(),
        })
    }

    /// Files from the game's VFS (archives and loose files, so mods'
    /// replacement menus win).
    pub fn from_vfs(vfs: Arc<Vfs>) -> Arc<UiAssets> {
        UiAssets::new(move |p| vfs.read(p).ok().map(|d| d.into_owned()))
    }

    /// [`UiAssets::from_vfs`], with `vanilla` (the base game's
    /// `Skyrim - Interface.bsa` alone) for falling back.
    pub fn from_vfs_with_vanilla(vfs: Arc<Vfs>, vanilla: Arc<Vfs>) -> Arc<UiAssets> {
        UiAssets::with_vanilla(
            move |p| vfs.read(p).ok().map(|d| d.into_owned()),
            move |p| vanilla.read(p).ok().map(|d| d.into_owned()),
        )
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        (self.read)(path)
    }

    /// The base game's own `path`, when the vanilla files are known.
    pub fn read_vanilla(&self, path: &str) -> Option<Vec<u8>> {
        self.vanilla.as_ref().and_then(|v| v(path))
    }

    /// Whether a mod replaces the base game's `path` (its file differs
    /// from the vanilla one). Unknown without the vanilla files: false.
    /// Both files are read and compared once; later asks are answered
    /// from that.
    pub fn is_modded(&self, path: &str) -> bool {
        let lock = || self.modded.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&known) = lock().get(path) {
            return known;
        }
        let modded = match self.read_vanilla(path) {
            Some(vanilla) => self.read(path).is_some_and(|f| f != vanilla),
            None => false,
        };
        lock().insert(path.to_string(), modded);
        modded
    }

    /// Lets the menus loaded from now on run their scripts for up to
    /// `limit` at a time instead of the default (50 ms): for tests of the
    /// real menus in unoptimised builds, whose honest scripts take longer.
    pub fn set_script_time_limit(&self, limit: Duration) {
        let us = u64::try_from(limit.as_micros()).unwrap_or(u64::MAX).max(1);
        self.script_limit.store(us, Ordering::Relaxed);
    }

    /// The limit set with [`UiAssets::set_script_time_limit`], if any.
    pub fn script_time_limit(&self) -> Option<Duration> {
        match self.script_limit.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }

    /// Sets the `$` string tables the menus use ([`crate::translations`]);
    /// false when they were set or read already (menus loaded since keep
    /// the first ones).
    pub fn set_translations(&self, t: Translations) -> bool {
        self.translations.set(Arc::new(t)).is_ok()
    }

    /// The `$` string tables: those set with
    /// [`UiAssets::set_translations`], else the base game's English
    /// file alone.
    pub fn translations(&self) -> Arc<Translations> {
        Arc::clone(self.translations.get_or_init(|| {
            let files = translation_files(DEFAULT_LANGUAGE, &[], std::iter::empty());
            Arc::new(Translations::load(|p| self.read(p), &files))
        }))
    }

    /// `gfxfontlib.swf`'s stand-in from `interface/fontconfig.txt`; empty
    /// (no fonts) when the file is missing.
    pub fn font_library(&self) -> Arc<FontLibrary> {
        Arc::clone(self.fonts.get_or_init(|| {
            let cfg = self
                .read("interface/fontconfig.txt")
                .map(|b| FontConfig::parse(&decode_text(&b)))
                .unwrap_or_default();
            let lib = FontLibrary::build(&cfg, |p| self.read(p));
            if !lib.broken.is_empty() {
                eprintln!(
                    "ui: font libraries skipped (not SWFs): {}",
                    lib.broken.join(", ")
                );
            }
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
    fn the_script_time_limit_is_the_default_until_set() {
        let a = UiAssets::new(|_| None);
        assert_eq!(a.script_time_limit(), None);
        a.set_script_time_limit(Duration::from_secs(1));
        assert_eq!(a.script_time_limit(), Some(Duration::from_secs(1)));
        // Zero would read as unset: the least is a microsecond.
        a.set_script_time_limit(Duration::ZERO);
        assert_eq!(a.script_time_limit(), Some(Duration::from_micros(1)));
    }

    #[test]
    fn a_menu_is_modded_when_it_differs_from_the_base_game() {
        let a = UiAssets::with_vanilla(
            |p| match p {
                "interface/hudmenu.swf" => Some(b"mod".to_vec()),
                "interface/messagebox.swf" => Some(b"base".to_vec()),
                _ => None,
            },
            |p| (p != "interface/new.swf").then(|| b"base".to_vec()),
        );
        assert!(a.is_modded("interface/hudmenu.swf"));
        assert!(!a.is_modded("interface/messagebox.swf"));
        assert_eq!(
            a.read_vanilla("interface/hudmenu.swf"),
            Some(b"base".to_vec())
        );
        assert!(!a.is_modded("interface/new.swf"));
        let plain = UiAssets::new(|_| Some(b"x".to_vec()));
        assert!(!plain.is_modded("interface/hudmenu.swf"));
        assert_eq!(plain.read_vanilla("interface/hudmenu.swf"), None);
    }

    #[test]
    fn whether_a_menu_is_modded_is_worked_out_once() {
        use std::sync::atomic::AtomicUsize;
        let reads = Arc::new(AtomicUsize::new(0));
        let r = Arc::clone(&reads);
        let a = UiAssets::with_vanilla(
            move |_| {
                r.fetch_add(1, Ordering::Relaxed);
                Some(b"mod".to_vec())
            },
            |_| Some(b"base".to_vec()),
        );
        assert!(a.is_modded("interface/hudmenu.swf"));
        let after_first = reads.load(Ordering::Relaxed);
        for _ in 0..10 {
            assert!(a.is_modded("interface/hudmenu.swf"));
        }
        assert_eq!(reads.load(Ordering::Relaxed), after_first);
        // Another path is its own question.
        assert!(a.is_modded("interface/messagebox.swf"));
        assert_eq!(reads.load(Ordering::Relaxed), after_first + 1);
    }

    #[test]
    fn translations_default_to_the_base_games_english_file() {
        let a = UiAssets::new(|p| {
            (p == "interface/translate_english.txt").then(|| b"$A\tB\n".to_vec())
        });
        assert_eq!(a.translations().get("$A"), Some("B"));
        // Read: setting comes too late.
        assert!(!a.set_translations(Translations::default()));
        let b = UiAssets::new(|_| None);
        let mut t = Translations::default();
        t.insert("$X", "Y");
        assert!(b.set_translations(t));
        assert_eq!(b.translations().get("$X"), Some("Y"));
    }

    #[test]
    fn decodes_utf8_and_utf16_text() {
        assert_eq!(decode_text(b"\xef\xbb\xbfab"), "ab");
        assert_eq!(decode_text(&[0xff, 0xfe, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode_text(b"plain"), "plain");
    }
}
