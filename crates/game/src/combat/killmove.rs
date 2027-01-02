//! Killmoves: the paired animations an attack plays instead of its
//! swing when it would kill.
//!
//! The game does not hard-code them: the attack's action (`AACT`
//! `ActionRightAttack`, `ActionRightPowerAttack`, `ActionDualAttack`, ...)
//! is the root of an idle tree ([`IdleTree`]) whose killmove nodes name a
//! paired event (`pa_KillMoveShortB`, `pa_KillMove1HMDecap`, ...). Their
//! conditions ask what only the fight knows, answered here
//! ([`KillQueries`]):
//!
//! - `ShouldAttackKill`: the blow would kill the target ([`KillAsk`]).
//! - `IsLastHostileActor` on the target: no other living actor fights the
//!   attacker within [`LAST_HOSTILE_RADIUS`]. The vanilla trees ask it of
//!   the player's victims only (`GetIsID(Player) == 0 OR ...`): the
//!   player gets no killmove while other enemies are near.
//! - `GetRelativeAngle` and `GetTargetHeight`: the two face each other
//!   (90..270 degrees) on level ground (35 units).
//! - `GetPairedAnimation`, `IsWeaponMagicOut`, `GetAttackState`,
//!   `IsStaggered`, the `IsEquipping` graph variable.
//!
//! The rest (keywords such as `ActorTypeNPC`, perks, the `KillMove` and
//! `DecapitationChance` globals, `GetRandomPercent`, the weapon types)
//! the runtime answers. A decapitating idle (its event or EditorID names
//! `Decap`) needs the Savage Strike or Devastating Blow perk and a roll
//! under `DecapitationChance` (40), as the vanilla tree asks.
//!
//! No pair starts that the killer's graph would not play
//! ([`crate::animation::Animator::would_play`]; the paired events are
//! global wildcards, which a plain send leaves untaken): the swing goes
//! instead. The pair breaks, with no blow, when either side dies or
//! leaves, or the killer is staggered, bleeding out or paralyzed, or its
//! graph leaves the clip; both graphs are then taken out of it
//! ([`crate::animation::Animator::stop_pair`]) and the player is let go. A
//! pair broken before its first step never tells the victim. When a pair
//! runs its course, the killer's graph leaves by the triggers its clip
//! ends with ([`pair_end`]), after the killmove is over.
//!
//! A killmove lines the victim up where the paired animation puts it
//! ([`Pairing`]: the paired file's `2_` root relative to the killer's,
//! see `sky_hkx::paired`), on the landscape there for a killer standing
//! on it ([`LAND_REACH`]), holds both, sends the event to both graphs
//! (each plays its own side of the pair: the renderer poses the victim
//! by the `2_` tracks), beheads the victim when its clip says
//! (`2_Decapitate`) and kills it when it says (`2_KillActor`, else as the
//! killer's side of the clip ends). The paired clip is the one the event
//! leads to in the killer's behavior project ([`Pairings`]); without one
//! the old guesses stand in ([`Pairing::fallback`]).
//!
//! The player can be the victim, as in the original (UESP, "Skyrim:
//! Combat": enemies perform killmoves on the player too): its body is
//! the host's to move, so the host is told where to hold it
//! ([`crate::combat::Combat::player_held`]) and the player dies when the
//! clip says.
//!
//! The player's side goes to both its graphs, third and first person
//! ([`crate::ai::AiDriver::play_player_pair`]).
//!
//! TODO(unverified): both graphs are sent the attacker's event (the
//! victim's side is picked by the renderer, not by the graph's
//! synchronized clip generator), and the victim is placed once (by the
//! root at the clip's start: in all but a few vanilla files the `2_` root
//! holds still).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::Vec3;
use sky_ai::Rng;
use sky_conditions::{FurnitureUse, Queries, Subjects};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::Project;
use sky_loadorder::GlobalFormId;

use super::Swing;
use crate::idles::{IdleNode, IdleTree};

