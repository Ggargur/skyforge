//! The player's own behavior graph, third person: the player's race's
//! project (`defaultmale.hkx` / `defaultfemale.hkx` for the humans) driven
//! by what the player does, so its body animates as an NPC's does.
//!
//! Each frame the host gives a [`PlayerFrame`] (where the feet are, the
//! facing, the speed on the ground, whether it is on the ground, sprints,
//! sneaks, and the weapon out) and what the player did ([`PlayerAct`]).
//! Locomotion (walk, run, turn, the gait events) goes through the same
//! [`Animator`] as the NPCs'; the rest is the change between frames
//! turned into graph events and variables ([`changes`], [`act_commands`]).
//! The names are the ones the vanilla human graph knows (its event and
//! variable lists, as the community's behavior editors show them):
//!
//! * sneaking: `iIsInSneak` 1 with `SneakStart` (told again while it lasts,
//!   but not during a block), 0 with `SneakStop`;
//! * sprinting (moving, not sneaking): `SprintStart` / `SprintStop`;
//! * the weapon out: `iRightHandEquipped` / `iLeftHandEquipped` (0 with
//!   it away), `iRightHandType` / `iLeftHandType` (the graph's
//!   own numbering, not the `WEAP` animation types:
//!   [`crate::player_body::graph_hand_type`]; 8 a staff, 9 a spell, 10 a
//!   shield), `bEquipOK` and `WeapEquip`, or for spells and staves
//!   ([`readies_magic`]) `Magic_Equip` and, with the hands up, the force
//!   equips; put away: `Unequip`;
//! * jumping: `JumpStandingStart` standing, `JumpDirectionalStart`
//!   moving; off a ledge without a jump `JumpFall`; landing `JumpLand`
//!   (`JumpLandDirectional` moving);
//! * attacks: the swing's event ([`Swing::event`]; a power attack while
//!   moving goes the way the player moves, [`attack_event`]), `bashStart`; the
//!   block `iWantBlock` with `blockStart` / `blockStop`; the bow
//!   `bowAttackStart` (`crossbowAttackStart`) and `attackRelease`
//!   (`attackStop` for a draw called off);
//! * casting: `bWantCastRight` with `BeginCastRight` (the left hand's
//!   `bWantCastLeft`, `BeginCastLeft`), then the events of the spell's
//!   start, charge and release (`cast.rs`); with no hand casting,
//!   `CastStop`, which the CK wiki's "Animation Events"
//!   (<https://ck.uesp.net/wiki/Animation_Events>) lists as what a stopped
//!   cast raises.
//!
//! `moveStart` is told when the movement starts, and again whenever a
//! state the graph is in would take it while the player moves (not during
//! a block): the states of an attack, a draw, a cast or a block end in
//! standing ones, which would leave the player gliding in its idle.
//!
//! Swimming: `SwimStart` / `SwimStop` with `bInSwimState` 1 / 0 (the
//! root behavior's `Swim_State`; its locomotion goes by `moveStart`,
//! `Direction` and `SpeedSampled` as on land). A fall that ends in water
//! has no landing. The event is sent again until a state takes it: one
//! that comes just as the jump's state gives way to the fall's is lost.
//!
//! `i1stPerson` is 0 in the third-person graph. The first person view
//! model plays the first person project (`_1stperson/firstperson.hkx`)
//! through a second graph ([`PlayerGraph::first_person`], with
//! `i1stPerson` at 1) told the same frames and acts. Furniture (sitting) is the
//! [`Animator`]'s pose, as for the NPCs.
//!
//! The graph raises its clips' events as it plays them: the host passes
//! them to the scripts registered for the player's animation events and
//! times the player's footsteps by its `Foot...` events
//! ([`PlayerGraph::raised_events`]). An attack's clips move the player by
//! their root motion ([`PlayerGraph::take_root_motion`]).
//!
//! Unverified: that the spell leaves when the key is let go (the release
//! clip raises `MRh_SpellFire_Event` a moment later); sending `WeapEquip` again when a weapon
//! changes while drawn, and which force equip when a spell does
//! (chosen by `equip_event`); `JumpFall` for a fall without a jump, after
//! [`AIRBORNE_LAND`] in the air (a step down stays on the ground); telling
//! the stance again for [`LAND_SETTLE`] after a landing. TODO(unverified):
//! how the engine gets a moving player out of a standing state is not known;
//! telling `moveStart` again is this port's way.

pub(crate) mod cast;

use std::sync::Arc;

use glam::Vec3;
use sky_hkx::graph::{ClipSample, Project};
use sky_physics::Speeds;
use sky_render::ClipMix;

use crate::animation::{Animator, Pose, START_SPEED};
use crate::combat::Swing;
use crate::physics::StateSpeeds;
use crate::root_motion::Offset;
pub use cast::CastPose;

/// The graph's hand type of a staff, of a spell, and of a shield in the
/// left hand.
pub const HAND_STAFF: u8 = 8;
pub const HAND_MAGIC: u8 = 9;
pub const HAND_SHIELD: u8 = 10;
pub const HAND_TORCH: u8 = 11;
/// Seconds in the air before a fall without a jump counts (a step down a
/// stair is not a fall).
pub const AIRBORNE_LAND: f32 = 0.25;
/// Seconds after a landing that the graph is told the stance again (see
/// [`PlayerGraph::update`]). TODO(unverified): the engine's own handling
/// of a landing is not known.
pub const LAND_SETTLE: f32 = 0.3;
/// Seconds an event for the hands is told again until a state takes it:
/// longer than a state of the human graphs that does not hear it lasts
/// (their equips and unequips). This port's choice.
const HANDS_OWED: f32 = 3.0;

/// An event no state took yet.
#[derive(Debug, Clone, Copy)]
struct Owed {
    event: &'static str,
    /// Seconds since it was first told.
    elapsed: f32,
}

/// A jump from the key until its landing.
#[derive(Debug, Clone, Copy, Default)]
struct Jumping {
    /// Seen off the ground.
    left: bool,
    /// Seconds on the ground without having left it.
    waited: f32,
}

/// What a landing still owes the graph.
#[derive(Debug, Clone, Copy)]
struct Landing {
    /// The land event, until a state takes it.
    unsent: Option<&'static str>,
    /// Seconds since the landing.
    elapsed: f32,
}

/// The weapons out: the graph's hand types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hands {
    pub right: u8,
    pub left: u8,
}

impl Hands {
    /// With a torch in the left hand (hand type 11), where nothing in the
    /// right takes both.
    pub fn with_torch(mut self, torch: bool) -> Hands {
        if torch && !crate::player_body::takes_both_hands(self.right) {
            self.left = HAND_TORCH;
        }
        self
    }
}

