//! The player's favourites: the items, spells, powers and shouts marked
//! with F in the inventory and magic menus, and the keys 1 to 8 given to
//! them in the favourites menu.
//!
//! A favourite is a base form, as SKSE's `Game.IsObjectFavorited` and
//! `Game.GetHotkeyBoundObject` have it (the latter numbers the keys from
//! 0, as [`Favorite::hotkey`] does): all of a stack is one favourite, and
//! an enchanted copy made at play, being a form of its own, is another.
//!
//! A favourite ends with what it marks: the last of an item leaving the
//! player (dropped, sold, stored, used up or taken by a script), a spell
//! or shout removed. Community sources say the original forgets a dropped
//! or used-up item's mark and key (mods exist to restore them); they are
//! not official. TODO(unverified): the items a jailer takes, and that a
//! tempered copy of a stack is the same favourite as the rest (one stack
//! holds one quality here).

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use crate::natives::lock;
use crate::state::State;

/// Hotkeys (`Hotkey1` to `Hotkey8` of `controlmap.txt`).
pub const HOTKEYS: u8 = 8;

/// Favourites kept at most.
pub const MAX_FAVORITES: usize = 1024;

/// One favourite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Favorite {
    pub form: GlobalFormId,
    /// The hotkey, from 0 (key 1) to 7.
    pub hotkey: Option<u8>,
}

/// Saved favourites ([`crate::RuntimeSnapshot::favorites`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FavoritesSnapshot {
    /// Sorted by form.
    pub entries: Vec<Favorite>,
}

impl FavoritesSnapshot {
    /// Whether a save may hold this: what a decoder refuses. More than
    /// [`MAX_FAVORITES`], a form twice (the list is sorted), a hotkey
    /// past the last or given twice.
    pub fn check(&self) -> Result<(), String> {
        if self.entries.len() > MAX_FAVORITES {
            return Err(format!("{} favourites", self.entries.len()));
        }
        if self.entries.windows(2).any(|w| w[0].form >= w[1].form) {
            return Err("a favourite listed twice".into());
        }
        let mut taken = [false; HOTKEYS as usize];
        for key in self.entries.iter().filter_map(|e| e.hotkey) {
            match taken.get_mut(usize::from(key)) {
                Some(t) if !*t => *t = true,
                Some(_) => return Err(format!("hotkey {key} given twice")),
                None => return Err(format!("hotkey {key}")),
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct FavoritesData {
    map: BTreeMap<GlobalFormId, Option<u8>>,
}

impl FavoritesData {
    pub(crate) fn snapshot(&self) -> FavoritesSnapshot {
        FavoritesSnapshot {
            entries: self
                .map
                .iter()
                .map(|(&form, &hotkey)| Favorite { form, hotkey })
                .collect(),
        }
    }

    pub(crate) fn restore(&mut self, s: &FavoritesSnapshot) {
        self.map.clear();
        for e in s.entries.iter().take(MAX_FAVORITES) {
            let key = e
                .hotkey
                .filter(|&k| k < HOTKEYS && !self.map.values().any(|&h| h == Some(k)));
            self.map.insert(e.form, key);
        }
    }
}

impl State {
    /// `form` is no favourite any more (nor on a key).
    pub(crate) fn forget_favorite(&mut self, form: GlobalFormId) {
        self.favorites.map.remove(&form);
    }
}

impl crate::runtime::Runtime {
    /// Whether `form` is a favourite.
    pub fn is_favorite(&self, form: GlobalFormId) -> bool {
        lock(&self.shared).favorites.map.contains_key(&form)
    }

    /// The favourites, sorted by form.
    pub fn favorites(&self) -> Vec<Favorite> {
        lock(&self.shared).favorites.snapshot().entries
    }

    /// Marks or unmarks `form`; true when it is a favourite afterwards
    /// (a mark past [`MAX_FAVORITES`] is refused). The caller decides what
    /// may be marked.
    pub fn toggle_favorite(&mut self, form: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let map = &mut st.favorites.map;
        if map.remove(&form).is_some() || map.len() >= MAX_FAVORITES {
            return false;
        }
        map.insert(form, None);
        true
    }

    /// Gives the favourite `form` the hotkey `key` (from 0), taking it
    /// from whatever had it; the key it already has is taken away. False
    /// when `form` is no favourite or there is no such key.
    pub fn assign_hotkey(&mut self, form: GlobalFormId, key: u8) -> bool {
        let mut st = lock(&self.shared);
        let map = &mut st.favorites.map;
        let Some(&had) = map.get(&form) else {
            return false;
        };
        if key >= HOTKEYS {
            return false;
        }
        for h in map.values_mut() {
            if *h == Some(key) {
                *h = None;
            }
        }
        map.insert(form, (had != Some(key)).then_some(key));
        true
    }

    /// The favourite on the hotkey `key` (from 0).
    pub fn hotkey_form(&self, key: u8) -> Option<GlobalFormId> {
        let st = lock(&self.shared);
        st.favorites
            .map
            .iter()
            .find(|&(_, &h)| h == Some(key))
            .map(|(&f, _)| f)
    }
}
