//! The AI in the game loop: [`LiveAi`] runs the actors of the cells the
//! viewer shows ([`AiDriver`]), hands their motion to the scene, writes
//! where they are back to the runtime (`GetPosition` follows), and moves
//! actors whose package place is in another space (an interior, another
//! worldspace) there "offscreen".
//!
//! # Cells
//!
//! Every frame the viewer says which cells are shown. A cell that comes
//! in is read on a worker ([`CellAi::read`]: navmeshes, actors, packages
//! and the place each package sends its actor to); a cell that goes
//! drops its navmeshes and actors. Nothing is read on the frame, and a
//! frame never waits for a read. While the script runtime is still
//! starting, reads wait, so packages are chosen with their conditions
//! from the start.
//!
//! The host holds back the actors of a cell that loads
//! ([`ScriptHost::set_hold_actors`]) until their read arrives and each is
//! placed: one that is elsewhere never shows at its record's spot, and
//! one placed again shows there at once. A cell loaded again whose read
//! is applied already is released at once, one the AI is not given after
//! a second; any actor still held after [`HostConfig::hold_timeout`] is
//! shown with a warning ([`HostStats::held_timeouts`]).
//!
//! [`HostConfig::hold_timeout`]: crate::scripts::HostConfig::hold_timeout
//! [`HostStats::held_timeouts`]: crate::scripts::HostStats::held_timeouts
//!
//! # Where an actor is
//!
//! The runtime owns it: a position and the cell holding it
//! ([`Runtime::parent_cell`], `GetParentCell`). The AI writes both when
//! it moves an actor to another space ([`Runtime::set_reference_location`]);
//! a script's `MoveTo` sets both too, and a running actor that walks into
//! another grid cell moves the cell too. An actor is *away* when that cell is
//! not in its record's space: it is hidden in its own cell
//! ([`ScriptHost::set_away`]), and when a cell of the space shown holds
//! its position it shows there ([`ScriptHost::visit`]) and runs. What
//! [`LiveAi::away`] lists is rebuilt from the runtime whenever a cell
//! loads or a script moves the actor, so a script always wins.
//! A body that lies in a cell other than the one it is read with is away
//! too: it is shown with the cell it lies in, and nothing runs it. One the
//! AI still lists (killed with the world held, which the AI is not told
//! of) stays where it is until the shown cell the AI has it in goes; from
//! then on the same holds.
//! Not done: one never read this game (a non-persistent actor of a
//! cell not visited since the load) is not brought back.
//!
//! # Actors brought in
//!
//! A cell's read holds its initially disabled actors too: one a script or
//! its enable parent enables runs from then on. An actor whose record is
//! in a cell never read (a script's `MoveTo` brought it into the space
//! shown) or that has no record (`PlaceAtMe`) is read alone on the worker
//! ([`CellAi::read_actor`]) and visits the cell it stands in. Such actors
//! are looked for when a script changes one and when a cell comes in
//! ([`Runtime::moved_actors`]), never every frame.
//!
//! # People of places not visited
//!
//! A persistent actor of a cell never read, which a package of its own
//! sends into a shown cell, is read with that cell and stands where its
//! package has it; so is a temporary one whose persist location the
//! player is in (`live/people.rs`, [`Census`]).
//!
//! # Places in another space
//!
//! A package a scene gives is tried first (`live/scenes.rs`).
//! Each package's place is resolved from the records to a space and a
//! point ([`Place`]). The method, after UESP and the CK wiki ("AI
//! packages" run offscreen at low process, `Actor.MoveToPackageLocation`):
//!
//! - **On load**: an actor whose package (schedule and conditions now)
//!   sends it to another space is moved there at once: it was not
//!   loaded, so it has been there all along ("teleport when unloaded").
//!   It never shows in its own cell. One that was away (it had gone
//!   elsewhere in this game) is left where it is and walks from there.
//! - **Running**: when the package of a running actor sends it to another
//!   space, it walks to the shown load door toward that space with the
//!   shortest walk on both sides together ([`Ways`], `AiHost::way_to`,
//!   [`crate::routes::walk_by`]) and moves
//!   when it reaches it (see "Through a door"). With no door into
//!   that space, a door into a space it is reached through does
//!   ([`ways_toward`], [`Ways::toward`]: the Mare's front door on the way
//!   to Dragonsreach, Dragonsreach's door on the way to its jail). It also moves when the player is farther than
//!   [`LiveConfig::pop_radius`]. With no door, or one it does not reach,
//!   it waits; after [`LiveConfig::patience`] it first walks to a
//!   navmesh point the player does not see, and goes from there once
//!   unseen. A wait counts for one package, and ends when the actor
//!   stops waiting.
//! - **Offstage** (away, or at home in a cell no longer shown,
//!   [`LiveAi::offstage`]): a few such actors a frame
//!   ([`LiveConfig::offscreen_per_frame`], in turn) have their package
//!   chosen again; when it changed, the actor walks there ([`Trip`]):
//!   at walking speed along the fewest load doors between the spaces
//!   ([`crate::routes::SpaceGraph`]), straight within each space, and
//!   through each door at once. The runtime follows where it is. With
//!   no known way it moves at once. A script's move holds until the
//!   package changes.
//! - **Through a door**: a running actor that reaches its door (within
//!   [`LiveConfig::door_reach`] of it in plan view and in height, or where
//!   its walk to the navmesh's door triangle in front of it ends) goes on
//!   from the door's far side the same way.
//!   Coming into a shown cell through a door (or unseen), a trip ends
//!   and the actor runs there; one at home walks on to its place.
//! - **Guides**: a package that escorts the player (its own procedure or
//!   a branch's) does not walk on without the player. Where it stands as
//!   a load door from the player's space lets out (within
//!   [`LiveConfig::door_reach`]) and its way does not go back through
//!   that space, it waits; its cell loading does not put it where it
//!   leads. Nothing of the wait is saved: it is told by where the guide
//!   and the player are.
//!   TODO(unverified): what the original does with a guide at a load door.
//! - **Arriving near the player**: an actor never appears or vanishes
//!   within [`LiveConfig::pop_radius`] of the player, save one read as
//!   the player comes into its persist location. A move into the
//!   shown space near the player puts the actor at a shown load door
//!   from the space it is in (or one that is reached through),
//!   and it walks to its place. With no such door the move waits; after
//!   [`LiveConfig::patience`] it happens once the player does not see the
//!   place. "Seen" is within [`LiveConfig::near_view`], or within
//!   [`LiveConfig::pop_radius`] and in front of the player.
//! - Actors sent to one place stand apart ([`LiveConfig::spread`]).
//!
//! # Unverified
//!
//! - Offstage travel walks straight lines between doors at walking
//!   speed: the original's low-process travel over `NAVI` and its costs
//!   is not followed, and doors are passed without opening (no door
//!   animation).
//! - "Seen" is a distance and a half-plane in front of the player, not a
//!   line of sight test.
//! - The doors known are those of the spaces read so far (the spaces of
//!   the shown cells and of their actors' places, and those their doors
//!   lead to, [`LiveConfig::explore_budget`] spaces per read), up to
//!   [`crate::routes::MAX_HOPS`] doors deep.
//! - Actors of cells never loaded are known only when a package of theirs
//!   sends them into a shown cell ([`Census`]), and are persistent or
//!   persist with the player's location, or when a quest alias or a scene
//!   gives them a package (`live/sent.rs`): not one a script sends there
//!   otherwise.
//! - An actor going home to a cell of the shown space that is not shown
//!   stays hidden until that cell loads.
//! - A load door counts as reached within [`LiveConfig::door_reach`] of
//!   its origin, in plan view and in height, apart, and less than a floor
//!   (128) from its door triangle, or as near in plan view to the point in
//!   front of it as a walk to the package's location ends: up to the
//!   location's radius, 256 at most, whatever the procedure and with no
//!   look for a wall, as the walker stops there and a nearer limit would
//!   leave it standing.
//! - Non-persistent actors move like persistent ones. A visitor keeps its
//!   record's draw.
//! - Actors sent to one place offstage stand on a spiral around it; the
//!   cell's beds and markers are used once it runs.

mod dress;
mod followers;
mod info_map;
mod people;
mod scenes;
mod sent;

pub use followers::CATCH_UP;
pub use people::{Census, People, Whereabouts};

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Bound;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::locomotion::within;
use sky_ai::navmesh::NavWorld;
use sky_ai::procedure::arrival_tolerance;
use sky_ai::{AiConfig, GameTime, PackageLocation, TickStats};
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_render::ActorRecipe;
use sky_runtime::Runtime;
use sky_world::{CellSpace, Transform, World};

use crate::adapt::{CellRef, Draw, actor_key};
use crate::ai::{
    AiDriver, AiFrame, CellActor, CellAi, Place, Places, RefCache, WayOut, Ways, actor_matrix,
    load_package, sense_actors, space_of_cell, yaw_of,
};
use crate::animation::{ProjectSource, vfs_projects};
use crate::doors::{self, Destination};
use crate::frame_parts::noted;
use crate::furniture::{MarkerSource, cell_furniture, vfs_markers};
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::routes::{Leg, SpaceGraph, explore};
use crate::scripts::{CellKey, ScriptHost};
use crate::sink::SceneSink;
use crate::stream::grid_of;
use crate::travel::SpaceKey;

/// An actor the AI does not run: disabled, dead, or thrown down (its
/// ragdoll is all there is of it until it gets up).
fn still(rt: &Runtime, id: GlobalFormId) -> bool {
    !rt.is_shown(id) || rt.is_dead(id) || rt.is_ragdolled(id)
}

/// The least the player fades to. The Papyrus Index page of
/// `Actor.SetAlpha` says the player always stays partly visible;
/// TODO(unverified): how much.
const PLAYER_LEAST_ALPHA: f32 = 0.1;
/// The player's own alpha while invisible.
const INVISIBLE_ALPHA: f32 = 0.2;

/// The actors scripts left see-through (`Actor.SetAlpha`), by the keys
/// they are drawn under: the player's body and arms both.
fn actor_alphas(rt: &Runtime) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    // TODO(unverified): how faint; the original draws a shimmer.
    for actor in rt.invisible_actors() {
        if actor == rt.player() {
            out.push((PLAYER_KEY.to_owned(), INVISIBLE_ALPHA));
            out.push((VIEW_MODEL_KEY.to_owned(), INVISIBLE_ALPHA));
        } else {
            out.push((actor_key(actor), 0.0));
        }
    }
    for b in rt.bodies().into_iter().filter(|b| b.alpha < 1.0) {
        if b.actor == rt.player() {
            let alpha = b.alpha.max(PLAYER_LEAST_ALPHA);
            out.push((PLAYER_KEY.to_owned(), alpha));
            out.push((VIEW_MODEL_KEY.to_owned(), alpha));
        } else {
            out.push((actor_key(b.actor), b.alpha));
        }
    }
    out
}

/// Seconds a fallen actor waits for its ragdoll to be made before it gets
/// up anyway (no collision to make one, or its cell is gone).
/// TODO(unverified): the original's timings are not published; these are
/// chosen to look right.
const RAGDOLL_WAIT: f32 = 2.0;
/// Seconds a fallen actor lies at least, once its ragdoll is at rest.
const GET_UP_REST: f32 = 2.0;
/// Seconds after which a fallen actor gets up even if its ragdoll still
/// moves (stuck on a slope, shoved by something).
const GET_UP_LIMIT: f32 = 12.0;

/// Whether an actor that has lain `age` seconds gets up: `ragdoll` says
/// whether it has a ragdoll and if that is at rest.
fn gets_up(age: f32, ragdoll: Option<bool>) -> bool {
    match ragdoll {
        Some(at_rest) => age >= GET_UP_LIMIT || (at_rest && age >= GET_UP_REST),
        None => age >= RAGDOLL_WAIT,
    }
}

/// Tuning of [`LiveAi`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveConfig {
    pub ai: AiConfig,
    /// The actors' character controller at scale 1.
    pub capsule: PlayerConfig,
    /// Actors away whose package is chosen again each frame, in turn.
    pub offscreen_per_frame: usize,
    /// An actor this close to a load door toward its package's space,
    /// in plan view and in height, goes through.
    pub door_reach: f32,
    /// No actor appears or vanishes this close to the player (see the
    /// module docs).
    pub pop_radius: f32,
    /// On load, an actor farther than this past its package location's
    /// radius stands at the location instead (unless a script moved it).
    pub load_snap: f32,
    /// How far apart actors sent to one place stand.
    pub spread: f32,
    /// Seconds an actor waits for a door (to leave, or to come in near
    /// the player) before it may go where the player does not see.
    pub patience: f32,
    /// Within this of the player everything counts as in view; farther
    /// (and within [`LiveConfig::pop_radius`]), what is in front.
    pub near_view: f32,
    /// Spaces whose doors a cell read may read ([`crate::routes::explore`]).
    pub explore_budget: usize,
}

impl Default for LiveConfig {
    fn default() -> Self {
        LiveConfig {
            ai: AiConfig::default(),
            capsule: PlayerConfig::default(),
            offscreen_per_frame: 8,
            door_reach: 160.0,
            pop_radius: 8192.0,
            load_snap: 512.0,
            spread: 64.0,
            patience: 60.0,
            near_view: 1024.0,
            explore_budget: 48,
        }
    }
}

/// An actor that is not running: out of its record's space, or at home
/// in a cell not shown. Where it is (as the runtime says) and why.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Away {
    /// Out of its record's space (else at home, its cell not shown).
    pub out: bool,
    pub space: SpaceKey,
    pub at: Vec3,
    pub yaw: f32,
    /// The cell holding it.
    pub cell: Option<GlobalFormId>,
    /// The place it was sent to (it may stand apart from it).
    pub target: Vec3,
    /// The package that sent it there (a script's move: the package of
    /// then).
    pub package: Option<GlobalFormId>,
}

/// Where an arrow is drawn: at its position, its model's forward axis
/// (+Y) along its flight.
pub fn arrow_transform(a: &crate::archery::Arrow) -> glam::Mat4 {
    let rotation = glam::Quat::from_rotation_arc(Vec3::Y, a.direction());
    glam::Mat4::from_rotation_translation(rotation, a.position)
}

/// What was read about an actor, kept while its cell is shown or while
/// it is away (an actor away needs it when its own cell is not loaded).
#[derive(Debug, Clone)]
struct Known {
    spec: sky_ai::ActorSpec,
    scale: f32,
    recipe: Option<Arc<ActorRecipe>>,
    project: Option<Arc<sky_hkx::graph::Project>>,
    places: Vec<Places>,
    /// The packages its quest aliases give it, tried before its own.
    aliased: Vec<Aliased>,
    /// The package a scene gives it, tried before those.
    scene: Option<scenes::Directed>,
    home: Option<SpaceKey>,
    /// What it fights with ([`crate::combat`]).
    gear: crate::combat::Gear,
}

impl Known {
    /// Whether any package it may run guides `who`.
    fn may_lead(&self, who: GlobalFormId) -> bool {
        let given = self.scene.iter().map(|s| &s.given).chain(&self.aliased);
        let mut all = given.map(|a| &a.package).chain(&self.spec.packages);
        all.any(|p| p.leads(who))
    }
}

/// A package a quest alias or a scene gives an actor.
#[derive(Debug, Clone)]
struct Aliased {
    quest: GlobalFormId,
    package: sky_ai::Package,
    places: Places,
}

/// What the cell reader reads besides records: furniture markers and the
/// actors' behavior projects.
#[derive(Clone)]
pub struct AiAssets {
    pub markers: MarkerSource,
    pub projects: ProjectSource,
    /// The killmoves' paired clips ([`crate::combat::Combat::set_pairings`]).
    pub pairings: Option<crate::combat::killmove::Pairings>,
    /// How high the furniture clips hold the pelvis
    /// ([`AiDriver::set_pelvis_heights`]).
    pub pelvis: Option<crate::pelvis::PelvisHeights>,
}

impl AiAssets {
    /// Both read from `vfs`, cached.
    pub fn from_vfs(vfs: Arc<sky_vfs::Vfs>) -> AiAssets {
        let projects = vfs_projects(Arc::clone(&vfs));
        AiAssets {
            markers: vfs_markers(Arc::clone(&vfs)),
            pairings: Some(crate::combat::killmove::Pairings::from_vfs(
                Arc::clone(&vfs),
                Arc::clone(&projects),
            )),
            projects,
            pelvis: Some(crate::pelvis::PelvisHeights::from_vfs(Arc::clone(&vfs))),
        }
    }

    /// Fills in the furniture of `c` (read from `scene`) and its actors'
    /// behavior projects.
    pub fn fill(&self, world: &World<'_>, scene: &sky_world::CellScene, c: &mut CellAi) {
        c.furniture = cell_furniture(world, scene, &self.markers);
        c.inner_doors = crate::door_use::inner_doors(world, scene);
        for actor in c.actors.iter_mut().chain(&mut c.disabled) {
            self.fill_actor(actor);
        }
    }

    /// Fills in one actor's behavior project.
    fn fill_actor(&self, actor: &mut CellActor) {
        actor.project = actor
            .recipe
            .as_ref()
            .and_then(|r| r.animation.as_ref())
            .and_then(|anim| (self.projects)(&anim.project));
        // Its skeleton is read here, not on the frame that seats it.
        if let (Some(heights), Some(p)) = (&self.pelvis, &actor.project) {
            heights.warm(p);
        }
    }
}

/// Reads the AI of one cell (on the worker).
pub type CellReader = Arc<dyn Fn(GlobalFormId) -> Option<CellAi> + Send + Sync>;

/// Reads one actor that is not where its record has it, from its
/// reference and base (on the worker; [`CellAi::read_actor`]).
pub type ActorReader = Arc<dyn Fn(GlobalFormId, GlobalFormId) -> Option<CellActor> + Send + Sync>;

/// Reads the people sent into a cell from others, for a player where
/// [`Whereabouts`] says (on the worker).
pub type PeopleReader = Arc<dyn Fn(GlobalFormId, &Whereabouts) -> Option<People> + Send + Sync>;

/// What the worker is asked for.
enum Ask {
    Cell(GlobalFormId),
    Actor(GlobalFormId, GlobalFormId),
}

/// What it answers.
enum Answer {
    Cell(GlobalFormId, Option<Box<CellAi>>),
    People(GlobalFormId, Option<Box<People>>),
    /// Those asked for by name ([`sent`]).
    Named(Arc<[GlobalFormId]>, Option<Box<People>>),
    Actor(GlobalFormId, GlobalFormId, Option<Box<CellActor>>),
}

