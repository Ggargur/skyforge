//! The actors' AI and the player's turn in the frame: the shown cells'
//! actors move in the scene and the runtime follows them; the player's
//! acts, blows, death and the law ([`crate::combat::player_turn`]); the
//! player's own body and graph.

use sky_world::actors::Features;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_render::{Instance, MoveInput, PointLight};
use sky_runtime::Runtime;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::{AudioOut, GameAudio};
use crate::combat::Gear;
use crate::combat::player_turn::Landed;
use crate::frame_parts::{self, Part};
use crate::live::{LiveAi, LiveConfig, LiveFrame, LiveStats};
use crate::physics::{Mode, PhysicsData};
use crate::player::Act;
use crate::scripts::CellKey;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;
use sky_ai::{ActorSpec, GameTime};
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

/// The light of a spell in flight or held, and of a light spell.
const SPELL_LIGHT: (Vec3, f32) = (Vec3::new(1.0, 0.6, 0.3), 350.0);
const MAGELIGHT: (Vec3, f32) = (Vec3::new(0.8, 0.9, 1.0), 900.0);

/// What the AI cost over the run, for the exit report.
#[derive(Default)]
pub(super) struct AiPerf {
    frames: u64,
    total: Duration,
    worst: Duration,
    actors: usize,
    most_actors: usize,
    paths: usize,
    moved: usize,
    visits: usize,
    away: usize,
    sensing: Duration,
}

impl AiPerf {
    pub(super) fn add(&mut self, s: &LiveStats) {
        self.frames += 1;
        self.total += s.time;
        self.worst = self.worst.max(s.time);
        self.actors = s.tick.actors;
        self.most_actors = self.most_actors.max(s.tick.actors);
        self.paths += s.tick.paths;
        self.moved += s.moved;
        self.visits += s.visits;
        self.away = s.away;
        self.sensing += s.sensing;
    }

    pub(super) fn report(&self) -> String {
        let mean = self.total.as_secs_f64() * 1e3 / self.frames.max(1) as f64;
        let sensing = self.sensing.as_secs_f64() * 1e3 / self.frames.max(1) as f64;
        format!(
            "ai: {} frames, {mean:.3} ms mean, {:.3} ms worst; {} actors at exit ({} most), \
             {} paths, {} moved to another space, {} visits, {} away; {sensing:.4} ms a frame \
             sensing triggers",
            self.frames,
            self.worst.as_secs_f64() * 1e3,
            self.actors,
            self.most_actors,
            self.paths,
            self.moved,
            self.visits,
            self.away
        )
    }
}

/// The player's actor base (`Player`, `NPC_`).
pub(super) const PLAYER_BASE: u32 = crate::player_body::PLAYER_BASE;

/// How long the dead player's fall waits for its body to be drawn
/// (seconds).
const FALL_WAIT: f32 = 1.0;

/// The player's body ([`crate::player_body`]): its graph's project
/// being read, and the gear the body in the scene was made with.
#[derive(Default)]
pub(super) struct PlayerBodyView {
    /// The race and sex chosen when its projects were read.
    pub(super) look: Option<sky_runtime::character::Look>,
    pub(super) loading: Option<Receiver<Option<Arc<sky_hkx::graph::Project>>>>,
    pub(super) tried: bool,
    /// Its body weight, 0..=1, as its record says (for its graph).
    pub(super) weight: Option<f32>,
    /// What character creation chose, and whether the body in the scene
    /// was made before it.
    pub(super) features: Features,
    pub(super) stale: bool,
    /// The gear, height and recipe of the body whose models are awaited.
    waiting: Option<Awaited>,
    pub(super) shown: Option<Option<crate::combat::Gear>>,
    pub(super) scale: f32,
    pub(super) last_feet: Option<Vec3>,
    /// The first person project and skeleton's camera node being read,
    /// and the gear the view model in the scene was made with.
    pub(super) view_loading: Option<Receiver<ViewModelAssets>>,
    pub(super) view_tried: bool,
    pub(super) view_shown: Option<Option<crate::combat::Gear>>,
    /// How long the dead player's body has been awaited, to fall from the
    /// pose it is drawn in. Back to 0 while it lives or once it fell.
    fall_wait: f32,
    /// The first person skeleton's camera node at rest (model space).
    pub(super) view_camera: Vec3,
    /// How that node is turned at rest.
    view_camera_turn: Quat,
    /// The eye, the way ahead and up of a killmove seen in first person
    /// ([`crate::player_body::pair_view`]). Set each frame. Not saved.
    pub(super) pair_view: Option<[Vec3; 3]>,
    /// How far the first person eye is off where it stands
    /// ([`crate::player_body::eye_drop`]): set each frame from the posed
    /// view model (and, sneaking, last frame's), 0 without one. Not saved.
    pub(super) eye_drop: f32,
    /// The eye is still coming up from a crouch
    /// ([`crate::player_body::standing_eye_drop`]).
    eye_rising: bool,
}

/// A body made and not yet drawn.
type Awaited = (
    Option<crate::combat::Gear>,
    Option<(f32, Arc<sky_render::ActorRecipe>)>,
);

/// What the view model needs read: the first person project and its
/// skeleton's camera node at rest.
type ViewModelAssets = Option<(Arc<sky_hkx::graph::Project>, Mat4)>;

