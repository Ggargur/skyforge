//! Nodes, extra data, properties and opaque blocks.

use crate::testutil::{NifBuilder, W};
use crate::{
    BSEffectShaderProperty, BSLightingShaderProperty, BSShaderTextureSet, Block, ExtraData,
    ExtraValue, NiAlphaProperty, NiNode, Nif, NifError, NodeKind, ShaderTypeData,
};

fn single(type_name: &str, body: Vec<u8>, strings: &[&str]) -> Nif {
    let mut b = NifBuilder::new();
    for s in strings {
        b.string(s);
    }
    b.block(type_name, body);
    Nif::parse(&b.build()).unwrap()
}

#[test]
fn ni_node_fields() {
    let mut w = W::new();
    w.av_object(0, &[5], [1.0, 2.0, 3.0], 2.0)
        .refs(&[1, -1, 2])
        .refs(&[]);
    let nif = single("NiNode", w.take(), &["Root"]);
    let n = nif.get::<NiNode>(0).unwrap();
    assert_eq!(n.kind, NodeKind::NiNode);
    assert_eq!(n.name(), Some("Root"));
    assert_eq!(n.av.net.extra_data, vec![Some(5)]);
    assert_eq!(n.av.net.controller, None);
    assert_eq!(n.av.flags, 14);
    assert_eq!(n.av.transform.translation, [1.0, 2.0, 3.0]);
    assert_eq!(n.av.transform.scale, 2.0);
    assert_eq!(n.av.collision, None);
    assert_eq!(n.children, vec![Some(1), None, Some(2)]);
    assert!(n.effects.is_empty());
}

#[test]
fn node_subclasses() {
    let mut w = W::new();
    w.node(0, &[]);
    let nif = single("BSFadeNode", w.take(), &["a"]);
    assert_eq!(nif.get::<NiNode>(0).unwrap().kind, NodeKind::BSFadeNode);

    let mut w = W::new();
    w.node(0, &[]);
    let nif = single("BSLeafAnimNode", w.take(), &["a"]);
    assert_eq!(nif.get::<NiNode>(0).unwrap().kind, NodeKind::BSLeafAnimNode);

    let mut w = W::new();
    w.node(0, &[]).i32(3).u32(1);
    let nif = single("BSMultiBoundNode", w.take(), &["a"]);
    assert_eq!(
        nif.get::<NiNode>(0).unwrap().kind,
        NodeKind::BSMultiBoundNode {
            multi_bound: Some(3),
            culling_mode: 1
        }
    );

    let mut w = W::new();
    w.node(0, &[]).u16(3);
    let nif = single("NiBillboardNode", w.take(), &["a"]);
    assert_eq!(
        nif.get::<NiNode>(0).unwrap().kind,
        NodeKind::NiBillboardNode { mode: 3 }
    );

    let mut w = W::new();
    w.node(0, &[]).u8(0).u8(2).u8(1);
    let nif = single("BSDamageStage", w.take(), &["a"]);
    assert_eq!(
        nif.get::<NiNode>(0).unwrap().kind,
        NodeKind::BSRangeNode {
            subclass: "BSDamageStage",
            min: 0,
            max: 2,
            current: 1
        }
    );
}

#[test]
fn block_with_trailing_bytes_degrades_to_unknown() {
    let mut w = W::new();
    w.node(-1, &[]).u8(0xAA);
    let raw = w.take();
    let mut b = NifBuilder::new();
    b.block("NiNode", raw.clone());
    let nif = Nif::parse(&b.build()).unwrap();
    assert_eq!(
        nif.block(0),
        Some(&Block::Unknown {
            type_name: "NiNode".into(),
            bytes: raw
        })
    );
    let w = &nif.warnings()[0];
    assert_eq!(w.block, 0);
    assert!(matches!(
        w.error,
        NifError::BlockSizeMismatch {
            block: 0,
            declared: 81,
            parsed: 80,
            ..
        }
    ));
}