/// The player as the host sees it this frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerFrame {
    pub feet: Vec3,
    /// Facing (radians counter-clockwise from +x).
    pub yaw: f32,
    /// Horizontal speed (units/s).
    pub speed: f32,
    pub grounded: bool,
    pub sprinting: bool,
    pub sneaking: bool,
    pub swimming: bool,
    /// The weapons out; `None`: put away.
    pub drawn: Option<Hands>,
    /// The furniture pose it holds.
    pub pose: Option<Pose>,
    /// What each hand (left, right) casts; [`crate::ai::AiDriver`] fills
    /// it from the fight.
    pub casting: [Option<CastPose>; 2],
}

/// One thing the player does (from its keys).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerAct {
    Jump,
    Attack {
        swing: Swing,
        power: bool,
    },
    /// An attack out of a sprint, by its idle's event
    /// ([`crate::combat::Combat::player_press`]).
    SprintAttack(&'static str),
    Bash,
    PowerBash,
    Block(bool),
    /// Start drawing the bow (or crossbow).
    BowDraw {
        crossbow: bool,
    },
    BowRelease,
    /// The draw ends with no arrow loosed (paralysed, dead).
    BowCancel,
    /// Start casting (`true`) or let go, with the right hand (`right`)
    /// or the left.
    Cast {
        right: bool,
        on: bool,
    },
    /// The spell charged in the hand went: its release plays.
    CastFire {
        right: bool,
    },
    /// Staggered, `magnitude` strong when an effect says (else the graph
    /// keeps its own).
    Stagger {
        magnitude: Option<f32>,
    },
}

/// What the graph is told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmd {
    Event(&'static str),
    Var(&'static str, f32),
}

/// The state the graph was last told of, compared frame to frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stance {
    pub moving: bool,
    /// Where it moves (or last moved) relative to its facing, a fraction
    /// of a turn clockwise (0 forward, 0.25 right).
    pub direction: f32,
    /// Off the ground: after a jump at once, falling after
    /// [`AIRBORNE_LAND`].
    pub airborne: bool,
    /// The jump key started this time in the air.
    pub jumped: bool,
    pub sprinting: bool,
    pub sneaking: bool,
    pub swimming: bool,
    pub drawn: Option<Hands>,
}

/// The graph's events and variables for going from `was` to `now`, in
/// the order they are sent (variables before the event that reads them).
pub fn changes(was: &Stance, now: &Stance) -> Vec<Cmd> {
    let mut out = Vec::new();
    let swim = (now.swimming != was.swimming).then(|| {
        [
            Cmd::Var("bInSwimState", f32::from(u8::from(now.swimming))),
            Cmd::Event(if now.swimming {
                "SwimStart"
            } else {
                "SwimStop"
            }),
        ]
    });
    if now.sneaking != was.sneaking {
        out.push(Cmd::Var("iIsInSneak", f32::from(u8::from(now.sneaking))));
        out.push(Cmd::Event(if now.sneaking {
            "SneakStart"
        } else {
            "SneakStop"
        }));
    }
    let sprint = |s: &Stance| s.sprinting && s.moving && !s.sneaking;
    if sprint(now) != sprint(was) {
        out.push(Cmd::Event(if sprint(now) {
            "SprintStart"
        } else {
            "SprintStop"
        }));
    }
    match (was.drawn, now.drawn) {
        (None, Some(h)) => out.extend(equip(None, h)),
        (Some(a), Some(b)) if a != b => out.extend(equip(Some(a), b)),
        (Some(_), None) => {
            out.extend(equipped(None));
            out.push(Cmd::Event("Unequip"));
        }
        _ => {}
    }
    out.extend(swim.into_iter().flatten());
    if now.airborne && !was.airborne && !now.jumped {
        out.push(Cmd::Event("JumpFall"));
    }
    if was.airborne && !now.airborne && !now.swimming {
        out.push(Cmd::Event(land_event(now)));
    }
    out
}

/// The stance events told again while it lasts. A locomotion or drawn
/// state machine entered since the edge (`moveStart`, a draw finishing)
/// that does not start by `iIsInSneak` ([`sky_hkx::graph::SNEAK_SYNC`])
/// starts in its standing or running state, so it hears `SneakStart` or
/// `SprintStart` only now; a graph already sneaking or sprinting takes
/// neither. In the air the jump states are left alone, and so is a block
/// (`blocking`): in first person its state machine does take `SneakStart`,
/// and leaves the block's pose for the sneaking idle.
fn held(was: &Stance, now: &Stance, blocking: bool) -> Option<Cmd> {
    if blocking || now.airborne || was.airborne {
        return None;
    }
    if now.sneaking {
        return was.sneaking.then_some(Cmd::Event("SneakStart"));
    }
    let sprint = |s: &Stance| s.sprinting && s.moving && !s.sneaking;
    (sprint(was) && sprint(now)).then_some(Cmd::Event("SprintStart"))
}

fn land_event(now: &Stance) -> &'static str {
    if now.moving {
        "JumpLandDirectional"
    } else {
        "JumpLand"
    }
}

/// Whether the hands are readied by the magic states: a spell or a staff
/// in the right one, or a staff in the left beside an empty right. The
/// left hand's spell goes with the weapon's states, beside a weapon or an
/// empty right hand: only they take that fist's swing (`1hm_behavior.hkx`,
/// `AttackStartH2HRight`).
pub fn readies_magic(h: Hands) -> bool {
    let magic = |t| t == HAND_MAGIC || t == HAND_STAFF;
    magic(h.right) || (h.right == 0 && h.left == HAND_STAFF)
}

/// The event that raises `now`, with the hands down (`was` `None`) or up.
/// The root behavior (`0_master.hkx`) has `Magic_Equip` for the magic
/// states, `WeapEquip` for the weapon's, neither of which its raised
/// states hear (of the player), and takes from anywhere
/// `MagicWeap_ForceEquip` (to a weapon) and `MagicForceEquip`, `...Left`
/// and `...Right` (to magic: both hands replaced, or one).
/// TODO(unverified): which of them the engine sends is not known; here the
/// hand that changed picks, and a weapon swapped for another is told
/// `WeapEquip` as before.
fn equip_event(was: Option<Hands>, now: Hands) -> &'static str {
    match was {
        None if readies_magic(now) => "Magic_Equip",
        Some(was) if readies_magic(now) => match (was.right != now.right, was.left != now.left) {
            (true, false) => "MagicForceEquipRight",
            (false, true) => "MagicForceEquipLeft",
            _ => "MagicForceEquip",
        },
        Some(was) if readies_magic(was) => "MagicWeap_ForceEquip",
        _ => "WeapEquip",
    }
}