/// The human behavior graph ([`crate::idles::behavior_key`]): the
/// player's, and an NPC's without a graph.
pub const HUMAN_BEHAVIOR: &str = "actors/character/behaviors/0_master.hkx";
/// The human behavior project: the player's.
pub const HUMAN_PROJECT: &str = "meshes/actors/character/defaultmale.hkx";
/// How far in front of the attacker the victim stands without a paired
/// clip ([`Pairing::fallback`]; a guess).
pub const PAIRED_DISTANCE: f32 = 70.0;
/// How far above or below the killer's feet the landscape under the
/// victim's place is looked for, to set the victim on it: the height the
/// vanilla trees allow between the two (`GetTargetHeight`, the module
/// docs). TODO(unverified): what the original does on a slope.
pub const LAND_REACH: f32 = 35.0;
/// A killer this near the landscape stands on it (a choice). Off it the
/// navmesh says what is floor ([`ON_FLOOR`]), and off that the victim keeps
/// the height the pair gives: what lies under its place may be furniture. So it does where something
/// fixed (a walkway, a porch) lies more than this over the land.
pub const ON_LAND: f32 = 8.0;
/// Off the land, a victim is set on what lies under its place when the
/// navmesh has a floor there more than [`LEVEL`] over or under the killer's
/// (a stair or a slope of a house) and what lies there is within this of it:
/// not a table or a crate. The killer stands this near its floor too: a
/// stair's navmesh runs that far off its steps (17 units on Warmaidens').
/// TODO(unverified): what the original does there, and both figures.
pub const ON_FLOOR: f32 = 24.0;
/// A place this near a navmesh's edge is on its floor: about an actor's
/// radius, which the meshes keep from edges.
pub const BESIDE: f32 = 22.0;
/// Floors this near in height are level: the victim keeps the pair's.
pub const LEVEL: f32 = 10.0;
/// Seconds a killmove lasts before the victim dies without a paired
/// clip (a guess).
pub const KILLMOVE_TIME: f32 = 2.5;
/// The event of a paired clip at which the victim dies.
pub const KILL_EVENT: &str = "2_KillActor";
/// The event of a paired clip at which the victim's head comes off.
pub const DECAPITATE_EVENT: &str = "2_Decapitate";

/// The graph event that ends a paired animation before its clip does:
/// the human graphs' `PairedStop`, which takes them out of their killmove
/// state (tried on the vanilla project). Sent to both sides of a pair
/// that breaks.
pub const PAIR_STOP: &str = "PairedStop";
/// The graph event the dragon's graph leaves its pair by.
pub const PAIR_END: &str = "PairEnd";
/// A killer's graph has this long to show the pair's clip, and may leave
/// it this long before the victim dies, before the pair counts as broken
/// (seconds; a choice).
pub const PAIR_SLACK: f32 = 0.5;

/// The event a killer's graph is sent for a trigger its paired clip
/// raises: the triggers that end a pair carry the side's prefix (`NPC`;
/// the dragon's clip has `2_PairEnd`), and the graph's states listen for
/// them without it. Read from the vanilla clips' triggers.
pub fn pair_end(raised: &str) -> Option<&'static str> {
    let is = |n: &str| raised.eq_ignore_ascii_case(n);
    if is("NPCPairedStop") {
        Some(PAIR_STOP)
    } else if is("NPCPairEnd") || is("2_PairEnd") {
        Some(PAIR_END)
    } else {
        None
    }
}

/// The paired clip `event` plays on a graph of `project`: its index and
/// file name (lowercase); `None` when the project has none for it.
pub fn paired_file(project: &Project, event: &str) -> Option<(u32, String)> {
    let clip = *project.paired_clips(event).first()?;
    let path = project.animation_path(clip)?;
    let name = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    Some((clip, name))
}

/// Has the victim's graph play its side of a pair whose killer plays the
/// file `killer`. Both sides are one paired file: a victim whose graph
/// plays another for `event` is left as it is. TODO(unverified): the
/// original picks the victim's clip by its graph's synchronized clip
/// generator, not by the file's name.
pub fn play_victim(a: &mut crate::animation::Animator, event: &str, killer: Option<&str>) {
    match paired_file(a.project(), event) {
        Some((_, own)) if killer.is_none_or(|k| k == own) => a.play_pair(event, false),
        Some(_) => {}
        None => {
            a.send_event(event);
        }
    }
}

