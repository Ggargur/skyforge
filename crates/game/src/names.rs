//! Display names (`FULL`) and the activate prompt shown for the reference
//! under the crosshair ("Open Door", "Search Chest", "Open The Inn").
//!
//! Localized plugins (`Skyrim.esm` and the DLC masters) store `FULL` as an
//! id into their `strings/<plugin>_<language>.strings` tables, which
//! [`Names::load`] reads from the VFS; other plugins store the text
//! inline.
//!
//! # Unverified choices
//!
//! - Verbs by the base record's type follow what the original's crosshair
//!   shows in common cases; activators and flora use their `RNAM` verb
//!   when they have one. Dead actors ("Search") and furniture verbs
//!   ("Sit", "Sleep") are not told apart.
//! - A load door shows the name of the cell it leads to, falling back to
//!   the worldspace's name for exterior cells without one.
//! - Lock level names: Novice up to 1, Apprentice up to 25, Adept up to 50,
//!   Expert up to 75, Master up to 100, then "Requires Key".

use std::collections::HashMap;

use sky_esp::{Signature, Subrecords};
use sky_loadorder::GlobalFormId;
use sky_records::field::decode_lstring;
use sky_records::{LString, StringTable, StringTables};
use sky_vfs::Vfs;
use sky_world::{CellSpace, DoorLink, World};

/// Language of the string tables read by [`Names::load`].
pub const DEFAULT_LANGUAGE: &str = "english";

/// String tables of the localized plugins, by load order position.
#[derive(Debug, Default)]
pub struct Names {
    tables: HashMap<usize, StringTables>,
}

impl Names {
    /// Names over the given tables (by plugin position).
    pub fn from_tables(tables: HashMap<usize, StringTables>) -> Names {
        Names { tables }
    }

    /// Reads the string tables of every plugin of `world` that has them in
    /// `vfs`. Unreadable tables are reported and skipped.
    pub fn load(world: &World<'_>, vfs: &Vfs, language: &str) -> (Names, Vec<String>) {
        let mut tables = HashMap::new();
        let mut problems = Vec::new();
        for (i, p) in world.load_order().plugins().iter().enumerate() {
            let stem = p
                .name
                .rsplit_once('.')
                .map_or(p.name.as_str(), |(s, _)| s)
                .to_ascii_lowercase();
            let read = |ext: &str| {
                vfs.read(&format!("strings/{stem}_{language}.{ext}"))
                    .ok()
                    .map(|b| b.into_owned())
            };
            let (s, dl, il) = (read("strings"), read("dlstrings"), read("ilstrings"));
            if s.is_none() && dl.is_none() && il.is_none() {
                continue;
            }
            match StringTables::from_bytes(s.as_deref(), dl.as_deref(), il.as_deref()) {
                Ok(t) => {
                    tables.insert(i, t);
                }
                Err(e) => problems.push(format!("{} strings: {e}", p.name)),
            }
        }
        (Names { tables }, problems)
    }

    /// Number of plugins with string tables.
    pub fn plugins(&self) -> usize {
        self.tables.len()
    }

    /// The `FULL` name of the winning record of `id`.
    pub fn full(&self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        self.text(world, id, *b"FULL")
    }

    /// String `id` of `table` of the plugin at load-order position
    /// `plugin` (dialogue texts, which the runtime keeps as ids).
    pub fn table_text(&self, plugin: usize, id: u32, table: StringTable) -> Option<String> {
        LString::Id { id, table }
            .resolve(self.tables.get(&plugin)?)
            .map(str::to_owned)
    }

    /// The texts of the string settings `names` (`sNotEnoughVendorGold`),
    /// in order; None for one the load order does not set.
    pub fn setting_texts(&self, world: &World<'_>, names: &[&str]) -> Vec<Option<String>> {
        self.resolve(sky_world::settings::text_settings(world, names))
    }

