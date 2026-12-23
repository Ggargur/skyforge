//! Linking: turn a parsed PEX object into a class with resolved operands.
//!
//! Identifiers are resolved once here (parameter/local slot, object
//! variable slot, `self`, `::State`), so the interpreter never looks names
//! up by string. Names are case-insensitive, as in Papyrus.

use crate::value::{PStr, PType, Value};
use sky_pex::{DebugFunctionKind, Function, Instruction, Opcode, Pex, PropertyBody};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) type ClassId = usize;
pub(crate) type FnId = usize;

/// Why a script could not be loaded or linked.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("script {0} not found")]
    NotFound(String),
    #[error("script {script} failed to parse: {error}")]
    Parse {
        script: String,
        error: sky_pex::Error,
    },
    #[error("script {script} has no object")]
    NoObject { script: String },
    #[error("script {script} extends {parent}, which could not be loaded")]
    MissingParent {
        script: String,
        parent: String,
        #[source]
        source: Box<LinkError>,
    },
    #[error("script {script}: too many {what} (more than 65535)")]
    TooLarge { script: String, what: &'static str },
    #[error("script {script} is part of an inheritance cycle")]
    Cycle { script: String },
    #[error("script {script}, function {function}: {error}")]
    BadCode {
        script: String,
        function: String,
        error: sky_pex::ArgError,
    },
}

/// Where an instruction argument reads from or writes to.
#[derive(Clone, Debug)]
pub(crate) enum Operand {
    /// Parameter or local slot of the frame.
    Local(u16),
    /// Object variable slot of the function's own class.
    Var(u16),
    /// The variable behind an auto property a parent declares (`::X_var`),
    /// `up` classes above the function's own, which compiled children name
    /// directly.
    Inherited {
        up: u16,
        slot: u16,
    },
    /// The compiler's `::State` pseudo-variable (the instance's state).
    State,
    SelfRef,
    Const(Value),
    /// Undeclared identifier: reads None, writes are dropped.
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum BinOp {
    IAdd,
    FAdd,
    ISub,
    FSub,
    IMul,
    FMul,
    IDiv,
    FDiv,
    IMod,
    CmpEq,
    CmpLt,
    CmpLe,
    CmpGt,
    CmpGe,
    StrCat,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum UnOp {
    Not,
    INeg,
    FNeg,
    Assign,
}

#[derive(Clone, Debug)]
pub(crate) enum Ins {
    Nop,
    Bin(BinOp, Operand, Operand, Operand),
    Un(UnOp, Operand, Operand),
    Cast(Operand, Operand, PType),
    Jmp(i32),
    JmpIf(bool, Operand, i32),
    CallMethod {
        name: PStr,
        obj: Operand,
        dest: Operand,
        args: Vec<Operand>,
    },
    CallParent {
        name: PStr,
        dest: Operand,
        args: Vec<Operand>,
    },
    CallStatic {
        class: PStr,
        name: PStr,
        dest: Operand,
        args: Vec<Operand>,
    },
    Return(Operand),
    PropGet {
        name: PStr,
        obj: Operand,
        dest: Operand,
    },
    PropSet {
        name: PStr,
        obj: Operand,
        value: Operand,
    },
    ArrayCreate(Operand, Operand, PType),
    ArrayLength(Operand, Operand),
    ArrayGet(Operand, Operand, Operand),
    /// Array, index, value, element type of the array.
    ArraySet(Operand, Operand, Operand, PType),
    ArrayFind {
        arr: Operand,
        dest: Operand,
        value: Operand,
        start: Operand,
        reverse: bool,
    },
}

/// A linked function.
#[derive(Debug)]
pub(crate) struct CompiledFn {
    pub name: PStr,
    pub class: ClassId,
    pub native: bool,
    pub global: bool,
    /// Types of parameters then locals.
    pub slot_types: Vec<PType>,
    pub n_params: usize,
    pub code: Vec<Ins>,
    /// Source line per instruction (empty without debug info).
    pub lines: Vec<u16>,
}

#[derive(Debug)]
pub(crate) struct PropDef {
    pub auto_var: Option<u16>,
    pub getter: Option<FnId>,
    pub setter: Option<FnId>,
}

#[derive(Debug)]
pub(crate) struct Class {
    pub name: PStr,
    pub parent: Option<ClassId>,
    pub source: PStr,
    pub auto_state: PStr,
    /// Object variables: name, type, initial value.
    pub vars: Vec<(PStr, PType, Value)>,
    pub var_index: HashMap<String, u16>,
    pub props: HashMap<String, PropDef>,
    /// Lowercase state name -> lowercase function name -> function.
    pub states: HashMap<String, HashMap<String, FnId>>,
}

/// String interner owned by the VM (no global state).
#[derive(Default)]
pub(crate) struct Interner(HashMap<String, PStr>);

impl Interner {
    pub fn get(&mut self, s: &str) -> PStr {
        if let Some(p) = self.0.get(s) {
            return p.clone();
        }
        let p = PStr::from(s);
        self.0.insert(s.to_owned(), p.clone());
        p
    }
}

pub(crate) fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Initial value of an object variable: the stored literal converted to
/// the declared type, or the type's default when there is none.
fn initial(v: Value, ty: &PType) -> Value {
    match (ty, v) {
        (_, Value::None) => ty.default_value(),
        (PType::Int, v) => Value::Int(v.to_int()),
        (PType::Float, v) => Value::Float(v.to_float()),
        (PType::Bool, v) => Value::Bool(v.truthy()),
        (PType::String, v) => Value::String(PStr::from(v.to_pstring())),
        (_, v) => v,
    }
}

pub(crate) fn literal(pex: &Pex, v: &sky_pex::Value, strings: &mut Interner) -> Value {
    match v {
        sky_pex::Value::Null | sky_pex::Value::Identifier(_) => Value::None,
        sky_pex::Value::String(i) => Value::String(strings.get(&pex.name(*i))),
        sky_pex::Value::Int(i) => Value::Int(*i),
        sky_pex::Value::Float(f) => Value::Float(*f),
        sky_pex::Value::Bool(b) => Value::Bool(*b),
    }
}

/// Everything needed to compile one script's functions.
pub(crate) struct Linker<'a> {
    pub pex: &'a Pex,
    pub class_id: ClassId,
    pub script: String,
    pub strings: &'a mut Interner,
    pub functions: &'a mut Vec<Arc<CompiledFn>>,
    var_index: HashMap<String, u16>,
    var_types: Vec<PType>,
    /// The parents' auto property variables: classes up, slot and type.
    inherited: HashMap<String, (u16, u16, PType)>,
    debug: HashMap<(String, String, u8), Vec<u16>>,
}

impl<'a> Linker<'a> {
    pub fn new(
        pex: &'a Pex,
        class_id: ClassId,
        strings: &'a mut Interner,
        functions: &'a mut Vec<Arc<CompiledFn>>,
    ) -> Self {
        let mut debug = HashMap::new();
        if let Some(d) = &pex.debug {
            for f in &d.functions {
                debug.insert(
                    (
                        lower(&pex.name(f.state)),
                        lower(&pex.name(f.name)),
                        f.kind.to_u8(),
                    ),
                    f.lines.clone(),
                );
            }
        }
        Self {
            pex,
            class_id,
            script: String::new(),
            strings,
            functions,
            var_index: HashMap::new(),
            var_types: Vec::new(),
            inherited: HashMap::new(),
            debug,
        }
    }

