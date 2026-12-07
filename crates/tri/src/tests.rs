use super::*;

/// A stat morph: name, vertex indices, positions.
type StatMorph = (&'static str, Vec<i32>, Vec<[f32; 3]>);

/// A FRTRI003 file: `base` vertices, one triangle, the `diffs` morphs
/// (name, scale, deltas per vertex) and the `stats` morphs (name,
/// vertex indices, positions).
struct Writer {
    base: Vec<[f32; 3]>,
    texture_coords: bool,
    labelled: Vec<(i32, &'static str)>,
    diffs: Vec<(&'static str, f32, Vec<[i16; 3]>)>,
    stats: Vec<StatMorph>,
}

impl Writer {
    fn new(base: Vec<[f32; 3]>) -> Writer {
        Writer {
            base,
            texture_coords: true,
            labelled: Vec::new(),
            diffs: Vec::new(),
            stats: Vec::new(),
        }
    }

    fn diff(mut self, name: &'static str, scale: f32, d: Vec<[i16; 3]>) -> Writer {
        self.diffs.push((name, scale, d));
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = b"FRTRI003".to_vec();
        let i = |b: &mut Vec<u8>, v: i32| b.extend_from_slice(&v.to_le_bytes());
        let f = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_le_bytes());
        let v = self.base.len() as i32;
        let stat_verts: usize = self.stats.iter().map(|s| s.1.len()).sum();
        for x in [
            v,
            1,
            0,
            self.labelled.len() as i32,
            0,
            if self.texture_coords { v } else { 0 },
            i32::from(self.texture_coords),
            self.diffs.len() as i32,
            self.stats.len() as i32,
            stat_verts as i32,
        ] {
            i(&mut b, x);
        }
        b.extend_from_slice(&[0; 16]);
        for p in &self.base {
            p.iter().for_each(|&c| f(&mut b, c));
        }
        for s in &self.stats {
            for p in &s.2 {
                p.iter().for_each(|&c| f(&mut b, c));
            }
        }
        [0, 1, 2].iter().for_each(|&t| i(&mut b, t));
        for (index, label) in &self.labelled {
            i(&mut b, *index);
            i(&mut b, label.len() as i32 + 1);
            b.extend_from_slice(label.as_bytes());
            b.push(0);
        }
        if self.texture_coords {
            for _ in &self.base {
                f(&mut b, 0.5);
                f(&mut b, 0.5);
            }
            [0, 1, 2].iter().for_each(|&t| i(&mut b, t));
        }
        for (name, scale, d) in &self.diffs {
            i(&mut b, name.len() as i32 + 1);
            b.extend_from_slice(name.as_bytes());
            b.push(0);
            f(&mut b, *scale);
            for p in d {
                p.iter()
                    .for_each(|&c| b.extend_from_slice(&c.to_le_bytes()));
            }
        }
        for (name, idx, _) in &self.stats {
            i(&mut b, name.len() as i32 + 1);
            b.extend_from_slice(name.as_bytes());
            b.push(0);
            i(&mut b, idx.len() as i32);
            idx.iter().for_each(|&x| i(&mut b, x));
        }
        b
    }
}

fn three() -> Vec<[f32; 3]> {
    vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
}

#[test]
fn parses_base_vertices_and_morph_names() {
    let bytes = Writer::new(three())
        .diff("NoseLong", 0.5, vec![[2, 0, 0], [0, 0, 0], [0, -4, 0]])
        .diff("SkinnyMorph", 1.0, vec![[0; 3]; 3])
        .bytes();
    let t = Tri::parse(&bytes).unwrap();
    assert_eq!(t.vertex_count(), 3);
    assert_eq!(t.base(), three());
    let names: Vec<&str> = t.morphs().iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["NoseLong", "SkinnyMorph"]);
    let m = t.morph("noselong").expect("case-insensitive lookup");
    assert_eq!(m.delta(0), [1.0, 0.0, 0.0]);
    assert_eq!(m.delta(2), [0.0, -2.0, 0.0]);
    assert!(t.morph("NoseShort").is_none());
}

#[test]
fn a_name_given_twice_finds_the_first() {
    // The vanilla female head chargen file names two morphs `NoseType9`
    // (the second stands where `NoseType10` would be); FaceGen heads use
    // the first.
    let bytes = Writer::new(three())
        .diff("NoseType9", 1.0, vec![[1, 0, 0]; 3])
        .diff("NoseType9", 1.0, vec![[0, 1, 0]; 3])
        .bytes();
    let t = Tri::parse(&bytes).unwrap();
    assert_eq!(t.morph("NoseType9").unwrap().delta(0), [1.0, 0.0, 0.0]);
}

#[test]
fn applying_adds_weighted_deltas() {
    let bytes = Writer::new(three())
        .diff("A", 0.5, vec![[2, 0, 0], [0, 2, 0], [0, 0, 2]])
        .diff("B", 1.0, vec![[0, 0, 1]; 3])
        .bytes();
    let t = Tri::parse(&bytes).unwrap();
    let mut p = three();
    let used = t
        .apply(&[("a", 0.5), ("B", 2.0), ("Missing", 1.0)], &mut p)
        .unwrap();
    assert_eq!(used, 2);
    assert_eq!(p, [[0.5, 0.0, 2.0], [1.0, 0.5, 2.0], [0.0, 1.0, 2.5]]);
}

#[test]
fn applying_to_a_shape_of_another_size_is_an_error() {
    let bytes = Writer::new(three()).diff("A", 1.0, vec![[1; 3]; 3]).bytes();
    let t = Tri::parse(&bytes).unwrap();
    let mut p = vec![[0.0; 3]; 4];
    assert_eq!(
        t.apply(&[("A", 1.0)], &mut p),
        Err(TriError::VertexCount { tri: 3, shape: 4 })
    );
    assert_eq!(p, vec![[0.0; 3]; 4]);
}

#[test]
fn files_without_texture_coordinates_or_with_labels_and_stat_morphs_parse() {
    let mut w = Writer::new(three()).diff("A", 1.0, vec![[1, 2, 3]; 3]);
    w.texture_coords = false;
    w.labelled = vec![(1, "tip")];
    w.stats = vec![("S", vec![0, 2], vec![[9.0; 3], [8.0; 3]])];
    let t = Tri::parse(&w.bytes()).unwrap();
    assert_eq!(t.base(), three());
    assert_eq!(t.morph("A").unwrap().delta(1), [1.0, 2.0, 3.0]);
}

#[test]
fn hostile_files_error_without_panic() {
    let good = Writer::new(three()).diff("A", 1.0, vec![[1; 3]; 3]).bytes();
    assert_eq!(Tri::parse(b"FRTRI002").err(), Some(TriError::BadMagic));
    for len in 0..good.len() {
        assert!(Tri::parse(&good[..len]).is_err(), "truncated at {len}");
    }
    // Absurd counts must not allocate or overflow.
    for field in 0..10 {
        for v in [-1i32, i32::MAX] {
            let mut b = good.clone();
            b[8 + field * 4..12 + field * 4].copy_from_slice(&v.to_le_bytes());
            let _ = Tri::parse(&b);
        }
    }
    // A name length past the end.
    let mut b = good.clone();
    let at = b.len() - 3 * 6 - 4 - 2 - 4;
    b[at..at + 4].copy_from_slice(&1000i32.to_le_bytes());
    assert!(Tri::parse(&b).is_err());
}
