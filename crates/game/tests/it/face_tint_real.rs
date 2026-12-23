//! The player's painted face map against the FaceGen tint textures the
//! game exported for NPCs of the ten playable races. Needs SKYRIM_DATA.

use sky_dds::Dds;
use sky_loadorder::GlobalFormId;
use sky_render::face_tint::{self, Layer, SIZE};
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::actors::{ActorRecords, Form};
use sky_world::tints::{self, Face, Record};

/// One NPC of each race, by its FormID in `Skyrim.esm`.
const NPCS: [(&str, u32); 10] = [
    ("Nazir", 0x4DDA0),
    ("Bothela", 0x1338B),
    ("Jzargo", 0x1C195),
    ("Syndus", 0x29DAA),
    ("Nagrub", 0x13B7F),
    ("Uthgerd", 0x918E2),
    ("Irileth", 0x13BB8),
    ("Ondolemar", 0x133AF),
    ("Proventus", 0x13BBA),
    ("Jaree-Ra", 0x1328D),
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn painted_maps_match_the_exported_face_tints() {
    let dir = std::path::PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let world = World::open(&dir, &["Skyrim.esm"]).expect("world");
    let vfs = (0..9)
        .fold(Vfs::builder(), |b, i| {
            b.archive(dir.join(format!("Skyrim - Textures{i}.bsa")))
        })
        .build()
        .expect("vfs");
    let read = |p: &str| vfs.read(p).ok().map(|d| d.to_vec());
    let mut far = Vec::new();
    let mut races = std::collections::HashSet::new();
    for (name, id) in NPCS {
        let form = |id| ActorRecords::form(&world, id);
        let Some(Form::Npc(npc)) = form(GlobalFormId::new(0, id)) else {
            panic!("{name} is not an NPC");
        };
        let race_id = npc.race.expect("race");
        let Some(Form::Race(race)) = form(race_id) else {
            panic!("{name} has no race");
        };
        races.insert(race_id);
        let layers = tints::colored(&world, &race.tints[usize::from(npc.female)]);
        let face = Face {
            layers: &layers,
            own: Some(Record {
                tints: &npc.tints,
                qnam: npc.skin_tone,
            }),
            chosen: &[],
        };
        let layers: Vec<_> = (face.paint().into_iter())
            .map(|p| Layer {
                mask: p.mask,
                rgb: p.rgb,
                value: p.value,
            })
            .collect();
        let ours = face_tint::compose(&layers, read);
        let path =
            format!("textures/actors/character/facegendata/facetint/skyrim.esm/{id:08x}.dds");
        let exported = read(&path).unwrap_or_else(|| panic!("{name}: no {path}"));
        let dds = Dds::parse(&exported).expect("dds");
        assert_eq!((dds.width(), dds.height()), (SIZE, SIZE));
        let theirs = dds.decode_rgba8(0, 0).expect("decode");
        let total: u64 = (ours
            .as_chunks::<4>()
            .0
            .iter()
            .zip(theirs.as_chunks::<4>().0))
        .flat_map(|(a, b)| (0..3).map(move |c| u64::from(a[c].abs_diff(b[c]))))
        .sum();
        let mean = total as f64 / f64::from(SIZE * SIZE * 3);
        println!(
            "{name}: mean difference {mean:.2} of 255 over {} layers",
            layers.len()
        );
        far.push((name, mean));
    }
    assert_eq!(races.len(), 10, "one of each race");
    // The exports are DXT5: its rounding is most of what is left.
    assert!(far.iter().all(|f| f.1 < 3.0), "{far:?}");
}
