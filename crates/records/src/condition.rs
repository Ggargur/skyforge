//! `CTDA` conditions with their trailing `CIS1`/`CIS2` strings.
//!
//! Layout from xEdit's TES5 definitions (`wbConditions`) and UESP
//! ("Skyrim Mod:Mod File Format/CTDA"): 32 bytes.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 1 | type: operator in the top 3 bits, flags in the low 5 |
//! | 1 | 3 | unused |
//! | 4 | 4 | comparison value: a float, or a `GLOB` with "use global" |
//! | 8 | 2 | function index |
//! | 10 | 2 | unused |
//! | 12 | 4 | parameter 1 |
//! | 16 | 4 | parameter 2 |
//! | 20 | 4 | run on (subject, target, reference, ...) |
//! | 24 | 4 | reference (run on reference) |
//! | 28 | 4 | parameter 3 (the alias with run on quest alias; else -1) |
//!
//! String parameters (e.g. the variable name of `GetVMQuestVariable`) follow
//! in `CIS1` (parameter 1) and `CIS2` (parameter 2). Every field, unused
//! bytes included, is kept, so [`Condition::to_bytes`] and
//! [`Condition::emit`] give back the original bytes.

use std::borrow::Cow;

use crate::error::ErrorKind;
use crate::field::{Cursor, FormRef, text};

#[path = "condition_functions.rs"]
mod functions;

/// Size of a `CTDA` payload.
pub const CTDA_SIZE: usize = 32;

/// Type flag: OR with the next condition (else AND).
pub const FLAG_OR: u8 = 0x01;
/// Type flag: reference parameters are quest alias ids.
pub const FLAG_USE_ALIASES: u8 = 0x02;
/// Type flag: the comparison value is a `GLOB`.
pub const FLAG_USE_GLOBAL: u8 = 0x04;
/// Type flag: reference parameters are package data indices.
pub const FLAG_USE_PACKDATA: u8 = 0x08;
/// Type flag: swap subject and target.
pub const FLAG_SWAP_SUBJECT_TARGET: u8 = 0x10;

/// Comparison operator, from the top 3 bits of the type byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
}

impl Operator {
    /// `value <op> against`.
    pub fn compare(self, value: f32, against: f32) -> bool {
        match self {
            Operator::Equal => value == against,
            Operator::NotEqual => value != against,
            Operator::Greater => value > against,
            Operator::GreaterOrEqual => value >= against,
            Operator::Less => value < against,
            Operator::LessOrEqual => value <= against,
        }
    }
}

/// What the condition function runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOn {
    Subject,
    Target,
    /// The condition's `reference` field.
    Reference,
    CombatTarget,
    LinkedReference,
    /// The quest alias in parameter 3.
    QuestAlias,
    PackageData,
    EventData,
    Unknown(u32),
}

/// The value the function result is compared with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Comparison {
    Float(f32),
    Global(FormRef),
}

/// How a function parameter is to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    None,
    /// An integer or an enumeration (actor value, sex, axis, stage, ...).
    Number,
    /// A string, held in `CIS1`/`CIS2`.
    String,
    /// A quest alias id.
    Alias,
    /// A package data index.
    Packdata,
    /// A form (faction, quest, keyword, location, ...).
    Form,
    /// A reference, an actor or a package: a form, or an alias id with
    /// [`FLAG_USE_ALIASES`], or a package data index with
    /// [`FLAG_USE_PACKDATA`].
    Reference,
}

/// One entry of the condition function table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionInfo {
    pub index: u16,
    pub name: &'static str,
    pub params: [ParamType; 2],
}

/// The table entry of function `index`.
pub fn function_info(index: u16) -> Option<&'static FunctionInfo> {
    let t = functions::FUNCTIONS;
    t.binary_search_by_key(&index, |f| f.index)
        .ok()
        .and_then(|i| t.get(i))
}

