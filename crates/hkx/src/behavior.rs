//! Behavior projects, characters and graphs (`hkb*` classes).
//!
//! A Skyrim behavior project is three kinds of packfile:
//!
//! * the **project** (`defaultmale.hkx`): `hkbProjectData` naming its
//!   character files ([`ProjectData`]);
//! * the **character** (`characters/defaultmale.hkx`): `hkbCharacterData`
//!   with the rig, the root behavior and every animation the behaviors
//!   may play ([`CharacterData`]);
//! * the **behaviors** (`behaviors/0_master.hkx` and the graphs it
//!   references): `hkbBehaviorGraph`, its variables and events, and a tree
//!   of generators ([`BehaviorGraph`]).
//!
//! Generators are read into an arena ([`Node`]) from the graph's root:
//! state machines, clips, blenders, manual selectors, behavior references,
//! bone switches, the model sequences (`BGSGamebryoSequenceGenerator`)
//! and the wrappers that hand on one generator (modifier generators and
//! the Bethesda generators below). A modifier generator also keeps its
//! modifier, and the modifiers the runtime runs are read ([`Modifier`]):
//! lists, expression evaluators, event-driven ones, dampers, interpolators,
//! the `BSIsActiveModifier` and the `BSEventOnDeactivateModifier`; every
//! other modifier class is a [`NodeKind::Other`] node.
//!
//! # Layouts (64-bit, Havok 2010.2)
//!
//! Base classes: `hkReferencedObject` 16 bytes; `hkbBindable` adds
//! `variableBindingSet` 16, `cachedBindables` 24, `areBindablesCached` 40
//! (48 bytes); `hkbNode` adds `userData` 48, `name` 56, `id` 64,
//! `cloneState` 66 (72 bytes); `hkbGenerator` adds nothing.
//!
//! | class | members (offset) |
//! |---|---|
//! | `hkbProjectData` | `worldUpWS` 16, `stringData` 32 |
//! | `hkbProjectStringData` | `animationFilenames` 16, `behaviorFilenames` 32, `characterFilenames` 48 |
//! | `hkbCharacterData` | `modelUpMS` 48, `modelForwardMS` 64, `modelRightMS` 80, `stringData` 152, `scale` 168, `characterPropertyInfos` 96 (as `variableInfos`), `characterPropertyValues` 128 |
//! | `hkbCharacterStringData` | `animationNames` 48, `characterPropertyNames` 80, `name` 160, `rigName` 168, `ragdollName` 176, `behaviorFilename` 184 |
//! | `hkbBehaviorGraph` | `rootGenerator` 128, `data` 136 |
//! | `hkbBehaviorGraphData` | `variableInfos` 32 (6 bytes: role, flags, type), `variableInitialValues` 112, `stringData` 120 |
//! | `hkbBehaviorGraphStringData` | `eventNames` 16, `variableNames` 48, `characterPropertyNames` 64 |
//! | `hkbVariableValueSet` | `wordVariableValues` 16 (`i32`), `quadVariableValues` 32 (16 bytes), `variantVariableValues` 48 (what a pointer variable's word indexes) |
//! | `hkbVariableBindingSet` | `bindings` 16 (40 bytes: `memberPath` 0, `variableIndex` 28, `bitIndex` 32, `bindingType` 33) |
//! | `hkbStateMachine` | `startStateId` 104, `selfTransitionMode` 135, `states` 144, `wildcardTransitions` 160 |
//! | `hkbStateMachineStateInfo` | `enterNotifyEvents` 64, `exitNotifyEvents` 72, `transitions` 80, `generator` 88, `name` 96, `stateId` 104, `probability` 108, `enable` 112 |
//! | `hkbStateMachineTransitionInfoArray` | `transitions` 16 (72 bytes: `transition` 32, `condition` 40, `eventId` 48, `toStateId` 52, `fromNestedStateId` 56, `toNestedStateId` 60, `priority` 64, `flags` 66) |
//! | `hkbTransitionEffect` | `selfTransitionMode` 72 |
//! | `hkbBlendingTransitionEffect` | `duration` 80, `toGeneratorStartTimeFraction` 84, `flags` 88, `endMode` 90, `blendCurve` 91 |
//! | `hkbExpressionCondition`, `hkbStringCondition` | the expression 16 |
//! | `hkbClipGenerator` | `animationName` 72, `triggers` 80, `cropStartAmountLocalTime` 88, `cropEndAmountLocalTime` 92, `startTime` 96, `playbackSpeed` 100, `enforcedDuration` 104, `mode` 114, `flags` 115 |
//! | `hkbClipTriggerArray` | `triggers` 16 (32 bytes: `localTime` 0, event id 8, payload 16, `relativeToEndOfClip` 24) |
//! | `hkbBlenderGenerator`, `hkbPoseMatchingGenerator` | `blendParameter` 76, `minCyclicBlendParameter` 80, `maxCyclicBlendParameter` 84, `indexOfSyncMasterChild` 88, `flags` 90, `children` 96 |
//! | `hkbBlenderGeneratorChild` | `generator` 48, `boneWeights` 56, `weight` 64, `worldFromModelWeight` 68 |
//! | `hkbBoneWeightArray` | `boneWeights` 48 (`f32`, one per bone of the rig) |
//! | `hkbManualSelectorGenerator` | `generators` 72, `selectedGeneratorIndex` 88 |
//! | `hkbModifierGenerator` | `modifier` 72, `generator` 80 |
//! | `hkbModifier` (every modifier) | `enable` 72 (then 3 pad bytes) |
//! | `hkbModifierList` | `modifiers` 80 |
//! | `hkbEvaluateExpressionModifier` | `expressions` 80 (`hkbExpressionDataArray`: `expressionsData` 16, 24 bytes each: the expression text 0, `eventMode` 16) |
//! | `hkbEventDrivenModifier` | `modifier` 80, `activateOnEventId` 88, `deactivateOnEventId` 92, `activeByDefault` 96 |
//! | `hkbDampingModifier` | `kP` 80, `kI` 84, `kD` 88, `enableScalarDamping` 92 |
//! | `BSIsActiveModifier` | `bIsActive0` 80, `bInvertActive0` 81, `bIsActive1` 82, ... 5 pairs |
//! | `BSEventOnDeactivateModifier` | `event` 80 (its id; the payload follows) |
//! | `BSInterpValueModifier` | `source` 80, `target` 84, `result` 88, `gain` 92 |
//! | `hkbBehaviorReferenceGenerator` | `behaviorName` 72 |
//! | `BGSGamebryoSequenceGenerator` | `pSequence` 72 |
//! | `BSiStateTaggingGenerator`, `BSCyclicBlendTransitionGenerator`, `BSSynchronizedClipGenerator`, `BSOffsetAnimationGenerator` | the wrapped generator 80 |
//! | `BSiStateTaggingGenerator` | `iStateToSetAs` i32 88, `iPriority` i32 92 |
//! | `BSBoneSwitchGenerator` | `pDefaultGenerator` 80, `ChildrenA` 88 |
//! | `BSBoneSwitchGeneratorBoneData` | `pGenerator` 48, `spBoneWeight` 56 |
//! | `hkbStateMachine` (sync) | `syncVariableIndex` 124, `startStateMode` 134 |
//! | `hkbStateMachineEventPropertyArray` | `events` 16 (16 bytes: id 0, payload 8) |
//! | `hkbStringEventPayload` | `data` 16 (the text) |
//!
//! Member lists are those of HKX2Library (see the crate docs);
//! offsets follow from the base classes and alignment and are checked on
//! the vanilla behavior, project and character files by the ignored test
//! `layout_tests`: every pointer member above that is read lands, where it
//! is not null, on a fixup to an object of the expected class, every
//! string on text, each of them somewhere in the files, and the plain
//! numbers hold the values the test lists (enum bytes within their enum,
//! event and state ids that exist, the least and greatest float). Some
//! numbers are the same everywhere, so their values say little of their
//! offsets: `bitIndex` is always -1, `enableScalarDamping` and the `enable`
//! of a state always 1, `scale` always 1.0; `selectedGeneratorIndex` always
//! 0 (TODO(unverified): that offset rests on HKX2Library alone). The
//! modifiers' own members start where `hkbModifier` ends, at 80: `gain` of
//! `BSInterpValueModifier` is 0.0 to 1.0 at 92 (0.1 for the human graphs'
//! `SpeedDamped`) and its `source` and `target` are 0, their values coming
//! from the bound variables.

