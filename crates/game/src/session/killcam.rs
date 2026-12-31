//! The player's killmove as the session holds it: the camera of
//! [`crate::killcam`] filming it, whether the player kills or is killed,
//! and the player standing where one of its own began.
//!
//! None of it is saved: a killmove is not ([`crate::combat::Combat::loaded`]).
//! It goes with the pair's break, a loading screen, another space, a load
//! and the player's death (the killmove it dies by is filmed on); a menu, the console and a save give the view
//! back and leave the pair playing.

use glam::Vec3;
use sky_conditions::Subjects;
use sky_loadorder::GlobalFormId;
use sky_render::FlyCamera;
use sky_vfs::Vfs;
use sky_world::World;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::adapt::actor_key;
use crate::audio::{AudioOut, Rng};
use crate::combat::killmove::{PAIR_SLACK, align};
use crate::killcam::{CameraQueries, CameraTree, Playback, Stand, TORSO_TARGET};
use crate::player_body::PLAYER_KEY;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;

/// A pair whose clip has not left this long after the blow is over all the
/// same (the werewolf's and others' states are not left by themselves).
const LINGER: f32 = 20.0;

pub(super) struct KillCamera {
    tree: CameraTree,
    rng: Rng,
    pair: Option<Pair>,
    /// The path the console asked for, for the next pair alone.
    forced: Option<String>,
    /// The player's body is still loading: the view waits for it.
    bodiless: bool,
}

struct Pair {
    killer: GlobalFormId,
    victim: GlobalFormId,
    /// The player is the victim.
    on_me: bool,
    /// Feet and yaw of the two, where the pair began.
    killer_at: (Vec3, f32),
    victim_at: (Vec3, f32),
    /// The posed torsos of the two, killer's first, as last drawn.
    torsos: [Option<Vec3>; 2],
    /// The paired clip's animation in the player's graph.
    clip: Option<u32>,
    space: SpaceKey,
    /// When the blow lands, and how far the pair has come.
    kill_at: f32,
    timer: f32,
    /// Seconds since the blow landed.
    since: Option<f32>,
    camera: Option<Playback>,
    /// Something else moved the player: it is let go.
    moved: bool,
}

/// Further than this from where its killmove began, the player was moved
/// by something else (a script's `MoveTo`), not by its own walking.
const MOVED: f32 = 64.0;

impl KillCamera {
    pub(super) fn read(world: &World<'_>, vfs: &Vfs) -> KillCamera {
        KillCamera {
            tree: CameraTree::read(world, vfs),
            rng: Rng::new(0x6361_6D73),
            pair: None,
            forced: None,
            bodiless: false,
        }
    }

    /// The speed the game runs at.
    pub(super) fn rate(&self) -> f32 {
        let camera = self.pair.as_ref().and_then(|p| p.camera.as_ref());
        camera.map_or(1.0, Playback::rate)
    }

    /// A trip moved the player (a script's `MoveTo`, however short): it
    /// is let go.
    pub(super) fn let_go(&mut self) {
        if let Some(p) = &mut self.pair {
            (p.moved, p.camera) = (true, None);
        }
    }

    /// Whether the player is in a killmove's pair, filmed or not.
    pub(super) fn in_pair(&self) -> bool {
        self.pair.as_ref().is_some_and(|p| !p.moved)
    }

    /// Gives the view back; the pair goes on.
    pub(super) fn drop_view(&mut self) {
        if let Some(p) = &mut self.pair {
            p.camera = None;
        }
    }

    /// Whether the console may name `path`.
    pub(super) fn has_path(&self, path: &str) -> bool {
        self.tree.path(path).is_some()
    }

    /// The console's, once its pair has started: it is filmed by `path`,
    /// else as the tree picks.
    pub(super) fn force(&mut self, path: Option<&str>) {
        self.forced = path.map(str::to_owned);
    }

    pub(super) fn forget(&mut self) {
        self.forced = None;
        self.pair = None;
    }

