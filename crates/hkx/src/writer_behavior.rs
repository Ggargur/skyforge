//! Behavior, character and project packfiles for tests (the `writer`
//! feature): the layout [`crate::behavior`] reads.

use crate::behavior::{
    BehaviorGraph, CharacterData, ClipMode, EventMode, Modifier, ModifierKind, NodeId, NodeKind,
    ProjectData, Transition, VariableBinding, VariableType,
};
use crate::writer::{DataWriter, packfile};

/// A root container whose one variant points at a new object of `class`
/// and `size` bytes; returns the object.
fn rooted(w: &mut DataWriter, class: &str, size: usize) -> u32 {
    let root = w.object("hkRootLevelContainer", 16);
    let variant = w.reserve(24);
    w.local.push((root, variant));
    w.set_u32(root + 8, 1);
    w.set_u32(root + 12, 1 | 0x8000_0000);
    w.string(variant, class);
    w.string(variant + 8, class);
    let at = w.object(class, size);
    w.pointer(variant + 16, at);
    at
}

/// An array of string pointers at `field`.
fn string_array(w: &mut DataWriter, field: u32, items: &[String]) {
    if items.is_empty() {
        w.array(field, &[], 0);
        return;
    }
    let at = w.reserve(8 * items.len());
    for (i, s) in items.iter().enumerate() {
        w.string(at + 8 * i as u32, s);
    }
    w.local.push((field, at));
    w.set_u32(field + 8, items.len() as u32);
    w.set_u32(field + 12, items.len() as u32 | 0x8000_0000);
}

/// A project file naming `p`'s characters.
pub fn write_project(p: &ProjectData) -> Vec<u8> {
    let mut w = DataWriter::default();
    let at = rooted(&mut w, "hkbProjectData", 48);
    let strings = w.object("hkbProjectStringData", 112);
    w.pointer(at + 32, strings);
    string_array(&mut w, strings + 48, &p.characters);
    packfile(&w)
}

/// A character file holding `c`.
pub fn write_character(c: &CharacterData) -> Vec<u8> {
    let mut w = DataWriter::default();
    let at = rooted(&mut w, "hkbCharacterData", 176);
    w.set_f32(at + 168, c.scale);
    let strings = w.object("hkbCharacterStringData", 192);
    w.pointer(at + 152, strings);
    string_array(&mut w, strings + 48, &c.animations);
    w.string(strings + 160, &c.name);
    w.string(strings + 168, &c.rig);
    w.string(strings + 184, &c.behavior);
    let n = c.bone_weights.len();
    let names: Vec<String> = c.bone_weights.iter().map(|(n, _)| n.clone()).collect();
    string_array(&mut w, strings + 80, &names);
    let infos: Vec<u8> = (0..n).flat_map(|_| [0, 0, 0, 0, 5, 0]).collect();
    w.array(at + 96, &infos, n);
    let values = w.object("hkbVariableValueSet", 64);
    w.pointer(at + 128, values);
    let words: Vec<u8> = (0..n as u32).flat_map(u32::to_le_bytes).collect();
    w.array(values + 16, &words, n);
    let lists: Vec<u32> = (c.bone_weights.iter())
        .map(|(_, weights)| write_bone_weights(&mut w, weights))
        .collect();
    w.pointer_array(values + 48, &lists);
    packfile(&w)
}

fn write_bone_weights(w: &mut DataWriter, weights: &[f32]) -> u32 {
    let at = w.object("hkbBoneWeightArray", 64);
    let bytes: Vec<u8> = weights.iter().flat_map(|v| v.to_le_bytes()).collect();
    w.array(at + 48, &bytes, weights.len());
    at
}

fn write_bindings(w: &mut DataWriter, at: u32, b: &[VariableBinding]) {
    if b.is_empty() {
        return;
    }
    let set = w.object("hkbVariableBindingSet", 48);
    w.pointer(at + 16, set);
    let start = w.reserve(40 * b.len());
    for (i, v) in b.iter().enumerate() {
        let e = start + 40 * i as u32;
        w.string(e, &v.member);
        w.set_u32(e + 28, v.variable as u32);
        w.set(e + 32, &[v.bit as u8, u8::from(v.property)]);
    }
    w.local.push((set + 16, start));
    w.set_u32(set + 24, b.len() as u32);
    w.set_u32(set + 28, b.len() as u32 | 0x8000_0000);
    w.set_u32(set + 32, u32::MAX);
}