use std::collections::HashMap;

use crate::error::{HkxError, Result};
use crate::packfile::{Packfile, field};

const PTR: usize = 8;
/// Upper bound on generators read from one graph (vanilla `mt_behavior`
/// has about 3 000).
pub const MAX_NODES: usize = 1 << 16;
/// Upper bound on the elements of any array read here.
const MAX_ARRAY: u32 = 1 << 20;
/// The longest event payload read (the vanilla ones are editor ids and
/// node names).
const MAX_PAYLOAD: usize = 256;
/// Character properties read, and the bones of one's list, at most.
const MAX_PROPERTIES: u32 = 1024;
const MAX_BONES: u32 = 4096;
/// Children of one bone switch read at most (the vanilla ones have one).
const MAX_SWITCH_CHILDREN: u32 = 16;

/// Index of a [`Node`] in [`BehaviorGraph::nodes`].
pub type NodeId = u32;

/// `hkbProjectData` / `hkbProjectStringData`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectData {
    /// Character files, relative to the project's folder.
    pub characters: Vec<String>,
}

/// `hkbCharacterData` / `hkbCharacterStringData`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CharacterData {
    pub name: String,
    /// The Havok skeleton, relative to the project's folder.
    pub rig: String,
    /// The root behavior, relative to the project's folder.
    pub behavior: String,
    /// Every animation the behaviors may play, relative to the project's
    /// folder.
    pub animations: Vec<String>,
    pub scale: f32,
    /// The character's properties that hold a list of bone weights, by
    /// name (`hkbBoneWeightArray`, one weight per bone of its rig): what
    /// a behavior binds a blender's or bone switch's child to.
    pub bone_weights: Vec<(String, Vec<f32>)>,
}

impl CharacterData {
    /// The bone weights of the property `name` (case-insensitive).
    pub fn property(&self, name: &str) -> Option<&[f32]> {
        self.bone_weights
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, w)| w.as_slice())
    }
}

/// Type of a behavior variable (`hkbVariableInfo::type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableType {
    Bool,
    Int8,
    Int16,
    Int32,
    Real,
    Pointer,
    Vector3,
    Vector4,
    Quaternion,
    Unknown(i8),
}

impl VariableType {
    fn from_raw(v: i8) -> VariableType {
        match v {
            0 => VariableType::Bool,
            1 => VariableType::Int8,
            2 => VariableType::Int16,
            3 => VariableType::Int32,
            4 => VariableType::Real,
            5 => VariableType::Pointer,
            6 => VariableType::Vector3,
            7 => VariableType::Vector4,
            8 => VariableType::Quaternion,
            o => VariableType::Unknown(o),
        }
    }

    /// Whether the value is stored as a float bit pattern.
    pub fn is_real(self) -> bool {
        self == VariableType::Real
    }
}

/// A behavior variable and its initial value.
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub kind: VariableType,
    /// The initial word value: a float for [`VariableType::Real`], an
    /// integer (or a quad index) otherwise.
    pub initial: f32,
}

/// One `hkbVariableBindingSet` binding: a member fed from a variable.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableBinding {
    /// The bound member, e.g. `blendParameter` or
    /// `selectedGeneratorIndex`.
    pub member: String,
    /// Graph variable index (character property for `property`).
    pub variable: i32,
    /// Bit of the variable for a `bool` member (`-1`: whole value).
    pub bit: i8,
    /// Bound to a character property instead of a variable.
    pub property: bool,
}

/// An event sent at a time in a clip (`hkbClipTrigger`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipTrigger {
    pub local_time: f32,
    pub event: i32,
    pub relative_to_end: bool,
}

/// Clip playback mode (`hkbClipGenerator::mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipMode {
    SinglePlay,
    Looping,
    UserControlled,
    PingPong,
    Count,
}

