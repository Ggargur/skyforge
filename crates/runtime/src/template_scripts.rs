//! The scripts an actor runs through its template.
//!
//! `ACBS` template flag "Use Script" gives an actor the scripts of its
//! `TPLT` template, down the chain while the next record has the flag too,
//! a leveled list picked for the reference as for its looks
//! ([`sky_world::base_facts::script_records`]).
//!
//! Scripts of the record's own beside the flag stay, their property values
//! winning on a script both carry. The CK wiki's "Template Data"
//! (<https://ck.uesp.net/wiki/Template_Data>) says they are ignored, which
//! the data speaks against: `MQ304Alduin` has the flag and is the only
//! record with `FXAlduinScript`, his death, and 197 records with the flag
//! and scripts of their own reach a template without any
//! (`masterAmbushScript` on leveled ambushers among them).
//! TODO(unverified): how the original joins the two.

use sky_loadorder::GlobalFormId;
use sky_world::base_facts::script_records;

use crate::handle::form_handle;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::scripts::{ScriptAttach, merge, own_scripts};

impl Runtime {
    fn record_scripts(&mut self, record: GlobalFormId) -> Vec<ScriptAttach> {
        if let Some(s) = self.base_scripts.get(&record) {
            return s.clone();
        }
        let world = lock(&self.shared).world.clone();
        let s = own_scripts(&world, record).unwrap_or_default();
        self.base_scripts.insert(record, s.clone());
        s
    }

    /// The scripts of the base `base` of the reference `id`: its template's
    /// first where it uses them, then its own.
    pub(crate) fn base_object_scripts(
        &mut self,
        id: GlobalFormId,
        base: GlobalFormId,
    ) -> Vec<ScriptAttach> {
        let world = lock(&self.shared).world.clone();
        let records = script_records(&*world, base, id.0);
        if records.is_empty() {
            // Not an actor.
            return self.record_scripts(base);
        }
        let mut scripts = Vec::new();
        for record in records {
            scripts = merge(scripts, self.record_scripts(record));
        }
        scripts
    }

    /// After a load: the references of a save from before template scripts
    /// get the ones they lack, `OnInit` sent to those alone. A persistent
    /// actor that has none attached gets all of its own, as at a new game.
    pub(crate) fn add_template_scripts(&mut self) {
        let world = lock(&self.shared).world.clone();
        let mut ids: Vec<GlobalFormId> = world.ids_with_signature(*b"ACHR");
        ids.retain(|&id| {
            world
                .with_record(id, |info, _| {
                    info.flags & crate::runtime::FLAG_PERSISTENT != 0
                        && info.flags & crate::runtime::FLAG_DELETED == 0
                })
                .and_then(|r| r.ok())
                .unwrap_or(false)
        });
        ids.extend(
            self.attached
                .keys()
                .filter_map(|&h| match crate::handle::handle_target(h) {
                    crate::handle::Target::Form(id) => Some(id),
                    _ => None,
                }),
        );
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let base = lock(&self.shared).reference(id).and_then(|r| r.base);
            let Some(base) = base else { continue };
            if script_records(&*world, base, id.0).len() < 2 {
                continue;
            }
            let handle = form_handle(id);
            if !self.attached.contains_key(&handle) {
                self.attach_form(id);
                continue;
            }
            let mut missing = self.form_scripts(id);
            let have = &self.attached[&handle];
            missing.retain(|s| !have.iter().any(|n| n.eq_ignore_ascii_case(&s.name)));
            for s in missing {
                if self.vm.attach(handle, &s.name).is_ok() {
                    self.attached
                        .entry(handle)
                        .or_default()
                        .push(s.name.clone());
                    self.fill_properties(handle, std::slice::from_ref(&s));
                    self.vm.send_event_to(handle, &s.name, "OnInit", vec![]);
                }
            }
        }
    }
}
