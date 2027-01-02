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
//!   when they have one. Furniture verbs ("Sit", "Sleep") are not told
//!   apart.
//! - A dead actor, or creature, is searched: `sSearch` and its name. One
//!   whose `NPC_` uses a template's base data has the template's name
//!   (the leveled bandits; UESP "Skyrim Mod:Mod File Format/NPC" lists
//!   the name under "Use Base Data"); living actors' prompts do not
//!   follow it. The `(Empty)` the original may add to a corpse or
//!   container with nothing in it is not written here.
//! - A load door shows the name of the cell it leads to, falling back to
//!   the worldspace's name for exterior cells without one.
//! - Lock level names: Novice up to 1, Apprentice up to 25, Adept up to 50,
//!   Expert up to 75, Master up to 100, then "Requires Key".
//!
//! # What the player can activate (#144)
//!
//! A base without a name shows no prompt and cannot be activated by the
//! player: the CK's activators work that way (an unnamed activator is
//! for scripts), and every load door vanilla shows has a named base (the
//! only nameless ones are the prison markers, which are not drawn).
//! An activator with a water type (`WNAM`: the Whiterun stream, a horse
//! trough) is water, which the activation pick does not see. Actors are
//! left out (their name can come from a template). A tree (`TREE`) is
//! harvested only when its `PFIG` names an ingredient: 21 of the 263
//! vanilla trees are named but have none (`TreeIceVine*`,
//! `TreeSoulCairnShrub01`-`03`, `TreeDeadVineHallway`) and only stop the
//! ray (#145).

use std::collections::HashMap;

use sky_esp::{Signature, Subrecords};
use sky_loadorder::GlobalFormId;
use sky_records::field::decode_lstring;
use sky_records::{LString, StringTable, StringTables};
use sky_vfs::Vfs;
use sky_world::{CellSpace, DoorLink, World};

use crate::adapt::CellRef;
use crate::pick::PickRole;

/// Base record types the crosshair has a verb for
/// ([`Names::activate_text`]).
const PROMPTED: [&[u8; 4]; 18] = [
    b"DOOR", b"CONT", b"NPC_", b"BOOK", b"ACTI", b"TACT", b"FLOR", b"TREE", b"FURN", b"MISC",
    b"WEAP", b"ARMO", b"AMMO", b"ALCH", b"INGR", b"KEYM", b"SLGM", b"SCRL",
];

/// What a reference of `base` is to the crosshair (see the module docs):
/// None when the base cannot be read.
pub fn pick_role(world: &World<'_>, base: GlobalFormId) -> Option<PickRole> {
    world
        .with_record(base, |info, body| {
            let sig = info.signature.0;
            let (mut named, mut water) = (false, false);
            // A tree is harvested only when it names an ingredient.
            let mut harvest = &sig != b"TREE";
            for s in Subrecords::new(body.data()).map_while(Result::ok) {
                match &s.signature.0 {
                    b"FULL" => {
                        named = if info.localized {
                            s.data.get(..4).is_some_and(|id| id != [0; 4])
                        } else {
                            s.data.first().is_some_and(|&c| c != 0)
                        }
                    }
                    b"WNAM" if &sig == b"ACTI" => water = true,
                    b"PFIG" if &sig == b"TREE" => {
                        harvest = s.data.get(..4).is_some_and(|id| id != [0; 4]);
                    }
                    _ => {}
                }
            }
            if water {
                PickRole::Ignore
            } else if PROMPTED.contains(&&sig) && named && harvest {
                if &sig == b"TACT" {
                    PickRole::Talker
                } else {
                    PickRole::Activate
                }
            } else {
                PickRole::Occlude
            }
        })?
        .ok()
}

/// Settles what each of `refs` is to the crosshair from its base record
/// ([`pick_role`]); statics, trigger volumes and actors keep theirs.
pub fn set_pick_roles(world: &World<'_>, refs: &mut [CellRef]) {
    let mut seen: HashMap<GlobalFormId, Option<PickRole>> = HashMap::new();
    for r in refs.iter_mut() {
        let actor = r.draw.as_ref().is_some_and(|d| d.actor.is_some());
        if r.pick != PickRole::Activate || actor {
            continue;
        }
        let Some(base) = r.base else {
            continue;
        };
        let role = *seen.entry(base).or_insert_with(|| pick_role(world, base));
        if let Some(role) = role {
            r.pick = role;
        }
    }
}

