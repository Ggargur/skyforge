//! Running a behavior project: which clips an actor plays, at what time
//! and weight.
//!
//! A [`Project`] is the static part, shared by every actor of a project:
//! its character, its behavior graphs (the root behavior and every graph
//! a [`NodeKind::Reference`] reaches), one table of variables and one of
//! events for all of them (graphs share a variable or event by name, the
//! way the root behavior hands its variables to the graphs it
//! references), each clip's animation (an index into
//! [`CharacterData::animations`]) and length.
//!
//! An [`Instance`] is one actor's state: variable values, the current
//! state of each active state machine, clip times. [`Instance::update`]
//! walks the active generators from the root and returns the clips to
//! blend ([`ClipSample`]):
//!
//! * **State machines** start in their start state (`startStateId`, the
//!   sneak's variable for some machines in sync with it ([`SNEAK_SYNC`]), or
//!   the variable bound to it, or the nested state a transition into
//!   their parent asked for). Events sent since the last update are
//!   offered to each active state machine, parents first: the current
//!   state's transitions, then the wildcard transitions, in order; the
//!   first whose event matches and whose condition (an expression over
//!   the variables, [`Expr`]) holds is taken. A transition with a
//!   blending effect fades the old state out over its duration. Entering
//!   a state sends its enter events, leaving it its exit events (next
//!   update). A state machine just activated sees no events this update.
//! * **Clips** advance by `dt` times their playback speed from their
//!   start time; looping clips wrap, single-play clips hold their last
//!   frame. A clip's triggers send their event when its time passes
//!   them. Under a synchronised blender only the child with the most
//!   weight raises the events it shares with the others, and a clip that
//!   joins the cycle raises only what the cycle passes from then on
//!   (both TODO(unverified): this engine's rules; no source read here says
//!   how the original times the events of synchronised children).
//! * **Blenders**: a parametric blender places its children on the
//!   parameter axis at their weights and blends the two around the
//!   parameter (cyclic ones wrap between the cyclic bounds); others
//!   blend children by weight. A synchronised blender plays its children
//!   at one shared phase, advancing at the weighted mean of their cycle
//!   rates (a walk and a run blended keep their feet in step). The rate,
//!   not the length, is averaged: the human speed blends place the same
//!   walk at a tenth of its speed and playback rate for slow walking, so
//!   that the pace follows the speed between the two (unverified against
//!   the original; it is what makes the feet match the ground).
//! * **Bone weights**: a blender's child that blends only some bones
//!   (`boneWeights`: a creature's idle is a body clip with a head and a
//!   tail layer over it) keeps its weight, and its clips carry its bone
//!   weights ([`ClipSample::mask`], [`Project::bone_weights`]); one under
//!   another such child carries the product of both. Whoever poses the
//!   rig blends each bone over the clips that weigh it.
//! * **Bone switches** (`BSBoneSwitchGenerator`) play their default
//!   generator and each child at once, the child on the bones of its
//!   list and the default on the others, by the same bone weights as a
//!   blender's layer. The list is the character's property the child
//!   binds; blenders' children bind theirs the same way. Both halves run:
//!   state machines, events (one that two of them raise in an update is
//!   sent once) and triggers. A synchronised blender measures a switch by
//!   its default generator.
//! * **Modifiers**: a modifier generator runs its modifier while its
//!   generator is active, after the walk, so the variables a modifier
//!   writes are read by the next update (TODO(unverified): the order in the
//!   original; no source read here gives it). Run: `hkbModifierList` (in order),
//!   `hkbEventDrivenModifier` (between its activating and deactivating
//!   events), `hkbEvaluateExpressionModifier`'s assignments
//!   (`turnSpeedMult = fabs(TurnDelta/90)`, `iState = ...`;
//!   [`Assignment`]), `hkbDampingModifier` (`TurnDeltaDamped`,
//!   `SpeedDamped`), `BSInterpValueModifier` and `BSIsActiveModifier`
//!   (the `bIsActive0..4` variables while it runs) and
//!   `BSEventOnDeactivateModifier` (its event once it no longer runs, but
//!   not while another with the same event does). These are the
//!   modifiers the vanilla graphs use most (117 behavior files: 663 lists,
//!   647 `BSIsActiveModifier`, 444 expression evaluators, 154 event-driven
//!   modifiers, 119 `BSLookAtModifier`, 36 interpolators, 30 dampers; the
//!   others are foot IK, ragdoll and event modifiers). A clip's
//!   `playbackSpeed` is its bound variable's when it has one
//!   (`weaponSpeedMult`, `turnSpeedMult`, `walkBackSpeedMult`).
//!   `TimeStep` and `TimeDelta` hold the update's seconds.
//! * **Selectors** play the generator their (bound) index picks;
//!   **references** play the other graph's root; **wrappers** their
//!   generator (`BSCyclicBlendTransitionGenerator` passes its bound
//!   `fBlendParameter` to its blender).
//!
//! Not done (unverified simplifications): the other modifiers (foot IK,
//! look-at, ragdoll, `BSSpeedSamplerModifier`, offsets, the event
//! modifiers) and the events of expressions (`event if (condition)`: the
//! host sends the events it owns, and the variables the game provides
//! such as `IsAttacking` are not all set), the exact PID step of the
//! damper and the event modes of the expressions, transition
//! intervals and delays, `isActive` bindings, character properties,
//! ragdoll and the Bethesda generators' own behaviour beyond handing on
//! their generator.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::animdata::Motion;
use crate::behavior::{
    BehaviorGraph, Blender, CharacterData, Clip, ClipMode, ModifierKind, Node, NodeId, NodeKind,
    ProjectData, StateMachine, StateTag, Transition, VariableBinding, VariableType, blender_flags,
    clip_flags, effect_self_transition, machine_self_transition, transition_flags,
};
use crate::classes::AnimationContainer;
use crate::error::{HkxError, Result};

/// Clips returned by one update at most (the heaviest are kept). A pose
/// under a bone switch or bone-weighted layers comes as a sample for each
/// list of bones: the vanilla human graph reaches 16 walking under a guard
/// or changing states (seen in the player's graph with a sword and shield).
pub const MAX_CLIPS: usize = 32;
/// Generators walked per update at most (a guard against cycles).
const MAX_VISITS: usize = 4096;
/// Nesting of generators walked at most.
const MAX_DEPTH: usize = 96;
/// Bone weights interned for nested blenders' products at most (floats:
/// a guard against a graph of many large nested bone weights).
const MAX_NESTED_FLOATS: usize = 1 << 20;
/// Bones a bone switch's default weights cover: more than any vanilla rig
/// has.
const SWITCH_BONES: usize = 256;
/// Children below this weight are not played.
const MIN_WEIGHT: f32 = 1e-3;
/// Sync leaders' and followers' events held in one update at most (each).
const MAX_SYNC_EVENTS: usize = 1024;
/// Event texts one update carries at most.
const MAX_PAYLOADS: usize = 64;
/// Length assumed for a clip whose length is unknown (seconds).
const UNKNOWN_LENGTH: f32 = 1.0;
/// Nodes one synchronised blender may look at to measure its cycle.
const MAX_CYCLE_VISITS: usize = 256;
/// Expressions of one expression modifier that are read.
const MAX_EXPRESSIONS: usize = 256;
/// Modifiers one update runs at most.
const MAX_MODIFIERS: usize = 1024;
/// Updates a second a `BSInterpValueModifier`'s gain is taken to be for.
const INTERP_RATE: f32 = 60.0;

/// The members `BSIsActiveModifier` sets.
const IS_ACTIVE_MEMBERS: [&str; 5] = [
    "bIsActive0",
    "bIsActive1",
    "bIsActive2",
    "bIsActive3",
    "bIsActive4",
];
/// Bound on a damping modifier's integral term.
const MAX_PID_SUM: f32 = 1.0e6;
/// Fastest a bound clip plays (times its authored speed).
const MAX_PLAYBACK_SPEED: f32 = 16.0;

/// The weight of `bone` in a list of bone weights
/// (`hkbBoneWeightArray`): a bone past the list's end weighs 1.
///
/// This is a reading of the game's data, not a documented rule. The human
/// skeleton has 99 bones, the fingers of the right hand being 82 to 96.
/// `MRh_Equip_TorchBlend` and `MRhOnlyForceEquip` (`0_master.hkx`) blend
/// a list of 82 weights (body and right arm) with one of 99 with only the
/// left arm on: at 0 past the end nothing would move the right hand's
/// fingers. `Bow_AttackUpperLowerBody1stPBlend` (`1hm_behavior.hkx`)
/// gives the bow the list `[0]`, and in
/// `Magic_1stP_UpperBodyRHandBlend` (`magicbehavior.hkx`) every child has
/// one to four zeros: at 0 past the end these blends would move no bone at
/// all.
///
/// A child may bind its list to a property of the character instead
/// (`spBoneWeight`, `boneWeights`): a rider's `SaddleOffsetBlend` then takes a human's
/// 99 zeros, not the horse's 53 weights of its graph.
pub fn bone_weight(weights: &[f32], bone: usize) -> f32 {
    weights.get(bone).copied().unwrap_or(1.0)
}

/// A clip to blend: an animation of the character at a time and weight.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClipSample {
    /// Index into [`CharacterData::animations`].
    pub animation: u32,
    /// Local time in the animation (seconds).
    pub time: f32,
    /// Weight among the samples that are poses, those summing to 1; an
    /// additive clip's ([`Project::is_additive`]) is against the same
    /// total, outside that sum (it is applied at
    /// [`raw_weight`](Self::raw_weight)).
    pub weight: f32,
    /// The weight before the blenders above scaled their children down
    /// to a total of 1 (not normalised among the samples): what an
    /// additive animation (binding blend hint) is applied at, as it takes
    /// no share of the normal blend. TODO(unverified): that Havok's
    /// blender leaves the additive children out of the normalisation.
    pub raw_weight: f32,
    /// The bones it blends ([`Project::bone_weights`]); `None`: all of
    /// them at full weight.
    pub mask: Option<u32>,
    /// Under a blender whose parameter is the actor's own speed
    /// ([`OWN_SPEED_VARIABLES`]): the clip's speed follows the actor's, so
    /// its root motion must not move the actor.
    pub paced: bool,
    /// Played mirrored ([`clip_flags::MIRROR`]): its root motion goes the
    /// other way sideways.
    pub mirrored: bool,
}

/// The variables that hold the actor's own horizontal speed, that movement
/// blends are placed by.
pub const OWN_SPEED_VARIABLES: [&str; 5] = [
    "Speed",
    "SpeedSampled",
    "SpeedDamped",
    "SampledSpeed",
    "HorseSpeedSampled",
];

/// A variable of a [`Project`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectVariable {
    pub name: String,
    pub initial: f32,
    /// How an expression's value is stored: integers truncate, booleans
    /// are 0 or 1.
    pub kind: VariableType,
}

/// A parsed condition expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f32),
    /// A project variable.
    Var(u16),
    /// A name no graph defines (reads 0).
    Unknown,
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    /// A function of the expression language ([`Func`]).
    Call(Func, Vec<Expr>),
}

/// The functions expressions call (the ones the vanilla graphs use:
/// `fabs`, `clamp`, `cond`, `max`, `min`, `sind`, `cos`; the others are
/// the obvious companions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Abs,
    Min,
    Max,
    Clamp,
    /// `cond(c, a, b)`: `a` when `c` is not 0, else `b`.
    Cond,
    Sin,
    Cos,
    Tan,
    /// Sine and cosine of degrees.
    Sind,
    Cosd,
    Sqrt,
    Floor,
    Ceil,
}

impl Func {
    fn named(name: &str) -> Option<(Func, usize)> {
        Some(match name.to_ascii_lowercase().as_str() {
            "fabs" | "abs" => (Func::Abs, 1),
            "min" => (Func::Min, 2),
            "max" => (Func::Max, 2),
            "clamp" => (Func::Clamp, 3),
            "cond" => (Func::Cond, 3),
            "sin" => (Func::Sin, 1),
            "cos" => (Func::Cos, 1),
            "tan" => (Func::Tan, 1),
            "sind" => (Func::Sind, 1),
            "cosd" => (Func::Cosd, 1),
            "sqrt" => (Func::Sqrt, 1),
            "floor" => (Func::Floor, 1),
            "ceil" => (Func::Ceil, 1),
            _ => return None,
        })
    }

    fn apply(self, a: &[f32]) -> f32 {
        let x = a.first().copied().unwrap_or(0.0);
        let y = a.get(1).copied().unwrap_or(0.0);
        let z = a.get(2).copied().unwrap_or(0.0);
        match self {
            Func::Abs => x.abs(),
            Func::Min => x.min(y),
            Func::Max => x.max(y),
            // A reversed range gives its lower bound (no panic).
            Func::Clamp => x.max(y).min(z.max(y)),
            Func::Cond => {
                if x != 0.0 {
                    y
                } else {
                    z
                }
            }
            Func::Sin => x.sin(),
            Func::Cos => x.cos(),
            Func::Tan => x.tan(),
            Func::Sind => x.to_radians().sin(),
            Func::Cosd => x.to_radians().cos(),
            Func::Sqrt => x.max(0.0).sqrt(),
            Func::Floor => x.floor(),
            Func::Ceil => x.ceil(),
        }
    }
}

/// `name = expression`: an assignment of an expression modifier.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    /// The assigned variable.
    pub var: u16,
    pub expr: Expr,
}

