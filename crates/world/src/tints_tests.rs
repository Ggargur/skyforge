use super::*;

fn form(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

fn layer(index: u16, kind: u16, presets: &[(u32, u8, u8)]) -> TintLayer {
    TintLayer {
        index,
        kind,
        mask: format!("textures/{index}.dds"),
        default: presets.first().map(|p| form(p.0)),
        presets: (presets.iter())
            .map(|&(id, grey, value)| TintPreset {
                color: form(id),
                rgb: [grey; 3],
                value,
            })
            .collect(),
    }
}

fn layers() -> Vec<TintLayer> {
    let mut paint = [
        layer(2, WAR_PAINT, &[(9, 0, 0), (10, 10, 100), (11, 20, 60)]),
        layer(3, NO_KIND, &[(9, 0, 0), (10, 10, 80), (11, 20, 60)]),
    ];
    paint.iter_mut().for_each(|p| p.default = None);
    let skin = layer(1, SKIN_TONE, &[(5, 200, 100), (6, 100, 50)]);
    [vec![skin], paint.to_vec()].concat()
}

fn face<'a>(layers: &'a [TintLayer], chosen: &'a [TintChoice]) -> Face<'a> {
    Face {
        layers,
        own: None,
        chosen,
    }
}

#[test]
fn the_race_default_and_the_record_give_the_start() {
    let l = layers();
    let plain = face(&l, &[]);
    assert_eq!(plain.skin_tone(), Some([200.0 / 255.0; 3]));
    assert_eq!(plain.paint().len(), 1, "no paint by default");
    let own = [NpcTint {
        index: 3,
        rgb: [1, 2, 3],
        value: 40,
    }];
    let worn = Face {
        own: Some(Record {
            tints: &own,
            qnam: Some([0.0, 0.5, 1.0]),
        }),
        ..face(&l, &[])
    };
    let paint = worn.paint();
    assert_eq!(paint[0].rgb, [0, 128, 255], "QNAM is the skin");
    assert_eq!((paint[1].rgb, paint[1].value), ([1, 2, 3], 40));
    assert_eq!(worn.slider(TintSlot::Paint), Some((3, 2)));
}

#[test]
fn a_paint_replaces_the_other_and_keeps_its_colour() {
    let l = layers();
    let none = face(&l, &[]);
    assert_eq!(none.slider(TintSlot::Paint), Some((3, 0)));
    assert_eq!(none.slider(TintSlot::PaintColor), None);
    let first = none.choose(TintSlot::Paint, 1).expect("paint");
    let second = face(&l, &first)
        .choose(TintSlot::PaintColor, 1)
        .expect("colour");
    let third = face(&l, &second).choose(TintSlot::Paint, 2).expect("paint");
    let painted = face(&l, &third);
    assert_eq!(painted.paint()[1].mask, "textures/3.dds");
    assert_eq!(painted.paint()[1].rgb, [20; 3]);
    assert_eq!(painted.paint().len(), 2, "one paint");
    let off = painted.choose(TintSlot::Paint, 0).expect("none");
    assert_eq!(off.len(), 1);
    assert_eq!(face(&l, &off).paint().len(), 1);
}

#[test]
fn the_skin_tone_is_greyed_by_its_value_and_a_gone_colour_falls_back() {
    let l = layers();
    let dark = face(&l, &[])
        .choose(TintSlot::Color(SKIN_TONE), 1)
        .expect("tone");
    let want = (BASE + (100.0 - BASE) * 0.5) / 255.0;
    assert_eq!(face(&l, &dark).skin_tone(), Some([want; 3]));
    assert_eq!(
        face(&l, &dark).slider(TintSlot::Color(SKIN_TONE)),
        Some((2, 1))
    );
    let gone = [TintChoice {
        color: form(77),
        ..dark[0]
    }];
    assert_eq!(face(&l, &gone).skin_tone(), face(&l, &[]).skin_tone());
    assert_eq!(face(&l, &[]).choose(TintSlot::Color(SKIN_TONE), 2), None);
    assert_eq!(face(&[], &[]).slider(TintSlot::Paint), None);
}

/// Two layers of one index (a modded race): a second choice for the index
/// replaces the first, as a save with two of them is refused.
#[test]
fn a_layer_index_listed_twice_keeps_one_choice() {
    let presets = [(5, 200, 100), (6, 100, 50)];
    let l = [layer(5, 1, &presets), layer(5, 2, &presets)];
    let lips = face(&l, &[]).choose(TintSlot::Color(1), 1).expect("lips");
    let cheeks = face(&l, &lips)
        .choose(TintSlot::Color(2), 0)
        .expect("cheeks");
    let want = TintChoice {
        layer: 5,
        color: form(5),
        value: 100,
    };
    assert_eq!(cheeks, [want]);
    // Another index stays.
    let l = [layer(5, 1, &presets), layer(6, 2, &presets)];
    let both = face(&l, &lips).choose(TintSlot::Color(2), 0);
    assert_eq!(both.expect("cheeks").len(), 2);
}

/// An Orc preset wears two paints and a Khajiit one three: a new colour for
/// the first leaves the others.
#[test]
fn a_colour_for_one_of_two_worn_paints_leaves_the_other() {
    let l = layers();
    let tint = |index| NpcTint {
        index,
        rgb: [10; 3],
        value: 100,
    };
    let own = [tint(2), tint(3)];
    let record = Some(Record {
        tints: &own,
        qnam: None,
    });
    fn worn<'a>(
        layers: &'a [TintLayer],
        chosen: &'a [TintChoice],
        own: Option<Record<'a>>,
    ) -> Face<'a> {
        Face {
            own,
            ..face(layers, chosen)
        }
    }
    let painted = |chosen: &[TintChoice]| {
        let paint = worn(&l, chosen, record).paint();
        // Past the skin tone.
        let greys = paint.iter().skip(1).map(|p| (p.mask.clone(), p.rgb[0]));
        greys.collect::<Vec<_>>()
    };
    let colour = worn(&l, &[], record)
        .choose(TintSlot::PaintColor, 1)
        .expect("colour");
    assert_eq!(
        painted(&colour),
        [("textures/2.dds".into(), 20), ("textures/3.dds".into(), 10)]
    );
    // The paint slider still takes both off, for none or another.
    for at in [0, 2] {
        let chosen = worn(&l, &colour, record)
            .choose(TintSlot::Paint, at)
            .expect("paint");
        assert_eq!(painted(&chosen).len(), at.min(1), "{at}");
        // Back on the first one's place both show again.
        let back = worn(&l, &chosen, record)
            .choose(TintSlot::Paint, 1)
            .expect("paint");
        assert_eq!(painted(&back).len(), 2, "{at}");
    }
}
