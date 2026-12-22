//! What the vanilla animations confirm by themselves of the description
//! of the compressed data (`sky_hkx::spline`, `sky_hkx::quant`); never run
//! in CI:
//! `SKYRIM_DATA=... cargo test -p sky-hkx --test it spline_real:: -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sky_hkx::packfile::field;
use sky_hkx::spline::{Channel, SplineAnimation, TrackBlock};
use sky_hkx::{AnimationContainer, AnimationData, Packfile};
use sky_vfs::Vfs;

#[derive(Default, Debug)]
struct Seen {
    animations: usize,
    blocks: usize,
    float_blocks: usize,
    degrees: BTreeSet<usize>,
    translation_bytes: BTreeSet<u8>,
    rotation_formats: BTreeSet<u8>,
    scale_bytes: BTreeSet<u8>,
    /// Bits seen in the three flag bytes (translation, rotation, scale).
    flags: [u8; 3],
    bad: BTreeMap<&'static str, usize>,
    /// Neighbouring rotation control points, and those within `|dot| > 0.9`.
    neighbours: (usize, usize),
    /// Shared boundary frames: tracks compared, and the worst rotation
    /// (`1 - |dot|`) and translation differences, the latter as a part of
    /// the translation where that is over 1 (one kill move holds a track
    /// some 2e11 away, so only a relative difference says anything).
    boundaries: usize,
    rotation_jump: f32,
    translation_jump: f32,
}

impl Seen {
    fn check(&mut self, what: &'static str, ok: bool) {
        if !ok {
            *self.bad.entry(what).or_default() += 1;
        }
    }

    fn channel<const N: usize>(&mut self, c: &Channel<N>, last: f32) {
        let Channel::Spline(s) = c else { return };
        let p = s.degree;
        self.degrees.insert(p);
        self.check(
            "control points > frames",
            s.points.len() as f32 <= last + 1.0,
        );
        self.check("first knots", s.knots[..=p].iter().all(|&k| k == 0.0));
        self.check(
            "last knots",
            s.knots[s.knots.len() - p - 1..].iter().all(|&k| k == last),
        );
    }

    fn animation(&mut self, a: &SplineAnimation, float_offsets: &[u32]) {
        let p = &a.params;
        self.animations += 1;
        self.check(
            "mask size",
            p.mask_and_quantization_size
                == (4 * p.transform_tracks + p.float_tracks).next_multiple_of(4),
        );
        let per_block = p.max_frames_per_block - 1;
        let steps = p.num_frames.saturating_sub(1);
        self.check(
            "block duration",
            (p.block_duration - per_block as f32 * p.frame_duration).abs() < 1e-4,
        );
        self.check(
            "duration",
            (p.duration - steps as f32 * p.frame_duration).abs() < 1e-3,
        );
        self.check(
            "block count",
            p.num_blocks == steps.div_ceil(per_block).max(1),
        );
        for (b, block) in a.blocks.iter().enumerate() {
            self.blocks += 1;
            self.float_blocks += usize::from(p.float_tracks > 0);
            let (start, end) = a.block_spans[b];
            self.check(
                "floatBlockOffsets is not the end of the transform data",
                float_offsets.get(b).map(|&o| o as usize) == Some(end - start),
            );
            let last = per_block.min(steps - b * per_block) as f32;
            for t in block {
                self.channel(&t.translation, last);
                self.channel(&t.rotation, last);
                self.channel(&t.scale, last);
                if let Channel::Spline(s) = &t.rotation {
                    for w in s.points.windows(2) {
                        let d: f32 = w[0].iter().zip(&w[1]).map(|(a, b)| a * b).sum();
                        self.neighbours.0 += 1;
                        self.neighbours.1 += usize::from(d.abs() > 0.9);
                    }
                }
            }
            if let Some(next) = a.blocks.get(b + 1) {
                for (x, y) in block.iter().zip(next) {
                    self.boundary(x, y, last);
                }
            }
        }
    }

    fn boundary(&mut self, a: &TrackBlock, b: &TrackBlock, last: f32) {
        let (x, y) = (a.eval(last), b.eval(0.0));
        let dot: f32 = x.rotation.iter().zip(&y.rotation).map(|(p, q)| p * q).sum();
        let r = 1.0 - dot.abs();
        let t = (0..3)
            .map(|i| {
                let (p, q) = (x.translation[i], y.translation[i]);
                (p - q).abs() / p.abs().max(1.0)
            })
            .fold(0.0f32, f32::max);
        self.boundaries += 1;
        self.rotation_jump = self.rotation_jump.max(r);
        self.translation_jump = self.translation_jump.max(t);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_the_vanilla_animations_confirm() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let paths: Vec<String> = vfs
        .list("")
        .filter(|p| p.ends_with(".hkx"))
        .map(str::to_owned)
        .collect();
    let mut seen = Seen::default();
    for path in &paths {
        let bytes = vfs.read(path).expect("read");
        let pf = Packfile::parse(&bytes).expect("packfile");
        if pf.find("hkaAnimationContainer").is_none() {
            continue;
        }
        let container = AnimationContainer::read(&pf).expect("container");
        // The container lists its animations in file order.
        let objects = pf
            .objects()
            .iter()
            .filter(|o| o.class == "hkaSplineCompressedAnimation");
        let splines = container.animations.iter().filter_map(|a| match &a.data {
            AnimationData::Spline(s) => Some(s),
            _ => None,
        });
        for (object, a) in objects.zip(splines) {
            let at = |o| field(object.offset, o).expect("offset");
            let words = |o| {
                let (start, n) = pf.array(at(o), 4, "offsets").expect("array");
                (0..n)
                    .map(|i| pf.u32(start + 4 * i, "offset").expect("offset"))
                    .collect::<Vec<u32>>()
            };
            let (blocks, float_offsets) = (words(88), words(104));
            let (start, len) = pf.array(at(152), 1, "data").expect("data");
            let raw = pf.bytes(start, len as usize, "data").expect("data");
            for &b in &blocks[..a.params.num_blocks] {
                let masks = &raw[b as usize..][..4 * a.params.transform_tracks];
                for m in masks.as_chunks::<4>().0 {
                    seen.translation_bytes.insert(1 + (m[0] & 3));
                    seen.scale_bytes.insert(1 + (m[0] >> 6));
                    if m[2] != 0 {
                        seen.rotation_formats.insert((m[0] >> 2) & 0xF);
                    }
                    for (f, &v) in seen.flags.iter_mut().zip(&m[1..]) {
                        *f |= v;
                    }
                }
            }
            seen.animation(a, &float_offsets);
        }
    }
    println!("{seen:#?}");
    assert_eq!(seen.bad, BTreeMap::new());
    assert!(seen.float_blocks > 2000 && seen.boundaries > 30_000);
    assert!(seen.rotation_jump < 1e-3, "{}", seen.rotation_jump);
    assert!(seen.translation_jump < 0.05, "{}", seen.translation_jump);
    assert!(seen.neighbours.1 * 1000 > seen.neighbours.0 * 995);
    // Only these occur, so only these are confirmed: nothing says that the
    // other quantizations are read right.
    assert_eq!(seen.degrees, BTreeSet::from([1, 3]));
    assert_eq!(seen.translation_bytes, BTreeSet::from([2]));
    assert_eq!(seen.scale_bytes, BTreeSet::from([2]));
    assert_eq!(seen.rotation_formats, BTreeSet::from([1]));
    // No `w` bit on the vectors, every bit on the rotations.
    assert_eq!(seen.flags, [0x77, 0xFF, 0x77]);
}