/// Language of the string tables read by [`Names::load`].
pub const DEFAULT_LANGUAGE: &str = "english";

/// String tables of the localized plugins, by load order position.
#[derive(Debug, Default)]
pub struct Names {
    tables: HashMap<usize, StringTables>,
    /// `sPickpocket`, read once ([`Names::pickpocket_text`]).
    pickpocket: std::sync::OnceLock<String>,
    /// `sSearch`, read once ([`Names::corpse_text`]).
    search: std::sync::OnceLock<String>,
    /// `sSteal` and `sStealFrom`, read once ([`Names::activate_text_for`]).
    steal: std::sync::OnceLock<String>,
    steal_from: std::sync::OnceLock<String>,
    /// `sWaitHere`, for a follower sent to a place.
    wait_here: std::sync::OnceLock<String>,
}

impl Names {
    /// Names over the given tables (by plugin position).
    pub fn from_tables(tables: HashMap<usize, StringTables>) -> Names {
        Names {
            tables,
            pickpocket: Default::default(),
            search: Default::default(),
            steal: Default::default(),
            steal_from: Default::default(),
            wait_here: Default::default(),
        }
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
        (
            Names {
                tables,
                pickpocket: Default::default(),
                search: Default::default(),
                steal: Default::default(),
                steal_from: Default::default(),
                wait_here: Default::default(),
            },
            problems,
        )
    }

    /// Number of plugins with string tables.
    pub fn plugins(&self) -> usize {
        self.tables.len()
    }

    /// The `FULL` name of the winning record of `id`.
    pub fn full(&self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        self.text(world, id, *b"FULL")
    }

    /// The short name (`SHRT`) of the winning record of `id`: an actor's.
    pub fn short(&self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        self.text(world, id, *b"SHRT")
    }

    /// The text of loading screen `id`: its `DESC`, which `LSCR` keeps in
    /// the `.strings` table, unlike a book's or a perk's (checked on every
    /// one of the game's).
    pub fn loading_tip(&self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        self.text(world, id, *b"DESC")
    }