    /// Feet and yaw the player is held at while it kills.
    pub(super) fn held(&self) -> Option<(Vec3, f32)> {
        let pair = self.pair.as_ref().filter(|p| !p.moved && !p.on_me);
        pair.map(|p| p.killer_at)
    }

    /// The camera that stands somewhere of its own, if a shot has one.
    fn filming(&self) -> Option<&Playback> {
        let camera = self.pair.as_ref().and_then(|p| p.camera.as_ref());
        camera.filter(|c| c.takes_view())
    }

    /// Whether the shot puts the camera outside, body or not.
    pub(super) fn wants_view(&self) -> bool {
        self.filming().is_some()
    }

    /// Whether the player's body can be drawn this frame.
    pub(super) fn body_in(&mut self, ready: bool) {
        self.bodiless = !ready;
    }

    /// Whether the camera stands somewhere of its own this frame.
    pub(super) fn takes_view(&self) -> bool {
        !self.bodiless && self.wants_view()
    }
}

impl<A: AudioOut> Session<A> {
    /// The camera shot filming the player's killmove.
    pub fn killcam_shot(&self) -> Option<&str> {
        let camera = self.killcam.pair.as_ref()?.camera.as_ref()?;
        Some(&camera.shot().name)
    }

    /// Where the camera of the killmove stands, if it has the view.
    pub(super) fn killcam_view(&self) -> Option<FlyCamera> {
        let pair = self.killcam.pair.as_ref()?;
        let camera = self.killcam.filming().filter(|_| !self.killcam.bodiless)?;
        let ray = |from, dir, max| self.rig.world.camera_ray(from, dir, max);
        let stand = |(feet, yaw): (Vec3, f32), torso| Stand { feet, yaw, torso };
        let [killer, victim] = pair.torsos;
        let (position, look) = camera.view(
            stand(pair.killer_at, killer),
            stand(pair.victim_at, victim),
            &ray,
        )?;
        let mut view = FlyCamera {
            position,
            fov_y: camera.fov_y().unwrap_or(self.camera.fov_y),
            ..self.camera
        };
        view.aim(look - position, Vec3::Z);
        Some(view)
    }