/// What one [`LiveAi::update`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveStats {
    pub tick: TickStats,
    /// Wall time of the whole update (tick included).
    pub time: Duration,
    /// Actors moved to another space this frame.
    pub moved: usize,
    /// Actors that started visiting a shown cell this frame.
    pub visits: usize,
    /// Actors away from their record's space.
    pub away: usize,
    /// Actors the host holds back until the AI places them.
    pub held: usize,
    /// Wall time of sensing the actors against trigger volumes.
    pub sensing: Duration,
}

/// One frame of input for [`LiveAi::update`].
pub struct LiveFrame<'a, 'w> {
    pub world: &'a World<'w>,
    /// The script host (owning the runtime), when scripts run.
    pub host: Option<&'a mut ScriptHost>,
    pub scene: &'a mut dyn SceneSink,
    pub collision: Option<&'a mut CollisionWorld>,
    /// The space shown and its shown cells (id, the host's key).
    pub here: Option<SpaceKey>,
    pub cells: &'a [(GlobalFormId, CellKey)],
    pub player: Vec3,
    /// Where the player looks, level (zero: unknown, all near is seen).
    pub view: Vec3,
    /// Real seconds since the last frame.
    pub dt: f32,
    pub time: GameTime,
    /// Whether the collision under a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
}

/// The skeleton node a beheading cuts at (lowercase).
const HEAD_NODE: &str = "npc head [head]";
/// How fast a severed head leaves: away from the killer, and up (game
/// units a second). TODO(unverified): a guess, not the game's.
const HEAD_THROW: (f32, f32) = (120.0, 80.0);

/// Units in front of its caster a summoned creature appears when its
/// spell landed nowhere near.
const SUMMON_AHEAD: f32 = 150.0;
/// The farthest from its caster a summoned creature appears.
const SUMMON_REACH: f32 = 4096.0;
/// Seconds a summon of a loaded save waits for its cell to be shown
/// before it is taken out of the game.
const SUMMON_RESTORE_WAIT: f32 = 10.0;

/// Away actors kept at most: past it, those of other spaces whose own
/// cell is not shown are forgotten (the runtime still knows where they
/// are; their cell's next load finds them away again).
const AWAY_LIMIT: usize = 2048;

/// Where a running actor was last written: feet, yaw, grid cell.
type Written = (Vec3, f32, Option<(i32, i32)>);

/// Actors held in a cell the AI is not given are shown after this.
const UNASKED_HOLD: Duration = Duration::from_secs(1);

/// An actor this close (in plan view) to the point in front of a load door
/// (its door triangle) has reached the door, or as close as its walk there
/// ends ([`arrival_tolerance`]) when that is farther.
const DOOR_APPROACH: f32 = 64.0;

/// Feet this far above or below a door's floor are on another one, as in
/// [`within`].
const STOREY: f32 = 128.0;

/// Whether feet at `feet` are at the load door whose origin is at `door`
/// and whose floor is where `floor` is (the point in front of it, or the
/// door itself with no navmesh): within `reach` of the origin in plan view
/// and in height, apart, as the origin need not be on the floor (68 units
/// under it at the way out of Helgen's keep), and on that floor, not on
/// one above or below it.
fn at_door(feet: Vec3, door: Vec3, floor: Vec3, reach: f32) -> bool {
    feet.truncate().distance(door.truncate()) <= reach
        && (feet.z - door.z).abs() <= reach
        && (floor == door || (feet.z - floor.z).abs() < STOREY)
}

/// A running actor not seen waiting for a door this long (seconds) since
/// stopped waiting.
const LEAVE_STALE: f32 = 1.0;

/// An offstage actor not seen waiting for a way in this long (seconds)
/// since stopped waiting (offstage actors are looked at in turn).
const ARRIVE_STALE: f32 = 10.0;

/// Points tried for a walk out of view, and how far.
const DETOUR_TRIES: usize = 12;
const DETOUR_RADIUS: f32 = 1536.0;

/// A travelling actor's position goes to the runtime at least this often
/// (seconds).
const TELL_EVERY: f32 = 1.0;

/// The AI of the shown cells. See the module docs.
pub struct LiveAi {
    pub driver: AiDriver,
    cfg: LiveConfig,
    requests: Sender<Ask>,
    /// The people sent into a cell from others ([`Census`]), asked for.
    people_requests: Sender<(GlobalFormId, Whereabouts)>,
    results: Receiver<Answer>,
    /// Actors asked for alone and not read yet.
    /// With the base asked for: an id of a game a load left behind may
    /// be given again.
    asked: HashMap<GlobalFormId, GlobalFormId>,
    /// Those that could not be read: a teammate is not asked for again.
    unreadable: HashSet<GlobalFormId>,
    /// Those read and not applied yet.
    arrived: Vec<CellActor>,
    /// A cell was applied: actors scripts moved into the space shown are
    /// looked for.
    scan: bool,
    /// Reads that arrived and are not applied yet (None: it failed).
    held: Vec<(GlobalFormId, Option<CellAi>)>,
    /// Shown cells and their host keys.
    active: HashMap<GlobalFormId, CellKey>,
    /// The space each of those cells was shown in.
    cell_spaces: HashMap<GlobalFormId, SpaceKey>,
    /// Cells asked for and not read yet.
    pending: HashSet<GlobalFormId>,
    /// The actors each shown cell's records place there.
    cell_actors: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    known: HashMap<GlobalFormId, Known>,
    /// What the actors a trade dressed were given ([`dress`]).
    dressed: HashMap<GlobalFormId, dress::Dressed>,
    away: BTreeMap<GlobalFormId, Away>,
    /// Actors shown in a cell they visit.
    visiting: HashSet<GlobalFormId>,
    /// The people each shown cell's census read listed, the cells whose
    /// read is awaited, and the reads not applied yet.
    people: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// Reads of a cell's people asked for and not answered.
    asked_people: HashMap<GlobalFormId, u32>,
    held_people: Vec<(GlobalFormId, People)>,
    /// Those an alias or a scene sends ([`sent`]).
    sent: sent::Sent,
    /// Away actors the runtime was not told of ([`people`]).
    unseen: HashSet<GlobalFormId>,
    /// The persist location of each temporary actor read as one of a
    /// cell's people ([`people`]).
    persisting: HashMap<GlobalFormId, GlobalFormId>,
    /// The cell the player stands in, and his location with those it is
    /// part of.
    player_at: Option<GlobalFormId>,
    locations: Arc<[GlobalFormId]>,
    /// Where each running actor was last written to the runtime, and
    /// the grid cell then (in a worldspace).
    written: HashMap<GlobalFormId, Written>,
    here: Option<SpaceKey>,
    ways: Ways,
    /// The host's doors version and the space `ways` was built for.
    ways_for: Option<(u64, Option<SpaceKey>)>,
    /// The last away actor whose package was chosen again.
    cursor: Option<GlobalFormId>,
    /// The creature races' movement types, read at the first summon.
    race_speeds: Option<crate::physics::RaceSpeeds>,
    /// Visits and starts to look for (cells, away actors or scripts
    /// changed).
    dirty: bool,
    stats: LiveStats,
    /// Real seconds since start, the player and where they look.
    pub(crate) clock: f32,
    player: Vec3,
    view: Vec3,
    /// When running actors began waiting for a door out, and offstage
    /// actors for a way in near the player.
    leave_waits: HashMap<GlobalFormId, Wait>,
    /// The actors whose [`Known::scene`] is set ([`LiveAi::follow_scenes`]).
    directed: Vec<GlobalFormId>,
    arrive_waits: HashMap<GlobalFormId, Wait>,
    /// The load doors between spaces known so far.
    graph: SpaceGraph,
    /// The graph version and space `ways.toward` was built for.
    toward_for: Option<(u64, Option<SpaceKey>, usize)>,
    /// The graph version the depths in `ways.toward` are of.
    depths_at: u64,
    /// Offstage actors walking a way through spaces.
    trips: HashMap<GlobalFormId, Trip>,
    /// Running actors walking out of the player's view (their patience
    /// ran out), and where to.
    detours: HashMap<GlobalFormId, Vec3>,
    /// For detour points.
    rng: sky_ai::Rng,
    /// Corpses whose severed head a save made again, to be drawn
    /// beheaded, and the frames left to wait for them to be drawn.
    heads_restored: Vec<(GlobalFormId, u32)>,
    /// Summons a loaded save has and the world does not show yet, with
    /// the seconds each has waited for its cell ([`LiveAi::restore_summons`]).
    restoring: Vec<(sky_save::SummonState, f32)>,
    /// The behavior projects, for creatures summoned at run time.
    projects: Option<ProjectSource>,
    /// What spells show, and the spell effects drawn.
    pub spell_art: crate::spell_art::SpellArt,
    pub spell_fx: crate::spell_fx::SpellFx,
}

/// Frames a corpse whose head a save made again is waited for to be
/// drawn (its head is cut off it in the scene then).
const HEAD_RESTORE_FRAMES: u32 = 600;
/// Corpses waited for at most ([`HEAD_RESTORE_FRAMES`]).
const MAX_HEADS_RESTORED: usize = 256;

/// An actor waiting (for a door, or for a way in) since `since`, for
/// `package`, last seen waiting at `seen` (all real seconds of
/// [`LiveAi`]'s clock).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    since: f32,
    seen: f32,
    package: Option<GlobalFormId>,
}

/// An offstage actor walking a way ([`crate::routes::Leg`]s) toward its
/// package's place: it moves along each leg at walking speed and goes
/// through each door at once (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct Trip {
    legs: VecDeque<Leg>,
    at: Vec3,
    speed: f32,
    /// When the runtime was last told where it is.
    told: f32,
    /// Whether it is in a cell shown (it walks on through the shown
    /// cells it started in; coming into one, it shows).
    shown: bool,
}

impl Trip {
    /// The space it walks in now.
    pub fn space(&self) -> Option<SpaceKey> {
        self.legs.front().map(|l| l.space)
    }

    /// Where it ends.
    pub fn goal(&self) -> Option<Vec3> {
        self.legs.back().map(|l| l.to)
    }

    /// Walks `step` game units on: whether it went through a door, and
    /// whether it is at the end.
    fn walk(&mut self, mut step: f32) -> (bool, bool) {
        let mut crossed = false;
        while let Some(leg) = self.legs.front().copied() {
            let d = self.at.distance(leg.to);
            if step < d {
                self.at += (leg.to - self.at) / d * step;
                return (crossed, false);
            }
            step -= d;
            self.at = leg.to;
            if !leg.door || self.legs.len() == 1 {
                return (crossed, true);
            }
            self.legs.pop_front();
            if let Some(next) = self.legs.front() {
                self.at = next.from;
                crossed = true;
            }
        }
        (crossed, true)
    }
}

/// The space a load door's destination is in.
fn space_of(d: &Destination) -> SpaceKey {
    match *d {
        Destination::Interior { cell } => SpaceKey::Interior(cell),
        Destination::Exterior { world, .. } => SpaceKey::Exterior(world),
    }
}

/// The load doors the host shows, for actors heading out of `here`.
pub fn ways_of(world: &World<'_>, host: &ScriptHost, here: Option<SpaceKey>) -> Ways {
    Ways {
        here,
        toward: HashMap::new(),
        doors: host
            .load_doors()
            .into_iter()
            .filter_map(|(id, at, link)| {
                let d = doors::destination(world, link.door, link.position)?;
                Some(WayOut {
                    door: at,
                    to: space_of(&d),
                    arrival: Vec3::from(link.position),
                    reference: Some(id),
                })
            })
            .collect(),
    }
}

/// Reads cell `cell`'s AI from the records: an interior, or a grid cell
/// of a worldspace. None for other forms or a cell that fails to read.
pub fn read_cell(
    world: &World<'_>,
    cell: GlobalFormId,
    capsule: PlayerConfig,
    assets: Option<&AiAssets>,
) -> Option<CellAi> {
    let scene = match world.cell_space(cell)? {
        CellSpace::Interior => world.interior_cell(cell).ok()?,
        CellSpace::Exterior {
            world: ws,
            grid: Some((x, y)),
        } => world.exterior(ws, x, y).ok()??.scene,
        CellSpace::Exterior { grid: None, .. } => return None,
    };
    let mut c = CellAi::read(world, cell, &scene.actors, capsule);
    if let Some(a) = assets {
        a.fill(world, &scene, &mut c);
    }
    Some(c)
}

/// Where an actor who is down would stand up, if its ragdoll is there
/// (the feet under its pelvis).
pub type FeetOf<'a> = dyn Fn(GlobalFormId) -> Option<Vec3> + 'a;

/// How far from the pelvis, up or down, the navmesh's floor is taken for
/// the one it lies on, and how far over that floor, or over a pelvis that
/// has no navmesh under it, the collision is looked at.
const MESH_REACH: f32 = 48.0;
const OVER_MESH: f32 = 16.0;
const OVER_PELVIS: f32 = 8.0;
/// How far under a pelvis with no navmesh a floor is looked for. Short:
/// at the time limit a ragdoll may still be falling, or lie on something
/// loose, and is not to be set down on what is far below; the capsule of
/// one left in the air falls by itself.
const FLOOR_UNDER: f32 = 64.0;

/// The floor under one lying with its pelvis at `pelvis`. Where the
/// navmesh (`mesh`, its nearest point) runs there it says which floor that
/// is, for a body sunk into a floor or lying under a shelf of rubble; the
/// collision under it (`ground`: the first fixed surface under a point,
/// within a distance) says how high. TODO(unverified): where the original
/// has one get up is not documented.
fn floor_at(
    mesh: Option<Vec3>,
    ground: &dyn Fn(Vec3, f32) -> Option<f32>,
    pelvis: Vec3,
) -> Option<f32> {
    let mesh = mesh.filter(|m| {
        m.truncate().distance(pelvis.truncate()) < 1.0 && (m.z - pelvis.z).abs() <= MESH_REACH
    });
    match mesh {
        Some(m) => ground(pelvis.with_z(m.z + OVER_MESH), 2.0 * OVER_MESH).or(Some(m.z)),
        None => ground(pelvis + Vec3::Z * OVER_PELVIS, OVER_PELVIS + FLOOR_UNDER),
    }
}

/// [`floor_at`] over the game's navmeshes and collision.
fn floor_under(nav: Option<&NavWorld>, world: &CollisionWorld, pelvis: Vec3) -> Option<f32> {
    let mesh = nav.and_then(|n| n.locate(pelvis)).map(|(_, at)| at);
    floor_at(mesh, &|p, max| world.fixed_ground_below(p, max), pelvis)
}

/// Where one lying with its pelvis at `pelvis` and its lowest body at
/// height `low` stands up: under its pelvis, on the floor there. A limb
/// may hang off a ledge, so the lowest body is taken only where no floor
/// is found.
fn lying_feet(floor: &dyn Fn(Vec3) -> Option<f32>, pelvis: Vec3, low: f32) -> Option<Vec3> {
    let z = floor(pelvis).filter(|z| z.is_finite()).unwrap_or(low);
    let feet = pelvis.with_z(z);
    feet.is_finite().then_some(feet)
}

/// How far over its feet and a spot's the way between them is looked
/// along: over a step, under what one cannot walk through.
const WAY_OVER: f32 = 32.0;
/// How far over its feet a capsule is tried for room, and the rings
/// around a spot with none: this far apart, this many of them, and this
/// many directions in each.
const ROOM_OVER: f32 = 8.0;
const RING_STEP: f32 = 24.0;
const RINGS: u8 = 6;
const DIRECTIONS: u8 = 8;

/// `feet`, or where a capsule has no room there, the nearest spot around
/// it that `spot` gives (a floor someone can walk on) and that `blocked`
/// does not refuse. `feet` when none is.
fn room_near(
    feet: Vec3,
    spot: &dyn Fn(Vec3) -> Option<Vec3>,
    blocked: &dyn Fn(Vec3) -> bool,
) -> Vec3 {
    if !blocked(feet) {
        return feet;
    }
    let around = (1..=RINGS).flat_map(|ring| {
        (0..DIRECTIONS).map(move |d| {
            let turn = f32::from(d) / f32::from(DIRECTIONS) * std::f32::consts::TAU;
            feet + Vec3::new(turn.cos(), turn.sin(), 0.0) * (f32::from(ring) * RING_STEP)
        })
    });
    // Where the navmesh is at its own spot, too.
    std::iter::once(feet)
        .chain(around)
        .filter_map(spot)
        .find(|&at| !blocked(at))
        .unwrap_or(feet)
}

/// [`lying_feet`] of the ragdoll of `id`, its first body being the
/// pelvis. `None` when it has none (not made yet).
pub(crate) fn ragdoll_feet(
    world: &CollisionWorld,
    nav: Option<&NavWorld>,
    id: GlobalFormId,
) -> Option<Vec3> {
    let places = world.ragdoll_places(id.0)?;
    let pelvis = *places.first()?;
    let low = places.iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
    lying_feet(&|p| floor_under(nav, world, p), pelvis, low)
}

/// How far from its reference a corpse must lie for the reference to
/// follow (ours: nearer ones are left, so that a body placed dead is not
/// written to saves for settling).
const CORPSE_MOVED: f32 = 128.0;

/// The reference of the dead `id`, whose ragdoll came to rest, goes to
/// where the body lies: `GetDistance`, packages and `MoveTo` look there.
/// A dragon killed on the wing lands thousands of units from where it
/// died, and `dragonActorSCRIPT` gives the soul to a player near it.
pub(crate) fn corpse_lies(
    rt: &mut Runtime,
    world: &CollisionWorld,
    nav: Option<&NavWorld>,
    id: GlobalFormId,
) {
    if !rt.is_dead(id) {
        return;
    }
    let (Some(at), Some(feet)) = (rt.placement(id), ragdoll_feet(world, nav, id)) else {
        return;
    };
    if feet.is_finite() && Vec3::from_array(at.position).distance(feet) > CORPSE_MOVED {
        rt.set_reference_placement(id, feet.to_array(), at.angle);
    }
}

