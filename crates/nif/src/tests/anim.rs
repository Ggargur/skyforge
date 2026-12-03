//! Key evaluation maths and the animation / particle / shader block decoders.

use crate::testutil::{NifBuilder, W};
use crate::{
    AnimData, BSSkyShaderProperty, BSWaterShaderProperty, Block, ControllerKind, ExtraData,
    ExtraValue, Interpolator, Key, KeyGroup, KeyTangents, KeyType, Nif, PSysKind, PSysModifier,
    RotationKeys, slerp,
};

fn single(type_name: &str, body: Vec<u8>, strings: &[&str]) -> Nif {
    let mut b = NifBuilder::new();
    for s in strings {
        b.string(s);
    }
    b.block(type_name, body);
    Nif::parse(&b.build()).unwrap()
}

fn group(ty: KeyType, keys: Vec<Key<f32>>) -> KeyGroup<f32> {
    KeyGroup {
        interpolation: ty,
        keys,
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn linear_const_and_clamping() {
    let lin = group(
        KeyType::Linear,
        vec![Key::new(1.0, 10.0), Key::new(3.0, 20.0)],
    );
    assert_eq!(lin.evaluate(0.0), Some(10.0));
    assert_eq!(lin.evaluate(2.0), Some(15.0));
    assert_eq!(lin.evaluate(9.0), Some(20.0));
    let step = group(
        KeyType::Const,
        vec![Key::new(0.0, 1.0), Key::new(1.0, 2.0), Key::new(2.0, 3.0)],
    );
    assert_eq!(step.evaluate(0.99), Some(1.0));
    assert_eq!(step.evaluate(1.0), Some(2.0));
    assert_eq!(group(KeyType::Linear, vec![]).evaluate(1.0), None);
}

#[test]
fn bool_keys_step() {
    let g = KeyGroup {
        interpolation: KeyType::Linear,
        keys: vec![Key::new(0.0, false), Key::new(1.0, true)],
    };
    assert_eq!(g.evaluate(0.5), Some(false));
    assert_eq!(g.evaluate(1.0), Some(true));
}

fn quad(time: f32, value: f32, forward: f32, backward: f32) -> Key<f32> {
    Key {
        time,
        value,
        tangents: KeyTangents::Quadratic { forward, backward },
    }
}

#[test]
fn quadratic_is_hermite() {
    // Zero tangents: smoothstep, 0.5 in the middle.
    let g = group(
        KeyType::Quadratic,
        vec![quad(0.0, 0.0, 0.0, 0.0), quad(1.0, 1.0, 0.0, 0.0)],
    );
    assert!(close(g.evaluate(0.5).unwrap(), 0.5));
    assert!(close(g.evaluate(0.25).unwrap(), 0.15625));
    // Forward tangent 4 on the first key lifts the curve above the chord:
    // 0.5 + 4 * (u^3 - 2u^2 + u) = 1.0 at u = 0.5.
    let g = group(
        KeyType::Quadratic,
        vec![quad(0.0, 0.0, 4.0, 0.0), quad(1.0, 1.0, 0.0, 0.0)],
    );
    assert!(close(g.evaluate(0.5).unwrap(), 1.0));
    // Time is normalised per segment: same curve over [2, 4].
    let g = group(
        KeyType::Quadratic,
        vec![quad(2.0, 0.0, 4.0, 0.0), quad(4.0, 1.0, 0.0, 0.0)],
    );
    assert!(close(g.evaluate(3.0).unwrap(), 1.0));
}

fn tbc(time: f32, value: f32, t: f32, b: f32, c: f32) -> Key<f32> {
    Key {
        time,
        value,
        tangents: KeyTangents::Tbc {
            tension: t,
            bias: b,
            continuity: c,
        },
    }
}

#[test]
fn tbc_catmull_rom_and_tension() {
    // t = b = c = 0 is Catmull-Rom: tangent = (next - prev) / 2.
    let keys = |t: f32| {
        vec![
            tbc(0.0, 0.0, t, 0.0, 0.0),
            tbc(1.0, 1.0, t, 0.0, 0.0),
            tbc(2.0, 4.0, t, 0.0, 0.0),
        ]
    };
    // Segment 1..2: p0 = 1, p1 = 4, out tangent of key 1 = 2, incoming
    // tangent of the last key = 3 (one-sided). At u = 0.5:
    // 2.5 + 2 * 0.125 - 3 * 0.125 = 2.375.
    let g = group(KeyType::Tbc, keys(0.0));
    assert!(close(g.evaluate(1.5).unwrap(), 2.375));
    // Full tension zeroes the tangents: the midpoint is the chord midpoint.
    let g = group(KeyType::Tbc, keys(1.0));
    assert!(close(g.evaluate(1.5).unwrap(), 2.5));
    // Evenly spaced linear data stays linear, ends included.
    let g = group(
        KeyType::Tbc,
        vec![
            tbc(0.0, 0.0, 0.0, 0.0, 0.0),
            tbc(1.0, 1.0, 0.0, 0.0, 0.0),
            tbc(2.0, 2.0, 0.0, 0.0, 0.0),
        ],
    );
    assert!(close(g.evaluate(0.5).unwrap(), 0.5));
    assert!(close(g.evaluate(1.5).unwrap(), 1.5));
}

#[test]
fn tbc_bias_and_continuity_shift_tangents() {
    // Bias 1 on keys 0, 1, 4 makes key 1's outgoing tangent the previous
    // difference only: (1-t)(1+b)(1+c)/2 = 1 and (1-t)(1-b)(1-c)/2 = 0.
    let g = group(
        KeyType::Tbc,
        vec![
            tbc(0.0, 0.0, 0.0, 1.0, 0.0),
            tbc(1.0, 1.0, 0.0, 1.0, 0.0),
            tbc(2.0, 4.0, 0.0, 1.0, 0.0),
        ],
    );
    // Segment 0..1: both tangents are 1 (the segment's own difference), so
    // it stays linear: 0.5 in the middle.
    assert!(close(g.evaluate(0.5).unwrap(), 0.5));
}

#[test]
fn slerp_halfway() {
    let id = [1.0, 0.0, 0.0, 0.0];
    let z90 = [(0.5f32).sqrt(), 0.0, 0.0, (0.5f32).sqrt()];
    let h = slerp(id, z90, 0.5);
    let (s, c) = (
        std::f32::consts::FRAC_PI_8.sin(),
        std::f32::consts::FRAC_PI_8.cos(),
    );
    assert!(close(h[0], c) && close(h[3], s));
    // Opposite hemisphere takes the short way.
    let neg = z90.map(|x| -x);
    let h2 = slerp(id, neg, 0.5);
    assert!(close(h2[0], c) && close(h2[3], s));
}

#[test]
fn xyz_rotation_composes_axes() {
    let half_pi = std::f32::consts::FRAC_PI_2;
    let k = |v: f32| group(KeyType::Linear, vec![Key::new(0.0, v), Key::new(1.0, v)]);
    let r = RotationKeys::Xyz {
        x: k(0.0),
        y: k(0.0),
        z: k(half_pi),
    };
    let q = r.evaluate(0.5).unwrap();
    assert!(close(q[0], (0.5f32).sqrt()) && close(q[3], (0.5f32).sqrt()));
}

// ---- block decoding ----------------------------------------------------------

#[test]
fn float_data_with_quadratic_keys() {
    let mut w = W::new();
    w.u32(2).u32(2); // 2 keys, quadratic
    w.f32s(&[0.0, 1.0, 0.5, 0.25]);
    w.f32s(&[1.0, 3.0, -0.5, -0.25]);
    let nif = single("NiFloatData", w.take(), &[]);
    let Some(Block::AnimData(d)) = nif.block(0) else {
        panic!("not anim data")
    };
    let AnimData::Float(g) = &**d else {
        panic!("not float data")
    };
    assert_eq!(g.interpolation, KeyType::Quadratic);
    assert_eq!(g.keys[1].value, 3.0);
    assert_eq!(
        g.keys[0].tangents,
        KeyTangents::Quadratic {
            forward: 0.5,
            backward: 0.25
        }
    );
}

#[test]
fn transform_data_xyz_and_empty_groups() {
    let mut w = W::new();
    w.u32(1).u32(4); // one rotation key, XYZ type
    for v in [0.5f32, 1.5, 2.5] {
        w.u32(1).u32(1).f32(0.0).f32(v); // one linear key per axis
    }
    w.u32(0); // no translations
    w.u32(1).u32(1).f32(0.0).f32(2.0); // scale
    let nif = single("NiTransformData", w.take(), &[]);
    let Some(Block::AnimData(d)) = nif.block(0) else {
        panic!("not anim data")
    };
    let AnimData::Transform(t) = &**d else {
        panic!("not transform data")
    };
    assert!(matches!(t.rotation, RotationKeys::Xyz { .. }));
    assert!(t.translation.keys.is_empty());
    let s = t.evaluate(0.0);
    assert_eq!(s.scale, Some(2.0));
    assert_eq!(s.translation, None);
}

#[test]
fn bad_key_type_is_reported() {
    let mut w = W::new();
    w.u32(1).u32(9).f32(0.0).f32(1.0);
    let nif = single("NiFloatData", w.take(), &[]);
    assert!(nif.block(0).unwrap().is_unknown());
    assert_eq!(nif.warnings().len(), 1);
}

#[test]
fn interpolator_falls_back_to_static_value() {
    let mut w = W::new();
    w.f32(3.5).i32(-1);
    let nif = single("NiFloatInterpolator", w.take(), &[]);
    let Some(Block::Interpolator(i)) = nif.block(0) else {
        panic!("not an interpolator")
    };
    assert_eq!(i.float_at(None, 1.0), Some(3.5));
    let keys = AnimData::Float(group(
        KeyType::Linear,
        vec![Key::new(0.0, 0.0), Key::new(2.0, 4.0)],
    ));
    assert_eq!(i.float_at(Some(&keys), 1.0), Some(2.0));

    let mut w = W::new();
    w.f32(-f32::MAX).i32(-1);
    let nif = single("NiFloatInterpolator", w.take(), &[]);
    let Some(Block::Interpolator(i)) = nif.block(0) else {
        panic!("not an interpolator")
    };
    assert_eq!(i.float_at(None, 0.0), None, "unset sentinel");
}

#[test]
fn transform_controller_and_manager() {
    let mut w = W::new();
    // NiTimeController: next, flags, frequency, phase, start, stop, target.
    w.i32(-1)
        .u16(0x4c)
        .f32(1.0)
        .f32(0.0)
        .f32(0.0)
        .f32(2.0)
        .i32(3);
    w.i32(7); // interpolator
    let nif = single("NiTransformController", w.take(), &[]);
    let Some(Block::Controller(c)) = nif.block(0) else {
        panic!("not a controller")
    };
    assert_eq!(c.kind, ControllerKind::Transform);
    assert_eq!(c.interpolator, Some(7));
    assert_eq!(c.base.target, Some(3));
    assert_eq!(c.base.stop_time, 2.0);

    let mut w = W::new();
    w.i32(-1)
        .u16(0x4c)
        .f32(1.0)
        .f32(0.0)
        .f32(0.0)
        .f32(0.0)
        .i32(1);
    w.u8(1).refs(&[4, 5]).i32(6);
    let nif = single("NiControllerManager", w.take(), &[]);
    let Some(Block::Controller(c)) = nif.block(0) else {
        panic!("not a controller")
    };
    assert_eq!(
        c.kind,
        ControllerKind::Manager {
            cumulative: true,
            sequences: vec![Some(4), Some(5)],
            object_palette: Some(6)
        }
    );
}

#[test]
fn controller_sequence_names_come_from_the_string_table() {
    let mut b = NifBuilder::new();
    let name = b.string("Open");
    let node = b.string("Door");
    let ctype = b.string("NiTransformController");
    let mut w = W::new();
    w.i32(name).u32(1).u32(1);
    w.i32(5)
        .i32(6)
        .u8(0)
        .i32(node)
        .i32(-1)
        .i32(ctype)
        .i32(-1)
        .i32(-1);
    w.f32(1.0)
        .i32(9)
        .u32(2)
        .f32(1.0)
        .f32(0.0)
        .f32(0.6)
        .i32(2)
        .i32(-1);
    w.u16(0);
    b.block("NiControllerSequence", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let Some(Block::Sequence(s)) = nif.block(0) else {
        panic!("not a sequence")
    };
    assert_eq!(s.name.as_deref(), Some("Open"));
    assert_eq!(s.blocks.len(), 1);
    assert_eq!(s.blocks[0].node_name.as_deref(), Some("Door"));
    assert_eq!(
        s.blocks[0].controller_type.as_deref(),
        Some("NiTransformController")
    );
    assert_eq!(s.blocks[0].interpolator, Some(5));
    assert_eq!(s.cycle_type, 2);
    assert_eq!(s.stop_time, 0.6);
    assert_eq!(s.text_keys, Some(9));
}

#[test]
fn text_keys_extra_data() {
    let mut b = NifBuilder::new();
    let n = b.string("");
    let hit = b.string("hit");
    let mut w = W::new();
    w.i32(n).u32(1).f32(0.5).i32(hit);
    b.block("NiTextKeyExtraData", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let e = nif.get::<ExtraData>(0).unwrap();
    assert_eq!(
        e.value,
        ExtraValue::TextKeys(vec![(0.5, Some("hit".to_owned()))])
    );
}

#[test]
fn blend_interpolator_needs_manager_flag() {
    let mut w = W::new();
    w.u8(1).u8(2).f32(0.0).f32(-f32::MAX);
    let nif = single("NiBlendFloatInterpolator", w.take(), &[]);
    assert!(matches!(
        nif.block(0),
        Some(Block::Interpolator(i)) if matches!(**i, Interpolator::Blend(_))
    ));
    let mut w = W::new();
    w.u8(0).u8(2).f32(0.0).f32(0.0);
    let nif = single("NiBlendFloatInterpolator", w.take(), &[]);
    assert!(nif.block(0).unwrap().is_unknown());
}

#[test]
fn sky_and_water_shaders() {
    let mut w = W::new();
    w.object_net(-1, &[])
        .u32(1)
        .u32(2)
        .f32s(&[0.0, 0.0, 1.0, 1.0]);
    w.sized_string("textures/sky/stars.dds").u32(6);
    let nif = single("BSSkyShaderProperty", w.take(), &[]);
    let s = nif.get::<BSSkyShaderProperty>(0).unwrap();
    assert_eq!(s.source_texture, "textures/sky/stars.dds");
    assert_eq!(s.sky_object_type, 6);
    assert_eq!(s.shader_flags2, 2);

    let mut w = W::new();
    w.object_net(-1, &[])
        .u32(1)
        .u32(2)
        .f32s(&[0.0, 0.0, 1.0, 1.0]);
    w.u8(0xc4).u8(3).u16(0);
    let nif = single("BSWaterShaderProperty", w.take(), &[]);
    let s = nif.get::<BSWaterShaderProperty>(0).unwrap();
    assert_eq!((s.water_flags, s.water_direction), (0xc4, 3));
}

#[test]
fn particle_modifiers() {
    // NiPSysModifier prefix: name, order, target, active.
    let prefix = |w: &mut W| {
        w.i32(0).u32(7).i32(2).u8(1);
    };
    let mut w = W::new();
    prefix(&mut w);
    w.u32(3).f32s(&[1.0, 0.5, 0.25]);
    let nif = single("BSPSysScaleModifier", w.take(), &["Scale"]);
    let m = nif.get::<PSysModifier>(0).unwrap();
    assert_eq!(m.name.as_deref(), Some("Scale"));
    assert_eq!((m.order, m.target, m.active), (7, Some(2), true));
    assert_eq!(
        m.kind,
        PSysKind::Scale {
            scales: vec![1.0, 0.5, 0.25]
        }
    );

    let mut w = W::new();
    prefix(&mut w);
    w.f32s(&[10.0, 1.0, 0.0, 0.1, 0.0, 0.2]); // speed .. planar variation
    w.f32s(&[1.0, 0.5, 0.25, 1.0]); // colour
    w.f32s(&[2.0, 0.5, 3.0, 0.0]); // radius, var, life span, var
    w.i32(-1).f32s(&[4.0, 5.0, 6.0]);
    let nif = single("NiPSysBoxEmitter", w.take(), &["Emitter"]);
    let m = nif.get::<PSysModifier>(0).unwrap();
    let PSysKind::Emitter { emitter, shape, .. } = &m.kind else {
        panic!("not an emitter")
    };
    assert_eq!(emitter.speed, 10.0);
    assert_eq!(emitter.life_span, 3.0);
    assert_eq!(
        *shape,
        crate::EmitterShape::Box {
            width: 4.0,
            height: 5.0,
            depth: 6.0
        }
    );
}

// ---- spacing, squad, hostile input ------------------------------------------

#[test]
fn tbc_tangents_scale_with_uneven_spacing() {
    // Keys at 0, 1, 3 with values 0, 1, 4 and t = b = c = 0. Key 1: d_prev = 1,
    // d_next = 3, so the unscaled outgoing tangent is 2; the spacing
    // correction 2*dn/(dp+dn) = 2*2/3 makes it 8/3. The last key has no
    // next neighbour: incoming tangent 3, unscaled.
    let g = group(
        KeyType::Tbc,
        vec![
            tbc(0.0, 0.0, 0.0, 0.0, 0.0),
            tbc(1.0, 1.0, 0.0, 0.0, 0.0),
            tbc(3.0, 4.0, 0.0, 0.0, 0.0),
        ],
    );
    // u = 0.5: 2.5 + (8/3) * 0.125 - 3 * 0.125 = 2.458333
    assert!(close(g.evaluate(2.0).unwrap(), 2.458_333_4));
    // Even spacing is untouched (factor 1).
    let even = group(
        KeyType::Tbc,
        vec![
            tbc(0.0, 0.0, 0.0, 0.0, 0.0),
            tbc(1.0, 1.0, 0.0, 0.0, 0.0),
            tbc(2.0, 4.0, 0.0, 0.0, 0.0),
        ],
    );
    assert!(close(even.evaluate(1.5).unwrap(), 2.375));
}

fn qz(angle: f32) -> [f32; 4] {
    [(angle / 2.0).cos(), 0.0, 0.0, (angle / 2.0).sin()]
}

#[test]
fn squad_matches_endpoints_and_smooths() {
    let keys = |ty| RotationKeys::Quaternion {
        interpolation: ty,
        keys: vec![
            Key::new(0.0, qz(0.0)),
            Key::new(1.0, qz(1.0)),
            Key::new(2.0, qz(1.5)),
            Key::new(3.0, qz(3.0)),
        ],
    };
    let sq = keys(KeyType::Quadratic);
    let lin = keys(KeyType::Linear);
    for (t, angle) in [(1.0, 1.0), (2.0, 1.5)] {
        let q = sq.evaluate(t).unwrap();
        assert!(close(q[0], qz(angle)[0]) && close(q[3], qz(angle)[3]));
    }
    // Rotation about a single axis: the squad angle at t = 1.5 differs from
    // slerp's (0.5 * (1.0 + 1.5) = 1.25) because the neighbours bend the
    // curve, and the result stays a unit quaternion about z.
    let q = sq.evaluate(1.5).unwrap();
    let angle = 2.0 * q[3].atan2(q[0]);
    assert!((angle - 1.25).abs() > 1e-3, "squad should not equal slerp");
    assert!(angle > 1.0 && angle < 1.5);
    assert!(close(q.iter().map(|x| x * x).sum::<f32>(), 1.0));
    let l = lin.evaluate(1.5).unwrap();
    assert!(close(2.0 * l[3].atan2(l[0]), 1.25));
    // TBC quaternion keys also use squad.
    let t = keys(KeyType::Tbc).evaluate(1.5).unwrap();
    assert!(close(t[3], q[3]));
}

#[test]
fn slerp_negative_dot_takes_the_short_arc() {
    let a = qz(0.2);
    let b = qz(0.6).map(|x| -x); // same rotation as qz(0.6), opposite sign
    let h = slerp(a, b, 0.5);
    let angle = 2.0 * h[3].atan2(h[0]);
    assert!(close(angle, 0.4), "got {angle}");
    // A single-key group clamps to that key at any time.
    let one = group(KeyType::Linear, vec![Key::new(5.0, 7.0)]);
    assert_eq!(one.evaluate(-3.0), Some(7.0));
    assert_eq!(one.evaluate(99.0), Some(7.0));
}

#[test]
fn unsorted_and_nan_keys_do_not_panic() {
    let g = group(
        KeyType::Tbc,
        vec![
            tbc(2.0, 0.0, 0.0, 0.0, 0.0),
            tbc(1.0, f32::NAN, 0.0, 0.0, 0.0),
            tbc(f32::NAN, 1.0, 0.0, 0.0, 0.0),
            tbc(0.0, 1.0, 0.0, 0.0, 0.0),
        ],
    );
    for t in [-1.0, 0.0, 0.5, 1.5, 2.0, 9.0, f32::NAN] {
        let _ = g.evaluate(t);
    }
    let r = RotationKeys::Quaternion {
        interpolation: KeyType::Quadratic,
        keys: vec![
            Key::new(1.0, [f32::NAN; 4]),
            Key::new(1.0, [0.0; 4]),
            Key::new(0.0, [1.0, 0.0, 0.0, 0.0]),
        ],
    };
    for t in [-1.0, 0.5, 1.0, 2.0] {
        let _ = r.evaluate(t);
    }
}

/// One valid fixture body per new block family.
fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let mut v = Vec::new();
    let tc = |w: &mut W| {
        w.i32(-1)
            .u16(0x4c)
            .f32(1.0)
            .f32(0.0)
            .f32(0.0)
            .f32(2.0)
            .i32(3);
    };
    let mut w = W::new();
    w.u32(2)
        .u32(2)
        .f32s(&[0.0, 1.0, 0.5, 0.25, 1.0, 3.0, -0.5, -0.25]);
    v.push(("NiFloatData", w.take()));
    let mut w = W::new();
    w.u32(2).u32(3);
    w.f32s(&[0.0, 1.0, 0.0, 0.0, 0.0, 0.1, 0.2, 0.3]);
    w.f32s(&[1.0, 1.0, 0.0, 0.0, 0.0, 0.1, 0.2, 0.3]);
    w.u32(1).u32(1).f32s(&[0.0, 1.0, 2.0, 3.0]);
    w.u32(0);
    v.push(("NiTransformData", w.take()));
    let mut w = W::new();
    tc(&mut w);
    w.i32(7);
    v.push(("NiTransformController", w.take()));
    let mut w = W::new();
    tc(&mut w);
    w.u8(1).refs(&[4, 5]).i32(6);
    v.push(("NiControllerManager", w.take()));
    let mut w = W::new();
    w.i32(0).u32(1).u32(1);
    w.i32(5).i32(6).u8(0).i32(0).i32(-1).i32(0).i32(-1).i32(-1);
    w.f32(1.0)
        .i32(9)
        .u32(2)
        .f32(1.0)
        .f32(0.0)
        .f32(0.6)
        .i32(2)
        .i32(-1);
    w.u16(1).i32(4);
    v.push(("NiControllerSequence", w.take()));
    let mut w = W::new();
    w.u8(1).u8(2).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
    v.push(("NiBlendPoint3Interpolator", w.take()));
    let mut w = W::new();
    w.object_net(-1, &[])
        .u32(1)
        .u32(2)
        .f32s(&[0.0, 0.0, 1.0, 1.0]);
    w.sized_string("a.dds").u32(6);
    v.push(("BSSkyShaderProperty", w.take()));
    let mut w = W::new();
    w.i32(0).u32(7).i32(2).u8(1);
    w.u32(3).f32s(&[1.0, 0.5, 0.25]);
    v.push(("BSPSysScaleModifier", w.take()));
    let mut w = W::new();
    w.f32s(&[0.0; 15]);
    v.push(("BSMultiBoundOBB", w.take()));
    let mut w = W::new();
    w.i32(0).u32(2).f32(0.5).i32(0).f32(1.0).i32(0);
    v.push(("NiTextKeyExtraData", w.take()));
    let mut w = W::new();
    w.av_object(0, &[], [0.0; 3], 1.0);
    w.u16(0).f32s(&[-1.0, 1.0, 1.0, -1.0, 1.0, 100.0]).u8(0);
    w.f32s(&[0.0, 1.0, 1.0, 0.0, 1.0]).i32(-1).u32(0).u32(0);
    v.push(("NiCamera", w.take()));
    v
}

#[test]
fn fixtures_parse_cleanly() {
    for (t, body) in fixtures() {
        let nif = single(t, body, &["a", "b"]);
        assert!(nif.warnings().is_empty(), "{t}: {:?}", nif.warnings());
    }
}

#[test]
fn every_truncation_is_rejected_without_panic() {
    for (t, body) in fixtures() {
        for cut in 0..body.len() {
            let nif = single(t, body[..cut].to_vec(), &["a", "b"]);
            assert!(
                nif.block(0).is_some_and(Block::is_unknown),
                "{t} truncated to {cut} bytes decoded"
            );
        }
    }
}

#[test]
fn random_corruption_never_panics() {
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for (t, body) in fixtures() {
        for _ in 0..300 {
            let mut d = body.clone();
            for _ in 0..3 {
                let i = (next() % d.len() as u64) as usize;
                d[i] = next() as u8;
            }
            let nif = single(t, d, &["a", "b"]);
            if let Some(Block::AnimData(a)) = nif.block(0) {
                match &**a {
                    AnimData::Float(g) => {
                        let _ = g.evaluate(0.5);
                    }
                    AnimData::Transform(x) => {
                        let _ = x.evaluate(0.5);
                    }
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn huge_counts_with_few_bytes_fail_cleanly() {
    let mut w = W::new();
    w.u32(u32::MAX).u32(1).f32(0.0);
    let nif = single("NiFloatData", w.take(), &[]);
    assert!(nif.block(0).unwrap().is_unknown());

    let mut w = W::new();
    w.i32(0).u32(u32::MAX).f32(0.0).i32(0);
    let nif = single("NiTextKeyExtraData", w.take(), &["a"]);
    assert!(nif.block(0).unwrap().is_unknown());

    let mut w = W::new();
    w.i32(0).u32(7).i32(2).u8(1).u32(u32::MAX).f32(1.0);
    let nif = single("BSPSysScaleModifier", w.take(), &["a"]);
    assert!(nif.block(0).unwrap().is_unknown());
}
