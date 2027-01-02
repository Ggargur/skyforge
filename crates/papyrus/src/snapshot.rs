//! VM snapshots: everything a save game needs to resume scripts.
//!
//! [`Vm::snapshot`] copies the VM's mutable state into plain data
//! ([`VmSnapshot`]); [`Vm::restore`] puts it into a VM that has the same
//! natives bound and a script source serving the same scripts.
//!
//! What is kept:
//!
//! - Objects: engine type and attached scripts, in attach order.
//! - Script instances: variables (own and inherited, by class and name),
//!   current state, the stack holding the instance lock. Detached
//!   (freed) instances are kept freed so instance numbers stay stable.
//! - Arrays by identity: two variables sharing an array share it again
//!   after a restore.
//! - Every stack: frames (function, instruction pointer, locals, where the
//!   result goes), a start not yet taken, the event name, status, result,
//!   latent destination, wake time, held lock and runaway counter; the
//!   run queue order, the sleepers and the next stack id.
//! - The wait clocks.
//!
//! Scripts are named, never numbered: classes and functions are found
//! again by name, so link order may differ. Each frame records its
//! function's position within its script and a fingerprint (name,
//! parameter count, slot types, code length). A frame whose script no
//! longer links, or whose function changed, cannot resume: its whole stack
//! is dropped and counted in [`RestoreReport::stacks_dropped`] (the
//! original's "stack could not be loaded" case). Variables are restored by
//! name; one the script no longer declares is dropped and counted.
//!
//! Restoring validates every index (instances, stacks, arrays, slots,
//! instruction pointers), so a snapshot decoded from a hostile file cannot
//! make the VM panic later.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use crate::link::{CompiledFn, FnId, Operand, lower};
use crate::value::{ArrayRef, Handle, ObjRef, PStr, Value};
use crate::vm::{
    Dest, Frame, InstId, Instance, Stack, StackId, StackStatus, Target, Vm, WaitClock,
};

/// A value inside a snapshot. Arrays are indices into
/// [`VmSnapshot::arrays`].
#[derive(Clone, Debug, PartialEq)]
pub enum SnapValue {
    None,
    Int(i32),
    Float(f32),
    Bool(bool),
    String(PStr),
    Object { handle: Handle, class: PStr },
    Array(u32),
}

/// An object the VM knows.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapObject {
    pub handle: Handle,
    /// Engine type (`set_native_type`).
    pub native: Option<PStr>,
    /// Indices into [`VmSnapshot::instances`], attach order.
    pub instances: Vec<u32>,
}

/// One class's variables of an instance, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapBlock {
    pub class: PStr,
    pub vars: Vec<(PStr, SnapValue)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapInstance {
    pub handle: Handle,
    pub class: PStr,
    /// Detached: no variables, no events.
    pub freed: bool,
    pub blocks: Vec<SnapBlock>,
    pub state: PStr,
    pub lock: Option<u64>,
}

/// A function: its script, its position among the script's functions,
/// its name and fingerprint (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct SnapFunc {
    pub class: PStr,
    pub index: u32,
    pub name: PStr,
    pub fingerprint: u64,
}