#[test]
fn bad_block_does_not_lose_its_neighbours() {
    let mut b = NifBuilder::new();
    let name = b.string("Root");
    let mut w = W::new();
    w.node(name, &[1, 2]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.node(42, &[]); // bad string index
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.i32(-1).u32(7);
    b.block("BSXFlags", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert_eq!(nif.get::<NiNode>(0).unwrap().name(), Some("Root"));
    assert!(nif.block(1).unwrap().is_unknown());
    assert_eq!(
        nif.get::<ExtraData>(2).unwrap().value,
        ExtraValue::BSXFlags(7)
    );
    assert_eq!(nif.warnings().len(), 1);
    let w = &nif.warnings()[0];
    assert_eq!((w.block, w.type_name.as_str()), (1, "NiNode"));
    assert!(
        matches!(&w.error, NifError::InBlock { source, .. } if matches!(**source, NifError::BadStringIndex(42))),
        "{:?}",
        w.error
    );
}

#[test]
fn clean_files_have_no_warnings() {
    let mut w = W::new();
    w.node(-1, &[]);
    let nif = single("NiNode", w.take(), &[]);
    assert!(nif.warnings().is_empty());
}

fn extra(type_name: &str, payload: impl FnOnce(&mut W)) -> ExtraData {
    let mut w = W::new();
    w.i32(0);
    payload(&mut w);
    let nif = single(type_name, w.take(), &["Key", "Value"]);
    nif.get::<ExtraData>(0).unwrap().clone()
}

#[test]
fn extra_data_family() {
    let e = extra("NiStringExtraData", |w| {
        w.i32(1);
    });
    assert_eq!(e.name.as_deref(), Some("Key"));
    assert_eq!(e.value, ExtraValue::String(Some("Value".into())));

    let e = extra("NiIntegerExtraData", |w| {
        w.u32(7);
    });
    assert_eq!(e.value, ExtraValue::Integer(7));

    let e = extra("BSXFlags", |w| {
        w.u32(0xC2);
    });
    assert_eq!(e.value, ExtraValue::BSXFlags(0xC2));

    let e = extra("NiBooleanExtraData", |w| {
        w.u8(1);
    });
    assert_eq!(e.value, ExtraValue::Boolean(true));

    let e = extra("BSBehaviorGraphExtraData", |w| {
        w.i32(1).u8(1);
    });
    assert_eq!(
        e.value,
        ExtraValue::BehaviorGraph {
            file: Some("Value".into()),
            controls_base_skeleton: true
        }
    );

    let e = extra("NiFloatExtraData", |w| {
        w.f32(0.5);
    });
    assert_eq!(e.value, ExtraValue::Float(0.5));

    let e = extra("NiStringsExtraData", |w| {
        w.u32(2).sized_string("a").sized_string("bc");
    });
    assert_eq!(e.value, ExtraValue::Strings(vec!["a".into(), "bc".into()]));

    let e = extra("BSInvMarker", |w| {
        w.u16(1).u16(2).u16(3).f32(0.9);
    });
    assert_eq!(
        e.value,
        ExtraValue::InvMarker {
            rotation: [1, 2, 3],
            zoom: 0.9
        }
    );
}

/// Common prefix of a `BSLightingShaderProperty` with the given shader type.
fn lighting(shader_type: u32, tail: &[f32]) -> BSLightingShaderProperty {
    let mut w = W::new();
    w.u32(shader_type).object_net(0, &[]);
    w.u32(0x8000_0001).u32(0x20); // flags
    w.f32s(&[0.0, 0.0, 1.0, 1.0]); // uv offset, scale
    w.i32(1); // texture set
    w.f32s(&[0.1, 0.2, 0.3, 1.5]); // emissive colour, multiple
    w.u32(3); // clamp mode
    w.f32s(&[1.0, 0.0, 80.0, 1.0, 1.0, 1.0, 2.0, 0.3, 2.0]);
    w.f32s(tail);
    let nif = single("BSLightingShaderProperty", w.take(), &["mat"]);
    nif.get::<BSLightingShaderProperty>(0).unwrap().clone()
}

#[test]
fn lighting_shader_common_fields() {
    let s = lighting(0, &[]);
    assert_eq!(s.shader_type, 0);
    assert_eq!(s.net.name.as_deref(), Some("mat"));
    assert_eq!(s.shader_flags1, 0x8000_0001);
    assert_eq!(s.shader_flags2, 0x20);
    assert_eq!(s.uv_scale, [1.0, 1.0]);
    assert_eq!(s.texture_set, Some(1));
    assert_eq!(s.emissive_color, [0.1, 0.2, 0.3]);
    assert_eq!(s.emissive_multiple, 1.5);
    assert_eq!(s.texture_clamp_mode, 3);
    assert_eq!(s.alpha, 1.0);
    assert_eq!(s.glossiness, 80.0);
    assert_eq!(s.specular_color, [1.0, 1.0, 1.0]);
    assert_eq!(s.specular_strength, 2.0);
    assert_eq!(s.lighting_effect1, 0.3);
    assert_eq!(s.lighting_effect2, 2.0);
    assert_eq!(s.type_data, ShaderTypeData::None);
}

#[test]
fn lighting_shader_type_specific_fields() {
    assert_eq!(
        lighting(1, &[0.7]).type_data,
        ShaderTypeData::EnvironmentMap { scale: 0.7 }
    );
    assert_eq!(
        lighting(5, &[1.0, 0.5, 0.25]).type_data,
        ShaderTypeData::SkinTint {
            color: [1.0, 0.5, 0.25]
        }
    );
    assert_eq!(
        lighting(6, &[0.1, 0.2, 0.3]).type_data,
        ShaderTypeData::HairTint {
            color: [0.1, 0.2, 0.3]
        }
    );
    assert_eq!(
        lighting(7, &[4.0, 0.05]).type_data,
        ShaderTypeData::ParallaxOcclusion {
            max_passes: 4.0,
            scale: 0.05
        }
    );
    assert_eq!(
        lighting(11, &[1.0, 2.0, 3.0, 4.0, 5.0]).type_data,
        ShaderTypeData::MultiLayerParallax {
            inner_layer_thickness: 1.0,
            refraction_scale: 2.0,
            inner_layer_texture_scale: [3.0, 4.0],
            envmap_strength: 5.0
        }
    );
    assert_eq!(
        lighting(14, &[1.0, 2.0, 3.0, 4.0]).type_data,
        ShaderTypeData::SparkleSnow {
            parameters: [1.0, 2.0, 3.0, 4.0]
        }
    );
    assert_eq!(
        lighting(16, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]).type_data,
        ShaderTypeData::EyeEnvmap {
            cubemap_scale: 1.0,
            left_reflection_center: [2.0, 3.0, 4.0],
            right_reflection_center: [5.0, 6.0, 7.0]
        }
    );
}

#[test]
fn effect_shader() {
    let mut w = W::new();
    w.object_net(-1, &[]).u32(1).u32(2);
    w.f32s(&[0.0, 0.0, 1.0, 1.0]);
    w.sized_string("textures\\fx\\glow.dds");
    w.u8(3).u8(255).u8(0).u8(0);
    w.f32s(&[1.0, 0.0, 1.0, 0.0]);
    w.f32s(&[1.0, 0.5, 0.25, 1.0, 2.0, 100.0]);
    w.sized_string("textures\\fx\\grey.dds");
    let nif = single("BSEffectShaderProperty", w.take(), &[]);
    let e = nif.get::<BSEffectShaderProperty>(0).unwrap();
    assert_eq!(e.source_texture, "textures\\fx\\glow.dds");
    assert_eq!(e.texture_clamp_mode, 3);
    assert_eq!(e.lighting_influence, 255);
    assert_eq!(e.emissive_color, [1.0, 0.5, 0.25, 1.0]);
    assert_eq!(e.emissive_multiple, 2.0);
    assert_eq!(e.soft_falloff_depth, 100.0);
    assert_eq!(e.greyscale_texture, "textures\\fx\\grey.dds");
}

#[test]
fn texture_set_and_alpha() {
    let mut w = W::new();
    w.u32(3)
        .sized_string("d.dds")
        .sized_string("n.dds")
        .sized_string("");
    let nif = single("BSShaderTextureSet", w.take(), &[]);
    assert_eq!(
        nif.get::<BSShaderTextureSet>(0).unwrap().textures,
        vec!["d.dds", "n.dds", ""]
    );

    let mut w = W::new();
    w.object_net(-1, &[]).u16(0x12ED).u8(128);
    let nif = single("NiAlphaProperty", w.take(), &[]);
    let a = nif.get::<NiAlphaProperty>(0).unwrap();
    assert_eq!(a.threshold, 128);
    assert!(a.blend());
    assert!(a.test());
}

#[test]
fn undecoded_collision_and_havok_blocks_are_opaque() {
    let mut b = NifBuilder::new();
    b.block("bhkPlaneShape", vec![9; 20]);
    b.block("bhkBallAndSocketConstraint", vec![9; 48]);
    b.block("NiCollisionObject", vec![0xff; 4]);
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(
        matches!(nif.block(0), Some(Block::Havok { type_name, bytes }) if type_name == "bhkPlaneShape" && bytes.len() == 20)
    );
    assert!(
        matches!(nif.block(1), Some(Block::Havok { type_name, .. }) if type_name == "bhkBallAndSocketConstraint")
    );
    assert!(matches!(nif.block(2), Some(Block::Collision { .. })));
}