/// The name of function `index` (e.g. 58 is `GetStage`).
pub fn function_name(index: u16) -> Option<&'static str> {
    function_info(index).map(|f| f.name)
}

/// A condition: a `CTDA` and the `CIS1`/`CIS2` strings after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition<'a> {
    /// Operator (top 3 bits) and flags (low 5 bits).
    pub kind: u8,
    pub unused1: [u8; 3],
    /// The comparison value as stored; see [`Condition::comparison`].
    pub value: u32,
    pub function: u16,
    pub unused2: [u8; 2],
    pub param1: u32,
    pub param2: u32,
    /// See [`Condition::run_on`].
    pub run_on: u32,
    pub reference: FormRef,
    pub param3: i32,
    /// `CIS1` payload as stored.
    pub cis1: Option<Cow<'a, [u8]>>,
    /// `CIS2` payload as stored.
    pub cis2: Option<Cow<'a, [u8]>>,
    /// The payload as stored when it is not [`CTDA_SIZE`] bytes; the
    /// fields are then read from it zero-padded (or truncated) and this
    /// is written back instead of them.
    pub raw: Option<Cow<'a, [u8]>>,
}

impl<'a> Condition<'a> {
    /// Decodes a `CTDA` payload. One of another size than [`CTDA_SIZE`]
    /// is kept as is in [`Condition::raw`] rather than failing the record.
    pub fn decode(d: &[u8]) -> Result<Condition<'a>, ErrorKind> {
        let mut padded = [0u8; CTDA_SIZE];
        let raw = if d.len() == CTDA_SIZE {
            None
        } else {
            let n = d.len().min(CTDA_SIZE);
            padded[..n].copy_from_slice(&d[..n]);
            Some(Cow::Owned(d.to_vec()))
        };
        let d = if raw.is_some() { &padded[..] } else { d };
        let mut c = Cursor::new(d);
        let kind = c.u8()?;
        let mut unused1 = [0; 3];
        unused1.copy_from_slice(c.bytes(3)?);
        let value = c.u32()?;
        let function = c.u16()?;
        let mut unused2 = [0; 2];
        unused2.copy_from_slice(c.bytes(2)?);
        let out = Condition {
            kind,
            unused1,
            value,
            function,
            unused2,
            param1: c.u32()?,
            param2: c.u32()?,
            run_on: c.u32()?,
            reference: c.form()?,
            param3: c.i32()?,
            cis1: None,
            cis2: None,
            raw,
        };
        c.done()?;
        Ok(out)
    }

    /// The `CTDA` payload, byte for byte.
    pub fn to_bytes(&self) -> [u8; CTDA_SIZE] {
        let mut b = [0u8; CTDA_SIZE];
        b[0] = self.kind;
        b[1..4].copy_from_slice(&self.unused1);
        b[4..8].copy_from_slice(&self.value.to_le_bytes());
        b[8..10].copy_from_slice(&self.function.to_le_bytes());
        b[10..12].copy_from_slice(&self.unused2);
        b[12..16].copy_from_slice(&self.param1.to_le_bytes());
        b[16..20].copy_from_slice(&self.param2.to_le_bytes());
        b[20..24].copy_from_slice(&self.run_on.to_le_bytes());
        b[24..28].copy_from_slice(&self.reference.0.to_le_bytes());
        b[28..32].copy_from_slice(&self.param3.to_le_bytes());
        b
    }

    /// The `CTDA` subrecord and its `CIS1`/`CIS2`, as stored in the record.
    pub fn emit(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CTDA_SIZE + 6);
        let mut put = |sig: &[u8; 4], d: &[u8]| {
            out.extend_from_slice(sig);
            out.extend_from_slice(&(d.len() as u16).to_le_bytes());
            out.extend_from_slice(d);
        };
        match &self.raw {
            Some(raw) => put(b"CTDA", raw),
            None => put(b"CTDA", &self.to_bytes()),
        }
        if let Some(s) = &self.cis1 {
            put(b"CIS1", s);
        }
        if let Some(s) = &self.cis2 {
            put(b"CIS2", s);
        }
        out
    }

    /// A copy that owns its strings.
    pub fn into_owned(self) -> Condition<'static> {
        Condition {
            kind: self.kind,
            unused1: self.unused1,
            value: self.value,
            function: self.function,
            unused2: self.unused2,
            param1: self.param1,
            param2: self.param2,
            run_on: self.run_on,
            reference: self.reference,
            param3: self.param3,
            cis1: self.cis1.map(|c| Cow::Owned(c.into_owned())),
            cis2: self.cis2.map(|c| Cow::Owned(c.into_owned())),
            raw: self.raw.map(|c| Cow::Owned(c.into_owned())),
        }
    }

    /// The operator; None for the unused codes 6 and 7.
    pub fn operator(&self) -> Option<Operator> {
        Some(match self.kind >> 5 {
            0 => Operator::Equal,
            1 => Operator::NotEqual,
            2 => Operator::Greater,
            3 => Operator::GreaterOrEqual,
            4 => Operator::Less,
            5 => Operator::LessOrEqual,
            _ => return None,
        })
    }

    pub fn flags(&self) -> u8 {
        self.kind & 0x1F
    }
    pub fn is_or(&self) -> bool {
        self.kind & FLAG_OR != 0
    }
    pub fn uses_aliases(&self) -> bool {
        self.kind & FLAG_USE_ALIASES != 0
    }
    pub fn uses_global(&self) -> bool {
        self.kind & FLAG_USE_GLOBAL != 0
    }
    pub fn uses_packdata(&self) -> bool {
        self.kind & FLAG_USE_PACKDATA != 0
    }
    pub fn swaps_subject_target(&self) -> bool {
        self.kind & FLAG_SWAP_SUBJECT_TARGET != 0
    }

    pub fn comparison(&self) -> Comparison {
        if self.uses_global() {
            Comparison::Global(FormRef(self.value))
        } else {
            Comparison::Float(f32::from_bits(self.value))
        }
    }

    pub fn run_on(&self) -> RunOn {
        match self.run_on {
            0 => RunOn::Subject,
            1 => RunOn::Target,
            2 => RunOn::Reference,
            3 => RunOn::CombatTarget,
            4 => RunOn::LinkedReference,
            5 => RunOn::QuestAlias,
            6 => RunOn::PackageData,
            7 => RunOn::EventData,
            n => RunOn::Unknown(n),
        }
    }

    pub fn function_info(&self) -> Option<&'static FunctionInfo> {
        function_info(self.function)
    }

    pub fn function_name(&self) -> Option<&'static str> {
        function_name(self.function)
    }

    /// `CIS1` up to its NUL.
    pub fn cis1_str(&self) -> Option<Cow<'_, str>> {
        self.cis1.as_deref().map(text)
    }

    /// `CIS2` up to its NUL.
    pub fn cis2_str(&self) -> Option<Cow<'_, str>> {
        self.cis2.as_deref().map(text)
    }
}

/// Handles a `CTDA`, `CIS1` or `CIS2` subrecord for a condition list:
/// a `CTDA` appends a condition, a `CIS` sets the string of the last one.
/// Returns false for other subrecords.
pub fn condition_field<'a>(
    list: &mut Vec<Condition<'a>>,
    sig: &[u8; 4],
    d: &'a [u8],
) -> Result<bool, ErrorKind> {
    match sig {
        b"CTDA" => list.push(Condition::decode(d)?),
        b"CIS1" | b"CIS2" => {
            let c = list
                .last_mut()
                .ok_or(ErrorKind::Invalid("CIS1/CIS2 without a CTDA before it"))?;
            if sig == b"CIS1" {
                c.cis1 = Some(Cow::Borrowed(d));
            } else {
                c.cis2 = Some(Cow::Borrowed(d));
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
