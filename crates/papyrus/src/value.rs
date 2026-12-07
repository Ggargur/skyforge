//! Papyrus values, types, casts and operators.
//!
//! Rules follow the Creation Kit wiki pages "Cast Reference" and "Operator
//! Reference". Choices the wiki does not pin down are marked
//! `UNVERIFIED` here and listed in the crate docs.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

/// A Papyrus string. Cheap to clone; the VM interns literals.
pub type PStr = Arc<str>;

/// Engine object handle (a form or reference id chosen by the engine).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle(pub u64);

/// A reference to an engine object seen as a script type.
///
/// `class` is the type the value is viewed as (a variable's declared type
/// after a cast, or the script's own type for `self`). Method calls pick the
/// script attached to `handle` that is, or derives from, `class`.
#[derive(Clone, Debug)]
pub struct ObjRef {
    pub handle: Handle,
    pub class: PStr,
}

impl ObjRef {
    pub fn new(handle: Handle, class: &str) -> Self {
        Self {
            handle,
            class: PStr::from(class),
        }
    }
}

/// Array with reference semantics: copies of the value share elements.
#[derive(Clone, Debug)]
pub struct ArrayRef(Arc<Mutex<Vec<Value>>>);

/// Longest string `StrCat` builds, in bytes; longer results are truncated
/// with a warning. UNVERIFIED: the original's limit is not documented; this
/// cap only stops runaway growth.
pub const MAX_STRING_LEN: usize = 1 << 20;

/// Largest array the original allows (`new T[n]` with 1 <= n <= 128).
pub const MAX_ARRAY_LEN: usize = 128;

impl ArrayRef {
    pub fn new(elements: Vec<Value>) -> Self {
        Self(Arc::new(Mutex::new(elements)))
    }
    /// Lock the elements. A poisoned lock (a panicking native) is recovered.
    pub fn elements(&self) -> MutexGuard<'_, Vec<Value>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn len(&self) -> usize {
        self.elements().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Identity of the shared elements (for snapshots).
    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }
    /// Same array (reference identity), as `==` on arrays compares.
    pub fn same(&self, other: &ArrayRef) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A Papyrus value.
#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    None,
    Int(i32),
    Float(f32),
    Bool(bool),
    String(PStr),
    Object(ObjRef),
    Array(ArrayRef),
}

impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Float(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::String(PStr::from(v))
    }
}
impl From<ObjRef> for Value {
    fn from(v: ObjRef) -> Self {
        Value::Object(v)
    }
}

/// A declared Papyrus type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PType {
    None,
    Int,
    Float,
    Bool,
    String,
    /// Script/object type, as written (compare case-insensitively).
    Object(PStr),
    Array(Box<PType>),
}

