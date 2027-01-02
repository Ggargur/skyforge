//! Packfile writer and spline encoder: synthetic fixtures for tests (the
//! `writer` feature). Writes the layout the reader expects (see
//! [`crate::packfile`], [`crate::classes`], [`crate::spline`]); not meant
//! to produce files the original engine loads.

use crate::classes::{AnnotationTrack, Binding, Skeleton};
use crate::packfile::{FILE_VERSION, HEADER_LEN, MAGIC, SECTION_HEADER_LEN};
use crate::quant::{self, RotationFormat};
use crate::spline::{QsTransform, SplineParams};

const DATA_SECTION: u32 = 2;

/// Object data plus its fixups.
#[derive(Debug, Default, Clone)]
pub struct DataWriter {
    pub data: Vec<u8>,
    pub local: Vec<(u32, u32)>,
    pub global: Vec<(u32, u32)>,
    /// `(offset, class)` of each object.
    pub objects: Vec<(u32, String)>,
}

impl DataWriter {
    pub fn pos(&self) -> u32 {
        self.data.len() as u32
    }

    pub fn align(&mut self, n: usize) {
        let to = self.data.len().next_multiple_of(n);
        self.data.resize(to, 0);
    }

    /// Appends `n` zero bytes at 16-byte alignment; returns their offset.
    pub fn reserve(&mut self, n: usize) -> u32 {
        self.align(16);
        let at = self.pos();
        self.data.resize(self.data.len() + n, 0);
        at
    }

    /// Starts an object of `class` and `size` bytes.
    pub fn object(&mut self, class: &str, size: usize) -> u32 {
        let at = self.reserve(size);
        self.objects.push((at, class.to_owned()));
        at
    }

