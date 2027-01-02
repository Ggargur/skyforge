//! Game settings (`GMST`): the float, integer and string ones, read by
//! name.
//!
//! A read walks only the `GMST` top group of each plugin (a few thousand
//! small records), in load order so later plugins win. It is still work:
//! callers read the names they need together, once (at boot), and keep
//! the values; [`World::settings_reads`] counts the reads.

use std::sync::atomic::Ordering;

use sky_esp::{Entry, Signature};

use crate::World;

/// The float settings `names` (editor ids, case-insensitive), in order;
/// None for a name the load order does not set.
pub fn float_settings(world: &World<'_>, names: &[&str]) -> Vec<Option<f32>> {
    raw_settings(world, names)
        .into_iter()
        .map(|b| b.map(f32::from_le_bytes))
        .collect()
}

/// The first four bytes of the settings `names` (editor ids,
/// case-insensitive), in order: a float (`f...`) or an integer (`i...`)
/// by the name's first letter. None for a name the load order does not
/// set.
pub fn raw_settings(world: &World<'_>, names: &[&str]) -> Vec<Option<[u8; 4]>> {
    world.settings_reads.fetch_add(1, Ordering::Relaxed);
    let mut out = vec![None; names.len()];
    for plugin in &world.plugins {
        let Ok(Some(top)) = plugin.top_group(Signature(*b"GMST")) else {
            continue;
        };
        for entry in top.entries() {
            let Ok(Entry::Record(rec)) = entry else {
                continue;
            };
            let Ok(data) = rec.data() else {
                continue;
            };
            let mut at = None;
            let mut value = None;
            for s in sky_esp::Subrecords::new(&data).flatten() {
                match &s.signature.0 {
                    b"EDID" => {
                        let edid = s.data.split(|&c| c == 0).next().unwrap_or_default();
                        at = names
                            .iter()
                            .position(|n| n.as_bytes().eq_ignore_ascii_case(edid));
                        if at.is_none() {
                            break;
                        }
                    }
                    b"DATA" => {
                        value = s.data.get(..4).and_then(|b| <[u8; 4]>::try_from(b).ok());
                    }
                    _ => {}
                }
            }
            if let (Some(i), Some(d)) = (at, value) {
                out[i] = Some(d);
            }
        }
    }
    out
}

/// A string setting (`s...`) as its winning plugin stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSetting {
    /// The plugin's load-order position.
    pub plugin: usize,
    /// Whether the plugin is localized: [`TextSetting::data`] is then a
    /// string id into its `.STRINGS` table.
    pub localized: bool,
    /// The `DATA` bytes (at most [`MAX_SETTING_TEXT`]).
    pub data: Vec<u8>,
}

/// The longest string setting kept.
pub const MAX_SETTING_TEXT: usize = 4096;

/// The string settings `names` (editor ids, case-insensitive), in order;
/// later plugins win. None for a name the load order does not set or
/// whose text is too long.
pub fn text_settings(world: &World<'_>, names: &[&str]) -> Vec<Option<TextSetting>> {
    record_texts(world, *b"GMST", *b"DATA", names)
}

/// The names (`FULL`) of the actor value records whose editor ids are
/// `names` (`AVSpeechcraft`; case-insensitive), in order, as
/// [`text_settings`] gives settings.
pub fn actor_value_names(world: &World<'_>, names: &[&str]) -> Vec<Option<TextSetting>> {
    record_texts(world, *b"AVIF", *b"FULL", names)
}

/// The descriptions (`DESC`, a long-text table string when localized) of
/// the actor values `names` (`AVOneHanded`), in order.
pub fn actor_value_descriptions(world: &World<'_>, names: &[&str]) -> Vec<Option<TextSetting>> {
    record_texts(world, *b"AVIF", *b"DESC", names)
}