/// What the paired animation of a killmove says of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pairing {
    /// Where the victim stands in the killer's frame (game units, +y
    /// ahead of the killer, +x to its right, +z up).
    pub offset: Vec3,
    /// The victim's turn from the killer's facing (radians,
    /// counterclockwise from above; pi faces the killer).
    pub yaw: f32,
    /// Seconds from the start until the victim dies: at [`KILL_EVENT`],
    /// else as the killer's graph is told to leave the pair
    /// ([`pair_end`]), else at the clip's end.
    pub kill_at: f32,
    /// Seconds from the start until the head comes off, for a beheading.
    pub decapitate_at: Option<f32>,
}

impl Pairing {
    /// The guesses without a paired clip: [`PAIRED_DISTANCE`] ahead,
    /// facing the killer, dead after [`KILLMOVE_TIME`].
    pub fn fallback() -> Pairing {
        Pairing {
            offset: Vec3::new(0.0, PAIRED_DISTANCE, 0.0),
            yaw: std::f32::consts::PI,
            kill_at: KILLMOVE_TIME,
            decapitate_at: None,
        }
    }

    /// The pairing of a paired clip: its triggers (`(seconds, event)`,
    /// see `sky_hkx::graph::PairedClip`) and its file. `None` when the
    /// file is not paired.
    pub fn of(triggers: &[(f32, String)], file: &AnimationContainer) -> Option<Pairing> {
        let anim = file.animations.first()?;
        let o = sky_hkx::paired::support_offset(anim, 0.0)?;
        let at = |name: &str| {
            triggers
                .iter()
                .find(|(_, e)| e.eq_ignore_ascii_case(name))
                .map(|&(t, _)| t)
        };
        let length = anim.duration.max(0.0);
        // The last one: a clip may raise them at its start too.
        let end = || {
            let mut ends = triggers.iter().rev().filter(|t| pair_end(&t.1).is_some());
            ends.next().map(|t| t.0).filter(|&t| t > 0.0)
        };
        Some(Pairing {
            offset: Vec3::from(o.translation),
            yaw: o.yaw,
            kill_at: at(KILL_EVENT)
                .or_else(end)
                .unwrap_or(length)
                .min(length.max(0.1)),
            decapitate_at: at(DECAPITATE_EVENT),
        })
    }
}

/// Reads a paired animation file (a VFS path); `None` when it cannot.
pub type PairedFiles = Arc<dyn Fn(&str) -> Option<AnimationContainer> + Send + Sync>;

/// The pairings found so far, by project and lowercase event.
type PairingCache = HashMap<(String, String), Option<Pairing>>;

/// The pairings of the killmove events, read once per project and
/// event ([`Pairing::of`] the clip [`Project::paired`] finds).
#[derive(Clone)]
pub struct Pairings {
    files: PairedFiles,
    /// Where the human project comes from, for a killer without a graph
    /// of its own (the player).
    projects: Option<crate::animation::ProjectSource>,
    cache: Arc<Mutex<PairingCache>>,
}

impl std::fmt::Debug for Pairings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached = self.cache.lock().map_or(0, |c| c.len());
        f.debug_struct("Pairings").field("cached", &cached).finish()
    }
}

impl Pairings {
    /// Pairings from `files`; killers without a graph take the human
    /// project from `projects`.
    pub fn new(files: PairedFiles, projects: Option<crate::animation::ProjectSource>) -> Pairings {
        Pairings {
            files,
            projects,
            cache: Arc::default(),
        }
    }

    /// Paired files read from `vfs`, the human project from `projects`.
    pub fn from_vfs(vfs: Arc<sky_vfs::Vfs>, projects: crate::animation::ProjectSource) -> Pairings {
        let files: PairedFiles = Arc::new(move |path: &str| {
            let bytes = vfs.read(path).ok()?;
            AnimationContainer::parse(&bytes).ok()
        });
        Pairings::new(files, Some(projects))
    }