/// The sound, spray and blood of each blow that landed: its impact
/// (`crate::impacts`) from what struck and what was struck, placed at
/// the wound: on the struck body as `drawn` poses it. Blood lands on the ground past the
/// target and on a wall behind it, on what `drawn` draws there; a
/// blow that bloodies the player splashes its screen
/// (`crate::screen_blood`). None for a blocked blow or one on an actor
/// that does not bleed.
#[allow(clippy::too_many_arguments)]
fn blow_effects<A: AudioOut>(
    blows: &[Landed],
    rt: &Runtime,
    impacts: &mut crate::impacts::Impacts,
    fx: &mut crate::hit_effects::HitEffects,
    screen: &mut crate::screen_blood::ScreenBlood,
    drawn: &mut dyn SceneSink,
    collision: Option<&CollisionWorld>,
    mut audio: Option<&mut GameAudio<A>>,
) {
    use crate::combat::BlowKind;
    use crate::hit_effects::{HitSpot, blood_surfaces, spray_point, wound};
    use crate::impacts::Striker;
    for &Landed { blow: b, from, to } in blows {
        if matches!(b.outcome, sky_runtime::actor_values::HitOutcome::Ignored) {
            continue;
        }
        // An item enchanted at play strikes and blocks as its base.
        let source = b.source.map(|f| rt.base_item(f));
        let striker = match (b.kind, source) {
            (BlowKind::Melee | BlowKind::Shot, Some(w)) => Striker::Weapon(w),
            (BlowKind::Melee, None) => Striker::Unarmed,
            (BlowKind::Bash, Some(w)) => Striker::Bash(w),
            _ => continue,
        };
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        let Some(impact) = impacts.blow(
            striker,
            rt.actor_race(b.attacker),
            rt.actor_race(b.target),
            b.blocked_with.map(|f| rt.base_item(f)),
        ) else {
            continue;
        };
        let key = if b.target == rt.player() {
            crate::player_body::PLAYER_KEY.to_owned()
        } else {
            crate::adapt::actor_key(b.target)
        };
        let (chest, out) = wound(from, to);
        // A shield is not the body: a blocked blow leaves it alone.
        let body = (!b.blocked)
            .then(|| drawn.actor_wound(&key, from, fx.stray()))
            .flatten();
        let at_wound = spray_point(chest, out, body.map(|w| w.point));
        if let (Some(a), Some(sound)) = (audio.as_deref_mut(), impact.sound) {
            a.play_at(sound, at_wound);
        }
        // Read off the frame (`HitEffects::start_loader`): a model not
        // read yet shows no spray this once.
        let spray = match &impact.model {
            Some(m) => fx.spray_of(m),
            None => Arc::from([]),
        };
        let decal = impact
            .decal
            .as_ref()
            .filter(|_| !b.blocked && rt.bleeds(b.target))
            .map(|d| {
                (
                    Arc::<str>::from(sky_render::decal::decal_key(
                        &d.diffuse,
                        d.normal.as_deref(),
                    )),
                    d.data,
                )
            });
        let surfaces = match collision {
            Some(c) if decal.is_some() => blood_surfaces(chest, out, c, &*drawn),
            _ => Vec::new(),
        };
        if b.attacker == rt.player() || b.target == rt.player() {
            eprintln!(
                "impact: {} ({} spray systems, {} blood decals)",
                impact.edid,
                spray.len(),
                if decal.is_some() { surfaces.len() } else { 0 }
            );
        }
        if let (Some(w), Some((model, data))) = (&body, &decal)
            && let Some(skeleton) = drawn.actor_skeleton(&key).map(str::to_owned)
        {
            let (id, size, spin) = fx.body_blood(&key, &skeleton, data);
            drawn.add_body_blood(id, &key, model, w, size, spin);
        }
        if decal.is_some() && b.target == rt.player() {
            screen.hit();
        }
        fx.spawn(&HitSpot {
            at: at_wound,
            normal: out,
            spray,
            decal,
            surfaces,
            duration: impact.data.duration,
        });
    }
}

impl<A: AudioOut> Session<A> {
    pub(super) fn start_ai(&mut self, physics: PhysicsData) {
        self.camera_settings = crate::view::CameraSettings::read(&self.world);
        if let Some(fov) = self.settings.fov.first_person {
            self.camera_settings.view_model_fov = fov;
        }
        if !self.ai_on {
            return;
        }
        let cfg = LiveConfig {
            ai: sky_ai::AiConfig {
                sleep: crate::ai::sleep_hours(&self.world),
                ..sky_ai::AiConfig::default()
            },
            capsule: physics.player(),
            ..LiveConfig::default()
        };
        // Blows' sprays are read off the frame, ahead of the first one.
        let vfs = Arc::clone(&self.vfs);
        self.hit_effects.start_loader(
            Arc::clone(&self.world),
            Arc::new(move |p: &str| vfs.read(p).ok().map(|b| b.into_owned())),
        );
        self.start_screen_blood();
        let assets = Some(crate::live::AiAssets::from_vfs(Arc::clone(&self.vfs)));
        match LiveAi::for_world(Arc::clone(&self.world), assets, cfg) {
            Ok(ai) => {
                if let Some(sc) = self.scripts.as_mut() {
                    ai.attach(&mut sc.host);
                }
                self.ai = Some(ai);
            }
            Err(e) => {
                eprintln!("ai: worker failed to start ({e}); running without the AI");
                self.ai_on = false;
            }
        }
    }