/// `hkbClipGenerator`.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Animation path as the character lists it.
    pub animation: String,
    pub mode: ClipMode,
    pub playback_speed: f32,
    pub crop_start: f32,
    pub crop_end: f32,
    pub start_time: f32,
    pub enforced_duration: f32,
    /// Where a `UserControlled` clip stands, as a part of its length.
    pub time_fraction: f32,
    pub flags: u8,
    pub triggers: Vec<ClipTrigger>,
    /// The text some triggers send with their event, by their place in
    /// [`Clip::triggers`].
    pub payloads: Vec<(usize, String)>,
}

/// `hkbBlenderGeneratorChild`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlenderChild {
    pub generator: Option<NodeId>,
    pub weight: f32,
    pub world_from_model_weight: f32,
    /// The weight of each bone of the rig, when it blends only some bones
    /// (`boneWeights` set), by [`crate::graph::bone_weight`]. `None`:
    /// every bone at full weight.
    pub bone_weights: Option<Vec<f32>>,
    pub bindings: Vec<VariableBinding>,
}

/// `BSBoneSwitchGeneratorBoneData`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneSwitchChild {
    pub generator: Option<NodeId>,
    /// The list in the graph. In the vanilla files it is a placeholder of
    /// one entry, and the child binds it to a property of the character.
    pub bone_weights: Option<Vec<f32>>,
    pub bindings: Vec<VariableBinding>,
}

/// `hkbClipGenerator::flags`.
pub mod clip_flags {
    /// The clip plays mirrored, left for right. Seen in the vanilla
    /// creature behaviors: every clip named "Mirrored" or "Mirror" has
    /// this bit, and the others with it play the other side's animation
    /// (`RightSlow` plays `Left`).
    pub const MIRROR: u8 = 0x4;
}

/// `hkbBlenderGenerator` flags.
pub mod blender_flags {
    pub const SYNC: u16 = 0x1;
    pub const SMOOTH_GENERATOR_WEIGHTS: u16 = 0x4;
    pub const DONT_DEACTIVATE_CHILDREN_WITH_ZERO_WEIGHTS: u16 = 0x8;
    pub const PARAMETRIC_BLEND: u16 = 0x10;
    pub const IS_PARAMETRIC_BLEND_CYCLIC: u16 = 0x20;
    pub const FORCE_DENSE_POSE: u16 = 0x40;
}

/// `hkbBlenderGenerator` (and `hkbPoseMatchingGenerator`).
#[derive(Debug, Clone, PartialEq)]
pub struct Blender {
    pub blend_parameter: f32,
    pub min_cyclic: f32,
    pub max_cyclic: f32,
    pub sync_master: i16,
    pub flags: u16,
    pub children: Vec<BlenderChild>,
}

/// A state machine transition (`hkbStateMachineTransitionInfo`).
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// Event that triggers it (`-1`: none).
    pub event: i32,
    pub to_state: i32,
    pub to_nested_state: i32,
    pub priority: i16,
    pub flags: u16,
    /// The expression of its condition, if any.
    pub condition: Option<String>,
    /// Blend duration of its transition effect (seconds), if any.
    pub blend: Option<f32>,
    /// What the effect does when the state it goes to is still playing
    /// (`hkbTransitionEffect::selfTransitionMode`, [`effect_self_transition`];
    /// 0 without an effect).
    pub self_transition: u8,
}

/// `hkbTransitionEffect::selfTransitionMode`. Names and values: the enum
/// `SelfTransitionMode` of HKX2Library (github.com/ret2end/HKX2Library,
/// `HKX2/Autogen/Enums`): `CONTINUE_IF_CYCLIC_BLEND_IF_ACYCLIC` 0,
/// `CONTINUE` 1, `RESET` 2, `BLEND` 3. The vanilla blending effects hold
/// all four and nothing else. It gives names only: what each does
/// ([`crate::graph`]) is read from the name. TODO(unverified).
pub mod effect_self_transition {
    /// The state goes on as it is.
    pub const CONTINUE: u8 = 1;
    /// The state starts over.
    pub const RESET: u8 = 2;
}

/// `hkbStateMachine::selfTransitionMode`. Names and values: the enum
/// `StateMachineSelfTransitionMode` of HKX2Library (`HKX2/Autogen/Enums`):
/// `NO_TRANSITION` 0, `TRANSITION_TO_START_STATE` 1,
/// `FORCE_TRANSITION_TO_START_STATE` 2 (each with the prefix
/// `SELF_TRANSITION_MODE_`). The vanilla machines hold these three and
/// nothing else (`1HM_AttackBehavior` and the creatures' `AttackBehavior`
/// hold 2). It gives names only: that
/// the mode applies to a machine entered again while it still plays
/// (fading out), and that the unforced one needs a transition from the
/// current state to the start state, are our readings of the names.
/// TODO(unverified).
pub mod machine_self_transition {
    pub const NO_TRANSITION: u8 = 0;
    /// To the start state, when a transition leads there from the current.
    pub const TO_START_STATE: u8 = 1;
    pub const FORCE_TO_START_STATE: u8 = 2;
}

/// `hkbStateMachineTransitionInfo::flags`.
pub mod transition_flags {
    pub const USE_TRIGGER_INTERVAL: u16 = 0x1;
    pub const USE_INITIATE_INTERVAL: u16 = 0x2;
    pub const UNINTERRUPTIBLE_WHILE_PLAYING: u16 = 0x4;
    pub const UNINTERRUPTIBLE_WHILE_DELAYED: u16 = 0x8;
    pub const DELAY_STATE_CHANGE: u16 = 0x10;
    pub const DISABLED: u16 = 0x20;
    pub const DISALLOW_RETURN_TO_PREVIOUS_STATE: u16 = 0x40;
    pub const DISALLOW_RANDOM_TRANSITION: u16 = 0x80;
    pub const DISABLE_CONDITION: u16 = 0x100;
    pub const ALLOW_SELF_TRANSITION_BY_TRANSITION_FROM_ANY_STATE: u16 = 0x200;
    pub const IS_GLOBAL_WILDCARD: u16 = 0x400;
    pub const IS_LOCAL_WILDCARD: u16 = 0x800;
    pub const FROM_NESTED_STATE_ID_IS_VALID: u16 = 0x1000;
    pub const TO_NESTED_STATE_ID_IS_VALID: u16 = 0x2000;
    pub const ABUT_AT_END_OF_FROM_GENERATOR: u16 = 0x4000;
}

