//! Form lists, leveled list additions, location keyword data and the
//! event registrations.

use std::collections::{HashMap, HashSet};

use sky_loadorder::GlobalFormId;
use sky_papyrus::Handle;
use sky_records::{Flst, RecordView};

use crate::actors::MAX_ENTRIES;
use crate::state::State;

/// An event a script registered for. The sleep events are sent
/// (`time_skip`); nothing sends the tracked stats one yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// `RegisterForSleep`.
    Sleep,
    /// `RegisterForTrackedStatsEvent`.
    TrackedStats,
}

/// A form added to a leveled list at runtime (`LeveledItem.AddForm`,
/// `LeveledActor.AddForm`, `LeveledSpell.AddForm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeveledAddition {
    pub form: GlobalFormId,
    pub level: i32,
    /// 1 for lists that have no count (actors, spells).
    pub count: i32,
}

#[derive(Default)]
pub(crate) struct FormData {
    /// Form list contents: `LNAM` entries, then additions.
    pub(crate) form_lists: HashMap<GlobalFormId, Option<Vec<GlobalFormId>>>,
    pub(crate) leveled: HashMap<GlobalFormId, Vec<LeveledAddition>>,
    pub(crate) keyword_data: HashMap<(GlobalFormId, GlobalFormId), f32>,
    /// Lowercase script name: registrations belong to a script instance.
    pub(crate) registrations: HashSet<(Handle, String, EventKind)>,
    pub(crate) inventory_filters: HashMap<(Handle, String), Vec<GlobalFormId>>,
}

impl State {
    /// A form list's contents; None when `id` is not an `FLST`.
    fn form_list_mut(&mut self, id: GlobalFormId) -> Option<&mut Vec<GlobalFormId>> {
        if !self.forms.form_lists.contains_key(&id) {
            let world = self.world.clone();
            let order = world.load_order();
            let list = world
                .with_record(id, |info, body| {
                    (info.signature.0 == *b"FLST")
                        .then(|| Flst::decode(body, info.localized).ok())
                        .flatten()
                        .map(|l| {
                            l.forms
                                .iter()
                                .filter_map(|f| f.resolve(order, info.plugin).ok())
                                .collect::<Vec<_>>()
                        })
                })
                .and_then(Result::ok)
                .flatten();
            self.forms.form_lists.insert(id, list);
        }
        self.forms.form_lists.get_mut(&id)?.as_mut()
    }

    pub fn form_list(&mut self, id: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        self.form_list_mut(id).map(|l| l.clone())
    }

    /// `FormList.AddForm`: appended unless the list holds the form or
    /// [`MAX_ENTRIES`] already (CK wiki "AddForm - FormList": a list
    /// cannot hold an entry twice). False when nothing was added.
    pub fn form_list_add(&mut self, list: GlobalFormId, form: GlobalFormId) -> bool {
        if !self.exists(form) {
            return false;
        }
        match self.form_list_mut(list) {
            Some(l) if l.len() < MAX_ENTRIES && !l.contains(&form) => {
                l.push(form);
                true
            }
            _ => false,
        }
    }

    /// `Revert` on a leveled list.
    pub(crate) fn leveled_revert(&mut self, list: GlobalFormId) {
        if self.forms.leveled.remove(&list).is_some() {
            // What looks cached may have rolled what was added.
            self.actors.looked_states.clear();
        }
    }

    /// `AddForm` on a leveled list of Papyrus type `class`. False when
    /// `list` is not of that type, `form` does not exist or the list holds
    /// [`MAX_ENTRIES`] additions.
    pub fn leveled_add(
        &mut self,
        class: &str,
        list: GlobalFormId,
        form: GlobalFormId,
        level: i32,
        count: i32,
    ) -> bool {
        if self.form_type(list) != class || !self.exists(form) {
            return false;
        }
        let v = self.forms.leveled.entry(list).or_default();
        if v.len() >= MAX_ENTRIES {
            return false;
        }
        v.push(LeveledAddition { form, level, count });
        // What looks cached may have rolled this list.
        self.actors.looked_states.clear();
        true
    }

    pub fn leveled_additions(&self, list: GlobalFormId) -> Vec<LeveledAddition> {
        self.forms.leveled.get(&list).cloned().unwrap_or_default()
    }

    /// `Location.SetKeywordData`: false when `location` is not a location,
    /// `keyword` is not a keyword, or [`MAX_ENTRIES`] values are stored.
    pub fn set_keyword_data(
        &mut self,
        location: GlobalFormId,
        keyword: GlobalFormId,
        data: f32,
    ) -> bool {
        if self.form_type(location) != "Location" || self.form_type(keyword) != "Keyword" {
            return false;
        }
        let key = (location, keyword);
        if !self.forms.keyword_data.contains_key(&key)
            && self.forms.keyword_data.len() >= MAX_ENTRIES
        {
            return false;
        }
        self.forms.keyword_data.insert(key, data);
        true
    }

    /// `Location.GetKeywordData`: 0 when never set.
    pub fn keyword_data(&self, location: GlobalFormId, keyword: GlobalFormId) -> f32 {
        self.forms
            .keyword_data
            .get(&(location, keyword))
            .copied()
            .unwrap_or(0.0)
    }

    pub fn register_event(&mut self, handle: Handle, script: &str, kind: EventKind) {
        self.forms
            .registrations
            .insert((handle, script.to_ascii_lowercase(), kind));
    }

    pub fn is_registered(&self, handle: Handle, script: &str, kind: EventKind) -> bool {
        self.forms
            .registrations
            .contains(&(handle, script.to_ascii_lowercase(), kind))
    }

    /// `AddInventoryEventFilter`: a form once per script instance, up to
    /// [`MAX_ENTRIES`].
    pub fn add_inventory_filter(&mut self, handle: Handle, script: &str, form: GlobalFormId) {
        if !self.exists(form) {
            return;
        }
        let v = self
            .forms
            .inventory_filters
            .entry((handle, script.to_ascii_lowercase()))
            .or_default();
        if v.len() < MAX_ENTRIES && !v.contains(&form) {
            v.push(form);
        }
    }

    pub fn inventory_filters(&self, handle: Handle, script: &str) -> Vec<GlobalFormId> {
        self.forms
            .inventory_filters
            .get(&(handle, script.to_ascii_lowercase()))
            .cloned()
            .unwrap_or_default()
    }
}
