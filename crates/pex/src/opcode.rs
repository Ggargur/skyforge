//! Opcode table for Skyrim (game id 1) PEX files.
//!
//! Source: the public UESP page "Skyrim Mod:Compiled Script File Format"
//! (opcode list with per-opcode argument counts). Opcodes that take a
//! variable number of trailing arguments store them as a `VariableData`
//! integer count followed by that many `VariableData` values.

/// A Papyrus VM instruction opcode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Opcode {
    Nop = 0,
    IAdd = 1,
    FAdd = 2,
    ISub = 3,
    FSub = 4,
    IMul = 5,
    FMul = 6,
    IDiv = 7,
    FDiv = 8,
    IMod = 9,
    Not = 10,
    INeg = 11,
    FNeg = 12,
    Assign = 13,
    Cast = 14,
    CmpEq = 15,
    CmpLt = 16,
    CmpLe = 17,
    CmpGt = 18,
    CmpGe = 19,
    Jmp = 20,
    JmpT = 21,
    JmpF = 22,
    CallMethod = 23,
    CallParent = 24,
    CallStatic = 25,
    Return = 26,
    StrCat = 27,
    PropGet = 28,
    PropSet = 29,
    ArrayCreate = 30,
    ArrayLength = 31,
    ArrayGetElement = 32,
    ArraySetElement = 33,
    ArrayFindElement = 34,
    ArrayRFindElement = 35,
}

impl Opcode {
    /// Every opcode, indexed by its numeric value.
    pub const ALL: [Opcode; 36] = [
        Opcode::Nop,
        Opcode::IAdd,
        Opcode::FAdd,
        Opcode::ISub,
        Opcode::FSub,
        Opcode::IMul,
        Opcode::FMul,
        Opcode::IDiv,
        Opcode::FDiv,
        Opcode::IMod,
        Opcode::Not,
        Opcode::INeg,
        Opcode::FNeg,
        Opcode::Assign,
        Opcode::Cast,
        Opcode::CmpEq,
        Opcode::CmpLt,
        Opcode::CmpLe,
        Opcode::CmpGt,
        Opcode::CmpGe,
        Opcode::Jmp,
        Opcode::JmpT,
        Opcode::JmpF,
        Opcode::CallMethod,
        Opcode::CallParent,
        Opcode::CallStatic,
        Opcode::Return,
        Opcode::StrCat,
        Opcode::PropGet,
        Opcode::PropSet,
        Opcode::ArrayCreate,
        Opcode::ArrayLength,
        Opcode::ArrayGetElement,
        Opcode::ArraySetElement,
        Opcode::ArrayFindElement,
        Opcode::ArrayRFindElement,
    ];

    /// Decode an opcode byte.
    pub fn from_u8(b: u8) -> Option<Opcode> {
        Self::ALL.get(b as usize).copied()
    }

    /// Number of fixed arguments.
    pub fn fixed_args(self) -> usize {
        match self {
            Opcode::Nop => 0,
            Opcode::IAdd => 3,
            Opcode::FAdd => 3,
            Opcode::ISub => 3,
            Opcode::FSub => 3,
            Opcode::IMul => 3,
            Opcode::FMul => 3,
            Opcode::IDiv => 3,
            Opcode::FDiv => 3,
            Opcode::IMod => 3,
            Opcode::Not => 2,
            Opcode::INeg => 2,
            Opcode::FNeg => 2,
            Opcode::Assign => 2,
            Opcode::Cast => 2,
            Opcode::CmpEq => 3,
            Opcode::CmpLt => 3,
            Opcode::CmpLe => 3,
            Opcode::CmpGt => 3,
            Opcode::CmpGe => 3,
            Opcode::Jmp => 1,
            Opcode::JmpT => 2,
            Opcode::JmpF => 2,
            Opcode::CallMethod => 3,
            Opcode::CallParent => 2,
            Opcode::CallStatic => 3,
            Opcode::Return => 1,
            Opcode::StrCat => 3,
            Opcode::PropGet => 3,
            Opcode::PropSet => 3,
            Opcode::ArrayCreate => 2,
            Opcode::ArrayLength => 2,
            Opcode::ArrayGetElement => 3,
            Opcode::ArraySetElement => 3,
            Opcode::ArrayFindElement => 4,
            Opcode::ArrayRFindElement => 4,
        }
    }

    /// Whether a counted list of extra arguments follows the fixed ones.
    pub fn has_varargs(self) -> bool {
        matches!(
            self,
            Opcode::CallMethod | Opcode::CallParent | Opcode::CallStatic
        )
    }