impl PType {
    /// Parse a PEX type name (`Int`, `float[]`, `Actor`, ...).
    pub fn parse(name: &str) -> PType {
        if let Some(elem) = name.strip_suffix("[]") {
            return PType::Array(Box::new(PType::parse(elem)));
        }
        match name.to_ascii_lowercase().as_str() {
            "" | "none" => PType::None,
            "int" => PType::Int,
            "float" => PType::Float,
            "bool" => PType::Bool,
            "string" => PType::String,
            _ => PType::Object(PStr::from(name)),
        }
    }
    /// Value a fresh variable or array element of this type holds.
    pub fn default_value(&self) -> Value {
        match self {
            PType::Int => Value::Int(0),
            PType::Float => Value::Float(0.0),
            PType::Bool => Value::Bool(false),
            PType::String => Value::String(PStr::from("")),
            PType::None | PType::Object(_) | PType::Array(_) => Value::None,
        }
    }
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::None => "None",
            Value::Int(_) => "Int",
            Value::Float(_) => "Float",
            Value::Bool(_) => "Bool",
            Value::String(_) => "String",
            Value::Object(_) => "Object",
            Value::Array(_) => "Array",
        }
    }

    /// Cast to Bool (also the truth test of `JmpT`/`JmpF`/`Not`).
    ///
    /// Numbers: non-zero. String: non-empty. Object: not None. Array:
    /// at least one element (UNVERIFIED: the wiki says arrays cast to true
    /// when they have elements; an empty array cannot be created by
    /// `new`, only returned by natives).
    pub fn truthy(&self) -> bool {
        match self {
            Value::None => false,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Bool(b) => *b,
            Value::String(s) => !s.is_empty(),
            Value::Object(_) => true,
            Value::Array(a) => !a.is_empty(),
        }
    }

    /// Cast to Int. Float truncates toward zero (UNVERIFIED for values out
    /// of range: saturates, NaN gives 0); strings parse like `atoi`.
    pub fn to_int(&self) -> i32 {
        match self {
            Value::Int(i) => *i,
            Value::Float(f) => *f as i32,
            Value::Bool(b) => *b as i32,
            Value::String(s) => parse_int(s),
            Value::None | Value::Object(_) | Value::Array(_) => 0,
        }
    }

    /// Cast to Float; strings parse like `atof`.
    pub fn to_float(&self) -> f32 {
        match self {
            Value::Int(i) => *i as f32,
            Value::Float(f) => *f,
            Value::Bool(b) => (*b as i32) as f32,
            Value::String(s) => parse_float(s),
            Value::None | Value::Object(_) | Value::Array(_) => 0.0,
        }
    }

    /// Cast to String.
    ///
    /// Objects print as `[Type < (XXXXXXXX)>]`, the shape of the original's
    /// log output with an empty display name (UNVERIFIED: the original
    /// shows the form's name and FormID; the handle stands in for the id).
    /// Arrays print as `[a, b, c]` (UNVERIFIED separator).
    pub fn to_pstring(&self) -> String {
        match self {
            Value::None => "None".to_owned(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => format_float(*f),
            Value::Bool(true) => "True".to_owned(),
            Value::Bool(false) => "False".to_owned(),
            Value::String(s) => s.to_string(),
            Value::Object(o) => format!("[{} < ({:08X})>]", o.class, o.handle.0),
            Value::Array(a) => {
                // Copy out first so no lock is held while formatting;
                // nested arrays (only natives can build them) print as
                // `[...]`, so a self-containing array cannot recurse.
                let elements = a.elements().clone();
                let parts: Vec<String> = elements
                    .iter()
                    .map(|v| match v {
                        Value::Array(_) => "[...]".to_owned(),
                        v => v.to_pstring(),
                    })
                    .collect();
                format!("[{}]", parts.join(", "))
            }
        }
    }

    /// `==` as the VM evaluates `CmpEq`: strings compare case-insensitively,
    /// Int and Float compare numerically, objects by handle, arrays by
    /// reference; values of unrelated types are unequal.
    pub fn papyrus_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::None, Value::None) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::String(a), Value::String(b)) => a.eq_ignore_ascii_case(b),
            (Value::Object(a), Value::Object(b)) => a.handle == b.handle,
            (Value::Array(a), Value::Array(b)) => a.same(b),
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                self.to_float() == other.to_float()
            }
            _ => false,
        }
    }

    /// Ordering for `CmpLt`/`CmpLe`/`CmpGt`/`CmpGe`; `None` when the
    /// operands are not comparable (all four comparisons are then false).
    /// Strings order case-insensitively (UNVERIFIED: by ASCII lowercase).
    pub fn papyrus_cmp(&self, other: &Value) -> Option<std::cmp::Ordering> {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                self.to_float().partial_cmp(&other.to_float())
            }
            (Value::String(a), Value::String(b)) => Some(
                a.bytes()
                    .map(|c| c.to_ascii_lowercase())
                    .cmp(b.bytes().map(|c| c.to_ascii_lowercase())),
            ),
            (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }
}

/// Format a float like the original (`printf("%f")`, six decimals).
/// Infinities and NaN print as `inf`, `-inf` and `nan` (UNVERIFIED).
pub fn format_float(f: f32) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f.is_infinite() {
        if f > 0.0 { "inf" } else { "-inf" }.to_owned()
    } else {
        format!("{f:.6}")
    }
}