    pub fn set(&mut self, at: u32, bytes: &[u8]) {
        let at = at as usize;
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    pub fn set_u32(&mut self, at: u32, v: u32) {
        self.set(at, &v.to_le_bytes());
    }

    pub fn set_f32(&mut self, at: u32, v: f32) {
        self.set(at, &v.to_le_bytes());
    }

    /// Writes the `hkArray` at `field` over `bytes` (stored at 16-byte
    /// alignment) holding `count` elements.
    pub fn array(&mut self, field: u32, bytes: &[u8], count: usize) {
        if count > 0 {
            let at = self.reserve(bytes.len());
            self.set(at, bytes);
            self.local.push((field, at));
        }
        self.set_u32(field + 8, count as u32);
        self.set_u32(field + 12, count as u32 | 0x8000_0000);
    }

    /// An array of pointers to `targets`.
    pub fn pointer_array(&mut self, field: u32, targets: &[u32]) {
        if targets.is_empty() {
            self.array(field, &[], 0);
            return;
        }
        let at = self.reserve(8 * targets.len());
        for (i, &t) in targets.iter().enumerate() {
            self.global.push((at + 8 * i as u32, t));
        }
        self.local.push((field, at));
        self.set_u32(field + 8, targets.len() as u32);
        self.set_u32(field + 12, targets.len() as u32 | 0x8000_0000);
    }

    /// An `hkStringPtr` at `field`.
    pub fn string(&mut self, field: u32, s: &str) {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        let at = self.reserve(b.len());
        self.set(at, &b);
        self.local.push((field, at));
    }

    pub fn pointer(&mut self, field: u32, target: u32) {
        self.global.push((field, target));
    }
}

fn table(entries: impl IntoIterator<Item = Vec<u32>>) -> Vec<u8> {
    let mut out: Vec<u8> = entries
        .into_iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    while !out.len().is_multiple_of(16) {
        out.push(0xFF);
    }
    out
}

/// Assembles a packfile around `data` (root object at offset 0).
pub fn packfile(data: &DataWriter) -> Vec<u8> {
    // __classnames__
    let mut names = Vec::new();
    let mut name_at = std::collections::HashMap::new();
    for (_, class) in &data.objects {
        if name_at.contains_key(class) {
            continue;
        }
        names.extend_from_slice(&0u32.to_le_bytes());
        names.push(0x09);
        name_at.insert(class.clone(), names.len() as u32);
        names.extend_from_slice(class.as_bytes());
        names.push(0);
    }
    while !names.len().is_multiple_of(16) {
        names.push(0xFF);
    }
    let mut body = data.data.clone();
    while !body.len().is_multiple_of(16) {
        body.push(0);
    }
    let local = table(data.local.iter().map(|&(s, d)| vec![s, d]));
    let global = table(data.global.iter().map(|&(s, d)| vec![s, DATA_SECTION, d]));
    let virt = table(
        data.objects
            .iter()
            .map(|(at, c)| vec![*at, 0, name_at.get(c).copied().unwrap_or(0)]),
    );

    let names_start = HEADER_LEN + 3 * SECTION_HEADER_LEN;
    let types_start = names_start + names.len();
    let data_start = types_start;
    let mut out = Vec::new();
    for m in MAGIC {
        out.extend_from_slice(&m.to_le_bytes());
    }
    let ints = |out: &mut Vec<u8>, v: &[i32]| {
        for x in v {
            out.extend_from_slice(&x.to_le_bytes());
        }
    };
    ints(&mut out, &[0, FILE_VERSION]);
    out.extend_from_slice(&[8, 1, 0, 1]);
    // sections, contents section/offset, class name section/offset
    let root_name = data
        .objects
        .first()
        .and_then(|(_, c)| name_at.get(c).copied())
        .unwrap_or(0) as i32;
    ints(&mut out, &[3, 2, 0, 0, root_name]);
    let mut version = b"hk_2010.2.0-r1".to_vec();
    version.resize(16, 0);
    version[15] = 0xFF;
    out.extend_from_slice(&version);
    ints(&mut out, &[0, -1]);
    let section = |out: &mut Vec<u8>, tag: &str, start: usize, parts: [usize; 4]| {
        let mut t = tag.as_bytes().to_vec();
        t.resize(19, 0);
        t.push(0xFF);
        out.extend_from_slice(&t);
        let [data, local, global, virt] = parts;
        let end = data + local + global + virt;
        for v in [
            start,
            data,
            data + local,
            data + local + global,
            end,
            end,
            end,
        ] {
            out.extend_from_slice(&(v as u32).to_le_bytes());
        }
    };
    let n = names.len();
    section(&mut out, "__classnames__", names_start, [n, 0, 0, 0]);
    section(&mut out, "__types__", types_start, [0, 0, 0, 0]);
    section(
        &mut out,
        "__data__",
        data_start,
        [body.len(), local.len(), global.len(), virt.len()],
    );
    out.extend_from_slice(&names);
    out.extend_from_slice(&body);
    out.extend_from_slice(&local);
    out.extend_from_slice(&global);
    out.extend_from_slice(&virt);
    out
}

/// An animation encoded as `hkaSplineCompressedAnimation` fields.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedSpline {
    pub params: SplineParams,
    pub block_offsets: Vec<u32>,
    pub data: Vec<u8>,
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn pad(out: &mut Vec<u8>, n: usize) {
    while !out.len().is_multiple_of(n) {
        out.push(0);
    }
}

/// Clamped knots for `k` points of degree `d` (interior knots 1, 2, ...,
/// last knot `k - 1`).
pub fn clamped_knots(k: usize, d: usize) -> Vec<u8> {
    let mut knots = vec![0u8; d + 1];
    for i in 1..k - d {
        knots.push(i as u8);
    }
    knots.extend(std::iter::repeat_n((k - 1) as u8, d + 1));
    knots
}

/// Writes the spline header (count, degree, knots) of `k` points.
fn spline_header(out: &mut Vec<u8>, k: usize, d: usize) {
    out.extend_from_slice(&((k - 1) as u16).to_le_bytes());
    out.push(d as u8);
    out.extend_from_slice(&clamped_knots(k, d));
}

/// Encodes a vector channel (16-bit control points) and returns its
/// flags byte.
fn vector(out: &mut Vec<u8>, values: &[[f32; 3]], default: f32, degree: usize) -> u8 {
    let first = values[0];
    let mut flags = 0u8;
    for c in 0..3 {
        if values.iter().any(|v| v[c] != first[c]) {
            flags |= 0x10 << c;
        } else if first[c] != default {
            flags |= 1 << c;
        }
    }
    if flags & 0x70 == 0 {
        for (c, &v) in first.iter().enumerate() {
            if flags & (1 << c) != 0 {
                put_f32(out, v);
            }
        }
        return flags;
    }
    spline_header(out, values.len(), degree);
    pad(out, 4);
    let mut range = [(0.0f32, 0.0f32); 3];
    for c in 0..3 {
        if flags & (0x10 << c) != 0 {
            let lo = values.iter().map(|v| v[c]).fold(f32::INFINITY, f32::min);
            let hi = values
                .iter()
                .map(|v| v[c])
                .fold(f32::NEG_INFINITY, f32::max);
            range[c] = (lo, hi);
            put_f32(out, lo);
            put_f32(out, hi);
        } else if flags & (1 << c) != 0 {
            put_f32(out, first[c]);
        }
    }
    for v in values {
        for c in 0..3 {
            if flags & (0x10 << c) != 0 {
                let (lo, hi) = range[c];
                let q = ((v[c] - lo) / (hi - lo) * 65535.0)
                    .round()
                    .clamp(0.0, 65535.0) as u16;
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
    }
    pad(out, 4);
    flags
}

fn rotation(out: &mut Vec<u8>, values: &[[f32; 4]], f: RotationFormat, degree: usize) -> u8 {
    let first = values[0];
    let flags = if values.iter().any(|v| *v != first) {
        spline_header(out, values.len(), degree);
        pad(out, f.align());
        for v in values {
            out.extend(quant::encode(f, *v).unwrap_or_default());
        }
        0xF0
    } else if first != [0.0, 0.0, 0.0, 1.0] {
        pad(out, f.align());
        out.extend(quant::encode(f, first).unwrap_or_default());
        0x0F
    } else {
        0
    };
    pad(out, 4);
    flags
}

/// Encodes `frames[f][track]` sampled every `frame_duration` seconds:
/// blocks of `max_frames_per_block` frames, every changing component a
/// clamped B-spline of `degree` whose control points are the frame values
/// (degree 1 reproduces the frames exactly, up to quantization).
/// Translation and scale use 16-bit control points.
pub fn encode_spline(
    frames: &[Vec<QsTransform>],
    frame_duration: f32,
    max_frames_per_block: usize,
    rot: RotationFormat,
    degree: usize,
) -> EncodedSpline {
    let tracks = frames.first().map_or(0, Vec::len);
    let num_frames = frames.len();
    let step = max_frames_per_block - 1;
    let num_blocks = (num_frames - 1).div_ceil(step).max(1);
    let mut data = Vec::new();
    let mut block_offsets = Vec::new();
    let mask_size = 4 * tracks;
    for b in 0..num_blocks {
        pad(&mut data, 16);
        let start = data.len();
        block_offsets.push(start as u32);
        let fs = &frames[b * step..(b * step + max_frames_per_block).min(num_frames)];
        let d = degree.min(fs.len() - 1).max(1);
        data.resize(start + mask_size, 0);
        pad(&mut data, 4);
        for t in 0..tracks {
            let tr: Vec<[f32; 3]> = fs.iter().map(|f| f[t].translation).collect();
            let ro: Vec<[f32; 4]> = fs.iter().map(|f| f[t].rotation).collect();
            let sc: Vec<[f32; 3]> = fs.iter().map(|f| f[t].scale).collect();
            let pf = vector(&mut data, &tr, 0.0, d);
            let rf = rotation(&mut data, &ro, rot, d);
            let sf = vector(&mut data, &sc, 1.0, d);
            let q = 1 | (rot.bits() << 2) | (1 << 6);
            data[start + 4 * t..start + 4 * t + 4].copy_from_slice(&[q, pf, rf, sf]);
        }
    }
    let block_duration = step as f32 * frame_duration;
    EncodedSpline {
        params: SplineParams {
            transform_tracks: tracks,
            float_tracks: 0,
            num_frames,
            num_blocks,
            max_frames_per_block,
            mask_and_quantization_size: mask_size,
            block_duration,
            frame_duration,
            duration: (num_frames - 1) as f32 * frame_duration,
        },
        block_offsets,
        data,
    }
}

fn qs_bytes(t: &QsTransform) -> Vec<u8> {
    let mut v = Vec::with_capacity(48);
    for x in t.translation.iter().chain(&[0.0]) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in &t.rotation {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in t.scale.iter().chain(&[0.0]) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v
}

fn write_skeleton(w: &mut DataWriter, s: &Skeleton) -> u32 {
    let at = w.object("hkaSkeleton", 120);
    w.string(at + 16, &s.name);
    let parents: Vec<u8> = s
        .bones
        .iter()
        .flat_map(|b| b.parent.map_or(-1i16, |p| p as i16).to_le_bytes())
        .collect();
    w.array(at + 24, &parents, s.bones.len());
    let bones_at = w.reserve(16 * s.bones.len());
    for (i, b) in s.bones.iter().enumerate() {
        let slot = bones_at + 16 * i as u32;
        w.string(slot, &b.name);
        w.set(slot + 8, &[u8::from(b.lock_translation)]);
    }
    if !s.bones.is_empty() {
        w.local.push((at + 40, bones_at));
    }
    w.set_u32(at + 48, s.bones.len() as u32);
    w.set_u32(at + 52, s.bones.len() as u32 | 0x8000_0000);
    let pose: Vec<u8> = s.reference_pose.iter().flat_map(qs_bytes).collect();
    w.array(at + 56, &pose, s.reference_pose.len());
    at
}

fn write_spline(w: &mut DataWriter, e: &EncodedSpline) -> u32 {
    let p = &e.params;
    let at = w.object("hkaSplineCompressedAnimation", 176);
    w.set_u32(at + 16, 5);
    w.set_f32(at + 20, p.duration);
    w.set_u32(at + 24, p.transform_tracks as u32);
    w.set_u32(at + 28, p.float_tracks as u32);
    w.set_u32(at + 56, p.num_frames as u32);
    w.set_u32(at + 60, p.num_blocks as u32);
    w.set_u32(at + 64, p.max_frames_per_block as u32);
    w.set_u32(at + 68, p.mask_and_quantization_size as u32);
    w.set_f32(at + 72, p.block_duration);
    w.set_f32(at + 76, 1.0 / p.block_duration);
    w.set_f32(at + 80, p.frame_duration);
    let offs: Vec<u8> = e
        .block_offsets
        .iter()
        .flat_map(|o| o.to_le_bytes())
        .collect();
    w.array(at + 88, &offs, e.block_offsets.len());
    w.array(at + 152, &e.data, e.data.len());
    at
}

/// Builds a whole packfile: a root container naming one
/// `hkaAnimationContainer` with `skeletons`, `animations` and `bindings`
/// (each binding's `animation` indexes `animations`).
pub fn write_container(
    skeletons: &[Skeleton],
    animations: &[EncodedSpline],
    bindings: &[Binding],
) -> Vec<u8> {
    let anims: Vec<EncodedAnimation> = animations
        .iter()
        .cloned()
        .map(EncodedAnimation::Spline)
        .collect();
    write_animations(skeletons, &anims, bindings)
}

/// An animation of any class the writer supports.
#[derive(Debug, Clone, PartialEq)]
pub enum EncodedAnimation {
    Spline(EncodedSpline),
    /// `hkaInterleavedUncompressedAnimation`: `transforms` frame-major.
    Interleaved {
        duration: f32,
        tracks: usize,
        transforms: Vec<QsTransform>,
    },
}

fn write_interleaved(w: &mut DataWriter, duration: f32, tracks: usize, t: &[QsTransform]) -> u32 {
    let at = w.object("hkaInterleavedUncompressedAnimation", 88);
    w.set_u32(at + 16, 1);
    w.set_f32(at + 20, duration);
    w.set_u32(at + 24, tracks as u32);
    let bytes: Vec<u8> = t.iter().flat_map(qs_bytes).collect();
    w.array(at + 56, &bytes, t.len());
    at
}

/// [`write_container`] with animations of any supported class.
pub fn write_animations(
    skeletons: &[Skeleton],
    animations: &[EncodedAnimation],
    bindings: &[Binding],
) -> Vec<u8> {
    let named: Vec<(EncodedAnimation, Vec<AnnotationTrack>)> =
        animations.iter().map(|a| (a.clone(), Vec::new())).collect();
    write_named(skeletons, &named, bindings)
}

/// The `annotationTracks` of the animation at `anim`.
fn write_annotations(w: &mut DataWriter, anim: u32, tracks: &[AnnotationTrack]) {
    if tracks.is_empty() {
        return;
    }
    let at = w.reserve(24 * tracks.len());
    w.local.push((anim + 40, at));
    w.set_u32(anim + 48, tracks.len() as u32);
    w.set_u32(anim + 52, tracks.len() as u32 | 0x8000_0000);
    for (i, t) in tracks.iter().enumerate() {
        let field = at + 24 * i as u32;
        w.string(field, &t.name);
        if t.annotations.is_empty() {
            continue;
        }
        let list = w.reserve(16 * t.annotations.len());
        w.local.push((field + 8, list));
        w.set_u32(field + 16, t.annotations.len() as u32);
        w.set_u32(field + 20, t.annotations.len() as u32 | 0x8000_0000);
        for (j, (time, text)) in t.annotations.iter().enumerate() {
            let a = list + 16 * j as u32;
            w.set_f32(a, *time);
            w.string(a + 8, text);
        }
    }
}

/// [`write_animations`] with each animation's annotation tracks (the
/// track names).
pub fn write_named(
    skeletons: &[Skeleton],
    animations: &[(EncodedAnimation, Vec<AnnotationTrack>)],
    bindings: &[Binding],
) -> Vec<u8> {
    let mut w = DataWriter::default();
    let root = w.object("hkRootLevelContainer", 16);
    let variant = w.reserve(24);
    w.local.push((root, variant));
    w.set_u32(root + 8, 1);
    w.set_u32(root + 12, 1 | 0x8000_0000);
    w.string(variant, "Merged Animation Container");
    w.string(variant + 8, "hkaAnimationContainer");
    let container = w.object("hkaAnimationContainer", 96);
    w.pointer(variant + 16, container);
    let skel: Vec<u32> = skeletons
        .iter()
        .map(|s| write_skeleton(&mut w, s))
        .collect();
    let anims: Vec<u32> = animations
        .iter()
        .map(|(a, names)| {
            let at = match a {
                EncodedAnimation::Spline(e) => write_spline(&mut w, e),
                EncodedAnimation::Interleaved {
                    duration,
                    tracks,
                    transforms,
                } => write_interleaved(&mut w, *duration, *tracks, transforms),
            };
            write_annotations(&mut w, at, names);
            at
        })
        .collect();
    let binds: Vec<u32> = bindings
        .iter()
        .map(|b| {
            let at = w.object("hkaAnimationBinding", 72);
            if let Some(name) = &b.skeleton_name {
                w.string(at + 16, name);
            }
            if let Some(a) = b.animation.and_then(|i| anims.get(i)) {
                w.pointer(at + 24, *a);
            }
            let idx: Vec<u8> = b
                .track_to_bone
                .iter()
                .flat_map(|i| i.to_le_bytes())
                .collect();
            w.array(at + 32, &idx, b.track_to_bone.len());
            w.set(at + 64, &[b.blend_hint as u8]);
            at
        })
        .collect();
    w.pointer_array(container + 16, &skel);
    w.pointer_array(container + 32, &anims);
    w.pointer_array(container + 48, &binds);
    w.array(container + 64, &[], 0);
    w.array(container + 80, &[], 0);
    packfile(&w)
}
