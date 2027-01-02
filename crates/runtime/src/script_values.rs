//! Quest script variables for the conditions asked where no VM is to hand.
//!
//! `GetVMQuestVariable` stands in conditions of perks, spells,
//! enchantments, story manager nodes and quests, which are evaluated from
//! the state alone, some of them inside a native while the VM runs. The
//! variables such records name are gathered once from the data, and their
//! values copied out of the VM before and after the scripts run: such a
//! condition reads the value of that moment, one update late at most.
//! One whose script is not attached reads 0. Not saved: the VM's own
//! snapshot holds the values.
//!
//! `GetVMScriptVariable` is not covered: of those records, only quests of
//! the five masters use it.

use std::collections::HashMap;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{Value, Vm};
use sky_records::condition::{Condition, condition_field};

use crate::handle::form_handle;
use crate::state::State;

/// `GetVMQuestVariable`.
const GET_VM_QUEST_VARIABLE: u16 = 629;
/// The record types scanned for it.
const SCANNED: [&[u8; 4]; 7] = [
    b"PERK", b"SPEL", b"ENCH", b"SCRL", b"MGEF", b"SMQN", b"QUST",
];
/// The branch nodes too.
const BRANCHES: &[u8; 4] = b"SMBN";
/// The most variables kept, against hostile data (the masters name about
/// a hundred).
const MAX_VARIABLES: usize = 4096;

/// A variable as a condition reads it.
pub(crate) fn number(v: Value) -> f32 {
    match v {
        Value::Int(i) => i as f32,
        Value::Float(f) => f,
        Value::Bool(b) => f32::from(u8::from(b)),
        Value::Object(_) => 1.0,
        _ => 0.0,
    }
}

/// Each variable a condition names, with its value at the last refresh.
#[derive(Default)]
pub(crate) struct ScriptValues {
    /// None: the data was not read yet.
    read: Option<HashMap<GlobalFormId, Vec<(String, f32)>>>,
}

impl ScriptValues {
    /// The value at the last refresh; None for a variable no scanned
    /// record names.
    pub(crate) fn get(&self, quest: GlobalFormId, name: &str) -> Option<f32> {
        let list = self.read.as_ref()?.get(&quest)?;
        let found = list.iter().find(|v| v.0.eq_ignore_ascii_case(name))?;
        Some(found.1)
    }
}

impl State {
    /// Reads which variables the records ask for, off the frame.
    pub(crate) fn warm_script_values(&mut self) {
        if self.script_values.read.is_some() {
            return;
        }
        let world = self.world.clone();
        let order = world.load_order();
        let mut read: HashMap<GlobalFormId, Vec<(String, f32)>> = HashMap::new();
        let mut count = 0;
        for &sig in SCANNED.iter().chain([&BRANCHES]) {
            for id in world.ids_with_signature(*sig) {
                let _ = world.with_record(id, |info, body| {
                    let mut conds: Vec<Condition<'_>> = Vec::new();
                    for s in Subrecords::new(body.data()).map_while(Result::ok) {
                        // A damaged condition is passed over here; the
                        // record's own reader says what is wrong.
                        let _ = condition_field(&mut conds, &s.signature.0, s.data);
                    }
                    for c in conds {
                        if c.function != GET_VM_QUEST_VARIABLE || count >= MAX_VARIABLES {
                            continue;
                        }
                        let quest = order.resolve(info.plugin, c.param1).ok();
                        let (Some(quest), Some(name)) = (quest, c.cis2_str()) else {
                            continue;
                        };
                        let list = read.entry(quest).or_default();
                        if !list.iter().any(|v| v.0.eq_ignore_ascii_case(&name)) {
                            list.push((name.into_owned(), 0.0));
                            count += 1;
                        }
                    }
                });
            }
        }
        self.script_values.read = Some(read);
    }

    /// Copies the values out of the VM.
    pub(crate) fn refresh_script_values(&mut self, vm: &Vm) {
        let Some(read) = &mut self.script_values.read else {
            return;
        };
        for (&quest, list) in read {
            let handle = form_handle(quest);
            for (name, value) in list {
                *value = vm.get_variable_on(handle, name).map_or(0.0, number);
            }
        }
    }
}
