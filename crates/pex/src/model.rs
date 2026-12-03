//! Strongly typed PEX structures. All `u16` name fields are indices into
//! [`Pex::strings`]; resolve them with [`Pex::string`].

use crate::error::ArgError;
use crate::opcode::{ArgKind, Opcode};
use std::borrow::Cow;

/// A `VariableData` value: type tag followed by a payload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Null,
    /// String-table index of an identifier (variable or parameter name).
    Identifier(u16),
    /// String-table index of a string literal.
    String(u16),
    Int(i32),
    Float(f32),
    Bool(bool),
}

/// A compiled script.
#[derive(Clone, Debug, PartialEq)]
pub struct Pex {
    pub major: u8,
    pub minor: u8,
    /// Game id (1 = Skyrim).
    pub game_id: u16,
    /// Compile time (Windows FILETIME-style integer as stored).
    pub compile_time: u64,
    /// Raw bytes of the header strings (not in the string table).
    pub source: Vec<u8>,
    pub user: Vec<u8>,
    pub machine: Vec<u8>,
    /// Raw string table entries (usually Windows-1252/ASCII).
    pub strings: Vec<Vec<u8>>,
    pub debug: Option<DebugInfo>,
    pub user_flags: Vec<UserFlag>,
    pub objects: Vec<Object>,
}

impl Pex {
    /// Lossy UTF-8 view of string-table entry `index`.
    pub fn string(&self, index: u16) -> Option<Cow<'_, str>> {
        self.strings
            .get(index as usize)
            .map(|b| String::from_utf8_lossy(b))
    }
    /// Like [`Pex::string`] but yields `"<bad string N>"` for bad indices.
    pub fn name(&self, index: u16) -> Cow<'_, str> {
        self.string(index)
            .unwrap_or_else(|| Cow::Owned(format!("<bad string {index}>")))
    }
    pub fn source_name(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.source)
    }
    pub fn user_name(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.user)
    }
    pub fn machine_name(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.machine)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebugInfo {
    pub modification_time: u64,
    pub functions: Vec<DebugFunction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugFunctionKind {
    Method,
    Getter,
    Setter,
    Unknown(u8),
}

impl DebugFunctionKind {
    pub fn from_u8(b: u8) -> Self {
        match b {
            0 => Self::Method,
            1 => Self::Getter,
            2 => Self::Setter,
            n => Self::Unknown(n),
        }
    }
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Method => 0,
            Self::Getter => 1,
            Self::Setter => 2,
            Self::Unknown(n) => n,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebugFunction {
    pub object: u16,
    pub state: u16,
    pub name: u16,
    pub kind: DebugFunctionKind,
    /// Source line per instruction.
    pub lines: Vec<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserFlag {
    pub name: u16,
    pub bit: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: u16,
    pub parent: u16,
    pub doc_string: u16,
    pub user_flags: u32,
    pub auto_state: u16,
    pub variables: Vec<Variable>,
    pub properties: Vec<Property>,
    pub states: Vec<State>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: u16,
    pub type_name: u16,
    pub user_flags: u32,
    pub value: Value,
}

pub const PROP_READ: u8 = 1;
pub const PROP_WRITE: u8 = 2;
pub const PROP_AUTOVAR: u8 = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum PropertyBody {
    /// Auto property: name of the backing variable.
    AutoVar(u16),
    Functions {
        getter: Option<Function>,
        setter: Option<Function>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: u16,
    pub type_name: u16,
    pub doc_string: u16,
    pub user_flags: u32,
    /// Raw flags as parsed. On write they are normalised from `body`: for
    /// functions the flags are exactly READ if a getter exists | WRITE if a
    /// setter exists; for an auto property AUTOVAR is forced on and the
    /// READ/WRITE bits are kept from this field.
    pub flags: u8,
    pub body: PropertyBody,
}

impl Property {
    pub fn is_auto(&self) -> bool {
        matches!(self.body, PropertyBody::AutoVar(_))
    }
    pub fn getter(&self) -> Option<&Function> {
        match &self.body {
            PropertyBody::Functions { getter, .. } => getter.as_ref(),
            _ => None,
        }
    }
    pub fn setter(&self) -> Option<&Function> {
        match &self.body {
            PropertyBody::Functions { setter, .. } => setter.as_ref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub name: u16,
    pub functions: Vec<NamedFunction>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamedFunction {
    pub name: u16,
    pub function: Function,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedName {
    pub name: u16,
    pub type_name: u16,
}

pub const FUNC_GLOBAL: u8 = 1;
pub const FUNC_NATIVE: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub return_type: u16,
    pub doc_string: u16,
    pub user_flags: u32,
    pub flags: u8,
    pub params: Vec<TypedName>,
    pub locals: Vec<TypedName>,
    /// Empty for native functions (the count is still stored).
    pub instructions: Vec<Instruction>,
}

impl Function {
    pub fn is_global(&self) -> bool {
        self.flags & FUNC_GLOBAL != 0
    }
    pub fn is_native(&self) -> bool {
        self.flags & FUNC_NATIVE != 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instruction {
    pub op: Opcode,
    /// Exactly `op.fixed_args()` values.
    pub args: Vec<Value>,
    /// Extra arguments of CallMethod/CallParent/CallStatic (the count is
    /// stored on disk as an integer `VariableData` and derived on write).
    pub varargs: Vec<Value>,
}

impl Instruction {
    /// Check the argument count and each argument's kind against the opcode
    /// table. Parsing does not require this; a VM can call it once up front.
    pub fn validate_args(&self) -> Result<(), ArgError> {
        let op = self.op.mnemonic();
        let kinds = self.op.arg_kinds();
        if self.args.len() != kinds.len() {
            return Err(ArgError::WrongCount {
                op,
                expected: kinds.len(),
                found: self.args.len(),
            });
        }
        if !self.op.has_varargs() && !self.varargs.is_empty() {
            return Err(ArgError::UnexpectedVarargs { op });
        }
        for (index, (a, k)) in self.args.iter().zip(kinds).enumerate() {
            let ok = match k {
                ArgKind::Ident => matches!(a, Value::Identifier(_)),
                ArgKind::Int => matches!(a, Value::Int(_)),
                ArgKind::Any => true,
            };
            if !ok {
                return Err(ArgError::WrongKind {
                    op,
                    index,
                    expected: *k,
                });
            }
        }
        Ok(())
    }
}

fn same_name(p: &Pex, index: u16, name: &str) -> bool {
    p.strings
        .get(index as usize)
        .is_some_and(|s| s.eq_ignore_ascii_case(name.as_bytes()))
}

impl Pex {
    /// Find an object by name (Papyrus names are case-insensitive).
    pub fn find_object(&self, name: &str) -> Option<&Object> {
        self.objects.iter().find(|o| same_name(self, o.name, name))
    }
    /// Find a state of `object` by name; the empty string finds the unnamed
    /// default state.
    pub fn find_state<'a>(&self, object: &'a Object, name: &str) -> Option<&'a State> {
        object.states.iter().find(|s| same_name(self, s.name, name))
    }
    /// Find a function of `state` by name.
    pub fn find_function<'a>(&self, state: &'a State, name: &str) -> Option<&'a Function> {
        state
            .functions
            .iter()
            .find(|f| same_name(self, f.name, name))
            .map(|f| &f.function)
    }
    /// Find a property of `object` by name.
    pub fn find_property<'a>(&self, object: &'a Object, name: &str) -> Option<&'a Property> {
        object
            .properties
            .iter()
            .find(|p| same_name(self, p.name, name))
    }
}