pub(crate) fn equip(was: Option<Hands>, h: Hands) -> [Cmd; 6] {
    let [right, left] = equipped(Some(h));
    [
        Cmd::Var("iRightHandType", f32::from(h.right)),
        Cmd::Var("iLeftHandType", f32::from(h.left)),
        right,
        left,
        Cmd::Var("bEquipOK", 1.0),
        Cmd::Event(equip_event(was, h)),
    ]
}

/// `iRightHandEquipped` / `iLeftHandEquipped` with `drawn` out (0, bare
/// hands, with the weapon away). The sprint blends an arm each from them,
/// and the jump, landing and shout selectors read the right one. They
/// count as the hand types do (the clips each value leads to), but a
/// weapon that takes both hands is in both: the left arm's selector has
/// the greatsword's, battleaxe's, bow's and crossbow's own sprints, which
/// no left hand reaches otherwise. TODO(unverified): that the engine fills
/// the left one so, and that it clears both when the weapon goes away.
fn equipped(drawn: Option<Hands>) -> [Cmd; 2] {
    let (right, left) = drawn.map_or((0, 0), |h| {
        let both = crate::player_body::takes_both_hands(h.right);
        (h.right, if both { h.right } else { h.left })
    });
    [
        Cmd::Var("iRightHandEquipped", f32::from(right)),
        Cmd::Var("iLeftHandEquipped", f32::from(left)),
    ]
}

/// What the graph picks its clips by with a weapon out, and goes back to
/// its stance by (after a landing, a stagger and the like): [`equipped`],
/// and its conditions read `bAttached` (the weapon in the hand,
/// which the engine sets) and `currentDefaultState` (10 with a weapon
/// readied, 11 with magic). The equip clears them, so an actor's are set
/// again for as long as its weapon is out ([`crate::combat`]).
pub(crate) fn drawn_state(drawn: Option<Hands>) -> [Cmd; 4] {
    let [right, left] = equipped(drawn);
    let state = drawn.map_or(0.0, |h| if readies_magic(h) { 11.0 } else { 10.0 });
    [
        right,
        left,
        Cmd::Var("bAttached", f32::from(u8::from(drawn.is_some()))),
        Cmd::Var("currentDefaultState", state),
    ]
}

/// Tells an actor's graph what it has in hand (`drawn`: a weapon out),
/// see [`drawn_state`].
pub(crate) fn hold_weapon(a: &mut Animator, drawn: Option<Hands>) {
    for c in drawn_state(drawn) {
        if let Cmd::Var(name, value) = c {
            a.set_variable(name, value);
        }
    }
    // An actor draws by `WeapEquip` whatever it holds, a staff too, and
    // goes back to the weapon's stance (casters: issue #329).
    if drawn.is_some() {
        a.set_variable("currentDefaultState", 10.0);
    }
}

/// The graph's events and variables for `act` from `stance`.
pub fn act_commands(act: PlayerAct, stance: &Stance) -> Vec<Cmd> {
    match act {
        PlayerAct::Jump => vec![Cmd::Event(if stance.moving {
            "JumpDirectionalStart"
        } else {
            "JumpStandingStart"
        })],
        PlayerAct::Attack { swing, power } => vec![Cmd::Event(attack_event(swing, power, stance))],
        PlayerAct::SprintAttack(event) => vec![Cmd::Event(sprint_opening(event))],
        PlayerAct::Bash => vec![Cmd::Event("bashStart")],
        PlayerAct::PowerBash => vec![Cmd::Event("bashPowerStart")],
        PlayerAct::Block(true) => vec![Cmd::Var("iWantBlock", 1.0), Cmd::Event("blockStart")],
        PlayerAct::Block(false) => vec![Cmd::Var("iWantBlock", 0.0), Cmd::Event("blockStop")],
        PlayerAct::BowDraw { crossbow } => vec![Cmd::Event(if crossbow {
            "crossbowAttackStart"
        } else {
            "bowAttackStart"
        })],
        PlayerAct::BowRelease => vec![Cmd::Event("attackRelease")],
        // As an NPC's draw is called off.
        PlayerAct::BowCancel => vec![Cmd::Event("attackStop")],
        PlayerAct::Cast { right, on } => {
            let (want, begin) = if right {
                ("bWantCastRight", "BeginCastRight")
            } else {
                ("bWantCastLeft", "BeginCastLeft")
            };
            let mut out = vec![Cmd::Var(want, f32::from(u8::from(on)))];
            out.extend(on.then_some(Cmd::Event(begin)));
            out
        }
        // Told by the graph itself, once it is ready for it ([`cast`]).
        PlayerAct::CastFire { .. } => Vec::new(),
        // It ends in the stance these name: the equip cleared them.
        PlayerAct::Stagger { magnitude } => (drawn_state(stance.drawn).into_iter())
            .chain(magnitude.map(|m| Cmd::Var("staggerMagnitude", m)))
            .chain([Cmd::Event("staggerStart")])
            .collect(),
    }
}

/// The graph hears a sprint's power attacks from its plain sprint
/// attack's state alone (`1hm_behavior.hkx`, `AttackForwardSprint` and
/// `LeftHandAttackLeftForwardSprint`): the plain one opens them.
/// TODO(unverified): that the original gets there so.
fn sprint_opening(event: &'static str) -> &'static str {
    match event {
        "attackPowerStart_SprintLeftHand" => "attackStartSprintLeftHand",
        e if e.starts_with("attackPower") => "attackStartSprint",
        e => e,
    }
}

/// Seconds a sprint's power attack waits for its opening's state.
const OPENING_WAIT: f32 = 0.2;

/// The empty hand's swing beside a spell or a staff in the other (UESP
/// (<https://en.uesp.net/wiki/Skyrim:Unarmed_Combat>: that hand punches),
/// by the events the graph takes it by there; `None` for any other swing.
/// TODO(unverified): that the right fist's power attack is its forward
/// one, moving or not.
fn fist_beside_magic(h: Hands, swing: Swing, power: bool) -> Option<&'static str> {
    let magic = |t| t == HAND_MAGIC || t == HAND_STAFF;
    match swing {
        Swing::Right if h.right == 0 && magic(h.left) => Some(if power {
            "attackPowerStartForwardH2HRightHand"
        } else {
            "AttackStartH2HRight"
        }),
        // The magic states hear no power attack of the left fist.
        Swing::Left if h.left == 0 && magic(h.right) => Some("AttackStartH2HLeft"),
        _ => None,
    }
}