    /// The pairing of `event` played by a killer of `project` (the human
    /// project without one); `None` when the project has no paired clip
    /// for it.
    pub fn pairing(&self, project: Option<&Arc<Project>>, event: &str) -> Option<Pairing> {
        let human;
        let p = match project {
            Some(p) => p,
            None => {
                human = (self.projects.as_ref()?)(HUMAN_PROJECT)?;
                &human
            }
        };
        let key = (
            format!(
                "{}{}",
                p.folder,
                p.graph_paths.first().map_or("", |g| g.as_str())
            ),
            event.to_ascii_lowercase(),
        );
        if let Some(hit) = self.cache.lock().ok()?.get(&key) {
            return *hit;
        }
        let found = p.paired(event).and_then(|c| {
            let file = (self.files)(&p.animation_path(c.animation)?)?;
            Pairing::of(&c.triggers, &file)
        });
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, found);
        }
        found
    }
}

/// Another enemy of the attacker this near keeps its blow a blow.
pub const LAST_HOSTILE_RADIUS: f32 = 2048.0;

/// `IsLastHostileActor` of `target` for `attacker` at `feet`: none of
/// the `others` (each fighter, its target, its feet, whether it is
/// alive) but the target fights the attacker within
/// [`LAST_HOSTILE_RADIUS`].
pub fn last_hostile(
    attacker: GlobalFormId,
    target: GlobalFormId,
    feet: Vec3,
    others: impl IntoIterator<Item = (GlobalFormId, Option<GlobalFormId>, Vec3, bool)>,
) -> bool {
    !others.into_iter().any(|(o, t, at, alive)| {
        o != target && t == Some(attacker) && alive && at.distance(feet) <= LAST_HOSTILE_RADIUS
    })
}

/// The action (`AACT` EditorID) of an attack.
pub fn action(swing: Swing, power: bool) -> &'static str {
    match (swing, power) {
        (Swing::Right, false) => "ActionRightAttack",
        (Swing::Right, true) => "ActionRightPowerAttack",
        (Swing::Left, false) => "ActionLeftAttack",
        (Swing::Left, true) => "ActionLeftPowerAttack",
        (Swing::Dual, false) => "ActionDualAttack",
        (Swing::Dual, true) => "ActionDualPowerAttack",
    }
}

/// Where a reference faces in the game's degrees (clockwise from north,
/// +y) from a yaw (radians counterclockwise from +x).
pub fn heading(yaw: f32) -> f32 {
    (90.0 - yaw.to_degrees()).rem_euclid(360.0)
}

/// What the fight knows of an attack about to start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KillAsk {
    pub attacker: GlobalFormId,
    pub target: GlobalFormId,
    pub attacker_feet: Vec3,
    pub attacker_yaw: f32,
    pub target_feet: Vec3,
    pub target_yaw: f32,
    /// The attack would take all its health.
    pub would_kill: bool,
    /// No other enemy of the attacker near.
    pub last_hostile: bool,
    pub attacker_staggered: bool,
    pub target_staggered: bool,
    /// Either of them plays a paired animation already.
    pub attacker_paired: bool,
    pub target_paired: bool,
}

/// The killmove conditions' queries: the fight's answers over the
/// runtime's (`inner`).
pub struct KillQueries<'a> {
    pub inner: &'a mut dyn Queries,
    pub ask: &'a KillAsk,
    pub rng: &'a mut Rng,
}

impl KillQueries<'_> {
    fn spot(&self, r: GlobalFormId) -> Option<(Vec3, f32)> {
        let a = self.ask;
        if r == a.attacker {
            Some((a.attacker_feet, a.attacker_yaw))
        } else if r == a.target {
            Some((a.target_feet, a.target_yaw))
        } else {
            None
        }
    }
}