/// Where a call's result goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapDest {
    Discard,
    StackResult,
    Local(u16),
    Var(u16),
    /// A parent's variable: classes up and slot.
    Inherited(u16, u16),
    State,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapFrame {
    pub func: SnapFunc,
    pub inst: Option<u32>,
    pub this: Option<(Handle, PStr)>,
    pub ip: u32,
    pub slots: Vec<SnapValue>,
    pub block: u32,
    pub dest: SnapDest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapTarget {
    pub func: SnapFunc,
    pub inst: Option<u32>,
    pub this: Option<(Handle, PStr)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapStatus {
    Running,
    Suspended,
    Waiting,
    Finished,
    Aborted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapStack {
    pub id: u64,
    pub frames: Vec<SnapFrame>,
    pub start: Option<(SnapTarget, Vec<SnapValue>)>,
    pub event: Option<PStr>,
    pub status: SnapStatus,
    pub result: Option<SnapValue>,
    pub pending: Option<SnapDest>,
    pub wake: Option<(WaitClock, f64)>,
    pub held: Option<u32>,
    pub ops_since_yield: u64,
    pub keep_result: bool,
}

/// The VM's mutable state as plain data. See the module docs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VmSnapshot {
    pub arrays: Vec<Vec<SnapValue>>,
    pub objects: Vec<SnapObject>,
    pub instances: Vec<SnapInstance>,
    pub stacks: Vec<SnapStack>,
    /// Run queue, front first.
    pub queue: Vec<u64>,
    pub next_stack: u64,
    /// Real, unpaused and game-hour wait clocks.
    pub clock: [f64; 3],
}

/// What [`Vm::restore`] could not bring back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// Instances whose script no longer links (their stacks go too).
    pub instances_dropped: usize,
    /// Stacks that cannot resume (see the module docs).
    pub stacks_dropped: usize,
    /// Variables the scripts no longer declare.
    pub variables_dropped: usize,
    /// Why, one line per drop (capped).
    pub notes: Vec<String>,
}

/// Notes kept in a [`RestoreReport`] at most.
const MAX_NOTES: usize = 64;

impl RestoreReport {
    fn note(&mut self, s: String) {
        if self.notes.len() < MAX_NOTES {
            self.notes.push(s);
        }
    }
}

/// FNV-1a over what makes a frame's instruction pointer and slots mean
/// the same thing.
pub(crate) fn fingerprint(f: &CompiledFn) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for &x in b {
            h ^= u64::from(x);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(lower(&f.name).as_bytes());
    eat(&(f.n_params as u64).to_le_bytes());
    eat(&(f.code.len() as u64).to_le_bytes());
    eat(&[u8::from(f.native), u8::from(f.global)]);
    for t in &f.slot_types {
        eat(format!("{t:?}").to_ascii_lowercase().as_bytes());
        eat(b";");
    }
    // The instructions themselves (opcodes and operands): an edit that
    // keeps the length must not resume at the old pointer in new code.
    // Names are case-insensitive in Papyrus.
    for ins in &f.code {
        eat(format!("{ins:?}").to_ascii_lowercase().as_bytes());
        eat(b";");
    }
    h
}

fn status_of(s: StackStatus) -> SnapStatus {
    match s {
        StackStatus::Running => SnapStatus::Running,
        StackStatus::Suspended => SnapStatus::Suspended,
        StackStatus::Waiting => SnapStatus::Waiting,
        StackStatus::Finished => SnapStatus::Finished,
        StackStatus::Aborted => SnapStatus::Aborted,
    }
}

fn status_from(s: SnapStatus) -> StackStatus {
    match s {
        SnapStatus::Running => StackStatus::Running,
        SnapStatus::Suspended => StackStatus::Suspended,
        SnapStatus::Waiting => StackStatus::Waiting,
        SnapStatus::Finished => StackStatus::Finished,
        SnapStatus::Aborted => StackStatus::Aborted,
    }
}

fn dest_of(d: &Dest) -> SnapDest {
    match d {
        Dest::Discard => SnapDest::Discard,
        Dest::StackResult => SnapDest::StackResult,
        Dest::Operand(Operand::Local(i)) => SnapDest::Local(*i),
        Dest::Operand(Operand::Var(i)) => SnapDest::Var(*i),
        Dest::Operand(Operand::Inherited { up, slot }) => SnapDest::Inherited(*up, *slot),
        Dest::Operand(Operand::State) => SnapDest::State,
        // Writes to these are dropped anyway.
        Dest::Operand(_) => SnapDest::Unknown,
    }
}

fn dest_from(d: SnapDest) -> Dest {
    match d {
        SnapDest::Discard => Dest::Discard,
        SnapDest::StackResult => Dest::StackResult,
        SnapDest::Local(i) => Dest::Operand(Operand::Local(i)),
        SnapDest::Var(i) => Dest::Operand(Operand::Var(i)),
        SnapDest::Inherited(up, slot) => Dest::Operand(Operand::Inherited { up, slot }),
        SnapDest::State => Dest::Operand(Operand::State),
        SnapDest::Unknown => Dest::Operand(Operand::Unknown),
    }
}

/// Collects arrays by identity while values are copied out.
#[derive(Default)]
struct Arrays {
    index: HashMap<usize, u32>,
    list: Vec<Vec<SnapValue>>,
}

impl Arrays {
    fn value(&mut self, v: &Value) -> SnapValue {
        match v {
            Value::None => SnapValue::None,
            Value::Int(i) => SnapValue::Int(*i),
            Value::Float(f) => SnapValue::Float(*f),
            Value::Bool(b) => SnapValue::Bool(*b),
            Value::String(s) => SnapValue::String(s.clone()),
            Value::Object(o) => SnapValue::Object {
                handle: o.handle,
                class: o.class.clone(),
            },
            Value::Array(a) => {
                if let Some(&i) = self.index.get(&a.identity()) {
                    return SnapValue::Array(i);
                }
                let i = self.list.len() as u32;
                self.index.insert(a.identity(), i);
                self.list.push(Vec::new());
                let elems: Vec<Value> = a.elements().clone();
                let out = elems.iter().map(|e| self.value(e)).collect();
                self.list[i as usize] = out;
                SnapValue::Array(i)
            }
        }
    }
}

/// Arrays rebuilt on restore, shared by index.
struct Rebuilt(Vec<ArrayRef>);

impl Rebuilt {
    fn value(&self, v: &SnapValue) -> Value {
        match v {
            SnapValue::None => Value::None,
            SnapValue::Int(i) => Value::Int(*i),
            SnapValue::Float(f) => Value::Float(*f),
            SnapValue::Bool(b) => Value::Bool(*b),
            SnapValue::String(s) => Value::String(s.clone()),
            SnapValue::Object { handle, class } => Value::Object(ObjRef {
                handle: *handle,
                class: class.clone(),
            }),
            SnapValue::Array(i) => self
                .0
                .get(*i as usize)
                .map_or(Value::None, |a| Value::Array(a.clone())),
        }
    }
}

impl Vm {
    /// `prints` caches fingerprints over one snapshot: thousands of
    /// stacks share a few functions.
    fn snap_func(&self, id: FnId, prints: &RefCell<HashMap<FnId, u64>>) -> SnapFunc {
        let f = &self.functions[id];
        let fingerprint = *prints
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| fingerprint(f));
        SnapFunc {
            class: self.classes[f.class].name.clone(),
            index: (id - self.fn_base[f.class]) as u32,
            name: f.name.clone(),
            fingerprint,
        }
    }

    /// The id of a compiled function (frames hold the `Arc`).
    fn fn_id(&self, f: &CompiledFn) -> FnId {
        let base = self.fn_base[f.class];
        let end = self
            .fn_base
            .get(f.class + 1)
            .copied()
            .unwrap_or(self.functions.len());
        (base..end.max(base))
            .find(|&i| std::ptr::eq(&*self.functions[i], f))
            .unwrap_or(base)
    }

    fn snap_this(this: &Option<ObjRef>) -> Option<(Handle, PStr)> {
        this.as_ref().map(|o| (o.handle, o.class.clone()))
    }

    /// Copy the VM's mutable state out. See the module docs.
    pub fn snapshot(&self) -> VmSnapshot {
        let mut arrays = Arrays::default();
        let prints = RefCell::new(HashMap::new());
        let instances = self
            .instances
            .iter()
            .map(|inst| {
                let freed = inst.blocks.is_empty() && !inst.chain.is_empty();
                let blocks = inst
                    .chain
                    .iter()
                    .zip(&inst.blocks)
                    .map(|(&c, vals)| SnapBlock {
                        class: self.classes[c].name.clone(),
                        vars: self.classes[c]
                            .vars
                            .iter()
                            .zip(vals)
                            .map(|(var, v)| (var.0.clone(), arrays.value(v)))
                            .collect(),
                    })
                    .collect();
                SnapInstance {
                    handle: inst.handle,
                    class: self.classes[inst.class].name.clone(),
                    freed,
                    blocks,
                    state: inst.state.clone(),
                    lock: inst.lock.map(|s| s.0),
                }
            })
            .collect();
        let objects = self
            .objects
            .iter()
            .map(|(&handle, e)| SnapObject {
                handle,
                native: e.native.map(|c| self.classes[c].name.clone()),
                instances: e.instances.iter().map(|&i| i as u32).collect(),
            })
            .collect();
        let stacks = self
            .stacks
            .values()
            .map(|st| SnapStack {
                id: st.id.0,
                frames: st
                    .frames
                    .iter()
                    .map(|f| SnapFrame {
                        func: self.snap_func(self.fn_id(&f.func), &prints),
                        inst: f.inst.map(|i| i as u32),
                        this: Self::snap_this(&f.this),
                        ip: f.ip as u32,
                        slots: f.slots.iter().map(|v| arrays.value(v)).collect(),
                        block: f.block as u32,
                        dest: dest_of(&f.dest),
                    })
                    .collect(),
                start: st.start.as_ref().map(|(t, args)| {
                    (
                        SnapTarget {
                            func: self.snap_func(t.func, &prints),
                            inst: t.inst.map(|i| i as u32),
                            this: Self::snap_this(&t.this),
                        },
                        args.iter().map(|v| arrays.value(v)).collect(),
                    )
                }),
                event: st.event.clone(),
                status: status_of(st.status),
                result: st.result.as_ref().map(|v| arrays.value(v)),
                pending: st.pending.as_ref().map(dest_of),
                wake: st.wake,
                held: st.held.map(|i| i as u32),
                ops_since_yield: st.ops_since_yield,
                keep_result: st.keep_result,
            })
            .collect();
        VmSnapshot {
            arrays: arrays.list,
            objects,
            instances,
            stacks,
            queue: self.queue.iter().map(|s| s.0).collect(),
            next_stack: self.next_stack,
            clock: [self.clock.real, self.clock.unpaused, self.clock.game_hours],
        }
    }

    /// Find a snapshot function again: its script must link and the
    /// function at that position must have the same fingerprint.
    fn find_func(&mut self, f: &SnapFunc) -> Result<FnId, String> {
        let c = self
            .class_id(&f.class)
            .map_err(|e| format!("script {} does not link: {e}", f.class))?;
        let base = self.fn_base[c];
        let end = self
            .fn_base
            .get(c + 1)
            .copied()
            .unwrap_or(self.functions.len());
        let id = base + f.index as usize;
        if id >= end || id >= self.functions.len() {
            return Err(format!("{}.{} is gone", f.class, f.name));
        }
        let func = &self.functions[id];
        if func.class != c || fingerprint(func) != f.fingerprint {
            return Err(format!("{}.{} changed", f.class, f.name));
        }
        Ok(id)
    }

    /// Replace the VM's objects, instances, stacks and clocks with a
    /// snapshot's. Natives and configuration stay. See the module docs.
    pub fn restore(&mut self, snap: &VmSnapshot) -> RestoreReport {
        let mut report = RestoreReport::default();
        self.instances.clear();
        self.objects.clear();
        self.stacks.clear();
        self.queue.clear();
        self.sleepers.clear();

        // Arrays first: elements may not be arrays (Papyrus forbids it,
        // and it keeps hostile snapshots free of cycles).
        let arrays = Rebuilt(
            snap.arrays
                .iter()
                .map(|_| ArrayRef::new(Vec::new()))
                .collect(),
        );
        for (a, elems) in arrays.0.iter().zip(&snap.arrays) {
            let vals = elems
                .iter()
                .map(|e| match e {
                    SnapValue::Array(_) => Value::None,
                    e => arrays.value(e),
                })
                .collect();
            *a.elements() = vals;
        }

        // Instances; old index to new.
        let mut inst_map: HashMap<u32, InstId> = HashMap::new();
        for (old, si) in snap.instances.iter().enumerate() {
            let c = match self.class_id(&si.class) {
                Ok(c) => c,
                Err(e) => {
                    report.instances_dropped += 1;
                    report.note(format!("instance of {}: {e}", si.class));
                    continue;
                }
            };
            let chain = self.chain(c);
            let mut blocks: Vec<Vec<Value>> = chain
                .iter()
                .map(|&k| self.classes[k].vars.iter().map(|v| v.2.clone()).collect())
                .collect();
            if si.freed {
                blocks = Vec::new();
            } else {
                for b in &si.blocks {
                    let key = lower(&b.class);
                    let Some(depth) = chain
                        .iter()
                        .position(|&k| lower(&self.classes[k].name) == key)
                    else {
                        report.variables_dropped += b.vars.len();
                        continue;
                    };
                    let class = &self.classes[chain[depth]];
                    for (name, v) in &b.vars {
                        match class.var_index.get(&lower(name)) {
                            Some(&slot) => {
                                if let Some(x) = blocks[depth].get_mut(slot as usize) {
                                    *x = arrays.value(v);
                                }
                            }
                            None => report.variables_dropped += 1,
                        }
                    }
                }
            }
            let state = if si.freed {
                PStr::from("")
            } else {
                self.strings.get(&si.state)
            };
            inst_map.insert(old as u32, self.instances.len());
            self.instances.push(Instance {
                handle: si.handle,
                class: c,
                chain,
                blocks,
                state,
                lock: None,
            });
        }

        for so in &snap.objects {
            let native = so.native.as_ref().and_then(|n| self.class_id(n).ok());
            let instances: Vec<InstId> = so
                .instances
                .iter()
                .filter_map(|i| inst_map.get(i).copied())
                .filter(|&i| self.instances[i].handle == so.handle)
                .collect();
            if native.is_none() && instances.is_empty() {
                continue;
            }
            let e = self.objects.entry(so.handle).or_default();
            e.native = e.native.or(native);
            for i in instances {
                if !e.instances.contains(&i) {
                    e.instances.push(i);
                }
            }
        }

        // Stacks.
        let mut seen = HashSet::new();
        let mut max_id = 0u64;
        for ss in &snap.stacks {
            if !seen.insert(ss.id) {
                report.stacks_dropped += 1;
                continue;
            }
            match self.restore_stack(ss, &inst_map, &arrays) {
                Ok(st) => {
                    max_id = max_id.max(ss.id);
                    self.stacks.insert(st.id, st);
                }
                Err(e) => {
                    report.stacks_dropped += 1;
                    report.note(format!("stack {}: {e}", ss.id));
                }
            }
        }

        // Locks only for stacks that came back and hold that instance.
        for (old, si) in snap.instances.iter().enumerate() {
            let (Some(&i), Some(lock)) = (inst_map.get(&(old as u32)), si.lock) else {
                continue;
            };
            if self
                .stacks
                .get(&StackId(lock))
                .is_some_and(|st| st.held == Some(i))
            {
                self.instances[i].lock = Some(StackId(lock));
            }
        }
        // A held lock the instance does not show is released.
        let held: Vec<(StackId, InstId)> = self
            .stacks
            .values()
            .filter_map(|st| st.held.map(|i| (st.id, i)))
            .collect();
        for (id, i) in held {
            if self.instances[i].lock != Some(id) {
                if self.instances[i].lock.is_none() {
                    self.instances[i].lock = Some(id);
                } else if let Some(st) = self.stacks.get_mut(&id) {
                    st.held = None;
                }
            }
        }

        // Queue: the saved order for runnable stacks, then any runnable
        // stack it missed; sleepers are the waiting stacks.
        let mut queued = HashSet::new();
        let mut queue = VecDeque::new();
        for &id in &snap.queue {
            let id = StackId(id);
            if self
                .stacks
                .get(&id)
                .is_some_and(|s| s.status == StackStatus::Running)
                && queued.insert(id)
            {
                queue.push_back(id);
            }
        }
        for (id, st) in &self.stacks {
            if st.status == StackStatus::Running && queued.insert(*id) {
                queue.push_back(*id);
            }
        }
        self.queue = queue;
        self.sleepers = self
            .stacks
            .values()
            .filter(|s| s.status == StackStatus::Waiting)
            .map(|s| s.id)
            .collect();
        self.next_stack = snap.next_stack.max(max_id.saturating_add(1)).max(1);
        let finite = |x: f64| if x.is_finite() { x } else { 0.0 };
        self.clock.real = finite(snap.clock[0]);
        self.clock.unpaused = finite(snap.clock[1]);
        self.clock.game_hours = finite(snap.clock[2]);
        report
    }

    fn restore_this(this: &Option<(Handle, PStr)>) -> Option<ObjRef> {
        this.as_ref().map(|(h, c)| ObjRef {
            handle: *h,
            class: c.clone(),
        })
    }

    fn restore_stack(
        &mut self,
        ss: &SnapStack,
        inst_map: &HashMap<u32, InstId>,
        arrays: &Rebuilt,
    ) -> Result<Stack, String> {
        let inst = |i: Option<u32>| -> Result<Option<InstId>, String> {
            match i {
                None => Ok(None),
                Some(i) => inst_map
                    .get(&i)
                    .copied()
                    .map(Some)
                    .ok_or_else(|| format!("instance {i} is gone")),
            }
        };
        if ss.frames.len() > self.cfg.max_stack_depth {
            return Err("too deep".into());
        }
        let mut frames = Vec::with_capacity(ss.frames.len());
        for sf in &ss.frames {
            let id = self.find_func(&sf.func)?;
            let func = self.functions[id].clone();
            if func.native {
                return Err(format!("{} is native", sf.func.name));
            }
            let fi = inst(sf.inst)?;
            if sf.ip as usize > func.code.len() {
                return Err(format!("{}: instruction out of range", sf.func.name));
            }
            if sf.slots.len() != func.slot_types.len() {
                return Err(format!("{}: slot count changed", sf.func.name));
            }
            let block = sf.block as usize;
            if let Some(i) = fi {
                let chain = &self.instances[i].chain;
                if chain.get(block) != Some(&func.class) {
                    return Err(format!("{}: instance mismatch", sf.func.name));
                }
            } else if block != 0 {
                return Err(format!("{}: block without instance", sf.func.name));
            }
            frames.push(Frame {
                func,
                inst: fi,
                this: Self::restore_this(&sf.this),
                ip: sf.ip as usize,
                slots: sf.slots.iter().map(|v| arrays.value(v)).collect(),
                block,
                dest: dest_from(sf.dest),
            });
        }
        let start = match &ss.start {
            None => None,
            Some((t, args)) => {
                let func = self.find_func(&t.func)?;
                Some((
                    Target {
                        func,
                        inst: inst(t.inst)?,
                        this: Self::restore_this(&t.this),
                    },
                    args.iter().map(|v| arrays.value(v)).collect(),
                ))
            }
        };
        // A stack may have no frames: a native called directly
        // (`call_static` on `Utility.Wait`) waits with none.
        let status = status_from(ss.status);
        let wake = match (status, ss.wake) {
            (StackStatus::Waiting, Some((c, at))) => {
                Some((c, if at.is_finite() { at } else { 0.0 }))
            }
            (StackStatus::Waiting, None) => return Err("waiting without a wake time".into()),
            _ => None,
        };
        Ok(Stack {
            id: StackId(ss.id),
            frames,
            start,
            event: ss.event.as_ref().map(|e| self.strings.get(e)),
            status,
            result: ss.result.as_ref().map(|v| arrays.value(v)),
            pending: ss.pending.map(dest_from),
            wake,
            held: inst(ss.held).ok().flatten(),
            ops_since_yield: ss.ops_since_yield,
            keep_result: ss.keep_result,
        })
    }
}