    /// The player's body and view model. While `paused` nothing is
    /// animated (the pose stays), but what a menu equips shows.
    pub(super) fn update_player_body(
        &mut self,
        (dt, real): (f32, f32),
        paused: bool,
        scene: &mut dyn SceneSink,
    ) {
        use crate::player_body::{
            PLAYER_KEY, PLAYER_REF, VIEW_MODEL_KEY, first_person_appearance, player_appearance,
        };
        use crate::player_graph::PlayerGraph;
        let creating = self.creating_character();
        let arms = self.player_controls().arms && !creating;
        let chosen = (self.scripts.as_mut())
            .and_then(|s| s.host.runtime_mut())
            .and_then(|rt| rt.chosen_look());
        let features = (self.scripts.as_mut())
            .and_then(|s| s.host.runtime_mut())
            .map_or_else(Features::default, |rt| rt.player_features());
        let Some(ai) = self.ai.as_mut() else {
            return;
        };
        // Another race or sex: its skeleton, behavior and models.
        if chosen != self.player_body.look {
            ai.driver.set_player_graph(None);
            ai.driver.set_view_graph(None);
            scene.retain_instances(&mut |k, _| k != PLAYER_KEY && k != VIEW_MODEL_KEY);
            self.player_body = PlayerBodyView {
                look: chosen,
                ..Default::default()
            };
        }
        // Another weight or head: the body is made again, the graph stays.
        if features != self.player_body.features {
            self.player_body.features = features.clone();
            self.player_body.stale = true;
            self.player_body.waiting = None;
            self.player_body.view_shown = None;
            scene.retain_instances(&mut |k, _| k != VIEW_MODEL_KEY);
            // The graph is told the new build whatever the view.
            if let Some(graph) = ai.driver.player_graph_mut()
                && let Some(a) = player_appearance(&self.world, None, chosen, &features)
            {
                graph.set_body_weight(a.weight);
            }
        }
        let (world, vfs, rig) = (&self.world, &self.vfs, &mut self.rig);
        let me = GlobalFormId::new(0, PLAYER_REF);
        // The player's turn, which follows the inventory, does not run.
        if paused && let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            ai.sync_player_gear(&**world, rt);
        }
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        // What the body and the view model are drawn from.
        let gear = ai
            .gear_of(me)
            .map(|g| rt.map_or_else(|| g.clone(), |rt| g.as_drawn(rt)));
        if ai.driver.player_graph().is_none() {
            let body = &mut self.player_body;
            match body.loading.as_ref().map(Receiver::try_recv) {
                Some(Ok(Some(project))) => {
                    eprintln!(
                        "player: plays {} ({} animations)",
                        project.character.behavior,
                        project.character.animations.len()
                    );
                    let mut graph = PlayerGraph::new(project);
                    let types = crate::physics::RaceSpeeds::read(world);
                    let base = rig.player().config().movement;
                    graph.set_state_speeds(types.states(graph.project(), base));
                    if let Some(w) = body.weight {
                        graph.set_body_weight(w);
                    }
                    ai.driver.set_player_graph(Some(graph));
                    body.loading = None;
                }
                Some(Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    eprintln!("player: its behavior project could not be read");
                    body.loading = None;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {}
                None if !body.tried => {
                    body.tried = true;
                    let appearance = player_appearance(world, gear.as_ref(), chosen, &features);
                    body.weight = appearance.as_ref().map(|a| a.weight);
                    match appearance.and_then(|a| a.behavior) {
                        Some(path) => {
                            let source = crate::animation::vfs_projects(Arc::clone(vfs));
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let _ = tx.send(source(&path));
                            });
                            body.loading = Some(rx);
                        }
                        None => eprintln!("player: no behavior project in its race"),
                    }
                }
                None => {}
            }
        }
        if ai.driver.view_graph().is_none() {
            let body = &mut self.player_body;
            match body.view_loading.as_ref().map(Receiver::try_recv) {
                Some(Ok(Some((project, camera)))) => {
                    eprintln!(
                        "player: first person plays {} ({} animations)",
                        project.character.behavior,
                        project.character.animations.len()
                    );
                    let (_, turn, at) = camera.to_scale_rotation_translation();
                    (body.view_camera, body.view_camera_turn) = (at, turn);
                    ai.driver
                        .set_view_graph(Some(PlayerGraph::first_person(project)));
                    body.view_loading = None;
                }
                Some(Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    eprintln!("player: the first person project could not be read");
                    body.view_loading = None;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {}
                None if !body.view_tried => {
                    body.view_tried = true;
                    let source = crate::animation::vfs_projects(Arc::clone(vfs));
                    let vfs = Arc::clone(vfs);
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let project = source(sky_world::actors::FIRST_PERSON_BEHAVIOR);
                        let camera = vfs
                            .read(sky_world::actors::FIRST_PERSON_SKELETON)
                            .ok()
                            .and_then(|b| sky_render::skin::Skeleton::from_nif_bytes(&b).ok())
                            .and_then(|s| s.bones.get(crate::player_body::CAMERA_NODE).copied())
                            .unwrap_or(Mat4::IDENTITY);
                        let _ = tx.send(project.map(|p| (p, camera)));
                    });
                    body.view_loading = Some(rx);
                }
                None => {}
            }
        }
        let ride = self.ride_pose(GlobalFormId::new(0, PLAYER_REF));
        // On furniture: on its marker, facing its heading.
        let (feet, yaw) = match self.furniture.seated {
            Some(s) => (s.marker.at, s.marker.yaw),
            None => (self.camera.position - Vec3::Z * EYE_HEIGHT, self.camera.yaw),
        };
        let yaw = yaw + self.race_menu_turn();
        // On a vehicle: where it is, facing its way.
        let (feet, yaw) = ride.map_or((feet, yaw), |m| {
            let ahead = m.transform_vector3(Vec3::Y);
            (m.w_axis.truncate(), ahead.y.atan2(ahead.x))
        });
        // Before the graph moves on: what is drawn is how it died.
        self.fall_dead_player(dt, gear.as_ref(), (feet, yaw), scene);
        let death_view = self.death_view();
        let walking = self.rig.mode() == Mode::Walk;
        // Character creation shows the new body standing.
        if (!paused || creating) && self.rig.fallen().is_none() {
            self.animate_player_body(dt, gear.as_ref(), feet, yaw);
        }
        // Only now that the graphs heard the frame: where getting onto
        // furniture has the body (a rider's vehicle has it), whether the
        // player still gets up, and where its clip has it.
        if ride.is_some() {
            self.furniture.getting_on = None;
        }
        let (feet, yaw) = self
            .get_on(dt, !paused || creating)
            .map_or((feet, yaw), |(at, yaw)| (at, yaw + self.race_menu_turn()));
        let (feet, yaw) = self.rise().unwrap_or((feet, yaw));
        self.aim_bone_view(feet, yaw);
        // Here, with the body drawn below of the same frame: after the
        // player's graphs have taken the pair (they say which moves only a
        // camera from outside can film).
        if !paused {
            self.update_killcam(real, &*scene);
        }
        let world = &self.world;
        // A first person player's body may still have its models to load:
        // the killmove's camera waits for them.
        let body_in = !self.killcam.wants_view() || scene.has_actor(PLAYER_KEY) || {
            let made = (self.player_body.waiting.take())
                .filter(|w| w.0 == gear)
                .map_or_else(
                    || {
                        let a = player_appearance(world, gear.as_ref(), chosen, &features);
                        a.map(|a| {
                            let r = crate::player_body::player_recipe(&a, gear.as_ref());
                            (a.height, Arc::new(r))
                        })
                    },
                    |w| w.1,
                );
            let ready = made.as_ref().is_none_or(|m| scene.actor_ready(&m.1));
            self.player_body.waiting = Some((gear.clone(), made));
            ready
        };
        self.killcam.body_in(body_in);
        let Some(ai) = self.ai.as_mut() else {
            return;
        };
        let ranged = gear.as_ref().is_some_and(|g| g.ranged.is_some());
        let drawn_hand = self.turn.drawn().then_some(u8::from(ranged));
        // Third person: the body where the player stands. On furniture
        // the body is shown whatever the view.
        // The free camera sees the body too.
        let free = self.play.free_camera.is_some();
        let third = self.view.third_person
            || death_view
            || self.furniture.busy()
            || creating
            || free
            || self.killcam.takes_view();
        // Seen from its own head, the body would fill the view.
        let inside = self.furniture.busy() && self.furniture.first_person && !free;
        let show = third && !inside && walking && ai.driver.player_graph().is_some();
        // Its height still scales the head's place, a load on the block
        // included.
        // Once a seat: broken data is not read again every frame.
        if inside && self.player_body.scale <= 0.0 && !self.furniture.height_asked {
            self.furniture.height_asked = true;
            let made = player_appearance(world, gear.as_ref(), chosen, &features);
            self.player_body.scale = made.map_or(0.0, |a| a.height);
        }
        // TODO(unverified): the original shows the body from a seat in first
        // person too; its head would fill the view here.
        if show {
            let place = |scale: f32| {
                ride.map_or_else(
                    || crate::ai::actor_matrix(feet, yaw, scale),
                    |m| m * glam::Mat4::from_scale(Vec3::splat(scale)),
                )
            };
            let present = scene.has_actor(PLAYER_KEY);
            if self.player_body.shown.as_ref() != Some(&gear) || !present || self.player_body.stale
            {
                // Made once while its models load, not each frame.
                let made = (self.player_body.waiting.take())
                    .filter(|w| w.0 == gear)
                    .map_or_else(
                        || {
                            let a = player_appearance(world, gear.as_ref(), chosen, &features);
                            a.map(|a| {
                                let r = crate::player_body::player_recipe(&a, gear.as_ref());
                                (a.height, Arc::new(r))
                            })
                        },
                        |w| w.1,
                    );
                // The old body stays until the new one's models are in.
                let wait = self.player_body.stale
                    && present
                    && made.as_ref().is_some_and(|m| !scene.actor_ready(&m.1));
                if wait {
                    self.player_body.waiting = Some((gear.clone(), made));
                } else {
                    scene.retain_instances(&mut |k, _| k != PLAYER_KEY);
                    if let Some((height, recipe)) = made {
                        self.player_body.scale = height;
                        scene.add_instances(vec![Instance {
                            model: PLAYER_KEY.to_owned(),
                            transform: place(height),
                            actor: Some(recipe),
                            emittance: None,
                            alternate: None,
                            water: None,
                            still: false,
                        }]);
                    }
                    self.player_body.shown = Some(gear.clone());
                    self.player_body.stale = false;
                }
            }
            let mix = ai.driver.player_graph().map(PlayerGraph::mix);
            scene.set_actor_motion(PLAYER_KEY, place(self.player_body.scale), mix);
            scene.set_actor_weapon_drawn(PLAYER_KEY, drawn_hand);
        } else if self.player_body.shown.take().is_some() {
            scene.retain_instances(&mut |k, _| k != PLAYER_KEY);
        }
        // First person: the view model on the eye (not while seated: the
        // game turns to the third-person body then).
        let first = arms && !third && walking && ai.driver.view_graph().is_some();
        // The camera node as the clip playing has it (as at rest until the
        // view model is posed).
        let node = first
            .then(|| scene.actor_node(VIEW_MODEL_KEY, crate::player_body::CAMERA_NODE))
            .flatten();
        let posed = node.map(|m| m.w_axis.truncate()).filter(|p| p.is_finite());
        let rest = self.player_body.view_camera;
        let before = self.player_body.eye_drop;
        let dt = if paused { 0.0 } else { dt };
        let rising = &mut self.player_body.eye_rising;
        self.player_body.eye_drop = match posed {
            Some(p) if self.sneaking => {
                *rising = true;
                crate::player_body::sneaking_eye_drop(p.z, before, rest.z, dt)
            }
            Some(p) => crate::player_body::standing_eye_drop(p.z, before, rising, rest.z, dt),
            None => {
                *rising = false;
                0.0
            }
        };
        let rest_turn = self.player_body.view_camera_turn;
        let pair = node.filter(|_| self.killcam.in_pair()).and_then(|node| {
            let look = (yaw, self.camera.pitch);
            let rest = (rest, rest_turn);
            crate::player_body::pair_view(self.camera.position, look, rest, node)
        });
        self.player_body.pair_view = pair.map(|(_, mut seen)| {
            // The clip's travel does not carry the eye into a wall.
            let eye = self.camera.position;
            if let Some((way, far)) = (seen[0] - eye)
                .try_normalize()
                .map(|way| (way, seen[0].distance(eye)))
                && let Some(hit) = self.rig.world.camera_ray(eye, way, far)
            {
                seen[0] = eye + way * (hit - crate::killcam::WALL_GAP).clamp(0.0, far);
            }
            seen
        });
        if first {
            let camera = posed.unwrap_or(rest);
            let place = pair.map(|p| p.0).unwrap_or_else(|| {
                crate::player_body::view_model_matrix(
                    self.camera.position + Vec3::Z * self.player_body.eye_drop,
                    yaw,
                    self.camera.pitch,
                    camera,
                )
            });
            if self.player_body.view_shown.as_ref() != Some(&gear)
                || !scene.has_actor(VIEW_MODEL_KEY)
            {
                scene.retain_instances(&mut |k, _| k != VIEW_MODEL_KEY);
                if let Some(a) = first_person_appearance(world, gear.as_ref(), chosen, &features) {
                    eprintln!(
                        "player: first person view model: {}",
                        a.parts
                            .iter()
                            .map(|p| p.model.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    scene.add_instances(vec![Instance {
                        model: VIEW_MODEL_KEY.to_owned(),
                        transform: place,
                        actor: Some(Arc::new(sky_render::ActorRecipe {
                            view_model: true,
                            ..crate::player_body::player_recipe(&a, gear.as_ref())
                        })),
                        emittance: None,
                        alternate: None,
                        water: None,
                        still: false,
                    }]);
                }
                self.player_body.view_shown = Some(gear.clone());
            }
            let mix = ai.driver.view_graph().map(PlayerGraph::mix);
            scene.set_actor_motion(VIEW_MODEL_KEY, place, mix);
            scene.set_actor_weapon_drawn(VIEW_MODEL_KEY, drawn_hand);
        } else if self.player_body.view_shown.take().is_some() {
            scene.retain_instances(&mut |k, _| k != VIEW_MODEL_KEY);
        }
    }

    /// Whether the player is dead and its body its own: not while the
    /// killmove it dies by still holds it.
    pub(super) fn death_view(&self) -> bool {
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        self.turn.is_dead()
            && self.rig.mode() == Mode::Walk
            && !self
                .ai
                .as_ref()
                .is_some_and(|ai| ai.driver.combat.in_pair(me))
    }

    /// The dead player falls as a dead actor does, from the pose its body
    /// is drawn in; alive again (a load), or moved from where it fell, it
    /// stands, to fall again where it now is once the collision there is
    /// in. A body not drawn yet (it died in first person) is awaited for
    /// [`FALL_WAIT`], then falls from the skeleton's rest pose.
    fn fall_dead_player(
        &mut self,
        dt: f32,
        gear: Option<&Gear>,
        (feet, yaw): (Vec3, f32),
        scene: &mut dyn SceneSink,
    ) {
        use crate::player_body::{PLAYER_KEY, player_appearance, player_recipe};
        let feet_now = self.rig.player().feet();
        let moved = self.rig.fallen().is_some_and(|at| at != feet_now);
        if !self.turn.is_dead() || moved {
            self.rig.stand(scene);
            self.player_body.fall_wait = 0.0;
        }
        if !self.death_view() || self.rig.fallen().is_some() {
            return;
        }
        // Just moved, the scene's pose is still of the place left behind;
        // and no floor holds a body before the collision there is in.
        if moved || self.rig.is_held() {
            return;
        }
        let pose = scene
            .has_actor(PLAYER_KEY)
            .then(|| scene.actor_pose(PLAYER_KEY))
            .flatten();
        if pose.is_none() && self.player_body.fall_wait < FALL_WAIT {
            self.player_body.fall_wait += dt.max(0.0);
            return;
        }
        let Some(a) = player_appearance(
            &self.world,
            gear,
            self.player_body.look,
            &self.player_body.features,
        ) else {
            return;
        };
        let skeleton = player_recipe(&a, gear).skeleton;
        let xf = crate::ai::actor_matrix(feet, yaw, a.height);
        let at = |name: &str| pose.as_ref().and_then(|p| p.get(name));
        self.rig.fall(&skeleton, xf, &at);
        self.player_body.fall_wait = 0.0;
    }

    /// Where the player sees from: its eye (`camera`, which the feet are
    /// taken from), lowered as the first person view model has it (in a
    /// crouch). What is drawn before the eye, aimed and activated is from
    /// here.
    pub(super) fn drawn_eye(&self) -> Vec3 {
        self.camera.position + Vec3::Z * self.player_body.eye_drop
    }

    /// The player's graphs hear the frame and move it: the capsule is
    /// shoved by the clips, the seat follows.
    fn animate_player_body(&mut self, dt: f32, gear: Option<&Gear>, feet: Vec3, yaw: f32) {
        use crate::player_body::hands;
        use crate::player_graph::PlayerFrame;
        // Character creation shows the player standing.
        let creating = self.creating_character();
        let Some(ai) = self.ai.as_mut() else {
            return;
        };
        let rig = &mut self.rig;
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let walking = rig.mode() == Mode::Walk;
        // Getting up, the exit clip moves it: it does not walk.
        let held = self.furniture.busy() || ai.driver.ride_pose(me).is_some();
        let swimming = rig.swimming() && !held;
        let speed = match self.player_body.last_feet.replace(feet) {
            // A dive moves the swimmer too.
            Some(l) if dt > 0.0 && swimming => (feet - l).length() / dt,
            // A dash is the shout's clip, not a run.
            _ if rig.player().dashing() => 0.0,
            Some(l) if dt > 0.0 && walking && !held => (feet - l).truncate().length() / dt,
            _ => 0.0,
        };
        let ranged = gear.is_some_and(|g| g.ranged.is_some());
        // A spell in a hand (equipped, or being cast) raises the magic
        // hands, not the fists.
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let spells = [HAND_RIGHT, HAND_LEFT].map(|h| {
            ai.player_casting(h).is_some()
                || rt.is_some_and(|rt| rt.equipped_spell(me, h).is_some())
        });
        let torch = rt.is_some_and(|rt| rt.equipped_item_type(rt.player(), HAND_LEFT) == 11);
        let frame = PlayerFrame {
            feet,
            yaw,
            speed,
            // Held on furniture the capsule does not rest on anything:
            // it is no fall.
            grounded: rig.player().grounded()
                || rig.player().dashing()
                || !walking
                || held
                || creating
                || swimming,
            sprinting: self.play.sprinting,
            swimming,
            sneaking: self.sneaking,
            drawn: (self.turn.drawn()).then(|| hands(gear, ranged, spells).with_torch(torch)),
            pose: self.furniture.seated.map(|s| s.pose),
            // The driver's: it holds the fight.
            casting: Default::default(),
        };
        let step = ai
            .driver
            .animate_player(&frame, dt, GlobalFormId::new(0, PLAYER_BASE));
        if step.at.truncate().length_squared() > 1e-6 {
            let to_world = glam::Quat::from_rotation_z(yaw - std::f32::consts::FRAC_PI_2);
            rig.shove(to_world * step.at);
        }
        if let Some(s) = self.furniture.seated.as_mut()
            && let Some(marker) = ai.driver.player_hold_height(s.seat, self.player_body.scale)
        {
            s.marker = marker;
        }
    }

    /// One frame of the actors' AI: the shown cells' actors move in the
    /// scene, the runtime follows them.
    pub(super) fn update_ai(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        // What scripts ask of the player's sight is the camera's.
        let camera = self.view_camera();
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let (world, travel) = (&self.world, &self.travel);
        let here = travel.current();
        let cells: Vec<(GlobalFormId, CellKey)> = match (here, travel.exterior()) {
            (SpaceKey::Interior(c), _) => vec![(c, CellKey::Interior)],
            (SpaceKey::Exterior(ws), Some(ext)) => ext
                .loaded_grids()
                .into_iter()
                .filter_map(|(x, y)| Some((world.exterior_id(ws, x, y)?, CellKey::Grid((x, y)))))
                .collect(),
            (SpaceKey::Exterior(_), None) => Vec::new(),
        };
        let days = sc.host.game_days().unwrap_or_else(|| {
            (f64::from(self.clock.hour) + self.clock.game_seconds / 3600.0) / 24.0
        });
        let ext = travel.exterior();
        let ready = |p: Vec3| ext.is_none_or(|e| e.ready_around(p, 0));
        let player = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let forward = self.camera.forward();
        let eye = self.camera.position + Vec3::Z * self.player_body.eye_drop;
        crate::combat::player_turn::aim(
            &mut ai.driver,
            self.difficulty,
            eye,
            forward,
            matches!(here, SpaceKey::Exterior(_)),
            (days.fract() * 24.0) as f32,
            self.torch || self.play.torch.flame.light.is_some(),
        );
        if let Some(r) = self.act_target.fly
            && self.act_target.fight
            && ai.driver.ai.actor(r).is_some()
        {
            // `--fly-fight`: it fights the player, and its fight flies it.
            let me = sc.host.runtime().map(|rt| rt.player());
            if let Some(me) = me {
                ai.driver.combat.start(r, me);
                self.act_target.fly = None;
            }
        } else if let Some(r) = self.act_target.fly
            && let Some(feet) = ai.driver.ai.actor(r).map(|a| a.feet())
        {
            // `--fly-actor`: a circle over where it stands.
            let order = sky_ai::flight::Order::Circle {
                centre: feet + Vec3::new(0.0, 0.0, 1600.0),
                radius: 3000.0,
                clockwise: false,
            };
            if ai.driver.fly(r, order) {
                self.act_target.fly = None;
            }
        }
        let drive = sc.host.runtime().and_then(|rt| {
            let me = rt.player();
            let free = rt.player_controls().ai_driven
                && rt.vehicle_of(me).is_none()
                && !self.furniture.busy()
                && self.rig.mode() == Mode::Walk;
            (free && !self.turn.is_dead()).then(|| ActorSpec {
                reference: me,
                packages: Vec::new(),
                feet: player,
                yaw: self.camera.yaw,
                editor_cell: None,
                cell: None,
                capsule: *self.rig.player().config(),
                modes: Default::default(),
            })
        });
        ai.driver.drive_player(drive);
        ai.driver.look_from(crate::sight::Eye {
            position: camera.position,
            forward: camera.forward(),
            fov_y: camera.fov_y,
        });
        let stats = ai.update(LiveFrame {
            world,
            host: Some(&mut sc.host),
            scene,
            collision: Some(&mut self.rig.world),
            here: Some(here),
            cells: &cells,
            player,
            view: self.camera.forward(),
            dt,
            time: GameTime::from_days_since_start(days),
            ground_ready: &ready,
        });
        self.ai_perf.add(&stats);
        let walking = stats.tick.walking;
        frame_parts::add(Part::Walking, walking);
        frame_parts::add(Part::Ai, stats.time.saturating_sub(walking));
        // The walk moves the player; the view turns with the body and
        // the look stays free.
        if !self.travel.is_waiting()
            && let Some((mut feet, turn)) = ai.driver.player_walked()
        {
            let above = feet + Vec3::Z * 64.0;
            if let Some(z) = self.rig.world.still_ground_below(above, 256.0) {
                feet.z = z;
            }
            self.rig.stand_at(feet);
            self.camera.position = feet + Vec3::Z * EYE_HEIGHT;
            self.camera.yaw += turn;
            ai.driver.player_put(feet);
        }
        self.package_furniture(dt);
        self.tell_player_seat();
        let bench = self.furniture.in_use();
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        ai.driver.player_bench = bench;
        let (world, here) = (&self.world, self.travel.current());
        let Some(rt) = sc.host.runtime_mut() else {
            self.play.acts.clear();
            return;
        };
        // Death ends the driving.
        if self.turn.is_dead() {
            rt.edit_controls(|c| c.ai_driven = false);
        }
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let seated = self.furniture.busy() || ai.driver.ride_pose(me).is_some();
        self.turn.set_seated(seated);
        if self.furniture.busy() {
            self.play
                .acts
                .retain(|&a| crate::player_furniture::allowed_on_furniture(a));
        }
        // The player's turn: its acts, the blows that landed, its death
        // and the law. What came of it is shown below.
        let o = {
            let rig = &self.rig;
            let corpses = |id| rig.corpse_at(id);
            crate::combat::player_turn::player_turn(
                std::mem::take(&mut self.play.acts),
                &mut crate::combat::player_turn::CombatFrame {
                    turn: &mut self.turn,
                    driver: &mut ai.driver,
                    rt: &mut *rt,
                    world,
                    collision: Some(&rig.world),
                    corpse_at: &corpses,
                    dt,
                    feet: player,
                    eye,
                    forward,
                    cell: match here {
                        SpaceKey::Interior(c) => Some(c),
                        SpaceKey::Exterior(_) => None,
                    },
                    asleep: self
                        .furniture
                        .seated
                        .is_some_and(|s| s.pose.0 == sky_ai::furniture::MarkerUse::Sleep),
                    meet_ref: self.act_target.actor,
                    meet_distance: self.act_target.distance,
                },
            )
        };
        // The explosions of this frame: seen and heard where they went off.
        for b in ai.driver.combat.take_went_off() {
            if b.draw {
                let at = (b.expl, b.at);
                ai.spell_fx
                    .blast(world, &mut ai.spell_art, at, ai.clock, scene);
            }
            if let Some(a) = self.audio.as_mut() {
                for sound in b.sounds.into_iter().flatten() {
                    a.play_at(sound, b.at);
                }
            }
        }
        let rt = &*rt;
        if let Some(v) = o.knock {
            self.rig.knock(v);
        }
        if o.halts_input() {
            self.rig.end_dash();
        } else if let Some(d) = o.dash
            // Not out of a seat or a saddle, which hold the player.
            && !self.furniture.busy()
            && self.furniture.seated.is_none()
            && ai.driver.ride_pose(rt.player()).is_none()
            && let Some(graph) = ai.driver.player_graph()
        {
            let curve = crate::combat::shout::sprint_curve(graph.project(), d.words);
            self.rig.dash(d.dir, &curve);
        }
        // The lights of spells.
        self.spell_lights.clear();
        let light = |position: Vec3, (color, radius): (Vec3, f32)| PointLight {
            position,
            color,
            radius,
            falloff: 1.0,
            flicker: None,
            emittance: None,
        };
        for l in &o.spell_lights {
            let lit = l.light.and_then(|id| ai.spell_art.light(world, id));
            // At the hand its art is on, else before the camera.
            let at = l
                .hand
                .and_then(|h| ai.spell_fx.player_hands[h.min(1)])
                .unwrap_or(l.position);
            self.spell_lights
                .push(light(at, lit.unwrap_or(SPELL_LIGHT)));
        }
        // Explosions light where they go off.
        for e in ai.spell_fx.explosions() {
            if self.spell_lights.len() >= 12 {
                break;
            }
            if let Some(lit) = e.light.and_then(|l| ai.spell_art.light(world, l)) {
                self.spell_lights.push(light(e.at, lit));
            }
        }
        if o.magelight {
            self.spell_lights
                .push(light(self.camera.position + Vec3::Z * 40.0, MAGELIGHT));
        }
        if o.halts_input() {
            self.input = MoveInput::default();
            self.play.auto_move = false;
        }
        if o.died {
            // A body leaves its chair.
            self.furniture.forget();
            ai.driver.player_leave_seat(rt.player());
        }
        // The blows: their sprays and blood, and the push a killing one
        // gives its corpse.
        {
            let impacts = self
                .impacts
                .get_or_insert_with(|| crate::impacts::Impacts::new(Arc::clone(world)));
            blow_effects(
                &o.landed,
                rt,
                impacts,
                &mut self.hit_effects,
                &mut self.screen_blood.blood,
                scene,
                Some(&self.rig.world),
                self.audio.as_mut(),
            );
            // The player's critical hits are said: `sCriticalStrike` and
            // who was struck. TODO(unverified): that the original says
            // it at each one, and in this form.
            for b in o.landed.iter().map(|l| &l.blow) {
                if !(b.critical && b.attacker == rt.player() && b.target != b.attacker) {
                    continue;
                }
                let Some(names) = self.names.as_ref() else {
                    break;
                };
                let words = self.critical_words.get_or_insert_with(|| {
                    let text = names.setting_texts(world, &["sCriticalStrike"]);
                    text.into_iter().flatten().next().unwrap_or_default().into()
                });
                let name =
                    (rt.base_of(b.target)).and_then(|base| names.name_of(world, base, b.target));
                if let (Some(name), Some(ui)) = (name, self.ui.as_mut())
                    && !words.is_empty()
                {
                    ui.notify(&format!("{words} {name}"));
                }
            }
            if let Some(r) = self.recording.as_mut() {
                let me = rt.player();
                for l in &o.landed {
                    let b = &l.blow;
                    // A stream lands a little every frame.
                    if (b.attacker == me || b.target == me)
                        && !(b.kind == crate::combat::BlowKind::Spell && b.damage < 2.0)
                    {
                        r.note(format!(
                            "hit: {:08x} struck {:08x} for {:.0}: {:?}",
                            b.attacker.local_id(),
                            b.target.local_id(),
                            b.damage,
                            b.outcome
                        ));
                    }
                }
            }
        }
        if !o.world_blows.is_empty() {
            let impacts = self
                .impacts
                .get_or_insert_with(|| crate::impacts::Impacts::new(Arc::clone(world)));
            let worldspace = match self.travel.current() {
                SpaceKey::Exterior(ws) => Some(ws),
                SpaceKey::Interior(_) => None,
            };
            super::world_blows::world_blow_effects(
                &o.world_blows,
                rt,
                impacts,
                &mut self.hit_effects,
                &mut self.rig.world,
                worldspace,
                self.audio.as_mut(),
            );
        }
        for &(victim, push, at) in &o.kill_pushes {
            self.rig.push_corpse(victim, push, at);
        }
        // The sprays fly and fall; the blood stays a while.
        self.hit_effects.update(dt);
        self.hit_effects.keep_bodies(&*scene);
        for key in self.hit_effects.take_gone() {
            scene.remove_moving(key);
            scene.remove_body_blood(key);
        }
        let right = self.camera.right();
        let up = right.cross(self.camera.forward());
        for (key, model, m) in self.hit_effects.draws(right, up) {
            scene.set_moving(key, &model, m);
        }
        self.play.reload_after_death |= o.reload_after_death;
        // The acts that are the viewer's own.
        for act in o.viewer_acts {
            match act {
                Act::Torch => self.torch = !self.torch,
                Act::Walk => {
                    self.walk_toggle = !self.walk_toggle;
                    eprintln!("gait: {}", if self.walk_toggle { "walk" } else { "run" });
                }
                Act::Forward | Act::Sprint => {
                    self.input.forward = true;
                    self.input.fast = act == Act::Sprint;
                }
                Act::Stop => {
                    self.input.forward = false;
                    self.input.back = false;
                    self.input.left = false;
                    self.input.right = false;
                    self.input.fast = false;
                }
                Act::Jump => self.play.jump = true,
                // Not while furniture has the view, so that the one from
                // before it is there again. TODO(unverified): that the
                // original takes no view key or wheel then.
                Act::View if !self.view_taken() => {
                    self.view.toggle();
                    self.log_view();
                }
                _ => {}
            }
        }
        // The acts that put the player somewhere.
        for m in o.camera {
            if let Some(feet) = m.teleport {
                self.rig.teleport(feet);
            }
            if let Some(eye) = m.eye {
                self.camera.position = eye;
            }
            self.camera.yaw = m.yaw;
            self.camera.pitch = m.pitch;
        }
        self.sneaking = o.sneaking;
        // The law: a guard asks for the arrest, the jail, the bounty
        // notices.
        self.play.talk_request = self.play.talk_request.or(o.talk);
        if let Some(t) = o.jail {
            self.play.teleport = Some((t, Instant::now()));
        }
        if let Some(r) = o.released {
            self.play.released = Some(r);
        }
        let fresh = o.notices;
        // "5 bounty added to Whiterun": the faction's name, not its editor
        // id (#142), so not before the string tables are read (#145).
        let loading = self.pending_names.is_some();
        let mut ready = Vec::new();
        for n in fresh.into_iter().map(Some).chain([None]) {
            ready.extend(self.play.held_notices.offer(n, loading));
        }
        for n in ready {
            let faction = self.names.as_ref().and_then(|x| x.full(world, n.faction()));
            let text = self.crime_texts.text(&n, faction.as_deref());
            match self.ui.as_mut() {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{Blow, BlowKind};
    use crate::sink::RecordingScene;
    use sky_render::body::ActorWound;

    /// The blow's effects ask the scene where the body is and put the
    /// blood there; a blocked blow leaves the body alone.
    #[test]
    #[ignore = "needs SKYRIM_DATA"]
    fn a_blow_bloodies_the_body_where_the_scene_finds_it() {
        let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
            return;
        };
        let setup =
            crate::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
        let rt = Runtime::new(
            setup.world.clone(),
            sky_papyrus::MemorySource::default(),
            sky_papyrus::MemoryLog::default(),
        );
        let mut impacts = crate::impacts::Impacts::new(setup.world.clone());
        let mut fx = crate::hit_effects::HitEffects::default();
        let mut screen = crate::screen_blood::ScreenBlood::default();
        let key = crate::player_body::PLAYER_KEY;
        let wound = ActorWound {
            point: Vec3::Z * 80.0,
            normal: Vec3::X,
            bind_point: Vec3::Z * 80.0,
            bind_normal: Vec3::X,
        };
        let mut scene = RecordingScene {
            wound: Some(wound),
            ..RecordingScene::default()
        };
        scene.skeletons.insert(key.to_owned(), "skeleton".into());
        let mut strike = |blocked: bool, scene: &mut RecordingScene| {
            let blow = Blow {
                attacker: rt.player(),
                target: rt.player(),
                raw: 1.0,
                damage: 1.0,
                power: false,
                blocked,
                kind: BlowKind::Melee,
                outcome: sky_runtime::actor_values::HitOutcome::Damaged(50.0),
                sneak: 1.0,
                critical: false,
                source: Some(GlobalFormId::new(0, 0x12EB7)),
                blocked_with: None,
                at: None,
            };
            let from = Some(Vec3::X * 100.0);
            let to = Some(Vec3::ZERO);
            blow_effects::<sky_audio::Engine>(
                &[Landed { blow, from, to }],
                &rt,
                &mut impacts,
                &mut fx,
                &mut screen,
                scene,
                None,
                None,
            );
        };
        strike(true, &mut scene);
        assert!(scene.wounds.borrow().is_empty() && scene.body_blood.is_empty());
        strike(false, &mut scene);
        assert_eq!(*scene.wounds.borrow(), [(key.to_owned(), Vec3::X * 100.0)]);
        assert_eq!(scene.body_blood.values().collect::<Vec<_>>(), [key]);
        assert_eq!(fx.body_count(), 1);
    }
}