    /// Follows the player's killmove, `dt` real seconds on: a new one is
    /// given its shots.
    pub(super) fn update_killcam(&mut self, dt: f32, scene: &dyn SceneSink) {
        let here = self.travel.current();
        // The killmove the player dies by is filmed past its death.
        let on_me = self.killcam.pair.as_ref().is_some_and(|p| p.on_me);
        let gone = self.loading.up || (self.turn.is_dead() && !on_me);
        let Some(ai) = self.ai.as_ref().filter(|_| !gone) else {
            return self.killcam.forget();
        };
        let Some(rt) = self.scripts.as_ref().and_then(|s| s.host.runtime()) else {
            return self.killcam.forget();
        };
        let me = rt.player();
        // The torso of `who` as it was last drawn.
        let drawn = |who: GlobalFormId| {
            let key = match who == me {
                true => PLAYER_KEY.to_owned(),
                false => actor_key(who),
            };
            let posed = scene.actor_node_world(&key, TORSO_TARGET);
            posed.map(|m| m.w_axis.truncate()).filter(|p| p.is_finite())
        };
        let moves = ai.driver.combat.killmoves();
        let running = (moves.iter().find(|k| k.attacker == me))
            .or_else(|| moves.iter().find(|k| k.victim == me));
        // The killer's graph: it says what films the pair, and plays it on.
        let graph_of = |killer: GlobalFormId| match killer == me {
            true => ai.driver.player_graph().map(|g| g.animator()),
            false => ai.driver.animator(killer),
        };
        // One running after the last one's blow is another pair.
        if let Some(k) = running
            && self
                .killcam
                .pair
                .as_ref()
                .is_none_or(|p| p.killer != k.attacker || p.victim != k.victim || p.since.is_some())
        {
            let killer_at = if k.attacker == me {
                (self.rig.player().feet(), self.camera.yaw)
            } else if let Some(a) = ai.driver.ai.actor(k.attacker) {
                (a.feet(), a.yaw())
            } else {
                return self.killcam.forget();
            };
            let victim_at = align(killer_at.0, killer_at.1, &k.pairing);
            let graph = graph_of(k.attacker);
            let first_person = !(self.view.third_person || self.furniture.busy());
            let variable = |name: &str| graph.and_then(|g| g.variable(name));
            let ray = |from, dir, max| self.rig.world.camera_ray(from, dir, max);
            let KillCamera {
                tree, rng, forced, ..
            } = &mut self.killcam;
            let forced = forced.take();
            let who = Subjects {
                subject: Some(k.attacker),
                target: Some(k.victim),
            };
            let camera = rt.with_queries(|inner| {
                let mut q = CameraQueries {
                    inner,
                    killer: k.attacker,
                    victim: k.victim,
                    killer_at,
                    victim_at,
                    first_person,
                    graph: &variable,
                    ray: &ray,
                    rng,
                };
                match &forced {
                    Some(path) => tree.path(path),
                    None => tree.pick(who, &mut q),
                }
                .and_then(Playback::new)
            });
            // Not drawn in the pair yet: over where each now stands, as high
            // as it was, so the first frame looks where the next ones do.
            let torsos = [(k.attacker, killer_at.0), (k.victim, victim_at.0)]
                .map(|(who, feet)| drawn(who).map(|p| feet.with_z(p.z)));
            self.killcam.pair = Some(Pair {
                killer: k.attacker,
                victim: k.victim,
                on_me: k.victim == me,
                killer_at,
                victim_at,
                torsos,
                clip: k.clip.as_ref().map(|c| c.0),
                space: here,
                kill_at: k.pairing.kill_at,
                timer: k.timer,
                since: None,
                camera,
                moved: false,
            });
            return;
        }
        let Some(pair) = self.killcam.pair.as_mut() else {
            // The console's pair broke before it was seen: the path named
            // for it films no later one.
            self.killcam.forced = None;
            return;
        };
        // The bodies as they were last drawn; one not posed this frame
        // keeps its place.
        for (torso, who) in pair.torsos.iter_mut().zip([pair.killer, pair.victim]) {
            *torso = drawn(who).or(*torso);
        }
        match running {
            Some(k) => pair.timer = k.timer,
            // Gone: at the blow if the victim died by it, else broken.
            None if pair.since.is_none() => {
                if !rt.is_dead(pair.victim) || pair.timer + PAIR_SLACK < pair.kill_at {
                    return self.killcam.forget();
                }
                pair.since = Some(0.0);
            }
            None => {}
        }
        if let Some(since) = &mut pair.since {
            *since += dt;
        }
        let playing = pair.clip.is_some_and(|clip| {
            graph_of(pair.killer).is_some_and(|g| g.clips().iter().any(|c| c.animation == clip))
        });
        let over = pair.since.is_some_and(|s| !playing || s > LINGER);
        if let Some(camera) = &mut pair.camera {
            camera.advance(dt, pair.since.is_some());
            if camera.done(over) {
                pair.camera = None;
            }
        }
        if pair.space != here || (over && pair.camera.is_none()) {
            self.killcam.forget();
        }
    }

    /// Holds the player where its killmove began, so the pair meets.
    /// TODO(unverified): that the mouse does not turn it either.
    pub(super) fn hold_killer(&mut self, input: &mut sky_physics::MoveInput) {
        let Some((feet, yaw)) = self.killcam.held() else {
            return;
        };
        let gone = self.rig.player().feet().distance(feet);
        if gone > MOVED {
            self.killcam.let_go();
            return;
        }
        *input = sky_physics::MoveInput::default();
        if gone > 1.0 {
            self.rig.hold_at(feet);
        }
        self.camera.yaw = yaw;
        self.camera.position = self.rig.player().feet() + Vec3::Z * EYE_HEIGHT;
    }
}