fn skip_ws(s: &[u8]) -> usize {
    s.iter()
        .take_while(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        .count()
}

/// Parse an Int from a string like C `atoi`: leading whitespace, optional
/// sign, decimal digits; anything else ends the number; no digits gives 0.
/// Out of range clamps to `i32::MIN`/`i32::MAX` like the MSVC runtime.
pub fn parse_int(s: &str) -> i32 {
    let b = s.as_bytes();
    let mut i = skip_ws(b);
    let neg = match b.get(i) {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let mut acc: i64 = 0;
    while let Some(c) = b.get(i).filter(|c| c.is_ascii_digit()) {
        acc = (acc * 10 + i64::from(c - b'0')).min(1 << 32);
        i += 1;
    }
    let v = if neg { -acc } else { acc };
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Parse a Float from a string like C `atof`: longest valid decimal prefix
/// (sign, digits, optional fraction, optional exponent).
pub fn parse_float(s: &str) -> f32 {
    let b = s.as_bytes();
    let start = skip_ws(b);
    let mut i = start;
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let n = b[*i..].iter().take_while(|c| c.is_ascii_digit()).count();
        *i += n;
        n
    };
    let mut n = digits(&mut i);
    if b.get(i) == Some(&b'.') {
        i += 1;
        n += digits(&mut i);
    }
    if n == 0 {
        return 0.0;
    }
    let mantissa_end = i;
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        if digits(&mut j) > 0 {
            i = j;
        }
    }
    let text = &s[start..i];
    text.parse::<f32>()
        .or_else(|_| s[start..mantissa_end].parse::<f32>())
        .or_else(|_| format!("{}0", &s[start..mantissa_end]).parse::<f32>())
        .unwrap_or(0.0)
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_pstring())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn obj(h: u64) -> Value {
        Value::Object(ObjRef::new(Handle(h), "Actor"))
    }

    #[test]
    fn truthiness_follows_cast_to_bool() {
        assert!(!Value::None.truthy());
        assert!(!Value::Int(0).truthy());
        assert!(Value::Int(-3).truthy());
        assert!(!Value::Float(0.0).truthy());
        assert!(!Value::Float(-0.0).truthy());
        assert!(Value::Float(0.5).truthy());
        assert!(!Value::from("").truthy());
        assert!(Value::from("false").truthy());
        assert!(obj(1).truthy());
        assert!(!Value::Array(ArrayRef::new(vec![])).truthy());
        assert!(Value::Array(ArrayRef::new(vec![Value::None])).truthy());
    }

    #[test]
    fn numeric_casts() {
        assert_eq!(Value::Float(2.9).to_int(), 2);
        assert_eq!(Value::Float(-2.9).to_int(), -2);
        assert_eq!(Value::Bool(true).to_int(), 1);
        assert_eq!(Value::None.to_int(), 0);
        assert_eq!(Value::from("  42abc").to_int(), 42);
        assert_eq!(Value::from("-17").to_int(), -17);
        assert_eq!(Value::from("abc").to_int(), 0);
        assert_eq!(Value::from("1.9").to_int(), 1);
        assert_eq!(Value::Int(3).to_float(), 3.0);
        assert_eq!(Value::Bool(true).to_float(), 1.0);
        assert_eq!(Value::from("2.5e1x").to_float(), 25.0);
        assert_eq!(Value::from(" -.5").to_float(), -0.5);
        assert_eq!(Value::from("nope").to_float(), 0.0);
        assert_eq!(Value::Float(f32::NAN).to_int(), 0);
    }

    #[test]
    fn string_casts_match_original_formatting() {
        assert_eq!(Value::Int(-5).to_pstring(), "-5");
        assert_eq!(Value::Float(1.0).to_pstring(), "1.000000");
        assert_eq!(Value::Float(-0.25).to_pstring(), "-0.250000");
        assert_eq!(Value::Float(1e10).to_pstring(), "10000000000.000000");
        assert_eq!(Value::Float(f32::INFINITY).to_pstring(), "inf");
        assert_eq!(Value::Bool(true).to_pstring(), "True");
        assert_eq!(Value::Bool(false).to_pstring(), "False");
        assert_eq!(Value::None.to_pstring(), "None");
        assert_eq!(obj(0x14).to_pstring(), "[Actor < (00000014)>]");
        let a = ArrayRef::new(vec![Value::Int(1), Value::from("x"), Value::None]);
        assert_eq!(Value::Array(a).to_pstring(), "[1, x, None]");
    }

    #[test]
    fn self_containing_array_prints_without_deadlock() {
        let a = ArrayRef::new(vec![Value::Int(1)]);
        a.elements().push(Value::Array(a.clone()));
        assert_eq!(Value::Array(a.clone()).to_pstring(), "[1, [...]]");
        assert!(Value::Array(a.clone()).truthy());
        // Break the cycle so the test does not leak.
        a.elements().clear();
    }

    #[test]
    fn equality_rules() {
        assert!(Value::from("Hello").papyrus_eq(&Value::from("hELLO")));
        assert!(!Value::from("a").papyrus_eq(&Value::from("b")));
        assert!(Value::Int(2).papyrus_eq(&Value::Float(2.0)));
        assert!(Value::None.papyrus_eq(&Value::None));
        assert!(!obj(1).papyrus_eq(&Value::None));
        assert!(obj(1).papyrus_eq(&Value::Object(ObjRef::new(Handle(1), "Form"))));
        assert!(!obj(1).papyrus_eq(&obj(2)));
        let a = ArrayRef::new(vec![Value::Int(1)]);
        let b = ArrayRef::new(vec![Value::Int(1)]);
        assert!(Value::Array(a.clone()).papyrus_eq(&Value::Array(a.clone())));
        assert!(!Value::Array(a).papyrus_eq(&Value::Array(b)));
        assert!(Value::Bool(true).papyrus_eq(&Value::Bool(true)));
        assert!(!Value::Int(1).papyrus_eq(&Value::from("1")));
    }

    #[test]
    fn ordering_rules() {
        assert_eq!(
            Value::Int(1).papyrus_cmp(&Value::Int(2)),
            Some(Ordering::Less)
        );
        assert_eq!(
            Value::Float(2.5).papyrus_cmp(&Value::Int(2)),
            Some(Ordering::Greater)
        );
        assert_eq!(
            Value::from("apple").papyrus_cmp(&Value::from("BANANA")),
            Some(Ordering::Less)
        );
        assert_eq!(
            Value::from("ABC").papyrus_cmp(&Value::from("abc")),
            Some(Ordering::Equal)
        );
        assert_eq!(Value::Float(f32::NAN).papyrus_cmp(&Value::Int(1)), None);
        assert_eq!(obj(1).papyrus_cmp(&obj(2)), None);
    }

    #[test]
    fn type_parsing_and_defaults() {
        assert_eq!(PType::parse("INT"), PType::Int);
        assert_eq!(
            PType::parse("Float[]"),
            PType::Array(Box::new(PType::Float))
        );
        assert_eq!(PType::parse("Actor"), PType::Object(PStr::from("Actor")));
        assert!(matches!(PType::String.default_value(), Value::String(s) if s.is_empty()));
        assert!(matches!(PType::Int.default_value(), Value::Int(0)));
        assert!(matches!(
            PType::Object("x".into()).default_value(),
            Value::None
        ));
    }

    #[test]
    fn parsers_like_c() {
        assert_eq!(parse_int("+7"), 7);
        assert_eq!(parse_int("\t12 3"), 12);
        assert_eq!(parse_int(""), 0);
        assert_eq!(parse_int("99999999999"), i32::MAX);
        assert_eq!(parse_int("-99999999999"), i32::MIN);
        assert_eq!(parse_float("3."), 3.0);
        assert_eq!(parse_float("1e"), 1.0);
        assert_eq!(parse_float("."), 0.0);
        assert_eq!(format_float(0.1), "0.100000");
    }
}
