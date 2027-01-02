//! VMAD scripts resolved against the load order, ready to attach.

use sky_loadorder::{GlobalFormId, LoadOrder};
use sky_records::vmad::{ObjectValue, PropertyValue, VmadScript, vmad_of};
use sky_world::World;

use crate::error::Result;

/// A property value with FormIDs resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum PropValue {
    None,
    Form(GlobalFormId),
    /// Alias `id` of quest `quest`.
    Alias {
        quest: GlobalFormId,
        id: u32,
    },
    String(String),
    Int(i32),
    Float(f32),
    Bool(bool),
    Array(Vec<PropValue>),
}

/// A script to attach and the auto properties to fill.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptAttach {
    pub name: String,
    pub properties: Vec<(String, PropValue)>,
    /// Status 2/3 in the VMAD: the record removes this script (one it
    /// would inherit from its base object). Never attached itself.
    pub removed: bool,
}

fn object(o: &ObjectValue, order: &LoadOrder, plugin: usize) -> PropValue {
    let Ok(form) = o.form.resolve(order, plugin) else {
        return PropValue::None;
    };
    match (form == GlobalFormId::NULL, o.alias) {
        (true, _) => PropValue::None,
        (false, a) if a < 0 => PropValue::Form(form),
        (false, a) => PropValue::Alias {
            quest: form,
            id: a as u32,
        },
    }
}

fn value(v: &PropertyValue<'_>, order: &LoadOrder, plugin: usize) -> PropValue {
    match v {
        PropertyValue::Object(o) => object(o, order, plugin),
        PropertyValue::String(s) => PropValue::String(s.as_str().into_owned()),
        PropertyValue::Int(i) => PropValue::Int(*i),
        PropertyValue::Float(f) => PropValue::Float(*f),
        PropertyValue::Bool(b) => PropValue::Bool(*b != 0),
        PropertyValue::ObjectArray(a) => {
            PropValue::Array(a.iter().map(|o| object(o, order, plugin)).collect())
        }
        PropertyValue::StringArray(a) => PropValue::Array(
            a.iter()
                .map(|s| PropValue::String(s.as_str().into_owned()))
                .collect(),
        ),
        PropertyValue::IntArray(a) => {
            PropValue::Array(a.iter().map(|&i| PropValue::Int(i)).collect())
        }
        PropertyValue::FloatArray(a) => {
            PropValue::Array(a.iter().map(|&f| PropValue::Float(f)).collect())
        }
        PropertyValue::BoolArray(a) => {
            PropValue::Array(a.iter().map(|&b| PropValue::Bool(b != 0)).collect())
        }
    }
}

/// Resolves VMAD scripts read from plugin `plugin`. Removed properties
/// are skipped; removed scripts are kept as markers (`removed`) so
/// [`merge`] can take them off the base object's list. Pass the result
/// through [`attachable`] or [`merge`] before attaching.
pub fn resolve(scripts: &[VmadScript<'_>], order: &LoadOrder, plugin: usize) -> Vec<ScriptAttach> {
    scripts
        .iter()
        .map(|s| ScriptAttach {
            name: s.name.as_str().into_owned(),
            properties: if s.is_removed() {
                Vec::new()
            } else {
                s.properties
                    .iter()
                    .filter(|p| !p.is_removed())
                    .map(|p| (p.name.as_str().into_owned(), value(&p.value, order, plugin)))
                    .collect()
            },
            removed: s.is_removed(),
        })
        .collect()
}

/// The scripts of `list` that attach (drops removed markers).
pub fn attachable(list: Vec<ScriptAttach>) -> Vec<ScriptAttach> {
    merge(Vec::new(), list)
}

/// A reference's scripts: its base object's, then its own. A script on
/// both keeps the base's place; the reference's property values win. A
/// script the reference marks removed is taken off the base's list.
pub fn merge(base: Vec<ScriptAttach>, own: Vec<ScriptAttach>) -> Vec<ScriptAttach> {
    let mut out: Vec<ScriptAttach> = base.into_iter().filter(|s| !s.removed).collect();
    for s in own {
        if s.removed {
            out.retain(|b| !b.name.eq_ignore_ascii_case(&s.name));
            continue;
        }
        match out
            .iter_mut()
            .find(|b| b.name.eq_ignore_ascii_case(&s.name))
        {
            Some(b) => {
                for (name, v) in s.properties {
                    match b
                        .properties
                        .iter_mut()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&name))
                    {
                        Some(slot) => slot.1 = v,
                        None => b.properties.push((name, v)),
                    }
                }
            }
            None => out.push(s),
        }
    }
    out
}

/// The scripts of one record's own VMAD, removed-script markers
/// included (see [`resolve`]); pass them through [`attachable`] or
/// [`merge`] before attaching.
pub fn own_scripts(world: &World<'_>, id: GlobalFormId) -> Result<Vec<ScriptAttach>> {
    let order = world.load_order();
    match world.with_record(id, |info, body| -> Result<_> {
        Ok(match vmad_of(body)? {
            Some(v) => resolve(&v.scripts, order, info.plugin),
            None => Vec::new(),
        })
    }) {
        Some(r) => r?,
        None => Ok(Vec::new()),
    }
}