fn write_transitions(w: &mut DataWriter, field: u32, ts: &[Transition]) {
    if ts.is_empty() {
        return;
    }
    let arr = w.object("hkbStateMachineTransitionInfoArray", 32);
    w.pointer(field, arr);
    let start = w.reserve(72 * ts.len());
    for (i, t) in ts.iter().enumerate() {
        let e = start + 72 * i as u32;
        w.set_u32(e + 48, t.event as u32);
        w.set_u32(e + 52, t.to_state as u32);
        w.set_u32(e + 60, t.to_nested_state as u32);
        w.set(e + 64, &t.priority.to_le_bytes());
        w.set(e + 66, &t.flags.to_le_bytes());
        if let Some(d) = t.blend {
            let fx = w.object("hkbBlendingTransitionEffect", 96);
            w.set(fx + 72, &[t.self_transition]);
            w.set_f32(fx + 80, d);
            w.pointer(e + 32, fx);
        }
        if let Some(c) = &t.condition {
            let cond = w.object("hkbExpressionCondition", 32);
            w.string(cond + 16, c);
            w.pointer(e + 40, cond);
        }
    }
    w.local.push((arr + 16, start));
    w.set_u32(arr + 24, ts.len() as u32);
    w.set_u32(arr + 28, ts.len() as u32 | 0x8000_0000);
}

fn write_modifier(
    w: &mut DataWriter,
    at: u32,
    m: &Modifier,
    node: &dyn Fn(Option<NodeId>) -> Option<u32>,
) {
    w.set(at + 72, &[u8::from(m.enable)]);
    match &m.kind {
        ModifierKind::List { modifiers } => {
            let targets: Vec<u32> = modifiers.iter().filter_map(|g| node(*g)).collect();
            w.pointer_array(at + 80, &targets);
        }
        ModifierKind::Expressions { expressions } => {
            let set = w.object("hkbExpressionDataArray", 32);
            w.pointer(at + 80, set);
            let start = w.reserve(24 * expressions.len());
            for (i, (text, mode)) in expressions.iter().enumerate() {
                let e = start + 24 * i as u32;
                w.string(e, text);
                w.set_u32(e + 8, u32::MAX);
                w.set_u32(e + 12, u32::MAX);
                let raw = match mode {
                    EventMode::Once => 0,
                    EventMode::OnTrue => 1,
                    EventMode::OnFalseToTrue => 2,
                    EventMode::EveryFrameOnceTrue => 3,
                };
                w.set(e + 16, &[raw]);
            }
            w.local.push((set + 16, start));
            w.set_u32(set + 24, expressions.len() as u32);
            w.set_u32(set + 28, expressions.len() as u32 | 0x8000_0000);
        }
        ModifierKind::EventDriven {
            modifier,
            activate,
            deactivate,
            active_by_default,
        } => {
            if let Some(target) = node(*modifier) {
                w.pointer(at + 80, target);
            }
            w.set_u32(at + 88, *activate as u32);
            w.set_u32(at + 92, *deactivate as u32);
            w.set(at + 96, &[u8::from(*active_by_default)]);
        }
        ModifierKind::Damping { kp, ki, kd, scalar } => {
            w.set_f32(at + 80, *kp);
            w.set_f32(at + 84, *ki);
            w.set_f32(at + 88, *kd);
            w.set(at + 92, &[u8::from(*scalar)]);
        }
        ModifierKind::IsActive { invert } => {
            for (i, v) in invert.iter().enumerate() {
                w.set(at + 81 + 2 * i as u32, &[u8::from(*v)]);
            }
        }
        ModifierKind::OnDeactivate { event } => {
            w.set_u32(at + 80, *event as u32);
        }
        ModifierKind::Interp {
            source,
            target,
            gain,
        } => {
            w.set_f32(at + 80, *source);
            w.set_f32(at + 84, *target);
            w.set_f32(at + 92, *gain);
        }
    }
}

fn write_payload(w: &mut DataWriter, field: u32, text: &str) {
    let p = w.object("hkbStringEventPayload", 32);
    w.string(p + 16, text);
    w.pointer(field, p);
}