/// [`room_near`] the feet of the one of `id` who gets up there with the
/// capsule `cfg`, over the game's navmeshes and collision.
fn standing_room(
    world: &CollisionWorld,
    nav: &NavWorld,
    cfg: &PlayerConfig,
    id: GlobalFormId,
    feet: Vec3,
) -> Vec3 {
    let spot = |p: Vec3| {
        let (_, on) = nav.locate(p + Vec3::Z * MESH_REACH)?;
        let over = on.truncate().distance(p.truncate()) < 1.0 && (on.z - p.z).abs() <= MESH_REACH;
        over.then(|| floor_under(Some(nav), world, on).map(|z| p.with_z(z)))?
    };
    // No room for a capsule, or a wall between the body and the spot.
    let blocked = |at: Vec3| {
        let from = feet + Vec3::Z * WAY_OVER;
        let way = at + Vec3::Z * WAY_OVER - from;
        let over = at + Vec3::Z * ROOM_OVER;
        world.standing_blocked(over, cfg.radius, cfg.height, Some(id.0))
            || (way.length() > 1.0 && world.fixed_ray_out(from, way, way.length()).is_some())
    };
    room_near(feet, &spot, &blocked)
}

/// The angles stored for an actor facing `yaw`.
fn angle_of_yaw(yaw: f32) -> [f32; 3] {
    [0.0, 0.0, std::f32::consts::FRAC_PI_2 - yaw]
}

/// The space the runtime has `id` in.
fn space_now(world: &World<'_>, rt: &Runtime, id: GlobalFormId) -> Option<SpaceKey> {
    space_of_cell(world, rt.parent_cell(id)?)
}

/// The cell of `space` holding `at`: the interior itself, or the grid
/// cell of the worldspace.
fn cell_at(world: &World<'_>, space: SpaceKey, at: Vec3) -> Option<GlobalFormId> {
    match space {
        SpaceKey::Interior(c) => Some(c),
        SpaceKey::Exterior(ws) => {
            let (x, y) = grid_of(at.truncate());
            world.exterior_id(ws, x, y)
        }
    }
}

/// Moves `id` in the runtime to `at` in `space` (the cell holding it, else
/// `fallback`); the cell it ends in.
fn put(
    world: &World<'_>,
    rt: &mut Runtime,
    id: GlobalFormId,
    space: SpaceKey,
    at: Vec3,
    yaw: f32,
    fallback: Option<GlobalFormId>,
) -> Option<GlobalFormId> {
    let cell = cell_at(world, space, at).or(fallback);
    match cell {
        Some(c) => rt.set_reference_location(id, at.to_array(), angle_of_yaw(yaw), c),
        None => rt.set_reference_placement(id, at.to_array(), angle_of_yaw(yaw)),
    };
    cell
}

/// Where `known`'s package `package` sends it: by the branch that reads
/// `location` ([`Places::at`]).
fn place_of(
    known: &Known,
    package: &sky_ai::Package,
    location: Option<PackageLocation>,
) -> Option<Place> {
    let directed = known.scene.iter().map(|s| &s.given);
    if let Some(a) = directed
        .chain(&known.aliased)
        .find(|a| a.package.id == package.id)
    {
        return a.places.at(package, location);
    }
    let i = known
        .spec
        .packages
        .iter()
        .position(|q| q.id == package.id)?;
    known.places.get(i)?.at(package, location)
}

/// [`place_of`] the package and branch `a` runs.
fn place_run(known: &Known, a: &sky_ai::AiActor) -> Option<Place> {
    let p = a.package()?;
    place_of(known, p, a.choice().map_or(p.location, |c| c.location))
}

/// The spaces a space is reached through, nearest first (fewest doors),
/// read from load doors only ([`crate::routes::explore`]): those its
/// doors lead to, then those theirs lead to, through worldspaces to
/// other worldspaces. `graph` keeps what was read.
pub fn ways_toward(world: &World<'_>, space: SpaceKey, graph: &mut SpaceGraph) -> Vec<SpaceKey> {
    explore(world, graph, [space], usize::MAX);
    let mut d: Vec<(SpaceKey, u8)> = graph
        .depths(space)
        .iter()
        .filter(|(s, _)| *s != space)
        .collect();
    d.sort_by_key(|(s, n)| (*n, format!("{s:?}")));
    d.into_iter().map(|(s, _)| s).collect()
}

/// How near another (flat) an actor is not put when time passes.
const CLEARANCE: f32 = 48.0;

/// `at`, or a point of the spiral around it clear of `taken`: the feet of
/// the player and of the actors already put.
fn clear_of(at: Vec3, taken: &[Vec3], step: f32) -> Vec3 {
    (0..32)
        .map(|k| spread_point(at, k, step))
        .find(|p| {
            taken.iter().all(|t| {
                (p.z - t.z).abs() > 256.0 || p.truncate().distance(t.truncate()) >= CLEARANCE
            })
        })
        .unwrap_or(at)
}

/// The `k`th point of a spiral around `at` (`k = 0` is `at`).
fn spread_point(at: Vec3, k: usize, step: f32) -> Vec3 {
    if k == 0 {
        return at;
    }
    let k = k as f32;
    let angle = k * 2.399_963;
    at + Vec3::new(angle.cos(), angle.sin(), 0.0) * step * k.sqrt()
}

