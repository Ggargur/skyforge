//! Synthetic sound records, laid out like the vanilla ones.

use sky_esp::Record;

use super::*;
use crate::sound::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], subs: &[Vec<u8>]) -> &'static RecordBody<'static> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(0x1234u32.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    let bytes: &'static [u8] = Vec::leak(v);
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn round_trips<'a, T: RecordView<'a>>(v: &T, body: &RecordBody<'_>) {
    assert_eq!(v.subrecords_raw(), body.data());
}

#[test]
fn soun_points_at_its_descriptor() {
    let b = rec(
        b"SOUN",
        &[
            sub(b"EDID", &zs("OBJWindmillSolitudeLP")),
            sub(
                b"OBND",
                &[
                    0xe5, 0xff, 0xe5, 0xff, 0xf4, 0xff, 0x1b, 0, 0x1b, 0, 0x0c, 0,
                ],
            ),
            sub(b"FNAM", &zs("fx\\old.wav")),
            sub(b"SDSC", &u32s(&[0xF58])),
        ],
    );
    let s = Soun::decode(b, false).unwrap();
    assert_eq!(s.edid, "OBJWindmillSolitudeLP");
    assert_eq!(s.descriptor, Some(FormRef(0xF58)));
    assert_eq!(s.bounds.unwrap().min, [-27, -27, -12]);
    assert_eq!(s.unknown.len(), 1, "FNAM kept raw");
    round_trips(&s, b);
}

#[test]
fn sndr_decodes_files_values_looping_and_conditions() {
    let mut ctda = vec![0u8; 32];
    ctda[8] = 0x48; // a function index
    let b = rec(
        b"SNDR",
        &[
            sub(b"EDID", &zs("AMBWindLP")),
            sub(b"CNAM", &u32s(&[SNDR_STANDARD])),
            sub(b"GNAM", &u32s(&[0x172A1])),
            sub(b"ANAM", &zs("Data\\Sound\\FX\\AMB\\Wind_01.wav")),
            sub(b"ANAM", &zs("Data\\Sound\\FX\\AMB\\Wind_02.wav")),
            sub(b"ONAM", &u32s(&[0xABF1A])),
            sub(b"CTDA", &ctda),
            sub(b"LNAM", &[0, LOOP, 0, 0x11]),
            sub(b"BNAM", &[0xFB, 5, 0x40, 2, 0xB0, 0x00]),
        ],
    );
    let s = Sndr::decode(b, false).unwrap();
    assert_eq!(s.kind, Some(SNDR_STANDARD));
    assert_eq!(s.files.len(), 2);
    assert_eq!(s.files[1], "Data\\Sound\\FX\\AMB\\Wind_02.wav");
    assert_eq!(s.category, Some(FormRef(0x172A1)));
    assert_eq!(s.output_model, Some(FormRef(0xABF1A)));
    assert!(s.is_looping());
    assert_eq!(s.rumble, Some(0x11));
    assert_eq!(s.conditions.len(), 1);
    let v = s.values.unwrap();
    assert_eq!(
        (
            v.frequency_shift,
            v.frequency_variance,
            v.priority,
            v.db_variance
        ),
        (-5, 5, 64, 2)
    );
    assert!((v.static_attenuation_db - 1.76).abs() < 1e-6);
    round_trips(&s, b);
}

#[test]
fn sndr_rejects_bad_sizes() {
    for (sig, d) in [
        (b"LNAM", vec![0u8; 3]),
        (b"BNAM", vec![0u8; 7]),
        (b"GNAM", vec![0u8; 2]),
    ] {
        let b = rec(b"SNDR", &[sub(sig, &d)]);
        assert!(Sndr::decode(b, false).is_err(), "{sig:?}");
    }
}

#[test]
fn snct_scales_volumes() {
    let b = rec(
        b"SNCT",
        &[
            sub(b"EDID", &zs("AudioCategorySFX")),
            sub(b"FNAM", &u32s(&[SNCT_ON_MENU])),
            sub(b"PNAM", &u32s(&[0x10AA60])),
            sub(b"VNAM", &[0x65, 0xE6]),
            sub(b"UNAM", &[0xFF, 0xFF]),
        ],
    );
    let s = Snct::decode(b, false).unwrap();
    assert_eq!(s.flags, Some(SNCT_ON_MENU));
    assert_eq!(s.parent, Some(FormRef(0x10AA60)));
    assert!((s.volume.unwrap() - 0.9).abs() < 1e-3);
    assert_eq!(s.menu_default, Some(1.0));
    round_trips(&s, b);
}

#[test]
fn sopm_reads_attenuation_and_speakers() {
    let mut anam = vec![0x80, 0x9d, 0xfa, 0x00];
    anam.extend(300f32.to_le_bytes());
    anam.extend(4000f32.to_le_bytes());
    anam.extend([100, 70, 35, 15, 0, 0, 0, 0]);
    let onam: Vec<u8> = (0..24).collect();
    let b = rec(
        b"SOPM",
        &[
            sub(b"EDID", &zs("SOMDialogue3D4000")),
            sub(b"NAM1", &[SOPM_ATTENUATES, 0, 0, 0x23]),
            sub(b"MNAM", &u32s(&[SOPM_SPEAKER_OUTPUT])),
            sub(b"ONAM", &onam),
            sub(b"ANAM", &anam),
        ],
    );
    let s = Sopm::decode(b, false).unwrap();
    assert!(s.attenuates());
    assert_eq!(s.reverb_send, Some(0x23));
    assert_eq!(s.kind, Some(SOPM_SPEAKER_OUTPUT));
    assert_eq!(s.speakers.unwrap()[2][7], 23);
    let a = s.attenuation.unwrap();
    assert_eq!(
        (a.min_distance, a.max_distance, a.curve),
        (300.0, 4000.0, [100, 70, 35, 15, 0])
    );
    round_trips(&s, b);
    let b = rec(b"SOPM", &[sub(b"ANAM", &[0u8; 16])]);
    assert!(Sopm::decode(b, false).is_err());
}

#[test]
fn musc_and_must_decode() {
    let b = rec(
        b"MUSC",
        &[
            sub(b"EDID", &zs("MUSSpecialWordOfPower")),
            sub(
                b"FNAM",
                &u32s(&[MUSC_PLAYS_ONE_SELECTION | MUSC_DUCKS_CURRENT_TRACK]),
            ),
            sub(b"PNAM", &[1, 0, 0xB8, 0x0B]),
            sub(b"WNAM", &6f32.to_le_bytes()),
            sub(b"TNAM", &u32s(&[0x17412, 0x17413])),
        ],
    );
    let m = Musc::decode(b, false).unwrap();
    assert_eq!(m.priority, Some(1));
    assert_eq!(m.ducking_db, Some(30.0));
    assert_eq!(m.fade, Some(6.0));
    assert_eq!(m.tracks, vec![FormRef(0x17412), FormRef(0x17413)]);
    round_trips(&m, b);

    let mut ctda = vec![0u8; 32];
    ctda[8] = 0x12;
    let b = rec(
        b"MUST",
        &[
            sub(b"EDID", &zs("MUSCombat04CG")),
            sub(b"CNAM", &u32s(&[MUST_SINGLE])),
            sub(b"ANAM", &zs("Data\\Music\\Combat\\MUS_Combat_04_CG.wav")),
            sub(
                b"BNAM",
                &zs("\\Data\\Music\\Combat\\MUS_Combat_04_Finale.wav"),
            ),
            sub(b"FNAM", &[0, 0, 0x60, 0x40, 0, 0, 0x80, 0x3f]),
            sub(b"LNAM", &[0u8; 12]),
            sub(b"CITC", &u32s(&[1])),
            sub(b"CTDA", &ctda),
        ],
    );
    let t = Must::decode(b, false).unwrap();
    assert_eq!(t.kind, Some(MUST_SINGLE));
    assert_eq!(
        t.file.as_deref(),
        Some("Data\\Music\\Combat\\MUS_Combat_04_CG.wav")
    );
    assert_eq!(t.cue_points, vec![3.5, 1.0]);
    assert_eq!(t.conditions.len(), 1);
    assert!(t.loop_data.is_some());
    round_trips(&t, b);
    let b = rec(b"MUST", &[sub(b"FNAM", &[0u8; 6])]);
    assert!(Must::decode(b, false).is_err());
}

#[test]
fn aspc_decodes() {
    let b = rec(
        b"ASPC",
        &[
            sub(b"EDID", &zs("IntRoomWoodLargeTempleAcousticSpace")),
            sub(b"OBND", &[0u8; 12]),
            sub(b"SNAM", &u32s(&[0xC5D08])),
            sub(b"RDAT", &u32s(&[0x10F90E])),
            sub(b"BNAM", &u32s(&[0xE3246])),
        ],
    );
    let a = Aspc::decode(b, false).unwrap();
    assert_eq!(a.ambient, Some(FormRef(0xC5D08)));
    assert_eq!(a.region, Some(FormRef(0x10F90E)));
    assert_eq!(a.reverb, Some(FormRef(0xE3246)));
    round_trips(&a, b);
}

#[test]
fn regn_groups_fields_under_their_rdat() {
    let mut rdsa = Vec::new();
    for (s, f, c) in [(0xDB6DDu32, 0xFu32, 1.0f32), (0xDB6DE, 0x5, 0.1)] {
        rdsa.extend(s.to_le_bytes());
        rdsa.extend(f.to_le_bytes());
        rdsa.extend(c.to_le_bytes());
    }
    let b = rec(
        b"REGN",
        &[
            sub(b"EDID", &zs("WeatherCoastFog")),
            sub(b"RCLR", &[0xba, 0xd2, 0xda, 0]),
            sub(b"WNAM", &u32s(&[0x3C])),
            sub(b"RPLI", &u32s(&[0])),
            sub(b"RPLD", &[0u8; 16]),
            sub(b"RDAT", &[3, 0, 0, 0, 1, 0x5f, 0, 0]),
            sub(b"RDWT", &u32s(&[0x10A235, 100, 0])),
            sub(b"RDAT", &[7, 0, 0, 0, 0, 0x32, 0, 0]),
            sub(b"RDMO", &u32s(&[0x17411])),
            sub(b"RDSA", &rdsa),
        ],
    );
    let r = Regn::decode(b, false).unwrap();
    assert_eq!(r.worldspace, Some(FormRef(0x3C)));
    assert_eq!(r.entries.len(), 2);
    assert_eq!(r.entries[0].kind, REGION_WEATHER);
    assert!(r.entries[0].overrides);
    assert_eq!(r.entries[0].weathers[0].chance, 100);
    let s = r.sound().unwrap();
    assert_eq!(s.priority, 0x32);
    assert_eq!(s.music, Some(FormRef(0x17411)));
    assert_eq!(s.sounds.len(), 2);
    assert_eq!(
        s.sounds[1].flags,
        REGION_SOUND_PLEASANT | REGION_SOUND_RAINY
    );
    assert!((s.sounds[1].chance - 0.1).abs() < 1e-6);
    round_trips(&r, b);

    let b = rec(b"REGN", &[sub(b"RDSA", &[0u8; 12])]);
    assert!(Regn::decode(b, false).is_err(), "RDSA before any RDAT");
    let b = rec(
        b"REGN",
        &[
            sub(b"RDAT", &[7, 0, 0, 0, 0, 0, 0, 0]),
            sub(b"RDSA", &[0u8; 13]),
        ],
    );
    assert!(Regn::decode(b, false).is_err(), "partial entry");
}

#[test]
fn footstep_chain_decodes() {
    let b = rec(
        b"FSTS",
        &[
            sub(b"EDID", &zs("NPCWerewolfFootstepSet")),
            sub(b"XCNT", &u32s(&[1, 1, 0, 0, 0])),
            sub(b"DATA", &u32s(&[0x12F15, 0x5A289])),
        ],
    );
    let s = Fsts::decode(b, false).unwrap();
    assert_eq!(s.counts, Some([1, 1, 0, 0, 0]));
    assert_eq!(s.footsteps.len(), 2);
    round_trips(&s, b);

    let b = rec(
        b"FSTP",
        &[
            sub(b"EDID", &zs("FSTWalkLeft")),
            sub(b"DATA", &u32s(&[0xE02])),
            sub(b"ANAM", &zs("FootLeft")),
        ],
    );
    let p = Fstp::decode(b, false).unwrap();
    assert_eq!(
        (p.impacts, p.tag.as_deref()),
        (Some(FormRef(0xE02)), Some("FootLeft"))
    );

    let b = rec(
        b"IPDS",
        &[
            sub(b"PNAM", &u32s(&[0x10D5CC, 0xE01])),
            sub(b"PNAM", &u32s(&[0x100752, 0x172A6])),
        ],
    );
    let d = Ipds::decode(b, false).unwrap();
    assert_eq!(d.impacts[1], (FormRef(0x100752), FormRef(0x172A6)));

    let b = rec(
        b"IPCT",
        &[
            sub(b"DATA", &[0u8; 24]),
            sub(b"SNAM", &u32s(&[0x55])),
            sub(b"NAM1", &u32s(&[0x56])),
        ],
    );
    let i = Ipct::decode(b, false).unwrap();
    assert_eq!(
        (i.sound, i.sound2),
        (Some(FormRef(0x55)), Some(FormRef(0x56)))
    );
    round_trips(&i, b);
}

/// `WPNBlade1HandVsFleshImpact`'s fields, as the vanilla master has them.
#[test]
fn ipct_reads_its_effect_decal_and_sounds() {
    let data = [
        0xae, 0x47, 0xe1, 0x3d, 0x02, 0, 0, 0, 0, 0, 0xaa, 0x42, 0, 0, 0x80, 0x41, 1, 0, 0, 0, 0,
        3, 0, 0,
    ];
    let mut dodt = Vec::new();
    for f in [12.0f32, 24.0, 8.0, 20.0, 32.0, 500.0, 1.0] {
        dodt.extend(f.to_le_bytes());
    }
    dodt.extend([4, 0x72, 0x7f, 0, 0xff, 0xff, 0xff, 0]);
    let b = rec(
        b"IPCT",
        &[
            sub(b"EDID", &zs("WPNBlade1HandVsFleshImpact")),
            sub(
                b"MODL",
                &zs("Effects\\ImpactEffects\\BloodSprayImpact01.nif"),
            ),
            sub(b"DATA", &data),
            sub(b"DODT", &dodt),
            sub(b"DNAM", &u32s(&[0x1F827])),
            sub(b"ENAM", &u32s(&[0x1F828])),
            sub(b"SNAM", &u32s(&[0x3C74D])),
            sub(b"NAM2", &u32s(&[0x99])),
        ],
    );
    let i = Ipct::decode(b, false).unwrap();
    assert_eq!(
        i.model.as_deref(),
        Some("Effects\\ImpactEffects\\BloodSprayImpact01.nif")
    );
    let d = i.data.unwrap();
    assert!((d.duration - 0.11).abs() < 1e-6);
    assert_eq!(d.orientation, ImpactOrientation::ProjectileReflection);
    assert_eq!((d.angle_threshold, d.placement_radius), (85.0, 16.0));
    assert_eq!((d.sound_level, d.flags, d.result), (1, 0, 3));
    let decal = i.decal.unwrap();
    assert_eq!(
        (
            decal.min_width,
            decal.max_width,
            decal.min_height,
            decal.max_height
        ),
        (12.0, 24.0, 8.0, 20.0)
    );
    assert_eq!((decal.depth, decal.shininess), (32.0, 500.0));
    assert_eq!((decal.parallax_passes, decal.flags), (4, 0x72));
    assert_eq!(decal.color, [0xff, 0xff, 0xff, 0]);
    assert_eq!(i.texture_set, Some(FormRef(0x1F827)));
    assert_eq!(i.secondary_texture_set, Some(FormRef(0x1F828)));
    assert_eq!(i.sound, Some(FormRef(0x3C74D)));
    assert_eq!(i.hazard, Some(FormRef(0x99)));
    assert!(i.has_decal());
    round_trips(&i, b);

    // "No decal data" (a spark on metal): none, whatever the texture set.
    let mut quiet = data;
    quiet[20] = IPCT_NO_DECAL_DATA;
    let b = rec(
        b"IPCT",
        &[sub(b"DATA", &quiet), sub(b"DNAM", &u32s(&[0x1F827]))],
    );
    assert!(!Ipct::decode(b, false).unwrap().has_decal());
    // Wrong sizes are errors, not guesses.
    for (sig, len) in [(b"DATA", 23), (b"DODT", 35)] {
        let b = rec(b"IPCT", &[sub(sig, &vec![0; len])]);
        assert!(Ipct::decode(b, false).is_err(), "{len}");
    }
}

#[test]
fn cell_wrld_and_arma_sound_fields() {
    let b = rec(
        b"CELL",
        &[
            sub(b"XCLR", &u32s(&[0x10FDC6, 0x10FE79])),
            sub(b"XCAS", &u32s(&[0x10EE74])),
            sub(b"XCMO", &u32s(&[0x17411])),
        ],
    );
    let c = Cell::decode(b, false).unwrap();
    assert_eq!(c.regions.len(), 2);
    assert_eq!(c.acoustic_space, Some(FormRef(0x10EE74)));
    assert_eq!(c.music, Some(FormRef(0x17411)));
    let b = rec(b"WRLD", &[sub(b"ZNAM", &u32s(&[0x17410]))]);
    assert_eq!(
        Wrld::decode(b, false).unwrap().music,
        Some(FormRef(0x17410))
    );
    let b = rec(b"ARMA", &[sub(b"SNDD", &u32s(&[0xF23E6]))]);
    assert_eq!(
        Arma::decode(b, false).unwrap().footstep_set,
        Some(FormRef(0xF23E6))
    );
}

#[test]
fn typed_decode_dispatches_sound_records() {
    let b = rec(b"SNDR", &[sub(b"EDID", &zs("X"))]);
    assert!(matches!(decode(b, false), Ok(Some(Typed::Sndr(_)))));
    let b = rec(b"MUSC", &[sub(b"EDID", &zs("X"))]);
    assert!(matches!(decode(b, false), Ok(Some(Typed::Musc(_)))));
}

#[test]
fn havok_material_ids_are_the_crc_of_the_lowercase_material_name() {
    // nif.xml's SkyrimHavokMaterial values.
    assert_eq!(havok_material_id("Broken Stone"), 131_151_687);
    assert_eq!(havok_material_id("Stone"), 3_741_512_247);
    assert_eq!(havok_material_id("Grass"), 1_848_600_814);
    assert_eq!(havok_material_id("MaterialBlade1HandSmall"), 2_617_944_780);
}

#[test]
fn matt_has_its_name_parent_and_impacts() {
    let b = rec(
        b"MATT",
        &[
            sub(b"EDID", &zs("MaterialStairsStone")),
            sub(b"PNAM", &u32s(&[0x12F34])),
            sub(b"MNAM", &zs("StairsStone")),
            sub(
                b"CNAM",
                &[0, 0, 0x80, 0x3f, 0, 0, 0x80, 0x3f, 0, 0, 0x80, 0x3f],
            ),
            sub(b"BNAM", &(-1.0f32).to_le_bytes()),
            sub(b"FNAM", &u32s(&[MATT_STAIR_MATERIAL])),
            sub(b"HNAM", &u32s(&[0x5A286])),
        ],
    );
    let m = Matt::decode(b, false).unwrap();
    assert_eq!(m.parent, Some(FormRef(0x12F34)));
    assert_eq!(m.name.as_deref(), Some("StairsStone"));
    assert_eq!(m.color, Some([1.0; 3]));
    assert_eq!(m.flags, Some(MATT_STAIR_MATERIAL));
    assert_eq!(m.impacts, Some(FormRef(0x5A286)));
    round_trips(&m, b);
}

#[test]
fn revb_reads_its_i3dl2_parameters() {
    // IntRoomStoneLargeReverb.
    let data = [
        0x3d, 0x0b, 0xb2, 0x0b, 0xfd, 0xfc, 0xf9, 0x00, 0x64, 0x23, 0x2f, 0x53, 0x53, 0x00,
    ];
    let b = rec(
        b"REVB",
        &[
            sub(b"EDID", &zs("IntRoomStoneLargeReverb")),
            sub(b"DATA", &data),
        ],
    );
    let r = Revb::decode(b, false).unwrap();
    let d = r.data.unwrap();
    assert_eq!((d.decay_time, d.hf_reference), (2877, 2994));
    assert_eq!(
        (d.room_filter, d.room_hf_filter, d.reflections, d.reverb_amp),
        (-3, -4, -7, 0)
    );
    assert_eq!(
        (d.decay_hf_ratio, d.reflect_delay, d.reverb_delay),
        (100, 35, 47)
    );
    assert_eq!((d.diffusion, d.density), (83, 83));
    round_trips(&r, b);
}

#[test]
fn dobj_maps_keys_to_forms() {
    let mut dnam = Vec::new();
    for (k, f) in [(b"BTMS", 0x3418Eu32), (b"MORP", 0), (b"DLMT", 0x12F38)] {
        dnam.extend(k);
        dnam.extend(f.to_le_bytes());
    }
    let b = rec(
        b"DOBJ",
        &[
            sub(b"EDID", &zs("DefaultObjectManager")),
            sub(b"DNAM", &dnam),
        ],
    );
    let d = crate::Dobj::decode(b, false).unwrap();
    assert_eq!(d.objects.len(), 3);
    assert_eq!(d.get(b"BTMS"), Some(FormRef(0x3418E)));
    assert_eq!(d.get(b"DLMT"), Some(FormRef(0x12F38)));
    // A null form is not set.
    assert_eq!(d.get(b"MORP"), None);
    assert_eq!(d.get(b"XXXX"), None);
    round_trips(&d, b);
}