fn write_events(w: &mut DataWriter, field: u32, ids: &[i32], payloads: &[(i32, String)]) {
    if ids.is_empty() {
        return;
    }
    let arr = w.object("hkbStateMachineEventPropertyArray", 32);
    w.pointer(field, arr);
    let bytes: Vec<u8> = ids
        .iter()
        .flat_map(|&id| {
            let mut e = [0u8; 16];
            e[..4].copy_from_slice(&id.to_le_bytes());
            e
        })
        .collect();
    let start = w.reserve(bytes.len());
    w.set(start, &bytes);
    w.local.push((arr + 16, start));
    w.set_u32(arr + 24, ids.len() as u32);
    w.set_u32(arr + 28, ids.len() as u32 | 0x8000_0000);
    for (i, id) in ids.iter().enumerate() {
        if let Some((_, text)) = payloads.iter().find(|p| p.0 == *id) {
            write_payload(w, start + 16 * i as u32 + 8, text);
        }
    }
}

fn type_byte(t: VariableType) -> u8 {
    match t {
        VariableType::Bool => 0,
        VariableType::Int8 => 1,
        VariableType::Int16 => 2,
        VariableType::Int32 => 3,
        VariableType::Real => 4,
        VariableType::Pointer => 5,
        VariableType::Vector3 => 6,
        VariableType::Vector4 => 7,
        VariableType::Quaternion => 8,
        VariableType::Unknown(x) => x as u8,
    }
}

