//! The behavior layouts ([`crate::behavior`]) against the vanilla files;
//! never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-hkx --lib layout_tests:: -- --ignored --nocapture`
//!
//! The reader turns a missed pointer into `None`, so a wrong offset would
//! pass for an empty member. Here every pointer member it reads is named
//! with what it must point to, and the slots the reader asked for must be
//! exactly those, so an offset changed in one place alone fails. The plain
//! numbers are named too, and what the reader returns for them is held to
//! the values the files hold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::behavior::{
    BehaviorGraph, CharacterData, ClipMode, ModifierKind, NodeKind, ProjectData,
};
use crate::packfile::{Packfile, field};

/// Whether an object of `class` may stand behind a member.
type Expect = fn(&str) -> bool;

fn generator(c: &str) -> bool {
    c == "hkbStateMachine" || c.ends_with("Generator")
}

fn modifier(c: &str) -> bool {
    c.ends_with("Modifier") || c == "hkbModifierList"
}

/// What the files hold in the plain numbers.
#[derive(Default, Debug)]
struct Numbers {
    ints: BTreeMap<&'static str, BTreeSet<i64>>,
    floats: BTreeMap<&'static str, (f32, f32)>,
}

impl Numbers {
    fn int(&mut self, name: &'static str, v: impl Into<i64>) {
        self.ints.entry(name).or_default().insert(v.into());
    }

    fn float(&mut self, name: &'static str, v: f32) {
        assert!(v.is_finite(), "{name} {v}");
        let r = self.floats.entry(name).or_insert((v, v));
        *r = (r.0.min(v), r.1.max(v));
    }
}

struct Walk<'p, 'a> {
    pf: &'p Packfile<'a>,
    /// The pointer members checked in this file.
    slots: BTreeSet<u32>,
    /// How often each member pointed somewhere.
    hits: &'p mut BTreeMap<&'static str, usize>,
    numbers: &'p mut Numbers,
    generators: Vec<u32>,
    seen: BTreeSet<u32>,
}

impl Walk<'_, '_> {
    fn at(base: u32, offset: u32) -> u32 {
        field(base, offset).expect("offset")
    }

    fn target(&mut self, name: &'static str, at: u32) -> Option<u32> {
        self.slots.insert(at);
        let to = self.pf.ptr(at);
        match to {
            Some(_) => *self.hits.entry(name).or_default() += 1,
            None => assert_eq!(
                self.pf.bytes(at, 8, "pointer").expect("slot"),
                [0; 8],
                "{name}: no fixup, but not null"
            ),
        }
        to
    }

    /// Plain numbers the reader reads.
    fn plain(&mut self, base: u32, offsets: &[u32]) {
        self.slots
            .extend(offsets.iter().map(|&o| Self::at(base, o)));
    }

    /// A pointer to an object of an expected class.
    fn object(&mut self, name: &'static str, base: u32, offset: u32, ok: Expect) -> Option<u32> {
        let to = self.target(name, Self::at(base, offset))?;
        let class = self.pf.class_at(to);
        assert!(class.is_some_and(ok), "{name} points to {class:?}");
        Some(to)
    }

    fn child(&mut self, name: &'static str, base: u32, offset: u32, ok: Expect) {
        if let Some(to) = self.object(name, base, offset, ok)
            && self.seen.insert(to)
        {
            self.generators.push(to);
        }
    }

    /// An `hkStringPtr`: printable text ending in NUL, and no object.
    fn string(&mut self, name: &'static str, base: u32, offset: u32) {
        let at = Self::at(base, offset);
        let Some(to) = self.target(name, at) else {
            return;
        };
        assert_eq!(self.pf.class_at(to), None, "{name} points to an object");
        let text = self.pf.string(at).expect("a string that ends");
        assert!(
            // One vanilla name holds a DEL.
            text.chars().all(|c| c >= ' ' || c.is_whitespace()),
            "{name}: {text:?}"
        );
    }

    /// An `hkArray`: the start and count of its elements.
    fn array(&mut self, name: &'static str, base: u32, offset: u32) -> (u32, u32) {
        let at = Self::at(base, offset);
        self.plain(at, &[8]);
        let count = self.pf.i32(Self::at(at, 8), name).expect("count");
        if count == 0 {
            self.slots.insert(at);
            return (0, 0);
        }
        let start = self.target(name, at).expect("elements");
        assert_eq!(self.pf.class_at(start), None, "{name} points to an object");
        (start, u32::try_from(count).expect("count"))
    }