/// The `field` of the `sig` records whose editor ids are `names`.
fn record_texts(
    world: &World<'_>,
    sig: [u8; 4],
    field: [u8; 4],
    names: &[&str],
) -> Vec<Option<TextSetting>> {
    world.settings_reads.fetch_add(1, Ordering::Relaxed);
    let mut out = vec![None; names.len()];
    for (index, plugin) in world.plugins.iter().enumerate() {
        let Ok(Some(top)) = plugin.top_group(Signature(sig)) else {
            continue;
        };
        let localized = plugin.header().is_localized();
        for entry in top.entries() {
            let Ok(Entry::Record(rec)) = entry else {
                continue;
            };
            let Ok(data) = rec.data() else {
                continue;
            };
            let mut at = None;
            let mut value = None;
            for s in sky_esp::Subrecords::new(&data).flatten() {
                match s.signature.0 {
                    [b'E', b'D', b'I', b'D'] => {
                        let edid = s.data.split(|&c| c == 0).next().unwrap_or_default();
                        at = names
                            .iter()
                            .position(|n| n.as_bytes().eq_ignore_ascii_case(edid));
                        if at.is_none() {
                            break;
                        }
                    }
                    f if f == field && s.data.len() <= MAX_SETTING_TEXT => {
                        value = Some(s.data.to_vec());
                    }
                    _ => {}
                }
            }
            if let (Some(i), Some(data)) = (at, value) {
                out[i] = Some(TextSetting {
                    plugin: index,
                    localized,
                    data,
                });
            }
        }
    }
    out
}

/// How a skill learns (`AVIF` `AVSK`, xEdit; UESP "Skyrim:Leveling").
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SkillLearning {
    /// Experience a use gives: base × this ...
    pub use_mult: f32,
    /// ... + this.
    pub use_offset: f32,
    /// Experience to go up from level L: this × L^`fSkillUseCurve` ...
    pub improve_mult: f32,
    /// ... + this.
    pub improve_offset: f32,
}

/// The learning values (`AVSK`) of the actor value records whose editor
/// ids are `names` (case-insensitive), in order; later plugins win.
pub fn skill_learning(world: &World<'_>, names: &[&str]) -> Vec<Option<SkillLearning>> {
    let mut out = vec![None; names.len()];
    for plugin in &world.plugins {
        let Ok(Some(top)) = plugin.top_group(Signature(*b"AVIF")) else {
            continue;
        };
        for entry in top.entries() {
            let Ok(Entry::Record(rec)) = entry else {
                continue;
            };
            let Ok(data) = rec.data() else {
                continue;
            };
            let mut at = None;
            let mut value = None;
            for s in sky_esp::Subrecords::new(&data).flatten() {
                match &s.signature.0 {
                    b"EDID" => {
                        let edid = s.data.split(|&c| c == 0).next().unwrap_or_default();
                        at = names
                            .iter()
                            .position(|n| n.as_bytes().eq_ignore_ascii_case(edid));
                        if at.is_none() {
                            break;
                        }
                    }
                    b"AVSK" if s.data.len() >= 16 => {
                        let f = |i: usize| {
                            let v = f32::from_le_bytes(
                                s.data[i * 4..i * 4 + 4].try_into().unwrap_or_default(),
                            );
                            if v.is_finite() { v } else { 0.0 }
                        };
                        value = Some(SkillLearning {
                            use_mult: f(0),
                            use_offset: f(1),
                            improve_mult: f(2),
                            improve_offset: f(3),
                        });
                    }
                    _ => {}
                }
            }
            if let (Some(i), Some(v)) = (at, value) {
                out[i] = Some(v);
            }
        }
    }
    out
}

