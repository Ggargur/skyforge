//! The face sliders of character creation: the `NPC_` face morph values
//! (`NAM9`) and the nose, eyes and mouth types (`NAMA`), which shape a
//! head built from head parts (see [`crate::actors`]).
//!
//! A morph slider goes from -1 to 1, the span of the `NAM9` values of the
//! game's `NPC_` records, in tenths. A type slider goes over the types the
//! race lists (`RACE` head data `MPAI`/`MPAV`, xEdit: index 0 nose, 2
//! eyes, 3 lips, bit `n` the type `n`) and type 0, which no `.tri` file
//! morphs: the plain face.
//!
//! TODO(unverified): the original's step, and which `sRSM*` text the
//! original puts on which value (read from the settings' names).

/// The `NAM9` values that move the face (the 19th is the vampire's).
pub const MORPHS: usize = 18;
/// The `NAMA` places of the nose, eyes and mouth types.
const TYPE_PARTS: [usize; 3] = [0, 2, 3];
/// Every face slider: the morphs, then the types.
pub const SLIDERS: usize = MORPHS + TYPE_PARTS.len();
/// A morph value of 1 in a [`FaceChoice`].
pub const STEPS: i8 = 10;
/// Types a race's `MPAV` flags can name here.
pub const MAX_TYPES: u8 = 64;

/// The text setting of each slider.
pub const TEXT_SETTINGS: [&str; SLIDERS] = [
    "sRSMNoseLength",
    "sRSMNoseHeight",
    "sRSMJawHeight",
    "sRSMJawWidth",
    "sRSMJawForward",
    "sRSMCheekboneHeight",
    "sRSMCheekboneWidth",
    "sRSMEyeHeight",
    "sRSMEyeWidth",
    "sRSMBrowHeight",
    "sRSMBrowWidth",
    "sRSMBrowForward",
    "sRSMMouthHeight",
    "sRSMMouthForward",
    "sRSMChinWidth",
    "sRSMChinLength",
    "sRSMChinForward",
    "sRSMEyeDepth",
    "sRSMNoseTypes",
    "sRSMEyeTypes",
    "sRSMMouthTypes",
];
/// The settings that count the nose, eye and mouth types, and what
/// `Skyrim.esm` sets them to.
pub const TYPE_COUNT_SETTINGS: [(&str, u8); 3] = [
    ("iNoseMorphCount", 31),
    ("iEyeMorphCount", 38),
    ("iLipMorphCount", 31),
];

/// A slider the player moved: `value` in tenths for a morph, the type's
/// number for a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceChoice {
    pub slider: u8,
    pub value: i8,
}

impl FaceChoice {
    /// Whether a slider can hold it.
    pub fn valid(self) -> bool {
        let slider = usize::from(self.slider);
        if slider < MORPHS {
            (-STEPS..=STEPS).contains(&self.value)
        } else {
            slider < SLIDERS && (0..MAX_TYPES as i8).contains(&self.value)
        }
    }
}

/// Where `slider` stands: the choice, else what the record says, else the
/// middle or the plain type.
pub fn worn(
    slider: usize,
    chosen: &[FaceChoice],
    morphs: Option<[f32; 19]>,
    types: Option<[u32; 4]>,
) -> i8 {
    if let Some(c) = chosen.iter().find(|c| usize::from(c.slider) == slider) {
        return c.value;
    }
    if slider < MORPHS {
        let v = morphs.map_or(0.0, |m| m[slider]);
        // A NaN is taken as 0 by the cast.
        (v.clamp(-1.0, 1.0) * f32::from(STEPS)).round() as i8
    } else {
        let part = TYPE_PARTS.get(slider - MORPHS);
        types
            .zip(part)
            .map(|(t, &p)| t[p])
            .filter(|&t| t < u32::from(MAX_TYPES))
            .map_or(0, |t| t as i8)
    }
}

/// The values `slider` walks: for a type, those of `listed` below `count`,
/// with 0 and the worn one.
pub fn places(slider: usize, listed: [u64; 3], count: u8, worn: i8) -> Vec<i8> {
    if slider < MORPHS {
        return (-STEPS..=STEPS).collect();
    }
    let Some(&flags) = listed.get(slider - MORPHS) else {
        return Vec::new();
    };
    (0..count.min(MAX_TYPES) as i8)
        .filter(|&n| n == 0 || n == worn || flags >> n & 1 != 0)
        .collect()
}

/// Puts the choices over the record's values. A slider not moved keeps the
/// record's exact value.
pub fn apply(chosen: &[FaceChoice], morphs: &mut Option<[f32; 19]>, types: &mut Option<[u32; 4]>) {
    for c in chosen.iter().filter(|c| c.valid()) {
        let slider = usize::from(c.slider);
        if slider < MORPHS {
            morphs.get_or_insert([0.0; 19])[slider] = f32::from(c.value) / f32::from(STEPS);
        } else {
            types.get_or_insert([u32::MAX; 4])[TYPE_PARTS[slider - MORPHS]] = c.value as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(slider: u8, value: i8) -> FaceChoice {
        FaceChoice { slider, value }
    }

    #[test]
    fn a_choice_goes_over_the_record_and_leaves_the_rest_exact() {
        let mut record = [0.0; 19];
        (record[0], record[3]) = (0.35, -0.26);
        let (mut morphs, mut types) = (Some(record), None);
        let chosen = [choice(0, -10), choice(18, 4), choice(20, 2)];
        apply(&chosen, &mut morphs, &mut types);
        let morphs = morphs.unwrap();
        assert_eq!((morphs[0], morphs[3]), (-1.0, -0.26));
        assert_eq!(types, Some([4, u32::MAX, u32::MAX, 2]));
    }

    #[test]
    fn a_slider_starts_at_the_record_and_hostile_values_stay_in_range() {
        let mut record = [0.0; 19];
        (record[0], record[1], record[2]) = (0.35, f32::NAN, 1e30);
        let at = |s| worn(s, &[], Some(record), Some([3, 0, u32::MAX, 900]));
        assert_eq!([at(0), at(1), at(2)], [4, 0, 10]);
        assert_eq!([at(18), at(19), at(20)], [3, 0, 0]);
        assert_eq!(worn(0, &[choice(0, -3)], Some(record), None), -3);
        assert!(!choice(0, 11).valid() && !choice(18, -1).valid() && !choice(21, 0).valid());
    }

    #[test]
    fn a_type_slider_offers_what_the_race_lists_and_the_worn_one() {
        let listed = [0b1_0110, 0, u64::MAX];
        assert_eq!(places(18, listed, 31, 0), [0, 1, 2, 4]);
        assert_eq!(places(18, listed, 31, 7), [0, 1, 2, 4, 7]);
        assert_eq!(places(19, listed, 31, 0), [0]);
        assert_eq!(places(20, listed, 3, 0), [0, 1, 2]);
        assert_eq!(places(0, listed, 31, 0).len(), 21);
    }
}
