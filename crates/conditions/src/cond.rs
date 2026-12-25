//! Conditions with their FormIDs resolved and parameters typed.

use sky_loadorder::GlobalFormId;
use sky_records::FormRef;
use sky_records::condition::{Comparison, Condition, Operator, ParamType, RunOn};

/// A function parameter, typed by the function table and the condition's
/// flags.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    None,
    /// An integer or enumeration value (stage, sex, actor value, ...).
    Number(i32),
    /// A form; None for the null form or one that does not resolve.
    Form(Option<GlobalFormId>),
    /// A quest alias id (of the quest the condition belongs to).
    Alias(i32),
    /// A package data index.
    Packdata(i32),
    /// A string from `CIS1`/`CIS2`.
    String(String),
    /// The raw value of a parameter of an unknown function.
    Raw(u32),
    /// The reference the subject is linked to with this keyword (None:
    /// without one): what a package input of that kind names, put here
    /// where the package is loaded.
    Linked(Option<GlobalFormId>),
    /// The value of a numeric package input, put here likewise
    /// (`GetNumericPackageData`).
    Value(f32),
}

/// What the function result is compared with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Against {
    Float(f32),
    /// A global's current value; None when it does not resolve.
    Global(Option<GlobalFormId>),
}

/// A condition ready to evaluate. Build it with [`Cond::resolve`].
#[derive(Debug, Clone, PartialEq)]
pub struct Cond {
    pub function: u16,
    /// None for the unused operator codes; such a condition fails.
    pub operator: Option<Operator>,
    /// OR with the next condition.
    pub or: bool,
    pub swap_subject_target: bool,
    pub against: Against,
    pub params: [Param; 2],
    pub run_on: RunOn,
    /// The reference for [`RunOn::Reference`].
    pub reference: Option<GlobalFormId>,
    /// Parameter 3 as stored: the alias id for [`RunOn::QuestAlias`]. For
    /// a form (the link keyword) use [`Cond::link_keyword`]; read as a
    /// signed value, a FormID with a top byte of 0x80 or more is negative.
    pub param3: i32,
    /// Parameter 3 as a form: the link keyword for
    /// [`RunOn::LinkedReference`] (None: the link without a keyword).
    pub link_keyword: Option<GlobalFormId>,
}

impl Cond {
    /// Types and resolves `c`. `resolve` maps a raw FormID (relative to
    /// the plugin the condition was read from) to a global one.
    pub fn resolve(c: &Condition<'_>, resolve: impl Fn(FormRef) -> Option<GlobalFormId>) -> Cond {
        let form = |raw: u32| {
            let f = FormRef(raw);
            if f.is_null() { None } else { resolve(f) }
        };
        let types = c.function_info().map(|f| f.params);
        let param = |i: usize, raw: u32| -> Param {
            let Some(types) = types else {
                return Param::Raw(raw);
            };
            match types[i] {
                ParamType::None => Param::None,
                ParamType::Number => Param::Number(raw as i32),
                ParamType::String => {
                    let s = if i == 0 { c.cis1_str() } else { c.cis2_str() };
                    Param::String(s.map(|s| s.into_owned()).unwrap_or_default())
                }
                ParamType::Alias => Param::Alias(raw as i32),
                ParamType::Packdata => Param::Packdata(raw as i32),
                ParamType::Reference if c.uses_aliases() => Param::Alias(raw as i32),
                ParamType::Reference if c.uses_packdata() => Param::Packdata(raw as i32),
                ParamType::Form | ParamType::Reference => Param::Form(form(raw)),
            }
        };
        Cond {
            function: c.function,
            operator: c.operator(),
            or: c.is_or(),
            swap_subject_target: c.swaps_subject_target(),
            against: match c.comparison() {
                Comparison::Float(f) => Against::Float(f),
                Comparison::Global(g) => Against::Global(form(g.0)),
            },
            params: [param(0, c.param1), param(1, c.param2)],
            run_on: c.run_on(),
            reference: form(c.reference.0),
            param3: c.param3,
            // Parameter 3 is stored signed but holds a FormID here: one
            // from a plugin at load-order position 0x80 or later is
            // negative. Only 0 and 0xFFFFFFFF mean "no keyword".
            link_keyword: match c.run_on() {
                RunOn::LinkedReference if c.param3 as u32 != u32::MAX => form(c.param3 as u32),
                _ => None,
            },
        }
    }

    /// The name of the function, or `#<index>` for one not in the table.
    pub fn function_name(&self) -> String {
        sky_records::condition::function_name(self.function)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("#{}", self.function))
    }
}