impl Assignment {
    /// Parses `name = expression` (a single `=`; `==` and the other
    /// comparisons do not count) with `var` resolving names; `None` for
    /// text that is no assignment to a known variable, such as the event
    /// form `event if (condition)`.
    pub fn parse(text: &str, var: &dyn Fn(&str) -> Option<u16>) -> Option<Assignment> {
        let b = text.as_bytes();
        let at = (0..b.len()).find(|&i| {
            b[i] == b'='
                && b.get(i + 1) != Some(&b'=')
                && !(i > 0 && matches!(b[i - 1], b'=' | b'<' | b'>' | b'!'))
        })?;
        let name = text[..at].trim();
        // A variable's name may start with a digit (`1stPRot`).
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let var_id = var(name)?;
        let expr = Expr::parse(&text[at + 1..], var)?;
        Some(Assignment { var: var_id, expr })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

impl Expr {
    /// Parses `text` (identifiers, numbers, parentheses and the operators
    /// `! - && || == != < <= > >= + - * /`), resolving names with `var`;
    /// `None` for text that does not parse.
    pub fn parse(text: &str, var: &dyn Fn(&str) -> Option<u16>) -> Option<Expr> {
        let tokens = tokenize(text)?;
        let mut p = Parser {
            tokens: &tokens,
            at: 0,
            var,
        };
        let e = p.or()?;
        (p.at == tokens.len()).then_some(e)
    }

    pub fn eval(&self, vars: &[f32]) -> f32 {
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        match self {
            Expr::Number(n) => *n,
            Expr::Var(v) => vars.get(usize::from(*v)).copied().unwrap_or(0.0),
            Expr::Unknown => 0.0,
            Expr::Not(e) => b(e.eval(vars) == 0.0),
            Expr::Neg(e) => -e.eval(vars),
            Expr::Call(f, args) => {
                let mut a = [0.0f32; 3];
                for (slot, e) in a.iter_mut().zip(args) {
                    *slot = e.eval(vars);
                }
                f.apply(&a)
            }
            Expr::Bin(op, l, r) => {
                let x = l.eval(vars);
                match op {
                    Op::Or => b(x != 0.0 || r.eval(vars) != 0.0),
                    Op::And => b(x != 0.0 && r.eval(vars) != 0.0),
                    _ => {
                        let y = r.eval(vars);
                        match op {
                            Op::Eq => b(x == y),
                            Op::Ne => b(x != y),
                            Op::Lt => b(x < y),
                            Op::Le => b(x <= y),
                            Op::Gt => b(x > y),
                            Op::Ge => b(x >= y),
                            Op::Add => x + y,
                            Op::Sub => x - y,
                            Op::Mul => x * y,
                            Op::Div if y != 0.0 => x / y,
                            Op::Mod if y != 0.0 => x % y,
                            _ => 0.0,
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f32),
    Ident(String),
    Sym(&'static str),
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    const SYMS: [&str; 18] = [
        "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "(", ")", "+", "-", "*", "/", "%", ",",
        "=",
    ];
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == b'.' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            out.push(Token::Num(text[start..i].parse().ok()?));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token::Ident(text[start..i].to_owned()));
        } else {
            let s = SYMS.iter().find(|s| text[i..].starts_with(**s))?;
            // A lone `=` compares like `==`.
            out.push(Token::Sym(if *s == "=" { "==" } else { s }));
            i += s.len();
        }
        if out.len() > 256 {
            return None;
        }
    }
    Some(out)
}

struct Parser<'t, 'v> {
    tokens: &'t [Token],
    at: usize,
    var: &'v dyn Fn(&str) -> Option<u16>,
}

impl Parser<'_, '_> {
    fn eat(&mut self, s: &str) -> bool {
        if matches!(self.tokens.get(self.at), Some(Token::Sym(x)) if *x == s) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn binary(&mut self, ops: &[(&str, Op)], next: fn(&mut Self) -> Option<Expr>) -> Option<Expr> {
        let mut l = next(self)?;
        'outer: loop {
            for (s, op) in ops {
                if self.eat(s) {
                    let r = next(self)?;
                    l = Expr::Bin(*op, Box::new(l), Box::new(r));
                    continue 'outer;
                }
            }
            return Some(l);
        }
    }

    fn or(&mut self) -> Option<Expr> {
        self.binary(&[("||", Op::Or)], Self::and)
    }

    fn and(&mut self) -> Option<Expr> {
        self.binary(&[("&&", Op::And)], Self::cmp)
    }

    fn cmp(&mut self) -> Option<Expr> {
        self.binary(
            &[
                ("==", Op::Eq),
                ("!=", Op::Ne),
                ("<=", Op::Le),
                (">=", Op::Ge),
                ("<", Op::Lt),
                (">", Op::Gt),
            ],
            Self::sum,
        )
    }

    fn sum(&mut self) -> Option<Expr> {
        self.binary(&[("+", Op::Add), ("-", Op::Sub)], Self::product)
    }

    fn product(&mut self) -> Option<Expr> {
        self.binary(
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
            Self::unary,
        )
    }

    fn unary(&mut self) -> Option<Expr> {
        if self.eat("!") {
            return Some(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Some(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("(") {
            let e = self.or()?;
            return self.eat(")").then_some(e);
        }
        let t = self.tokens.get(self.at)?;
        self.at += 1;
        match t {
            Token::Num(n) => Some(Expr::Number(*n)),
            Token::Ident(s) if s.eq_ignore_ascii_case("true") => Some(Expr::Number(1.0)),
            Token::Ident(s) if s.eq_ignore_ascii_case("false") => Some(Expr::Number(0.0)),
            Token::Ident(s) if matches!(self.tokens.get(self.at), Some(Token::Sym("("))) => {
                let (f, arity) = Func::named(s)?;
                self.at += 1;
                let mut args = Vec::with_capacity(arity);
                loop {
                    args.push(self.or()?);
                    if self.eat(",") {
                        continue;
                    }
                    break;
                }
                (self.eat(")") && args.len() == arity).then_some(Expr::Call(f, args))
            }
            Token::Ident(s) => Some((self.var)(s).map_or(Expr::Unknown, Expr::Var)),
            Token::Sym(_) => None,
        }
    }
}

/// Lowercase, backslash-separated: how behavior paths are compared.
pub fn normalize(path: &str) -> String {
    path.replace('/', "\\").to_ascii_lowercase()
}

/// The key under which an animation path is looked up: lowercase, and
/// without a `male\` or `female\` folder (the male and female character
/// files list the same animations, index for index, with the sex folder
/// as the only difference; graphs name the male ones).
fn animation_key(path: &str) -> String {
    let p = normalize(path);
    p.split('\\')
        .filter(|s| *s != "male" && *s != "female")
        .collect::<Vec<_>>()
        .join("\\")
}

/// Per graph data of a [`Project`].
#[derive(Debug, Clone, Default)]
struct GraphData {
    /// Local variable → project variable.
    vars: Vec<u16>,
    /// Local event → project event.
    events: Vec<u16>,
    /// Node → animation index (clips only; `u32::MAX`: not found).
    animations: Vec<u32>,
    /// Node → referenced graph (references only).
    references: Vec<Option<u16>>,
    /// Node → condition of each transition, by state index then
    /// transition index, then wildcards (state machines only).
    conditions: Vec<Vec<Vec<Option<Arc<Expr>>>>>,
    /// Node → `(local time, project event)` of the clip's animation data
    /// triggers (the animation's annotations; empty when unknown).
    annotations: Vec<Vec<(f32, u16)>>,
    /// Node → the bone weights ([`Project::bone_weights`]) of each child
    /// (blenders and bone switches; `None`: every bone, and for a bone
    /// switch's child, not played). A bone switch's has one more at the
    /// end: the default generator's.
    masks: Vec<Vec<Option<u32>>>,
    /// Node → the variable assignments of an expression modifier, in
    /// order (the others are not run: see [`Instance::update`]).
    assignments: Vec<Vec<Assignment>>,
}

/// The paired animation a paired event plays ([`Project::paired`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PairedClip {
    /// Index of the animation.
    pub animation: u32,
    /// `(seconds, event)` its clips send, sorted by time.
    pub triggers: Vec<(f32, String)>,
}

impl PairedClip {
    /// When the event `name` is first sent (case-insensitive).
    pub fn trigger(&self, name: &str) -> Option<f32> {
        self.triggers
            .iter()
            .find(|(_, e)| e.eq_ignore_ascii_case(name))
            .map(|&(t, _)| t)
    }
}

/// The sync variable followed, in a few machines of the human graph. A
/// sync machine (`startStateMode` 1) starts in the state its variable
/// holds; the host sets this one with the sneak.
pub const SNEAK_SYNC: &str = "iIsInSneak";

/// The human graph's idle and locomotion machines in sync with
/// [`SNEAK_SYNC`] that must start sneaking for no standing pose to show
/// (issue #452). TODO(unverified): the data puts more machines in sync,
/// with this variable and others; they are not followed: started sneaking,
/// `MagicCastingRootBehavior` showed no cast and the first person's
/// `1stP_LowerBody_*` no block here, and what the engine does on a state
/// change (writing the variable back) is not known.
const SNEAK_MACHINES: [&str; 6] = [
    "MT_LocomotionType_Behavior",
    "MTIdleTurnTypeBehavior",
    "Melee_DirectionType_Behavior",
    "Weap_IdleType_Behavior",
    "H2H_Standing_ArmPoseBehavior",
    "MagicReadyRootBehavior",
];

/// Whether the actor moves (0 standing, 1 moving), told by the host. Many
/// machines bind their `startStateId` to it.
pub const MOVING_SYNC: &str = "iSyncIdleLocomotion";

/// The machine in sync with [`MOVING_SYNC`] instead: the guard's arms.
const MOVING_MACHINES: [&str; 1] = ["BlockIdle_MovingStanding_Behavior"];

/// The static part of a behavior project (see the module docs).
#[derive(Debug, Clone, Default)]
pub struct Project {
    pub character: CharacterData,
    /// `[0]` is the root behavior.
    pub graphs: Vec<BehaviorGraph>,
    /// Normalised behavior path of each graph (relative to the project).
    pub graph_paths: Vec<String>,
    pub variables: Vec<ProjectVariable>,
    pub events: Vec<String>,
    var_index: HashMap<String, u16>,
    /// `TimeStep` and `TimeDelta`, which hold the update's seconds.
    time_vars: [Option<u16>; 2],
    event_index: HashMap<String, u16>,
    data: Vec<GraphData>,
    /// Length (seconds at speed 1) of each animation, 0 when unknown.
    lengths: Vec<f32>,
    /// Expressions that did not parse (treated as false).
    pub bad_conditions: usize,
    /// Folder of the project file (normalised VFS path ending in `/`,
    /// empty when built by hand).
    pub folder: String,
    /// Root motion of each animation, when known ([`Project::load`]).
    motions: Vec<Option<Arc<Motion>>>,
    /// Whether each animation is additive ([`Project::set_additive`]).
    additive: Vec<bool>,
    /// Bone weight arrays of the blenders' children, one of each.
    masks: Vec<Arc<[f32]>>,
    /// `(outer, inner)` → the product of two bone weight arrays, for a
    /// child with bone weights under another one's.
    nested_masks: HashMap<(u32, u32), u32>,
}

/// Stages of [`Project::rest_sequences`] at most, and the seconds that
/// finish a transition's blend between them.
const MAX_REST_STAGES: usize = 4;
const REST_SETTLE: f32 = 100.0;
/// Behavior graphs a project may load at most.
const MAX_GRAPHS: usize = 64;
/// Generators walked at most under one state for its paired clips
/// ([`Project::paired_clips`]).
const MAX_PAIRED_WALK: usize = 4096;
/// Variable and event ids run below this; it stands for "none" past the
/// limit.
const NO_ID: u16 = u16::MAX;

/// `path` with its `..` steps taken (the shared killmoves are listed as
/// `../sharedkillmoves/...` from the character's folder) and `.` dropped.
pub fn resolve_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            ".." => {
                out.pop();
            }
            "." => {}
            p => out.push(p),
        }
    }
    out.join("/")
}

/// A VFS path: lowercase, forward slashes.
fn vfs_path(p: &str) -> String {
    p.replace('\\', "/").to_ascii_lowercase()
}

impl Project {
    /// Builds a project from its character and graphs (`(path, graph)`,
    /// the root behavior first; paths relative to the project, as
    /// references name them).
    pub fn new(character: CharacterData, graphs: Vec<(String, BehaviorGraph)>) -> Project {
        let mut p = Project {
            character,
            ..Project::default()
        };
        for (path, g) in graphs {
            p.graph_paths.push(normalize(&path));
            p.graphs.push(g);
        }
        let by_key: HashMap<String, u32> = p
            .character
            .animations
            .iter()
            .enumerate()
            .map(|(i, a)| (animation_key(a), i as u32))
            .collect();
        p.lengths = vec![0.0; p.character.animations.len()];
        let graph_index: HashMap<String, u16> = p
            .graph_paths
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u16))
            .collect();
        let mut exprs: HashMap<String, Option<Arc<Expr>>> = HashMap::new();
        let mut data = Vec::with_capacity(p.graphs.len());
        for g in &p.graphs {
            let mut d = GraphData::default();
            for v in &g.variables {
                let key = v.name.to_ascii_lowercase();
                let id = match p.var_index.get(&key) {
                    Some(&id) => id,
                    None if p.variables.len() < usize::from(NO_ID) => {
                        let id = p.variables.len() as u16;
                        p.variables.push(ProjectVariable {
                            name: v.name.clone(),
                            initial: v.initial,
                            kind: v.kind,
                        });
                        p.var_index.insert(key, id);
                        id
                    }
                    // Past the limit: a variable no instance holds.
                    None => NO_ID,
                };
                d.vars.push(id);
            }
            for e in &g.events {
                let key = e.to_ascii_lowercase();
                let id = match p.event_index.get(&key) {
                    Some(&id) => id,
                    None if p.events.len() < usize::from(NO_ID) => {
                        let id = p.events.len() as u16;
                        p.events.push(e.clone());
                        p.event_index.insert(key, id);
                        id
                    }
                    // Past the limit: an event never sent.
                    None => NO_ID,
                };
                d.events.push(id);
            }
            data.push(d);
        }
        for (g, d) in p.graphs.iter().zip(&mut data) {
            for n in &g.nodes {
                d.animations.push(match &n.kind {
                    NodeKind::Clip(c) => by_key
                        .get(&animation_key(&c.animation))
                        .copied()
                        .unwrap_or(u32::MAX),
                    _ => u32::MAX,
                });
                d.references.push(match &n.kind {
                    NodeKind::Reference { behavior } => {
                        graph_index.get(&normalize(behavior)).copied()
                    }
                    _ => None,
                });
                d.assignments.push(match &n.kind {
                    NodeKind::Modifier(m) => match &m.kind {
                        ModifierKind::Expressions { expressions } => {
                            let var = |s: &str| p.var_index.get(&s.to_ascii_lowercase()).copied();
                            expressions
                                .iter()
                                .take(MAX_EXPRESSIONS)
                                .filter_map(|(text, _)| Assignment::parse(text, &var))
                                .collect()
                        }
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                });
                d.conditions.push(match &n.kind {
                    NodeKind::StateMachine(sm) => {
                        let mut parse = |ts: &[Transition]| -> Vec<Option<Arc<Expr>>> {
                            ts.iter()
                                .map(|t| {
                                    let text = t.condition.as_ref()?;
                                    exprs
                                        .entry(text.clone())
                                        .or_insert_with(|| {
                                            let var = |s: &str| {
                                                p.var_index.get(&s.to_ascii_lowercase()).copied()
                                            };
                                            Expr::parse(text, &var).map(Arc::new)
                                        })
                                        .clone()
                                })
                                .collect()
                        };
                        let mut v: Vec<_> =
                            sm.states.iter().map(|s| parse(&s.transitions)).collect();
                        v.push(parse(&sm.wildcard));
                        v
                    }
                    _ => Vec::new(),
                });
            }
        }
        p.bad_conditions = exprs.values().filter(|e| e.is_none()).count();
        p.time_vars = ["timestep", "timedelta"].map(|n| p.var_index.get(n).copied());
        p.data = data;
        p.read_masks();
        p
    }

    /// Collects the blenders' bone weights ([`GraphData::masks`]) and the
    /// products of the nested ones.
    fn read_masks(&mut self) {
        let mut index: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut masks: Vec<Arc<[f32]>> = Vec::new();
        let mut intern = |w: &[f32], masks: &mut Vec<Arc<[f32]>>| -> u32 {
            let key: Vec<u32> = w.iter().map(|v| v.to_bits()).collect();
            *index.entry(key).or_insert_with(|| {
                masks.push(w.into());
                (masks.len() - 1) as u32
            })
        };
        let owner = &self.character;
        for (g, d) in self.graphs.iter().zip(&mut self.data) {
            d.masks = g
                .nodes
                .iter()
                .map(|n| match &n.kind {
                    NodeKind::Blender(b) => b
                        .children
                        .iter()
                        .map(|c| {
                            // The character's list, when it has one that
                            // says anything, else the graph's.
                            property_list(owner, g, &c.bindings)
                                .flatten()
                                .filter(|w| !w.is_empty())
                                .or(c.bone_weights.as_deref())
                                // An empty array weighs every bone.
                                .filter(|w| !w.is_empty())
                                .map(|w| intern(w, &mut masks))
                        })
                        .collect(),
                    NodeKind::BoneSwitch { children, .. } => {
                        // A child bound to a list the character lacks is
                        // not played: its own is a placeholder.
                        let lists: Vec<Option<&[f32]>> = children
                            .iter()
                            .map(|c| {
                                property_list(owner, g, &c.bindings)
                                    .unwrap_or(c.bone_weights.as_deref())
                                    .filter(|w| !w.is_empty())
                            })
                            .collect();
                        let rest = rest_of(&lists);
                        lists
                            .iter()
                            .chain([&rest.as_deref()])
                            .map(|l| l.map(|w| intern(w, &mut masks)))
                            .collect()
                    }
                    _ => Vec::new(),
                })
                .collect();
        }
        // Children with bone weights below one with bone weights: walk
        // down from each, through references, carrying the mask.
        let mut nested: HashMap<(u32, u32), u32> = HashMap::new();
        let mut stack: Vec<(u16, NodeId, u32)> = Vec::new();
        for (gi, d) in self.data.iter().enumerate() {
            for (ni, children) in d.masks.iter().enumerate() {
                for (ci, m) in children.iter().enumerate() {
                    let Some(n) = self.graphs[gi].node(ni as NodeId) else {
                        continue;
                    };
                    if let (Some(m), Some(c)) = (m, masked_child(&n.kind, ci)) {
                        stack.push((gi as u16, c, *m));
                    }
                }
            }
        }
        let mut seen: std::collections::HashSet<(u16, NodeId, u32)> = Default::default();
        let mut product_floats = 0usize;
        while let Some((g, id, outer)) = stack.pop() {
            if !seen.insert((g, id, outer)) || seen.len() > 1 << 16 {
                continue;
            }
            let Some(node) = self.node(g, id) else {
                continue;
            };
            match &node.kind {
                NodeKind::Blender(_) | NodeKind::BoneSwitch { .. } => {
                    let inner = &self.data[usize::from(g)].masks[id as usize];
                    for (i, m) in inner.iter().enumerate() {
                        let carried = match m {
                            Some(m) => {
                                let key = (outer, *m);
                                match nested.get(&key) {
                                    Some(&k) => k,
                                    None => {
                                        let (a, b) = (&masks[outer as usize], &masks[*m as usize]);
                                        let n = a.len().max(b.len());
                                        if product_floats + n > MAX_NESTED_FLOATS {
                                            // Past the budget: the inner
                                            // weights alone.
                                            *m
                                        } else {
                                            product_floats += n;
                                            let product: Vec<f32> = (0..n)
                                                .map(|i| bone_weight(a, i) * bone_weight(b, i))
                                                .collect();
                                            let k = intern(&product, &mut masks);
                                            nested.insert(key, k);
                                            k
                                        }
                                    }
                                }
                            }
                            None => outer,
                        };
                        if let Some(c) = masked_child(&node.kind, i) {
                            stack.push((g, c, carried));
                        }
                    }
                }
                NodeKind::StateMachine(sm) => {
                    stack.extend(
                        sm.states
                            .iter()
                            .filter_map(|s| Some((g, s.generator?, outer))),
                    );
                }
                NodeKind::Selector { generators, .. } => {
                    stack.extend(generators.iter().flatten().map(|&c| (g, c, outer)));
                }
                NodeKind::Wrapper {
                    generator: Some(c), ..
                }
                | NodeKind::ModifierGenerator {
                    generator: Some(c), ..
                } => stack.push((g, *c, outer)),
                NodeKind::Reference { .. } => {
                    let target = self.data[usize::from(g)].references[id as usize];
                    if let Some(t) = target
                        && let Some(root) = self.graphs.get(usize::from(t)).and_then(|x| x.root)
                    {
                        stack.push((t, root, outer));
                    }
                }
                _ => {}
            }
        }
        self.masks = masks;
        self.nested_masks = nested;
    }

    /// The weight of each bone of the rig for the bone weights `mask` of
    /// a [`ClipSample`], as listed; read a bone's with [`bone_weight`].
    pub fn bone_weights(&self, mask: u32) -> &[f32] {
        self.masks.get(mask as usize).map_or(&[], |m| m)
    }

    /// The bone weights of a child (`inner`) under a child with bone
    /// weights (`outer`).
    fn nested_mask(&self, outer: Option<u32>, inner: Option<u32>) -> Option<u32> {
        match (outer, inner) {
            (Some(o), Some(i)) => Some(self.nested_masks.get(&(o, i)).copied().unwrap_or(i)),
            (o, None) => o,
            (None, i) => i,
        }
    }

    /// The model sequences a graph that was sent nothing plays, stage by
    /// stage: those its start states name (none for a state that plays
    /// only clips), then, while the state it is in takes the event `end`,
    /// those that follow once one of a stage's has ended. Never empty; at
    /// most four.
    ///
    /// TODO(unverified): that a sequence's `end` text key sends the graph
    /// that event is read from the two names.
    pub fn rest_sequences(&self) -> Vec<Vec<String>> {
        let mut i = Instance::new(self);
        i.hold_user_controlled();
        i.update(self, 0.0);
        let mut stages = vec![i.sequences(self)];
        while stages.len() < MAX_REST_STAGES
            && stages.last().is_some_and(|s| !s.is_empty())
            && i.would_take(self, "end")
        {
            i.send_named(self, "end");
            i.update(self, 0.0);
            // Past any blend between the two states.
            i.update(self, REST_SETTLE);
            let next = i.sequences(self);
            if stages.contains(&next) {
                break;
            }
            stages.push(next);
        }
        stages
    }

    /// Loads the project file `path` (a VFS path such as
    /// `meshes/actors/character/defaultmale.hkx`) with `read`: its first
    /// character, the character's root behavior and every behavior it
    /// references, and the clip lengths and root motion of the
    /// project's animation data ([`crate::animdata`], optional: the
    /// project's section of `meshes/animationdatasinglefile.txt`, else
    /// `meshes/animationdata/<project>.txt` and
    /// `boundanims/anims_<project>.txt`; a clip it gives no motion has the
    /// length of its file).
    /// [`Project::load`], shared: while any holder keeps the project of
    /// `path` (normalised) alive, loading it again hands out the same
    /// one (the AI and the renderer each want every actor's project).
    pub fn load_shared(path: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Arc<Project>> {
        use std::sync::{Mutex, OnceLock, Weak};
        static LOADED: OnceLock<Mutex<HashMap<String, Weak<Project>>>> = OnceLock::new();
        let key = normalize(path);
        let loaded = LOADED.get_or_init(Default::default);
        // Held while loading: a second asker waits for the first load.
        let mut map = loaded.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = map.get(&key).and_then(Weak::upgrade) {
            return Ok(p);
        }
        let p = Arc::new(Project::load(path, read)?);
        map.retain(|_, w| w.strong_count() > 0);
        map.insert(key, Arc::downgrade(&p));
        Ok(p)
    }

    pub fn load(path: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Project> {
        let path = vfs_path(path);
        let folder = path
            .rfind('/')
            .map_or(String::new(), |i| path[..=i].to_owned());
        let missing = |what: &'static str| HkxError::Missing(what);
        let project = ProjectData::parse(&read(&path).ok_or(missing("project file"))?)?;
        let char_path = project
            .characters
            .first()
            .ok_or(missing("character in the project"))?;
        let character = CharacterData::parse(
            &read(&format!("{folder}{}", vfs_path(char_path))).ok_or(missing("character file"))?,
        )?;
        let mut graphs: Vec<(String, BehaviorGraph)> = Vec::new();
        let mut queue = vec![character.behavior.clone()];
        while let Some(rel) = queue.pop() {
            if graphs.len() >= MAX_GRAPHS
                || graphs.iter().any(|(p, _)| normalize(p) == normalize(&rel))
            {
                continue;
            }
            let Some(bytes) = read(&format!("{folder}{}", vfs_path(&rel))) else {
                if graphs.is_empty() {
                    return Err(missing("root behavior"));
                }
                continue;
            };
            let g = BehaviorGraph::parse(&bytes)?;
            queue.extend(g.references().map(str::to_owned));
            graphs.push((rel, g));
        }
        let mut p = Project::new(character, graphs);
        p.folder = folder;
        let stem = path
            .rsplit('/')
            .next()
            .and_then(|f| f.strip_suffix(".hkx"))
            .unwrap_or_default();
        let text = |p: &str| read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
        // The single file first (it lists every project, the DLC ones
        // too), else the project's own files (also when the single file
        // does not parse).
        let single = text("meshes/animationdatasinglefile.txt").and_then(|t| {
            crate::animdata::single_file_project(&t, stem)
                .ok()
                .flatten()
        });
        let data = match single {
            Some(d) => Some(d),
            None => match (
                text(&format!("meshes/animationdata/{stem}.txt")),
                text(&format!("meshes/animationdata/boundanims/anims_{stem}.txt")),
            ) {
                (Some(clips), Some(motion)) => Some((
                    crate::animdata::parse_project(&clips)?,
                    crate::animdata::parse_motion(&motion)?,
                )),
                _ => None,
            },
        };
        if let Some((clips, motion)) = data {
            let by_name = clips.by_name();
            let mut shared: HashMap<u32, Arc<Motion>> = HashMap::new();
            let mut found = Vec::new();
            let mut still = Vec::new();
            let mut notes = Vec::new();
            for (gi, g) in p.graphs.iter().enumerate() {
                for (ni, n) in g.nodes.iter().enumerate() {
                    let Some(info) = by_name
                        .get(&n.name.to_ascii_lowercase())
                        .and_then(|&i| clips.clips.get(i))
                    else {
                        continue;
                    };
                    let events: Vec<(f32, u16)> = info
                        .triggers
                        .iter()
                        .filter_map(|(e, t)| Some((*t, p.event(e)?)))
                        .collect();
                    if !events.is_empty() {
                        notes.push((gi, ni, events));
                    }
                    let Some(anim) = p.clip_animation(gi as u16, ni as NodeId) else {
                        continue;
                    };
                    let Some(m) = motion.get(&info.id) else {
                        still.push(anim);
                        continue;
                    };
                    let m = shared.entry(info.id).or_insert_with(|| Arc::new(m.clone()));
                    found.push((anim, Arc::clone(m)));
                }
            }
            for (gi, ni, events) in notes {
                if let Some(d) = p.data.get_mut(gi) {
                    d.annotations.resize(d.animations.len(), Vec::new());
                    d.annotations[ni] = events;
                }
            }
            p.motions = vec![None; p.character.animations.len()];
            for (anim, m) in found {
                p.set_length(anim as usize, m.duration);
                p.motions[anim as usize] = Some(m);
            }
            p.read_lengths(still, read);
            // A project that moves nothing by root motion (the objects')
            // does not have its clips listed: a clip ends, and its triggers
            // fire, by its file's own length.
            if p.motions.iter().all(Option::is_none) {
                p.read_lengths((0..p.character.animations.len() as u32).collect(), read);
            }
        }
        p.read_additive(read);
        Ok(p)
    }

    /// VFS path of the rig (the character's Havok skeleton).
    pub fn rig_path(&self) -> String {
        format!("{}{}", self.folder, vfs_path(&self.character.rig))
    }

    /// VFS path of the animation `index`.
    pub fn animation_path(&self, index: u32) -> Option<String> {
        let a = self.character.animations.get(index as usize)?;
        Some(resolve_dots(&format!("{}{}", self.folder, vfs_path(a))))
    }

    /// Root motion of the animation `index`, when the animation data
    /// gives it.
    pub fn motion(&self, index: u32) -> Option<&Motion> {
        self.motions.get(index as usize)?.as_deref()
    }

    /// Whether the animation `index` is additive (its binding's blend
    /// hint): deltas over the pose, with no share of the normal blend
    /// ([`ClipSample::weight`]).
    pub fn is_additive(&self, index: u32) -> bool {
        self.additive.get(index as usize) == Some(&true)
    }

    /// Marks the animation `index` as additive.
    pub fn set_additive(&mut self, index: u32) {
        if (index as usize) < self.character.animations.len() {
            self.additive.resize(self.character.animations.len(), false);
            self.additive[index as usize] = true;
        }
    }

    /// Reads the blend hint of the animations that can be additive: the
    /// clips a blender plays without root motion (a child of
    /// `worldFromModelWeight` 0), not through a state machine. Every clip
    /// would be thousands of files. TODO(unverified): that no additive
    /// clip of a modded graph sits elsewhere.
    fn read_additive(&mut self, read: &dyn Fn(&str) -> Option<Vec<u8>>) {
        let mut candidates = Vec::new();
        for (gi, g) in self.graphs.iter().enumerate() {
            let mut queue: Vec<NodeId> = g
                .nodes
                .iter()
                .filter_map(|n| match &n.kind {
                    NodeKind::Blender(b) => Some(&b.children),
                    _ => None,
                })
                .flatten()
                .filter(|c| c.world_from_model_weight == 0.0)
                .filter_map(|c| c.generator)
                .collect();
            let mut seen = vec![false; g.nodes.len()];
            while let Some(id) = queue.pop() {
                let Some(n) = g.node(id) else {
                    continue;
                };
                if std::mem::replace(&mut seen[id as usize], true) {
                    continue;
                }
                match &n.kind {
                    NodeKind::Clip(_) => {
                        candidates.extend(self.clip_animation(gi as u16, id));
                    }
                    NodeKind::Blender(b) => {
                        queue.extend(b.children.iter().filter_map(|c| c.generator))
                    }
                    NodeKind::Selector { generators, .. } => {
                        queue.extend(generators.iter().flatten())
                    }
                    NodeKind::Wrapper { generator, .. }
                    | NodeKind::ModifierGenerator { generator, .. } => queue.extend(*generator),
                    NodeKind::BoneSwitch { .. } => queue.extend(switched(&n.kind)),
                    _ => {}
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        for i in candidates {
            let hint = self
                .animation_path(i)
                .and_then(|p| read(&p))
                .and_then(|b| AnimationContainer::parse(&b).ok())
                .and_then(|a| a.bindings.first().map(|b| b.blend_hint));
            if hint.is_some_and(|h| h != 0) {
                self.set_additive(i);
            }
        }
    }

    /// Reads the length of `animations` from their own files: those the
    /// animation data lists a clip of with no motion block. In the vanilla
    /// human project they are about 70, the executioner's chop (20 s) one
    /// of them; its trigger 0.5 s before the end came after 0.5 s without.
    fn read_lengths(&mut self, mut animations: Vec<u32>, read: &dyn Fn(&str) -> Option<Vec<u8>>) {
        animations.sort_unstable();
        animations.dedup();
        for i in animations {
            if self.length(i) > 0.0 {
                continue;
            }
            let seconds = self
                .animation_path(i)
                .and_then(|p| read(&p))
                .and_then(|b| AnimationContainer::parse(&b).ok())
                .and_then(|a| a.animations.first().map(|a| a.duration));
            if let Some(s) = seconds.filter(|s| s.is_finite()) {
                self.set_length(i as usize, s);
            }
        }
    }

    /// Sets the root motion (and with it the length) of the animation
    /// `index`.
    pub fn set_motion(&mut self, index: usize, motion: Motion) {
        if index < self.character.animations.len() {
            self.motions.resize(self.character.animations.len(), None);
            self.set_length(index, motion.duration);
            self.motions[index] = Some(Arc::new(motion));
        }
    }

    /// Sets the length (seconds at speed 1) of the animation `index`.
    pub fn set_length(&mut self, index: usize, seconds: f32) {
        if let Some(l) = self.lengths.get_mut(index) {
            *l = seconds.max(0.0);
        }
    }

    /// The length of the animation `index` (0 when unknown).
    pub fn length(&self, index: u32) -> f32 {
        self.lengths.get(index as usize).copied().unwrap_or(0.0)
    }

    /// Index of the animation `path` (case-insensitive, either sex's
    /// folder).
    pub fn animation(&self, path: &str) -> Option<u32> {
        let key = animation_key(path);
        self.character
            .animations
            .iter()
            .position(|a| animation_key(a) == key)
            .map(|i| i as u32)
    }

    pub fn variable(&self, name: &str) -> Option<u16> {
        self.var_index.get(&name.to_ascii_lowercase()).copied()
    }

    pub fn event(&self, name: &str) -> Option<u16> {
        self.event_index.get(&name.to_ascii_lowercase()).copied()
    }

    /// The clip nodes a paired event (`pa_...`) leads to: the clips
    /// under the states its transitions enter, in every graph, those of
    /// paired animations (`paired_*.hkx`) only. Read from the graphs
    /// alone, whatever state an instance is in.
    fn paired_nodes(&self, event: &str) -> Vec<(u16, NodeId, u32)> {
        let mut nodes = Vec::new();
        for (gi, g) in self.graphs.iter().enumerate() {
            let Some(e) = g.event(event) else { continue };
            for n in &g.nodes {
                let NodeKind::StateMachine(sm) = &n.kind else {
                    continue;
                };
                let transitions = sm.states.iter().flat_map(|s| &s.transitions);
                for t in transitions.chain(&sm.wildcard).filter(|t| t.event == e) {
                    let Some(s) = sm.state_index(t.to_state).map(|i| &sm.states[i]) else {
                        continue;
                    };
                    if let Some(root) = s.generator {
                        self.clips_under(gi as u16, root, &mut nodes);
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        nodes
            .into_iter()
            .filter(|n| seen.insert(*n))
            .filter_map(|(g, n)| Some((g, n, self.clip_animation(g, n)?)))
            .filter(|&(_, _, a)| {
                let p = self.character.animations.get(a as usize);
                p.and_then(|p| p.rsplit(['\\', '/']).next())
                    .is_some_and(|f| f.to_ascii_lowercase().contains("paired"))
            })
            .collect()
    }

    fn first_person(&self, animation: u32) -> bool {
        self.character
            .animations
            .get(animation as usize)
            .is_some_and(|p| p.to_ascii_lowercase().contains("_1stperson"))
    }

    /// The paired animations a paired event plays (see
    /// [`Project::paired`]), third person first.
    pub fn paired_clips(&self, event: &str) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        for (_, _, a) in self.paired_nodes(event) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out.sort_by_key(|&a| self.first_person(a));
        out
    }

    /// The paired animation a paired event (`pa_...`) plays in the third
    /// person, with the events its clips send and when (the animation
    /// data's triggers and the clip generators' own, by name: `2_KillActor`,
    /// `2_Decapitate`, `PairEnd`, ...), sorted by time. Every clip of the
    /// file counts, not only those the event leads to: vanilla gives each
    /// side its own clip generator (`Paired_1HMKillMoveDecapSlash` sends
    /// the killer's `NPC...` events, `PairedNPC_1HMKillMoveDecapSlash`
    /// the victim's `2_...` ones).
    pub fn paired(&self, event: &str) -> Option<PairedClip> {
        let animation = *self.paired_clips(event).first()?;
        let mut triggers: Vec<(f32, String)> = Vec::new();
        let clips =
            self.graphs.iter().enumerate().flat_map(|(g, graph)| {
                (0..graph.nodes.len()).map(move |n| (g as u16, n as NodeId))
            });
        for (g, n) in clips {
            if self.clip_animation(g, n) != Some(animation) {
                continue;
            }
            let data = self.data.get(usize::from(g));
            let notes = data.and_then(|d| d.annotations.get(n as usize));
            for &(t, e) in notes.into_iter().flatten() {
                if let Some(name) = self.events.get(usize::from(e)) {
                    triggers.push((t, name.clone()));
                }
            }
            if let (
                Some(Node {
                    kind: NodeKind::Clip(c),
                    ..
                }),
                Some(d),
            ) = (self.node(g, n), data)
            {
                for t in &c.triggers {
                    let id = usize::try_from(t.event).ok().and_then(|i| d.events.get(i));
                    if let Some(name) = id.and_then(|&e| self.events.get(usize::from(e))) {
                        triggers.push((t.local_time, name.clone()));
                    }
                }
            }
        }
        triggers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        triggers.dedup();
        Some(PairedClip {
            animation,
            triggers,
        })
    }

    /// The clip nodes under `root` of graph `graph` (not following
    /// behavior references), at most [`MAX_PAIRED_WALK`] nodes walked.
    fn clips_under(&self, graph: u16, root: NodeId, out: &mut Vec<(u16, NodeId)>) {
        let mut stack = vec![root];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            if seen.len() >= MAX_PAIRED_WALK || !seen.insert(id) {
                continue;
            }
            let Some(n) = self.node(graph, id) else {
                continue;
            };
            match &n.kind {
                NodeKind::Clip(_) => out.push((graph, id)),
                NodeKind::Wrapper { generator, .. }
                | NodeKind::ModifierGenerator { generator, .. } => stack.extend(*generator),
                NodeKind::Selector { generators, .. } => stack.extend(generators.iter().flatten()),
                NodeKind::BoneSwitch { .. } => stack.extend(switched(&n.kind)),
                NodeKind::Blender(b) => stack.extend(b.children.iter().filter_map(|c| c.generator)),
                NodeKind::StateMachine(sm) => {
                    stack.extend(sm.states.iter().filter_map(|s| s.generator))
                }
                NodeKind::Reference { .. }
                | NodeKind::Modifier(_)
                | NodeKind::Sequence { .. }
                | NodeKind::Other => {}
            }
        }
    }

    /// The animation of a clip node.
    fn clip_animation(&self, graph: u16, node: NodeId) -> Option<u32> {
        let a = *self
            .data
            .get(usize::from(graph))?
            .animations
            .get(node as usize)?;
        (a != u32::MAX).then_some(a)
    }

    fn node(&self, graph: u16, node: NodeId) -> Option<&Node> {
        self.graphs.get(usize::from(graph))?.node(node)
    }
}

/// The list of bone weights a child's binding to a character property
/// names: `None` when it binds none, `Some(None)` when the character
/// lacks it.
fn property_list<'a>(
    owner: &'a CharacterData,
    g: &BehaviorGraph,
    bindings: &[VariableBinding],
) -> Option<Option<&'a [f32]>> {
    let b = bindings
        .iter()
        .find(|b| b.property && matches!(b.member.as_str(), "boneWeights" | "spBoneWeight"))?;
    let name = usize::try_from(b.variable)
        .ok()
        .and_then(|i| g.character_properties.get(i));
    Some(name.and_then(|n| owner.property(n)))
}

/// The weights of a bone switch's default generator: what its children's
/// lists leave of each bone. A bone past a child's list is the child's
/// ([`bone_weight`]), so the list runs on in zeros past theirs. `None`
/// when no child has a list: every bone.
fn rest_of(lists: &[Option<&[f32]>]) -> Option<Vec<f32>> {
    let lists: Vec<&[f32]> = lists.iter().flatten().copied().collect();
    let longest = lists.iter().map(|l| l.len()).max()?;
    let mut rest: Vec<f32> = (0..longest)
        .map(|i| {
            let taken = lists.iter().map(|l| bone_weight(l, i)).fold(0.0, f32::max);
            (1.0 - taken).clamp(0.0, 1.0)
        })
        .collect();
    rest.resize(longest.max(SWITCH_BONES), 0.0);
    Some(rest)
}

/// Every generator a bone switch may play.
fn switched(kind: &NodeKind) -> impl Iterator<Item = NodeId> + '_ {
    let (generator, children) = match kind {
        NodeKind::BoneSwitch {
            generator,
            children,
        } => (*generator, children.as_slice()),
        _ => (None, &[][..]),
    };
    generator
        .into_iter()
        .chain(children.iter().filter_map(|c| c.generator))
}

/// The generator that plays under the bone weights `i` of a node
/// ([`GraphData::masks`]).
fn masked_child(kind: &NodeKind, i: usize) -> Option<NodeId> {
    match kind {
        NodeKind::Blender(b) => b.children.get(i).and_then(|c| c.generator),
        NodeKind::BoneSwitch {
            generator,
            children,
        } => children.get(i).map_or(*generator, |c| c.generator),
        _ => None,
    }
}

/// A state machine fading out an old state.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    state: i32,
    elapsed: f32,
    duration: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Rt {
    Machine {
        current: i32,
        fade: Option<Fade>,
    },
    Clip {
        time: f32,
    },
    Blend {
        phase: f32,
    },
    Plain,
    /// A running modifier's state (kept while its generator is active).
    Mod(ModState),
}

/// What a modifier remembers between updates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ModState {
    /// An event-driven modifier is on.
    active: bool,
    /// A damping modifier's output and PID terms.
    damped: f32,
    sum: f32,
    previous: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    /// Update in which the node was last walked.
    seen: u32,
    rt: Rt,
}

/// The first machine at or below `id` with a global wildcard for
/// `event` whose condition holds: pushes `(machine, state)` for the nested
/// state it names, for it and for each machine above. The flag of `of`
/// says whether the graph is in the states that lead to `id`: a machine
/// it is in takes a wildcard to its own state only if that allows it, and
/// else refuses the event for the whole graph (`Some(false)`; `None`: no
/// machine has such a wildcard).
fn global_path(
    of: (&Project, &Instance, bool),
    graph: u16,
    id: NodeId,
    event: u16,
    depth: usize,
    seen: &mut HashSet<u64>,
    path: &mut Vec<(u64, i32)>,
) -> Option<bool> {
    let (p, a, here) = of;
    // Each node once: shared subtrees and cycles cost nothing more.
    if depth > MAX_DEPTH || !seen.insert(key(graph, id)) {
        return None;
    }
    let node = p.node(graph, id)?;
    let mut enter = |here: bool, g: u16, child: Option<NodeId>, path: &mut Vec<(u64, i32)>| {
        global_path((p, a, here), g, child?, event, depth + 1, seen, path)
    };
    let mut under = |g, child, path: &mut _| enter(here, g, child, path);
    match &node.kind {
        NodeKind::StateMachine(sm) => {
            let current = match a.slots.get(&key(graph, id)).map(|s| s.rt) {
                Some(Rt::Machine { current, .. }) if here => Some(current),
                _ => None,
            };
            let conds = p.data.get(usize::from(graph));
            let conds = conds.and_then(|d| d.conditions.get(id as usize)?.last());
            let own = sm.wildcard.iter().enumerate().filter(|(i, t)| {
                let local = usize::try_from(t.event).ok();
                let global = local.and_then(|e| p.data.get(usize::from(graph))?.events.get(e))
                    == Some(&event);
                global
                    && t.flags & transition_flags::IS_GLOBAL_WILDCARD != 0
                    && leads_on(sm, t, None)
                    && a.holds(t, conds.and_then(|c| c.get(*i)))
            });
            let mut own = own.map(|(_, t)| t).peekable();
            if own.peek().is_some() {
                let Some(t) = own.find(|t| leads_on(sm, t, current)) else {
                    return Some(false);
                };
                if t.flags & transition_flags::TO_NESTED_STATE_ID_IS_VALID != 0
                    && let Some(i) = sm.state_index(t.to_state)
                    && let Some(g) = sm.states[i].generator
                    && let Some(inner) = a.first_machine(p, graph, g)
                {
                    path.push((inner, t.to_nested_state));
                }
                path.push((key(graph, id), t.to_state));
                return Some(true);
            }
            // The state it is in first: what refuses the event is there.
            let in_it = sm.states.iter().filter(|s| current == Some(s.id));
            let others = sm.states.iter().filter(|s| current != Some(s.id));
            in_it.chain(others).find_map(|s| {
                let found = enter(current == Some(s.id), graph, s.generator, path);
                if found == Some(true) {
                    path.push((key(graph, id), s.id));
                }
                found
            })
        }
        NodeKind::Wrapper { generator, .. } | NodeKind::ModifierGenerator { generator, .. } => {
            under(graph, *generator, path)
        }
        NodeKind::Selector { generators, .. } => {
            generators.iter().find_map(|g| under(graph, *g, path))
        }
        NodeKind::Blender(b) => (b.children.iter()).find_map(|c| under(graph, c.generator, path)),
        NodeKind::BoneSwitch { .. } => {
            switched(&node.kind).find_map(|c| under(graph, Some(c), path))
        }
        NodeKind::Reference { .. } => p
            .data
            .get(usize::from(graph))
            .and_then(|d| *d.references.get(id as usize)?)
            .and_then(|g| under(g, p.graphs.get(usize::from(g)).and_then(|g| g.root), path)),
        NodeKind::Clip(_) | NodeKind::Modifier(_) | NodeKind::Sequence { .. } | NodeKind::Other => {
            None
        }
    }
}

/// Whether `t` may take the machine on from its state `current` (`None`:
/// the graph is not in it): to a state it has, and to the same one only
/// if `t` allows that.
fn leads_on(sm: &StateMachine, t: &Transition, current: Option<i32>) -> bool {
    let same = transition_flags::ALLOW_SELF_TRANSITION_BY_TRANSITION_FROM_ANY_STATE;
    t.flags & transition_flags::DISABLED == 0
        && sm.state_index(t.to_state).is_some()
        && (current != Some(t.to_state) || t.flags & same != 0)
}

fn key(graph: u16, node: NodeId) -> u64 {
    (u64::from(graph) << 32) | u64::from(node)
}

/// A table by node ([`key`]), looked up for every node every update of every
/// actor: std's SipHash was a quarter of an animated actor's update. The
/// keys are our own indices, at most one per node of a project's graphs, and
/// nothing depends on the order of the entries ([`Instance::active_states`]
/// sorts).
type NodeMap<V> = HashMap<u64, V, foldhash::fast::RandomState>;

/// One actor's behavior state (see the module docs).
#[derive(Debug, Clone, Default)]
pub struct Instance {
    vars: Vec<f32>,
    slots: NodeMap<Slot>,
    /// [`Instance::hold_user_controlled`].
    held: bool,
    /// [`Instance::play_weightless_sequences`].
    weightless: bool,
    /// Events for the next update.
    pending: Vec<u16>,
    payloads: Vec<(u16, String)>,
    /// Events of this update.
    events: Vec<u16>,
    /// Events of this update that made a state machine change state.
    taken: Vec<u16>,
    /// Nested states asked for by transitions: state machine → state.
    nested: NodeMap<i32>,
    /// The states a global wildcard leads through, for the next update
    /// ([`Instance::enter_global`]).
    forced: NodeMap<i32>,
    tick: u32,
    visits: usize,
    out: Vec<ClipSample>,
    /// The model sequence generators the last update walked.
    sequences: Vec<u64>,
    /// The modifiers to run after the walk, in order.
    mods: Vec<(u16, NodeId)>,
    /// The variables `BSIsActiveModifier`s set last update, and what they
    /// fall back to when no such modifier runs any more.
    flags: Vec<(u16, f32)>,
    /// `(modifier, event)` of the `BSEventOnDeactivateModifier`s that ran
    /// last update: each raises its event once it no longer does.
    closing: Vec<(u64, u16)>,
    /// `(clip, event)` carried by this update's sync leaders (scratch).
    led: Vec<(u64, u16)>,
    /// `(clip, event)` this update's sync followers would raise (scratch).
    followed: Vec<(u64, u16)>,
    /// The state tag that won the last update ([`Instance::state`]).
    tag: Option<StateTag>,
}

/// What a walk hands down to a generator.
#[derive(Debug, Clone, Copy)]
struct Ctx {
    dt: f32,
    weight: f32,
    /// What the blenders above divided the weights by ([`ClipSample::raw_weight`]).
    scale: f32,
    /// Phase (0..1) of a synchronising blender above.
    sync: Option<f32>,
    /// The phase that blender was at last update; `None` when it has just
    /// started.
    sync_from: Option<f32>,
    /// Blend parameter set by a wrapper above.
    param: Option<f32>,
    /// Bone weights of a blender's child above.
    mask: Option<u32>,
    /// A blender above goes by the actor's own speed ([`ClipSample::paced`]).
    paced: bool,
    /// Under a synchronised blender, not the child with the most weight:
    /// its triggers give way to the leader's.
    follower: bool,
    /// Under a state a transition just went back to while it faded out:
    /// what it does about the machines there
    /// ([`Transition::self_transition`]).
    entered: Option<u8>,
    depth: usize,
}

impl Instance {
    pub fn new(p: &Project) -> Instance {
        Instance {
            vars: p.variables.iter().map(|v| v.initial).collect(),
            ..Instance::default()
        }
    }

    /// Has `UserControlled` clips stand at their
    /// `userControlledTimeFraction` of their length, since nothing here
    /// controls them: the frames objects rest in (an opened door's frame
    /// has 1). Without this they play round, as the actors' graphs still
    /// have it.
    ///
    /// TODO(unverified): a variable bound to the fraction is not read; no
    /// object's graph in the game's data binds one.
    pub fn hold_user_controlled(&mut self) {
        self.held = true;
    }

    /// A sequence given no weight in a blend beside a clip plays all
    /// the same: a sequence has no pose to weigh. The grindstone's
    /// `Sparks` and the sawmill's dust are blended so. Asked for by the
    /// benches' graphs; [`Project::rest_sequences`] does without, or the
    /// dwemer fire pillar would open with its flames.
    ///
    /// TODO(unverified): that the original plays such a sequence.
    pub fn play_weightless_sequences(&mut self) {
        self.weightless = true;
    }

    pub fn get(&self, var: u16) -> f32 {
        self.vars.get(usize::from(var)).copied().unwrap_or(0.0)
    }

    pub fn set(&mut self, var: u16, value: f32) {
        if let Some(v) = self.vars.get_mut(usize::from(var)) {
            *v = value;
        }
    }

    /// Sets the variable `name` if the project has it.
    pub fn set_named(&mut self, p: &Project, name: &str, value: f32) {
        if let Some(v) = p.variable(name) {
            self.set(v, value);
        }
    }

    /// Sends `event` for the next update.
    pub fn send(&mut self, event: u16) {
        if self.pending.len() < 64 {
            self.pending.push(event);
        }
    }

    /// Takes back an `event` sent that no update has delivered yet, with
    /// the states it was to enter ([`Instance::enter_global`]).
    pub fn withdraw(&mut self, event: u16) {
        let sent = self.pending.len();
        self.pending.retain(|&e| e != event);
        if self.pending.len() < sent {
            self.forced.clear();
        }
    }

    /// Sends the event `name` if the project has it; false otherwise.
    pub fn send_named(&mut self, p: &Project, name: &str) -> bool {
        p.event(name).map(|e| self.send(e)).is_some()
    }

    /// Events the graph raised itself in the last update (clip triggers,
    /// annotations, enter and exit events), as the game sees them: they
    /// are delivered to the graph on the next update.
    pub fn raised(&self) -> &[u16] {
        &self.pending
    }

    /// The events of the last update that carried a text, each with it.
    pub fn payloads(&self) -> &[(u16, String)] {
        &self.payloads
    }

    /// Events of the last update that made a state machine change state
    /// (an event no active state takes is dropped: the sender may want to
    /// send it again).
    pub fn taken(&self) -> &[u16] {
        &self.taken
    }

    /// The model sequences the last update played
    /// (`BGSGamebryoSequenceGenerator`), by name, in the order walked,
    /// each once.
    pub fn sequences(&self, p: &Project) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for &k in &self.sequences {
            let node = p.node((k >> 32) as u16, k as NodeId);
            if let Some(Node {
                kind: NodeKind::Sequence { sequence },
                ..
            }) = node
                && !names.contains(sequence)
            {
                names.push(sequence.clone());
            }
        }
        names
    }

    /// The clips of the last update.
    pub fn clips(&self) -> &[ClipSample] {
        &self.out
    }

    /// Takes a global wildcard (`IS_GLOBAL_WILDCARD`) for `name` in a
    /// machine the graph is not in: the next update puts every machine
    /// above it in the state that holds it, and that machine in the
    /// state the transition names (and the nested one, if it names one).
    /// False when no machine has one that it may take: its condition
    /// holds, and it does not lead to the state the machine is in, unless
    /// it allows that. Such a refusal ends the search: no other machine
    /// is entered for an event the graph is already in the state of.
    ///
    /// TODO(unverified): that a global wildcard enters its machine from
    /// anywhere is read from the flag's name (HKX2Library); the vanilla
    /// cart idles are reached no other way.
    pub fn enter_global(&mut self, p: &Project, name: &str) -> bool {
        let Some(path) = self.global_way(p, name) else {
            return false;
        };
        self.forced = path.into_iter().collect();
        true
    }

    /// Whether [`Instance::enter_global`] would take `name` now.
    pub fn can_enter_global(&self, p: &Project, name: &str) -> bool {
        self.global_way(p, name).is_some()
    }

    fn global_way(&self, p: &Project, name: &str) -> Option<Vec<(u64, i32)>> {
        let (event, root) = (p.event(name)?, p.graphs.first().and_then(|g| g.root)?);
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let found = global_path((p, self, true), 0, root, event, 0, &mut seen, &mut path);
        (found == Some(true)).then_some(path)
    }

    /// Whether a state machine walked in the last update is still fading
    /// from one state to another (its old state still plays).
    pub fn fading(&self) -> bool {
        self.slots
            .values()
            .any(|s| s.seen == self.tick && matches!(s.rt, Rt::Machine { fade: Some(_), .. }))
    }

    /// Whether a state the graph is in would take the event `name` now:
    /// the current states from the root down, not those fading out.
    pub fn would_take(&self, p: &Project, name: &str) -> bool {
        let (Some(event), Some(root)) = (p.event(name), p.graphs.first().and_then(|g| g.root))
        else {
            return false;
        };
        let mut budget = MAX_VISITS;
        self.takes(p, 0, root, event, 0, &mut budget)
    }

    fn takes(
        &self,
        p: &Project,
        graph: u16,
        id: NodeId,
        event: u16,
        depth: usize,
        budget: &mut usize,
    ) -> bool {
        if depth > MAX_DEPTH || *budget == 0 {
            return false;
        }
        *budget -= 1;
        let Some(node) = p.node(graph, id) else {
            return false;
        };
        let mut under = |g: u16, child: Option<NodeId>| {
            child.is_some_and(|c| self.takes(p, g, c, event, depth + 1, budget))
        };
        match &node.kind {
            NodeKind::StateMachine(sm) => {
                let Some(Slot {
                    rt: Rt::Machine { current, .. },
                    ..
                }) = self.slots.get(&key(graph, id))
                else {
                    return false;
                };
                self.pick_transition(p, graph, id, sm, *current, &[event])
                    .is_some_and(|t| t.event >= 0)
                    || under(
                        graph,
                        sm.state_index(*current)
                            .and_then(|i| sm.states[i].generator),
                    )
            }
            NodeKind::Wrapper { generator, .. } | NodeKind::ModifierGenerator { generator, .. } => {
                under(graph, *generator)
            }
            NodeKind::Selector {
                generators,
                selected,
            } => {
                let i = self
                    .bound(p, graph, node, "selectedGeneratorIndex")
                    .map_or(i32::from(*selected), |v| v as i32);
                let chosen = usize::try_from(i)
                    .ok()
                    .and_then(|i| generators.get(i))
                    .or(generators.first());
                under(graph, chosen.copied().flatten())
            }
            NodeKind::Blender(b) => b.children.iter().any(|c| under(graph, c.generator)),
            NodeKind::BoneSwitch { .. } => switched(&node.kind).any(|c| under(graph, Some(c))),
            NodeKind::Reference { .. } => p
                .data
                .get(usize::from(graph))
                .and_then(|d| *d.references.get(id as usize)?)
                .is_some_and(|g| under(g, p.graphs.get(usize::from(g)).and_then(|g| g.root))),
            NodeKind::Clip(_)
            | NodeKind::Modifier(_)
            | NodeKind::Sequence { .. }
            | NodeKind::Other => false,
        }
    }

    /// Has a graph not yet updated start in the states `machines`
    /// ([`Instance::machine_states`]) names, at every depth, instead of
    /// its project's. A machine or state the project lacks is ignored.
    pub fn restore(&mut self, machines: &[(u64, i32)]) {
        self.nested.extend(machines.iter().copied());
    }

    /// The `iState` the generators playing in the last update set
    /// (`BSiStateTaggingGenerator`, one still fading out included); 0
    /// when none does.
    pub fn state(&self) -> i32 {
        self.tag.map_or(0, |t| t.state)
    }

    /// The state each running state machine is in, by node.
    pub fn machine_states(&self) -> Vec<(u64, i32)> {
        let mut out: Vec<(u64, i32)> = self
            .slots
            .iter()
            .filter_map(|(k, s)| match s.rt {
                Rt::Machine { current, .. } => Some((*k, current)),
                _ => None,
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// Names of the current states of the active state machines, root
    /// first (for tests and debugging).
    pub fn active_states(&self, p: &Project) -> Vec<String> {
        let mut out: Vec<(u64, String)> = self
            .slots
            .iter()
            .filter_map(|(k, s)| {
                let Rt::Machine { current, .. } = s.rt else {
                    return None;
                };
                let node = p.node((k >> 32) as u16, *k as u32)?;
                let NodeKind::StateMachine(sm) = &node.kind else {
                    return None;
                };
                let st = sm.state_index(current).map(|i| &sm.states[i])?;
                Some((*k, st.name.clone()))
            })
            .collect();
        out.sort();
        out.into_iter().map(|(_, n)| n).collect()
    }

    /// Advances `dt` seconds: delivers the events sent since the last
    /// update, walks the active generators and returns the clips to
    /// blend (weights summing to 1; empty when nothing plays).
    pub fn update(&mut self, p: &Project, dt: f32) -> &[ClipSample] {
        self.tick = self.tick.wrapping_add(1);
        self.events.clear();
        self.taken.clear();
        std::mem::swap(&mut self.events, &mut self.pending);
        self.payloads.clear();
        self.out.clear();
        self.sequences.clear();
        self.visits = 0;
        self.mods.clear();
        self.led.clear();
        self.followed.clear();
        self.tag = None;
        for v in p.time_vars.into_iter().flatten() {
            self.set(v, dt.max(0.0));
        }
        if let Some(root) = p.graphs.first().and_then(|g| g.root) {
            let ctx = Ctx {
                dt: dt.max(0.0),
                weight: 1.0,
                scale: 1.0,
                sync: None,
                sync_from: None,
                param: None,
                mask: None,
                paced: false,
                follower: false,
                entered: None,
                depth: 0,
            };
            self.walk(p, 0, root, ctx);
            // What the walk did not reach is not owed to a later one.
            self.forced.clear();
        }
        self.raise_followed();
        self.run_modifiers(p, dt.max(0.0));
        let tick = self.tick;
        self.slots.retain(|_, s| s.seen == tick);
        self.nested.clear();
        // One sample per animation, time, side and bones (synchronised
        // clips of one animation at several speeds play it at one time).
        let mut i = 0;
        while i < self.out.len() {
            let c = self.out[i];
            if let Some(j) = self.out[..i].iter().position(|o| {
                o.animation == c.animation
                    && o.mask == c.mask
                    && o.paced == c.paced
                    && o.mirrored == c.mirrored
                    && (o.time - c.time).abs() < 1e-4
            }) {
                self.out[j].weight += c.weight;
                self.out[j].raw_weight += c.raw_weight;
                self.out.swap_remove(i);
            } else {
                i += 1;
            }
        }
        // Heaviest pose first (an animation at a time: the samples of
        // one clip under several bone weights are one pose), its samples
        // side by side, heaviest first; at most MAX_CLIPS samples, whole
        // poses only (dropping some of a pose's bone weights would leave
        // those bones to the NIF pose); weights summing to 1.
        let same = |a: &ClipSample, b: &ClipSample| {
            a.animation == b.animation && (a.time - b.time).abs() < 1e-4
        };
        let pose_weight: Vec<f32> = self
            .out
            .iter()
            .map(|c| {
                self.out
                    .iter()
                    .filter(|o| same(o, c))
                    .map(|o| o.weight)
                    .sum()
            })
            .collect();
        // Each sample's pose by its first sample's index.
        let first: Vec<usize> = (0..self.out.len())
            .map(|i| {
                self.out
                    .iter()
                    .position(|o| same(o, &self.out[i]))
                    .unwrap_or(i)
            })
            .collect();
        let mut order: Vec<usize> = (0..self.out.len()).collect();
        let by = |w: f32, v: f32| v.total_cmp(&w);
        // The poses before the additive clips, which are not one.
        let added = |i: usize| p.is_additive(self.out[i].animation);
        order.sort_by(|&a, &b| {
            added(a)
                .cmp(&added(b))
                .then(by(pose_weight[a], pose_weight[b]))
                .then(first[a].cmp(&first[b]))
                .then(by(self.out[a].weight, self.out[b].weight))
        });
        let sorted: Vec<ClipSample> = order.iter().map(|&i| self.out[i]).collect();
        self.out.clear();
        let mut i = 0;
        while i < sorted.len() {
            let n = sorted[i..]
                .iter()
                .take_while(|c| same(c, &sorted[i]))
                .count();
            if self.out.is_empty() {
                // The heaviest pose, however many its samples.
                self.out.extend_from_slice(&sorted[i..i + n.min(MAX_CLIPS)]);
            } else if self.out.len() + n <= MAX_CLIPS {
                self.out.extend_from_slice(&sorted[i..i + n]);
            }
            i += n;
        }
        // Additive clips take no share of the normal blend.
        let normal = |c: &&ClipSample| !p.is_additive(c.animation);
        let mut total: f32 = self.out.iter().filter(normal).map(|c| c.weight).sum();
        if total <= 0.0 {
            total = self.out.iter().map(|c| c.weight).sum();
        }
        if total > 0.0 {
            for c in &mut self.out {
                c.weight /= total;
            }
        }
        &self.out
    }

    /// Whether the node `k` was walked in the previous update (or
    /// already in this one).
    fn is_active(&self, k: u64) -> bool {
        let tick = self.tick;
        self.slots
            .get(&k)
            .is_some_and(|s| s.seen == tick || s.seen == tick.wrapping_sub(1))
    }

    /// The slot of a node, and whether it was walked in the previous
    /// update (or already in this one).
    fn slot(&mut self, k: u64, fresh: Rt) -> (&mut Slot, bool) {
        let tick = self.tick;
        let prev = tick.wrapping_sub(1);
        // A new slot was never seen: not active, whatever the tick.
        let e = self.slots.entry(k).or_insert(Slot {
            seen: tick.wrapping_sub(2),
            rt: fresh,
        });
        let active = e.seen == tick || e.seen == prev;
        if !active {
            e.rt = fresh;
        }
        e.seen = tick;
        (e, active)
    }

    fn bound(&self, p: &Project, graph: u16, node: &Node, member: &str) -> Option<f32> {
        let b = node.binding(member)?;
        let var = *p
            .data
            .get(usize::from(graph))?
            .vars
            .get(usize::try_from(b.variable).ok()?)?;
        let v = self.get(var);
        Some(if b.bit >= 0 {
            ((v as i32 >> b.bit) & 1) as f32
        } else {
            v
        })
    }

    /// The state the variables ask `sm` to start in: its bound
    /// `startStateId`, else, for one of [`SNEAK_MACHINES`] in sync mode on
    /// [`SNEAK_SYNC`] (or of [`MOVING_MACHINES`] on [`MOVING_SYNC`]), that
    /// variable's value.
    fn asked_start(&self, p: &Project, graph: u16, node: &Node, sm: &StateMachine) -> Option<i32> {
        if let Some(v) = self.bound(p, graph, node, "startStateId") {
            return Some(v as i32);
        }
        let follows = if SNEAK_MACHINES.contains(&node.name.as_str()) {
            SNEAK_SYNC
        } else if MOVING_MACHINES.contains(&node.name.as_str()) {
            MOVING_SYNC
        } else {
            return None;
        };
        let vars = &p.data.get(usize::from(graph))?.vars;
        let var = *vars.get(usize::try_from(sm.sync_variable?).ok()?)?;
        (Some(var) == p.variable(follows)).then(|| self.get(var) as i32)
    }

    /// A clip's playback speed: the bound variable's, when it has one
    /// (`weaponSpeedMult`, `turnSpeedMult`), within bounds.
    fn playback_speed(bound: Option<f32>, authored: f32) -> f32 {
        match bound {
            Some(v) if v.is_finite() => v.clamp(0.0, MAX_PLAYBACK_SPEED),
            _ => authored,
        }
    }

    /// The project variable a node's binding of `member` reads or
    /// writes.
    fn binding_var(p: &Project, graph: u16, node: &Node, member: &str) -> Option<u16> {
        let b = node.binding(member)?;
        let var = *p
            .data
            .get(usize::from(graph))?
            .vars
            .get(usize::try_from(b.variable).ok()?)?;
        (var != NO_ID).then_some(var)
    }

    /// Whether `member` of `node` is fed by one of the
    /// [`OWN_SPEED_VARIABLES`].
    fn by_own_speed(p: &Project, graph: u16, node: &Node, member: &str) -> bool {
        Self::binding_var(p, graph, node, member)
            .and_then(|v| p.variables.get(usize::from(v)))
            .is_some_and(|v| {
                OWN_SPEED_VARIABLES
                    .iter()
                    .any(|n| v.name.eq_ignore_ascii_case(n))
            })
    }

    /// Stores an expression's value in a variable: an integer variable
    /// truncates it, a boolean one holds 0 or 1.
    fn assign(&mut self, p: &Project, var: u16, value: f32) {
        let value = if value.is_finite() { value } else { 0.0 };
        let value = match p.variables.get(usize::from(var)).map(|v| v.kind) {
            Some(VariableType::Bool) => f32::from(value != 0.0),
            Some(VariableType::Int8 | VariableType::Int16 | VariableType::Int32) => value.trunc(),
            _ => value,
        };
        self.set(var, value);
    }

    /// Queues the modifiers at and below `id` that run this update: a
    /// list's in order, an event-driven one's while it is on. A modifier
    /// reached twice runs once.
    fn collect(&mut self, p: &Project, graph: u16, id: NodeId, depth: usize) {
        let k = key(graph, id);
        if depth > MAX_DEPTH
            || self.mods.len() >= MAX_MODIFIERS
            || self.slots.get(&k).is_some_and(|s| s.seen == self.tick)
        {
            return;
        }
        let Some(node) = p.node(graph, id) else {
            return;
        };
        let NodeKind::Modifier(m) = &node.kind else {
            return;
        };
        let enable = self
            .bound(p, graph, node, "enable")
            .map_or(m.enable, |v| v != 0.0);
        let local = |e: i32| {
            usize::try_from(e)
                .ok()
                .and_then(|e| p.data.get(usize::from(graph))?.events.get(e))
                .copied()
        };
        let events = &self.events;
        let sent = |e: i32| local(e).is_some_and(|e| events.contains(&e));
        let (turned_on, turned_off) = match &m.kind {
            ModifierKind::EventDriven {
                activate,
                deactivate,
                ..
            } => (sent(*activate), sent(*deactivate)),
            _ => (false, false),
        };
        let fresh = match &m.kind {
            ModifierKind::EventDriven {
                active_by_default, ..
            } => ModState {
                active: *active_by_default,
                ..ModState::default()
            },
            ModifierKind::Damping { .. } => ModState {
                damped: Self::binding_var(p, graph, node, "dampedValue")
                    .map_or(0.0, |v| self.get(v)),
                ..ModState::default()
            },
            _ => ModState::default(),
        };
        let (slot, _) = self.slot(k, Rt::Mod(fresh));
        let Rt::Mod(state) = &mut slot.rt else {
            return;
        };
        if turned_on {
            state.active = true;
        }
        if turned_off {
            state.active = false;
        }
        let on = state.active;
        match &m.kind {
            ModifierKind::List { modifiers } => {
                if enable {
                    for c in modifiers.iter().flatten() {
                        self.collect(p, graph, *c, depth + 1);
                    }
                }
            }
            ModifierKind::EventDriven { modifier, .. } => {
                if enable
                    && on
                    && let Some(c) = modifier
                {
                    self.collect(p, graph, *c, depth + 1);
                }
            }
            _ => {
                if enable {
                    self.mods.push((graph, id));
                }
            }
        }
    }

    /// Runs the modifiers the walk queued, so that their variables are
    /// read by the next update (TODO(unverified): the original's order; see
    /// the module docs): expression assignments, dampers, interpolators
    /// and the `BSIsActiveModifier` flags. Not run: events of
    /// expressions (`event if (condition)`; the host sends the events it
    /// owns), look-at, foot IK, ragdoll, `BSSpeedSamplerModifier` (the
    /// host sets the sampled speed) and the other modifier classes.
    fn run_modifiers(&mut self, p: &Project, dt: f32) {
        let mods = std::mem::take(&mut self.mods);
        let mut flags: Vec<(u16, f32)> = Vec::new();
        let mut closing: Vec<(u64, u16)> = Vec::new();
        for &(graph, id) in &mods {
            let Some(node) = p.node(graph, id) else {
                continue;
            };
            let NodeKind::Modifier(m) = &node.kind else {
                continue;
            };
            match &m.kind {
                ModifierKind::Expressions { .. } => {
                    let list = p
                        .data
                        .get(usize::from(graph))
                        .and_then(|d| d.assignments.get(id as usize));
                    for a in list.into_iter().flatten() {
                        let v = a.expr.eval(&self.vars);
                        self.assign(p, a.var, v);
                    }
                }
                ModifierKind::Damping {
                    kp,
                    ki,
                    kd,
                    scalar: true,
                } => {
                    let (Some(raw), Some(out)) = (
                        self.bound(p, graph, node, "rawValue"),
                        Self::binding_var(p, graph, node, "dampedValue"),
                    ) else {
                        continue;
                    };
                    let Some(Slot {
                        rt: Rt::Mod(state), ..
                    }) = self.slots.get_mut(&key(graph, id))
                    else {
                        continue;
                    };
                    let error = raw - state.damped;
                    state.sum = (state.sum + error).clamp(-MAX_PID_SUM, MAX_PID_SUM);
                    state.damped += kp * error + ki * state.sum + kd * (error - state.previous);
                    state.previous = error;
                    let damped = state.damped;
                    self.assign(p, out, damped);
                }
                ModifierKind::Interp {
                    source,
                    target,
                    gain,
                } => {
                    let read = |s: &Self, member: &str, default: f32| {
                        s.bound(p, graph, node, member).unwrap_or(default)
                    };
                    let (source, target, gain) = (
                        read(self, "source", *source),
                        read(self, "target", *target),
                        read(self, "gain", *gain),
                    );
                    if let Some(out) = Self::binding_var(p, graph, node, "result") {
                        // `gain` of the way per update at 60 a second,
                        // whatever the frame rate. TODO(unverified): that
                        // the original's is per update and not per time.
                        let gain = if gain.is_nan() {
                            0.0
                        } else {
                            1.0 - (1.0 - gain.clamp(0.0, 1.0)).powf(dt.min(1.0) * INTERP_RATE)
                        };
                        self.assign(p, out, source + (target - source) * gain);
                    }
                }
                ModifierKind::IsActive { invert } => {
                    for (name, invert) in IS_ACTIVE_MEMBERS.iter().zip(invert) {
                        if let Some(var) = Self::binding_var(p, graph, node, name) {
                            let on = f32::from(!*invert);
                            self.set(var, on);
                            flags.push((var, 1.0 - on));
                        }
                    }
                }
                ModifierKind::OnDeactivate { event } => {
                    if let Some(e) = Self::event_of(p, graph, *event) {
                        closing.push((key(graph, id), e));
                    }
                }
                ModifierKind::List { .. } | ModifierKind::EventDriven { .. } => {}
                ModifierKind::Damping { scalar: false, .. } => {}
            }
        }
        // A flag whose modifier no longer runs goes back to rest.
        for (var, rest) in std::mem::take(&mut self.flags) {
            if !flags.iter().any(|(v, _)| *v == var) {
                self.set(var, rest);
            }
        }
        self.flags = flags;
        // A modifier that stopped raises its event, unless another that
        // raises the same one still runs: the attack state's `attackStop`
        // would end the killmove or the draw that took over from it.
        // TODO(unverified): that the original sends it then too.
        let before = std::mem::take(&mut self.closing);
        let mut stopped: Vec<u16> = Vec::new();
        for (k, e) in before {
            if !closing.iter().any(|&(c, f)| c == k || f == e) && !stopped.contains(&e) {
                stopped.push(e);
                self.send(e);
            }
        }
        self.closing = closing;
        self.mods = mods;
        self.mods.clear();
    }

    fn walk(&mut self, p: &Project, graph: u16, id: NodeId, ctx: Ctx) {
        self.visits += 1;
        if self.visits > MAX_VISITS || ctx.depth > MAX_DEPTH || ctx.weight < MIN_WEIGHT * 0.1 {
            return;
        }
        let Some(node) = p.node(graph, id) else {
            return;
        };
        let inner = Ctx {
            depth: ctx.depth + 1,
            ..ctx
        };
        match &node.kind {
            NodeKind::StateMachine(sm) => self.machine(p, graph, id, node, sm, inner),
            NodeKind::Clip(_) => self.clip(p, graph, id, node, ctx),
            NodeKind::Blender(b) => self.blender(p, graph, id, node, b, inner),
            NodeKind::Selector {
                generators,
                selected,
            } => {
                self.slot(key(graph, id), Rt::Plain);
                let i = self
                    .bound(p, graph, node, "selectedGeneratorIndex")
                    .map_or(i32::from(*selected), |v| v as i32);
                let pick = usize::try_from(i)
                    .ok()
                    .and_then(|i| generators.get(i))
                    .or(generators.first())
                    .copied()
                    .flatten();
                if let Some(c) = pick {
                    self.walk(
                        p,
                        graph,
                        c,
                        Ctx {
                            param: None,
                            ..inner
                        },
                    );
                }
            }
            NodeKind::Reference { .. } => {
                self.slot(key(graph, id), Rt::Plain);
                let target = p
                    .data
                    .get(usize::from(graph))
                    .and_then(|d| d.references.get(id as usize).copied().flatten());
                if let Some(g) = target
                    && let Some(root) = p.graphs.get(usize::from(g)).and_then(|g| g.root)
                {
                    self.walk(
                        p,
                        g,
                        root,
                        Ctx {
                            param: None,
                            ..inner
                        },
                    );
                }
            }
            NodeKind::Wrapper { generator, tag } => {
                self.slot(key(graph, id), Rt::Plain);
                // Of the tags playing, the greatest priority.
                // TODO(unverified): no source says the engine's rule; it
                // is read off the numbers of the vanilla graphs (guard 15
                // over a swing's 8, sneaking 12 over it).
                if let Some(t) = *tag
                    && self.tag.is_none_or(|w| t.priority > w.priority)
                {
                    self.tag = Some(t);
                }
                let param = self.bound(p, graph, node, "fBlendParameter").or(ctx.param);
                let paced = inner.paced || Self::by_own_speed(p, graph, node, "fBlendParameter");
                if let Some(c) = generator {
                    self.walk(
                        p,
                        graph,
                        *c,
                        Ctx {
                            param,
                            paced,
                            ..inner
                        },
                    );
                }
            }
            NodeKind::ModifierGenerator {
                modifier,
                generator,
            } => {
                self.slot(key(graph, id), Rt::Plain);
                if let Some(m) = modifier {
                    self.collect(p, graph, *m, 0);
                }
                if let Some(c) = generator {
                    self.walk(p, graph, *c, inner);
                }
            }
            NodeKind::BoneSwitch {
                generator,
                children,
            } => {
                self.slot(key(graph, id), Rt::Plain);
                let masks = p
                    .data
                    .get(usize::from(graph))
                    .and_then(|d| d.masks.get(id as usize))
                    .map_or(&[][..], Vec::as_slice);
                let mask_of = |i: usize| masks.get(i).copied().flatten();
                let raised = self.pending.len();
                // The default generator on the other bones, then each
                // child on its own.
                let parts = (generator.iter().map(|&g| (g, mask_of(children.len())))).chain(
                    children
                        .iter()
                        .enumerate()
                        .filter_map(|(i, c)| Some((c.generator?, Some(mask_of(i)?)))),
                );
                for (g, mask) in parts {
                    let mask = p.nested_mask(ctx.mask, mask);
                    self.walk(
                        p,
                        graph,
                        g,
                        Ctx {
                            param: None,
                            mask,
                            ..inner
                        },
                    );
                }
                // The halves play the same stride: an event both raise
                // (a footstep) is one. TODO(unverified): no source read
                // here says whether the engine sends it twice.
                let mut i = raised;
                while i < self.pending.len() {
                    if self.pending[raised..i].contains(&self.pending[i]) {
                        self.pending.remove(i);
                    } else {
                        i += 1;
                    }
                }
            }
            NodeKind::Sequence { .. } => self.sequences.push(key(graph, id)),
            // A modifier is walked through its generator.
            NodeKind::Modifier(_) | NodeKind::Other => {}
        }
    }

    fn machine(
        &mut self,
        p: &Project,
        graph: u16,
        id: NodeId,
        node: &Node,
        sm: &StateMachine,
        ctx: Ctx,
    ) {
        let k = key(graph, id);
        // Entered again by a transition while it still plays (fading
        // out): it goes to the state the transition names, else it may
        // start over ([`Self::restarts`]).
        let restart = ctx.entered.is_some_and(|effect| {
            self.nested.contains_key(&k) && self.is_active(k)
                || self.restarts(p, graph, id, node, sm, effect)
        });
        let forced = (self.forced.remove(&k)).filter(|&s| sm.state_index(s).is_some());
        if let Some(state) = forced.filter(|_| !self.is_active(k)) {
            self.nested.insert(k, state);
        }
        let start = if self.is_active(k) && !restart {
            0
        } else {
            let asked = self
                .nested
                .remove(&k)
                .or_else(|| self.asked_start(p, graph, node, sm));
            asked
                .filter(|s| sm.state_index(*s).is_some())
                .or_else(|| sm.state_index(sm.start_state).map(|_| sm.start_state))
                .or_else(|| sm.states.first().map(|s| s.id))
                .unwrap_or(0)
        };
        // Reached again this update (bone-weighted layers of one shared
        // graph): it plays the state it is in, without taking the
        // update's events or advancing its fade again.
        let again = self.slots.get(&k).is_some_and(|s| s.seen == self.tick);
        let (slot, active) = self.slot(
            k,
            Rt::Machine {
                current: start,
                fade: None,
            },
        );
        let Rt::Machine {
            mut current,
            mut fade,
        } = slot.rt
        else {
            return;
        };
        if restart && active && !again {
            if let Some(i) = sm.state_index(current) {
                self.leave(p, graph, &sm.states[i]);
            }
            current = start;
            fade = None;
        }
        if (!active || (restart && !again))
            && let Some(i) = sm.state_index(current)
        {
            self.enter(p, graph, &sm.states[i]);
        }
        // The state a transition goes to this update, and what its effect
        // says about the machines still playing there.
        let mut entered = None;
        if let Some(to) = forced.filter(|&to| active && !again && to != current) {
            if let Some(i) = sm.state_index(current) {
                self.leave(p, graph, &sm.states[i]);
            }
            current = to;
            fade = None;
            if let Some(i) = sm.state_index(current) {
                self.enter(p, graph, &sm.states[i]);
            }
        } else if active && !again && !restart {
            if let Some(t) = self.pick_transition(p, graph, id, sm, current, &self.events) {
                if let Some(&e) = usize::try_from(t.event)
                    .ok()
                    .and_then(|e| p.data.get(usize::from(graph))?.events.get(e))
                {
                    self.taken.push(e);
                }
                let from = current;
                current = t.to_state;
                // Only back into a state still fading out: one it is
                // already in goes on and takes its own transitions
                // (an idle whose enter clip's event both this machine
                // and the nested one take), and so does what a state
                // it left shares with the next (the horse's body idle
                // under its head shake).
                entered = fade
                    .is_some_and(|f| f.state == current)
                    .then_some(t.self_transition);
                fade = t.blend.filter(|d| *d > 0.0).map(|duration| Fade {
                    state: from,
                    elapsed: 0.0,
                    duration,
                });
                if let Some(i) = sm.state_index(from) {
                    self.leave(p, graph, &sm.states[i]);
                }
                if let Some(i) = sm.state_index(current) {
                    self.enter(p, graph, &sm.states[i]);
                    if t.flags & transition_flags::TO_NESTED_STATE_ID_IS_VALID != 0
                        && let Some(g) = sm.states[i].generator
                        && let Some(inner) = self.first_machine(p, graph, g)
                    {
                        self.nested.insert(inner, t.to_nested_state);
                    }
                }
            } else if let Some(f) = &mut fade {
                f.elapsed += ctx.dt;
            }
        }
        if fade.is_some_and(|f| f.elapsed >= f.duration || f.state == current) {
            fade = None;
        }
        if let Some(s) = self.slots.get_mut(&k) {
            s.rt = Rt::Machine { current, fade };
        }
        let gen_of = |state: i32| sm.state_index(state).and_then(|i| sm.states[i].generator);
        let new_weight = fade.map_or(1.0, |f| (f.elapsed / f.duration).clamp(0.0, 1.0));
        if let Some(f) = fade
            && let Some(g) = gen_of(f.state)
        {
            self.walk(
                p,
                graph,
                g,
                Ctx {
                    weight: ctx.weight * (1.0 - new_weight),
                    param: None,
                    // What fades out goes on as it was.
                    entered: None,
                    ..ctx
                },
            );
        }
        if let Some(g) = gen_of(current) {
            // The state faded to is active from the transition on (its
            // machines take their nested start states and events now),
            // though it has no weight yet.
            self.walk(
                p,
                graph,
                g,
                Ctx {
                    weight: ctx.weight * new_weight.max(MIN_WEIGHT),
                    param: None,
                    entered: entered.or(ctx.entered),
                    ..ctx
                },
            );
        }
    }

    /// Whether a machine a transition enters while it still plays starts
    /// over: by the effect of that transition (`effect`), or, when that
    /// leaves it to the machine, by its own self transition mode. A
    /// machine not playing starts at its start state anyway.
    /// TODO(unverified): from the modes' names only, as is leaving
    /// `BLEND` and the default to the machine
    /// ([`machine_self_transition`]).
    fn restarts(
        &self,
        p: &Project,
        graph: u16,
        id: NodeId,
        node: &Node,
        sm: &StateMachine,
        effect: u8,
    ) -> bool {
        let Some(Slot {
            rt: Rt::Machine { current, .. },
            ..
        }) = self.slots.get(&key(graph, id))
        else {
            return false;
        };
        match effect {
            effect_self_transition::CONTINUE => false,
            effect_self_transition::RESET => true,
            _ => match sm.self_transition {
                machine_self_transition::FORCE_TO_START_STATE => true,
                machine_self_transition::TO_START_STATE => {
                    // Only where a transition leads there.
                    let start = self
                        .asked_start(p, graph, node, sm)
                        .unwrap_or(sm.start_state);
                    sm.state_index(*current).is_some_and(|i| {
                        let ts = &sm.states[i].transitions;
                        ts.iter().chain(&sm.wildcard).any(|t| t.to_state == start)
                    })
                }
                _ => false,
            },
        }
    }

    /// Whether the condition of `t`, parsed in `c`, lets it be taken.
    fn holds(&self, t: &Transition, c: Option<&Option<Arc<Expr>>>) -> bool {
        t.flags & transition_flags::DISABLE_CONDITION != 0
            || t.condition.is_none()
            || c.and_then(|c| c.as_ref())
                .is_some_and(|e| e.eval(&self.vars) != 0.0)
    }

    /// The transition the current state takes this update, if any.
    fn pick_transition<'s>(
        &self,
        p: &Project,
        graph: u16,
        id: NodeId,
        sm: &'s StateMachine,
        current: i32,
        events: &[u16],
    ) -> Option<&'s Transition> {
        let data = p.data.get(usize::from(graph))?;
        let conds = data.conditions.get(id as usize)?;
        let si = sm.state_index(current)?;
        let lists = [
            (&sm.states[si].transitions, conds.get(si)),
            (&sm.wildcard, conds.last()),
        ];
        let ok = |t: &Transition| leads_on(sm, t, Some(current));
        for &ev in events {
            for (list, c) in lists {
                for (i, t) in list.iter().enumerate() {
                    let local = usize::try_from(t.event).ok();
                    let matches = local.and_then(|l| data.events.get(l)) == Some(&ev);
                    if matches && ok(t) && self.holds(t, c.and_then(|c| c.get(i))) {
                        return Some(t);
                    }
                }
            }
        }
        // Transitions taken on their condition alone.
        for (list, c) in lists {
            for (i, t) in list.iter().enumerate() {
                if t.event < 0
                    && t.condition.is_some()
                    && t.flags & transition_flags::DISABLE_CONDITION == 0
                    && ok(t)
                    && self.holds(t, c.and_then(|c| c.get(i)))
                {
                    return Some(t);
                }
            }
        }
        None
    }

    /// The first state machine at or below `id` through wrappers,
    /// selectors and references.
    fn first_machine(&self, p: &Project, graph: u16, id: NodeId) -> Option<u64> {
        let (mut graph, mut id) = (graph, id);
        for _ in 0..MAX_DEPTH {
            let node = p.node(graph, id)?;
            match &node.kind {
                NodeKind::StateMachine(_) => return Some(key(graph, id)),
                NodeKind::Wrapper { generator, .. }
                | NodeKind::BoneSwitch { generator, .. }
                | NodeKind::ModifierGenerator { generator, .. } => id = (*generator)?,
                NodeKind::Selector {
                    generators,
                    selected,
                } => {
                    let i = self
                        .bound(p, graph, node, "selectedGeneratorIndex")
                        .map_or(i32::from(*selected), |v| v as i32);
                    id = usize::try_from(i)
                        .ok()
                        .and_then(|i| generators.get(i))
                        .or(generators.first())
                        .copied()
                        .flatten()?;
                }
                NodeKind::Reference { .. } => {
                    let g = p
                        .data
                        .get(usize::from(graph))?
                        .references
                        .get(id as usize)?
                        .as_ref()?;
                    graph = *g;
                    id = p.graphs.get(usize::from(graph))?.root?;
                }
                _ => return None,
            }
        }
        None
    }

    /// The project event a graph's local event id `e` stands for.
    fn event_of(p: &Project, graph: u16, e: i32) -> Option<u16> {
        let d = p.data.get(usize::from(graph))?;
        usize::try_from(e)
            .ok()
            .and_then(|e| d.events.get(e))
            .copied()
    }

    fn enter(&mut self, p: &Project, graph: u16, state: &crate::behavior::State) {
        self.raise(p, graph, &state.enter_events);
        for (e, text) in &state.enter_payloads {
            self.carry(p, graph, *e, text);
        }
    }

    fn leave(&mut self, p: &Project, graph: u16, state: &crate::behavior::State) {
        self.raise(p, graph, &state.exit_events);
        for (e, text) in &state.exit_payloads {
            self.carry(p, graph, *e, text);
        }
    }

    /// Notes the text a raised event carries ([`Instance::payloads`]).
    fn carry(&mut self, p: &Project, graph: u16, event: i32, text: &str) {
        if let Some(e) = Self::event_of(p, graph, event)
            && self.payloads.len() < MAX_PAYLOADS
        {
            self.payloads.push((e, text.to_owned()));
        }
    }

    fn raise(&mut self, p: &Project, graph: u16, events: &[i32]) {
        for &e in events {
            if let Some(g) = Self::event_of(p, graph, e) {
                self.send(g);
            }
        }
    }

    /// Notes what a sync leader's clip carries, so that the followers'
    /// copies of those events are dropped.
    fn lead(&mut self, p: &Project, graph: u16, id: NodeId, c: &Clip) {
        let k = key(graph, id);
        let triggers = c.triggers.iter();
        let triggers = triggers.filter_map(|t| Self::event_of(p, graph, t.event));
        let notes = p
            .data
            .get(usize::from(graph))
            .and_then(|d| d.annotations.get(id as usize));
        let notes = notes.into_iter().flatten().map(|&(_, e)| e);
        let room = MAX_SYNC_EVENTS.saturating_sub(self.led.len());
        self.led
            .extend(triggers.chain(notes).take(room).map(|e| (k, e)));
    }

    /// Sends what the sync followers raised and no leader carries (a clip
    /// that also leads, reached twice, keeps its own).
    fn raise_followed(&mut self) {
        for i in 0..self.followed.len() {
            let (clip, event) = self.followed[i];
            let leads = self.led.contains(&(clip, event));
            if leads || !self.led.iter().any(|&(_, e)| e == event) {
                self.send(event);
            }
        }
    }

    /// A clip's length after cropping, at speed 1.
    fn clip_length(p: &Project, graph: u16, id: NodeId, node: &Node) -> f32 {
        let NodeKind::Clip(c) = &node.kind else {
            return UNKNOWN_LENGTH;
        };
        let full = p
            .clip_animation(graph, id)
            .map(|a| p.length(a))
            .filter(|l| *l > 0.0)
            .unwrap_or(UNKNOWN_LENGTH);
        (full - c.crop_start.max(0.0) - c.crop_end.max(0.0)).max(1e-3)
    }

    fn clip(&mut self, p: &Project, graph: u16, id: NodeId, node: &Node, ctx: Ctx) {
        let NodeKind::Clip(c) = &node.kind else {
            return;
        };
        let len = Self::clip_length(p, graph, id, node);
        let held = self.held && c.mode == ClipMode::UserControlled;
        let start = match held {
            true if c.time_fraction.is_nan() => 0.0,
            true => c.time_fraction.clamp(0.0, 1.0) * len,
            false => c.start_time.clamp(0.0, len),
        };
        if ctx.sync.is_some() && !ctx.follower {
            self.lead(p, graph, id, c);
        }
        // Reached again this update (two parents): it plays at the time it
        // has already, without advancing or triggering again.
        if let Some(Slot {
            rt: Rt::Clip { time },
            seen,
        }) = self.slots.get(&key(graph, id))
            && *seen == self.tick
        {
            let time = *time;
            if let Some(animation) = p.clip_animation(graph, id) {
                self.out.push(ClipSample {
                    animation,
                    time: c.crop_start.max(0.0) + time,
                    weight: ctx.weight,
                    raw_weight: ctx.weight * ctx.scale,
                    mask: ctx.mask,
                    paced: ctx.paced,
                    mirrored: c.flags & clip_flags::MIRROR != 0,
                });
            }
            return;
        }
        let speed = Self::playback_speed(
            self.bound(p, graph, node, "playbackSpeed"),
            c.playback_speed,
        );
        // Entered again while it still plays out: a clip played once plays
        // anew, as a new transition blends to it
        // (`CONTINUE_IF_CYCLIC_BLEND_IF_ACYCLIC`).
        if c.mode == ClipMode::SinglePlay && Self::replays(ctx) {
            self.slots.remove(&key(graph, id));
        }
        let (slot, active) = self.slot(key(graph, id), Rt::Clip { time: start });
        let Rt::Clip { time: before } = slot.rt else {
            return;
        };
        let raw = match ctx.sync {
            // A single-play clip never goes back: a synchronised cycle
            // that wrapped leaves it at its end.
            Some(phase) if c.mode == ClipMode::SinglePlay && active && phase * len < before => len,
            Some(phase) => phase * len,
            // Activated this update: from its start time.
            None if !active => start + ctx.dt * speed,
            None => before + ctx.dt * speed,
        };
        let time = match c.mode {
            ClipMode::UserControlled if held => start,
            ClipMode::SinglePlay => raw.clamp(0.0, len),
            ClipMode::PingPong => {
                let t = raw.rem_euclid(2.0 * len);
                if t > len { 2.0 * len - t } else { t }
            }
            _ => {
                if ctx.sync.is_some() {
                    raw.clamp(0.0, len)
                } else {
                    raw.rem_euclid(len)
                }
            }
        };
        slot.rt = Rt::Clip { time };
        // Triggers passed since the last update (the first update fires
        // those at the start time).
        let notes = p
            .data
            .get(usize::from(graph))
            .and_then(|d| d.annotations.get(id as usize))
            .map_or(&[][..], Vec::as_slice);
        if !c.triggers.is_empty() || !notes.is_empty() {
            // A clip joining a synchronised cycle already under way (a
            // blend's child gaining weight) passes only what the cycle
            // passed this update, not all of it from the start.
            let from = match (active, ctx.sync, ctx.sync_from) {
                (true, ..) => before,
                (false, Some(phase), Some(last)) if last > phase => (last - 1.0) * len,
                (false, Some(_), Some(last)) => last * len,
                _ => start - 1e-4,
            };
            let looping = !matches!(c.mode, ClipMode::SinglePlay);
            // A synchronised loop is placed by phase: going back means it
            // wrapped into its next lap.
            let to = if looping && ctx.sync.is_some() && active && raw < before {
                raw + len
            } else {
                raw
            };
            // On its first update a clip has played no earlier lap: a
            // trigger at the very end of a loop is not one at its start.
            let first = !active && (ctx.sync.is_none() || ctx.sync_from.is_none());
            let passed = |at: f32| {
                if looping && len > 0.0 {
                    // Unwrapped times: any lap's copy of the trigger.
                    let lap = ((to - at) / len).floor();
                    let last = at + lap * len;
                    !(first && lap < 0.0) && last > from && last <= to
                } else {
                    at > from && at <= to
                }
            };
            let mut fire = Vec::new();
            for (i, t) in c.triggers.iter().enumerate() {
                let at = if t.relative_to_end {
                    len + t.local_time
                } else {
                    t.local_time
                };
                if passed(at) {
                    fire.extend(Self::event_of(p, graph, t.event));
                    if let Some((_, text)) = c.payloads.iter().find(|x| x.0 == i) {
                        self.carry(p, graph, t.event, text);
                    }
                }
            }
            for &(at, event) in notes {
                if passed(at - c.crop_start.max(0.0)) {
                    fire.push(event);
                }
            }
            for event in fire {
                if !ctx.follower {
                    self.send(event);
                } else if self.followed.len() < MAX_SYNC_EVENTS {
                    self.followed.push((key(graph, id), event));
                }
            }
        }
        if let Some(animation) = p.clip_animation(graph, id) {
            self.out.push(ClipSample {
                animation,
                time: c.crop_start.max(0.0) + time,
                weight: ctx.weight,
                raw_weight: ctx.weight * ctx.scale,
                mask: ctx.mask,
                paced: ctx.paced,
                mirrored: c.flags & clip_flags::MIRROR != 0,
            });
        }
    }

    /// Weights of a blender's children for parameter `param`.
    fn child_weights(
        &self,
        p: &Project,
        graph: u16,
        b: &Blender,
        param: f32,
        out: &mut Vec<f32>,
    ) -> f32 {
        out.clear();
        let weight_of = |c: &crate::behavior::BlenderChild| {
            c.bindings
                .iter()
                .find(|x| !x.property && x.member == "weight")
                .and_then(|x| {
                    let d = p.data.get(usize::from(graph))?;
                    let v = *d.vars.get(usize::try_from(x.variable).ok()?)?;
                    Some(self.get(v))
                })
                .unwrap_or(c.weight)
        };
        let n = b.children.len();
        out.resize(n, 0.0);
        if n == 0 {
            return 1.0;
        }
        if b.flags & blender_flags::PARAMETRIC_BLEND != 0 {
            let mut order: Vec<(f32, usize)> = b
                .children
                .iter()
                .enumerate()
                .map(|(i, c)| (weight_of(c), i))
                .collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            let cyclic = b.flags & blender_flags::IS_PARAMETRIC_BLEND_CYCLIC != 0
                && b.max_cyclic > b.min_cyclic;
            if cyclic {
                let range = b.max_cyclic - b.min_cyclic;
                let x = (param - b.min_cyclic).rem_euclid(range) + b.min_cyclic;
                // The pair around x, wrapping from the last to the first.
                let mut lo = order.len() - 1;
                for (k, (pos, _)) in order.iter().enumerate() {
                    if *pos <= x {
                        lo = k;
                    }
                }
                let hi = (lo + 1) % order.len();
                let (a, b2) = (order[lo].0, order[hi].0);
                let span = (b2 - a).rem_euclid(range);
                let along = (x - a).rem_euclid(range);
                let f = if span > 1e-6 {
                    (along / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                out[order[lo].1] += 1.0 - f;
                out[order[hi].1] += f;
            } else {
                let first = order[0].0;
                let last = order[order.len() - 1].0;
                // Not `clamp`: a position that is no number would be a bound.
                let x = param.max(first).min(last);
                let hi = order
                    .iter()
                    .position(|(pos, _)| *pos >= x)
                    .unwrap_or(order.len() - 1);
                let lo = hi.saturating_sub(1);
                let (a, b2) = (order[lo].0, order[hi].0);
                let f = if b2 - a > 1e-6 {
                    ((x - a) / (b2 - a)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                out[order[lo].1] += 1.0 - f;
                out[order[hi].1] += f;
            }
        } else {
            // Children blending only some bones keep their weight: their
            // clips carry the bones ([`ClipSample::mask`]).
            for (o, c) in out.iter_mut().zip(&b.children) {
                *o = weight_of(c).max(0.0);
            }
            if out.iter().all(|w| *w <= 0.0) {
                out[0] = 1.0;
            }
            let total: f32 = out.iter().sum();
            if total > 1.0 {
                for o in out.iter_mut() {
                    *o /= total;
                }
                return total;
            }
        }
        1.0
    }

    fn param(&self, p: &Project, graph: u16, node: &Node, b: &Blender, ctx: &Ctx) -> f32 {
        ctx.param
            .or_else(|| self.bound(p, graph, node, "blendParameter"))
            .unwrap_or(b.blend_parameter)
    }

    /// Cycle length (seconds) of a generator at its playback speed.
    /// Each node looked at costs one of `budget` (a graph that loops back
    /// on itself must not cost more than a bounded walk).
    fn cycle(
        &self,
        p: &Project,
        graph: u16,
        id: NodeId,
        depth: usize,
        param: Option<f32>,
        budget: &mut usize,
    ) -> f32 {
        if *budget == 0 || depth > 16 {
            return UNKNOWN_LENGTH;
        }
        *budget -= 1;
        let Some(node) = p.node(graph, id) else {
            return UNKNOWN_LENGTH;
        };
        match &node.kind {
            NodeKind::Clip(c) => {
                let speed = Self::playback_speed(
                    self.bound(p, graph, node, "playbackSpeed"),
                    c.playback_speed,
                );
                Self::clip_length(p, graph, id, node) / speed.abs().max(1e-3)
            }
            NodeKind::Blender(b) => {
                let ctx = Ctx {
                    dt: 0.0,
                    weight: 1.0,
                    scale: 1.0,
                    sync: None,
                    sync_from: None,
                    param,
                    mask: None,
                    paced: false,
                    follower: false,
                    entered: None,
                    depth: 0,
                };
                let x = self.param(p, graph, node, b, &ctx);
                let mut w = Vec::new();
                let _ = self.child_weights(p, graph, b, x, &mut w);
                // Weighted mean of the rates (1 / length).
                let (mut rate, mut total) = (0.0, 0.0);
                for (c, wi) in b.children.iter().zip(&w) {
                    if *wi > MIN_WEIGHT
                        && let Some(g) = c.generator
                    {
                        rate += wi / self.cycle(p, graph, g, depth + 1, None, budget).max(1e-3);
                        total += wi;
                    }
                }
                if total > 0.0 && rate > 0.0 {
                    total / rate
                } else {
                    UNKNOWN_LENGTH
                }
            }
            NodeKind::Wrapper {
                generator: Some(g), ..
            } => {
                let param = self.bound(p, graph, node, "fBlendParameter").or(param);
                self.cycle(p, graph, *g, depth + 1, param, budget)
            }
            NodeKind::BoneSwitch {
                generator: Some(g), ..
            }
            | NodeKind::ModifierGenerator {
                generator: Some(g), ..
            } => self.cycle(p, graph, *g, depth + 1, param, budget),
            _ => UNKNOWN_LENGTH,
        }
    }

    /// Whether every clip a generator reaches through blenders and
    /// wrappers plays once ([`ClipMode::SinglePlay`]); false for anything
    /// else, or past `budget` nodes.
    fn plays_once(
        &self,
        p: &Project,
        graph: u16,
        id: NodeId,
        depth: usize,
        budget: &mut usize,
    ) -> bool {
        if *budget == 0 || depth > 16 {
            return false;
        }
        *budget -= 1;
        match p.node(graph, id).map(|n| &n.kind) {
            Some(NodeKind::Clip(c)) => c.mode == ClipMode::SinglePlay,
            Some(NodeKind::Blender(b)) => {
                let mut any = false;
                for g in b.children.iter().filter_map(|c| c.generator) {
                    if !self.plays_once(p, graph, g, depth + 1, budget) {
                        return false;
                    }
                    any = true;
                }
                any
            }
            Some(
                NodeKind::Wrapper {
                    generator: Some(g), ..
                }
                | NodeKind::BoneSwitch {
                    generator: Some(g), ..
                }
                | NodeKind::ModifierGenerator {
                    generator: Some(g), ..
                },
            ) => self.plays_once(p, graph, *g, depth + 1, budget),
            // Whichever state it is in.
            Some(NodeKind::StateMachine(sm)) => {
                let mut any = false;
                for g in sm.states.iter().filter_map(|s| s.generator) {
                    if !self.plays_once(p, graph, g, depth + 1, budget) {
                        return false;
                    }
                    any = true;
                }
                any
            }
            // Whichever it picks (the unequip clips by weapon type).
            Some(NodeKind::Selector { generators, .. }) => {
                let mut any = false;
                for &g in generators.iter().flatten() {
                    if !self.plays_once(p, graph, g, depth + 1, budget) {
                        return false;
                    }
                    any = true;
                }
                any
            }
            _ => false,
        }
    }

    /// Whether a transition into here lets what plays once play anew.
    fn replays(ctx: Ctx) -> bool {
        ctx.entered
            .is_some_and(|e| e != effect_self_transition::CONTINUE)
    }

    fn blender(&mut self, p: &Project, graph: u16, id: NodeId, node: &Node, b: &Blender, ctx: Ctx) {
        let param = self.param(p, graph, node, b, &ctx);
        let mut weights = Vec::new();
        let scale = self.child_weights(p, graph, b, param, &mut weights);
        let sync = b.flags & blender_flags::SYNC != 0;
        // Reached again this update: at the phase it has already.
        let again = self
            .slots
            .get(&key(graph, id))
            .is_some_and(|s| s.seen == self.tick);
        // A synchronised blend of clips played once keeps their time in
        // its phase: entered again, it starts over with them.
        if sync
            && !again
            && Self::replays(ctx)
            && self.plays_once(p, graph, id, 0, &mut { MAX_CYCLE_VISITS })
        {
            self.slots.remove(&key(graph, id));
        }
        let (slot, active) = self.slot(key(graph, id), Rt::Blend { phase: 0.0 });
        let Rt::Blend { phase: before } = slot.rt else {
            return;
        };
        let phase = match ctx.sync {
            Some(ph) => ph,
            None if again => before,
            None if sync => {
                // Counted against the update's visits.
                let mut budget = MAX_CYCLE_VISITS.min(MAX_VISITS.saturating_sub(self.visits));
                let allowed = budget;
                let cycle = self
                    .cycle(p, graph, id, 0, ctx.param, &mut budget)
                    .max(1e-3);
                self.visits += allowed - budget;
                if active {
                    let next = before + ctx.dt / cycle;
                    // A blend of single-play clips (an attack placed by
                    // direction) plays once: it holds its end instead of
                    // wrapping, so the end triggers fire.
                    if next >= 1.0 && {
                        let mut budget = MAX_CYCLE_VISITS;
                        self.plays_once(p, graph, id, 0, &mut budget)
                    } {
                        1.0
                    } else {
                        next.rem_euclid(1.0)
                    }
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        if let Some(s) = self.slots.get_mut(&key(graph, id)) {
            s.rt = Rt::Blend { phase };
        }
        let paced = ctx.paced || Self::by_own_speed(p, graph, node, "blendParameter");
        let (child_sync, child_from) = if ctx.sync.is_none() && sync {
            (Some(phase), active.then_some(before))
        } else {
            (ctx.sync, ctx.sync_from)
        };
        let masks = p
            .data
            .get(usize::from(graph))
            .and_then(|d| d.masks.get(id as usize))
            .map_or(&[][..], Vec::as_slice);
        // In a synchronised blend the children's feet are one pair of
        // feet: the heaviest child (the first of equals) leads.
        let leader = child_sync.and_then(|_| {
            let playing = weights.iter().enumerate().zip(&b.children);
            playing
                .filter(|((_, w), c)| **w > MIN_WEIGHT && c.generator.is_some())
                .map(|((i, w), _)| (i, *w))
                .fold(None, |best: Option<(usize, f32)>, (i, w)| match best {
                    Some((_, most)) if most >= w => best,
                    _ => Some((i, w)),
                })
                .map(|(i, _)| i)
        });
        let clip_beside = self.weightless
            && b.children.iter().any(|c| {
                let child = c.generator.and_then(|g| p.node(graph, g));
                matches!(child.map(|n| &n.kind), Some(NodeKind::Clip(_)))
            });
        for (i, (c, w)) in b.children.iter().zip(weights).enumerate() {
            if clip_beside
                && w <= MIN_WEIGHT
                && c.weight == 0.0
                && c.bindings.is_empty()
                && let Some(g) = c.generator
                && matches!(
                    p.node(graph, g).map(|n| &n.kind),
                    Some(NodeKind::Sequence { .. })
                )
            {
                self.sequences.push(key(graph, g));
            }
            if w > MIN_WEIGHT
                && let Some(g) = c.generator
            {
                let mask = p.nested_mask(ctx.mask, masks.get(i).copied().flatten());
                self.walk(
                    p,
                    graph,
                    g,
                    Ctx {
                        weight: ctx.weight * w,
                        scale: ctx.scale * scale,
                        sync: child_sync,
                        sync_from: child_from,
                        param: None,
                        mask,
                        paced,
                        follower: ctx.follower || leader.is_some_and(|l| l != i),
                        ..ctx
                    },
                );
            }
        }
    }
}