/// The killmove that `tree` picks for `ask`'s attack, if any: a node
/// with a paired event (see the module docs). `behavior` is the
/// attacker's graph ([`crate::idles::behavior_key`]).
pub fn pick<'t>(
    tree: &'t IdleTree,
    behavior: &str,
    ask: &KillAsk,
    (swing, power): (Swing, bool),
    inner: &mut dyn Queries,
    rng: &mut Rng,
) -> Option<&'t IdleNode> {
    if !ask.would_kill || ask.target_paired || ask.attacker_paired {
        return None;
    }
    let root = tree.action(action(swing, power))?;
    let who = Subjects {
        subject: Some(ask.attacker),
        target: Some(ask.target),
    };
    let mut q = KillQueries { inner, ask, rng };
    tree.pick(root, behavior, who, &mut q)
        .filter(|n| is_paired(&n.event))
}

/// A paired animation's event (`pa_...`).
pub fn is_paired(event: &str) -> bool {
    event
        .get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case("pa_"))
}

/// Whether the idle cuts the head off.
pub fn decapitates(node: &IdleNode) -> bool {
    let has = |s: &str| s.to_ascii_lowercase().contains("decap");
    has(&node.edid) || has(&node.event)
}

/// Where the victim stands for a pair: the pairing's offset from the
/// killer at `attacker` facing `yaw` (radians counterclockwise from +x),
/// and the way it faces.
pub fn align(attacker: Vec3, yaw: f32, pairing: &Pairing) -> (Vec3, f32) {
    // The killer's frame: +y ahead (along `yaw`), +x to its right.
    let turn = glam::Quat::from_rotation_z(yaw - std::f32::consts::FRAC_PI_2);
    let face = (yaw + pairing.yaw).rem_euclid(std::f32::consts::TAU);
    (attacker + turn * pairing.offset, face)
}

/// A killmove playing.
#[derive(Debug, Clone, PartialEq)]
pub struct Killmove {
    pub attacker: GlobalFormId,
    pub victim: GlobalFormId,
    /// The idle and its paired event.
    pub idle: GlobalFormId,
    pub event: String,
    pub decapitation: bool,
    /// The weapon the victim dies by.
    pub weapon: Option<GlobalFormId>,
    /// Where the victim stands and when it dies.
    pub pairing: Pairing,
    /// The paired clip the killer's graph plays ([`paired_file`]); `None`
    /// for a killer without a graph.
    pub clip: Option<(u32, String)>,
    /// Seconds it has played.
    pub timer: f32,
    /// The victim stands where the pair wants it.
    pub aligned: bool,
    /// The head came off.
    pub beheaded: bool,
}

