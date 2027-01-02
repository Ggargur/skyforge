//! The virtual machine: script loading, objects, natives and scheduling.

use crate::link::{Class, ClassId, CompiledFn, FnId, Interner, LinkError, Linker, lower};
use crate::log::{LogEntry, Severity, VmLog};
use crate::value::{Handle, ObjRef, PStr, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Supplies compiled scripts by name (e.g. `"Actor"` for `scripts/actor.pex`).
pub trait ScriptSource: Send {
    fn load(&mut self, name: &str) -> Option<Vec<u8>>;
}

/// Scripts held in memory, keyed case-insensitively.
#[derive(Default)]
pub struct MemorySource(HashMap<String, Vec<u8>>);

impl MemorySource {
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        self.0.insert(lower(name), data);
    }
}

impl ScriptSource for MemorySource {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.get(&lower(name)).cloned()
    }
}

/// Identifies a green thread (one event or call chain).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StackId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackStatus {
    /// Queued or running.
    Running,
    /// Inside a latent native until [`Vm::resume`].
    Suspended,
    /// In a timed wait (`Utility.Wait` and friends).
    Waiting,
    /// Done; the result is kept until [`Vm::take_result`].
    Finished,
    /// Killed by a stack overflow or the runaway guard.
    Aborted,
}

/// The clock a timed wait counts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitClock {
    /// Real seconds outside menu mode (`Utility.Wait`).
    Unpaused,
    /// Real seconds, menus included (`Utility.WaitMenuMode`).
    Real,
    /// Game hours (`Utility.WaitGameTime`).
    GameHours,
}

/// Arguments of a native call.
pub struct NativeCall<'a> {
    /// The receiver of a method call; `None` for global functions.
    pub this: Option<ObjRef>,
    pub args: &'a [Value],
    pub stack: StackId,
    /// Script that declares the native, as written there.
    pub class: &'a str,
    pub name: &'a str,
}

/// What a native returns.
#[derive(Clone, Debug)]
pub enum NativeResult {
    Return(Value),
    /// Latent: the stack sleeps until [`Vm::resume`] gives the result.
    Suspend,
    /// Latent: the stack sleeps for `amount` units of `clock`, then gets
    /// None.
    Wait {
        clock: WaitClock,
        amount: f64,
    },
    /// Logged as an error; the call returns None.
    Error(String),
    /// Like [`NativeResult::Return`], and the run ends there for the host
    /// to do what the call owes; the next run goes on with this stack
    /// first.
    ReturnToHost(Value),
}

type NativeFn = Box<dyn FnMut(&mut NativeCall<'_>) -> NativeResult + Send>;

/// Work done by one [`Vm::update`] or [`Vm::run_ops`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateStats {
    pub ops: u64,
    pub stacks_finished: u64,
}

/// The original's default `fUpdateBudgetMS` (Papyrus INI section):
/// 1.2 ms of script time per frame.
pub const DEFAULT_UPDATE_BUDGET: Duration = Duration::from_micros(1200);
/// Slow native calls kept between two takes ([`Vm::take_slow_natives`]).
pub const SLOW_NATIVES_KEPT: usize = 64;

/// Tunables. Defaults are documented choices, not verified values.
#[derive(Clone, Debug)]
pub struct VmConfig {
    /// Frames per stack before the stack is aborted.
    pub max_stack_depth: usize,
    /// Instructions a stack may run without calling a native or waiting
    /// before it is aborted as a runaway.
    pub runaway_ops: u64,
    /// Instructions a stack runs before the scheduler moves to the next.
    pub slice_ops: u64,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self {
            max_stack_depth: 512,
            runaway_ops: 1_000_000,
            slice_ops: 100,
        }
    }
}

/// Description of a linked function, for engines and tooling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionInfo {
    /// Script that declares it.
    pub class: PStr,
    pub name: PStr,
    pub native: bool,
    pub global: bool,
}

pub(crate) type InstId = usize;

pub(crate) struct Instance {
    pub handle: Handle,
    pub class: ClassId,
    /// The class then its ancestors.
    pub chain: Vec<ClassId>,
    /// Variables per class of `chain`.
    pub blocks: Vec<Vec<Value>>,
    pub state: PStr,
    /// Stack currently running inside this instance.
    pub lock: Option<StackId>,
}

#[derive(Default)]
pub(crate) struct ObjectEntry {
    pub native: Option<ClassId>,
    pub instances: Vec<InstId>,
}

/// What a call runs on.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub func: FnId,
    pub inst: Option<InstId>,
    pub this: Option<ObjRef>,
}

/// Where a call's result goes.
#[derive(Clone, Debug)]
pub(crate) enum Dest {
    Discard,
    /// Operand of the calling (then top) frame.
    Operand(crate::link::Operand),
    StackResult,
}

pub(crate) struct Frame {
    pub func: Arc<CompiledFn>,
    pub inst: Option<InstId>,
    pub this: Option<ObjRef>,
    pub ip: usize,
    pub slots: Vec<Value>,
    /// Index of the function's class in the instance chain.
    pub block: usize,
    pub dest: Dest,
}