/// The event of an attack from `stance`: a power attack while moving goes
/// the way the player moves (forward, back, left or right), one standing is in place, as is the dual
/// power attack. The fists' graph states hear none of those: their power
/// attack is the right hand's forward one (TODO(unverified): which of the
/// race's unarmed power attacks the engine picks).
pub fn attack_event(swing: Swing, power: bool, stance: &Stance) -> &'static str {
    if let Some(event) = stance
        .drawn
        .and_then(|h| fist_beside_magic(h, swing, power))
    {
        return event;
    }
    let fists = stance.drawn.is_some_and(|h| h.right == 0 && h.left == 0);
    if power && fists && swing == Swing::Right {
        return "attackPowerStartForwardH2HRightHand";
    }
    if !power || swing == Swing::Dual || !stance.moving {
        return swing.event(power);
    }
    let left = swing == Swing::Left;
    let d = stance.direction.rem_euclid(1.0);
    match (d, left) {
        (d, false) if !(0.125..0.875).contains(&d) => "attackPowerStartForward",
        (d, true) if !(0.125..0.875).contains(&d) => "attackPowerStartForwardLeftHand",
        (d, false) if d < 0.375 => "attackPowerStartRight",
        (d, true) if d < 0.375 => "attackPowerStartRightLeftHand",
        (d, false) if d < 0.625 => "attackPowerStartBackward",
        (d, true) if d < 0.625 => "attackPowerStartBackLeftHand",
        (_, false) => "attackPowerStartLeft",
        (_, true) => "attackPowerStartLeftLeftHand",
    }
}

/// The player's third-person graph (see the module docs).
#[derive(Debug, Clone)]
pub struct PlayerGraph {
    animator: Animator,
    stance: Stance,
    /// Seconds off the ground.
    air: f32,
    jump: Option<Jumping>,
    landing: Option<Landing>,
    /// `SwimStart` or `SwimStop`, until a state takes it.
    swim_unsent: Option<&'static str>,
    /// The raise or lowering of the hands, until a state takes it.
    hands_owed: Option<Owed>,
    /// `CastStop` after the last cast was let go, until one takes it.
    stop_owed: Option<Owed>,
    /// The power attack out of a sprint, until its opening's state
    /// takes it ([`sprint_opening`]).
    sprint_power: Option<Owed>,
    /// The booleans the player's perks have set true
    /// ([`PlayerGraph::set_perk_booleans`]).
    perk_booleans: Vec<String>,
    /// Where each hand's cast is in the graph.
    casts: cast::CastHands,
    last_feet: Option<Vec3>,
    /// What each state of the graph moves at ([`PlayerGraph::gait_speeds`]).
    speeds: StateSpeeds,
}

impl PlayerGraph {
    /// Lets go of everything ([`Animator::drop_held`]).
    pub fn drop_held(&mut self) {
        self.animator.drop_held();
    }

    /// What the graph has the player hold ([`crate::anim_objects`]).
    pub fn held(&self) -> &crate::anim_objects::Held {
        self.animator.held()
    }

    pub fn new(project: Arc<Project>) -> PlayerGraph {
        let mut animator = Animator::new(project, 0.0);
        animator.set_variable("bSprintOK", 1.0);
        animator.insist_on_enter();
        PlayerGraph {
            animator,
            stance: Stance::default(),
            air: 0.0,
            jump: None,
            landing: None,
            swim_unsent: None,
            hands_owed: None,
            stop_owed: None,
            sprint_power: None,
            perk_booleans: Vec::new(),
            casts: cast::CastHands::default(),
            last_feet: None,
            speeds: StateSpeeds::new(),
        }
    }

    /// The first person graph (the view model's): `i1stPerson` 1.
    ///
    /// The host makes it once its project has loaded on a worker, so it
    /// starts from the graph's initial state: it catches up with what
    /// each frame says (a weapon drawn), but a one-shot act sent before
    /// it exists (a shout, a swing under way) is not played on it.
    pub fn first_person(project: Arc<Project>) -> PlayerGraph {
        let mut g = PlayerGraph::new(project);
        g.animator.set_variable("i1stPerson", 1.0);
        g
    }

    /// The movement types of the graph's states ([`RaceSpeeds::states`]).
    ///
    /// [`RaceSpeeds::states`]: crate::physics::RaceSpeeds::states
    pub fn set_state_speeds(&mut self, speeds: StateSpeeds) {
        self.speeds = speeds;
    }

    /// The walk and run of the state the body was in at the last update;
    /// `None` when it has no movement type.
    ///
    /// The vanilla graphs tag the crouched walk but not the crouched idle,
    /// so a sneaker in no tagged state has the sneaking type: else its
    /// first step would be a standing run.
    pub fn gait_speeds(&self) -> Option<(Speeds, Speeds)> {
        let mut state = self.animator.state();
        if state == 0
            && self.stance.sneaking
            && let Some(v) = self.animator.variable("iState_NPCSneaking")
        {
            state = v as i32;
        }
        self.speeds.get(&state).copied()
    }

    /// What the player did, sent with the next update.
    pub fn act(&mut self, act: PlayerAct) {
        if act == PlayerAct::Jump {
            self.jump = Some(Jumping::default());
            self.landing = None;
        }
        match act {
            PlayerAct::Attack { swing, .. } if self.claws() => self.claw(swing),
            _ => {
                for c in act_commands(act, &self.stance) {
                    self.apply(c);
                }
            }
        }
        if matches!(
            act,
            PlayerAct::Attack { .. }
                | PlayerAct::SprintAttack(_)
                | PlayerAct::Bash
                | PlayerAct::PowerBash
        ) {
            self.sprint_power = None;
        }
        match act {
            PlayerAct::SprintAttack(event) if sprint_opening(event) != event => {
                self.sprint_power = Some(Owed {
                    event,
                    elapsed: 0.0,
                });
            }
            PlayerAct::Cast { on: true, .. } => self.stop_owed = None,
            PlayerAct::CastFire { right } => self.casts.fire(usize::from(right)),
            // A cast let go before the graph ever saw it in a frame.
            PlayerAct::Cast { on: false, .. } if self.casts.idle() => {
                let want = ["bWantCastRight", "bWantCastLeft"];
                if !want.iter().any(|v| self.animator.variable(v) == Some(1.0)) {
                    self.stop_casting();
                }
            }
            _ => {}
        }
    }

    /// The value of the graph variable `name`.
    pub fn variable(&self, name: &str) -> Option<f32> {
        self.animator.variable(name)
    }

    /// The graph variables the player's perks set are true, and one no
    /// perk sets any more is false again.
    pub fn set_perk_booleans(&mut self, names: &[String]) {
        for gone in self.perk_booleans.iter().filter(|n| !names.contains(n)) {
            self.animator.set_variable(gone, 0.0);
        }
        for name in names {
            self.animator.set_variable(name, 1.0);
        }
        if self.perk_booleans != names {
            self.perk_booleans = names.to_vec();
        }
    }

    /// Whether the graph attacks by a beast's events: it knows no
    /// `attackStart` (the werewolf's `werewolfbehavior.hkx`).
    fn claws(&self) -> bool {
        let p = self.animator.project();
        p.event("attackStart").is_none() && p.event("AttackStartRight").is_some()
    }