/// `hkbStateMachineStateInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub id: i32,
    pub name: String,
    pub generator: Option<NodeId>,
    pub transitions: Vec<Transition>,
    pub enter_events: Vec<i32>,
    pub exit_events: Vec<i32>,
    /// The text some of those events carry (`hkbStringEventPayload`), by
    /// event: an `AnimObjLoad`'s names the `ANIO` to load.
    pub enter_payloads: Vec<(i32, String)>,
    pub exit_payloads: Vec<(i32, String)>,
    pub probability: f32,
    pub enable: bool,
}

/// `hkbStateMachine`.
#[derive(Debug, Clone, PartialEq)]
pub struct StateMachine {
    pub start_state: i32,
    pub states: Vec<State>,
    pub wildcard: Vec<Transition>,
    /// [`machine_self_transition`].
    pub self_transition: u8,
    /// `syncVariableIndex` of a machine in sync mode (`startStateMode` 1):
    /// the variable whose value is the state it starts in (see
    /// [`crate::graph`]).
    pub sync_variable: Option<i32>,
}

impl StateMachine {
    /// Index in [`StateMachine::states`] of the state `id`.
    pub fn state_index(&self, id: i32) -> Option<usize> {
        self.states.iter().position(|s| s.id == id)
    }
}

/// What a generator does.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    StateMachine(StateMachine),
    Clip(Clip),
    Blender(Blender),
    /// `hkbManualSelectorGenerator`.
    Selector {
        generators: Vec<Option<NodeId>>,
        selected: i8,
    },
    /// `hkbBehaviorReferenceGenerator`: the root of another behavior.
    Reference {
        behavior: String,
    },
    /// A generator that hands on another one (the Bethesda wrappers).
    Wrapper {
        generator: Option<NodeId>,
        /// What a `BSiStateTaggingGenerator` says of the actor while it
        /// plays; `None` for the other wrappers.
        tag: Option<StateTag>,
    },
    /// `BSBoneSwitchGenerator`: `generator` on every bone but those of
    /// its children's bone weights, where each child plays instead.
    BoneSwitch {
        generator: Option<NodeId>,
        children: Vec<BoneSwitchChild>,
    },
    /// `hkbModifierGenerator`: plays `generator`, running `modifier`
    /// while it is active.
    ModifierGenerator {
        modifier: Option<NodeId>,
        generator: Option<NodeId>,
    },
    /// A modifier the runtime runs.
    Modifier(Modifier),
    /// `BGSGamebryoSequenceGenerator`: the model's own sequence of this
    /// name plays while it is active.
    Sequence {
        sequence: String,
    },
    /// A generator class not read here.
    Other,
}

/// The state a `BSiStateTaggingGenerator` puts the actor in (its
/// `iStateToSetAs`), and its `iPriority` against the others playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateTag {
    pub state: i32,
    pub priority: i32,
}

/// How an `hkbEvaluateExpressionModifier` expression sends its event
/// (`hkbExpressionData::eventMode`). Names and values: the enum
/// `ExpressionEventMode` of HKX2Library (`HKX2/Autogen/Enums`):
/// `SEND_ONCE` 0, `SEND_ON_TRUE` 1, `SEND_ON_FALSE_TO_TRUE` 2,
/// `SEND_EVERY_FRAME_ONCE_TRUE` 3 (each with the prefix `EVENT_MODE_`).
/// The vanilla expressions hold these four and nothing else
/// (`layout_tests`). It gives names only: what each variant is said to do
/// below is read from its name. TODO(unverified). The runtime runs none of
/// these events yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventMode {
    /// The first time the expression holds.
    Once,
    /// Every update it holds.
    OnTrue,
    /// When it goes from false to true.
    OnFalseToTrue,
    /// Every update from the first time it holds.
    EveryFrameOnceTrue,
}

impl EventMode {
    fn from_raw(v: u8) -> EventMode {
        match v {
            1 => EventMode::OnTrue,
            2 => EventMode::OnFalseToTrue,
            3 => EventMode::EveryFrameOnceTrue,
            _ => EventMode::Once,
        }
    }
}

/// A modifier class the runtime runs; every one has an `enable` flag
/// (and, bound, a variable for it).
#[derive(Debug, Clone, PartialEq)]
pub struct Modifier {
    pub enable: bool,
    pub kind: ModifierKind,
}

/// What a [`Modifier`] does.
#[derive(Debug, Clone, PartialEq)]
pub enum ModifierKind {
    /// `hkbModifierList`: its modifiers in order.
    List { modifiers: Vec<Option<NodeId>> },
    /// `hkbEvaluateExpressionModifier`: expressions, `name = value`
    /// assignments to variables or `event if (condition)` events.
    Expressions {
        expressions: Vec<(String, EventMode)>,
    },
    /// `hkbEventDrivenModifier`: `modifier` runs from the activating
    /// event until the deactivating one.
    EventDriven {
        modifier: Option<NodeId>,
        activate: i32,
        deactivate: i32,
        active_by_default: bool,
    },
    /// `hkbDampingModifier`: `dampedValue` follows `rawValue` through a
    /// PID step per update.
    Damping {
        kp: f32,
        ki: f32,
        kd: f32,
        scalar: bool,
    },
    /// `BSIsActiveModifier`: its bound `bIsActive0..4` variables are set
    /// while it runs (the inverted ones are cleared).
    IsActive { invert: [bool; 5] },
    /// `BSInterpValueModifier`: `result` moves from `source` toward
    /// `target` by `gain`.
    Interp { source: f32, target: f32, gain: f32 },
    /// `BSEventOnDeactivateModifier`: raises `event` once it stops
    /// running.
    OnDeactivate { event: i32 },
}

/// One generator of a graph.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub class: String,
    pub name: String,
    pub bindings: Vec<VariableBinding>,
    pub kind: NodeKind,
}

