//! Constructible objects (`COBJ`): the recipes of the forge, the
//! grindstone, the workbench, the tanning rack, the smelter and the
//! cooking pot.
//!
//! Layout from xEdit's TES5 definitions and UESP ("Skyrim Mod:Mod File
//! Format/COBJ"):
//!
//! | Subrecord | Meaning |
//! |---|---|
//! | `COCT` | How many components follow (`u32`) |
//! | `CNTO` | A component: the item and how many (`formid`, `i32`) |
//! | `COED` | Extra data of the component before it (owner, condition); kept raw |
//! | `CTDA` | Conditions on the player (perks, skills, quests) |
//! | `CNAM` | The item made (or, for a grindstone or workbench recipe, the item improved) |
//! | `BNAM` | The workbench keyword: which furniture offers it |
//! | `NAM1` | How many are made (`u16`) |
//!
//! A recipe whose `BNAM` is the grindstone's or the workbench's keyword
//! is a tempering recipe: `CNAM` is the item it improves and the
//! components are what one improvement costs.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `COBJ`: a recipe. See the module docs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cobj<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `CNTO`: the components and their counts, in file order.
    pub components: Vec<(FormRef, i32)>,
    pub conditions: Vec<Condition<'a>>,
    /// `CNAM`: what is made (or improved).
    pub created: Option<FormRef>,
    /// `BNAM`: the workbench keyword.
    pub workbench: Option<FormRef>,
    /// `NAM1`: how many are made (1 when absent).
    pub count: Option<u16>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Cobj<'_> {
    /// How many one crafting makes (`NAM1`, at least 1).
    pub fn made(&self) -> u16 {
        self.count.unwrap_or(1).max(1)
    }
}

impl<'a> RecordView<'a> for Cobj<'a> {
    const SIGNATURE: [u8; 4] = *b"COBJ";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Cobj, b"COBJ", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"COCT" => {
                    // The count is implied by the `CNTO`s that follow.
                    parse(d, |c| c.u32())?;
                }
                b"CNTO" => {
                    check_size(d, &[8])?;
                    v.components.push(parse(d, |c| Ok((c.form()?, c.i32()?)))?);
                }
                b"CNAM" => v.created = Some(parse(d, |c| c.form())?),
                b"BNAM" => v.workbench = Some(parse(d, |c| c.form())?),
                b"NAM1" => v.count = Some(parse(d, |c| c.u16())?),
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}