    /// A claw swing: the race's `ATKE` event of that hand
    /// (`WerewolfBeastRace`). The werewolf graph's movement machine takes
    /// it on the condition `IsAttacking`, so that is set first.
    ///
    /// TODO(unverified): that the engine sets it; power and dual attacks
    /// play the plain swing, as the standing graph takes no other.
    fn claw(&mut self, swing: Swing) {
        self.animator.set_variable("IsAttacking", 1.0);
        self.animator.send_event(match swing {
            Swing::Left => "AttackStartLeft",
            _ => "AttackStartRight",
        });
    }

    /// Whatever the hands cast or let go is gone: a load, or hands put
    /// away.
    pub(crate) fn drop_cast(&mut self) {
        if !self.casts.idle() {
            self.casts = cast::CastHands::default();
            for want in ["bWantCastRight", "bWantCastLeft"] {
                self.apply(Cmd::Var(want, 0.0));
            }
            self.stop_casting();
        }
    }

    fn stop_casting(&mut self) {
        self.stop_owed = Some(Owed {
            event: "CastStop",
            elapsed: 0.0,
        });
        self.apply(Cmd::Event("CastStop"));
    }

    fn apply(&mut self, c: Cmd) {
        match c {
            Cmd::Event(e) => {
                self.animator.send_event(e);
            }
            Cmd::Var(v, x) => self.animator.set_variable(v, x),
        }
    }

    /// Advances the graph `dt` seconds for the player as in `f`.
    ///
    /// A jump is airborne from the first frame off the ground, however
    /// short, so that its landing is always told. The graph's land states
    /// end in the standing ones, which hear nothing of a player that kept
    /// moving (or sneaking) through the jump: for [`LAND_SETTLE`] seconds
    /// after a landing the stance is told again.
    pub fn update(&mut self, f: &PlayerFrame, dt: f32) {
        if f.grounded {
            self.air = 0.0;
        } else {
            self.air += dt;
        }
        // A jump the player never left the ground with (a low ceiling):
        // the graph is in its jump state all the same.
        let mut never_left = false;
        if let Some(j) = &mut self.jump {
            if !f.grounded {
                j.left = true;
            } else if j.left {
                self.jump = None;
            } else {
                j.waited += dt;
                if j.waited > AIRBORNE_LAND {
                    never_left = true;
                    self.jump = None;
                }
            }
        }
        // Water ends a jump or a fall with no landing.
        if f.swimming {
            (self.jump, self.landing, never_left) = (None, None, false);
        }
        let jumped = self.jump.is_some_and(|j| j.left);
        let airborne = jumped || self.air > AIRBORNE_LAND;
        let moved = self
            .last_feet
            .replace(f.feet)
            .map_or(Vec3::ZERO, |l| f.feet - l)
            .truncate();
        let direction = if moved.length_squared() > 1e-6 {
            let heading = moved.y.atan2(moved.x);
            (wrap_pi(f.yaw - heading) / std::f32::consts::TAU).rem_euclid(1.0)
        } else {
            self.stance.direction
        };
        let now = Stance {
            moving: f.speed > START_SPEED,
            direction,
            airborne,
            jumped,
            sprinting: f.sprinting,
            sneaking: f.sneaking,
            swimming: f.swimming,
            drawn: f.drawn,
        };
        // A swim over before the graph took `SwimStart` (its one frame a
        // jump's, which lost the event): the graph is still in the air and
        // hears the landing instead.
        let dropped = !now.swimming && !now.airborne && self.swim_unsent == Some("SwimStart");
        let landed =
            dropped || (!now.swimming && (never_left || (self.stance.airborne && !now.airborne)));
        if (never_left && !self.stance.airborne) || dropped {
            self.apply(Cmd::Event(land_event(&now)));
        }
        // Off the ground (the landing is picked by these, this update).
        if self.stance.airborne || now.airborne || never_left {
            for c in drawn_state(now.drawn) {
                self.apply(c);
            }
        }
        // The machines in sync with it start by it, also after the graph
        // was started over.
        self.apply(Cmd::Var("iIsInSneak", f32::from(u8::from(now.sneaking))));
        // What no state took is told again, but not beside a new change
        // of the hands, whose own event is to be the one taken.
        let changed = self.stance.drawn != now.drawn;
        for (owed, wait) in [
            (&mut self.hands_owed, changed),
            (&mut self.stop_owed, false),
        ] {
            if let Some(o) = owed
                && !wait
            {
                o.elapsed += dt;
                if o.elapsed < HANDS_OWED {
                    self.animator.send_event(o.event);
                } else {
                    *owed = None;
                }
            }
        }
        for c in changes(&self.stance, &now) {
            // A weapon swapped for another is told once, as before.
            if let Cmd::Event(e) = c
                && self.stance.drawn != now.drawn
                && (e == "Unequip"
                    || e.starts_with("Magic")
                    || (e == "WeapEquip" && self.stance.drawn.is_none()))
            {
                self.hands_owed = Some(Owed {
                    event: e,
                    elapsed: 0.0,
                });
            }
            self.apply(c);
        }
        if now.swimming != self.stance.swimming {
            self.swim_unsent = match self.swim_unsent {
                // The graph never swam: it has nothing to stop.
                Some("SwimStart") => None,
                _ if now.swimming => Some("SwimStart"),
                _ => Some("SwimStop"),
            };
        } else if let Some(e) = self.swim_unsent {
            self.apply(Cmd::Event(e));
        }
        if let Some(mut o) = self.sprint_power.take() {
            o.elapsed += dt.max(0.0);
            if self.animator.would_take(o.event) {
                self.apply(Cmd::Event(o.event));
            } else if o.elapsed < OPENING_WAIT {
                self.sprint_power = Some(o);
            }
        }
        let blocking = self.animator.variable("iWantBlock") == Some(1.0);
        if f.pose.is_none()
            && let Some(c) = held(&self.stance, &now, blocking)
        {
            self.apply(c);
        }
        // Back in a standing state while it moves: an attack's, a draw's,
        // a cast's and others end there, and so does the block's lower
        // body. Sent once, not owed until taken: an attack taken instead
        // would leave it to end the next block.
        if self.stance.moving
            && now.moving
            && f.pose.is_none()
            && !now.airborne
            && self.animator.would_take("moveStart")
        {
            self.apply(Cmd::Event("moveStart"));
        }
        self.stance = now;
        if landed {
            self.landing = Some(Landing {
                unsent: Some(land_event(&now)),
                elapsed: 0.0,
            });
        } else if now.airborne || f.pose.is_some() {
            self.landing = None;
        }
        self.settle_landing(&now, landed, dt);
        // Sitting down, until the graph gets onto the furniture: a state
        // that was drawing, or sneaking, did not hear these the first time.
        if f.pose.is_some() && self.animator.entering() {
            if f.drawn.is_none() {
                self.apply(Cmd::Event("Unequip"));
            }
            if !f.sneaking {
                self.apply(Cmd::Event("SneakStop"));
            }
            self.apply(Cmd::Event("SprintStop"));
        }
        // Hands put away cast nothing.
        if f.drawn.is_none() {
            self.drop_cast();
        }
        let casting = f.casting.map(|c| c.filter(|_| f.drawn.is_some()));
        if casting.iter().any(Option::is_some) {
            self.stop_owed = None;
        }
        if self.casts.tell(casting, &mut self.animator, dt) {
            self.stop_casting();
        }
        self.animator.update(f.feet, f.yaw, f.speed, f.pose, dt);
        if let Some(ended) = self.casts.heard(&self.animator)
            && self.casts.end(ended, &mut self.animator)
        {
            self.stop_casting();
        }
        if let Some(l) = &mut self.landing
            && l.unsent.is_some_and(|e| self.animator.took(e))
        {
            l.unsent = None;
        }
        if self.swim_unsent.is_some_and(|e| self.animator.took(e)) {
            self.swim_unsent = None;
        }
        for owed in [&mut self.hands_owed, &mut self.stop_owed] {
            if owed.is_some_and(|o| self.animator.took(o.event)) {
                *owed = None;
            }
        }
    }

