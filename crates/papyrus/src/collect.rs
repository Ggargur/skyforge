//! What still holds an object the host wants gone, and the room the
//! detached instances took.

use std::collections::{HashMap, HashSet};

use crate::value::{Handle, Value};
use crate::vm::{InstId, Vm};

/// Detached instances kept before the rest are renumbered.
const COMPACT_OVER: usize = 256;

fn refers<'a>(values: impl IntoIterator<Item = &'a Value>, out: &mut Vec<Handle>) {
    for v in values {
        match v {
            Value::Object(o) => out.push(o.handle),
            // Arrays hold no arrays.
            Value::Array(a) => out.extend(a.elements().iter().filter_map(|e| match e {
                Value::Object(o) => Some(o.handle),
                _ => None,
            })),
            _ => {}
        }
    }
}

impl Vm {
    /// Whether any script is attached to `handle`.
    pub fn has_scripts(&self, handle: Handle) -> bool {
        (self.objects.get(&handle)).is_some_and(|e| !e.instances.is_empty())
    }

    /// Of the objects `gone`, those something still holds: a variable or a
    /// property of a script that stays (or of one of `gone` that is held
    /// itself), or a running function.
    pub fn held_of(&self, gone: &HashSet<Handle>) -> HashSet<Handle> {
        let mut found = Vec::new();
        for i in self.instances.iter().filter(|i| !gone.contains(&i.handle)) {
            refers(i.blocks.iter().flatten(), &mut found);
        }
        let on = |i: Option<InstId>| i.and_then(|i| self.instances.get(i)).map(|i| i.handle);
        for st in self.stacks.values() {
            for f in &st.frames {
                found.extend(on(f.inst));
                found.extend(f.this.as_ref().map(|o| o.handle));
                refers(&f.slots, &mut found);
            }
            if let Some((target, args)) = &st.start {
                found.extend(on(target.inst));
                refers(args, &mut found);
            }
            refers(&st.result, &mut found);
        }
        let mut held = HashSet::new();
        while let Some(h) = found.pop() {
            if !gone.contains(&h) || !held.insert(h) {
                continue;
            }
            for &i in self.objects.get(&h).map_or(&[][..], |e| &e.instances) {
                refers(self.instances[i].blocks.iter().flatten(), &mut found);
            }
        }
        held
    }

    /// Drops the detached instances that nothing runs in, renumbering the
    /// rest, once there are many: saves keep every number.
    pub fn compact(&mut self) {
        let mut used: HashSet<InstId> = self
            .objects
            .values()
            .flat_map(|e| e.instances.iter().copied())
            .collect();
        for st in self.stacks.values() {
            used.extend(st.held);
            used.extend(st.frames.iter().filter_map(|f| f.inst));
            used.extend(st.start.as_ref().and_then(|(t, _)| t.inst));
        }
        if self.instances.len() - used.len() <= COMPACT_OVER {
            return;
        }
        let mut new = HashMap::new();
        let old = std::mem::take(&mut self.instances);
        for (i, inst) in old.into_iter().enumerate() {
            if used.contains(&i) {
                new.insert(i, self.instances.len());
                self.instances.push(inst);
            }
        }
        let renumber = |i: &mut InstId| *i = new.get(i).copied().unwrap_or(*i);
        for e in self.objects.values_mut() {
            e.instances.iter_mut().for_each(renumber);
        }
        for st in self.stacks.values_mut() {
            st.held.iter_mut().for_each(renumber);
            st.frames
                .iter_mut()
                .flat_map(|f| &mut f.inst)
                .for_each(renumber);
            st.start
                .iter_mut()
                .flat_map(|(t, _)| &mut t.inst)
                .for_each(renumber);
        }
    }
}