    fn objects(&mut self, name: &'static str, base: u32, offset: u32, ok: Expect) -> Vec<u32> {
        let (start, n) = self.array(name, base, offset);
        (0..n)
            .filter_map(|i| self.object(name, start, 8 * i, ok))
            .collect()
    }

    fn strings(&mut self, name: &'static str, base: u32, offset: u32) {
        let (start, n) = self.array(name, base, offset);
        for i in 0..n {
            self.string(name, start, 8 * i);
        }
    }

    fn byte(&mut self, name: &'static str, base: u32, offset: u32) {
        self.plain(base, &[offset]);
        let v = self.pf.u8(Self::at(base, offset), name).expect("byte");
        self.numbers.int(name, v);
    }

    /// The bone weight lists among a character's properties.
    fn properties(&mut self, root: u32, strings: u32) {
        let name = "character.characterPropertyNames";
        let (_, names) = self.array(name, strings, 80);
        self.strings(name, strings, 80);
        let (infos, n) = self.array("character.characterPropertyInfos", root, 96);
        let is_values: Expect = |c| c == "hkbVariableValueSet";
        let Some(values) = self.object("character.values", root, 128, is_values) else {
            return;
        };
        let (words, nwords) = self.array("characterValues.wordVariableValues", values, 16);
        let (variants, nvariants) = self.array("characterValues.variants", values, 48);
        for i in 0..n.min(nwords).min(names) {
            self.plain(infos, &[6 * i + 4]);
            if self
                .pf
                .u8(Self::at(infos, 6 * i + 4), "type")
                .expect("type")
                != 5
            {
                continue;
            }
            self.plain(words, &[4 * i]);
            let word = self.pf.u32(Self::at(words, 4 * i), "word").expect("word");
            if word >= nvariants {
                continue;
            }
            let value = self.target("characterValues.variants", Self::at(variants, 8 * word));
            if let Some(v) = value.filter(|&v| self.pf.class_at(v) == Some("hkbBoneWeightArray")) {
                let (start, n) = self.array("boneWeights.boneWeights", v, 48);
                (0..n).for_each(|i| self.plain(start, &[4 * i]));
            }
        }
    }

    fn graph(&mut self, root: u32) {
        self.string("graph.name", root, 56);
        let data = self.object("graph.data", root, 136, |c| c == "hkbBehaviorGraphData");
        if let Some(data) = data {
            let (infos, n) = self.array("data.variableInfos", data, 32);
            for i in 0..n {
                self.byte("variable.type", infos, 6 * i + 4);
            }
            let values = self.object("data.variableInitialValues", data, 112, |c| {
                c == "hkbVariableValueSet"
            });
            if let Some(values) = values {
                let (start, n) = self.array("values.wordVariableValues", values, 16);
                (0..n).for_each(|i| self.plain(start, &[4 * i]));
            }
            let strings = self.object("data.stringData", data, 120, |c| {
                c == "hkbBehaviorGraphStringData"
            });
            if let Some(strings) = strings {
                self.strings("strings.eventNames", strings, 16);
                self.strings("strings.variableNames", strings, 48);
                self.strings("strings.characterPropertyNames", strings, 64);
            }
        }
        self.child("graph.rootGenerator", root, 128, generator);
        while let Some(node) = self.generators.pop() {
            self.node(node);
        }
    }

    fn bindings(&mut self, base: u32) {
        let set = self.object("variableBindingSet", base, 16, |c| {
            c == "hkbVariableBindingSet"
        });
        let Some(set) = set else { return };
        let (start, n) = self.array("set.bindings", set, 16);
        for i in 0..n {
            self.string("binding.memberPath", start, 40 * i);
            self.byte("binding.bindingType", start, 40 * i + 33);
            self.plain(start, &[40 * i + 28, 40 * i + 32]);
        }
    }