    /// Link the first object of the file into a class whose parent is
    /// already resolved.
    pub fn link(
        mut self,
        parent: Option<ClassId>,
        classes: &[Class],
    ) -> Result<Class, LinkError> {
        let pex = self.pex;
        self.inherit(parent, classes);
        let obj = pex.objects.first().ok_or_else(|| LinkError::NoObject {
            script: self.script.clone(),
        })?;
        let name = self.strings.get(&pex.name(obj.name));
        self.script = name.to_string();
        let mut vars = Vec::new();
        for (i, v) in obj.variables.iter().enumerate() {
            let vname = pex.name(v.name);
            let ty = PType::parse(&pex.name(v.type_name));
            let init = initial(literal(pex, &v.value, self.strings), &ty);
            let slot = u16::try_from(i).map_err(|_| self.too_large("variables"))?;
            self.var_index.insert(lower(&vname), slot);
            self.var_types.push(ty.clone());
            vars.push((self.strings.get(&vname), ty, init));
        }
        let mut props = HashMap::new();
        for p in &obj.properties {
            let pname = pex.name(p.name).to_string();
            let def = match &p.body {
                PropertyBody::AutoVar(v) => PropDef {
                    auto_var: self.var_index.get(&lower(&pex.name(*v))).copied(),
                    getter: None,
                    setter: None,
                },
                PropertyBody::Functions { getter, setter } => {
                    let getter = match getter {
                        Some(f) => Some(self.function(&pname, "", f, DebugFunctionKind::Getter)?),
                        None => None,
                    };
                    let setter = match setter {
                        Some(f) => Some(self.function(&pname, "", f, DebugFunctionKind::Setter)?),
                        None => None,
                    };
                    PropDef {
                        auto_var: None,
                        getter,
                        setter,
                    }
                }
            };
            props.insert(lower(&pname), def);
        }
        let mut states: HashMap<String, HashMap<String, FnId>> = HashMap::new();
        for s in &obj.states {
            let sname = pex.name(s.name).to_string();
            let mut map = HashMap::new();
            for f in &s.functions {
                let fname = pex.name(f.name).to_string();
                let id = self.function(&fname, &sname, &f.function, DebugFunctionKind::Method)?;
                map.insert(lower(&fname), id);
            }
            states.entry(lower(&sname)).or_default().extend(map);
        }
        Ok(Class {
            name,
            parent,
            source: self.strings.get(&pex.source_name()),
            auto_state: self.strings.get(&pex.name(obj.auto_state)),
            vars,
            var_index: self.var_index,
            props,
            states,
        })
    }

