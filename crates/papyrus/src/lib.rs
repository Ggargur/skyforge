//! Papyrus virtual machine core (clean-room).
//!
//! Runs compiled Skyrim scripts parsed by `sky-pex`. Semantics come from the
//! public Creation Kit wiki (Papyrus language reference, Cast Reference,
//! Operator Reference, States, Events, Arrays, Utility.Wait*, threading
//! notes and the Papyrus INI `fUpdateBudgetMS` setting) and from what the
//! compiler emits (e.g. the generated `GotoState` that calls `onEndState`,
//! assigns `::State`, then calls `onBeginState`).
//!
//! # Interface
//!
//! - [`Vm::new`] takes a [`ScriptSource`] (scripts load lazily, by name, so
//!   the engine can serve `.pex` from its VFS) and a [`VmLog`] sink.
//! - [`Vm::attach`] binds a script to an engine object [`Handle`];
//!   [`Vm::set_native_type`] gives a script-less object its engine type;
//!   [`Vm::set_property`] / [`Vm::set_variable`] fill auto properties and
//!   variables (own or inherited, e.g. VMAD) without running code;
//!   [`Vm::set_property_via_setter`] queues the setter of a function-backed
//!   property instead;
//!   [`Vm::detach`] and [`Vm::remove_object`] free instances.
//! - [`Vm::register_native`] binds `Class.Function`; natives may return a
//!   value, an error, or suspend the stack ([`NativeResult::Suspend`] until
//!   [`Vm::resume`], or a timed [`NativeResult::Wait`]).
//! - [`Vm::send_event`], [`Vm::call_method`] and [`Vm::call_static`] queue
//!   green threads; [`Vm::update`] runs them within a time budget
//!   ([`DEFAULT_UPDATE_BUDGET`]), [`Vm::run_ops`] within an instruction
//!   budget (deterministic). [`Vm::advance_time`] drives timed waits.
//!   Results of `call_*` stacks are kept until [`Vm::take_result`]; callers
//!   must take them (event stacks are dropped when they end).
//!
//! # Semantics
//!
//! - Values: None, Int (i32, wrapping), Float (f32), Bool, String
//!   (case-insensitive `==`), Object (handle + the type it is seen as),
//!   Array (shared reference, 1..=128 elements from `new`).
//! - Names of scripts, functions, properties, variables and states are
//!   case-insensitive.
//! - Function lookup: for each class from the instance's own up through its
//!   parents, the current state's function, then the empty state's.
//!   `Parent.F()` starts at the parent of the calling function's class.
//! - Variables are private per class; properties are found through parents.
//! - A script instance runs one stack at a time: a stack that enters an
//!   instance takes its lock and keeps it until it moves to another
//!   instance, waits in a latent native or ends (the wiki's threading
//!   notes); other stacks wanting the instance wait.
//! - Events go to every attached script that handles them in some state
//!   (attach order), each on its own stack; the handler is chosen when the
//!   stack starts, from the script's state at that moment.
//! - Arrays cannot hold arrays: storing one logs an error and leaves the
//!   element unchanged; other values are cast to the array's element type.
//! - Errors are logged with a Papyrus.0.log-shaped stack trace and the
//!   failing operation yields None; execution continues. Calls on None,
//!   missing methods and unbound natives return None.
//!
//! # Unverified choices
//!
//! The public docs do not settle these; each is a documented guess:
//!
//! - Integer and float division (and modulus) by zero log "Cannot divide
//!   by zero" and yield 0.
//! - Float to String prints like `printf("%f")` ("1.000000"); infinities
//!   and NaN print as `inf`, `-inf`, `nan`.
//! - String to Int/Float parse like the C runtime's `atoi`/`atof` (longest
//!   decimal prefix, else 0; Int clamps on overflow). Float to Int truncates
//!   and saturates; NaN gives 0.
//! - Object to String prints `[Type < (XXXXXXXX)>]` with the handle in hex
//!   (the original prints the form's name and FormID); Array to String
//!   prints `[a, b, c]`. An array is true when it has elements.
//! - String `<`/`>` compare ASCII-case-insensitively. String interning
//!   keeps case (the original's case-folding interning quirk is not
//!   emulated).
//! - Out-of-range array access logs and reads None / writes nothing; a
//!   `new T[n]` outside 1..=128 logs and yields None; a None array has
//!   length 0 and `Find` gives -1.
//! - `RFind` with a negative or past-the-end start searches from the last
//!   element; `Find` clamps a negative start to 0.
//! - Function lookup order is per class, child first: the current state,
//!   then the empty state, then the parent (so a child's empty-state
//!   function hides a parent's state function).
//! - Lock scope: a stack holds one instance lock at a time, taken when it
//!   runs code in that instance and kept until it runs code in another
//!   instance, waits in a latent native or ends. Returning into a global
//!   function keeps the lock; while the stack is inside another instance,
//!   other stacks may enter the first one (the stack then waits to get
//!   back in, holding nothing while it waits, so two stacks can never wait
//!   for each other). The wiki's threading notes say one thread runs in a
//!   script at a time and the others queue, without a promised order. Here
//!   a waiting stack tries again on each turn of the run queue.
//! - Event handlers resolve when the stack starts, not when sent.
//! - `StrCat` results longer than [`MAX_STRING_LEN`] (1 MiB) are truncated
//!   with a warning.
//! - A wait with a NaN or negative time ends at the next update.
//! - A child without an auto state inherits its parent's. Entering the auto
//!   state on attach queues its `OnBeginState` (if it has code); `OnInit`
//!   is left to the engine.
//! - Scheduling is round-robin with [`VmConfig::slice_ops`] instructions
//!   per turn; the depth limit ([`VmConfig::max_stack_depth`], 512) and the
//!   runaway guard ([`VmConfig::runaway_ops`]: instructions without a
//!   native call or wait) are this VM's own safety nets. Both abort the
//!   stack with an error log.
//! - `Utility.Wait` counts real time outside menu mode, `WaitMenuMode` all
//!   real time and `WaitGameTime` game hours, as the wiki describes; the
//!   engine supplies the clocks through [`Vm::advance_time`].
//!
//! There is no global state: everything lives in the [`Vm`], and the same
//! calls in the same order give the same results and log.

mod collect;
mod exec;
mod link;
mod log;
mod snapshot;
pub mod value;
mod vm;

/// Script builder for synthetic tests (feature `testutil`).
#[cfg(feature = "testutil")]
pub mod testutil;

pub use link::LinkError;
pub use log::*;
pub use snapshot::*;
pub use value::*;
pub use vm::*;