    fn node(&mut self, at: u32) {
        let class = self.pf.class_at(at).expect("class").to_owned();
        self.string("node.name", at, 56);
        self.bindings(at);
        if modifier(&class) && class != "hkbModifierGenerator" {
            match class.as_str() {
                "hkbModifierList"
                | "hkbEvaluateExpressionModifier"
                | "hkbEventDrivenModifier"
                | "hkbDampingModifier"
                | "BSIsActiveModifier"
                | "BSInterpValueModifier"
                | "BSEventOnDeactivateModifier" => self.byte("modifier.enable", at, 72),
                _ => return,
            }
        }
        match class.as_str() {
            "hkbStateMachine" => self.state_machine(at),
            "hkbClipGenerator" => {
                self.string("clip.animationName", at, 72);
                self.plain(at, &[88, 92, 96, 100, 104, 108, 114, 115]);
                let triggers = self.object("clip.triggers", at, 80, |c| c == "hkbClipTriggerArray");
                if let Some(t) = triggers {
                    let (start, n) = self.array("triggers.triggers", t, 16);
                    for i in 0..n {
                        self.byte("trigger.relativeToEndOfClip", start, 32 * i + 24);
                        self.plain(start, &[32 * i, 32 * i + 8]);
                        self.payload("trigger.payload", start, 32 * i + 16);
                    }
                }
            }
            "hkbBlenderGenerator" | "hkbPoseMatchingGenerator" => {
                self.plain(at, &[76, 80, 84, 88, 90]);
                let is_child: Expect = |c| c == "hkbBlenderGeneratorChild";
                for child in self.objects("blender.children", at, 96, is_child) {
                    self.child("child.generator", child, 48, generator);
                    self.bindings(child);
                    self.plain(child, &[64, 68]);
                    self.bone_weights("child.boneWeights", child, 56);
                }
            }
            "hkbManualSelectorGenerator" => {
                self.plain(at, &[88]);
                let (start, n) = self.array("selector.generators", at, 72);
                for i in 0..n {
                    self.child("selector.generators", start, 8 * i, generator);
                }
            }
            "hkbBehaviorReferenceGenerator" => self.string("reference.behaviorName", at, 72),
            "BGSGamebryoSequenceGenerator" => self.string("sequence.pSequence", at, 72),
            "hkbModifierGenerator" => {
                self.child("modifierGenerator.modifier", at, 72, modifier);
                self.child("modifierGenerator.generator", at, 80, generator);
            }
            "hkbModifierList" => {
                let (start, n) = self.array("list.modifiers", at, 80);
                for i in 0..n {
                    self.child("list.modifiers", start, 8 * i, modifier);
                }
            }
            "hkbEvaluateExpressionModifier" => {
                let set = self.object("evaluate.expressions", at, 80, |c| {
                    c == "hkbExpressionDataArray"
                });
                if let Some(set) = set {
                    let (start, n) = self.array("expressions.expressionsData", set, 16);
                    for i in 0..n {
                        self.string("expression.expression", start, 24 * i);
                        self.byte("expression.eventMode", start, 24 * i + 16);
                    }
                }
            }
            "hkbEventDrivenModifier" => {
                self.child("eventDriven.modifier", at, 80, modifier);
                self.byte("eventDriven.activeByDefault", at, 96);
                self.plain(at, &[88, 92]);
            }
            "hkbDampingModifier" => {
                self.byte("damping.enableScalarDamping", at, 92);
                self.plain(at, &[80, 84, 88]);
            }
            "BSIsActiveModifier" => {
                (0..5).for_each(|i| self.byte("isActive.bInvertActive", at, 81 + 2 * i));
            }
            "BSInterpValueModifier" => self.plain(at, &[80, 84, 92]),
            "BSEventOnDeactivateModifier" => self.plain(at, &[80]),
            "BSiStateTaggingGenerator" => {
                self.plain(at, &[88, 92]);
                self.child("wrapper.generator", at, 80, generator);
            }
            "BSCyclicBlendTransitionGenerator"
            | "BSSynchronizedClipGenerator"
            | "BSOffsetAnimationGenerator" => self.child("wrapper.generator", at, 80, generator),
            "BSBoneSwitchGenerator" => {
                self.child("boneSwitch.default", at, 80, generator);
                let is_child: Expect = |c| c == "BSBoneSwitchGeneratorBoneData";
                for child in self.objects("boneSwitch.children", at, 88, is_child) {
                    self.child("boneSwitch.generator", child, 48, generator);
                    self.bindings(child);
                    self.bone_weights("boneSwitch.boneWeights", child, 56);
                }
            }
            _ => {}
        }
    }

