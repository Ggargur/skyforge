//! The favourites menu (`interface/favoritesmenu.swf`): one list, of what
//! the player marked, over the game.
//!
//! The movie's root clip is `MenuHolder.Menu_mc`, a `FavoritesMenu` whose
//! list is `List_mc` (names from the movie's own symbols and instances,
//! probed through the bridge on the base game's movie; TODO(unverified)
//! against another source):
//!
//! - `InitExtensions()` once, `SetPlatform(0, false)`.
//! - The entries go into `List_mc.EntriesA`, then `List_mc.InvalidateData()`.
//!   An entry has `text`, `equipState` (the mark: 1 equipped, 2 left, 3
//!   right, 4 both) and `hotkey` (from 0, -1 for none; the movie writes it
//!   before the name as "1. Iron Sword").
//! - A click or Enter sends `ItemSelect` for the highlighted entry, with no
//!   hand: the right button (the left hand) is the game's.
//! - `startFadeOut()` closes it, and `FadeDone` says the fade ended. The
//!   movie plays in again from its first frame (`MenuHolder`).
//!
//! The hotkey keys (1 to 8) and F (take the entry off) are the game's.
//!
//! # Sources
//!
//! `interface/favoritesmenu.swf` of the game's data: the names as the
//! running movie shows them. Its compiled ActionScript was read and
//! compared with this module (docs/clean-room.md, "The interface
//! movies"); nothing of the movie's code is here.

use super::*;

pub(super) const HOLDER: &str = "_root.MenuHolder";
pub(super) const ROOT: &str = "_root.MenuHolder.Menu_mc";
pub(super) const LIST: &str = "_root.MenuHolder.Menu_mc.List_mc";

/// One line of the favourites menu.
#[derive(Debug, Clone, PartialEq)]
pub struct FavoriteEntry {
    /// The game's id for it (a form), given back in [`ItemMenuEvent`]s.
    pub id: u64,
    pub name: String,
    pub mark: EquipMark,
    /// The hotkey, from 0 (key 1).
    pub hotkey: Option<u8>,
}

impl ItemMenu {
    /// Opens the favourites menu on `entries`.
    pub fn open_favorites(&mut self, entries: &[FavoriteEntry]) {
        self.show_movie();
        self.set_favorites(entries);
    }

    /// Shows `entries` (after a change), keeping the highlighted one.
    pub fn set_favorites(&mut self, entries: &[FavoriteEntry]) {
        let at = self.selected();
        let was = at.map(|i| self.favorites[i].id);
        let list: Vec<Value> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                obj(vec![
                    ("text", Value::String(e.name.clone())),
                    ("equipState", num(e.mark.state())),
                    ("hotkey", num(e.hotkey.map_or(-1.0, f64::from))),
                    ("skyforgeIndex", num(i as u32)),
                ])
            })
            .collect();
        self.favorites = entries.to_vec();
        self.menu.invoke(
            &format!("{LIST}.EntriesA.splice"),
            &[num(0), num(1_000_000)],
        );
        if !list.is_empty() {
            self.menu.invoke(&format!("{LIST}.EntriesA.push"), &list);
        }
        self.menu.invoke(&format!("{LIST}.InvalidateData"), &[]);
        if entries.is_empty() {
            return;
        }
        // The list takes its highlight from what is drawn in the middle,
        // so it is walked to the entry: the same one where it moved, or
        // the one now in its place.
        let to = entries
            .iter()
            .position(|e| Some(e.id) == was)
            .unwrap_or_else(|| at.unwrap_or(0).min(entries.len() - 1));
        let from = match self.menu.get(&format!("{LIST}.iSelectedIndex")) {
            Value::Number(n) if n >= 0.0 => (n as usize).min(entries.len() - 1),
            _ => {
                self.menu
                    .invoke(&format!("{LIST}.__set__selectedIndex"), &[num(0)]);
                0
            }
        };
        let step = if to > from {
            "moveSelectionDown"
        } else {
            "moveSelectionUp"
        };
        for _ in 0..to.abs_diff(from) {
            self.menu.invoke(&format!("{LIST}.{step}"), &[]);
        }
        // What the walk said (the focus sound) is not the player's doing.
        self.menu.take_calls();
    }

    /// The entries shown.
    pub fn favorite_entries(&self) -> &[FavoriteEntry] {
        &self.favorites
    }

    /// The game's own keys of the favourites menu; the arrows and Enter
    /// are the movie's.
    pub(super) fn favorites_key(&mut self, key: UiKey, down: bool) {
        match key {
            UiKey::Letter(k @ '1'..='8') => {
                if down && let Some(id) = self.selected_id() {
                    let slot = k as u8 - b'1';
                    self.events.push(ItemMenuEvent::Hotkey { id, slot });
                }
            }
            UiKey::Letter('f') => {
                if down && let Some(id) = self.selected_id() {
                    self.events.push(ItemMenuEvent::Favorite { id });
                }
            }
            UiKey::Letter('q') => {
                if down {
                    self.equip_left();
                }
            }
            UiKey::Letter('e') => self.menu.key(UiKey::Enter, down),
            UiKey::Tab => {
                if down {
                    self.close();
                }
            }
            _ => self.menu.key(key, down),
        }
    }
}