    /// Notes the variables behind the parents' auto properties, the
    /// nearest parent's first. Their other variables stay private.
    fn inherit(&mut self, mut parent: Option<ClassId>, classes: &[Class]) {
        let mut up = 0u16;
        while let Some(class) = parent.and_then(|p| classes.get(p)) {
            let Some(next) = up.checked_add(1) else {
                return;
            };
            up = next;
            for slot in class.props.values().filter_map(|p| p.auto_var) {
                if let Some((name, ty, _)) = class.vars.get(slot as usize) {
                    self.inherited
                        .entry(lower(name))
                        .or_insert((up, slot, ty.clone()));
                }
            }
            parent = class.parent;
        }
    }

    fn too_large(&self, what: &'static str) -> LinkError {
        LinkError::TooLarge {
            script: self.script.clone(),
            what,
        }
    }

    fn function(
        &mut self,
        fname: &str,
        state: &str,
        f: &Function,
        kind: DebugFunctionKind,
    ) -> Result<FnId, LinkError> {
        let pex = self.pex;
        let mut slots = HashMap::new();
        let mut slot_types = Vec::new();
        for (i, tn) in f.params.iter().chain(&f.locals).enumerate() {
            let slot = u16::try_from(i).map_err(|_| self.too_large("parameters and locals"))?;
            slots.entry(lower(&pex.name(tn.name))).or_insert(slot);
            slot_types.push(PType::parse(&pex.name(tn.type_name)));
        }
        let mut code = Vec::with_capacity(f.instructions.len());
        for ins in &f.instructions {
            ins.validate_args().map_err(|error| LinkError::BadCode {
                script: self.script.clone(),
                function: fname.to_owned(),
                error,
            })?;
            code.push(self.instruction(ins, &slots, &slot_types));
        }
        let lines = self
            .debug
            .get(&(lower(state), lower(fname), kind.to_u8()))
            .cloned()
            .unwrap_or_default();
        let id = self.functions.len();
        self.functions.push(Arc::new(CompiledFn {
            name: self.strings.get(fname),
            class: self.class_id,
            native: f.is_native(),
            global: f.is_global(),
            slot_types,
            n_params: f.params.len(),
            code,
            lines,
        }));
        Ok(id)
    }

    fn operand(&mut self, v: &sky_pex::Value, slots: &HashMap<String, u16>) -> Operand {
        match v {
            sky_pex::Value::Identifier(i) => {
                let n = lower(&self.pex.name(*i));
                if let Some(&s) = slots.get(&n) {
                    Operand::Local(s)
                } else if n == "self" {
                    Operand::SelfRef
                } else if n == "::state" {
                    Operand::State
                } else if let Some(&s) = self.var_index.get(&n) {
                    Operand::Var(s)
                } else if let Some(&(up, slot, _)) = self.inherited.get(&n) {
                    Operand::Inherited { up, slot }
                } else {
                    Operand::Unknown
                }
            }
            other => Operand::Const(literal(self.pex, other, self.strings)),
        }
    }

    fn name(&mut self, v: &sky_pex::Value) -> PStr {
        match v {
            sky_pex::Value::Identifier(i) | sky_pex::Value::String(i) => {
                self.strings.get(&self.pex.name(*i))
            }
            _ => self.strings.get(""),
        }
    }

    fn type_of(&self, op: &Operand, slot_types: &[PType]) -> PType {
        match op {
            Operand::Local(i) => slot_types.get(*i as usize).cloned().unwrap_or(PType::None),
            Operand::Var(i) => self
                .var_types
                .get(*i as usize)
                .cloned()
                .unwrap_or(PType::None),
            Operand::Inherited { up, slot } => self
                .inherited
                .values()
                .find(|(u, s, _)| (u, s) == (up, slot))
                .map_or(PType::None, |(_, _, ty)| ty.clone()),
            Operand::State => PType::String,
            _ => PType::None,
        }
    }