    /// Tells the graph the stance again after a landing
    /// ([`PlayerGraph::update`]); `first`: the landing's own frame, whose
    /// events [`changes`] already sent.
    fn settle_landing(&mut self, now: &Stance, first: bool, dt: f32) {
        let Some(mut l) = self.landing else {
            return;
        };
        if !first {
            l.elapsed += dt;
            if let Some(e) = l.unsent {
                self.apply(Cmd::Event(e));
            }
            if now.moving {
                self.animator.resume_moving();
            }
        }
        self.landing = (l.elapsed < LAND_SETTLE).then_some(l);
    }

    /// Whether a state took the event `name` in the last update.
    pub fn took(&self, name: &str) -> bool {
        self.animator.took(name)
    }

    /// Whether the graph did not take the attack or bash it was told
    /// before its last update ([`Animator::attack_refused`]).
    pub fn attack_refused(&self) -> bool {
        self.animator.attack_refused()
    }

    /// The speeds the attack clips play at ([`Combat::swing_speeds`]).
    ///
    /// [`Combat::swing_speeds`]: crate::combat::Combat::swing_speeds
    pub fn set_weapon_speeds(&mut self, [right, left]: [f32; 2]) {
        self.animator.set_variable("weaponSpeedMult", right);
        self.animator.set_variable("leftWeaponSpeedMult", left);
    }

    /// Whether the graph of a player on furniture is not on it yet: it
    /// still fades out of the furniture left just before (a new pose waits
    /// for that) or has not heard of the pose, or no state has taken the
    /// enter event ([`Animator::entering`]).
    pub fn entering(&self) -> bool {
        !self.animator.posed() || self.animator.entering()
    }

    /// Where the body is drawn while the root motion of a furniture clip
    /// places it ([`Animator::placement`]).
    pub fn placement(&self) -> Option<(Vec3, f32)> {
        self.animator.placement()
    }

    /// Where the exit clip left the player, once up
    /// ([`Animator::take_landing`]).
    pub fn take_landing(&mut self) -> Option<(Vec3, f32)> {
        self.animator.take_landing()
    }

    /// The graph, for what the AI reads of its furniture clips.
    pub(crate) fn animator_mut(&mut self) -> &mut Animator {
        &mut self.animator
    }

    /// The player was moved off its furniture (a load, a door): a graph
    /// on it, or getting up, starts over standing, rather than play the
    /// exit where the player now is. What the player holds and does is
    /// told again by the next update.
    pub fn leave_furniture(&mut self) {
        if !self.animator.posed() && !self.animator.busy() {
            return;
        }
        let first_person = self.animator.variable("i1stPerson") == Some(1.0);
        let weight = self.animator.body_weight();
        let project = Arc::clone(self.animator.project());
        let speeds = std::mem::take(&mut self.speeds);
        *self = if first_person {
            PlayerGraph::first_person(project)
        } else {
            PlayerGraph::new(project)
        };
        self.animator.set_body_weight(weight);
        self.speeds = speeds;
    }

    /// The enter and exit events of the next furniture pose
    /// ([`Animator::set_pose_events`]).
    pub fn set_pose_events(&mut self, events: Option<crate::animation::PoseEvents>) {
        self.animator.set_pose_events(events);
    }

    /// Whether the graph holds the player still: getting onto furniture
    /// or up from it ([`Animator::busy`]).
    pub fn busy(&self) -> bool {
        self.animator.busy()
    }

    /// Sends a graph event by name (a script's `SendAnimationEvent`).
    pub fn send_event(&mut self, name: &str) -> bool {
        self.animator.send_event(name)
    }

    /// Sends what a cast owes the player's graph
    /// ([`crate::combat::shout::send_owed`]).
    pub fn send_owed(&mut self, event: &'static str) {
        let drawn = self.stance.drawn.is_some();
        crate::combat::shout::send_owed(&mut self.animator, event, drawn);
    }

    /// Plays the player's side of a killmove's pair: the killer's
    /// (`victim` `None`), or the victim's, its killer's graph playing the
    /// paired file given ([`crate::combat::killmove::play_victim`]).
    pub fn play_pair(&mut self, event: &str, victim: Option<Option<&str>>) {
        match victim {
            Some(file) => crate::combat::killmove::play_victim(&mut self.animator, event, file),
            None => self.animator.play_pair(event, true),
        }
    }

    /// [`Animator::stop_lunge`].
    pub fn stop_lunge(&mut self) {
        self.animator.stop_lunge();
    }

    /// [`Animator::free_arms`].
    pub fn free_arms(&mut self) {
        self.animator.free_arms();
    }

    /// [`Animator::stop_pair`].
    pub fn stop_pair(&mut self) {
        self.animator.stop_pair();
    }

    /// [`Animator::play`].
    pub fn play(&mut self, name: &str) -> bool {
        self.animator.play(name)
    }