    fn bone_weights(&mut self, name: &'static str, at: u32, field: u32) {
        let is_weights: Expect = |c| c == "hkbBoneWeightArray";
        if let Some(w) = self.object(name, at, field, is_weights) {
            let (start, n) = self.array("boneWeights.boneWeights", w, 48);
            (0..n).for_each(|i| self.plain(start, &[4 * i]));
        }
    }

    fn state_machine(&mut self, at: u32) {
        self.plain(at, &[104, 124, 134, 135]);
        let is_state: Expect = |c| c == "hkbStateMachineStateInfo";
        let is_transitions: Expect = |c| c == "hkbStateMachineTransitionInfoArray";
        let is_events: Expect = |c| c == "hkbStateMachineEventPropertyArray";
        for s in self.objects("machine.states", at, 144, is_state) {
            self.string("state.name", s, 96);
            self.child("state.generator", s, 88, generator);
            self.byte("state.enable", s, 112);
            self.plain(s, &[104, 108]);
            let t = self.object("state.transitions", s, 80, is_transitions);
            self.transitions(t);
            for (name, offset) in [
                ("state.enterNotifyEvents", 64),
                ("state.exitNotifyEvents", 72),
            ] {
                if let Some(events) = self.object(name, s, offset, is_events) {
                    let (start, n) = self.array("events.events", events, 16);
                    for i in 0..n {
                        self.plain(start, &[16 * i]);
                        self.payload("events.payload", start, 16 * i + 8);
                    }
                }
            }
        }
        let wildcard = self.object("machine.wildcardTransitions", at, 160, is_transitions);
        self.transitions(wildcard);
    }

    /// An event's text, where it has one.
    fn payload(&mut self, name: &'static str, at: u32, field: u32) {
        if let Some(p) = self.object(name, at, field, |c| c == "hkbStringEventPayload") {
            self.string("payload.data", p, 16);
        }
    }

    fn transitions(&mut self, at: Option<u32>) {
        let Some(at) = at else { return };
        let (start, n) = self.array("transitions.transitions", at, 16);
        for i in 0..n {
            let condition = self.object("transition.condition", start, 72 * i + 40, |c| {
                c == "hkbExpressionCondition" || c == "hkbStringCondition"
            });
            if let Some(c) = condition {
                self.string("condition.expression", c, 16);
            }
            self.plain(start, &[48, 52, 60, 64, 66].map(|o| 72 * i + o));
            let effect = self.object("transition.transition", start, 72 * i + 32, |c| {
                c.ends_with("TransitionEffect")
            });
            if let Some(e) = effect
                && self.pf.class_at(e) == Some("hkbBlendingTransitionEffect")
            {
                self.plain(e, &[72, 80]);
            }
        }
    }
}