    /// The names of the actor values `edids` (`AVSpeechcraft`), in
    /// order; None for one the load order does not name.
    pub fn actor_value_names(&self, world: &World<'_>, edids: &[&str]) -> Vec<Option<String>> {
        self.resolve(sky_world::settings::actor_value_names(world, edids))
    }

    fn resolve(&self, texts: Vec<Option<sky_world::settings::TextSetting>>) -> Vec<Option<String>> {
        let empty = StringTables::default();
        texts
            .into_iter()
            .map(|s| {
                let s = s?;
                let text = decode_lstring(&s.data, s.localized, StringTable::Strings).ok()?;
                text.resolve(self.tables.get(&s.plugin).unwrap_or(&empty))
                    .map(str::to_owned)
            })
            .collect()
    }

    /// A localized text field `sig` of the winning record of `id`.
    fn text(&self, world: &World<'_>, id: GlobalFormId, sig: [u8; 4]) -> Option<String> {
        world
            .with_record(id, |info, body| {
                let d = Subrecords::new(body.data())
                    .map_while(Result::ok)
                    .find(|s| s.signature == Signature(sig))?
                    .data;
                let s = decode_lstring(d, info.localized, StringTable::Strings).ok()?;
                let empty = StringTables::default();
                let tables = self.tables.get(&info.plugin).unwrap_or(&empty);
                s.resolve(tables)
                    .map(str::to_owned)
                    .filter(|t| !t.is_empty())
            })?
            .ok()
            .flatten()
    }

    /// The signature of the winning record of `id`.
    fn signature(world: &World<'_>, id: GlobalFormId) -> Option<[u8; 4]> {
        world.with_record(id, |info, _| info.signature.0)?.ok()
    }

    /// The name a load door linked to `link` shows: its destination cell's
    /// name, or the worldspace's for an unnamed exterior cell.
    pub fn destination(&self, world: &World<'_>, link: &DoorLink) -> Option<String> {
        let cell = world.reference_cell(link.door)?;
        self.full(world, cell)
            .or_else(|| match world.cell_space(cell)? {
                CellSpace::Exterior { world: ws, .. } => self.full(world, ws),
                CellSpace::Interior => None,
            })
    }

    /// The activate prompt for a reference of `base` (its runtime lock and
    /// open state in `lock`/`open`, its `XTEL` in `link`); `None` for
    /// references that cannot be activated by the player (statics).
    pub fn activate_text(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        lock: Option<u8>,
        open: bool,
        link: Option<&DoorLink>,
    ) -> Option<String> {
        let sig = Self::signature(world, base)?;
        let verb = match &sig {
            b"DOOR" if open && link.is_none() => "Close".to_owned(),
            b"DOOR" => "Open".to_owned(),
            b"CONT" => "Search".to_owned(),
            b"NPC_" => "Talk".to_owned(),
            b"BOOK" => "Read".to_owned(),
            b"ACTI" | b"FLOR" => self.text(world, base, *b"RNAM").unwrap_or_else(|| {
                if &sig == b"FLOR" {
                    "Harvest"
                } else {
                    "Activate"
                }
                .to_owned()
            }),
            b"FURN" => "Activate".to_owned(),
            b"MISC" | b"WEAP" | b"ARMO" | b"AMMO" | b"ALCH" | b"INGR" | b"KEYM" | b"SLGM"
            | b"SCRL" => "Take".to_owned(),
            _ => return None,
        };
        let name = link
            .and_then(|l| self.destination(world, l))
            .or_else(|| self.full(world, base))
            .unwrap_or_default();
        let mut text = if name.is_empty() {
            verb
        } else {
            format!("{verb} {name}")
        };
        if let Some(level) = lock {
            text.push_str(&format!(" (Locked: {})", lock_level_name(level)));
        }
        Some(text)
    }
}

/// The name the original gives lock level `level`.
pub fn lock_level_name(level: u8) -> &'static str {
    match level {
        0..=1 => "Novice",
        2..=25 => "Apprentice",
        26..=50 => "Adept",
        51..=75 => "Expert",
        76..=100 => "Master",
        _ => "Requires Key",
    }
}