pub(crate) struct Stack {
    pub id: StackId,
    pub frames: Vec<Frame>,
    pub start: Option<(Target, Vec<Value>)>,
    /// Event name: the handler is looked up again when the stack starts.
    pub event: Option<PStr>,
    pub status: StackStatus,
    pub result: Option<Value>,
    /// Destination of a latent native's result.
    pub pending: Option<Dest>,
    pub wake: Option<(WaitClock, f64)>,
    pub held: Option<InstId>,
    pub ops_since_yield: u64,
    pub keep_result: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Clock {
    pub real: f64,
    pub unpaused: f64,
    pub game_hours: f64,
}

/// The Papyrus VM. See the crate docs for semantics.
pub struct Vm {
    pub(crate) cfg: VmConfig,
    source: Box<dyn ScriptSource>,
    pub(crate) log: Box<dyn VmLog>,
    pub(crate) strings: Interner,
    pub(crate) classes: Vec<Class>,
    class_index: HashMap<String, ClassId>,
    linking: Vec<String>,
    pub(crate) functions: Vec<Arc<CompiledFn>>,
    /// First function of each class: a class's functions are contiguous.
    pub(crate) fn_base: Vec<FnId>,
    natives: HashMap<(String, String), NativeFn>,
    /// [`Vm::time_natives`]: the time a call is kept from, and those kept.
    natives_over: Option<Duration>,
    slow_natives: Vec<(String, Duration)>,
    pub(crate) instances: Vec<Instance>,
    pub(crate) objects: BTreeMap<Handle, ObjectEntry>,
    pub(crate) stacks: BTreeMap<StackId, Stack>,
    pub(crate) queue: VecDeque<StackId>,
    /// A native asked for the run to end ([`NativeResult::ReturnToHost`]).
    host_turn: bool,
    pub(crate) sleepers: Vec<StackId>,
    pub(crate) next_stack: u64,
    pub(crate) clock: Clock,
    /// Shared with `Utility.IsInMenuMode`.
    menu_mode: Arc<AtomicBool>,
}

pub(crate) enum Flow {
    Continue,
    /// The stack stopped running (latent native, abort, finish).
    Stop,
}

impl Vm {
    pub fn new(source: impl ScriptSource + 'static, log: impl VmLog + 'static) -> Vm {
        let mut vm = Vm {
            cfg: VmConfig::default(),
            source: Box::new(source),
            log: Box::new(log),
            strings: Interner::default(),
            classes: Vec::new(),
            class_index: HashMap::new(),
            linking: Vec::new(),
            functions: Vec::new(),
            fn_base: Vec::new(),
            natives: HashMap::new(),
            natives_over: None,
            slow_natives: Vec::new(),
            instances: Vec::new(),
            objects: BTreeMap::new(),
            stacks: BTreeMap::new(),
            queue: VecDeque::new(),
            host_turn: false,
            sleepers: Vec::new(),
            next_stack: 1,
            clock: Clock::default(),
            menu_mode: Arc::default(),
        };
        let wait = |clock| {
            move |c: &mut NativeCall<'_>| NativeResult::Wait {
                clock,
                amount: f64::from(c.args.first().map(Value::to_float).unwrap_or(0.0)),
            }
        };
        vm.register_native("Utility", "Wait", wait(WaitClock::Unpaused));
        vm.register_native("Utility", "WaitMenuMode", wait(WaitClock::Real));
        vm.register_native("Utility", "WaitGameTime", wait(WaitClock::GameHours));
        let menu = Arc::clone(&vm.menu_mode);
        vm.register_native("Utility", "IsInMenuMode", move |_: &mut NativeCall<'_>| {
            NativeResult::Return(Value::Bool(menu.load(Ordering::Relaxed)))
        });
        vm
    }

    pub fn config(&self) -> &VmConfig {
        &self.cfg
    }
    pub fn config_mut(&mut self) -> &mut VmConfig {
        &mut self.cfg
    }

    // ---------------------------------------------------------------- linking

    /// Load and link a script and its parents (case-insensitive name).
    pub fn link(&mut self, name: &str) -> Result<(), LinkError> {
        self.class_id(name).map(|_| ())
    }

    pub(crate) fn class_id(&mut self, name: &str) -> Result<ClassId, LinkError> {
        let key = lower(name);
        if let Some(&id) = self.class_index.get(&key) {
            return Ok(id);
        }
        if self.linking.contains(&key) {
            return Err(LinkError::Cycle {
                script: name.to_owned(),
            });
        }
        let data = self
            .source
            .load(name)
            .ok_or_else(|| LinkError::NotFound(name.to_owned()))?;
        let pex = sky_pex::Pex::parse(&data).map_err(|error| LinkError::Parse {
            script: name.to_owned(),
            error,
        })?;
        let obj = pex.objects.first().ok_or_else(|| LinkError::NoObject {
            script: name.to_owned(),
        })?;
        let parent_name = pex.name(obj.parent).to_string();
        let parent = if parent_name.is_empty() {
            None
        } else {
            self.linking.push(key.clone());
            let r = self.class_id(&parent_name);
            self.linking.pop();
            Some(r.map_err(|e| match e {
                LinkError::Cycle { .. } => LinkError::Cycle {
                    script: name.to_owned(),
                },
                source => LinkError::MissingParent {
                    script: name.to_owned(),
                    parent: parent_name.clone(),
                    source: Box::new(source),
                },
            })?)
        };
        let id = self.classes.len();
        let fn_mark = self.functions.len();
        let class = Linker::new(&pex, id, &mut self.strings, &mut self.functions)
            .link(parent, &self.classes)
            .inspect_err(|_| self.functions.truncate(fn_mark))?;
        self.classes.push(class);
        self.fn_base.push(fn_mark);
        self.class_index.insert(key, id);
        Ok(id)
    }

    pub(crate) fn known_class(&self, name: &str) -> Option<ClassId> {
        self.class_index.get(&lower(name)).copied()
    }

    /// Names of every linked script, in link order.
    pub fn linked_scripts(&self) -> Vec<PStr> {
        self.classes.iter().map(|c| c.name.clone()).collect()
    }

    /// Parent script of a linked script.
    pub fn parent_of(&self, name: &str) -> Option<PStr> {
        let c = self.known_class(name)?;
        let p = self.classes[c].parent?;
        Some(self.classes[p].name.clone())
    }

    /// Whether `class` is `ancestor` or derives from it (links both).
    pub fn is_a(&mut self, class: &str, ancestor: &str) -> bool {
        match (self.class_id(class), self.class_id(ancestor)) {
            (Ok(c), Ok(a)) => self.derives(c, a),
            _ => false,
        }
    }

    pub(crate) fn derives(&self, mut c: ClassId, ancestor: ClassId) -> bool {
        loop {
            if c == ancestor {
                return true;
            }
            match self.classes[c].parent {
                Some(p) => c = p,
                None => return false,
            }
        }
    }

    pub(crate) fn chain(&self, mut c: ClassId) -> Vec<ClassId> {
        let mut v = vec![c];
        while let Some(p) = self.classes[c].parent {
            v.push(p);
            c = p;
        }
        v
    }

    /// Function lookup: for each class from `class` up, the current state's
    /// version, then the empty state's.
    pub(crate) fn lookup(&self, class: ClassId, state: &str, name: &str) -> Option<FnId> {
        let name = lower(name);
        let state = lower(state);
        // The current state first, the script's own then those of the ones
        // it extends; the empty state after all of them (CK wiki "States
        // (Papyrus)", "How Functions Are Picked").
        let within = |state: &str| {
            std::iter::successors(Some(class), |&c| self.classes[c].parent)
                .find_map(|c| self.classes[c].states.get(state)?.get(&name).copied())
        };
        (!state.is_empty())
            .then(|| within(&state))
            .flatten()
            .or_else(|| within(""))
    }

    /// Find a function of a script (empty state, through parents).
    pub fn find_function(&mut self, class: &str, name: &str) -> Option<FunctionInfo> {
        let c = self.class_id(class).ok()?;
        let f = self.lookup(c, "", name)?;
        let f = &self.functions[f];
        Some(FunctionInfo {
            class: self.classes[f.class].name.clone(),
            name: f.name.clone(),
            native: f.native,
            global: f.global,
        })
    }

    /// Every native function declared by the linked scripts.
    pub fn declared_natives(&self) -> Vec<FunctionInfo> {
        self.functions
            .iter()
            .filter(|f| f.native)
            .map(|f| FunctionInfo {
                class: self.classes[f.class].name.clone(),
                name: f.name.clone(),
                native: true,
                global: f.global,
            })
            .collect()
    }

    // ---------------------------------------------------------------- natives

    /// Bind a native function (`class` is the script declaring it).
    pub fn register_native(
        &mut self,
        class: &str,
        name: &str,
        f: impl FnMut(&mut NativeCall<'_>) -> NativeResult + Send + 'static,
    ) {
        self.natives
            .insert((lower(class), lower(name)), Box::new(f));
    }

    /// Keeps each native call of `over` or longer for
    /// [`Vm::take_slow_natives`]; None, the start, times nothing. A native
    /// runs to its end whatever the budget: this finds those that hitch.
    pub fn time_natives(&mut self, over: Option<Duration>) {
        self.natives_over = over;
        if over.is_none() {
            self.slow_natives.clear();
        }
    }

    /// The calls kept since last asked (`Class.Function` and the time), the
    /// first [`SLOW_NATIVES_KEPT`] of them.
    pub fn take_slow_natives(&mut self) -> Vec<(String, Duration)> {
        std::mem::take(&mut self.slow_natives)
    }

    pub fn is_native_bound(&self, class: &str, name: &str) -> bool {
        self.natives.contains_key(&(lower(class), lower(name)))
    }

    // ---------------------------------------------------------------- objects

    /// Declare the engine type of an object (e.g. `Actor`) so casts and
    /// native method calls work without an attached script.
    pub fn set_native_type(&mut self, handle: Handle, class: &str) -> Result<(), LinkError> {
        let c = self.class_id(class)?;
        self.objects.entry(handle).or_default().native = Some(c);
        Ok(())
    }

    /// Attach a script to an object. Variables get their initial values and
    /// the instance enters its auto state; if that state has an
    /// `OnBeginState`, it is queued like an event.
    pub fn attach(&mut self, handle: Handle, script: &str) -> Result<ObjRef, LinkError> {
        let c = self.class_id(script)?;
        let name = self.classes[c].name.to_string();
        if let Some(e) = self.objects.get(&handle)
            && e.instances.iter().any(|&i| self.instances[i].class == c)
        {
            return Ok(ObjRef::new(handle, &name));
        }
        let chain = self.chain(c);
        let id = self.instances.len();
        self.instances.push(Instance {
            handle,
            class: c,
            chain,
            blocks: Vec::new(),
            state: self.strings.get(""),
            lock: None,
        });
        self.objects.entry(handle).or_default().instances.push(id);
        self.begin(id);
        Ok(ObjRef::new(handle, &name))
    }

    /// Reset the script `script` attached to `handle` in place: initial
    /// variables and the auto state again, with `OnBeginState` queued as
    /// [`Vm::attach`] does. The instance stays the same one, so stacks in
    /// it and events queued for it go on with the reset variables. Returns
    /// false when it was not attached.
    pub fn reset(&mut self, handle: Handle, script: &str) -> bool {
        let Some(i) = self.instance_of(handle, script) else {
            return false;
        };
        self.begin(i);
        true
    }

    /// Ends what runs inside the scripts of `objects`, before
    /// [`Vm::reset`]: events queued for them are dropped, a stack that began
    /// in one of them goes, and one that called into them returns from that
    /// call with None. Returns how many stacks ended or returned.
    pub fn end_runs(&mut self, objects: &HashSet<Handle>) -> usize {
        let old: HashSet<InstId> = objects
            .iter()
            .filter_map(|h| self.objects.get(h))
            .flat_map(|e| e.instances.iter().copied())
            .collect();
        if old.is_empty() {
            return 0;
        }
        let inside = |i: Option<InstId>| i.is_some_and(|i| old.contains(&i));
        let hit: Vec<(StackId, usize)> = self
            .stacks
            .values()
            // One that is over waits for its result to be taken.
            .filter(|st| !matches!(st.status, StackStatus::Finished | StackStatus::Aborted))
            .filter_map(|st| {
                let from = match &st.start {
                    Some((target, _)) => inside(target.inst).then_some(0),
                    None => st.frames.iter().position(|f| inside(f.inst)),
                };
                from.map(|from| (st.id, from))
            })
            .collect();
        for &(id, from) in &hit {
            let Some(mut st) = self.stacks.remove(&id) else {
                continue;
            };
            self.release(&mut st);
            if from == 0 {
                continue;
            }
            let dest = st.frames.drain(from..).next().map(|f| f.dest);
            st.pending = None;
            st.wake = None;
            if let Some(dest) = dest {
                self.write_dest(&mut st, dest, Value::None);
            }
            if st.status != StackStatus::Running {
                st.status = StackStatus::Running;
                // Whoever was to wake it from the old wait finds it gone:
                // a latent call it makes next is not cut short. One whose
                // result is wanted is found by its id and keeps it.
                if !st.keep_result {
                    st.id = StackId(self.next_stack);
                    self.next_stack = self.next_stack.saturating_add(1);
                }
                self.queue.push_back(st.id);
            }
            self.stacks.insert(st.id, st);
        }
        // No entry of what ended is left to be saved.
        let stacks = &self.stacks;
        self.sleepers
            .retain(|i| stacks.get(i).is_some_and(|s| s.wake.is_some()));
        self.queue.retain(|i| stacks.contains_key(i));
        hit.len()
    }

    /// Give instance `id` its initial variables and state.
    fn begin(&mut self, id: InstId) {
        let (handle, c) = (self.instances[id].handle, self.instances[id].class);
        let chain = &self.instances[id].chain;
        let blocks = chain
            .iter()
            .map(|&k| self.classes[k].vars.iter().map(|v| v.2.clone()).collect())
            .collect();
        // The most-derived declared auto state (UNVERIFIED: inherited when
        // the child declares none).
        let state = chain
            .iter()
            .map(|&k| self.classes[k].auto_state.clone())
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| self.strings.get(""));
        self.instances[id].blocks = blocks;
        self.instances[id].state = state.clone();
        if !state.is_empty()
            && let Some(f) = self.lookup(c, &state, "OnBeginState")
            && !self.functions[f].code.is_empty()
        {
            let this = Some(ObjRef::new(handle, self.classes[c].name.as_ref()));
            self.spawn(
                Target {
                    func: f,
                    inst: Some(id),
                    this,
                },
                vec![],
                false,
            );
        }
    }

    pub(crate) fn instance_of(&self, handle: Handle, script: &str) -> Option<InstId> {
        let c = self.known_class(script)?;
        let e = self.objects.get(&handle)?;
        e.instances
            .iter()
            .copied()
            .find(|&i| self.instances[i].class == c)
    }

    /// Chain depth and slot of variable `var` as seen from the script
    /// `script` on `handle`: its own variables first, then its parents'.
    fn variable_slot(
        &self,
        handle: Handle,
        script: &str,
        var: &str,
    ) -> Option<(InstId, usize, usize)> {
        let i = self.instance_of(handle, script)?;
        let key = lower(var);
        self.instances[i]
            .chain
            .iter()
            .enumerate()
            .find_map(|(depth, &c)| {
                self.classes[c]
                    .var_index
                    .get(&key)
                    .map(|&slot| (i, depth, slot as usize))
            })
    }

    /// Every variable of every script on `handle`, inherited ones too:
    /// (script, variable, value).
    pub fn variables_of(&self, handle: Handle) -> Vec<(String, String, Value)> {
        let Some(e) = self.objects.get(&handle) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for inst in e.instances.iter().map(|&i| &self.instances[i]) {
            let script = &self.classes[inst.class].name;
            for (depth, &c) in inst.chain.iter().enumerate() {
                for (var, &slot) in &self.classes[c].var_index {
                    let value = inst.blocks.get(depth).and_then(|b| b.get(slot as usize));
                    if let Some(v) = value {
                        out.push((script.to_string(), var.to_string(), v.clone()));
                    }
                }
            }
        }
        out
    }

    /// Read an object variable (or auto property backing variable) of the
    /// script `script` attached to `handle`, or of one of its parents.
    pub fn get_variable(&self, handle: Handle, script: &str, var: &str) -> Option<Value> {
        let (i, depth, slot) = self.variable_slot(handle, script, var)?;
        self.instances[i].blocks.get(depth)?.get(slot).cloned()
    }

    /// Read variable `var` from the first script attached to `handle`
    /// that has it (own or inherited): what a condition that names no
    /// script does (`GetVMScriptVariable`). Scripts are tried in attach
    /// order.
    pub fn get_variable_on(&self, handle: Handle, var: &str) -> Option<Value> {
        let key = lower(var);
        let e = self.objects.get(&handle)?;
        e.instances.iter().find_map(|&i| {
            let inst = &self.instances[i];
            inst.chain.iter().enumerate().find_map(|(depth, &c)| {
                let slot = *self.classes[c].var_index.get(&key)? as usize;
                inst.blocks.get(depth)?.get(slot).cloned()
            })
        })
    }

    /// Write an object variable directly (own or inherited); does not run
    /// setters. Returns false when there is no such variable.
    pub fn set_variable(&mut self, handle: Handle, script: &str, var: &str, v: Value) -> bool {
        let Some((i, depth, slot)) = self.variable_slot(handle, script, var) else {
            return false;
        };
        match self.instances[i]
            .blocks
            .get_mut(depth)
            .and_then(|b| b.get_mut(slot))
        {
            Some(x) => {
                *x = v;
                true
            }
            None => false,
        }
    }

    /// Fill an auto property (own or inherited) without running code, as
    /// the engine does with VMAD property values on load. Returns false
    /// when there is no such auto property (function-backed properties are
    /// not filled). The value is cast to the property's declared type, as
    /// the engine assigns it: an object becomes that script type (so a form
    /// carrying several scripts is seen through the right one), or None
    /// when the object is not one; array elements are cast likewise. A
    /// property whose object type cannot be loaded is not filled (false,
    /// with a warning).
    pub fn set_property(&mut self, handle: Handle, script: &str, prop: &str, v: Value) -> bool {
        let Some(i) = self.instance_of(handle, script) else {
            return false;
        };
        let key = lower(prop);
        let found = self.instances[i]
            .chain
            .iter()
            .enumerate()
            .find_map(|(depth, &c)| {
                self.classes[c]
                    .props
                    .get(&key)
                    .map(|p| (depth, c, p.auto_var))
            });
        let Some((depth, class, Some(slot))) = found else {
            return false;
        };
        let Some(ty) = self.classes[class]
            .vars
            .get(slot as usize)
            .map(|var| var.1.clone())
        else {
            return false;
        };
        let object_type = match &ty {
            crate::value::PType::Object(c) => Some(c.clone()),
            crate::value::PType::Array(e) => match &**e {
                crate::value::PType::Object(c) => Some(c.clone()),
                _ => None,
            },
            _ => None,
        };
        if let Some(c) = object_type
            && self.class_id(&c).is_err()
        {
            self.log.log(LogEntry {
                severity: Severity::Warning,
                message: format!(
                    "Property {prop} on {script} has type {c}, which could not be loaded; not filled"
                ),
                stack: Vec::new(),
            });
            return false;
        }
        let v = match (&ty, v) {
            (crate::value::PType::Array(elem), Value::Array(a)) => {
                let items: Vec<Value> = a.elements().clone();
                let cast = items.into_iter().map(|x| self.cast(x, elem)).collect();
                Value::Array(crate::value::ArrayRef::new(cast))
            }
            (ty, v) => self.cast(v, ty),
        };
        match self.instances[i]
            .blocks
            .get_mut(depth)
            .and_then(|b| b.get_mut(slot as usize))
        {
            Some(x) => {
                *x = v;
                true
            }
            None => false,
        }
    }

    /// Queue the setter of a function-backed property (own or inherited), as
    /// the engine does for a VMAD value the script cannot store directly:
    /// the value is cast to the setter's parameter type and the setter runs
    /// as a new stack on the next [`Vm::update`] / [`Vm::run_ops`], in queue
    /// order (so before an event queued afterwards). Returns None when the
    /// property is an auto property, has no setter or does not exist, or the
    /// script is not attached to `handle`; the stack ends silently.
    pub fn set_property_via_setter(
        &mut self,
        handle: Handle,
        script: &str,
        prop: &str,
        v: Value,
    ) -> Option<StackId> {
        let inst = self.instance_of(handle, script)?;
        let (_, auto, _, setter) = self.find_prop(inst, prop)?;
        let setter = setter.filter(|_| auto.is_none())?;
        let ty = self.functions.get(setter)?.slot_types.first()?.clone();
        let v = self.cast(v, &ty);
        let target = Target {
            func: setter,
            inst: Some(inst),
            this: Some(self.this_of(inst)),
        };
        Some(self.spawn(target, vec![v], false))
    }

    /// Detach the script `script` from `handle`, freeing its variables.
    /// Stacks already running in it finish against empty storage (reads
    /// give None); no new calls or events reach it. Returns false when it
    /// was not attached.
    pub fn detach(&mut self, handle: Handle, script: &str) -> bool {
        let Some(i) = self.instance_of(handle, script) else {
            return false;
        };
        self.free_instance(i);
        if let Some(e) = self.objects.get_mut(&handle) {
            e.instances.retain(|&x| x != i);
            if e.instances.is_empty() && e.native.is_none() {
                self.objects.remove(&handle);
            }
        }
        true
    }

    /// Forget an object: detach every script and its engine type. Returns
    /// how many scripts were detached.
    pub fn remove_object(&mut self, handle: Handle) -> usize {
        let Some(e) = self.objects.remove(&handle) else {
            return 0;
        };
        for &i in &e.instances {
            self.free_instance(i);
        }
        e.instances.len()
    }

    fn free_instance(&mut self, i: InstId) {
        if let Some(inst) = self.instances.get_mut(i) {
            inst.blocks = Vec::new();
            inst.state = PStr::from("");
        }
    }

    /// Current state of the script `script` attached to `handle`.
    pub fn state_of(&self, handle: Handle, script: &str) -> Option<PStr> {
        let i = self.instance_of(handle, script)?;
        Some(self.instances[i].state.clone())
    }

    /// Resolve a method on an object: the first attached script that is or
    /// derives from the reference's type, in its current state; otherwise
    /// the reference's type itself (natives on engine objects).
    pub(crate) fn resolve_method(&mut self, o: &ObjRef, name: &str) -> Option<Target> {
        let want = self.class_id(&o.class).ok()?;
        if let Some(e) = self.objects.get(&o.handle) {
            for &i in &e.instances {
                let inst = &self.instances[i];
                if self.derives(inst.class, want) {
                    let f = self.lookup(inst.class, &inst.state, name)?;
                    return Some(Target {
                        func: f,
                        inst: Some(i),
                        this: Some(ObjRef {
                            handle: o.handle,
                            class: self.classes[inst.class].name.clone(),
                        }),
                    });
                }
            }
        }
        let f = self.lookup(want, "", name)?;
        Some(Target {
            func: f,
            inst: None,
            this: Some(o.clone()),
        })
    }

    /// Instance of `o` that is (or derives from) its type.
    pub(crate) fn instance_for(&mut self, o: &ObjRef) -> Option<InstId> {
        let want = self.class_id(&o.class).ok()?;
        let e = self.objects.get(&o.handle)?;
        e.instances
            .iter()
            .copied()
            .find(|&i| self.derives(self.instances[i].class, want))
    }

    /// Whether the object behind `o` can be seen as `class`.
    pub(crate) fn object_is_a(&mut self, o: &ObjRef, class: &str) -> bool {
        let Ok(target) = self.class_id(class) else {
            return false;
        };
        if let Ok(c) = self.class_id(&o.class)
            && self.derives(c, target)
        {
            return true;
        }
        let Some(e) = self.objects.get(&o.handle) else {
            return false;
        };
        e.native.is_some_and(|n| self.derives(n, target))
            || e.instances
                .iter()
                .any(|&i| self.derives(self.instances[i].class, target))
    }

    // ----------------------------------------------------------------- stacks

    fn spawn(&mut self, target: Target, args: Vec<Value>, keep_result: bool) -> StackId {
        let id = StackId(self.next_stack);
        self.next_stack = self.next_stack.saturating_add(1);
        self.stacks.insert(
            id,
            Stack {
                id,
                frames: Vec::new(),
                start: Some((target, args)),
                event: None,
                status: StackStatus::Running,
                result: None,
                pending: None,
                wake: None,
                held: None,
                ops_since_yield: 0,
                keep_result,
            },
        );
        self.queue.push_back(id);
        id
    }

    fn finished_stack(&mut self, value: Value) -> StackId {
        let id = StackId(self.next_stack);
        self.next_stack = self.next_stack.saturating_add(1);
        self.stacks.insert(
            id,
            Stack {
                id,
                frames: Vec::new(),
                start: None,
                event: None,
                status: StackStatus::Finished,
                result: Some(value),
                pending: None,
                wake: None,
                held: None,
                ops_since_yield: 0,
                keep_result: true,
            },
        );
        id
    }

    /// Start a call chain running `name` on `obj`. An unknown method is
    /// logged and the stack finishes at once with None.
    pub fn call_method(&mut self, obj: ObjRef, name: &str, args: Vec<Value>) -> StackId {
        match self.resolve_method(&obj, name) {
            Some(t) => self.spawn(t, args, true),
            None => {
                self.error(
                    None,
                    format!(
                        "Method {name} not found on {}. Aborting call and returning None",
                        obj.class
                    ),
                );
                self.finished_stack(Value::None)
            }
        }
    }

    /// Start a call chain running the global function `class.name`.
    pub fn call_static(
        &mut self,
        class: &str,
        name: &str,
        args: Vec<Value>,
    ) -> Result<StackId, LinkError> {
        let c = self.class_id(class)?;
        Ok(match self.lookup(c, "", name) {
            Some(f) => self.spawn(
                Target {
                    func: f,
                    inst: None,
                    this: None,
                },
                args,
                true,
            ),
            None => {
                self.error(
                    None,
                    format!("Static function {name} not found on {class}. Aborting call and returning None"),
                );
                self.finished_stack(Value::None)
            }
        })
    }

    /// Queue event `name` to every script attached to `handle`, in attach
    /// order, one stack per script that handles it in any state. The
    /// handler is chosen when the stack starts, from the state the script
    /// is in then (current state, empty state, then parents); a script with
    /// no handler in that state does nothing. Returns how many were queued.
    pub fn send_event(&mut self, handle: Handle, name: &str, args: Vec<Value>) -> usize {
        self.queue_event(handle, None, name, args)
    }

    /// [`Vm::send_event`] for the event a script has before all else: each
    /// instance is taken by its handler at once, so that a call from
    /// another script waits for it to end.
    pub fn send_event_first(&mut self, handle: Handle, name: &str) -> usize {
        let from = self.next_stack;
        let n = self.queue_event(handle, None, name, Vec::new());
        for id in from..self.next_stack {
            let Some(st) = self.stacks.get_mut(&StackId(id)) else {
                continue;
            };
            let Some(i) = st.start.as_ref().and_then(|(t, _)| t.inst) else {
                continue;
            };
            if self.instances[i].lock.is_none() {
                self.instances[i].lock = Some(st.id);
                st.held = Some(i);
            }
        }
        n
    }

    /// Like [`Vm::send_event`], but only to the scripts on `handle` that are
    /// or derive from `script` (e.g. the script that registered for an
    /// update). An unknown script reaches nothing.
    pub fn send_event_to(
        &mut self,
        handle: Handle,
        script: &str,
        name: &str,
        args: Vec<Value>,
    ) -> usize {
        let Ok(c) = self.class_id(script) else {
            return 0;
        };
        self.queue_event(handle, Some(c), name, args)
    }

    /// Whether a script on `handle` handles event `name` itself, in any
    /// state: the empty events the game's base scripts declare
    /// (`ObjectReference.OnHit` and the like) do not count.
    pub fn handles_event(&self, handle: Handle, name: &str) -> bool {
        const BASE: [&str; 4] = ["form", "objectreference", "alias", "referencealias"];
        let Some(e) = self.objects.get(&handle) else {
            return false;
        };
        let key = lower(name);
        e.instances.iter().any(|&i| {
            self.instances[i].chain.iter().any(|&c| {
                let class = &self.classes[c];
                let base = BASE.iter().any(|b| class.name.eq_ignore_ascii_case(b));
                !base && class.states.values().any(|m| m.contains_key(&key))
            })
        })
    }

    fn queue_event(
        &mut self,
        handle: Handle,
        only: Option<ClassId>,
        name: &str,
        args: Vec<Value>,
    ) -> usize {
        let Some(e) = self.objects.get(&handle) else {
            return 0;
        };
        let key = lower(name);
        let mut targets = Vec::new();
        for &i in &e.instances {
            let inst = &self.instances[i];
            if only.is_some_and(|c| !inst.chain.contains(&c)) {
                continue;
            }
            let handler = inst.chain.iter().find_map(|&c| {
                self.classes[c]
                    .states
                    .values()
                    .find_map(|m| m.get(&key).copied())
            });
            if let Some(f) = handler {
                targets.push(Target {
                    func: f,
                    inst: Some(i),
                    this: Some(ObjRef {
                        handle,
                        class: self.classes[inst.class].name.clone(),
                    }),
                });
            }
        }
        let n = targets.len();
        let event = self.strings.get(name);
        for t in targets {
            let id = self.spawn(t, args.clone(), false);
            if let Some(st) = self.stacks.get_mut(&id) {
                st.event = Some(event.clone());
            }
        }
        n
    }

    pub fn stack_status(&self, id: StackId) -> Option<StackStatus> {
        self.stacks.get(&id).map(|s| s.status)
    }

    /// Take the result of a finished call chain (None while it runs).
    pub fn take_result(&mut self, id: StackId) -> Option<Value> {
        match self.stacks.get(&id)?.status {
            StackStatus::Finished => self
                .stacks
                .remove(&id)
                .map(|s| s.result.unwrap_or_default()),
            StackStatus::Aborted => {
                self.stacks.remove(&id);
                None
            }
            _ => None,
        }
    }

    /// Give a latent native's result to a suspended stack and requeue it.
    pub fn resume(&mut self, id: StackId, value: Value) -> bool {
        let Some(mut st) = self.stacks.remove(&id) else {
            return false;
        };
        let ok = st.status == StackStatus::Suspended;
        if ok {
            let dest = st.pending.take().unwrap_or(Dest::Discard);
            self.write_dest(&mut st, dest, value);
            st.status = StackStatus::Running;
            self.queue.push_back(id);
        }
        self.stacks.insert(id, st);
        ok
    }

    /// Whether a menu that pauses the game is up, as last told to
    /// [`Vm::advance_time`] (`Utility.IsInMenuMode`).
    pub fn menu_mode(&self) -> bool {
        self.menu_mode.load(Ordering::Relaxed)
    }

    /// Advance the clocks timed waits count on. `menu_mode` stops the
    /// clock of `Utility.Wait`; game hours are given by the engine.
    pub fn advance_time(&mut self, real: Duration, menu_mode: bool, game_hours: f64) {
        let s = real.as_secs_f64();
        self.menu_mode.store(menu_mode, Ordering::Relaxed);
        self.clock.real += s;
        if !menu_mode {
            self.clock.unpaused += s;
        }
        self.clock.game_hours += game_hours;
    }

    fn now(&self, clock: WaitClock) -> f64 {
        match clock {
            WaitClock::Unpaused => self.clock.unpaused,
            WaitClock::Real => self.clock.real,
            WaitClock::GameHours => self.clock.game_hours,
        }
    }

    pub(crate) fn sleep(&mut self, st: &mut Stack, clock: WaitClock, amount: f64) {
        // NaN or negative waits end at the next update.
        let amount = if amount > 0.0 { amount } else { 0.0 };
        st.wake = Some((clock, self.now(clock) + amount));
        st.status = StackStatus::Waiting;
        self.sleepers.push(st.id);
    }

    fn wake_sleepers(&mut self) {
        let sleepers = std::mem::take(&mut self.sleepers);
        for id in sleepers {
            let Some(mut st) = self.stacks.remove(&id) else {
                continue;
            };
            match st.wake {
                Some((clock, at)) if self.now(clock) >= at => {
                    st.wake = None;
                    let dest = st.pending.take().unwrap_or(Dest::Discard);
                    self.write_dest(&mut st, dest, Value::None);
                    st.status = StackStatus::Running;
                    self.queue.push_back(id);
                }
                Some(_) => self.sleepers.push(id),
                None => {}
            }
            self.stacks.insert(id, st);
        }
    }

    // -------------------------------------------------------------- scheduler

    /// Run stacks round-robin until `budget` is used (the original's
    /// `fUpdateBudgetMS`) or nothing is runnable.
    pub fn update(&mut self, budget: Duration) -> UpdateStats {
        let start = Instant::now();
        self.run(u64::MAX, Some((start, budget)), true)
    }

    /// Like [`Vm::update`] but bounded by instruction count: deterministic.
    pub fn run_ops(&mut self, max_ops: u64) -> UpdateStats {
        self.run(max_ops, None, true)
    }

    /// [`Vm::run_ops`] that continues the same update: sleeping stacks are
    /// not woken again, so a wait of zero seconds (which ends at the next
    /// update) does not resume inside the update that started it. A host
    /// that runs the VM in several slices per frame calls [`Vm::run_ops`]
    /// for the first and this for the rest.
    pub fn run_ops_resume(&mut self, max_ops: u64) -> UpdateStats {
        self.run(max_ops, None, false)
    }

    fn run(
        &mut self,
        max_ops: u64,
        deadline: Option<(Instant, Duration)>,
        wake: bool,
    ) -> UpdateStats {
        if wake {
            self.wake_sleepers();
        }
        let mut stats = UpdateStats::default();
        let mut idle = 0usize;
        while stats.ops < max_ops {
            if let Some((t, b)) = deadline
                && t.elapsed() >= b
            {
                break;
            }
            let Some(id) = self.queue.pop_front() else {
                break;
            };
            let Some(mut st) = self.stacks.remove(&id) else {
                continue;
            };
            let slice = self.cfg.slice_ops.max(1).min(max_ops - stats.ops);
            let used = self.run_slice(&mut st, slice);
            stats.ops += used;
            // Count only stacks that made no progress and are still
            // runnable (blocked on an instance lock).
            idle = if used == 0 && st.status == StackStatus::Running {
                idle + 1
            } else {
                0
            };
            let host_turn = std::mem::take(&mut self.host_turn);
            match st.status {
                // It keeps its lock and its turn.
                StackStatus::Running if host_turn => self.queue.push_front(id),
                StackStatus::Running => self.queue.push_back(id),
                StackStatus::Finished | StackStatus::Aborted => {
                    stats.stacks_finished += 1;
                    self.release(&mut st);
                }
                _ => self.release(&mut st),
            }
            let keep = st.keep_result
                || !matches!(st.status, StackStatus::Finished | StackStatus::Aborted);
            if keep {
                self.stacks.insert(id, st);
            }
            if host_turn || idle > self.queue.len() {
                break;
            }
        }
        stats
    }

    fn release(&mut self, st: &mut Stack) {
        if let Some(i) = st.held.take()
            && let Some(inst) = self.instances.get_mut(i)
            && inst.lock == Some(st.id)
        {
            inst.lock = None;
        }
    }

    /// Run up to `n` instructions; returns how many ran.
    fn run_slice(&mut self, st: &mut Stack, n: u64) -> u64 {
        if let Some((target, args)) = st.start.take() {
            if let Some(i) = target.inst
                && !self.acquire(st, i)
            {
                st.start = Some((target, args));
                return 0;
            }
            let mut target = target;
            if let (Some(name), Some(i)) = (st.event.take(), target.inst) {
                let inst = &self.instances[i];
                match self.lookup(inst.class, &inst.state, &name) {
                    Some(f) => target.func = f,
                    None => {
                        st.status = StackStatus::Finished;
                        return 0;
                    }
                }
            }
            if let Flow::Stop = self.invoke(st, target, args, Dest::StackResult) {
                return 0;
            }
        }
        let mut used = 0;
        while used < n {
            if st.frames.is_empty() {
                st.status = StackStatus::Finished;
                break;
            }
            if let Some(i) = st.frames.last().and_then(|f| f.inst)
                && !self.acquire(st, i)
            {
                break;
            }
            used += 1;
            st.ops_since_yield += 1;
            if st.ops_since_yield > self.cfg.runaway_ops {
                let msg = format!(
                    "Runaway script: stack {} ran {} instructions without calling a native or waiting, aborting stack",
                    st.id.0, self.cfg.runaway_ops
                );
                self.error(Some(st), msg);
                st.status = StackStatus::Aborted;
                break;
            }
            if let Flow::Stop = self.step(st) {
                break;
            }
        }
        if st.status == StackStatus::Running && st.frames.is_empty() && st.start.is_none() {
            st.status = StackStatus::Finished;
        }
        used
    }

    /// Take the instance lock for `st` (one stack inside a script instance
    /// at a time). The lock it held on another instance is released first,
    /// also when it has to wait: a stack never holds one instance while
    /// waiting for another, so no two can wait for each other.
    fn acquire(&mut self, st: &mut Stack, i: InstId) -> bool {
        if st.held == Some(i) {
            return true;
        }
        self.release(st);
        match self.instances[i].lock {
            Some(other) if other != st.id => false,
            _ => {
                self.instances[i].lock = Some(st.id);
                st.held = Some(i);
                true
            }
        }
    }

    // ---------------------------------------------------------------- calls

    pub(crate) fn invoke(
        &mut self,
        st: &mut Stack,
        target: Target,
        args: Vec<Value>,
        dest: Dest,
    ) -> Flow {
        let func = self.functions[target.func].clone();
        if func.native {
            st.ops_since_yield = 0;
            let class = self.classes[func.class].name.clone();
            let key = (lower(&class), lower(&func.name));
            let receiver = target.this.clone();
            let mut call = NativeCall {
                this: target.this,
                args: &args,
                stack: st.id,
                class: &class,
                name: &func.name,
            };
            let timed = self.natives_over.map(|over| (over, Instant::now()));
            let result = self.natives.get_mut(&key).map(|f| f(&mut call));
            if let Some((over, start)) = timed
                && self.slow_natives.len() < SLOW_NATIVES_KEPT
                && start.elapsed() >= over
            {
                self.slow_natives
                    .push((format!("{class}.{}", func.name), start.elapsed()));
            }
            return match result {
                Some(NativeResult::Return(v)) => {
                    self.write_dest(st, dest, v);
                    Flow::Continue
                }
                Some(NativeResult::ReturnToHost(v)) => {
                    self.write_dest(st, dest, v);
                    self.host_turn = true;
                    Flow::Stop
                }
                Some(NativeResult::Suspend) => {
                    st.pending = Some(dest);
                    st.status = StackStatus::Suspended;
                    Flow::Stop
                }
                Some(NativeResult::Wait { clock, amount }) => {
                    st.pending = Some(dest);
                    self.sleep(st, clock, amount);
                    Flow::Stop
                }
                Some(NativeResult::Error(msg)) => {
                    self.native_error(st, receiver.as_ref(), &class, &func.name, msg);
                    self.write_dest(st, dest, Value::None);
                    Flow::Continue
                }
                None => {
                    let msg = format!("Unbound native function \"{}\" called", func.name);
                    self.native_error(st, receiver.as_ref(), &class, &func.name, msg);
                    self.write_dest(st, dest, Value::None);
                    Flow::Continue
                }
            };
        }
        if st.frames.len() >= self.cfg.max_stack_depth {
            let msg = format!(
                "Stack overflow: more than {} nested calls calling {}.{}(), aborting stack",
                self.cfg.max_stack_depth, self.classes[func.class].name, func.name
            );
            self.error(Some(st), msg);
            st.status = StackStatus::Aborted;
            return Flow::Stop;
        }
        let mut slots = Vec::with_capacity(func.slot_types.len());
        let mut args = args.into_iter();
        for (i, ty) in func.slot_types.iter().enumerate() {
            let v = if i < func.n_params {
                args.next()
                    .map(|v| coerce(v, ty))
                    .unwrap_or_else(|| ty.default_value())
            } else {
                ty.default_value()
            };
            slots.push(v);
        }
        let block = target
            .inst
            .and_then(|i| {
                self.instances[i]
                    .chain
                    .iter()
                    .position(|&c| c == func.class)
            })
            .unwrap_or(0);
        st.frames.push(Frame {
            func,
            inst: target.inst,
            this: target.this,
            ip: 0,
            slots,
            block,
            dest,
        });
        Flow::Continue
    }

    pub(crate) fn write_dest(&mut self, st: &mut Stack, dest: Dest, v: Value) {
        match dest {
            Dest::Discard => {}
            Dest::StackResult => st.result = Some(v),
            Dest::Operand(op) => {
                if let Some(f) = st.frames.last_mut() {
                    self.write(f, &op, v);
                }
            }
        }
    }

    // ---------------------------------------------------------------- logging

    /// Stack trace lines, innermost first, like the original's log.
    pub(crate) fn trace(&self, st: &Stack) -> Vec<String> {
        st.frames
            .iter()
            .rev()
            .map(|f| {
                let this = describe(f.this.as_ref());
                let class = &self.classes[f.func.class];
                let line = f
                    .func
                    .lines
                    .get(f.ip.saturating_sub(1))
                    .map(|l| l.to_string())
                    .unwrap_or_else(|| "?".to_owned());
                format!(
                    "{this}.{}.{}() - \"{}\" Line {line}",
                    class.name, f.func.name, class.source
                )
            })
            .collect()
    }

    /// Error raised inside a native: its frame heads the stack trace.
    fn native_error(
        &mut self,
        st: &Stack,
        this: Option<&ObjRef>,
        class: &str,
        name: &str,
        message: String,
    ) {
        let mut stack = vec![format!(
            "{}.{class}.{name}() - \"<native>\" Line ?",
            describe(this)
        )];
        stack.extend(self.trace(st));
        self.log.log(LogEntry {
            severity: Severity::Error,
            message,
            stack,
        });
    }

    /// Writes a warning from the host (no script stack) to the VM log.
    pub fn host_warning(&mut self, message: String) {
        self.log.log(LogEntry {
            severity: Severity::Warning,
            message,
            stack: Vec::new(),
        });
    }

    pub(crate) fn warn(&mut self, st: &Stack, message: String) {
        let stack = self.trace(st);
        self.log.log(LogEntry {
            severity: Severity::Warning,
            message,
            stack,
        });
    }

    pub(crate) fn error(&mut self, st: Option<&Stack>, message: String) {
        let stack = st.map(|s| self.trace(s)).unwrap_or_default();
        self.log.log(LogEntry {
            severity: Severity::Error,
            message,
            stack,
        });
    }
}

/// How a frame's receiver prints in a stack trace.
fn describe(this: Option<&ObjRef>) -> String {
    match this {
        Some(o) => Value::Object(o.clone()).to_pstring(),
        None => "<unknown self>".to_owned(),
    }
}

/// Convert a call argument to the parameter type where Papyrus would
/// (Int <-> Float); other values are passed through.
fn coerce(v: Value, ty: &crate::value::PType) -> Value {
    use crate::value::PType;
    match (ty, &v) {
        (PType::Int, Value::Float(_)) => Value::Int(v.to_int()),
        (PType::Float, Value::Int(_)) => Value::Float(v.to_float()),
        _ => v,
    }
}