impl Node {
    /// The variable bound to `member`, if any.
    pub fn binding(&self, member: &str) -> Option<&VariableBinding> {
        self.bindings
            .iter()
            .find(|b| !b.property && b.member == member)
    }
}

/// `hkbBehaviorGraph` with its data and generator tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BehaviorGraph {
    pub name: String,
    pub root: Option<NodeId>,
    pub variables: Vec<Variable>,
    pub events: Vec<String>,
    /// The names a binding to a character property indexes.
    pub character_properties: Vec<String>,
    pub nodes: Vec<Node>,
}

impl BehaviorGraph {
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    /// Index of the variable `name` (case-insensitive).
    pub fn variable(&self, name: &str) -> Option<usize> {
        self.variables
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name))
    }

    /// Id of the event `name` (case-insensitive).
    pub fn event(&self, name: &str) -> Option<i32> {
        self.events
            .iter()
            .position(|e| e.eq_ignore_ascii_case(name))
            .map(|i| i as i32)
    }

    /// The first node named `name` (case-insensitive).
    pub fn find(&self, name: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .position(|n| n.name.eq_ignore_ascii_case(name))
            .map(|i| i as NodeId)
    }

    /// The behaviors this graph references.
    pub fn references(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|n| match &n.kind {
            NodeKind::Reference { behavior } => Some(behavior.as_str()),
            _ => None,
        })
    }

    /// Reads the first `hkbBehaviorGraph` of a packfile.
    pub fn read(pf: &Packfile<'_>) -> Result<BehaviorGraph> {
        let at = pf
            .find("hkbBehaviorGraph")
            .ok_or(HkxError::Missing("hkbBehaviorGraph"))?;
        let mut g = BehaviorGraph {
            name: pf.string(field(at, 56)?).unwrap_or_default(),
            ..BehaviorGraph::default()
        };
        if let Some(data) = pf.ptr(field(at, 136)?) {
            read_graph_data(pf, data, &mut g)?;
        }
        let mut reader = GraphReader {
            pf,
            index: HashMap::new(),
            nodes: Vec::new(),
            queue: Vec::new(),
        };
        g.root = match pf.ptr(field(at, 128)?) {
            Some(r) => reader.id(r)?,
            None => None,
        };
        while let Some((id, offset)) = reader.queue.pop() {
            let node = reader.read_node(offset)?;
            reader.nodes[id as usize] = Some(node);
        }
        g.nodes = reader
            .nodes
            .into_iter()
            .map(|n| n.ok_or_else(|| HkxError::Malformed("unread generator".into())))
            .collect::<Result<_>>()?;
        Ok(g)
    }

    /// Parses `bytes` as a packfile and reads its graph.
    pub fn parse(bytes: &[u8]) -> Result<BehaviorGraph> {
        BehaviorGraph::read(&Packfile::parse(bytes)?)
    }
}