    /// Mnemonic used by the disassembler.
    pub fn mnemonic(self) -> &'static str {
        match self {
            Opcode::Nop => "Nop",
            Opcode::IAdd => "IAdd",
            Opcode::FAdd => "FAdd",
            Opcode::ISub => "ISub",
            Opcode::FSub => "FSub",
            Opcode::IMul => "IMul",
            Opcode::FMul => "FMul",
            Opcode::IDiv => "IDiv",
            Opcode::FDiv => "FDiv",
            Opcode::IMod => "IMod",
            Opcode::Not => "Not",
            Opcode::INeg => "INeg",
            Opcode::FNeg => "FNeg",
            Opcode::Assign => "Assign",
            Opcode::Cast => "Cast",
            Opcode::CmpEq => "CmpEq",
            Opcode::CmpLt => "CmpLt",
            Opcode::CmpLe => "CmpLe",
            Opcode::CmpGt => "CmpGt",
            Opcode::CmpGe => "CmpGe",
            Opcode::Jmp => "Jmp",
            Opcode::JmpT => "JmpT",
            Opcode::JmpF => "JmpF",
            Opcode::CallMethod => "CallMethod",
            Opcode::CallParent => "CallParent",
            Opcode::CallStatic => "CallStatic",
            Opcode::Return => "Return",
            Opcode::StrCat => "StrCat",
            Opcode::PropGet => "PropGet",
            Opcode::PropSet => "PropSet",
            Opcode::ArrayCreate => "ArrayCreate",
            Opcode::ArrayLength => "ArrayLength",
            Opcode::ArrayGetElement => "ArrayGetElement",
            Opcode::ArraySetElement => "ArraySetElement",
            Opcode::ArrayFindElement => "ArrayFindElement",
            Opcode::ArrayRFindElement => "ArrayRFindElement",
        }
    }
}

/// What kind of `VariableData` an argument position accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    /// Must be an identifier (a variable, parameter, name or destination).
    Ident,
    /// Must be an integer (jump offsets).
    Int,
    /// Identifier or any literal.
    Any,
}

impl Opcode {
    /// Expected kinds of the fixed arguments (`fixed_args()` entries).
    /// Variable arguments of calls are always [`ArgKind::Any`].
    pub fn arg_kinds(self) -> &'static [ArgKind] {
        use ArgKind::{Any, Ident, Int};
        match self {
            Opcode::Nop => &[],
            Opcode::IAdd
            | Opcode::FAdd
            | Opcode::ISub
            | Opcode::FSub
            | Opcode::IMul
            | Opcode::FMul
            | Opcode::IDiv
            | Opcode::FDiv
            | Opcode::IMod
            | Opcode::CmpEq
            | Opcode::CmpLt
            | Opcode::CmpLe
            | Opcode::CmpGt
            | Opcode::CmpGe
            | Opcode::StrCat => &[Ident, Any, Any],
            Opcode::Not | Opcode::INeg | Opcode::FNeg | Opcode::Assign | Opcode::Cast => {
                &[Ident, Any]
            }
            Opcode::Jmp => &[Int],
            Opcode::JmpT | Opcode::JmpF => &[Any, Int],
            Opcode::CallMethod | Opcode::CallStatic | Opcode::PropGet => &[Ident, Ident, Ident],
            Opcode::CallParent => &[Ident, Ident],
            Opcode::PropSet => &[Ident, Ident, Any],
            Opcode::Return => &[Any],
            Opcode::ArrayCreate => &[Ident, Any],
            Opcode::ArrayLength => &[Ident, Ident],
            Opcode::ArrayGetElement => &[Ident, Ident, Any],
            Opcode::ArraySetElement => &[Ident, Any, Any],
            Opcode::ArrayFindElement | Opcode::ArrayRFindElement => &[Ident, Ident, Any, Any],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_covers_all_skyrim_opcodes() {
        assert_eq!(Opcode::ALL.len(), 36);
        for (i, op) in Opcode::ALL.iter().enumerate() {
            assert_eq!(*op as usize, i);
            assert_eq!(Opcode::from_u8(i as u8), Some(*op));
        }
        assert_eq!(Opcode::from_u8(36), None);
        assert_eq!(Opcode::CallMethod.fixed_args(), 3);
        assert!(Opcode::CallMethod.has_varargs());
        assert_eq!(Opcode::CallParent.fixed_args(), 2);
        assert_eq!(Opcode::CallStatic.fixed_args(), 3);
        assert_eq!(Opcode::ArrayFindElement.fixed_args(), 4);
        assert!(!Opcode::IAdd.has_varargs());
        assert_eq!(Opcode::StrCat.mnemonic(), "StrCat");
    }
}
