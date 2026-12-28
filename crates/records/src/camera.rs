//! Camera paths (`CPTH`) and camera shots (`CAMS`), which film the killing
//! blows.
//!
//! Layout after xEdit's TES5 definition (`wbDefinitionsTES5.pas`, records
//! `CPTH` and `CAMS`) and UESP ("Skyrim Mod:Mod File Format/CPTH",
//! "/CAMS").
//!
//! `CPTH` records form a tree like the idles': `ANAM` holds the parent and
//! the previous sibling. Each node has conditions; `SNAM` names its shots.
//! A `CAMS` `DATA` is 40 or 44 bytes: action (shoot, fly, hit, zoom),
//! location and target (attacker, projectile, target, lead actor), flags,
//! the time multipliers (player, target, global), the longest and shortest
//! time, the target's percent between the actors and, in the longer one,
//! the near target distance. `MODL` is the model the camera moves in.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `CAMS` flag: the camera looks at its target.
pub const FOLLOWS_TARGET: u32 = 0x02;
/// `CAMS` flag: the view is the first person one.
pub const FIRST_PERSON: u32 = 0x08;
/// `CAMS` flag: the camera's model starts over.
pub const AT_TIME_ZERO: u32 = 0x20;
/// `CAMS` action: the shot the blow is shown in.
pub const ACTION_HIT: u32 = 2;

/// A camera shot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraShot<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `MODL`: empty for the first person shot.
    pub model: Cow<'a, str>,
    pub action: u32,
    pub location: u32,
    pub target: u32,
    pub flags: u32,
    /// The player's, the target's and everything's.
    pub time_multipliers: [f32; 3],
    pub max_time: f32,
    pub min_time: f32,
    pub percent_between: f32,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for CameraShot<'a> {
    const SIGNATURE: [u8; 4] = *b"CAMS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(CameraShot, b"CAMS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"MODL" => v.model = text(d),
                b"DATA" => {
                    check_size(d, &[40, 44])?;
                    let (words, floats) = parse(&d[..40], |c| {
                        let w = [c.u32()?, c.u32()?, c.u32()?, c.u32()?];
                        let mut f = [0.0; 6];
                        for x in &mut f {
                            *x = c.f32()?;
                        }
                        Ok((w, f))
                    })?;
                    [v.action, v.location, v.target, v.flags] = words;
                    v.time_multipliers = [floats[0], floats[1], floats[2]];
                    [v.max_time, v.min_time, v.percent_between] = [floats[3], floats[4], floats[5]];
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// A node of the camera path tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraPath<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub conditions: Vec<Condition<'a>>,
    /// `ANAM`: the parent node (null for a root).
    pub parent: FormRef,
    /// `ANAM`: the sibling before this one (null for the first child).
    pub previous: FormRef,
    /// `SNAM`: the shots, in the order they are listed.
    pub shots: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for CameraPath<'a> {
    const SIGNATURE: [u8; 4] = *b"CPTH";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(CameraPath, b"CPTH", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"ANAM" => {
                    check_size(d, &[8])?;
                    (v.parent, v.previous) = parse(d, |c| Ok((c.form()?, c.form()?)))?;
                }
                b"SNAM" => v.shots.push(parse(d, |c| c.form())?),
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_esp::Record;

    fn record(sig: &[u8; 4], subs: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let body: Vec<u8> = subs
            .iter()
            .flat_map(|(s, d)| {
                let mut v = s.to_vec();
                v.extend((d.len() as u16).to_le_bytes());
                v.extend(d);
                v
            })
            .collect();
        let mut r = sig.to_vec();
        r.extend((body.len() as u32).to_le_bytes());
        r.extend([0; 4]);
        r.extend(7u32.to_le_bytes());
        r.extend([0; 8]);
        r.extend(body);
        r
    }

    fn body(bytes: &[u8]) -> RecordBody<'_> {
        RecordBody::new(&Record::parse(bytes).expect("record")).expect("body")
    }

    fn data(extra: usize) -> Vec<u8> {
        let words = [2u32, 0, 2, 0x27].iter().flat_map(|x| x.to_le_bytes());
        let floats = [1.0f32, 1.0, 0.4, 1.5, 1.25, 50.0]
            .iter()
            .flat_map(|x| x.to_le_bytes());
        words.chain(floats).chain(vec![0; extra]).collect()
    }

    #[test]
    fn a_shot_of_either_size_and_a_path_with_its_shots() {
        for extra in [0, 4] {
            let bytes = record(b"CAMS", &[(b"DATA", data(extra))]);
            let body = body(&bytes);
            let v = CameraShot::decode(&body, false).expect("shot");
            assert_eq!(
                (v.action, v.location, v.target, v.flags),
                (ACTION_HIT, 0, 2, 0x27)
            );
            assert_eq!(v.time_multipliers, [1.0, 1.0, 0.4]);
            assert_eq!(
                (v.max_time, v.min_time, v.percent_between),
                (1.5, 1.25, 50.0)
            );
        }
        let bad = record(b"CAMS", &[(b"DATA", vec![0; 12])]);
        assert!(CameraShot::decode(&body(&bad), false).is_err());

        let anam = [3u32, 4].iter().flat_map(|x| x.to_le_bytes()).collect();
        let shot = |i: u32| (b"SNAM", i.to_le_bytes().to_vec());
        let bytes = record(b"CPTH", &[(b"ANAM", anam), shot(9), shot(8)]);
        let body = body(&bytes);
        let v = CameraPath::decode(&body, false).expect("path");
        assert_eq!((v.parent.raw(), v.previous.raw()), (3, 4));
        assert_eq!(v.shots.iter().map(|s| s.raw()).collect::<Vec<_>>(), [9, 8]);
    }
}