/// The plain numbers the reader returns for one graph.
fn graph_numbers(g: &BehaviorGraph, n: &mut Numbers) {
    let events = g.events.len() as i32;
    let event = |e: i32| assert!((-1..events).contains(&e), "event {e} of {events}");
    for node in &g.nodes {
        for b in &node.bindings {
            assert!(b.variable >= 0);
            assert!(b.property || (b.variable as usize) < g.variables.len());
            n.int("binding.bitIndex", b.bit);
        }
        match &node.kind {
            NodeKind::Clip(c) => {
                assert_ne!(c.mode, ClipMode::Count);
                n.int("clip.mode", c.mode as u8);
                n.int("clip.flags", c.flags);
                n.float("clip.playbackSpeed", c.playback_speed);
                n.float("clip.cropStart", c.crop_start);
                n.float("clip.cropEnd", c.crop_end);
                n.float("clip.startTime", c.start_time);
                n.float("clip.enforcedDuration", c.enforced_duration);
                n.float("clip.userControlledTimeFraction", c.time_fraction);
                for t in &c.triggers {
                    event(t.event);
                    n.float("trigger.localTime", t.local_time);
                }
            }
            NodeKind::Blender(b) => {
                n.int("blender.flags", b.flags);
                n.int("blender.indexOfSyncMasterChild", b.sync_master);
                n.float("blender.blendParameter", b.blend_parameter);
                n.float("blender.minCyclic", b.min_cyclic);
                n.float("blender.maxCyclic", b.max_cyclic);
                for c in &b.children {
                    n.float("child.weight", c.weight);
                    n.float("child.worldFromModelWeight", c.world_from_model_weight);
                    for &w in c.bone_weights.iter().flatten() {
                        n.float("boneWeight", w);
                    }
                }
            }
            NodeKind::Selector { selected, .. } => n.int("selector.selected", *selected),
            NodeKind::StateMachine(m) => {
                let is_state = |id| m.states.iter().any(|s| s.id == id);
                assert!(m.states.iter().all(|s| s.id >= 0));
                assert!(m.states.is_empty() || is_state(m.start_state));
                n.int("machine.selfTransitionMode", m.self_transition);
                for s in &m.states {
                    n.float("state.probability", s.probability);
                    s.enter_events.iter().for_each(|&e| event(e));
                    s.exit_events.iter().for_each(|&e| event(e));
                }
                for t in m
                    .states
                    .iter()
                    .flat_map(|s| &s.transitions)
                    .chain(&m.wildcard)
                {
                    event(t.event);
                    assert!(is_state(t.to_state), "to state {}", t.to_state);
                    // Only where `TO_NESTED_STATE_ID_IS_VALID` says so.
                    assert!(t.to_nested_state == 0 || t.flags & 0x2000 != 0);
                    n.int("transition.flags", t.flags);
                    n.int("transition.priority", t.priority);
                    n.int("effect.selfTransitionMode", t.self_transition);
                    if let Some(d) = t.blend {
                        n.float("effect.duration", d);
                    }
                }
            }
            NodeKind::Modifier(m) => match m.kind {
                ModifierKind::Damping { kp, ki, kd, .. } => {
                    n.float("damping.kP", kp);
                    n.float("damping.kI", ki);
                    n.float("damping.kD", kd);
                }
                ModifierKind::Interp {
                    source,
                    target,
                    gain,
                } => {
                    n.float("interp.source", source);
                    n.float("interp.target", target);
                    n.float("interp.gain", gain);
                }
                ModifierKind::EventDriven {
                    activate,
                    deactivate,
                    ..
                } => {
                    event(activate);
                    event(deactivate);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_pointer_member_lands_and_the_numbers_stay_in_range() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let paths: Vec<String> = vfs
        .list("")
        .filter(|p| p.ends_with(".hkx"))
        .map(str::to_owned)
        .collect();
    let (mut hits, mut numbers, mut files) = (BTreeMap::new(), Numbers::default(), [0; 3]);
    for path in &paths {
        let bytes = vfs.read(path).expect("read");
        let Ok(pf) = Packfile::parse(&bytes) else {
            continue;
        };
        let kinds = ["hkbBehaviorGraph", "hkbProjectData", "hkbCharacterData"];
        for (kind, class) in kinds.into_iter().enumerate() {
            let Some(root) = pf.find(class) else { continue };
            files[kind] += 1;
            pf.asked.borrow_mut().clear();
            match kind {
                0 => graph_numbers(&BehaviorGraph::read(&pf).expect("graph"), &mut numbers),
                1 => drop(ProjectData::read(&pf).expect("project")),
                _ => {
                    let c = CharacterData::read(&pf).expect("character");
                    numbers.float("character.scale", c.scale);
                }
            }
            let asked = pf.asked.borrow().clone();
            let mut walk = Walk {
                pf: &pf,
                slots: BTreeSet::new(),
                hits: &mut hits,
                numbers: &mut numbers,
                generators: Vec::new(),
                seen: BTreeSet::new(),
            };
            match kind {
                0 => walk.graph(root),
                1 => {
                    let is_strings: Expect = |c| c == "hkbProjectStringData";
                    if let Some(s) = walk.object("project.stringData", root, 32, is_strings) {
                        walk.strings("project.characterFilenames", s, 48);
                    }
                }
                _ => {
                    walk.plain(root, &[168]);
                    let is_strings: Expect = |c| c == "hkbCharacterStringData";
                    if let Some(s) = walk.object("character.stringData", root, 152, is_strings) {
                        walk.string("character.name", s, 160);
                        walk.string("character.rigName", s, 168);
                        walk.string("character.behaviorFilename", s, 184);
                        walk.strings("character.animationNames", s, 48);
                        walk.properties(root, s);
                    }
                }
            }
            assert_eq!(asked, walk.slots, "{path}: the reader and this test differ");
        }
    }
    println!("graphs, projects, characters: {files:?}\n{hits:#?}\n{numbers:#?}");
    // A member at a wrong offset could be null everywhere.
    assert_eq!(hits.len(), MEMBERS, "a member points nowhere in every file");
    values_are_the_files(&numbers);
}

/// The pointer members named above.
const MEMBERS: usize = 63;

/// The values the vanilla files hold.
fn values_are_the_files(n: &Numbers) {
    let ints: [(&str, &[i64]); 19] = [
        ("binding.bindingType", &[0, 1]),
        ("binding.bitIndex", &[-1]),
        ("blender.flags", &[0, 1, 4, 8, 16, 17, 48, 49]),
        ("blender.indexOfSyncMasterChild", &[-1, 0, 1]),
        ("clip.flags", &[0, 1, 4, 8, 16]),
        ("clip.mode", &[0, 1, 2, 3]),
        ("damping.enableScalarDamping", &[1]),
        ("effect.selfTransitionMode", &[0, 1, 2, 3]),
        ("eventDriven.activeByDefault", &[0, 1]),
        ("expression.eventMode", &[0, 1, 2, 3]),
        ("isActive.bInvertActive", &[0, 1]),
        ("machine.selfTransitionMode", &[0, 1, 2]),
        ("modifier.enable", &[0, 1]),
        ("selector.selected", &[0]),
        ("state.enable", &[1]),
        ("transition.priority", &[0, 1, 5, 10]),
        ("trigger.relativeToEndOfClip", &[0, 1]),
        ("variable.type", &[0, 1, 3, 4, 7, 8]),
        // Every bit up to `TO_NESTED_STATE_ID_IS_VALID`, none above.
        ("transition.flags", &[]),
    ];
    for (name, values) in ints {
        let held = &n.ints[name];
        if values.is_empty() {
            assert!(held.iter().all(|&v| (0..0x4000).contains(&v)), "{held:?}");
        } else {
            assert_eq!(held, &values.iter().copied().collect(), "{name}");
        }
    }
    assert_eq!(n.ints.len(), ints.len());
    let floats = [
        ("blender.blendParameter", 0.0, 25.0),
        ("blender.maxCyclic", -10.0, 1.0),
        ("blender.minCyclic", -1.0, 0.375),
        ("boneWeight", 0.0, 1.0),
        ("character.scale", 1.0, 1.0),
        ("child.weight", -270.0, 3510.0),
        ("child.worldFromModelWeight", 0.0, 1.0),
        ("clip.cropEnd", 0.0, 9.91),
        ("clip.cropStart", 0.0, 9.65),
        ("clip.enforcedDuration", 0.0, 6.71),
        ("clip.playbackSpeed", -1.75, 10.0),
        // A rounding error under zero.
        ("clip.startTime", -1e-6, 3.0),
        ("clip.userControlledTimeFraction", 0.0, 1.0),
        ("damping.kD", -0.2, 0.0),
        ("damping.kI", 0.0, 0.015),
        ("damping.kP", 0.006, 0.2),
        ("effect.duration", 0.0, 16.0),
        // Zero in every file for `source` and `target` (their bindings
        // feed them), so those two say nothing of their offsets.
        ("interp.gain", 0.0, 1.0),
        ("interp.source", 0.0, 0.0),
        ("interp.target", 0.0, 0.0),
        ("state.probability", 0.0, 1.0),
        ("trigger.localTime", -17.94, 40.88),
    ];
    for (name, low, high) in floats {
        let (a, b) = n.floats[name];
        // Both ends are reached: a wrong offset may well hold only zeros.
        let near = |x: f32, y: f32| (x - y).abs() <= 0.01 * y.abs() + 1e-6;
        assert!(near(a, low) && near(b, high), "{name}: {a}..{b}");
    }
    assert_eq!(n.floats.len(), floats.len());
}