impl ProjectData {
    pub fn read(pf: &Packfile<'_>) -> Result<ProjectData> {
        let at = pf
            .find("hkbProjectData")
            .ok_or(HkxError::Missing("hkbProjectData"))?;
        let Some(strings) = pf.ptr(field(at, 32)?) else {
            return Ok(ProjectData::default());
        };
        Ok(ProjectData {
            characters: string_array(pf, field(strings, 48)?, "characterFilenames")?,
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<ProjectData> {
        ProjectData::read(&Packfile::parse(bytes)?)
    }
}

impl CharacterData {
    pub fn read(pf: &Packfile<'_>) -> Result<CharacterData> {
        let at = pf
            .find("hkbCharacterData")
            .ok_or(HkxError::Missing("hkbCharacterData"))?;
        let scale = pf.f32(field(at, 168)?, "scale")?;
        let strings = pf
            .ptr(field(at, 152)?)
            .ok_or(HkxError::Missing("hkbCharacterStringData"))?;
        Ok(CharacterData {
            name: pf.string(field(strings, 160)?).unwrap_or_default(),
            rig: pf.string(field(strings, 168)?).unwrap_or_default(),
            behavior: pf.string(field(strings, 184)?).unwrap_or_default(),
            animations: string_array(pf, field(strings, 48)?, "animationNames")?,
            scale,
            bone_weights: property_bone_weights(pf, at, strings)?,
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<CharacterData> {
        CharacterData::read(&Packfile::parse(bytes)?)
    }
}

/// The bone weight lists among the character properties of the
/// `hkbCharacterData` at `at` (of the pointer type, 5 of
/// `hkbVariableInfo`).
fn property_bone_weights(
    pf: &Packfile<'_>,
    at: u32,
    strings: u32,
) -> Result<Vec<(String, Vec<f32>)>> {
    let names = string_array(pf, field(strings, 80)?, "characterPropertyNames")?;
    let (infos, ninfo) = array(pf, field(at, 96)?, 6, "characterPropertyInfos")?;
    let Some(values) = pf.ptr(field(at, 128)?) else {
        return Ok(Vec::new());
    };
    let (words, nwords) = array(pf, field(values, 16)?, 4, "wordVariableValues")?;
    let (variants, nvariants) = array(pf, field(values, 48)?, PTR, "variantVariableValues")?;
    let mut out = Vec::new();
    for (i, name) in (0..ninfo.min(nwords).min(MAX_PROPERTIES)).zip(names) {
        if pf.u8(field(infos, 6 * i + 4)?, "type")? != 5 {
            continue;
        }
        let word = pf.u32(field(words, 4 * i)?, "wordVariableValues")?;
        if word >= nvariants {
            continue;
        }
        let Some(value) = pf.ptr(field(variants, word * PTR as u32)?) else {
            continue;
        };
        if pf.class_at(value) != Some("hkbBoneWeightArray") {
            continue;
        }
        let (start, n) = array(pf, field(value, 48)?, 4, "boneWeights")?;
        // Properties may share a list: a bound on what one may hold.
        let weights = (0..n.min(MAX_BONES))
            .map(|i| pf.f32(field(start, 4 * i)?, "boneWeights"))
            .collect::<Result<_>>()?;
        out.push((name, weights));
    }
    Ok(out)
}

/// `(start, count)` of an array, with the element count capped.
fn array(pf: &Packfile<'_>, at: u32, elem: usize, what: &'static str) -> Result<(u32, u32)> {
    let (start, n) = pf.array(at, elem, what)?;
    if n > MAX_ARRAY {
        return Err(HkxError::BadArray {
            what,
            offset: at,
            count: n,
        });
    }
    Ok((start, n))
}

fn f32_array(pf: &Packfile<'_>, at: u32, what: &'static str) -> Result<Vec<f32>> {
    let (start, n) = array(pf, at, 4, what)?;
    (0..n).map(|i| pf.f32(field(start, 4 * i)?, what)).collect()
}

fn string_array(pf: &Packfile<'_>, at: u32, what: &'static str) -> Result<Vec<String>> {
    let (start, n) = array(pf, at, PTR, what)?;
    (0..n)
        .map(|i| Ok(pf.string(field(start, i * PTR as u32)?).unwrap_or_default()))
        .collect()
}

fn read_graph_data(pf: &Packfile<'_>, data: u32, g: &mut BehaviorGraph) -> Result<()> {
    let (infos, ninfo) = array(pf, field(data, 32)?, 6, "variableInfos")?;
    let mut words = Vec::new();
    if let Some(values) = pf.ptr(field(data, 112)?) {
        let (start, n) = array(pf, field(values, 16)?, 4, "wordVariableValues")?;
        words = (0..n)
            .map(|i| pf.u32(field(start, 4 * i)?, "wordVariableValues"))
            .collect::<Result<_>>()?;
    }
    let (mut names, mut events) = (Vec::new(), Vec::new());
    if let Some(strings) = pf.ptr(field(data, 120)?) {
        events = string_array(pf, field(strings, 16)?, "eventNames")?;
        names = string_array(pf, field(strings, 48)?, "variableNames")?;
        g.character_properties = string_array(pf, field(strings, 64)?, "characterPropertyNames")?;
    }
    g.events = events;
    g.variables = (0..ninfo)
        .map(|i| {
            let kind = VariableType::from_raw(pf.u8(field(infos, 6 * i + 4)?, "type")? as i8);
            let word = words.get(i as usize).copied().unwrap_or(0);
            Ok(Variable {
                name: names.get(i as usize).cloned().unwrap_or_default(),
                kind,
                initial: if kind.is_real() {
                    f32::from_bits(word)
                } else {
                    word as i32 as f32
                },
            })
        })
        .collect::<Result<_>>()?;
    Ok(())
}

struct GraphReader<'p, 'a> {
    pf: &'p Packfile<'a>,
    index: HashMap<u32, NodeId>,
    nodes: Vec<Option<Node>>,
    /// Generators found but not read yet.
    queue: Vec<(NodeId, u32)>,
}

impl GraphReader<'_, '_> {
    /// The id of the generator at `offset`, queued for reading the first
    /// time it is seen.
    fn id(&mut self, offset: u32) -> Result<Option<NodeId>> {
        if let Some(&id) = self.index.get(&offset) {
            return Ok(Some(id));
        }
        if self.pf.class_at(offset).is_none() {
            return Ok(None);
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(HkxError::Malformed(format!(
                "more than {MAX_NODES} generators"
            )));
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.push(None);
        self.index.insert(offset, id);
        self.queue.push((id, offset));
        Ok(Some(id))
    }

    /// The generator the pointer at `at` points to.
    fn child(&mut self, at: u32) -> Result<Option<NodeId>> {
        match self.pf.ptr(at) {
            Some(p) => self.id(p),
            None => Ok(None),
        }
    }

    fn read_node(&mut self, at: u32) -> Result<Node> {
        let pf = self.pf;
        let class = pf.class_at(at).unwrap_or("").to_owned();
        let name = pf.string(field(at, 56)?).unwrap_or_default();
        let bindings = bindings(pf, at)?;
        let kind = match class.as_str() {
            "hkbStateMachine" => NodeKind::StateMachine(self.state_machine(at)?),
            "hkbClipGenerator" => NodeKind::Clip(clip(pf, at)?),
            "hkbBlenderGenerator" | "hkbPoseMatchingGenerator" => {
                NodeKind::Blender(self.blender(at)?)
            }
            "hkbManualSelectorGenerator" => {
                let (start, n) = array(pf, field(at, 72)?, PTR, "generators")?;
                let generators = (0..n)
                    .map(|i| self.child(field(start, i * PTR as u32)?))
                    .collect::<Result<_>>()?;
                NodeKind::Selector {
                    generators,
                    selected: pf.u8(field(at, 88)?, "selectedGeneratorIndex")? as i8,
                }
            }
            "hkbBehaviorReferenceGenerator" => NodeKind::Reference {
                behavior: pf.string(field(at, 72)?).unwrap_or_default(),
            },
            "hkbModifierGenerator" => NodeKind::ModifierGenerator {
                modifier: self.child(field(at, 72)?)?,
                generator: self.child(field(at, 80)?)?,
            },
            "hkbModifierList"
            | "hkbEvaluateExpressionModifier"
            | "hkbEventDrivenModifier"
            | "hkbDampingModifier"
            | "BSIsActiveModifier"
            | "BSInterpValueModifier"
            | "BSEventOnDeactivateModifier" => NodeKind::Modifier(self.modifier(&class, at)?),
            "BSiStateTaggingGenerator" => NodeKind::Wrapper {
                generator: self.child(field(at, 80)?)?,
                tag: Some(StateTag {
                    state: pf.i32(field(at, 88)?, "iStateToSetAs")?,
                    priority: pf.i32(field(at, 92)?, "iPriority")?,
                }),
            },
            "BSCyclicBlendTransitionGenerator"
            | "BSSynchronizedClipGenerator"
            | "BSOffsetAnimationGenerator" => NodeKind::Wrapper {
                generator: self.child(field(at, 80)?)?,
                tag: None,
            },
            "BSBoneSwitchGenerator" => NodeKind::BoneSwitch {
                generator: self.child(field(at, 80)?)?,
                children: self.bone_switch_children(at)?,
            },
            "BGSGamebryoSequenceGenerator" => NodeKind::Sequence {
                sequence: pf.string(field(at, 72)?).unwrap_or_default(),
            },
            _ => NodeKind::Other,
        };
        Ok(Node {
            class,
            name,
            bindings,
            kind,
        })
    }

    fn bone_switch_children(&mut self, at: u32) -> Result<Vec<BoneSwitchChild>> {
        let pf = self.pf;
        let (start, n) = array(pf, field(at, 88)?, PTR, "ChildrenA")?;
        let mut children = Vec::new();
        for i in 0..n.min(MAX_SWITCH_CHILDREN) {
            let Some(c) = pf.ptr(field(start, i * PTR as u32)?) else {
                continue;
            };
            children.push(BoneSwitchChild {
                generator: self.child(field(c, 48)?)?,
                bone_weights: bone_weight_array(pf, field(c, 56)?)?,
                bindings: bindings(pf, c)?,
            });
        }
        Ok(children)
    }

    fn modifier(&mut self, class: &str, at: u32) -> Result<Modifier> {
        let pf = self.pf;
        let kind = match class {
            "hkbModifierList" => {
                let (start, n) = array(pf, field(at, 80)?, PTR, "modifiers")?;
                ModifierKind::List {
                    modifiers: (0..n)
                        .map(|i| self.child(field(start, i * PTR as u32)?))
                        .collect::<Result<_>>()?,
                }
            }
            "hkbEvaluateExpressionModifier" => {
                let mut expressions = Vec::new();
                if let Some(set) = pf.ptr(field(at, 80)?) {
                    let (start, n) = array(pf, field(set, 16)?, 24, "expressionsData")?;
                    for i in 0..n {
                        let e = field(start, 24 * i)?;
                        expressions.push((
                            pf.string(e).unwrap_or_default(),
                            EventMode::from_raw(pf.u8(field(e, 16)?, "eventMode")?),
                        ));
                    }
                }
                ModifierKind::Expressions { expressions }
            }
            "hkbEventDrivenModifier" => ModifierKind::EventDriven {
                modifier: self.child(field(at, 80)?)?,
                activate: pf.i32(field(at, 88)?, "activateOnEventId")?,
                deactivate: pf.i32(field(at, 92)?, "deactivateOnEventId")?,
                active_by_default: pf.u8(field(at, 96)?, "activeByDefault")? != 0,
            },
            "hkbDampingModifier" => ModifierKind::Damping {
                kp: pf.f32(field(at, 80)?, "kP")?,
                ki: pf.f32(field(at, 84)?, "kI")?,
                kd: pf.f32(field(at, 88)?, "kD")?,
                scalar: pf.u8(field(at, 92)?, "enableScalarDamping")? != 0,
            },
            "BSIsActiveModifier" => {
                let mut invert = [false; 5];
                for (i, v) in invert.iter_mut().enumerate() {
                    *v = pf.u8(field(at, 81 + 2 * i as u32)?, "bInvertActive")? != 0;
                }
                ModifierKind::IsActive { invert }
            }
            "BSEventOnDeactivateModifier" => ModifierKind::OnDeactivate {
                event: pf.i32(field(at, 80)?, "event.id")?,
            },
            _ => ModifierKind::Interp {
                source: pf.f32(field(at, 80)?, "source")?,
                target: pf.f32(field(at, 84)?, "target")?,
                gain: pf.f32(field(at, 92)?, "gain")?,
            },
        };
        Ok(Modifier {
            enable: pf.u8(field(at, 72)?, "enable")? != 0,
            kind,
        })
    }

    fn state_machine(&mut self, at: u32) -> Result<StateMachine> {
        let pf = self.pf;
        let start_state = pf.i32(field(at, 104)?, "startStateId")?;
        let (start, n) = array(pf, field(at, 144)?, PTR, "states")?;
        let mut states = Vec::with_capacity(n as usize);
        for i in 0..n {
            let slot = field(start, i * PTR as u32)?;
            let Some(s) = pf.ptr(slot) else {
                continue;
            };
            states.push(State {
                id: pf.i32(field(s, 104)?, "stateId")?,
                name: pf.string(field(s, 96)?).unwrap_or_default(),
                generator: self.child(field(s, 88)?)?,
                transitions: transitions(pf, pf.ptr(field(s, 80)?))?,
                enter_events: event_ids(pf, pf.ptr(field(s, 64)?))?,
                exit_events: event_ids(pf, pf.ptr(field(s, 72)?))?,
                enter_payloads: event_payloads(pf, pf.ptr(field(s, 64)?))?,
                exit_payloads: event_payloads(pf, pf.ptr(field(s, 72)?))?,
                probability: pf.f32(field(s, 108)?, "probability")?,
                enable: pf.u8(field(s, 112)?, "enable")? != 0,
            });
        }
        // `START_STATE_MODE_SYNC` (HKX2Library's `StartStateMode`).
        let sync = pf.u8(field(at, 134)?, "startStateMode")? == 1;
        let variable = pf.i32(field(at, 124)?, "syncVariableIndex")?;
        Ok(StateMachine {
            sync_variable: (sync && variable >= 0).then_some(variable),
            start_state,
            states,
            wildcard: transitions(pf, pf.ptr(field(at, 160)?))?,
            self_transition: pf.u8(field(at, 135)?, "selfTransitionMode")?,
        })
    }

    fn blender(&mut self, at: u32) -> Result<Blender> {
        let pf = self.pf;
        let (start, n) = array(pf, field(at, 96)?, PTR, "children")?;
        let mut children = Vec::with_capacity(n as usize);
        for i in 0..n {
            let Some(c) = pf.ptr(field(start, i * PTR as u32)?) else {
                continue;
            };
            children.push(BlenderChild {
                generator: self.child(field(c, 48)?)?,
                weight: pf.f32(field(c, 64)?, "weight")?,
                world_from_model_weight: pf.f32(field(c, 68)?, "worldFromModelWeight")?,
                bone_weights: bone_weight_array(pf, field(c, 56)?)?,
                bindings: bindings(pf, c)?,
            });
        }
        Ok(Blender {
            blend_parameter: pf.f32(field(at, 76)?, "blendParameter")?,
            min_cyclic: pf.f32(field(at, 80)?, "minCyclicBlendParameter")?,
            max_cyclic: pf.f32(field(at, 84)?, "maxCyclicBlendParameter")?,
            sync_master: pf.i16(field(at, 88)?, "indexOfSyncMasterChild")?,
            flags: pf.i16(field(at, 90)?, "flags")? as u16,
            children,
        })
    }
}

/// The `hkbBoneWeightArray` the pointer at `at` points to.
fn bone_weight_array(pf: &Packfile<'_>, at: u32) -> Result<Option<Vec<f32>>> {
    let Some(bw) = pf.ptr(at) else {
        return Ok(None);
    };
    let weights = f32_array(pf, field(bw, 48)?, "boneWeights")?;
    Ok(Some(weights))
}

fn bindings(pf: &Packfile<'_>, at: u32) -> Result<Vec<VariableBinding>> {
    let Some(set) = pf.ptr(field(at, 16)?) else {
        return Ok(Vec::new());
    };
    let (start, n) = array(pf, field(set, 16)?, 40, "bindings")?;
    (0..n)
        .map(|i| {
            let b = field(start, 40 * i)?;
            Ok(VariableBinding {
                member: pf.string(b).unwrap_or_default(),
                variable: pf.i32(field(b, 28)?, "variableIndex")?,
                bit: pf.u8(field(b, 32)?, "bitIndex")? as i8,
                property: pf.u8(field(b, 33)?, "bindingType")? == 1,
            })
        })
        .collect()
}

fn clip(pf: &Packfile<'_>, at: u32) -> Result<Clip> {
    let mode = match pf.u8(field(at, 114)?, "mode")? {
        0 => ClipMode::SinglePlay,
        1 => ClipMode::Looping,
        2 => ClipMode::UserControlled,
        3 => ClipMode::PingPong,
        _ => ClipMode::Count,
    };
    let mut triggers = Vec::new();
    let mut payloads = Vec::new();
    if let Some(t) = pf.ptr(field(at, 80)?) {
        let (start, n) = array(pf, field(t, 16)?, 32, "triggers")?;
        for i in 0..n {
            let e = field(start, 32 * i)?;
            if let Some(text) = payload(pf, field(e, 16)?)? {
                payloads.push((i as usize, text));
            }
            triggers.push(ClipTrigger {
                local_time: pf.f32(e, "localTime")?,
                event: pf.i32(field(e, 8)?, "event")?,
                relative_to_end: pf.u8(field(e, 24)?, "relativeToEndOfClip")? != 0,
            });
        }
    }
    Ok(Clip {
        animation: pf.string(field(at, 72)?).unwrap_or_default(),
        mode,
        playback_speed: pf.f32(field(at, 100)?, "playbackSpeed")?,
        crop_start: pf.f32(field(at, 88)?, "cropStartAmountLocalTime")?,
        crop_end: pf.f32(field(at, 92)?, "cropEndAmountLocalTime")?,
        start_time: pf.f32(field(at, 96)?, "startTime")?,
        enforced_duration: pf.f32(field(at, 104)?, "enforcedDuration")?,
        time_fraction: pf.f32(field(at, 108)?, "userControlledTimeFraction")?,
        flags: pf.u8(field(at, 115)?, "flags")?,
        triggers,
        payloads,
    })
}

fn transitions(pf: &Packfile<'_>, at: Option<u32>) -> Result<Vec<Transition>> {
    let Some(at) = at else {
        return Ok(Vec::new());
    };
    let (start, n) = array(pf, field(at, 16)?, 72, "transitions")?;
    (0..n)
        .map(|i| {
            let t = field(start, 72 * i)?;
            let condition = pf
                .ptr(field(t, 40)?)
                .and_then(|c| pf.string(field(c, 16).ok()?));
            let (blend, self_transition) = match pf.ptr(field(t, 32)?) {
                Some(e) if pf.class_at(e) == Some("hkbBlendingTransitionEffect") => (
                    Some(pf.f32(field(e, 80)?, "duration")?),
                    pf.u8(field(e, 72)?, "selfTransitionMode")?,
                ),
                _ => (None, 0),
            };
            Ok(Transition {
                event: pf.i32(field(t, 48)?, "eventId")?,
                to_state: pf.i32(field(t, 52)?, "toStateId")?,
                to_nested_state: pf.i32(field(t, 60)?, "toNestedStateId")?,
                priority: pf.i16(field(t, 64)?, "priority")?,
                flags: pf.i16(field(t, 66)?, "flags")? as u16,
                condition,
                blend,
                self_transition,
            })
        })
        .collect()
}

fn event_ids(pf: &Packfile<'_>, at: Option<u32>) -> Result<Vec<i32>> {
    let Some(at) = at else {
        return Ok(Vec::new());
    };
    let (start, n) = array(pf, field(at, 16)?, 16, "events")?;
    (0..n)
        .map(|i| pf.i32(field(start, 16 * i)?, "event id"))
        .collect()
}

/// The text behind an event's payload pointer at `at`, when it is an
/// `hkbStringEventPayload`; one longer than [`MAX_PAYLOAD`] is not read.
fn payload(pf: &Packfile<'_>, at: u32) -> Result<Option<String>> {
    let Some(p) = pf.ptr(at) else {
        return Ok(None);
    };
    if pf.class_at(p) != Some("hkbStringEventPayload") {
        return Ok(None);
    }
    Ok(pf
        .string(field(p, 16)?)
        .filter(|s| !s.is_empty() && s.len() <= MAX_PAYLOAD))
}

/// The payloads of an event array's events, by event.
fn event_payloads(pf: &Packfile<'_>, at: Option<u32>) -> Result<Vec<(i32, String)>> {
    let Some(at) = at else {
        return Ok(Vec::new());
    };
    let (start, n) = array(pf, field(at, 16)?, 16, "events")?;
    let mut out = Vec::new();
    for i in 0..n {
        let e = field(start, 16 * i)?;
        if let Some(text) = payload(pf, field(e, 8)?)? {
            out.push((pf.i32(e, "event id")?, text));
        }
    }
    Ok(out)
}