/// A behavior file holding `g` (its nodes, variables and events).
pub fn write_behavior(g: &BehaviorGraph) -> Vec<u8> {
    let mut w = DataWriter::default();
    let graph = rooted(&mut w, "hkbBehaviorGraph", 160);
    w.string(graph + 56, &g.name);
    let data = w.object("hkbBehaviorGraphData", 128);
    w.pointer(graph + 136, data);
    let infos: Vec<u8> = g
        .variables
        .iter()
        .flat_map(|v| [0, 0, 0, 0, type_byte(v.kind), 0])
        .collect();
    w.array(data + 32, &infos, g.variables.len());
    let values = w.object("hkbVariableValueSet", 64);
    w.pointer(data + 112, values);
    let words: Vec<u8> = g
        .variables
        .iter()
        .flat_map(|v| {
            if v.kind.is_real() {
                v.initial.to_bits().to_le_bytes()
            } else {
                (v.initial as i32).to_le_bytes()
            }
        })
        .collect();
    w.array(values + 16, &words, g.variables.len());
    let strings = w.object("hkbBehaviorGraphStringData", 80);
    w.pointer(data + 120, strings);
    string_array(&mut w, strings + 16, &g.events);
    let names: Vec<String> = g.variables.iter().map(|v| v.name.clone()).collect();
    string_array(&mut w, strings + 48, &names);
    string_array(&mut w, strings + 64, &g.character_properties);
    // Generators: every object first, then their members.
    let offsets: Vec<u32> = g.nodes.iter().map(|n| w.object(&n.class, 176)).collect();
    let node = |id: Option<NodeId>| id.and_then(|i| offsets.get(i as usize).copied());
    if let Some(r) = node(g.root) {
        w.pointer(graph + 128, r);
    }
    for (n, &at) in g.nodes.iter().zip(&offsets) {
        w.string(at + 56, &n.name);
        write_bindings(&mut w, at, &n.bindings);
        match &n.kind {
            NodeKind::StateMachine(sm) => {
                w.set_u32(at + 104, sm.start_state as u32);
                w.set(at + 135, &[sm.self_transition]);
                let states: Vec<u32> = sm
                    .states
                    .iter()
                    .map(|s| {
                        let si = w.object("hkbStateMachineStateInfo", 128);
                        write_events(&mut w, si + 64, &s.enter_events, &s.enter_payloads);
                        write_events(&mut w, si + 72, &s.exit_events, &s.exit_payloads);
                        write_transitions(&mut w, si + 80, &s.transitions);
                        if let Some(target) = node(s.generator) {
                            w.pointer(si + 88, target);
                        }
                        w.string(si + 96, &s.name);
                        w.set_u32(si + 104, s.id as u32);
                        w.set_f32(si + 108, s.probability);
                        w.set(si + 112, &[u8::from(s.enable)]);
                        si
                    })
                    .collect();
                w.pointer_array(at + 144, &states);
                write_transitions(&mut w, at + 160, &sm.wildcard);
            }
            NodeKind::Clip(c) => {
                w.string(at + 72, &c.animation);
                if !c.triggers.is_empty() {
                    let arr = w.object("hkbClipTriggerArray", 32);
                    w.pointer(at + 80, arr);
                    let bytes: Vec<u8> = c
                        .triggers
                        .iter()
                        .flat_map(|t| {
                            let mut e = [0u8; 32];
                            e[..4].copy_from_slice(&t.local_time.to_le_bytes());
                            e[8..12].copy_from_slice(&t.event.to_le_bytes());
                            e[24] = u8::from(t.relative_to_end);
                            e
                        })
                        .collect();
                    let start = w.reserve(bytes.len());
                    w.set(start, &bytes);
                    w.local.push((arr + 16, start));
                    w.set_u32(arr + 24, c.triggers.len() as u32);
                    w.set_u32(arr + 28, c.triggers.len() as u32 | 0x8000_0000);
                    for (i, text) in &c.payloads {
                        write_payload(&mut w, start + 32 * *i as u32 + 16, text);
                    }
                }
                w.set_f32(at + 88, c.crop_start);
                w.set_f32(at + 92, c.crop_end);
                w.set_f32(at + 96, c.start_time);
                w.set_f32(at + 100, c.playback_speed);
                w.set_f32(at + 104, c.enforced_duration);
                w.set_f32(at + 108, c.time_fraction);
                let mode = match c.mode {
                    ClipMode::SinglePlay => 0,
                    ClipMode::Looping => 1,
                    ClipMode::UserControlled => 2,
                    ClipMode::PingPong => 3,
                    ClipMode::Count => 4,
                };
                w.set(at + 112, &[0xFF, 0xFF, mode, c.flags]);
            }
            NodeKind::Blender(b) => {
                w.set_f32(at + 76, b.blend_parameter);
                w.set_f32(at + 80, b.min_cyclic);
                w.set_f32(at + 84, b.max_cyclic);
                w.set(at + 88, &b.sync_master.to_le_bytes());
                w.set(at + 90, &b.flags.to_le_bytes());
                let children: Vec<u32> = b
                    .children
                    .iter()
                    .map(|c| {
                        let ch = w.object("hkbBlenderGeneratorChild", 80);
                        if let Some(target) = node(c.generator) {
                            w.pointer(ch + 48, target);
                        }
                        w.set_f32(ch + 64, c.weight);
                        w.set_f32(ch + 68, c.world_from_model_weight);
                        if let Some(weights) = &c.bone_weights {
                            let bw = write_bone_weights(&mut w, weights);
                            w.pointer(ch + 56, bw);
                        }
                        write_bindings(&mut w, ch, &c.bindings);
                        ch
                    })
                    .collect();
                w.pointer_array(at + 96, &children);
            }
            NodeKind::Selector {
                generators,
                selected,
            } => {
                let targets: Vec<u32> = generators.iter().filter_map(|g| node(*g)).collect();
                w.pointer_array(at + 72, &targets);
                w.set(at + 88, &[*selected as u8]);
            }
            NodeKind::Reference { behavior } => w.string(at + 72, behavior),
            NodeKind::Wrapper { generator, tag } => {
                if let Some(t) = tag {
                    w.set(at + 88, &t.state.to_le_bytes());
                    w.set(at + 92, &t.priority.to_le_bytes());
                }
                // Modifier generators and the Bethesda wrappers alike.
                if let Some(target) = node(*generator) {
                    w.pointer(at + 80, target);
                }
            }
            NodeKind::BoneSwitch {
                generator,
                children,
            } => {
                if let Some(target) = node(*generator) {
                    w.pointer(at + 80, target);
                }
                let children: Vec<u32> = children
                    .iter()
                    .map(|c| {
                        let ch = w.object("BSBoneSwitchGeneratorBoneData", 64);
                        if let Some(target) = node(c.generator) {
                            w.pointer(ch + 48, target);
                        }
                        if let Some(weights) = &c.bone_weights {
                            let bw = write_bone_weights(&mut w, weights);
                            w.pointer(ch + 56, bw);
                        }
                        write_bindings(&mut w, ch, &c.bindings);
                        ch
                    })
                    .collect();
                w.pointer_array(at + 88, &children);
            }
            NodeKind::ModifierGenerator {
                modifier,
                generator,
            } => {
                if let Some(target) = node(*modifier) {
                    w.pointer(at + 72, target);
                }
                if let Some(target) = node(*generator) {
                    w.pointer(at + 80, target);
                }
            }
            NodeKind::Modifier(m) => write_modifier(&mut w, at, m, &node),
            NodeKind::Sequence { sequence } => w.string(at + 72, sequence),
            NodeKind::Other => {}
        }
    }
    packfile(&w)
}