impl LiveAi {
    /// Reads cells of `world` on a worker thread; an error when the
    /// thread cannot start (run without the AI then).
    pub fn for_world(
        world: Arc<World<'static>>,
        assets: Option<AiAssets>,
        cfg: LiveConfig,
    ) -> std::io::Result<LiveAi> {
        let capsule = cfg.capsule;
        let budget = cfg.explore_budget;
        let combat = crate::combat::CombatConfig::from_world(&world);
        let pairings = assets.as_ref().and_then(|a| a.pairings.clone());
        let pelvis = assets.as_ref().and_then(|a| a.pelvis.clone());
        let projects = assets.as_ref().map(|a| a.projects.clone());
        let actor_world = Arc::clone(&world);
        let actor_assets = assets.clone();
        let actors: ActorReader = Arc::new(move |reference, base| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut a = CellAi::read_actor(&actor_world, reference, base, capsule)?;
                if let Some(assets) = &actor_assets {
                    assets.fill_actor(&mut a);
                }
                Some(a)
            }))
            .ok()
            .flatten()
        });
        // The census is read beside the cells, so none waits for it.
        let census = Arc::new(OnceLock::<Census>::new());
        let (beside, beside_world) = (Arc::clone(&census), Arc::clone(&world));
        // So is the info map, which long walks are planned over.
        let info = Arc::new(OnceLock::new());
        let beside_info = Arc::clone(&info);
        std::thread::Builder::new()
            .name("ai-census".to_owned())
            .spawn(move || {
                beside.get_or_init(|| Census::read(&beside_world));
                beside_info.get_or_init(|| info_map::read(&beside_world));
            })?;
        let graph = Arc::new(std::sync::Mutex::new(SpaceGraph::new()));
        let explore_doors = move |world: &World<'_>, c: &mut CellAi, more: &[SpaceKey]| {
            let mut spaces = people::spaces_of(world, c);
            spaces.extend_from_slice(more);
            if let Ok(mut g) = graph.lock() {
                let budget = budget.max(spaces.len());
                c.doors = explore(world, &mut g, spaces, budget);
            }
        };
        let (people_world, people_assets) = (Arc::clone(&world), assets.clone());
        let people_doors = explore_doors.clone();
        let people: PeopleReader = Arc::new(move |cell, at| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let census = census.get_or_init(|| Census::read(&people_world));
                let mut p = people::read_people(&people_world, census, cell, at, capsule)?;
                if let Some(assets) = &people_assets {
                    for a in &mut p.read.actors {
                        assets.fill_actor(a);
                    }
                }
                people_doors(&people_world, &mut p.read, &at.doors);
                Some(p)
            }))
            .ok()
            .flatten()
        });
        let mut live = LiveAi::with_readers(
            cfg,
            Arc::new(move |cell| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut c = read_cell(&world, cell, capsule, assets.as_ref())?;
                    // The doors around the cell's space and its actors'
                    // places, read once.
                    explore_doors(&world, &mut c, &[]);
                    Some(c)
                }))
                .ok()
                .flatten()
            }),
            actors,
            people,
        )?;
        live.driver.nav.set_info(info);
        live.driver.combat.config = combat;
        if let Some(p) = pairings {
            live.driver.combat.set_pairings(p);
        }
        live.driver.set_pelvis_heights(pelvis);
        live.projects = projects;
        Ok(live)
    }

    /// Reads cells with `reader` on a worker thread. Actors brought in
    /// from elsewhere are not read ([`LiveAi::with_actor_reader`]).
    pub fn new(cfg: LiveConfig, reader: CellReader) -> std::io::Result<LiveAi> {
        LiveAi::with_actor_reader(cfg, reader, Arc::new(|_, _| None))
    }

    /// [`LiveAi::new`], reading the actors brought in from elsewhere with
    /// `actors`.
    pub fn with_actor_reader(
        cfg: LiveConfig,
        reader: CellReader,
        actors: ActorReader,
    ) -> std::io::Result<LiveAi> {
        LiveAi::with_readers(cfg, reader, actors, Arc::new(|_, _| None))
    }

    /// [`LiveAi::with_actor_reader`], reading the people sent into each
    /// shown cell from elsewhere with `people`: [`People`], each actor
    /// with its record's cell.
    pub fn with_readers(
        cfg: LiveConfig,
        reader: CellReader,
        actors: ActorReader,
        people: PeopleReader,
    ) -> std::io::Result<LiveAi> {
        let (requests, rx) = channel::<Ask>();
        let (tx, results) = channel();
        // The people are read beside the cells: the first read waits for
        // the census, and no cell may wait with it.
        let (people_requests, people_rx) = channel::<(GlobalFormId, Whereabouts)>();
        let people_tx = tx.clone();
        std::thread::Builder::new()
            .name("ai-people".to_owned())
            .spawn(move || {
                while let Ok((cell, at)) = people_rx.recv() {
                    let read = people(cell, &at).map(Box::new);
                    let named = !at.named.is_empty() || !at.doors.is_empty();
                    let answer = match named {
                        true => Answer::Named(at.named, read),
                        false => Answer::People(cell, read),
                    };
                    if people_tx.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("ai-cells".to_owned())
            .spawn(move || {
                while let Ok(ask) = rx.recv() {
                    let answer = match ask {
                        Ask::Cell(cell) => Answer::Cell(cell, reader(cell).map(Box::new)),
                        Ask::Actor(id, base) => {
                            Answer::Actor(id, base, actors(id, base).map(Box::new))
                        }
                    };
                    if tx.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        Ok(LiveAi {
            driver: AiDriver::new(cfg.ai),
            cfg,
            requests,
            people_requests,
            results,
            asked: HashMap::new(),
            unreadable: HashSet::new(),
            arrived: Vec::new(),
            scan: false,
            held: Vec::new(),
            active: HashMap::new(),
            cell_spaces: HashMap::new(),
            pending: HashSet::new(),
            cell_actors: HashMap::new(),
            known: HashMap::new(),
            dressed: Default::default(),
            away: BTreeMap::new(),
            visiting: HashSet::new(),
            people: HashMap::new(),
            asked_people: HashMap::new(),
            held_people: Vec::new(),
            sent: Default::default(),
            unseen: HashSet::new(),
            persisting: HashMap::new(),
            player_at: None,
            locations: Arc::default(),
            written: HashMap::new(),
            here: None,
            ways: Ways::default(),
            ways_for: None,
            cursor: None,
            race_speeds: None,
            dirty: false,
            stats: LiveStats::default(),
            clock: 0.0,
            player: Vec3::ZERO,
            view: Vec3::ZERO,
            leave_waits: HashMap::new(),
            directed: Vec::new(),
            arrive_waits: HashMap::new(),
            graph: SpaceGraph::new(),
            toward_for: None,
            depths_at: 0,
            trips: HashMap::new(),
            detours: HashMap::new(),
            rng: sky_ai::Rng::new(0x5eed_1ea5),
            heads_restored: Vec::new(),
            restoring: Vec::new(),
            projects: None,
            spell_art: Default::default(),
            spell_fx: Default::default(),
        })
    }

    /// What each running actor's AI is doing, for a save (see
    /// [`sky_ai::ActorMemory`]).
    pub fn memories(&self) -> Vec<sky_ai::ActorMemory> {
        let mut m = self.driver.ai.memories();
        // A summon has no package to resume: the summon list says it
        // is one ([`LiveAi::summon_states`]).
        m.retain(|a| !self.driver.combat.made_summon(a.reference));
        m
    }

    /// The flights under way, for a save (`FLYR`, [`sky_ai::FlightMemory`]).
    pub fn flight_memories(&self) -> Vec<sky_ai::FlightMemory> {
        self.driver.flight_memories()
    }

    /// A save was loaded with these flights: each is taken up when its
    /// actor is run. Call after [`LiveAi::loaded`].
    pub fn restore_flights(&mut self, flights: Vec<sky_ai::FlightMemory>) {
        self.driver.restore_flights(flights);
    }

    /// The creatures summoned and at their casters' side, with the time
    /// they have left, for a save (`SUMN`). A summon a load has not
    /// brought back yet is listed too, so that a save right after a load
    /// loses none.
    pub fn summon_states(&self) -> Vec<sky_save::SummonState> {
        let mut out: Vec<sky_save::SummonState> = self
            .driver
            .combat
            .summons()
            .iter()
            // (The raised are their effects' to save.)
            .filter(|s| !s.raised)
            .map(|s| sky_save::SummonState {
                creature: s.creature,
                caster: s.caster,
                left: s.left,
            })
            .collect();
        out.extend(self.restoring.iter().map(|(s, _)| *s));
        // (No more are made than fit, [`LiveAi::bring_summons`].)
        out.truncate(sky_save::MAX_SUMMONS);
        out
    }

    /// A save was loaded with these summons: each comes back at its
    /// caster's side (see `LiveAi::restore_summons_step`) once its cell
    /// is shown. Call after [`LiveAi::loaded`].
    pub fn restore_summons(&mut self, summons: Vec<sky_save::SummonState>) {
        self.restoring = summons
            .into_iter()
            .take(sky_save::MAX_SUMMONS)
            .map(|s| (s, 0.0))
            .collect();
    }

    /// The summons a load is bringing back and has not yet.
    pub fn summons_restoring(&self) -> usize {
        self.restoring.len()
    }

    /// Before a load: the summoned creatures leave the game left behind
    /// (the world and its runtime), so that nothing of them reaches the
    /// loaded one, whose references made at play may have the same ids;
    /// the save's own come back through [`LiveAi::restore_summons`].
    pub fn drop_summons(&mut self, host: Option<&mut ScriptHost>) {
        let mut gone = self.driver.combat.drop_summons();
        gone.extend(self.restoring.drain(..).map(|(s, _)| s.creature));
        let Some(h) = host else {
            return;
        };
        for id in gone {
            self.driver.remove_actor(id);
            h.leave(id);
            if let Some(rt) = h.runtime_mut() {
                rt.delete_reference(id);
            }
        }
    }

    /// `seconds` of play pass at once for the summoned: those whose time is
    /// up leave the game here, not on the next frame, which under the menu
    /// comes after the other hours. Until then the player's own would be
    /// nobody's summon, so an enemy, and a save would keep its reference.
    pub fn pass_summons(&mut self, h: &mut ScriptHost, seconds: f32) {
        if let Some(rt) = h.runtime() {
            self.driver.combat.age_summons(rt, seconds);
        }
        self.take_dismissed(h);
        for (s, _) in &mut self.restoring {
            // (A save with less than none left is refused.)
            s.left = (s.left - seconds).max(0.0);
        }
    }

    /// Takes the summoned creatures that went out of the world.
    fn take_dismissed(&mut self, h: &mut ScriptHost) {
        for id in self.driver.combat.take_dismissed() {
            self.driver.remove_actor(id);
            h.leave(id);
            if let Some(rt) = h.runtime_mut() {
                rt.delete_reference(id);
            }
        }
    }

    /// Whether any living actor is fighting the player, however far.
    pub fn in_combat(&self, rt: &Runtime) -> bool {
        let me = rt.player();
        self.driver.ai.actors().iter().any(|a| {
            !rt.is_dead(a.reference)
                && !rt.is_disabled(a.reference)
                && rt.combat_target(a.reference) == Some(me)
        })
    }

    /// Whether an enemy of the player is within `radius` of `feet`: an
    /// actor that runs and fights it or would attack it on sight. A summon
    /// is judged by its summoner: the player's own is none unless it fights
    /// the player (UESP "Skyrim:Thrall": one may sleep and wait with a
    /// thrall).
    pub fn threatened(&self, rt: &Runtime, feet: Vec3, radius: f32) -> bool {
        let me = rt.player();
        self.driver.ai.actors().iter().any(|a| {
            a.feet().distance_squared(feet) <= radius * radius
                && !rt.is_dead(a.reference)
                && !rt.is_disabled(a.reference)
                && (rt.combat_target(a.reference) == Some(me)
                    || match self.driver.combat.summoner(a.reference) {
                        Some(s) if s == me => false,
                        Some(s) => rt.combat_target(s) == Some(me) || rt.attacks_player_on_sight(s),
                        None => rt.attacks_player_on_sight(a.reference),
                    })
        })
    }

    /// Game time passed at once: every actor known is put where its
    /// package has it at `time`, without walking there (the player does
    /// not see it go or come). Walks under way are over. Returns how many
    /// moved.
    pub fn skip_time(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        self.trips.clear();
        self.leave_waits.clear();
        self.arrive_waits.clear();
        for id in std::mem::take(&mut self.detours).into_keys() {
            self.driver.ai.detour(id, None);
        }
        let mut ids: Vec<GlobalFormId> = self.known.keys().copied().collect();
        ids.sort_unstable();
        // Who rides what: a ridden horse goes where its rider goes, not
        // after its own package.
        let mounts: HashMap<GlobalFormId, GlobalFormId> = (self.driver.ai.actors().iter())
            .filter_map(|a| Some((a.reference, a.mount()?)))
            .collect();
        let ridden: HashSet<GlobalFormId> = mounts.values().copied().collect();
        let mut moved = 0;
        // Where the player and those moved stand in the space shown.
        let mut taken = vec![self.player];
        for id in ids {
            let Some(rt) = h.runtime() else {
                break;
            };
            // Those a scene directs stay with it, and those in a fight
            // where it is.
            if still(rt, id)
                || ridden.contains(&id)
                || rt.combat_target(id).is_some()
                || self.driver.ai.scene_package(id).is_some()
            {
                continue;
            }
            let Some((package, Some(place))) = self
                .known
                .get(&id)
                .and_then(|k| Self::chosen(k, id, Some(rt), time))
            else {
                continue;
            };
            let running = self.driver.ai.actor(id).map(|a| (a.feet(), a.yaw()));
            let (space, at, yaw) = match (running, self.away.get(&id)) {
                (Some((at, yaw)), _) => (self.here, at, yaw),
                (None, Some(w)) => (Some(w.space), w.at, w.yaw),
                // Not running and not away (held, or about to start).
                (None, None) => continue,
            };
            // Its package is chosen anew from here on.
            self.driver.ai.evaluate_package(id);
            if let Some(w) = self.away.get_mut(&id) {
                w.package = Some(package);
                w.target = place.at;
            }
            let there = space == Some(place.space)
                && at.distance(place.at) <= place.radius + self.cfg.load_snap;
            if there {
                continue;
            }
            // One the runtime was not told of stays so while out of the
            // cells shown.
            if self.unseen.contains(&id)
                && !self.place_shown(world, &place)
                && let Some(w) = self.away.get(&id).copied()
            {
                let w = self.put_unseen(world, id, w, place, package);
                self.away.insert(id, w);
                continue;
            }
            moved += 1;
            let stays_in_view = running.is_some()
                && space == Some(place.space)
                && cell_at(world, place.space, place.at)
                    .is_some_and(|c| self.active.contains_key(&c));
            if stays_in_view || (running.is_some() && space == Some(place.space) && self.interior())
            {
                let to = if Some(place.space) == self.here {
                    let to = clear_of(place.at, &taken, self.cfg.spread);
                    taken.push(to);
                    to
                } else {
                    place.at
                };
                if let Some(rt) = h.runtime_mut() {
                    put(world, rt, id, place.space, to, yaw, place.cell);
                }
                self.driver.ai.teleport(id, to);
                self.written.remove(&id);
                if let Some(w) = self.away.get_mut(&id) {
                    w.at = to;
                }
                continue;
            }
            // One from another space is not put inside anyone either.
            let spot = (Some(place.space) == self.here).then(|| {
                let at = clear_of(place.at, &taken, self.cfg.spread);
                taken.push(at);
                at
            });
            self.move_hidden(world, h, id, place, Some(package), yaw);
            if let Some(at) = spot {
                self.nudge(world, h, id, place, at, yaw);
            }
            // Its horse comes, within the space they share (it takes no
            // load door).
            if let Some(&horse) = mounts.get(&id)
                && space == Some(place.space)
            {
                let own = (self.known.get(&horse))
                    .and_then(|k| Self::chosen(k, horse, h.runtime(), time))
                    .map(|c| c.0);
                self.move_hidden(world, h, horse, place, own, yaw);
                if let Some(at) = spot {
                    self.nudge(world, h, horse, place, at, yaw);
                }
            }
        }
        self.dirty = true;
        moved
    }

    fn interior(&self) -> bool {
        matches!(self.here, Some(SpaceKey::Interior(_)))
    }

    /// A save was loaded: everything the AI knew of the game left behind
    /// goes (cells, actors, who is away, trips and waits), so the cells
    /// shown are read again over the new runtime, and each actor takes
    /// what it was doing in the save (`memories`) as it is added.
    pub fn loaded(&mut self, memories: Vec<sky_ai::ActorMemory>) {
        self.driver.reset(memories);
        self.drop_reads(|_| true);
        self.asked.clear();
        self.unreadable.clear();
        self.arrived.clear();
        self.scan = false;
        self.active.clear();
        self.cell_spaces.clear();
        self.pending.clear();
        self.cell_actors.clear();
        self.known.clear();
        self.away.clear();
        self.visiting.clear();
        self.written.clear();
        self.people.clear();
        self.asked_people.clear();
        self.sent = sent::Sent::after_a_load();
        self.unseen.clear();
        self.persisting.clear();
        self.player_at = None;
        self.locations = Arc::default();
        self.ways_for = None;
        self.toward_for = None;
        self.cursor = None;
        self.dirty = true;
        self.directed.clear();
        self.leave_waits.clear();
        self.arrive_waits.clear();
        self.trips.clear();
        self.detours.clear();
        // Corpses of the game left behind waiting to be drawn beheaded:
        // the save's own are told again ([`CollisionWorld::take_restored_heads`]).
        self.heads_restored.clear();
        // The summons the game left behind was bringing back are gone
        // ([`LiveAi::drop_summons`]); the save's come after.
        self.restoring.clear();
    }

    /// Has `host` hold back the actors of the cells that load until the
    /// AI placed them (call before cells load; [`LiveAi::update`] does it
    /// too).
    pub fn attach(&self, host: &mut ScriptHost) {
        host.set_hold_actors(true);
    }

    pub fn stats(&self) -> LiveStats {
        self.stats
    }

    /// Where an actor out of its record's space is.
    /// Spaces whose load doors the AI knows.
    pub fn doors_known(&self) -> usize {
        self.graph.len()
    }

    pub fn away(&self, actor: GlobalFormId) -> Option<Away> {
        self.away.get(&actor).copied().filter(|w| w.out)
    }

    /// Where an actor not running is kept: away, or at home in a cell
    /// not shown (its package is still chosen offscreen).
    pub fn offstage(&self, actor: GlobalFormId) -> Option<Away> {
        self.away.get(&actor).copied()
    }

    /// Whether an actor is shown in a cell it visits.
    pub fn is_visiting(&self, actor: GlobalFormId) -> bool {
        self.visiting.contains(&actor)
    }

    /// Cells, their people and lone actors asked for and not applied yet.
    pub fn pending(&self) -> usize {
        let cells = self.pending.len() + self.held.len();
        let asked: u32 = self.asked_people.values().sum();
        let people = asked as usize + self.held_people.len();
        cells + people + self.asked.len() + self.arrived.len() + self.sent.pending()
    }

    /// Actors whose records are kept.
    pub fn known(&self) -> usize {
        self.known.len()
    }

    /// What `actor` fights with.
    pub fn gear_of(&self, actor: GlobalFormId) -> Option<&crate::combat::Gear> {
        self.driver.combat.gear(actor)
    }

    /// What `actor` wears and holds (pickpocketing keeps them on it).
    pub fn worn(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        self.driver.combat.worn(actor)
    }

    /// The running actors that have detected the player, sorted.
    pub fn witnesses(&self, rt: &Runtime) -> Vec<GlobalFormId> {
        self.driver.combat.witnesses(rt)
    }

    /// The spell the player charges or keeps up in `hand`.
    pub fn player_casting(&self, hand: usize) -> Option<GlobalFormId> {
        self.driver.combat.player_casting(hand)
    }

    /// Where a killmove holds the player as its victim: feet and yaw.
    pub fn player_held(&self) -> Option<(Vec3, f32)> {
        self.driver.combat.player_held()
    }

    /// `actor` attacks `target`, as `StartCombat` would.
    pub fn provoke(&mut self, actor: GlobalFormId, target: GlobalFormId) {
        self.driver.combat.start(actor, target);
    }

    /// The player left for another space: those run here that fight it
    /// let it go now, not at their next tick, which comes after the
    /// arrival's autosave (a load of that one never runs them again, and
    /// its combat music would play on). Teammates come along.
    pub fn leave_the_fight_behind(&self, rt: &mut Runtime) {
        let me = rt.player();
        for a in self.driver.ai.actors() {
            let id = a.reference;
            if rt.combat_target(id) == Some(me) && !rt.is_player_teammate(id) {
                rt.set_combat_target(id, None);
            }
        }
    }

    /// A save loaded: the fights, arrows and the player's stance of the
    /// game left behind go.
    pub fn forget_fights(&mut self) {
        self.driver.forget_fights();
    }

    /// The player's gear follows what it has equipped (see
    /// [`crate::combat::Combat::sync_player`]).
    pub fn sync_player_gear(
        &mut self,
        db: &impl sky_world::actors::ActorRecords,
        rt: &mut Runtime,
    ) {
        self.driver.combat.sync_player(db, rt);
    }

    /// Puts `spell` in the player's `hand` (see
    /// [`crate::combat::Combat::player_equip_spell`]).
    pub fn equip_player_spell(
        &mut self,
        rt: &mut Runtime,
        hand: usize,
        spell: GlobalFormId,
    ) -> bool {
        self.driver.combat.player_equip_spell(rt, hand, spell)
    }

    /// One frame (see the module docs). Never waits on a read.
    pub fn update(&mut self, f: LiveFrame<'_, '_>) -> LiveStats {
        let t0 = Instant::now();
        let LiveFrame {
            world,
            mut host,
            scene,
            collision,
            here,
            cells,
            player,
            view,
            dt,
            time,
            ground_ready,
        } = f;
        let mut collision = collision;
        let mut stats = LiveStats::default();
        self.clock += dt;
        self.player = player;
        self.view = view.with_z(0.0).normalize_or_zero();
        if self.here != here {
            self.here = here;
            self.dirty = true;
        }
        self.follow_location(world, player, cells);
        if self.sync_cells(cells) {
            self.dirty = true;
        }
        self.poll_reads();
        if let Some(h) = host.as_deref_mut() {
            h.set_hold_actors(true);
        }
        let starting = host.as_deref().is_some_and(|h| !h.is_running());
        if !starting {
            noted("ai aliases, scenes", 0, || {
                self.follow_aliases(world, host.as_deref_mut());
                self.follow_scenes(world, host.as_deref_mut());
            });
            self.ask_sent();
            noted("ai ways", 0, || {
                self.refresh_ways(world, host.as_deref(), here)
            });
            for (cell, read) in std::mem::take(&mut self.held) {
                noted("ai cell", 1, || {
                    self.add_cell(world, cell, read, host.as_deref_mut(), &time, &mut stats);
                });
            }
            // After its cell, whose floor and furniture they stand on: one
            // read first waits.
            let (early, people): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_people)
                .into_iter()
                .partition(|p| self.pending.contains(&p.0));
            self.held_people = early;
            for (cell, read) in people {
                noted("ai people", 1, || {
                    self.add_people(world, cell, read, host.as_deref_mut(), &time);
                });
            }
            self.add_sent(world, host.as_deref_mut(), &time);
            for actor in std::mem::take(&mut self.arrived) {
                self.add_arrival(world, actor, host.as_deref_mut(), &time);
            }
            self.release_placed(host.as_deref_mut());
            if std::mem::take(&mut self.scan)
                && let Some(rt) = host.as_deref().and_then(ScriptHost::runtime)
            {
                for (id, base) in rt.moved_actors() {
                    self.ask_for(world, rt, id, base);
                }
            }
            self.follow_scripts(world, host.as_deref_mut(), &time);
            self.bring_followers(
                world,
                host.as_deref_mut(),
                collision.as_deref(),
                player,
                &time,
                ground_ready,
            );
            self.bring_summoned(
                world,
                host.as_deref_mut(),
                collision.as_deref(),
                player,
                &time,
                ground_ready,
            );
            if std::mem::take(&mut self.dirty) {
                noted("ai visits", 0, || {
                    stats.visits = self.start_visits(world, host.as_deref_mut());
                    self.recheck(host.as_deref());
                });
            }
            noted("ai dress", 0, || {
                self.dress_actors(world, host.as_deref_mut())
            });
            self.driver.nav.reading = !self.pending.is_empty() || !self.held.is_empty();
            let runtime = host.as_deref_mut().and_then(ScriptHost::runtime_mut);
            let (_, tick) = noted("ai tick", 0, || {
                self.driver.tick(AiFrame {
                    world,
                    runtime,
                    collision: collision.as_deref_mut(),
                    player,
                    dt,
                    time,
                    ground_ready,
                    ways: Some(&self.ways),
                })
            });
            stats.tick = tick;
            if let Some(w) = collision.as_deref_mut() {
                let rt = host.as_deref().and_then(ScriptHost::runtime);
                let sensing = Instant::now();
                sense_actors(&self.driver.ai, w, |id| {
                    rt.is_some_and(|rt| rt.is_disabled(id))
                });
                stats.sensing = sensing.elapsed();
            }
            self.ragdolls(host.as_deref_mut(), collision.as_deref_mut(), dt);
            self.bring_summons(world, host.as_deref_mut(), here, dt);
            self.write_back(world, host.as_deref_mut());
            self.keep_cells(host.as_deref_mut());
            stats.moved += self.leave_for_elsewhere(world, host.as_deref_mut(), player);
            noted("ai elsewhere", 0, || {
                stats.moved += self.offscreen(world, host.as_deref_mut(), &time, player);
                self.travel(world, host.as_deref_mut(), &time, dt);
            });
            self.bound_away(host.as_deref_mut());
        }
        for (key, m, pose) in self.driver.motions() {
            scene.set_actor_motion(key, m, pose);
        }
        scene.set_held_objects(&self.driver.held_objects(world));
        for (key, hand) in self.driver.take_weapon_changes() {
            scene.set_actor_weapon_drawn(key, hand);
        }
        for id in self.driver.combat.take_arrows_gone() {
            if !self.spell_fx.missile_gone(id, scene) {
                scene.remove_moving(id);
            }
        }
        for id in self.driver.combat.take_decapitated() {
            self.behead(id, host.as_deref_mut(), scene, collision.as_deref_mut());
        }
        self.restore_heads(host.as_deref_mut(), scene, collision);
        // Arrows in flight move; one that stuck was placed when it did.
        for a in self.driver.combat.arrows() {
            if a.spell.is_none() && a.stuck.is_none_or(|t| t <= 0.0) && !a.model.is_empty() {
                scene.set_moving(a.id, &a.model, arrow_transform(a));
            }
        }
        {
            let ai = &self.driver.ai;
            let place = |id: GlobalFormId| {
                ai.actor(id)
                    .map(|a| (a.feet(), a.yaw(), a.capsule().height))
            };
            let shown = host.as_deref();
            let thing = |id| shown.and_then(|h| h.shown_thing(id));
            let frame = crate::spell_fx::FxFrame {
                world,
                rt: host.as_deref().and_then(ScriptHost::runtime),
                combat: &mut self.driver.combat,
                art: &mut self.spell_art,
                place: &place,
                thing: &thing,
                clock: self.clock,
            };
            self.spell_fx.update(frame, scene);
        }
        let rt = host.as_deref().and_then(ScriptHost::runtime);
        scene.set_actor_alphas(&rt.map_or_else(Vec::new, actor_alphas));
        // What scripts blew up (`PlaceAtMe` of an explosion), drawn after
        // the update: a load has cleared the old game's by then.
        for b in host
            .as_deref_mut()
            .map_or_else(Vec::new, ScriptHost::take_blasts)
        {
            let at = (b.base, Vec3::from(b.position));
            // It hurts whom it reaches in the next frame's combat.
            let hazard = host.as_deref_mut().and_then(ScriptHost::runtime_mut);
            if hazard.and_then(|rt| rt.hazard(at.0)).is_some() {
                let combat = &mut self.driver.combat;
                combat.place_hazard(at.0, at.1, b.cause, b.placed);
                continue;
            }
            self.driver.combat.set_off(at.0, at.1, b.cause);
            self.spell_fx
                .blast(world, &mut self.spell_art, at, self.clock, scene);
        }
        stats.away = self.away.values().filter(|w| w.out).count();
        stats.held = host.as_deref().map_or(0, ScriptHost::held_count);
        stats.time = t0.elapsed();
        self.stats = stats;
        stats
    }

    /// Cuts the head off `id` (a killmove's victim): its body is drawn
    /// with the neck's blood cap from now on, and the head, cut where the
    /// scene last posed it, falls as a body of its own, thrown away from
    /// the killer.
    fn behead(
        &mut self,
        id: GlobalFormId,
        host: Option<&mut ScriptHost>,
        scene: &mut dyn SceneSink,
        collision: Option<&mut CollisionWorld>,
    ) {
        if !host.is_some_and(|h| h.behead(id)) {
            return;
        }
        let key = crate::adapt::actor_key(id);
        let Some(at) = scene.sever_head(&key, HEAD_NODE) else {
            return;
        };
        let Some(world) = collision else {
            return;
        };
        let from = self
            .driver
            .combat
            .killmoves()
            .iter()
            .find(|k| k.victim == id)
            .and_then(|k| self.driver.ai.actor(k.attacker).map(|a| a.feet()))
            .unwrap_or(self.player);
        let away = (at.w_axis.truncate() - from)
            .with_z(0.0)
            .normalize_or_zero();
        world.add_head(id.0, at, away * HEAD_THROW.0 + Vec3::Z * HEAD_THROW.1);
    }

    /// Draws beheaded the corpses whose head a save made again (see
    /// [`CollisionWorld::take_restored_heads`]): the host draws each
    /// without its head and the scene cuts it off, once each is drawn;
    /// the body there already moves it ([`crate::physics::Rig`]).
    fn restore_heads(
        &mut self,
        mut host: Option<&mut ScriptHost>,
        scene: &mut dyn SceneSink,
        collision: Option<&mut CollisionWorld>,
    ) {
        if let Some(world) = collision {
            for key in world.take_restored_heads() {
                if self.heads_restored.len() < MAX_HEADS_RESTORED {
                    self.heads_restored
                        .push((GlobalFormId(key), HEAD_RESTORE_FRAMES));
                }
            }
        }
        if self.heads_restored.is_empty() {
            return;
        }
        self.heads_restored.retain_mut(|(id, left)| {
            *left = left.saturating_sub(1);
            let Some(h) = host.as_deref_mut() else {
                return false;
            };
            if !h.is_beheaded(*id) && !h.behead(*id) {
                return *left > 0;
            }
            let key = crate::adapt::actor_key(*id);
            scene.sever_head(&key, HEAD_NODE).is_none() && *left > 0
        });
    }

    /// The living thrown to the ground: those the combat threw down this
    /// frame leave the AI and fall as ragdolls (pushed as they were), and
    /// those that have lain long enough get up ([`LiveAi::get_up`]).
    fn ragdolls(
        &mut self,
        host: Option<&mut ScriptHost>,
        mut collision: Option<&mut CollisionWorld>,
        dt: f32,
    ) {
        let downs = self.driver.combat.take_knockdowns();
        let Some(rt) = host.and_then(ScriptHost::runtime_mut) else {
            return;
        };
        // Those that landed: the walking ones, then the thrown.
        for &(id, height) in self.driver.ai.falls() {
            rt.fall(id, height, 1.0);
        }
        for (key, height) in collision
            .as_deref_mut()
            .map(CollisionWorld::take_ragdoll_falls)
            .unwrap_or_default()
        {
            let id = GlobalFormId(key);
            let flies = self.known.get(&id);
            if flies.is_none_or(|k| k.spec.modes.flight.is_none()) {
                rt.fall(id, height, 1.0);
            }
        }
        for k in downs {
            // Down already: one more shove of its ragdoll.
            if !rt.is_ragdolled(k.actor) {
                if !rt.ragdoll_actor(k.actor, k.foe) {
                    continue;
                }
                self.driver.remove_actor(k.actor);
                self.written.remove(&k.actor);
            }
            if let Some(w) = collision.as_deref_mut() {
                w.push_ragdoll(k.actor.0, k.velocity);
            }
        }
        // A flier that died or was thrown down in the air crashes: its
        // ragdoll falls with the speed it flew at.
        for (id, v) in self.driver.take_crashes() {
            if (rt.is_dead(id) || rt.is_ragdolled(id))
                && let Some(w) = collision.as_deref_mut()
            {
                w.push_ragdoll(id.0, v);
            }
        }
        for (id, age) in rt.tick_ragdolls(dt) {
            let ragdoll = collision
                .as_deref()
                .and_then(|w| w.ragdoll(id.0).map(|_| w.ragdoll_asleep(id.0)));
            if !gets_up(age, ragdoll) {
                continue;
            }
            let lying = collision.as_deref().and_then(|w| {
                let nav = &self.driver.nav;
                let feet = ragdoll_feet(w, Some(nav), id)?;
                let cfg = self.known.get(&id).map(|k| k.spec.capsule);
                Some(cfg.map_or(feet, |c| standing_room(w, nav, &c, id, feet)))
            });
            self.get_up(rt, id, lying);
        }
    }

    /// `id` gets up where it lies (`lying`: where its ragdoll's feet
    /// are): the runtime has it standing there, the AI runs it again with
    /// its graph playing the get-up, and it fights the foe it fell
    /// fighting.
    fn get_up(&mut self, rt: &mut Runtime, id: GlobalFormId, lying: Option<Vec3>) {
        let angle = rt.placement(id).map(|p| p.angle);
        if let (Some(feet), Some(angle)) = (lying, angle) {
            rt.set_reference_placement(id, feet.to_array(), angle);
        }
        let Some(foe) = rt.end_ragdoll(id) else {
            return;
        };
        if self.driver.ai.actor(id).is_some() || self.away.contains_key(&id) {
            return;
        }
        let Some(k) = self.known.get(&id) else {
            return;
        };
        let mut spec = k.spec.clone();
        if let Some(p) = rt.placement(id) {
            spec.feet = Vec3::from(p.position);
            spec.yaw = yaw_of(p.angle);
        }
        let (scale, project, gear) = (k.scale, k.project.clone(), k.gear.clone());
        self.driver.add_actor(spec, scale, project, gear);
        self.driver.get_up(id);
        if let Some(foe) = foe.filter(|&f| !rt.is_dead(f) && !rt.is_disabled(f)) {
            rt.set_combat_target(id, Some(foe));
        }
    }

    /// Releases actors the host holds in cells whose read was applied
    /// already (the cell unloaded and loaded again within a frame), and
    /// in cells the AI is not given (after [`UNASKED_HOLD`]).
    fn release_placed(&mut self, host: Option<&mut ScriptHost>) {
        let Some(h) = host else {
            return;
        };
        if h.held_count() == 0 {
            return;
        }
        for (key, age) in h.held_cells() {
            let cell = self
                .active
                .iter()
                .find(|(_, k)| **k == key)
                .map(|(c, _)| *c);
            let release = match cell {
                Some(c) => !self.pending.contains(&c) && !self.held.iter().any(|r| r.0 == c),
                None => age >= UNASKED_HOLD,
            };
            if release {
                h.release_cell(key);
            }
        }
    }

    /// Rebuilds the ways out when the shown doors or the space changed.
    fn refresh_ways(
        &mut self,
        world: &World<'_>,
        host: Option<&ScriptHost>,
        here: Option<SpaceKey>,
    ) {
        let version = host.map_or(0, ScriptHost::doors_version);
        if self.ways_for != Some((version, here)) {
            self.ways_for = Some((version, here));
            let toward = std::mem::take(&mut self.ways.toward);
            self.ways = match host {
                Some(h) => ways_of(world, h, here),
                None => Ways::default(),
            };
            self.ways.here = here;
            self.ways.toward = toward;
        }
        // How far each place's space is from every other, by doors: when
        // the doors known, the space or the actors known changed.
        let key = (self.graph.version(), here, self.known.len());
        if self.toward_for != Some(key) {
            self.toward_for = Some(key);
            let given: Vec<SpaceKey> = (self.known.values())
                .flat_map(|k| {
                    let directed = k.scene.iter().map(|s| &s.given);
                    directed.chain(&k.aliased).flat_map(|a| a.places.all())
                })
                .map(|p| p.space)
                .collect();
            self.ask_doors(given.into_iter());
            let places: HashSet<SpaceKey> = self
                .known
                .values()
                .flat_map(|k| {
                    let directed = k.scene.iter().map(|s| &s.given);
                    let aliased = directed.chain(&k.aliased).flat_map(|a| a.places.all());
                    let own = k.places.iter().flat_map(Places::all);
                    own.chain(aliased).map(|p| p.space)
                })
                .collect();
            // Worked out once for each place while the doors known do not
            // change: hundreds of actors name many.
            let mut toward = std::mem::take(&mut self.ways.toward);
            if std::mem::replace(&mut self.depths_at, key.0) != key.0 {
                toward.clear();
            }
            self.ways.toward = places
                .into_iter()
                .filter(|s| Some(*s) != here)
                .map(|s| {
                    let depths = toward.remove(&s);
                    (s, depths.unwrap_or_else(|| self.graph.depths(s)))
                })
                .collect();
        }
    }

    /// Gives `actor` the packages of the quest aliases it fills now, read
    /// from their records and bound to what the quest's aliases hold.
    fn sync_alias(&mut self, world: &World<'_>, rt: &Runtime, actor: GlobalFormId) {
        let Some(k) = self.known.get_mut(&actor) else {
            return;
        };
        let given = rt.alias_packages(actor);
        if given.is_empty() && k.aliased.is_empty() {
            return;
        }
        let mut refs = RefCache::default();
        k.aliased = given
            .iter()
            .filter_map(|g| {
                let mut package = load_package(world, g.package)?;
                package.bind_aliases(&|a| rt.alias_ref(g.quest, u32::try_from(a).ok()?));
                let places = Places::of(world, &mut refs, &k.spec, &package);
                Some(Aliased {
                    quest: g.quest,
                    package,
                    places,
                })
            })
            .collect();
        let list = k.aliased.iter().map(|a| (a.quest, a.package.clone()));
        self.driver.set_alias_packages(actor, list.collect());
        // A place in another space: how far it is is found anew.
        self.toward_for = None;
    }

    /// Drops what was read about an actor.
    fn forget_known(&mut self, actor: GlobalFormId) {
        self.known.remove(&actor);
        self.persisting.remove(&actor);
        self.driver.set_alias_packages(actor, Vec::new());
    }

    /// Follows the shown cells: reads the new ones, drops the gone ones.
    /// Whether the set changed.
    fn sync_cells(&mut self, cells: &[(GlobalFormId, CellKey)]) -> bool {
        let mut changed = false;
        let gone: Vec<GlobalFormId> = self
            .active
            .keys()
            .filter(|c| !cells.iter().any(|(n, _)| n == *c))
            .copied()
            .collect();
        for cell in gone {
            self.drop_cell(cell);
            changed = true;
        }
        for &(cell, key) in cells {
            if let Some(here) = self.here {
                self.cell_spaces.entry(cell).or_insert(here);
            }
            if self.active.insert(cell, key).is_none() && self.pending.insert(cell) {
                changed = true;
                // The worker lives as long as the receiver; a send can
                // only fail once it died, and then nothing loads.
                let _ = self.requests.send(Ask::Cell(cell));
                self.ask_people(cell, None);
            }
        }
        changed
    }

    fn drop_cell(&mut self, cell: GlobalFormId) {
        self.active.remove(&cell);
        // The space it was in: a follower running here may be at home
        // elsewhere.
        let shown_in = self.cell_spaces.remove(&cell);
        self.pending.remove(&cell);
        self.drop_reads(|c| c == cell);
        // Visitors keep where they got to (the runtime has it); actors at
        // home stay offstage, their package chosen offscreen.
        for a in self.driver.ai.actors() {
            if a.cell != Some(cell) {
                continue;
            }
            self.written.remove(&a.reference);
            self.visiting.remove(&a.reference);
            if let Some(w) = self.away.get_mut(&a.reference) {
                w.at = a.feet();
                w.yaw = a.yaw();
                // On its way through here: still to be followed, as below.
                let known = self.known.get(&a.reference);
                if known
                    .and_then(|k| place_run(k, a))
                    .is_some_and(|pl| pl.space != w.space)
                {
                    w.package = None;
                }
                continue;
            }
            let Some(k) = self.known.get(&a.reference) else {
                continue;
            };
            let Some(space) = shown_in.or(k.home) else {
                continue;
            };
            // A package whose place is elsewhere (one it waited to reach
            // a door for) is still to be followed: not "done".
            let package = place_run(k, a)
                .is_none_or(|pl| pl.space == space)
                .then(|| a.package().map(|p| p.id))
                .flatten();
            self.away.insert(
                a.reference,
                Away {
                    out: false,
                    space,
                    at: a.feet(),
                    yaw: a.yaw(),
                    cell: Some(cell),
                    target: a.feet(),
                    package,
                },
            );
        }
        // Visitors that did not run (disabled, down) are here no more either.
        let away = &self.away;
        self.visiting
            .retain(|id| away.get(id).is_none_or(|w| w.cell != Some(cell)));
        self.driver.remove_cell(cell);
        self.drop_people(cell);
        // The records of its actors go, unless away.
        for id in self.cell_actors.remove(&cell).unwrap_or_default() {
            // (One that walked on into another cell still runs.)
            if !self.away.contains_key(&id) && self.driver.ai.actor(id).is_none() {
                self.forget_known(id);
                if self.sent.followed.contains(&id) {
                    self.follow_sent(id);
                }
            }
        }
    }

    /// Drops the reads not applied yet of the cells that are `gone`, and
    /// of their people. The doors they brought stay known: the workers
    /// will not read those spaces again.
    fn drop_reads(&mut self, gone: impl Fn(GlobalFormId) -> bool) {
        let (cells, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|c| gone(c.0));
        self.held = held;
        let (people, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_people)
            .into_iter()
            .partition(|p| gone(p.0));
        self.held_people = held;
        let cells = cells.into_iter().filter_map(|c| c.1);
        for read in cells.chain(people.into_iter().map(|p| p.1.read)) {
            self.keep_doors(read.doors);
        }
    }

    fn poll_reads(&mut self) {
        while let Ok(answer) = self.results.try_recv() {
            let (cell, read) = match answer {
                Answer::Cell(cell, read) => (cell, read.map(|c| *c)),
                Answer::People(cell, read) => {
                    // (One asked before a load and answered after is the
                    // same record data.)
                    if let Some(n) = self.asked_people.get_mut(&cell) {
                        *n -= 1;
                        if *n == 0 {
                            self.asked_people.remove(&cell);
                        }
                    }
                    if let Some(p) = read {
                        if self.active.contains_key(&cell) {
                            self.held_people.push((cell, *p));
                        } else {
                            self.keep_doors(p.read.doors);
                        }
                    }
                    continue;
                }
                Answer::Named(named, read) => {
                    self.sent_read(&named, read.map(|p| *p));
                    continue;
                }
                Answer::Actor(id, base, read) => {
                    if self.asked.get(&id) == Some(&base) {
                        self.asked.remove(&id);
                        if read.is_none() {
                            self.unreadable.insert(id);
                        }
                        self.arrived.extend(read.map(|a| *a));
                    }
                    continue;
                }
            };
            if !self.pending.remove(&cell) || !self.active.contains_key(&cell) {
                // The cell went: its doors are still worth knowing (the
                // worker will not read those spaces again).
                if let Some(c) = read {
                    self.keep_doors(c.doors);
                }
                continue;
            }
            self.held.push((cell, read));
        }
    }

    /// Asks for the actor `id` of base `base` when the runtime has it in
    /// the space shown and the AI knows nothing of it: a script brought
    /// it, or made it. A summon is the combat's to show.
    fn ask_for(&mut self, world: &World<'_>, rt: &Runtime, id: GlobalFormId, base: GlobalFormId) {
        if self.known.contains_key(&id)
            || self.driver.ai.actor(id).is_some()
            || self.driver.combat.made_summon(id)
            || self.restoring.iter().any(|(s, _)| s.creature.0 == id.0)
            || space_now(world, rt, id).is_none_or(|s| Some(s) != self.here)
        {
            return;
        }
        self.ask(id, base);
    }

    /// Has the worker read the actor `id`, once.
    fn ask(&mut self, id: GlobalFormId, base: GlobalFormId) {
        if self.asked.contains_key(&id) {
            return;
        }
        self.asked.insert(id, base);
        let _ = self.requests.send(Ask::Actor(id, base));
    }

    /// A lone actor arrived: it is away from where its record has it, and
    /// visits the cell it stands in.
    fn add_arrival(
        &mut self,
        world: &World<'_>,
        a: CellActor,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        let Some(h) = host else {
            return;
        };
        let id = a.spec.reference;
        if self.known.contains_key(&id) {
            return;
        }
        self.learn(&a);
        let Some(rt) = h.runtime() else {
            return;
        };
        self.sync_alias(world, rt, id);
        self.sync_scene(world, rt, id);
        let Some(space) = space_now(world, rt, id) else {
            return;
        };
        let w = self.found_away(rt, id, space, time);
        self.away.insert(id, w);
        h.set_away(id, w.out);
        self.dirty = true;
    }

    /// Keeps what was read about an actor.
    fn learn(&mut self, a: &CellActor) {
        self.known.insert(
            a.spec.reference,
            Known {
                spec: a.spec.clone(),
                scale: a.scale,
                recipe: a.recipe.clone(),
                project: a.project.clone(),
                places: a.places.clone(),
                aliased: Vec::new(),
                scene: None,
                home: a.home,
                gear: a.gear.clone(),
            },
        );
    }

    /// Adds the load doors a cell read brought.
    fn keep_doors(&mut self, doors: Vec<(SpaceKey, Vec<crate::routes::Door>)>) {
        for (space, d) in doors {
            self.graph.add(space, d);
        }
    }

    /// The package `actor` would run now and its place.
    fn chosen(
        known: &Known,
        actor: GlobalFormId,
        runtime: Option<&Runtime>,
        time: &GameTime,
    ) -> Option<(GlobalFormId, Option<Place>)> {
        Self::chosen_package(known, actor, runtime, time).map(|(p, place, _)| (p.id, place))
    }

    /// [`LiveAi::chosen`] with the package itself and the quest whose alias
    /// gave it.
    fn chosen_package<'k>(
        known: &'k Known,
        actor: GlobalFormId,
        runtime: Option<&Runtime>,
        time: &GameTime,
    ) -> Option<(&'k sky_ai::Package, Option<Place>, Option<GlobalFormId>)> {
        // The place is that of the branch its tree runs now.
        let place = |p: &sky_ai::Package, quest: Option<GlobalFormId>, places: &Places| {
            let location = match (&p.tree, runtime) {
                (Some(_), Some(rt)) => {
                    let mut pass =
                        |c: &[sky_conditions::Cond]| rt.package_conditions_pass(quest, actor, c);
                    p.resolve(&mut pass, 0).location
                }
                _ => p.location,
            };
            places.at(p, location)
        };
        if let Some(a) = known.scene.as_ref().map(|s| &s.given)
            && runtime.is_some_and(|rt| {
                // Whatever the time of day.
                let p = &a.package;
                rt.scene_package_passes(Some(a.quest), actor, p.id, &p.conditions)
            })
        {
            let at = place(&a.package, Some(a.quest), &a.places);
            return Some((&a.package, at, Some(a.quest)));
        }
        for a in &known.aliased {
            let passes = sky_ai::select(std::slice::from_ref(&a.package), time, |p| {
                runtime.is_some_and(|rt| {
                    rt.package_conditions_pass(Some(a.quest), actor, &p.conditions)
                })
            });
            if passes.is_some() {
                let at = place(&a.package, Some(a.quest), &a.places);
                return Some((&a.package, at, Some(a.quest)));
            }
        }
        let i = sky_ai::select(&known.spec.packages, time, |p| {
            runtime.is_some_and(|rt| rt.conditions_pass(actor, &p.conditions))
        })?;
        let package = known.spec.packages.get(i)?;
        let at = known.places.get(i).and_then(|p| place(package, None, p));
        Some((package, at, None))
    }

    /// Where the runtime has an actor away, with the package chosen now.
    fn away_from_runtime(
        &self,
        rt: &Runtime,
        id: GlobalFormId,
        space: SpaceKey,
        time: &GameTime,
    ) -> Away {
        let p = rt.placement(id).unwrap_or_default();
        let at = Vec3::from(p.position);
        let package = self
            .known
            .get(&id)
            .and_then(|k| Self::chosen(k, id, Some(rt), time))
            .map(|c| c.0);
        let home = self.known.get(&id).and_then(|k| k.home);
        Away {
            out: home != Some(space),
            space,
            at,
            yaw: yaw_of(p.angle),
            cell: rt.parent_cell(id),
            target: at,
            package,
        }
    }

    /// A read cell arrived: its navmeshes go to the AI and its actors are
    /// placed (see the module docs), then shown.
    fn add_cell(
        &mut self,
        world: &World<'_>,
        cell: GlobalFormId,
        read: Option<CellAi>,
        mut host: Option<&mut ScriptHost>,
        time: &GameTime,
        stats: &mut LiveStats,
    ) {
        let key = self.active.get(&cell).copied();
        let Some(c) = read else {
            if let (Some(h), Some(k)) = (host, key) {
                h.release_cell(k);
            }
            return;
        };
        // The cell was assembled before this: when it reset, who is alive
        // in it is as the reset left them.
        if let Some(rt) = host.as_deref().and_then(ScriptHost::runtime) {
            rt.follow_cell_resets();
        }
        let mut run = Vec::new();
        let mut ids = Vec::new();
        let enabled = c.actors.len();
        for (i, a) in c.actors.into_iter().chain(c.disabled).enumerate() {
            // Without a runtime the placed dead never come back, and the
            // disabled are never enabled.
            let never = a.starts_dead || i >= enabled;
            let id = a.spec.reference;
            ids.push(id);
            // Its own cell is here: it is handled as that says.
            if self.unseen.remove(&id) {
                self.away.remove(&id);
            }
            let record_feet = a.spec.feet;
            self.learn(&a);
            // What its aliases give it, before it is chosen or run.
            if let Some(rt) = host.as_deref().and_then(ScriptHost::runtime) {
                self.sync_alias(world, rt, id);
                self.sync_scene(world, rt, id);
            }
            let Some(h) = host.as_deref_mut() else {
                if !never {
                    run.push(a);
                }
                continue;
            };
            let Some(rt) = h.runtime() else {
                if !never {
                    run.push(a);
                }
                continue;
            };
            let now = space_now(world, rt, id);
            // A body that lies in another cell of its space is shown with
            // that one, as a visitor ([`LiveAi::start_visits`]). Not one
            // the AI still lists under a shown cell: no visit would start,
            // so hiding it would leave it nowhere.
            let lies_away = rt.is_dead(id)
                && self.driver.ai.actor(id).is_none()
                && now.zip(rt.placement(id)).is_some_and(|(space, p)| {
                    cell_at(world, space, Vec3::from(p.position)).is_some_and(|c| c != cell)
                });
            if now.is_some() && (now != a.home || lies_away) {
                // The runtime has it elsewhere (moved before, by the AI or
                // a script): away.
                let Some(space) = now else { continue };
                let w = self.found_away(rt, id, space, time);
                self.away.insert(id, w);
                h.set_away(id, true);
                h.release(id);
                self.dirty = true;
                continue;
            }
            // It visits another cell of this space: it goes on there, and
            // stays away, so that what was read of it outlasts this cell.
            if self.visiting.contains(&id) && self.away.contains_key(&id) {
                continue;
            }
            let disabled = still(rt, id);
            let placement = rt.placement(id);
            let chosen = self
                .known
                .get(&id)
                .and_then(|k| Self::chosen(k, id, Some(rt), time));
            // One that was away is where its way brought it.
            let was_away = self.away.remove(&id).is_some();
            if was_away {
                h.set_away(id, false);
            }
            if disabled {
                continue;
            }
            let mut a = a;
            if let Some(p) = placement {
                a.spec.feet = Vec3::from(p.position);
                a.spec.yaw = yaw_of(p.angle);
            }
            if let Some((package, Some(place))) = chosen {
                // A guide walks: the player is to follow it.
                let guides = self.known.get(&id).is_some_and(|k| {
                    let player = h.runtime().map(Runtime::player);
                    Self::chosen_package(k, id, h.runtime(), time)
                        .zip(player)
                        .is_some_and(|((p, ..), player)| p.leads(player))
                });
                // (One running already walked on from here and its cell
                // is read again.)
                if guides || was_away || self.driver.ai.actor(id).is_some() {
                    run.push(a);
                    continue;
                }
                if Some(place.space) != a.home {
                    // Not loaded until now: it has been there all along.
                    self.move_hidden(world, h, id, place, Some(package), a.spec.yaw);
                    stats.moved += 1;
                    continue;
                }
                let far = place.at.distance(a.spec.feet) > place.radius + self.cfg.load_snap;
                let unmoved = a.spec.feet.distance(record_feet) < 1.0;
                if far && unmoved {
                    // Where its package has it at its first load.
                    if let Some(rt) = h.runtime_mut() {
                        let cell = cell_at(world, place.space, place.at).or(place.cell);
                        let at = place.at.to_array();
                        rt.place_reference(id, at, angle_of_yaw(a.spec.yaw), cell);
                    }
                    a.spec.feet = place.at;
                    stats.moved += 1;
                }
            }
            run.push(a);
        }
        self.cell_actors.insert(cell, ids);
        self.scan = true;
        // Visitors may start in it now.
        self.dirty = true;
        self.keep_doors(c.doors);
        self.driver.add_cell(CellAi {
            cell,
            navmeshes: c.navmeshes,
            actors: run,
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: c.furniture,
            inner_doors: c.inner_doors,
            runes: c.runes,
        });
        if let (Some(h), Some(k)) = (host, key) {
            h.release_cell(k);
        }
    }

    /// `actor` goes from where it visits. The host is asked whether or not
    /// the visit was started here: a load keeps visitors in it, and one of
    /// them may run at home by now.
    fn stop_visit(&mut self, host: &mut ScriptHost, actor: GlobalFormId) {
        self.visiting.remove(&actor);
        host.leave(actor);
    }

    /// Moves `actor` to `place` at once, out of the AI and any cell it is
    /// shown in: away, or home when the place is in its record's space.
    /// Only for an actor the player does not see go or come (see the
    /// module docs).
    fn move_hidden(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        place: Place,
        package: Option<GlobalFormId>,
        yaw: f32,
    ) {
        self.driver.remove_actor(actor);
        self.unseen.remove(&actor);
        self.written.remove(&actor);
        self.leave_waits.remove(&actor);
        self.arrive_waits.remove(&actor);
        self.trips.remove(&actor);
        self.detours.remove(&actor);
        self.stop_visit(host, actor);
        let home = self.known.get(&actor).and_then(|k| k.home);
        let at_home = home == Some(place.space);
        let at = if at_home {
            place.at
        } else {
            let k = self
                .away
                .iter()
                .filter(|(o, w)| {
                    **o != actor && w.space == place.space && w.target.distance(place.at) < 1.0
                })
                .count();
            spread_point(place.at, k, self.cfg.spread)
        };
        // The runtime first: the host shows what it says.
        let cell = host
            .runtime_mut()
            .and_then(|rt| put(world, rt, actor, place.space, at, yaw, place.cell));
        host.set_away(actor, !at_home);
        if at_home && self.home_shown(host, actor) {
            // Its cell is shown: it runs there (`recheck`).
            self.away.remove(&actor);
        } else {
            self.away.insert(
                actor,
                Away {
                    out: !at_home,
                    space: place.space,
                    at,
                    yaw,
                    cell,
                    target: place.at,
                    package,
                },
            );
        }
        self.dirty = true;
    }

    /// Puts `actor`, just moved by [`LiveAi::move_hidden`], at `at` instead.
    fn nudge(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        place: Place,
        at: Vec3,
        yaw: f32,
    ) {
        let cell = host
            .runtime_mut()
            .and_then(|rt| put(world, rt, actor, place.space, at, yaw, place.cell));
        if let Some(w) = self.away.get_mut(&actor) {
            w.at = at;
            w.cell = cell;
        }
    }

    /// Whether the player may see `at` (see [`LiveConfig::near_view`]).
    fn in_view(&self, at: Vec3) -> bool {
        let d = at - self.player;
        let dist = d.length();
        if dist > self.cfg.pop_radius {
            return false;
        }
        dist <= self.cfg.near_view
            || self.view == Vec3::ZERO
            || self.view.dot(d.with_z(0.0).normalize_or_zero()) > 0.0
    }

    /// Whether `actor` has waited out [`LiveConfig::patience`] in `waits`
    /// for `package`. It starts waiting now if it was not, if it waited
    /// for another package, or if it was last seen waiting more than
    /// `stale` seconds ago (it stopped waiting since).
    fn waited(
        clock: f32,
        patience: f32,
        waits: &mut HashMap<GlobalFormId, Wait>,
        actor: GlobalFormId,
        package: Option<GlobalFormId>,
        stale: f32,
    ) -> bool {
        let fresh = Wait {
            since: clock,
            seen: clock,
            package,
        };
        let w = waits.entry(actor).or_insert(fresh);
        if w.package != package || clock - w.seen > stale {
            *w = fresh;
        }
        w.seen = clock;
        clock - w.since >= patience
    }

    /// Whether the cell `actor`'s record places it in is shown, with the
    /// actor in it (not when it visited another cell as that one loaded).
    fn home_shown(&self, host: &ScriptHost, actor: GlobalFormId) -> bool {
        host.is_listed(actor) && self.cell_actors.values().any(|ids| ids.contains(&actor))
    }

    /// Moves an actor that is not shown to `place`, unless the player
    /// would see it appear: a place of the space shown near the player is
    /// reached through a shown load door from the space the actor is in
    /// (it stands at the door and walks), else the move waits. Whether
    /// it moved.
    #[allow(clippy::too_many_arguments)]
    fn arrive(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        place: Place,
        package: Option<GlobalFormId>,
        yaw: f32,
        from: Option<SpaceKey>,
        player: Vec3,
    ) -> bool {
        let near =
            self.here == Some(place.space) && place.at.distance(player) <= self.cfg.pop_radius;
        if !near {
            self.move_hidden(world, host, actor, place, package, yaw);
            return true;
        }
        let door = from.and_then(|from| {
            self.ways
                .doors
                .iter()
                .filter(|d| self.ways.leads_toward(d.to, from))
                .min_by(|a, b| {
                    a.door
                        .distance_squared(place.at)
                        .total_cmp(&b.door.distance_squared(place.at))
                })
                .map(|d| (d.door, d.reference))
        });
        let Some((door, reference)) = door else {
            // No way in: once it waited, it comes where it is not seen.
            // Offstage actors are looked at in turn, not every frame.
            let stale = ARRIVE_STALE.max(self.cfg.patience);
            let waited = Self::waited(
                self.clock,
                self.cfg.patience,
                &mut self.arrive_waits,
                actor,
                package,
                stale,
            );
            if waited && !self.in_view(place.at) {
                self.move_hidden(world, host, actor, place, package, yaw);
                return true;
            }
            return false;
        };
        let inside = Place {
            space: place.space,
            at: door,
            cell: None,
            radius: 0.0,
        };
        self.move_hidden(world, host, actor, inside, package, yaw);
        // It comes in by that door.
        if let Some(door) = reference {
            host.sound_load_door(door);
        }
        if let Some(w) = self.away.get_mut(&actor) {
            w.target = place.at;
        }
        true
    }

    /// The host key and cell id for a point of the space shown, when that
    /// cell is shown.
    fn shown_cell(&self, world: &World<'_>, away: &Away) -> Option<(GlobalFormId, CellKey)> {
        let here = self.here?;
        if away.space != here {
            return None;
        }
        let c = cell_at(world, here, away.at)?;
        // Once its read is applied: adding the read drops actors it
        // does not list from the cell.
        if self.pending.contains(&c) || self.held.iter().any(|r| r.0 == c) {
            return None;
        }
        Some((c, *self.active.get(&c)?))
    }

    /// Actors away whose place is in a shown cell start visiting it.
    fn start_visits(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let visits: Vec<(GlobalFormId, Away, GlobalFormId, CellKey)> = self
            .away
            .iter()
            .filter(|(id, w)| {
                // One at home in another cell of the space than it stands
                // in has no entry in the host: it visits too. So does a
                // visitor that stopped (disabled) and may run again, or
                // one a load left in the host.
                // A body is shown where it lies, whatever lists it.
                (w.out
                    || self.visiting.contains(id)
                    || !h.is_listed(**id)
                    || h.is_visitor(**id)
                    || h.runtime().is_some_and(|rt| rt.is_dead(**id)))
                    && self.driver.ai.actor(**id).is_none()
                    && !self.trips.contains_key(id)
            })
            .filter_map(|(&id, w)| {
                let mut w = *w;
                // A body lies where the runtime has it: a script may have
                // moved it since, to another space too.
                if let Some(rt) = h.runtime().filter(|rt| rt.is_dead(id)) {
                    if let Some((space, p)) = space_now(world, rt, id).zip(rt.placement(id)) {
                        (w.space, w.at, w.yaw) = (space, Vec3::from(p.position), yaw_of(p.angle));
                    }
                // A visitor goes on from where it got to.
                } else if self.visiting.contains(&id)
                    && let Some(p) = h.runtime().and_then(|rt| rt.placement(id))
                {
                    (w.at, w.yaw) = (Vec3::from(p.position), yaw_of(p.angle));
                }
                let (cell, key) = self.shown_cell(world, &w)?;
                Some((id, w, cell, key))
            })
            .collect();
        let mut started = 0;
        for (id, w, cell, key) in visits {
            // A body is shown where it lies, with nothing to run.
            let body = h
                .runtime()
                .is_some_and(|rt| rt.is_dead(id) && rt.is_shown(id));
            if body {
                if h.is_visitor(id) {
                    continue;
                }
            } else if h.runtime().is_some_and(|rt| still(rt, id)) {
                continue;
            }
            let Some(k) = self.known.get(&id) else {
                continue;
            };
            let r = CellRef {
                id,
                draw: Some(Draw {
                    alternate: None,
                    water: None,
                    model: actor_key(id),
                    transform: Transform {
                        position: w.at.to_array(),
                        rotation: angle_of_yaw(w.yaw),
                        scale: k.scale,
                    },
                    actor: k.recipe.clone(),
                    emittance: None,
                    still: false,
                }),
                light: None,
                enable_parent: None,
                initially_disabled: false,
                pick: crate::pick::PickRole::Activate,
                base: h.runtime().and_then(|rt| rt.base_of(id)),
                teleport: None,
                door: false,
                activator: false,
                bench: false,
                object: None,
                level: None,
            };
            let mut spec = k.spec.clone();
            let scale = k.scale;
            let project = k.project.clone();
            let gear = k.gear.clone();
            if let Some(rt) = h.runtime_mut() {
                rt.set_reference_location(id, w.at.to_array(), angle_of_yaw(w.yaw), cell);
            }
            if !h.visit(key, r) {
                continue;
            }
            if body {
                self.unseen.remove(&id);
                if let Some(a) = self.away.get_mut(&id) {
                    (a.space, a.at, a.yaw, a.cell) = (w.space, w.at, w.yaw, Some(cell));
                }
                continue;
            }
            spec.feet = w.at;
            spec.yaw = w.yaw;
            spec.cell = Some(cell);
            self.driver.add_actor(spec, scale, project, gear);
            self.visiting.insert(id);
            self.unseen.remove(&id);
            if let Some(a) = self.away.get_mut(&id) {
                (a.at, a.yaw, a.cell) = (w.at, w.yaw, Some(cell));
            }
            started += 1;
        }
        started
    }

    /// Places the creatures summon effects brought (where the spell
    /// landed, else in front of the caster) and takes away those that
    /// went ([`crate::combat::summon`]). A creature is a new reference of
    /// its `NPC_` in the caster's cell, shown as a visitor.
    fn bring_summons(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        here: Option<SpaceKey>,
        dt: f32,
    ) {
        let summons = self.driver.combat.take_summons();
        let Some(h) = host else {
            self.driver.combat.take_dismissed();
            return;
        };
        self.take_dismissed(h);
        for s in summons {
            let Some(rt) = h.runtime() else {
                return;
            };
            let caster = match self.driver.ai.actor(s.caster) {
                Some(a) => Some((a.feet(), a.yaw())),
                None if s.caster == rt.player() => {
                    Some((self.player, self.driver.combat.player.yaw))
                }
                None => None,
            };
            let Some((feet, yaw)) = caster else {
                continue;
            };
            let ahead = feet + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * SUMMON_AHEAD;
            let at =
                s.at.filter(|p| p.distance(feet) <= SUMMON_REACH)
                    .unwrap_or(ahead);
            let Some(space) = here.or_else(|| space_now(world, rt, s.caster)) else {
                continue;
            };
            let Some(cell) = cell_at(world, space, at).or_else(|| rt.parent_cell(s.caster)) else {
                continue;
            };
            let Some(&key) = self.active.get(&cell) else {
                continue;
            };
            // Facing back at its caster.
            let face = (feet - at).truncate();
            let yaw = if face.length_squared() > 1.0 {
                face.y.atan2(face.x)
            } else {
                yaw
            };
            // No room for another (the ones a load is bringing back
            // count): none is made, rather than one nobody tracks.
            if self.driver.combat.summons().len() + self.restoring.len() >= sky_save::MAX_SUMMONS {
                continue;
            }
            let Some(rt) = h.runtime_mut() else {
                return;
            };
            // Saved with the game like any reference made at play; the
            // summon list ([`LiveAi::summon_states`]) says it is one.
            let Some(id) = rt.place_at(s.creature, s.caster, 1) else {
                continue;
            };
            rt.set_reference_location(id, at.to_array(), angle_of_yaw(yaw), cell);
            self.show_summon(
                world,
                h,
                id,
                (s.creature, s.caster),
                (cell, key),
                at,
                yaw,
                Some((s.seconds, s.limit)),
            );
        }
        self.restore_summons_step(world, h, dt);
    }

    /// Brings the summons of a loaded save back: each one's reference
    /// came with the runtime (where it stood, its health and what it
    /// carried); it is drawn again and put back at its caster's side for
    /// the time it had left. One that was dead, whose reference or caster
    /// is gone, or whose cell is not shown within
    /// [`SUMMON_RESTORE_WAIT`] seconds is taken out of the game.
    fn restore_summons_step(&mut self, world: &World<'_>, h: &mut ScriptHost, dt: f32) {
        if self.restoring.is_empty() || h.runtime().is_none() {
            return;
        }
        for (s, waited) in std::mem::take(&mut self.restoring) {
            let Some(rt) = h.runtime() else {
                self.restoring.push((s, waited));
                continue;
            };
            let spot = rt.placement(s.creature).zip(rt.parent_cell(s.creature));
            // (A caster of a plugin that is gone was saved as the null
            // form, which is no reference.)
            let alive = rt.base_of(s.creature).is_some()
                && s.caster != GlobalFormId::NULL
                && (s.caster == rt.player() || rt.base_of(s.caster).is_some())
                && !rt.is_dead(s.creature)
                && !rt.is_disabled(s.creature)
                && s.left > 0.0;
            let (Some((p, cell)), true) = (spot, alive) else {
                self.discard_summon(h, s.creature);
                continue;
            };
            let Some(&key) = self.active.get(&cell) else {
                if waited + dt <= SUMMON_RESTORE_WAIT {
                    self.restoring.push((s, waited + dt));
                } else {
                    self.discard_summon(h, s.creature);
                }
                continue;
            };
            let Some(base) = rt.base_of(s.creature) else {
                continue;
            };
            let (at, yaw) = (Vec3::from(p.position), yaw_of(p.angle));
            // (A summon that cannot be shown goes out of the game.)
            self.show_summon(
                world,
                h,
                s.creature,
                (base, s.caster),
                (cell, key),
                at,
                yaw,
                // The save kept what the limit allowed.
                Some((s.left, usize::MAX)),
            );
        }
    }

    /// Takes the summon `id` that is not shown out of the game.
    fn discard_summon(&mut self, h: &mut ScriptHost, id: GlobalFormId) {
        if let Some(rt) = h.runtime_mut() {
            rt.delete_reference(id);
        }
    }

    /// Draws the summoned `id` (a reference to the `NPC_` `creature`, of
    /// `caster`) at `at` in `cell`, with the AI and, when `new` to the
    /// summon list, for its seconds, one of so many its caster keeps; the
    /// reference goes when it cannot be shown.
    #[allow(clippy::too_many_arguments)]
    fn show_summon(
        &mut self,
        world: &World<'_>,
        h: &mut ScriptHost,
        id: GlobalFormId,
        (creature, caster): (GlobalFormId, GlobalFormId),
        (cell, key): (GlobalFormId, CellKey),
        at: Vec3,
        yaw: f32,
        new: Option<(f32, usize)>,
    ) -> bool {
        let Ok(app) = world.actor_appearance(creature, id) else {
            if let Some(rt) = h.runtime_mut() {
                rt.delete_reference(id);
            }
            return false;
        };
        let scale = app.height;
        let recipe = Arc::new(crate::adapt::actor_recipe(&app));
        let project = recipe
            .animation
            .as_ref()
            .zip(self.projects.as_ref())
            .and_then(|(anim, source)| (source.as_ref())(&anim.project));
        let gear = crate::combat::Gear::of(&app);
        let r = CellRef {
            id,
            draw: Some(Draw {
                model: actor_key(id),
                transform: Transform {
                    position: at.to_array(),
                    rotation: angle_of_yaw(yaw),
                    scale,
                },
                actor: Some(Arc::clone(&recipe)),
                emittance: None,
                alternate: None,
                water: None,
                still: false,
            }),
            light: None,
            enable_parent: None,
            initially_disabled: false,
            pick: crate::pick::PickRole::Activate,
            base: Some(creature),
            teleport: None,
            door: false,
            activator: false,
            bench: false,
            object: None,
            level: None,
        };
        if !h.visit(key, r) {
            if let Some(rt) = h.runtime_mut() {
                rt.delete_reference(id);
            }
            return false;
        }
        let types = self
            .race_speeds
            .get_or_insert_with(|| crate::physics::RaceSpeeds::read(world))
            .movement(world, app.race, self.cfg.capsule.movement);
        let spec = sky_ai::ActorSpec {
            reference: id,
            packages: Vec::new(),
            feet: at,
            yaw,
            editor_cell: Some(cell),
            cell: Some(cell),
            capsule: crate::ai::scaled_capsule(
                PlayerConfig {
                    movement: types.default,
                    ..self.cfg.capsule
                },
                scale,
            ),
            modes: types.modes,
        };
        self.driver.add_actor(spec, scale, project, gear);
        if let Some((seconds, limit)) = new {
            self.driver
                .combat
                .summoned_up_to(id, caster, seconds, limit);
        }
        true
    }

    /// Scripts moved, disabled or enabled actors the AI knows: the AI
    /// follows the runtime (a script always wins).
    fn follow_scripts(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        let Some(h) = host else {
            return;
        };
        if let Some(rt) = h.runtime() {
            for &id in h.script_changes() {
                if let Some(base) = rt.moved_actor(id) {
                    self.ask_for(world, rt, id, base);
                }
            }
        }
        let changed: Vec<GlobalFormId> = h
            .script_changes()
            .iter()
            .copied()
            .filter(|id| self.known.contains_key(id))
            .collect();
        for id in changed {
            self.dirty = true;
            let Some(rt) = h.runtime() else {
                return;
            };
            let running = self.driver.ai.actor(id).is_some();
            if still(rt, id) {
                if running {
                    self.driver.remove_actor(id);
                    self.written.remove(&id);
                }
                continue;
            }
            let Some(p) = rt.placement(id) else {
                continue;
            };
            let at = Vec3::from(p.position);
            let space = space_now(world, rt, id);
            if running && space == self.here {
                // Moved within the space shown.
                let was = self.written.get(&id).map(|w| w.0);
                if was.is_none_or(|w| w.distance(at) > 1.0) {
                    // A script moved it: off its horse, or its rider off.
                    // (A load reports references that stand where they are.)
                    let away = |a: &sky_ai::AiActor| a.feet().distance(at) > 1.0;
                    if self.driver.ai.actor(id).is_some_and(away) {
                        self.driver.ai.unseat(id);
                    }
                    self.driver.ai.teleport(id, at);
                    self.written.insert(id, (at, yaw_of(p.angle), None));
                }
                if let Some(w) = self.away.get_mut(&id) {
                    w.at = at;
                    w.target = at;
                }
                continue;
            }
            // One the runtime was not told of, changed but not moved,
            // stays where its package has it.
            if self.unseen.contains(&id) {
                let record = self.known.get(&id).map(|k| k.spec.feet);
                if rt.moved_actor(id).is_none() && record.is_some_and(|r| r.distance(at) <= 1.0) {
                    continue;
                }
                self.unseen.remove(&id);
            }
            // Moved to another space, or moved while not running. One
            // still sent somewhere sets out again from there.
            let mut away = space.map(|s| self.found_away(rt, id, s, time));
            let moved = match (self.away.get(&id), &away) {
                (Some(old), Some(new)) => old.space != new.space || old.at.distance(new.at) > 1.0,
                _ => true,
            };
            if !moved {
                continue;
            }
            // A trip under way would put him back: it is chosen anew
            // from where he was moved.
            if self.trips.remove(&id).is_some()
                && let Some(w) = &mut away
            {
                w.package = None;
            }
            if running {
                self.driver.remove_actor(id);
                self.written.remove(&id);
            }
            self.stop_visit(h, id);
            h.set_away(id, away.is_some_and(|w| w.out));
            match away {
                Some(w) if w.out || !self.home_shown(h, id) => {
                    self.away.insert(id, w);
                }
                _ => {
                    self.away.remove(&id);
                }
            }
        }
    }

    /// Where the running actors are goes to the runtime: the position,
    /// and the cell when one walks into another grid cell.
    fn write_back(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) {
        let Some(rt) = host.and_then(ScriptHost::runtime_mut) else {
            return;
        };
        let ws = match self.here {
            Some(SpaceKey::Exterior(ws)) => Some(ws),
            _ => None,
        };
        for a in self.driver.ai.actors() {
            let (feet, yaw) = (a.feet(), a.yaw());
            // No change of location is told of one in the air until it
            // is down.
            rt.set_in_flight(a.reference, a.flying());
            let last = self.written.get(&a.reference).copied();
            let same = last
                .is_some_and(|(p, y, _)| p.distance_squared(feet) < 0.01 && (y - yaw).abs() < 1e-4);
            if same {
                continue;
            }
            let grid = ws.map(|_| grid_of(feet.truncate()));
            let cell = match (ws, grid) {
                (Some(ws), Some(g)) if last.is_none_or(|l| l.2 != grid) => {
                    world.exterior_id(ws, g.0, g.1)
                }
                _ => None,
            };
            let angle = angle_of_yaw(yaw);
            let cell = cell.filter(|&c| rt.parent_cell(a.reference) != Some(c));
            // The first write places it: it was nowhere before.
            match (cell, last) {
                (_, None) => rt.place_reference(a.reference, feet.to_array(), angle, cell),
                (Some(c), _) => rt.set_reference_location(a.reference, feet.to_array(), angle, c),
                (None, _) => rt.set_reference_placement(a.reference, feet.to_array(), angle),
            };
            self.written.insert(a.reference, (feet, yaw, grid));
        }
    }

    /// A running actor goes with the cell it is in. The host's list (what
    /// is drawn), the AI's cell and [`Away::cell`] change together, or the
    /// one that unloads takes only part of it. The host refuses while a
    /// cell loads (asked again next frame) and lists it at home again when
    /// that one reloads, so this is looked at every frame.
    fn keep_cells(&mut self, host: Option<&mut ScriptHost>) {
        let Some(h) = host else {
            return;
        };
        let outdoors = matches!(self.here, Some(SpaceKey::Exterior(_)));
        let mut moved = Vec::new();
        for a in self.driver.ai.actors() {
            let key = CellKey::Grid(grid_of(a.feet().truncate()));
            // (One that walked off the shown cells stays with the last.)
            if outdoors && self.active.values().any(|k| *k == key) {
                h.carry(a.reference, key);
            }
            let listed = h.cell_of(a.reference);
            if let Some(c) = listed.filter(|c| self.active.contains_key(c))
                && a.cell != Some(c)
            {
                moved.push((a.reference, c));
            }
        }
        for (id, cell) in moved {
            self.driver.ai.set_cell(id, cell);
            if let Some(w) = self.away.get_mut(&id) {
                w.cell = Some(cell);
            }
        }
    }

    /// The place of a running actor's package when it is in another
    /// space, with the package.
    fn elsewhere(&self, a: &sky_ai::AiActor) -> Option<(GlobalFormId, Place)> {
        let here = self.here?;
        let p = a.package()?;
        let k = self.known.get(&a.reference)?;
        // A scene's package not given yet: not off for another before.
        let given = self.driver.ai.scene_package(a.reference);
        if (k.scene.as_ref()).is_some_and(|s| given != Some(s.given.package.id)) {
            return None;
        }
        let place = place_run(k, a)?;
        (place.space != here).then_some((p.id, place))
    }

    /// Running actors whose package is in another space go through the
    /// door they reached, or when the player is far; one that waited out
    /// its patience walks out of view first, then goes (see the module
    /// docs).
    fn leave_for_elsewhere(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        player: Vec3,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let mut bound = Vec::new();
        for a in self.driver.ai.actors() {
            // A ridden horse walks for its rider.
            if a.is_ridden() {
                continue;
            }
            if let Some((package, place)) = self.elsewhere(a) {
                bound.push((a.reference, package, place, a.feet(), a.yaw()));
            }
        }
        // Waits and walks out of view of actors no longer leaving end.
        self.leave_waits
            .retain(|id, _| bound.iter().any(|b| b.0 == *id));
        let stopped: Vec<GlobalFormId> = self
            .detours
            .keys()
            .filter(|id| !bound.iter().any(|b| b.0 == **id))
            .copied()
            .collect();
        for id in stopped {
            self.detours.remove(&id);
            self.driver.ai.detour(id, None);
        }
        let mut go = Vec::new();
        for (id, package, place, feet, yaw) in bound {
            let far = feet.distance(player) > self.cfg.pop_radius;
            let nav = Some(&self.driver.nav);
            let ways = &self.ways;
            // His walk to the door ends as near it as the location asks.
            let walked = DOOR_APPROACH.max(arrival_tolerance(place.radius));
            let door = ways
                .doors
                .iter()
                .filter(|d| ways.leads_toward(d.to, place.space))
                .find(|d| {
                    let floor = d.approach(nav);
                    at_door(feet, d.door, floor, self.cfg.door_reach) || within(feet, floor, walked)
                })
                .copied();
            // Gone through in sight: the door is heard.
            if let Some(door) = door.and_then(|d| d.reference)
                && !far
            {
                h.sound_load_door(door);
            }
            if far || door.is_some() {
                go.push((
                    id,
                    place,
                    package,
                    yaw,
                    door.map(|d| (d.to, d.arrival)),
                    feet,
                ));
                continue;
            }
            // A door it cannot reach: once it waited, it goes unseen.
            let waited = Self::waited(
                self.clock,
                self.cfg.patience,
                &mut self.leave_waits,
                id,
                Some(package),
                LEAVE_STALE,
            );
            if !waited {
                continue;
            }
            if !self.in_view(feet) {
                go.push((id, place, package, yaw, None, feet));
            } else if !self.driver.ai.on_detour(id) {
                // Seen: first walk somewhere out of view.
                if let Some(p) = self.out_of_view(feet) {
                    self.detours.insert(id, p);
                    self.driver.ai.detour(id, Some(p));
                }
            }
        }
        let n = go.len();
        for (id, place, package, yaw, door, feet) in go {
            self.detours.remove(&id);
            // On through the door (or from where it stands, unseen), then
            // on its way offstage.
            let (space, from) = match (door, self.here) {
                (Some(d), _) => d,
                (None, Some(here)) => (here, feet),
                (None, None) => {
                    self.move_hidden(world, h, id, place, Some(package), yaw);
                    continue;
                }
            };
            if !self.start_trip(world, h, id, space, from, place, Some(package), yaw) {
                self.move_hidden(world, h, id, place, Some(package), yaw);
            }
        }
        n
    }

    /// A navmesh point near `from` the player does not see (else the
    /// farthest from the player of those tried).
    fn out_of_view(&mut self, from: Vec3) -> Option<Vec3> {
        let mut best: Option<Vec3> = None;
        for _ in 0..DETOUR_TRIES {
            let Some(p) = self
                .driver
                .nav
                .random_point(from, DETOUR_RADIUS, &mut self.rng)
            else {
                break;
            };
            if !self.in_view(p) {
                return Some(p);
            }
            if best.is_none_or(|b| b.distance(self.player) < p.distance(self.player)) {
                best = Some(p);
            }
        }
        best
    }

    /// Starts `actor` on its way from `from` in `space` to `place` through
    /// the known doors (see [`Trip`]): it leaves the AI and is kept
    /// offstage where it walks. False (and nothing done) when no way is
    /// known.
    #[allow(clippy::too_many_arguments)]
    fn start_trip(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        space: SpaceKey,
        from: Vec3,
        place: Place,
        package: Option<GlobalFormId>,
        yaw: f32,
    ) -> bool {
        let home = self.known.get(&actor).and_then(|k| k.home);
        let goal = if home == Some(place.space) {
            place.at
        } else {
            let k = self
                .away
                .iter()
                .filter(|(o, w)| {
                    **o != actor && w.space == place.space && w.target.distance(place.at) < 1.0
                })
                .count();
            spread_point(place.at, k, self.cfg.spread)
        };
        let Some(legs) = self.graph.route(space, from, place.space, goal) else {
            return false;
        };
        self.driver.remove_actor(actor);
        self.unseen.remove(&actor);
        self.written.remove(&actor);
        self.leave_waits.remove(&actor);
        self.arrive_waits.remove(&actor);
        self.detours.remove(&actor);
        self.stop_visit(host, actor);
        let out = home != Some(space);
        let cell = host
            .runtime_mut()
            .and_then(|rt| put(world, rt, actor, space, from, yaw, None));
        host.set_away(actor, out);
        self.away.insert(
            actor,
            Away {
                out,
                space,
                at: from,
                yaw,
                cell,
                target: place.at,
                package,
            },
        );
        let speed = self.cfg.capsule.movement.walk.forward.max(1.0);
        let shown = self
            .away
            .get(&actor)
            .is_some_and(|w| self.shown_cell(world, w).is_some());
        self.trips.insert(
            actor,
            Trip {
                legs: legs.into(),
                at: from,
                speed,
                told: self.clock,
                shown,
            },
        );
        self.dirty = true;
        true
    }

    /// Whether `id`, a guide, waits for the player at `w`: it stands where
    /// a load door from the player's space lets out, and its package
    /// leads the player to a place that is not back there, nor reached
    /// through there (see the module docs).
    fn waits_behind_door(&self, rt: &Runtime, id: GlobalFormId, w: &Away, time: &GameTime) -> bool {
        let Some(here) = self.here.filter(|h| *h != w.space) else {
            return false;
        };
        // Only a guide pays for the doors and the conditions below.
        let player = rt.player();
        let Some(k) = self.known.get(&id).filter(|k| k.may_lead(player)) else {
            return false;
        };
        let reach = self.cfg.door_reach;
        let doors = self.graph.exits_to(here, w.space);
        if !doors.iter().any(|d| d.arrival.distance(w.at) <= reach) {
            return false;
        }
        // The player opened the door first: its way goes back through there.
        let back = |pl: &Place| {
            let way = self.graph.route(w.space, w.at, pl.space, pl.at);
            way.is_some_and(|legs| legs.iter().any(|l| l.space == here))
        };
        Self::chosen_package(k, id, Some(rt), time).is_some_and(|(p, place, _)| {
            p.leads(player) && place.is_some_and(|pl| pl.space != here && !back(&pl))
        })
    }

    /// The guide `id` stops where it is until the player comes: no trip,
    /// its package to be chosen again.
    fn wait_for_player(&mut self, id: GlobalFormId) {
        if let Some(w) = self.away.get_mut(&id) {
            w.package = None;
            w.target = w.at;
        }
    }

    /// Offstage actors on their way walk on (see [`Trip`]). Coming into
    /// a shown cell of the space shown through a door (or unseen), or at
    /// the end, the trip ends: a visitor shows there, an actor back home
    /// runs; arriving where the player looks, it waits until unseen.
    fn travel(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
        dt: f32,
    ) {
        let Some(h) = host else {
            return;
        };
        if self.trips.is_empty() {
            return;
        }
        let ids: Vec<GlobalFormId> = self.trips.keys().copied().collect();
        for id in ids {
            let Some(mut trip) = self.trips.remove(&id) else {
                continue;
            };
            let Some(mut w) = self.away.get(&id).copied() else {
                continue;
            };
            if h.runtime().is_some_and(|rt| still(rt, id)) {
                self.trips.insert(id, trip);
                continue;
            }
            if h.runtime()
                .is_some_and(|rt| self.waits_behind_door(rt, id, &w, time))
            {
                self.wait_for_player(id);
                continue;
            }
            let was = (w.space, w.cell);
            let (crossed, done) = trip.walk(trip.speed * dt);
            let space = trip.space().unwrap_or(w.space);
            let home = self.known.get(&id).and_then(|k| k.home);
            w.space = space;
            w.at = trip.at;
            w.out = home != Some(space);
            w.cell = cell_at(world, space, w.at).or(w.cell);
            if (w.space, w.cell) != was || self.clock - trip.told > TELL_EVERY || done {
                trip.told = self.clock;
                if let Some(rt) = h.runtime_mut() {
                    put(world, rt, id, w.space, w.at, w.yaw, w.cell);
                }
                if w.space != was.0 {
                    h.set_away(id, w.out);
                }
            }
            self.away.insert(id, w);
            let here = self.here == Some(space);
            let shown = here && self.shown_cell(world, &w).is_some();
            let seen = self.in_view(w.at);
            // Into the cells shown through a door, or where unseen; one
            // that set out in a shown cell walks on through it (it left
            // there for elsewhere) unless it ends there.
            let entered = !trip.shown || done;
            let arrive = shown && (crossed || (entered && !seen));
            trip.shown = shown;
            if !arrive {
                if done && !shown {
                    // At its place offstage.
                    continue;
                }
                self.trips.insert(id, trip);
                continue;
            }
            if !w.out && shown {
                // Home in a shown cell: it runs there (`recheck`).
                if self.home_shown(h, id) {
                    self.away.remove(&id);
                    h.set_away(id, false);
                }
            }
            self.dirty = true;
        }
    }

    /// Low detail for a few actors away and not running a frame, in turn:
    /// their package is chosen again, and when it changed they move to
    /// its place (see the module docs).
    fn offscreen(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
        player: Vec3,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let n = self.cfg.offscreen_per_frame.min(self.away.len());
        let mut turn: Vec<GlobalFormId> = Vec::with_capacity(n);
        let after = self.cursor.map_or(Bound::Unbounded, Bound::Excluded);
        turn.extend(
            self.away
                .range((after, Bound::Unbounded))
                .map(|(id, _)| *id)
                .take(n),
        );
        if turn.len() < n {
            let first = turn.first().copied();
            turn.extend(
                self.away
                    .keys()
                    .copied()
                    .take_while(|id| Some(*id) != first && Some(*id) <= self.cursor)
                    .take(n - turn.len()),
            );
        }
        self.cursor = turn.last().copied();
        let mut moved = 0;
        for id in turn {
            if self.driver.ai.actor(id).is_some() {
                continue;
            }
            let (Some(w), Some(k)) = (self.away.get(&id).copied(), self.known.get(&id)) else {
                continue;
            };
            // His cell is being read: no floor under him yet to set out on.
            if w.cell.is_some_and(|c| self.pending.contains(&c)) {
                continue;
            }
            let rt = h.runtime();
            if rt.is_some_and(|rt| still(rt, id)) {
                continue;
            }
            let Some((chosen, place, _)) = Self::chosen_package(k, id, rt, time) else {
                continue;
            };
            let package = chosen.id;
            // A guide that waited, in the player's space now, is to run
            // where it stands (`start_visits`), not walk on offstage.
            if w.package.is_none()
                && self.here == Some(w.space)
                && rt.is_some_and(|rt| chosen.leads(rt.player()))
                && cell_at(world, w.space, w.at).is_some_and(|c| self.active.contains_key(&c))
            {
                self.dirty = true;
                continue;
            }
            if w.package == Some(package)
                || rt.is_some_and(|rt| self.waits_behind_door(rt, id, &w, time))
            {
                continue;
            }
            let Some(place) = place.filter(|p| p.space != w.space || p.at.distance(w.target) > 1.0)
            else {
                if let Some(w) = self.away.get_mut(&id) {
                    w.package = Some(package);
                }
                continue;
            };
            if self.unseen.contains(&id) && !self.place_shown(world, &place) {
                let w = self.put_unseen(world, id, w, place, package);
                self.away.insert(id, w);
                continue;
            }
            let on_way = self.start_trip(world, h, id, w.space, w.at, place, Some(package), w.yaw);
            if on_way
                || self.arrive(
                    world,
                    h,
                    id,
                    place,
                    Some(package),
                    w.yaw,
                    Some(w.space),
                    player,
                )
            {
                moved += 1;
            }
        }
        moved
    }

    /// Actors of shown cells that are not running and not away (enabled
    /// since, or back home) start running.
    fn recheck(&mut self, host: Option<&ScriptHost>) {
        let runtime = host.and_then(ScriptHost::runtime);
        let mut start = Vec::new();
        for ids in self.cell_actors.values() {
            for &id in ids {
                if self.away.contains_key(&id) || self.driver.ai.actor(id).is_some() {
                    continue;
                }
                if runtime.is_some_and(|rt| still(rt, id)) || host.is_some_and(|h| h.is_held(id)) {
                    continue;
                }
                let Some(k) = self.known.get(&id) else {
                    continue;
                };
                let mut spec = k.spec.clone();
                if let Some(p) = runtime.and_then(|rt| rt.placement(id)) {
                    spec.feet = Vec3::from(p.position);
                    spec.yaw = yaw_of(p.angle);
                }
                start.push((spec, k.scale, k.project.clone(), k.gear.clone()));
            }
        }
        for (spec, scale, project, gear) in start {
            self.driver.add_actor(spec, scale, project, gear);
        }
    }

    /// Forgets away actors past [`AWAY_LIMIT`]: those of other spaces
    /// whose own cell is not shown. The host is told, or it would keep them
    /// hidden with no one left to bring them back; the runtime still has
    /// where they are.
    fn bound_away(&mut self, mut host: Option<&mut ScriptHost>) {
        if self.away.len() <= AWAY_LIMIT {
            return;
        }
        let shown: HashSet<GlobalFormId> = self.cell_actors.values().flatten().copied().collect();
        let here = self.here;
        let drop: Vec<GlobalFormId> = self
            .away
            .iter()
            .filter(|(id, w)| Some(w.space) != here && !shown.contains(id))
            .map(|(id, _)| *id)
            .take(self.away.len() - AWAY_LIMIT)
            .collect();
        for id in drop {
            self.away.remove(&id);
            self.unseen.remove(&id);
            self.forget_known(id);
            if let Some(h) = host.as_deref_mut() {
                h.set_away(id, false);
            }
        }
    }

    /// The draw transform of a running actor (tests, headless renders).
    pub fn matrix_of(&self, actor: GlobalFormId) -> Option<glam::Mat4> {
        let a = self.driver.ai.actor(actor)?;
        Some(actor_matrix(
            a.feet(),
            a.yaw(),
            self.driver.scale(actor).unwrap_or(1.0),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where Hadvar's walks to the way out of Helgen's keep (`00091608`)
    /// were seen to end, 162 and 163 units from the door's origin.
    #[test]
    fn a_door_is_reached_in_plan_view_and_in_height() {
        let door = Vec3::new(-4547.13, -20651.2, -3277.39);
        for feet in [
            Vec3::new(-4508.09, -20509.35, -3209.63),
            Vec3::new(-4507.64, -20507.82, -3209.61),
        ] {
            // The floor of its door triangle, or none known.
            let floor = feet.with_z(-3209.0);
            assert!(at_door(feet, door, floor, 160.0), "{feet}");
            assert!(at_door(feet, door, door, 160.0), "{feet}");
            for off in [-256.0, 192.0] {
                let other = feet + Vec3::Z * off;
                assert!(!at_door(other, door, floor, 160.0), "{off}");
            }
            // Within reach of the origin, but on the floor under the door's.
            let under = feet - Vec3::Z * 130.0;
            assert!(at_door(under, door, door, 160.0));
            assert!(!at_door(under, door, floor, 160.0));
        }
    }

    /// One who has no room where it lay gets up beside it, on a floor.
    #[test]
    fn one_with_no_room_gets_up_at_the_nearest_free_spot() {
        let feet = Vec3::new(10.0, 20.0, 30.0);
        let floor = |p: Vec3| Some(p.with_z(32.0));
        assert_eq!(room_near(feet, &floor, &|_| false), feet, "there is room");
        // Blocked within 40 units of where it lay: the second ring.
        let near = |p: Vec3| p.truncate().distance(feet.truncate()) < 40.0;
        let at = room_near(feet, &floor, &near);
        let off = at.truncate().distance(feet.truncate());
        assert!((off - 2.0 * RING_STEP).abs() < 0.01 && at.z == 32.0, "{at}");
        // No floor around, or no room anywhere: where it lay.
        assert_eq!(room_near(feet, &|_| None, &near), feet);
        assert_eq!(room_near(feet, &floor, &|_| true), feet);
    }

    /// A limb that hangs off a ledge, or passes through the floor, does
    /// not sink the feet of the one who gets up, and neither does a pelvis
    /// that sank or lies under something.
    #[test]
    fn one_thrown_down_gets_up_on_the_floor_under_its_pelvis() {
        let pelvis = Vec3::new(10.0, 20.0, 108.0);
        // A floor at 100, a shelf at 130 and another floor far under.
        let ground = |p: Vec3, max: f32| {
            [130.0, 100.0, 60.0]
                .into_iter()
                .find(|&z| z <= p.z && p.z - z <= max)
        };
        let mesh = Some(pelvis.with_z(101.0));
        for (mesh, z, why) in [
            (mesh, 108.0, "on the floor"),
            (None, 108.0, "off the navmesh"),
            (mesh, 80.0, "a pelvis sunk into the floor"),
            (mesh, 120.0, "a shelf just over the pelvis"),
        ] {
            let at = pelvis.with_z(z);
            assert_eq!(floor_at(mesh, &ground, at), Some(100.0), "{why}");
        }
        // A navmesh a storey away, or beside it, is not its floor.
        let above = Some(pelvis.with_z(300.0));
        assert_eq!(floor_at(above, &ground, pelvis), Some(100.0));
        let beside = Some(pelvis + Vec3::new(50.0, 0.0, 0.0));
        assert_eq!(floor_at(beside, &ground, pelvis), Some(100.0));
        // No collision under the navmesh: the navmesh's height.
        let none = |_: Vec3, _: f32| None;
        assert_eq!(floor_at(mesh, &none, pelvis), Some(101.0));

        let on = Some(pelvis.with_z(100.0));
        let floor = |p: Vec3| floor_at(mesh, &ground, p);
        assert_eq!(lying_feet(&floor, pelvis, 40.0), on, "a hanging limb");
        // No floor near: on the lowest of it.
        let low = Some(pelvis.with_z(40.0));
        assert_eq!(lying_feet(&|_| None, pelvis, 40.0), low);
        assert_eq!(lying_feet(&|_| Some(f32::NAN), pelvis, 40.0), low);
        assert_eq!(lying_feet(&|_| None, Vec3::NAN, 40.0), None);
        assert_eq!(lying_feet(&|_| None, pelvis, f32::INFINITY), None);
    }

    /// A flat floor at 0 with fixed boxes on it: (centre, half extents).
    fn room(boxes: &[(Vec3, Vec3)]) -> CollisionWorld {
        use sky_physics::testutil::{NifWriter, rigid_body};
        let models: Vec<Vec<u8>> = boxes
            .iter()
            .map(|&(_, half)| {
                let mut w = NifWriter::new();
                w.node(&[], 1, [0.0; 3], 1.0);
                w.collision_object(0, 2);
                w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
                w.box_shape((half / sky_physics::HAVOK_SCALE).to_array(), 0.0);
                w.bytes()
            })
            .collect();
        let source: sky_physics::ModelSource = Arc::new(move |p: &str| {
            let n: usize = p.parse().map_err(|_| format!("{p}: not found"))?;
            models
                .get(n)
                .cloned()
                .ok_or_else(|| format!("{p}: not found"))
        });
        let layers = sky_physics::LayerMask::CHARACTER_DEFAULT;
        let mut w = CollisionWorld::new(source, 1, layers);
        for (i, &(at, _)) in boxes.iter().enumerate() {
            let xf = glam::Mat4::from_translation(at);
            w.add_reference(100 + i as u64, &i.to_string(), xf);
        }
        let level = vec![0.0f32; 33 * 33];
        w.add_terrain(1, glam::Vec2::splat(-2048.0), level, [false; 4]);
        assert!(w.settle(Duration::from_secs(10)));
        w
    }

    /// A navmesh of flat rectangles at height 0: (x from, x to).
    fn strips(spans: &[(f32, f32)]) -> NavWorld {
        use sky_ai::navmesh::{Edge, NavMeshData, NavTri};
        let mut nav = NavWorld::new();
        for (i, &(x0, x1)) in spans.iter().enumerate() {
            let at = |x: f32, y: f32| Vec3::new(x, y, 0.0);
            let tri = |vertices| NavTri {
                vertices,
                edges: [Edge::None; 3],
                flags: 0,
            };
            nav.add(Arc::new(NavMeshData {
                room: None,
                id: GlobalFormId(500 + i as u64),
                vertices: vec![
                    at(x0, -1000.0),
                    at(x1, -1000.0),
                    at(x1, 1000.0),
                    at(x0, 1000.0),
                ],
                triangles: vec![tri([0, 1, 2]), tri([0, 2, 3])],
                doors: Vec::new(),
            }));
        }
        nav
    }

    const DOWN: GlobalFormId = GlobalFormId(77);
    /// Where the pelvis of [`throw`]'s chain is at rest: its middle.
    const PELVIS_REST: Vec3 = Vec3::new(0.0, 0.0, 75.0);

    /// A chain (pelvis, spine, head) thrown at `velocity` and left to
    /// come to rest; where its pelvis then is.
    fn throw(w: &mut CollisionWorld, velocity: Vec3) -> Vec3 {
        let at = |z: f32| glam::Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        let chain = sky_physics::world::capsule_chain(&[
            (10, at(60.0), None),
            (11, at(90.0), Some(0)),
            (12, at(120.0), Some(1)),
        ]);
        let xf = glam::Mat4::IDENTITY;
        assert_eq!(w.add_ragdoll(DOWN.0, &chain, xf, &|_| None, velocity), 3);
        for _ in 0..720 {
            w.step();
        }
        let bones = w.ragdoll(DOWN.0).expect("ragdoll");
        bones[0].transform.transform_point3(PELVIS_REST)
    }

    /// Thrown any way, it gets up where its pelvis lies, not where the
    /// pelvis body carries the model's origin (between the feet).
    #[test]
    fn the_feet_are_under_the_pelvis_wherever_it_was_thrown() {
        for d in 0..8u8 {
            let mut w = room(&[]);
            let turn = f32::from(d) / 8.0 * std::f32::consts::TAU;
            let pelvis = throw(&mut w, Vec3::new(turn.cos(), turn.sin(), 0.0) * 300.0);
            let feet = ragdoll_feet(&w, Some(&strips(&[])), DOWN).expect("feet");
            let off = feet.truncate().distance(pelvis.truncate());
            assert!(off < 3.0, "{d}: {off} from {pelvis}, at {feet}");
            assert!(feet.z.abs() < 3.0, "{d}: on the floor, {feet}");
        }
    }

    /// Its own ragdoll, still there as it gets up, takes no room from it.
    #[test]
    fn one_on_open_ground_gets_up_where_it_lies() {
        let mut w = room(&[]);
        let pelvis = throw(&mut w, Vec3::new(100.0, 0.0, 0.0));
        let feet = pelvis.with_z(0.0);
        let nav = strips(&[(-1000.0, 1000.0)]);
        let cfg = PlayerConfig::default();
        assert_eq!(standing_room(&w, &nav, &cfg, DOWN, feet), feet);
    }

    /// The nearest free spot is on the body's own side of a wall.
    #[test]
    fn one_thrown_against_a_wall_gets_up_on_its_own_side() {
        for side in [1.0f32, -1.0] {
            for gap in [2.0f32, 5.0] {
                // A wall 8 thick, the navmesh ending 30 short of it on
                // both sides.
                let half = Vec3::new(4.0, 500.0, 100.0);
                let w = room(&[(Vec3::new(side * (gap + 4.0), 0.0, 100.0), half)]);
                let mut spans = [(-600.0, gap - 30.0), (gap + 38.0, 600.0)];
                if side < 0.0 {
                    spans = spans.map(|(a, b)| (-b, -a));
                }
                let cfg = PlayerConfig::default();
                let at = standing_room(&w, &strips(&spans), &cfg, DOWN, Vec3::ZERO);
                // In the second ring, the first with a navmesh.
                assert!(side * at.x < 0.0, "{side} {gap}: {at}");
                let off = at.truncate().length();
                assert!((off - 2.0 * RING_STEP).abs() < 0.01, "{off}");
            }
        }
    }

    /// A body that ended up inside a wall is not held by it.
    #[test]
    fn one_inside_a_wall_gets_up_beside_it() {
        let w = room(&[(Vec3::new(0.0, 0.0, 100.0), Vec3::new(8.0, 500.0, 100.0))]);
        let nav = strips(&[(-600.0, 600.0)]);
        let cfg = PlayerConfig::default();
        let at = standing_room(&w, &nav, &cfg, DOWN, Vec3::ZERO);
        assert!(at.x.abs() > 8.0 + cfg.radius, "{at}");
    }

    /// An away actor forgotten past the limit is not left hidden by the
    /// host.
    #[test]
    fn actors_forgotten_past_the_limit_are_told_to_the_host() {
        let mut live = LiveAi::new(LiveConfig::default(), Arc::new(|_| None)).expect("worker");
        let mut host = ScriptHost::new(crate::scripts::HostConfig::default());
        let ids: Vec<GlobalFormId> = (0..=AWAY_LIMIT as u32)
            .map(|n| GlobalFormId::new(0, 0x1000 + n))
            .collect();
        for &id in &ids {
            let away = Away {
                out: true,
                space: SpaceKey::Interior(GlobalFormId::new(0, 1)),
                at: Vec3::ZERO,
                yaw: 0.0,
                cell: None,
                target: Vec3::ZERO,
                package: None,
            };
            live.away.insert(id, away);
            host.set_away(id, true);
        }
        live.bound_away(Some(&mut host));
        assert_eq!(
            ids.iter().filter(|id| host.is_away(**id)).count(),
            AWAY_LIMIT
        );
    }

    /// Actors sent to one place (a jail, a bed shared by name) stand apart.
    #[test]
    fn actors_sent_to_one_place_stand_apart() {
        let at = Vec3::new(10.0, 20.0, 5.0);
        let points: Vec<Vec3> = (0..12).map(|k| spread_point(at, k, 64.0)).collect();
        assert_eq!(points[0], at);
        for (i, a) in points.iter().enumerate() {
            assert_eq!(a.z, at.z);
            for b in &points[i + 1..] {
                assert!(a.distance(*b) > 30.0, "{a} {b}");
            }
        }
    }

    /// A fallen actor gets up once its ragdoll rests (after a moment), or
    /// after a limit, or when it never had a ragdoll.
    #[test]
    fn a_fallen_actor_gets_up_when_it_rests_or_after_the_limit() {
        // The ragdoll still moves.
        assert!(!gets_up(0.5, Some(false)));
        assert!(!gets_up(GET_UP_LIMIT - 0.1, Some(false)));
        assert!(gets_up(GET_UP_LIMIT, Some(false)));
        // At rest, but it has barely landed.
        assert!(!gets_up(GET_UP_REST - 0.1, Some(true)));
        assert!(gets_up(GET_UP_REST, Some(true)));
        // No ragdoll: wait for it to be made, then give up.
        assert!(!gets_up(RAGDOLL_WAIT - 0.1, None));
        assert!(gets_up(RAGDOLL_WAIT, None));
    }
}