    /// The description (`DESC`, from the long-text table) of the winning
    /// record of `id`: a perk's, a skill's or an item's.
    pub fn description(&self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        self.text_in(world, id, *b"DESC", StringTable::DlStrings)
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

    /// The descriptions of the actor values `edids` (a skill's, for the
    /// skills menu), in order.
    pub fn actor_value_descriptions(
        &self,
        world: &World<'_>,
        edids: &[&str],
    ) -> Vec<Option<String>> {
        self.resolve_in(
            sky_world::settings::actor_value_descriptions(world, edids),
            StringTable::DlStrings,
        )
    }

    fn resolve(&self, texts: Vec<Option<sky_world::settings::TextSetting>>) -> Vec<Option<String>> {
        self.resolve_in(texts, StringTable::Strings)
    }

    fn resolve_in(
        &self,
        texts: Vec<Option<sky_world::settings::TextSetting>>,
        table: StringTable,
    ) -> Vec<Option<String>> {
        let empty = StringTables::default();
        texts
            .into_iter()
            .map(|s| {
                let s = s?;
                let text = decode_lstring(&s.data, s.localized, table).ok()?;
                text.resolve(self.tables.get(&s.plugin).unwrap_or(&empty))
                    .map(str::to_owned)
            })
            .collect()
    }

    /// A localized text field `sig` of the winning record of `id`.
    fn text(&self, world: &World<'_>, id: GlobalFormId, sig: [u8; 4]) -> Option<String> {
        self.text_in(world, id, sig, StringTable::Strings)
    }

    /// [`Names::text`] from `table` when the plugin is localized.
    fn text_in(
        &self,
        world: &World<'_>,
        id: GlobalFormId,
        sig: [u8; 4],
        table: StringTable,
    ) -> Option<String> {
        world
            .with_record(id, |info, body| {
                let d = Subrecords::new(body.data())
                    .map_while(Result::ok)
                    .find(|s| s.signature == Signature(sig))?
                    .data;
                let s = decode_lstring(d, info.localized, table).ok()?;
                let empty = StringTables::default();
                let tables = self.tables.get(&info.plugin).unwrap_or(&empty);
                s.resolve(tables)
                    .map(str::to_owned)
                    .filter(|t| !t.is_empty())
            })?
            .ok()
            .flatten()
    }

    /// The texts of every `sig` field of the winning record of `id`, in
    /// order, an unreadable one empty: a message's buttons (`ITXT`).
    pub fn all_texts(&self, world: &World<'_>, id: GlobalFormId, sig: [u8; 4]) -> Vec<String> {
        let texts = world.with_record(id, |info, body| {
            let empty = StringTables::default();
            let tables = self.tables.get(&info.plugin).unwrap_or(&empty);
            Subrecords::new(body.data())
                .map_while(Result::ok)
                .filter(|s| s.signature == Signature(sig))
                .map(|s| {
                    decode_lstring(s.data, info.localized, StringTable::Strings)
                        .ok()
                        .and_then(|t| t.resolve(tables).map(str::to_owned))
                        .unwrap_or_default()
                })
                .collect()
        });
        texts.and_then(Result::ok).unwrap_or_default()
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
    /// references that cannot be activated by the player (statics, bases
    /// without a name).
    pub fn activate_text(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        lock: Option<u8>,
        open: bool,
        link: Option<&DoorLink>,
    ) -> Option<String> {
        self.activate_text_for(world, base, lock, open, link, false)
    }

    /// Whether a reference of `base` can be someone else's to take or
    /// use: an item, container, book, piece of furniture or plant.
    pub fn is_ownable(&self, world: &World<'_>, base: GlobalFormId) -> bool {
        matches!(
            Self::signature(world, base).as_ref(),
            Some(
                b"MISC"
                    | b"WEAP"
                    | b"ARMO"
                    | b"AMMO"
                    | b"ALCH"
                    | b"INGR"
                    | b"KEYM"
                    | b"SLGM"
                    | b"SCRL"
                    | b"BOOK"
                    | b"CONT"
                    | b"FURN"
                    | b"FLOR"
                    | b"TREE"
            )
        )
    }

    /// [`Names::activate_text`] for something that is someone else's
    /// (`owned`): taking an item is stealing it (`sSteal`) and searching
    /// a container is stealing from it (`sStealFrom`). The game's strings
    /// carry their own red markup. TODO(unverified): that `sStealFrom`
    /// is what the original shows over an owned container, and what it
    /// shows over a bed; beds keep their own verb.
    pub fn activate_text_for(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        lock: Option<u8>,
        open: bool,
        link: Option<&DoorLink>,
        owned: bool,
    ) -> Option<String> {
        self.activate_text_named(world, base, None, lock, open, link, owned)
    }

    /// [`Names::activate_text_for`] for something called `named` rather
    /// than by its record (an item the player named when enchanting it).
    #[allow(clippy::too_many_arguments)]
    pub fn activate_text_named(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        named: Option<String>,
        lock: Option<u8>,
        open: bool,
        link: Option<&DoorLink>,
        owned: bool,
    ) -> Option<String> {
        let sig = Self::signature(world, base)?;
        let gmst = |cell: &std::sync::OnceLock<String>, key: &str, fallback: &str| {
            cell.get_or_init(|| {
                self.setting_texts(world, &[key])
                    .pop()
                    .flatten()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| fallback.to_owned())
            })
            .clone()
        };
        let take = |names: &Names| {
            if owned {
                gmst(&names.steal, "sSteal", "Steal")
            } else {
                "Take".to_owned()
            }
        };
        let verb = match &sig {
            b"DOOR" if open && link.is_none() => "Close".to_owned(),
            b"DOOR" => "Open".to_owned(),
            b"CONT" if owned => gmst(&self.steal_from, "sStealFrom", "Steal from"),
            b"CONT" => "Search".to_owned(),
            b"NPC_" => "Talk".to_owned(),
            // TODO(unverified): the verb the original shows over a talking
            // activator (`RNAM` is its override, as an activator's; no
            // vanilla one has it).
            b"TACT" => self
                .text(world, base, *b"RNAM")
                .unwrap_or_else(|| "Talk".to_owned()),
            b"BOOK" if !world.is_spell_tome(base) => "Read".to_owned(),
            b"ACTI" | b"FLOR" | b"TREE" => self.text(world, base, *b"RNAM").unwrap_or_else(|| {
                if &sig != b"ACTI" {
                    "Harvest"
                } else {
                    "Activate"
                }
                .to_owned()
            }),
            b"FURN" => "Activate".to_owned(),
            b"MISC" | b"WEAP" | b"ARMO" | b"AMMO" | b"ALCH" | b"INGR" | b"KEYM" | b"SLGM"
            | b"SCRL" | b"BOOK" => take(self),
            _ => return None,
        };
        // A base without a name is not for the player (module docs); an
        // actor's may come from its template.
        let own = named.or_else(|| self.full(world, base));
        if own.is_none() && &sig != b"NPC_" {
            return None;
        }
        // Nor is a tree with nothing to harvest (no or a null `PFIG`).
        if &sig == b"TREE" && pick_role(world, base) != Some(PickRole::Activate) {
            return None;
        }
        let name = link
            .and_then(|l| self.destination(world, l))
            .or(own)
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

    /// Whether `base` is an actor's (`NPC_`).
    pub fn is_actor(&self, world: &World<'_>, base: GlobalFormId) -> bool {
        Self::signature(world, base) == Some(*b"NPC_")
    }

    /// The name of `reference`, of `base`: the one rule for every place
    /// that names an actor or another thing by its reference. An actor
    /// that takes its base data from a template has the template's name
    /// (picked as the reference picks it from a leveled list), its own
    /// when the template gives none. None when neither has one.
    pub fn name_of(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Option<String> {
        let named = Self::named_by(world, base, reference);
        self.full(world, named).or_else(|| self.full(world, base))
    }

    /// [`Names::name_of`] for the short name (`SHRT`).
    pub fn short_of(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Option<String> {
        let named = Self::named_by(world, base, reference);
        // A template's full name goes with the template's short name, not
        // with the one the actor's own record has.
        match self.full(world, named) {
            Some(_) => self.short(world, named),
            None => self.short(world, base),
        }
    }

    /// The record that names `reference`: `base`, or the end of its chain
    /// of templates for base data.
    fn named_by(world: &World<'_>, base: GlobalFormId, reference: GlobalFormId) -> GlobalFormId {
        sky_world::base_facts::base_facts(world, base, reference.0).map_or(base, |f| f.data_from)
    }

    /// The prompt for an actor of `base` the sneaking player may
    /// pickpocket: `sPickpocket` and its name, where its prompt would
    /// otherwise be to talk. None unless `base` is an actor (`NPC_`).
    pub fn pickpocket_text(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Option<String> {
        let name = self.name_of(world, base, reference);
        self.actor_text(
            world,
            base,
            name,
            &self.pickpocket,
            "sPickpocket",
            "Pickpocket",
        )
    }

    /// The prompt for the dead actor (or creature) `reference` of `base`:
    /// `sSearch` and its name ([`Names::name_of`]). None unless `base` is
    /// an actor (`NPC_`).
    pub fn corpse_text(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Option<String> {
        let name = self.name_of(world, base, reference);
        self.actor_text(world, base, name, &self.search, "sSearch", "Search")
    }

    /// The prompt of a place a follower may be sent to: `sWaitHere`, read
    /// once.
    pub fn wait_here_text(&self, world: &World<'_>) -> &str {
        self.wait_here.get_or_init(|| {
            self.setting_texts(world, &["sWaitHere"])
                .pop()
                .flatten()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Wait There".to_owned())
        })
    }

    /// The text of setting `key` (read once into `cell`, `fallback`
    /// without it) and `name`, for the actor base `base`.
    fn actor_text(
        &self,
        world: &World<'_>,
        base: GlobalFormId,
        name: Option<String>,
        cell: &std::sync::OnceLock<String>,
        key: &str,
        fallback: &str,
    ) -> Option<String> {
        if Self::signature(world, base)? != *b"NPC_" {
            return None;
        }
        let verb = cell.get_or_init(|| {
            self.setting_texts(world, &[key])
                .pop()
                .flatten()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| fallback.to_owned())
        });
        Some(match name {
            Some(name) if !name.is_empty() => format!("{verb} {name}"),
            _ => verb.clone(),
        })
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