    /// The events the graph raised in its last update (`FootLeft`,
    /// `weaponSwing`, `HitFrame`...).
    pub fn raised_events(&self) -> impl Iterator<Item = &str> + '_ {
        self.animator.raised_events()
    }

    /// See [`Animator::stood_up`].
    pub fn stood_up(&self) -> bool {
        self.animator.stood_up()
    }

    /// See [`Animator::take_root_motion`].
    pub fn take_root_motion(&mut self) -> Offset {
        self.animator.take_root_motion()
    }

    pub fn stance(&self) -> &Stance {
        &self.stance
    }

    pub fn animator(&self) -> &Animator {
        &self.animator
    }

    /// Tells the graph the player's body build ([`Animator::set_body_weight`]).
    pub fn set_body_weight(&mut self, weight: f32) {
        self.animator.set_body_weight(weight);
    }

    pub fn project(&self) -> &Arc<Project> {
        self.animator.project()
    }

    pub fn clips(&self) -> &[ClipSample] {
        self.animator.clips()
    }

    /// The clips for the renderer.
    pub fn mix(&self) -> ClipMix {
        self.animator
            .mix()
            .with_support(self.animator.plays_victim())
    }

    /// The graph's active states (for diagnostics).
    pub fn states(&self) -> Vec<String> {
        self.animator.states()
    }
}

