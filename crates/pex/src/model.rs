//! Strongly typed PEX structures. All `u16` name fields are indices into
//! [`Pex::strings`]; resolve them with [`Pex::string`].

use crate::opcode::Opcode;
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
    /// Raw flags (`PROP_READ`, `PROP_WRITE`, `PROP_AUTOVAR`). On write, the
    /// [`PropertyBody`] decides what is emitted.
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