impl Queries for KillQueries<'_> {
    fn is_weapon_out(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.spot(actor).map(|_| true)
    }
    fn paired_animation(&mut self, actor: GlobalFormId) -> Option<bool> {
        let a = self.ask;
        if actor == a.attacker {
            Some(a.attacker_paired)
        } else if actor == a.target {
            Some(a.target_paired)
        } else {
            None
        }
    }
    fn attack_state(&mut self, actor: GlobalFormId) -> Option<f32> {
        self.spot(actor).map(|_| 0.0)
    }
    fn heading(&mut self, reference: GlobalFormId) -> Option<f32> {
        self.spot(reference).map(|(_, yaw)| heading(yaw))
    }
    fn position(&mut self, reference: GlobalFormId) -> Option<[f32; 3]> {
        match self.spot(reference) {
            Some((feet, _)) => Some(feet.to_array()),
            None => self.inner.position(reference),
        }
    }
    fn is_last_hostile_actor(&mut self, actor: GlobalFormId) -> Option<bool> {
        (actor == self.ask.target).then_some(self.ask.last_hostile)
    }
    fn graph_variable(&mut self, actor: GlobalFormId, _name: &str) -> Option<f32> {
        // `IsEquipping`: it is not drawing its weapon mid-fight.
        self.spot(actor).map(|_| 0.0)
    }
    fn should_attack_kill(&mut self, attacker: GlobalFormId, target: GlobalFormId) -> Option<bool> {
        let a = self.ask;
        Some(attacker == a.attacker && target == a.target && a.would_kill)
    }
    fn is_attack_type(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> Option<bool> {
        self.inner.is_attack_type(actor, keyword)
    }
    fn is_staggered(&mut self, actor: GlobalFormId) -> Option<bool> {
        let a = self.ask;
        if actor == a.attacker {
            Some(a.attacker_staggered)
        } else if actor == a.target {
            Some(a.target_staggered)
        } else {
            None
        }
    }
    fn random_percent(&mut self) -> i32 {
        self.rng.range(0.0, 100.0) as i32
    }
    fn is_blocking(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_blocking(actor)
    }
    fn furniture_use(&mut self, actor: GlobalFormId) -> Option<FurnitureUse> {
        // In a fight, on no furniture.
        self.spot(actor)
            .map(|_| FurnitureUse::default())
            .or_else(|| self.inner.furniture_use(actor))
    }
    // The rest: the runtime's.
    fn global_value(&mut self, global: GlobalFormId) -> Option<f32> {
        self.inner.global_value(global)
    }
    fn quest_stage(&mut self, quest: GlobalFormId) -> i32 {
        self.inner.quest_stage(quest)
    }
    fn quest_stage_done(&mut self, quest: GlobalFormId, stage: i32) -> bool {
        self.inner.quest_stage_done(quest, stage)
    }
    fn quest_running(&mut self, quest: GlobalFormId) -> bool {
        self.inner.quest_running(quest)
    }
    fn quest_completed(&mut self, quest: GlobalFormId) -> bool {
        self.inner.quest_completed(quest)
    }
    fn quest_variable(&mut self, quest: GlobalFormId, name: &str) -> Option<f32> {
        self.inner.quest_variable(quest, name)
    }
    fn alias_ref(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.inner.alias_ref(alias)
    }
    fn alias_location(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.inner.alias_location(alias)
    }
    fn base_object(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.base_object(reference)
    }
    fn is_disabled(&mut self, reference: GlobalFormId) -> bool {
        self.inner.is_disabled(reference)
    }
    fn is_dead(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_dead(actor)
    }
    fn faction_rank(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> Option<i32> {
        self.inner.faction_rank(actor, faction)
    }
    fn race(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.race(actor)
    }
    fn is_female(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.inner.is_female(actor)
    }
    fn is_child(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_child(actor)
    }
    fn level(&mut self, actor: GlobalFormId) -> Option<i32> {
        self.inner.level(actor)
    }
    fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.inner.has_keyword(form, keyword)
    }
    fn ref_types(&mut self, reference: GlobalFormId) -> Vec<GlobalFormId> {
        self.inner.ref_types(reference)
    }
    fn location_has_ref_type(&mut self, location: GlobalFormId, ref_type: GlobalFormId) -> bool {
        self.inner.location_has_ref_type(location, ref_type)
    }
    fn item_count(&mut self, reference: GlobalFormId, item: GlobalFormId) -> i32 {
        self.inner.item_count(reference, item)
    }
    fn actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        self.inner.actor_value(actor, value)
    }
    fn dead_count(&mut self, base: GlobalFormId) -> Option<i32> {
        self.inner.dead_count(base)
    }
    fn in_cell(&mut self, reference: GlobalFormId, cell: GlobalFormId) -> bool {
        self.inner.in_cell(reference, cell)
    }
    fn current_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.current_location(reference)
    }
    fn editor_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.editor_location(reference)
    }
    fn parent_location(&mut self, location: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.parent_location(location)
    }
    fn linked_ref(
        &mut self,
        reference: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        self.inner.linked_ref(reference, keyword)
    }
    fn combat_target(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.combat_target(actor)
    }
    fn player(&mut self) -> Option<GlobalFormId> {
        self.inner.player()
    }
    fn talked_to_player(&mut self, actor: GlobalFormId) -> bool {
        self.inner.talked_to_player(actor)
    }
    fn current_package(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.current_package(actor)
    }
    fn in_dialogue_with_player(&mut self, actor: GlobalFormId) -> bool {
        self.inner.in_dialogue_with_player(actor)
    }
    fn has_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        self.inner.has_spell(actor, spell)
    }
    fn has_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        self.inner.has_perk(actor, perk)
    }
    fn base_actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        self.inner.base_actor_value(actor, value)
    }
    fn in_combat(&mut self, actor: GlobalFormId) -> bool {
        self.inner.in_combat(actor)
    }
    fn is_in_interior(&mut self, reference: GlobalFormId) -> bool {
        self.inner.is_in_interior(reference)
    }
    fn parent_cell(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.parent_cell(reference)
    }
    fn worldspace(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.worldspace(reference)
    }
    fn form_list(&mut self, list: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        self.inner.form_list(list)
    }
    fn friend_hits(&mut self, actor: GlobalFormId) -> u32 {
        self.inner.friend_hits(actor)
    }
    fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> i32 {
        self.inner.relationship_rank(a, b)
    }
    fn voice_type(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.voice_type(actor)
    }
    fn keyword_data(&mut self, location: GlobalFormId, keyword: GlobalFormId) -> f32 {
        self.inner.keyword_data(location, keyword)
    }
    fn is_bleeding_out(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_bleeding_out(actor)
    }
    fn is_unique(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_unique(actor)
    }
    fn is_sneaking(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_sneaking(actor)
    }
    fn detects(&mut self, detector: GlobalFormId, target: GlobalFormId) -> bool {
        self.inner.detects(detector, target)
    }
    fn weapon_skill(&mut self, weapon: GlobalFormId) -> Option<i32> {
        self.inner.weapon_skill(weapon)
    }
    fn spell_skill(&mut self, spell: GlobalFormId) -> Option<i32> {
        self.inner.spell_skill(spell)
    }
    fn spell_has_keyword(&mut self, spell: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.inner.spell_has_keyword(spell, keyword)
    }
    fn spell_casting_perk(&mut self, spell: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.spell_casting_perk(spell)
    }
    fn worn_has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.inner.worn_has_keyword(actor, keyword)
    }
    fn has_magic_effect(&mut self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        self.inner.has_magic_effect(actor, effect)
    }
    fn actor_value_percent(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        self.inner.actor_value_percent(actor, value)
    }
    fn is_guard(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_guard(actor)
    }
    fn crime_gold(&mut self, faction: GlobalFormId, kind: u8) -> f32 {
        self.inner.crime_gold(faction, kind)
    }
    fn crime_faction(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.crime_faction(actor)
    }
    fn is_alarmed(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_alarmed(actor)
    }
    fn can_pay_crime_gold(&mut self, actor: GlobalFormId) -> bool {
        self.inner.can_pay_crime_gold(actor)
    }
    fn is_trespassing(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_trespassing(actor)
    }
    fn lock_level(&mut self, reference: GlobalFormId) -> Option<u8> {
        self.inner.lock_level(reference)
    }
    fn sleeping(&mut self, actor: GlobalFormId) -> bool {
        self.inner.sleeping(actor)
    }
    fn is_essential(&mut self, actor: GlobalFormId) -> bool {
        self.inner.is_essential(actor)
    }
    fn is_poison(&mut self, form: GlobalFormId) -> bool {
        self.inner.is_poison(form)
    }
    fn equipped_item_type(&mut self, actor: GlobalFormId, hand: i32) -> Option<f32> {
        self.inner.equipped_item_type(actor, hand)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_enemy_near_is_not_the_last() {
        let g = |n| GlobalFormId::new(0, n);
        let (me, victim, other) = (g(7), g(1), g(2));
        let near = Vec3::new(300.0, 0.0, 0.0);
        let far = Vec3::new(LAST_HOSTILE_RADIUS + 10.0, 0.0, 0.0);
        assert!(last_hostile(
            me,
            victim,
            Vec3::ZERO,
            [(victim, Some(me), near, true)]
        ));
        assert!(!last_hostile(
            me,
            victim,
            Vec3::ZERO,
            [(other, Some(me), near, true)]
        ));
        // Far, dead, or fighting someone else: it does not count.
        assert!(last_hostile(
            me,
            victim,
            Vec3::ZERO,
            [(other, Some(me), far, true)]
        ));
        assert!(last_hostile(
            me,
            victim,
            Vec3::ZERO,
            [(other, Some(me), near, false)]
        ));
        assert!(last_hostile(
            me,
            victim,
            Vec3::ZERO,
            [(other, Some(victim), near, true)]
        ));
    }

    #[test]
    fn each_attack_has_its_action() {
        assert_eq!(action(Swing::Right, true), "ActionRightPowerAttack");
        assert_eq!(action(Swing::Dual, false), "ActionDualAttack");
        assert!(is_paired("pa_KillMoveShortB"));
        assert!(!is_paired("attackStart"));
    }

    #[test]
    fn the_victim_faces_the_attacker_in_front_of_it() {
        // Facing north (+y): heading 0; east: 90.
        assert!((heading(std::f32::consts::FRAC_PI_2) - 0.0).abs() < 1e-3);
        assert!((heading(0.0) - 90.0).abs() < 1e-3);
        let (at, yaw) = align(Vec3::ZERO, 0.0, &Pairing::fallback());
        assert!((at - Vec3::new(PAIRED_DISTANCE, 0.0, 0.0)).length() < 1e-3);
        assert!((yaw - std::f32::consts::PI).abs() < 1e-5);
        // Facing each other: 180 degrees apart.
        let rel = (heading(yaw) - heading(0.0)).rem_euclid(360.0);
        assert!((rel - 180.0).abs() < 1e-3);
    }

    #[test]
    fn the_victim_stands_where_the_paired_root_says() {
        // 2 units to the killer's right and 55 ahead, turned to face it
        // but for 10 degrees; the killer faces north (+y).
        let p = Pairing {
            offset: Vec3::new(2.0, 55.0, 0.0),
            yaw: 170f32.to_radians(),
            ..Pairing::fallback()
        };
        let north = std::f32::consts::FRAC_PI_2;
        let (at, yaw) = align(Vec3::new(100.0, 0.0, 5.0), north, &p);
        assert!((at - Vec3::new(102.0, 55.0, 5.0)).length() < 1e-3, "{at}");
        assert!((yaw - (90f32 + 170.0).to_radians()).abs() < 1e-4);
    }

    #[test]
    fn a_paired_file_gives_the_offset_and_the_times() {
        use sky_hkx::writer::{EncodedAnimation, write_named};
        use sky_hkx::{AnnotationTrack, QsTransform};
        let names = ["PairedRoot", "2_", "NPC"].map(|n| AnnotationTrack {
            name: n.into(),
            annotations: Vec::new(),
        });
        let behind = QsTransform {
            translation: [0.0, 80.0, 0.0],
            rotation: [0.0, 0.0, 1.0, 0.0],
            scale: [1.0; 3],
        };
        let frame = [QsTransform::IDENTITY, behind, QsTransform::IDENTITY];
        let anim = EncodedAnimation::Interleaved {
            duration: 3.0,
            tracks: 3,
            transforms: [frame, frame].concat(),
        };
        let file =
            AnimationContainer::parse(&write_named(&[], &[(anim, names.to_vec())], &[])).unwrap();
        let triggers = vec![
            (1.0, "2_Decapitate".to_owned()),
            (2.5, "2_KillActor".to_owned()),
        ];
        let p = Pairing::of(&triggers, &file).unwrap();
        assert!((p.offset - Vec3::new(0.0, 80.0, 0.0)).length() < 1e-3);
        assert!((p.yaw.abs() - std::f32::consts::PI).abs() < 1e-3);
        assert_eq!((p.kill_at, p.decapitate_at), (2.5, Some(1.0)));
        // Without a kill event the victim dies as the killer's side ends,
        // which the werewolf's does before the file is over.
        let ends = [(-0.8, "NPCPairedStop"), (1.7, "NPCPairedStop")];
        let p = Pairing::of(&ends.map(|(t, e)| (t, e.to_owned())), &file).unwrap();
        assert_eq!(p.kill_at, 1.7);
        let p = Pairing::of(&[(0.0, "2_PairEnd".to_owned())], &file).unwrap();
        assert_eq!(p.kill_at, 3.0);
        let p = Pairing::of(&[], &file).unwrap();
        assert_eq!((p.kill_at, p.decapitate_at), (3.0, None));
    }
}