/// `a` wrapped into `-π..=π`.
fn wrap_pi(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWORD: Hands = Hands { right: 1, left: 0 };

    #[test]
    fn swimming_is_told_and_a_fall_into_water_does_not_land() {
        let falling = Stance {
            airborne: true,
            ..Stance::default()
        };
        let swimming = Stance {
            swimming: true,
            ..Stance::default()
        };
        assert_eq!(
            changes(&falling, &swimming),
            [Cmd::Var("bInSwimState", 1.0), Cmd::Event("SwimStart")]
        );
        assert!(changes(&swimming, &swimming).is_empty());
        assert_eq!(
            changes(&swimming, &Stance::default()),
            [Cmd::Var("bInSwimState", 0.0), Cmd::Event("SwimStop")]
        );
    }

    #[test]
    fn sneaking_and_sprinting_are_told_on_change_only() {
        let still = Stance::default();
        let sneak = Stance {
            sneaking: true,
            ..still
        };
        assert_eq!(
            changes(&still, &sneak),
            [Cmd::Var("iIsInSneak", 1.0), Cmd::Event("SneakStart")]
        );
        assert!(changes(&sneak, &sneak).is_empty());
        assert_eq!(
            changes(&sneak, &still),
            [Cmd::Var("iIsInSneak", 0.0), Cmd::Event("SneakStop")]
        );
        // Sprinting needs moving, and not sneaking.
        let held = Stance {
            sprinting: true,
            ..still
        };
        assert!(changes(&still, &held).is_empty());
        let sprint = Stance {
            moving: true,
            ..held
        };
        assert_eq!(changes(&held, &sprint), [Cmd::Event("SprintStart")]);
        let stopped = Stance {
            moving: false,
            ..sprint
        };
        assert_eq!(changes(&sprint, &stopped), [Cmd::Event("SprintStop")]);
        let crouched = Stance {
            sneaking: true,
            ..sprint
        };
        assert_eq!(
            changes(&sprint, &crouched),
            [
                Cmd::Var("iIsInSneak", 1.0),
                Cmd::Event("SneakStart"),
                Cmd::Event("SprintStop")
            ]
        );
    }

    #[test]
    fn sneaking_and_sprinting_are_told_again_while_they_last() {
        let still = Stance::default();
        let sneak = Stance {
            sneaking: true,
            ..still
        };
        // The change itself is `changes`' to tell.
        assert_eq!(held(&still, &sneak, false), None);
        assert_eq!(held(&sneak, &sneak, false), Some(Cmd::Event("SneakStart")));
        let sprint = Stance {
            sprinting: true,
            moving: true,
            ..still
        };
        assert_eq!(
            held(&sprint, &sprint, false),
            Some(Cmd::Event("SprintStart"))
        );
        assert_eq!(held(&sprint, &still, false), None);
        let jumping = Stance {
            airborne: true,
            ..sneak
        };
        assert_eq!(held(&sneak, &jumping, false), None);
        // Nor does it hear them in a block.
        assert_eq!(held(&sneak, &sneak, true), None);
    }

    #[test]
    fn drawing_sets_the_hands_before_the_equip_event() {
        let sheathed = Stance::default();
        let drawn = Stance {
            drawn: Some(SWORD),
            ..sheathed
        };
        assert_eq!(
            changes(&sheathed, &drawn),
            [
                Cmd::Var("iRightHandType", 1.0),
                Cmd::Var("iLeftHandType", 0.0),
                Cmd::Var("iRightHandEquipped", 1.0),
                Cmd::Var("iLeftHandEquipped", 0.0),
                Cmd::Var("bEquipOK", 1.0),
                Cmd::Event("WeapEquip"),
            ]
        );
        let shield = Stance {
            drawn: Some(Hands {
                right: 1,
                left: HAND_SHIELD,
            }),
            ..sheathed
        };
        assert_eq!(changes(&drawn, &shield)[1], Cmd::Var("iLeftHandType", 10.0));
        assert_eq!(
            changes(&drawn, &sheathed),
            [
                Cmd::Var("iRightHandEquipped", 0.0),
                Cmd::Var("iLeftHandEquipped", 0.0),
                Cmd::Event("Unequip"),
            ]
        );
        // A two-handed weapon or a bow is in both hands; a weapon, a
        // shield or a spell in each hand as it is.
        for (right, left, want) in [
            (5, 0, [5.0, 5.0]),
            (6, 0, [6.0, 6.0]),
            (7, 0, [7.0, 7.0]),
            (12, 0, [12.0, 12.0]),
            (2, HAND_SHIELD, [2.0, 10.0]),
            (HAND_MAGIC, 0, [9.0, 0.0]),
            (0, 0, [0.0, 0.0]),
        ] {
            assert_eq!(
                equipped(Some(Hands { right, left })),
                [
                    Cmd::Var("iRightHandEquipped", want[0]),
                    Cmd::Var("iLeftHandEquipped", want[1]),
                ]
            );
        }
        let spell = Some(Hands {
            right: HAND_MAGIC,
            left: 0,
        });
        for (hands, attached, state) in [
            (None, 0.0, 0.0),
            (drawn.drawn, 1.0, 10.0),
            (spell, 1.0, 11.0),
        ] {
            assert_eq!(
                drawn_state(hands)[2..],
                [
                    Cmd::Var("bAttached", attached),
                    Cmd::Var("currentDefaultState", state)
                ]
            );
        }
    }

    #[test]
    fn spells_and_staves_are_raised_by_the_magic_events() {
        let h = |right, left| Hands { right, left };
        let (sword, spell) = (h(2, 0), h(HAND_MAGIC, 0));
        for (was, now, want) in [
            (None, spell, "Magic_Equip"),
            (None, h(0, HAND_MAGIC), "WeapEquip"),
            (None, h(HAND_STAFF, 0), "Magic_Equip"),
            (None, h(0, HAND_STAFF), "Magic_Equip"),
            (None, h(HAND_MAGIC, HAND_SHIELD), "Magic_Equip"),
            (None, h(2, HAND_MAGIC), "WeapEquip"),
            (None, h(0, 0), "WeapEquip"),
            (Some(sword), spell, "MagicForceEquipRight"),
            (
                Some(spell),
                h(HAND_MAGIC, HAND_MAGIC),
                "MagicForceEquipLeft",
            ),
            (Some(sword), h(0, HAND_MAGIC), "WeapEquip"),
            (Some(spell), sword, "MagicWeap_ForceEquip"),
            (Some(sword), h(2, HAND_MAGIC), "WeapEquip"),
        ] {
            assert_eq!(equip_event(was, now), want, "{was:?} {now:?}");
        }
        // Beside a sword the spell goes with the weapon's stance.
        assert_eq!(
            drawn_state(Some(h(2, HAND_MAGIC)))[3],
            Cmd::Var("currentDefaultState", 10.0)
        );
        assert_eq!(
            drawn_state(Some(h(HAND_STAFF, 0)))[3],
            Cmd::Var("currentDefaultState", 11.0)
        );
    }

    #[test]
    fn jumps_falls_and_landings() {
        let ground = Stance::default();
        let walking = Stance {
            moving: true,
            ..ground
        };
        assert_eq!(
            act_commands(PlayerAct::Jump, &ground),
            [Cmd::Event("JumpStandingStart")]
        );
        assert_eq!(
            act_commands(PlayerAct::Jump, &walking),
            [Cmd::Event("JumpDirectionalStart")]
        );
        // In the air after a jump: the jump plays on, no fall.
        let jumped = Stance {
            airborne: true,
            jumped: true,
            ..walking
        };
        assert!(changes(&walking, &jumped).is_empty());
        // Off a ledge: the fall.
        let fell = Stance {
            airborne: true,
            ..ground
        };
        assert_eq!(changes(&ground, &fell), [Cmd::Event("JumpFall")]);
        assert_eq!(changes(&fell, &ground), [Cmd::Event("JumpLand")]);
        assert_eq!(
            changes(&jumped, &walking),
            [Cmd::Event("JumpLandDirectional")]
        );
    }

    #[test]
    fn attacks_blocks_bows_and_casts() {
        let s = Stance::default();
        let ev = |a| act_commands(a, &s);
        assert_eq!(
            ev(PlayerAct::Attack {
                swing: Swing::Right,
                power: true
            }),
            [Cmd::Event("attackPowerStartInPlace")]
        );
        assert_eq!(
            ev(PlayerAct::Attack {
                swing: Swing::Left,
                power: false
            }),
            [Cmd::Event("attackStartLeftHand")]
        );
        assert_eq!(ev(PlayerAct::Bash), [Cmd::Event("bashStart")]);
        assert_eq!(
            ev(PlayerAct::Block(true)),
            [Cmd::Var("iWantBlock", 1.0), Cmd::Event("blockStart")]
        );
        assert_eq!(
            ev(PlayerAct::Block(false)),
            [Cmd::Var("iWantBlock", 0.0), Cmd::Event("blockStop")]
        );
        assert_eq!(
            ev(PlayerAct::BowDraw { crossbow: false }),
            [Cmd::Event("bowAttackStart")]
        );
        assert_eq!(ev(PlayerAct::BowRelease), [Cmd::Event("attackRelease")]);
        assert_eq!(ev(PlayerAct::BowCancel), [Cmd::Event("attackStop")]);
        assert_eq!(
            ev(PlayerAct::Cast {
                right: false,
                on: true
            }),
            [Cmd::Var("bWantCastLeft", 1.0), Cmd::Event("BeginCastLeft")]
        );
        assert_eq!(
            ev(PlayerAct::Cast {
                right: true,
                on: false
            }),
            [Cmd::Var("bWantCastRight", 0.0)]
        );
        assert!(ev(PlayerAct::CastFire { right: true }).is_empty());
    }

    #[test]
    fn power_attacks_go_the_way_the_player_moves() {
        let power = |swing, s: &Stance| attack_event(swing, true, s);
        let standing = Stance::default();
        assert_eq!(power(Swing::Right, &standing), "attackPowerStartInPlace");
        let moving = |direction| Stance {
            moving: true,
            direction,
            ..standing
        };
        assert_eq!(power(Swing::Right, &moving(0.0)), "attackPowerStartForward");
        assert_eq!(
            power(Swing::Right, &moving(0.95)),
            "attackPowerStartForward"
        );
        assert_eq!(power(Swing::Right, &moving(0.25)), "attackPowerStartRight");
        assert_eq!(
            power(Swing::Right, &moving(0.5)),
            "attackPowerStartBackward"
        );
        assert_eq!(power(Swing::Right, &moving(0.75)), "attackPowerStartLeft");
        assert_eq!(
            power(Swing::Left, &moving(0.5)),
            "attackPowerStartBackLeftHand"
        );
        assert_eq!(
            power(Swing::Dual, &moving(0.0)),
            "attackPowerStartDualWield"
        );
        let sprint = Stance {
            sprinting: true,
            ..moving(0.0)
        };
        // The sprint attacks ask for their perks: `Combat` names them.
        assert_eq!(power(Swing::Right, &sprint), "attackPowerStartForward");
        // Fists hear none of the armed ones.
        let fists = Stance {
            drawn: Some(Hands { right: 0, left: 0 }),
            ..standing
        };
        assert_eq!(
            power(Swing::Right, &fists),
            "attackPowerStartForwardH2HRightHand"
        );
        assert_eq!(attack_event(Swing::Right, false, &fists), "attackStart");
        // A plain swing is the same whichever way.
        assert_eq!(
            attack_event(Swing::Right, false, &moving(0.5)),
            "attackStart"
        );
    }

    #[test]
    fn a_jump_is_remembered_until_the_player_is_airborne() {
        // A project without the events: only the stance is followed.
        let p = Arc::new(Project::new(
            sky_hkx::behavior::CharacterData::default(),
            Vec::new(),
        ));
        let mut g = PlayerGraph::new(p);
        let mut f = PlayerFrame {
            grounded: true,
            ..PlayerFrame::default()
        };
        g.update(&f, 0.1);
        g.act(PlayerAct::Jump);
        f.grounded = false;
        g.update(&f, 0.1);
        assert!(g.stance().airborne && g.stance().jumped, "a jump at once");
        f.grounded = true;
        g.update(&f, 0.1);
        assert!(!g.stance().airborne && !g.stance().jumped);
        // Walking off a ledge later is a fall, not a jump.
        f.grounded = false;
        g.update(&f, 0.3);
        assert!(g.stance().airborne && !g.stance().jumped);
    }
}