impl World<'_> {
    /// How many times [`float_settings`] read the settings.
    pub fn settings_reads(&self) -> usize {
        self.settings_reads.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use sky_esp::testutil::{group, record, sub, tes4, zstr};

    use super::*;
    use crate::testutil::world_of;

    fn gmst(id: u32, name: &str, v: f32) -> Vec<u8> {
        let mut body = sub(b"EDID", &zstr(name));
        body.extend(sub(b"DATA", &v.to_le_bytes()));
        record(b"GMST", 0, id, &body)
    }

    #[test]
    fn reads_float_settings_by_name_later_plugins_winning() {
        let mut f = tes4(1, 2, &[], None);
        let mut g = gmst(0x800, "fBlockMax", 0.7);
        g.extend(gmst(0x801, "fBleedoutDefault", 0.15));
        f.extend(group(*b"GMST", 0, &g));
        let mut patch = tes4(0, 1, &["Test.esm"], None);
        patch.extend(group(*b"GMST", 0, &gmst(0x800, "fBlockMax", 0.5)));
        let world = world_of(vec![("Test.esm", f), ("Patch.esp", patch)]).expect("world");
        assert_eq!(world.settings_reads(), 0);
        assert_eq!(
            float_settings(&world, &["fbleedoutdefault", "fBlockMax", "fNone"]),
            [Some(0.15), Some(0.5), None]
        );
        assert_eq!(world.settings_reads(), 1);
    }

    #[test]
    fn reads_string_settings_with_their_plugin() {
        let gmst = |id: u32, name: &str, data: &[u8]| {
            let mut b = sub(b"EDID", &zstr(name));
            b.extend(sub(b"DATA", data));
            record(b"GMST", 0, id, &b)
        };
        let mut a = tes4(1, 2, &[], None);
        a.extend(group(
            *b"GMST",
            0,
            &[
                gmst(0x800, "sNotEnoughVendorGold", &zstr("Sell anyway?")),
                gmst(0x801, "sOther", &zstr("Other")),
            ]
            .concat(),
        ));
        // A localized plugin's string setting is a string id.
        let mut b = tes4(1 | 0x80, 1, &["A.esm"], None);
        b.extend(group(
            *b"GMST",
            0,
            &gmst(0x802, "sOther", &7u32.to_le_bytes()),
        ));
        let world = world_of(vec![("A.esm", a), ("B.esm", b)]).expect("world");
        let got = text_settings(&world, &["snotenoughvendorgold", "sOther", "sNone"]);
        assert_eq!(
            got[0],
            Some(TextSetting {
                plugin: 0,
                localized: false,
                data: zstr("Sell anyway?"),
            })
        );
        assert_eq!(
            got[1],
            Some(TextSetting {
                plugin: 1,
                localized: true,
                data: 7u32.to_le_bytes().to_vec(),
            })
        );
        assert_eq!(got[2], None);
        // An actor value's name.
        let mut c = tes4(1, 1, &[], None);
        let mut body = sub(b"EDID", &zstr("AVSpeechcraft"));
        body.extend(sub(b"FULL", &zstr("Speech")));
        c.extend(group(*b"AVIF", 0, &record(b"AVIF", 0, 0x461, &body)));
        let world = world_of(vec![("C.esm", c)]).expect("world");
        assert_eq!(
            actor_value_names(&world, &["avspeechcraft"]),
            [Some(TextSetting {
                plugin: 0,
                localized: false,
                data: zstr("Speech"),
            })]
        );
    }

    #[test]
    fn reads_a_skills_learning_values() {
        let mut f = tes4(1, 2, &[], None);
        let mut body = sub(b"EDID", &zstr("AVSpeechcraft"));
        let mut avsk = Vec::new();
        for v in [0.36f32, 0.0, 2.0, 0.0] {
            avsk.extend(v.to_le_bytes());
        }
        body.extend(sub(b"AVSK", &avsk));
        let mut avif = record(b"AVIF", 0, 0x461, &body);
        avif.extend(record(b"AVIF", 0, 0x462, &sub(b"EDID", &zstr("AVOther"))));
        f.extend(group(*b"AVIF", 0, &avif));
        let world = world_of(vec![("Test.esm", f)]).expect("world");
        assert_eq!(
            skill_learning(&world, &["avspeechcraft", "AVOther", "AVNone"]),
            [
                Some(SkillLearning {
                    use_mult: 0.36,
                    use_offset: 0.0,
                    improve_mult: 2.0,
                    improve_offset: 0.0,
                }),
                None,
                None
            ]
        );
    }
}
