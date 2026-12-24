//! The scripts an actor runs through its template.
//!
//! `ACBS` template flag "Use Script" gives an actor the scripts of its
//! `TPLT` template, down the chain while the next record has the flag too,
//! a leveled list picked for the reference as for its looks
//! ([`sky_world::actors::template_source`]).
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
use sky_records::actors::template_flags;
use sky_world::actors::{ActorRecords, Form, template_source};

use crate::handle::form_handle;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::scripts::{ScriptAttach, merge, own_scripts};

/// The most records followed, and the deepest a leveled list is looked in.
const MAX_CHAIN: usize = 16;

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

    /// Whether any entry of the leveled list `id` could bring a script: a
    /// pick is only made then, as making one keeps the reference's level.
    fn list_has_scripts(&mut self, id: GlobalFormId) -> bool {
        if let Some(&known) = self.scripted_lists.get(&id) {
            return known;
        }
        let world = lock(&self.shared).world.clone();
        let (mut queue, mut seen) = (vec![id], std::collections::HashSet::new());
        let mut found = false;
        while let Some(next) = queue.pop() {
            if found || !seen.insert(next) {
                continue;
            }
            match world.form(next) {
                Some(Form::LeveledNpc(l)) => queue.extend(l.entries.iter().map(|e| e.1)),
                Some(Form::Npc(n)) => {
                    found = !self.record_scripts(next).is_empty();
                    if n.template_flags & template_flags::SCRIPT != 0 {
                        queue.extend(n.template);
                    }
                }
                _ => {}
            }
        }
        self.scripted_lists.insert(id, found);
        found
    }

    /// The scripts of the base `base` of the reference `id`: its template's
    /// first where it uses them, then its own.
    pub(crate) fn base_object_scripts(
        &mut self,
        id: GlobalFormId,
        base: GlobalFormId,
    ) -> Vec<ScriptAttach> {
        let world = lock(&self.shared).world.clone();
        let mut chain = Vec::new();
        let mut next = Some(base);
        while let Some(at) = next.take() {
            if chain.len() >= MAX_CHAIN {
                break;
            }
            let (record, npc) = match world.form(at) {
                Some(Form::Npc(n)) => (at, n),
                Some(Form::LeveledNpc(_)) if self.list_has_scripts(at) => {
                    match template_source(&*world, at, 0, id.0) {
                        Ok(picked) => picked,
                        Err(_) => break,
                    }
                }
                _ => break,
            };
            if chain.contains(&record) {
                break;
            }
            chain.push(record);
            if npc.template_flags & template_flags::SCRIPT != 0 {
                next = npc.template;
            }
        }
        if chain.is_empty() {
            // Not an actor.
            return self.record_scripts(base);
        }
        let mut scripts = Vec::new();
        for record in chain.into_iter().rev() {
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
            let uses_template = matches!(world.form(base), Some(Form::Npc(n))
                if n.template_flags & template_flags::SCRIPT != 0);
            if !uses_template {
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