    fn instruction(
        &mut self,
        ins: &Instruction,
        slots: &HashMap<String, u16>,
        slot_types: &[PType],
    ) -> Ins {
        let a = &ins.args;
        let mut op = |i: usize| self.operand(&a[i], slots);
        let jump = |v: &sky_pex::Value| match v {
            sky_pex::Value::Int(i) => *i,
            _ => 1,
        };
        let bin = |b: BinOp, s: &mut Self| {
            Ins::Bin(
                b,
                s.operand(&a[0], slots),
                s.operand(&a[1], slots),
                s.operand(&a[2], slots),
            )
        };
        match ins.op {
            Opcode::Nop => Ins::Nop,
            Opcode::IAdd => bin(BinOp::IAdd, self),
            Opcode::FAdd => bin(BinOp::FAdd, self),
            Opcode::ISub => bin(BinOp::ISub, self),
            Opcode::FSub => bin(BinOp::FSub, self),
            Opcode::IMul => bin(BinOp::IMul, self),
            Opcode::FMul => bin(BinOp::FMul, self),
            Opcode::IDiv => bin(BinOp::IDiv, self),
            Opcode::FDiv => bin(BinOp::FDiv, self),
            Opcode::IMod => bin(BinOp::IMod, self),
            Opcode::CmpEq => bin(BinOp::CmpEq, self),
            Opcode::CmpLt => bin(BinOp::CmpLt, self),
            Opcode::CmpLe => bin(BinOp::CmpLe, self),
            Opcode::CmpGt => bin(BinOp::CmpGt, self),
            Opcode::CmpGe => bin(BinOp::CmpGe, self),
            Opcode::StrCat => bin(BinOp::StrCat, self),
            Opcode::Not => Ins::Un(UnOp::Not, op(0), op(1)),
            Opcode::INeg => Ins::Un(UnOp::INeg, op(0), op(1)),
            Opcode::FNeg => Ins::Un(UnOp::FNeg, op(0), op(1)),
            Opcode::Assign => Ins::Un(UnOp::Assign, op(0), op(1)),
            Opcode::Cast => {
                let (d, s) = (op(0), op(1));
                let ty = self.type_of(&d, slot_types);
                Ins::Cast(d, s, ty)
            }
            Opcode::Jmp => Ins::Jmp(jump(&a[0])),
            Opcode::JmpT => Ins::JmpIf(true, op(0), jump(&a[1])),
            Opcode::JmpF => Ins::JmpIf(false, op(0), jump(&a[1])),
            Opcode::CallMethod => {
                let args = ins.varargs.iter().map(|v| self.operand(v, slots)).collect();
                Ins::CallMethod {
                    name: self.name(&a[0]),
                    obj: self.operand(&a[1], slots),
                    dest: self.operand(&a[2], slots),
                    args,
                }
            }
            Opcode::CallParent => {
                let args = ins.varargs.iter().map(|v| self.operand(v, slots)).collect();
                Ins::CallParent {
                    name: self.name(&a[0]),
                    dest: self.operand(&a[1], slots),
                    args,
                }
            }
            Opcode::CallStatic => {
                let args = ins.varargs.iter().map(|v| self.operand(v, slots)).collect();
                Ins::CallStatic {
                    class: self.name(&a[0]),
                    name: self.name(&a[1]),
                    dest: self.operand(&a[2], slots),
                    args,
                }
            }
            Opcode::Return => Ins::Return(op(0)),
            Opcode::PropGet => Ins::PropGet {
                name: self.name(&a[0]),
                obj: self.operand(&a[1], slots),
                dest: self.operand(&a[2], slots),
            },
            Opcode::PropSet => Ins::PropSet {
                name: self.name(&a[0]),
                obj: self.operand(&a[1], slots),
                value: self.operand(&a[2], slots),
            },
            Opcode::ArrayCreate => {
                let (d, n) = (op(0), op(1));
                let elem = match self.type_of(&d, slot_types) {
                    PType::Array(e) => *e,
                    _ => PType::None,
                };
                Ins::ArrayCreate(d, n, elem)
            }
            Opcode::ArrayLength => Ins::ArrayLength(op(0), op(1)),
            Opcode::ArrayGetElement => Ins::ArrayGet(op(0), op(1), op(2)),
            Opcode::ArraySetElement => {
                let (arr, i, v) = (op(0), op(1), op(2));
                let elem = match self.type_of(&arr, slot_types) {
                    PType::Array(e) => *e,
                    _ => PType::None,
                };
                Ins::ArraySet(arr, i, v, elem)
            }
            Opcode::ArrayFindElement | Opcode::ArrayRFindElement => Ins::ArrayFind {
                arr: op(0),
                dest: op(1),
                value: op(2),
                start: op(3),
                reverse: ins.op == Opcode::ArrayRFindElement,
            },
        }
    }
}
