//! Moving through the world: load doors and the trips they start, the
//! exterior cells streaming around the camera, and the distant LOD.

use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use super::{CLEAR, EXTERIOR_CLEAR, Session, TripLog};
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::exterior::ExteriorStream;
use crate::lod::{LodConfig, LodDistances, LodStream};
use crate::physics::{Mode, PhysicsSink};
use crate::saves;
use crate::sink::{LodVia, SceneSink};
use crate::travel::{Arrival, SpaceKey, Trip};

/// The viewer's distant LOD: the stream of the worldspace the camera is
/// in (kept across worldspaces drawing the same LOD, e.g. `Tamriel` and
/// `WhiterunWorld`), none in interiors.
pub(super) struct LodView {
    pub(super) on: bool,
    /// The ground and objects, then the trees when there are any.
    pub(super) streams: Vec<LodStream>,
    /// The worldspace the stream was picked for.
    pub(super) space: Option<GlobalFormId>,
    /// When the stream was opened or last moved, until it settled.
    pub(super) since: Option<Instant>,
    /// Failed files already logged, per stream.
    pub(super) failures_logged: [usize; 2],
}

impl<A: AudioOut> Session<A> {
    /// The camera arrived through a load door: lighting, sky and clear
    /// colour switch to the destination's (a door within the space only
    /// moves the camera).
    pub(super) fn arrive(&mut self, a: Arrival) {
        let load = self.saves.flow.on_load_trip();
        let autosave = self.saves.flow.arrived();
        let journey = self.play.journey.take();
        self.forget_furniture();
        // A killmove does not hold him where he no longer is.
        self.killcam.let_go();
        // The doors around where he lands count as entered.
        self.auto_doors.forget();
        // A swing under way does not reach through the door.
        if let Some(ai) = self.ai.as_mut() {
            ai.driver.combat.player_end_swing();
            ai.driver.combat.break_player_power();
        }
        self.camera.position = a.spawn.position;
        self.camera.yaw = a.spawn.yaw;
        if self.rig.mode() == Mode::Walk {
            self.rig.teleport(a.spawn.position - Vec3::Z * EYE_HEIGHT);
        }
        self.await_ground(a.spawn.position);
        // What is drawn where he lands may not be asked for yet.
        self.saves.settled = 0;
        // The blood and sprays stay with the space left behind.
        self.hit_effects.arrived(a.switched);
        // So do the arrows, the spell art and the hit shaders; a loaded
        // save's runes lie where he arrives.
        if let Some(ai) = self.ai.as_mut() {
            ai.driver.combat.arrived(a.switched, load);
            if a.switched {
                ai.spell_fx.forget();
            }
        }
        if !a.switched {
            eprintln!("door: moved within {:?}", a.space);
            self.trip = None;
            if let Some(hours) = journey {
                self.arrived_from(hours, autosave);
            }
            return;
        }
        self.leave_sky();
        let rt = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
        if let (Some(ai), Some(rt)) = (self.ai.as_ref(), rt) {
            ai.leave_the_fight_behind(rt);
        }
        match a.space {
            SpaceKey::Interior(_) => {
                self.lighting = a.lighting.unwrap_or_default();
                self.lighting.points = a.lights;
                self.clear = CLEAR;
                self.camera.speed = 400.0;
            }
            SpaceKey::Exterior(ws) => {
                self.lighting = ExteriorStream::default_lighting();
                self.clear = EXTERIOR_CLEAR;
                self.camera.speed = 800.0;
                self.enter_sky(ws);
            }
        }
        self.grid_logged = false;
        self.failures_logged_cells = 0;
        eprintln!(
            "door: arrived in {:?} {:.2?} after E ({})",
            a.space,
            a.elapsed,
            if a.prefetched { "prefetched" } else { "cold" }
        );
        if let Some(t) = &mut self.trip {
            t.swapped = Some((Instant::now(), a.prefetched));
        }
        match journey {
            Some(hours) => self.arrived_from(hours, autosave),
            None => self.autosave(autosave),
        }
    }

    fn arrived_from(&mut self, hours: f64, autosave: bool) {
        self.end_journey(hours);
        self.autosave(autosave);
    }

    pub(super) fn autosave(&mut self, wanted: bool) {
        if wanted && self.saves.autosave {
            let path = saves::autosave_path(&self.saves.dir);
            self.save(path, "autosave");
        }
    }

    /// The player goes through the load door nearest to it, as if it had
    /// activated it: the trip starts in this frame's `go`.
    pub fn use_nearest_door(&mut self) {
        let Some(sc) = self.scripts.as_ref() else {
            eprintln!("door: scripts are off; no doors known");
            return;
        };
        let at = self.camera.position;
        let Some((id, pos, link)) = sc
            .host
            .load_doors()
            .into_iter()
            .min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)))
        else {
            eprintln!("door: no load door shown");
            return;
        };
        eprintln!(
            "door: going through {:08x}, {:.0} units away",
            id.0,
            pos.distance(at)
        );
        let t = sky_runtime::Teleport {
            door: id,
            destination: link.door,
            position: link.position,
            rotation: link.rotation,
        };
        self.play.teleport = Some((t, Instant::now()));
    }

    /// Goes through the load door in `self.play.teleport`, if any.
    pub(super) fn go(&mut self, scene: &mut dyn SceneSink) {
        if let Some(r) = self.play.released.take() {
            self.release_from_jail(r);
        }
        // A move asked while a trip loads waits for its end.
        if self.travel.is_waiting() {
            return;
        }
        let Some((t, pressed)) = self.play.teleport.take() else {
            return;
        };
        // A seat faces where the trip puts the player, not where it left,
        // and a camera shake stays behind.
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.set_seat_heading(None);
            rt.end_camera_shake();
        }
        let travel = &mut self.travel;
        let now = Instant::now();
        // Whether the cell it leads to is a trespass: the door's lock.
        self.turn.law.entered_by(t.door);
        self.trip = Some(TripLog {
            pressed,
            swapped: None,
            first_frame: false,
        });
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: Some(&mut self.rig.world),
        };
        match travel.teleport(t, &mut sink, host, now) {
            Trip::Arrived(a) => self.arrive(*a),
            Trip::Waiting => eprintln!("door: destination not resident, fading out"),
            Trip::Nowhere => eprintln!("door: the linked door is in no cell"),
            Trip::Busy => eprintln!("door: still going through another door"),
        }
    }

    /// Streams exterior cells around the camera and logs when the grid
    /// around the start point is fully resident.
    pub(super) fn update_travel(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        let travel = &mut self.travel;
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene: &mut *scene,
            world: Some(&mut self.rig.world),
        };
        let arrival = travel.update(
            &mut sink,
            host,
            self.camera.position,
            self.camera.forward(),
            dt,
            Instant::now(),
        );
        let staged: Vec<GlobalFormId> = travel
            .staged()
            .into_iter()
            .filter_map(|(k, _)| match k {
                SpaceKey::Exterior(ws) => Some(ws),
                SpaceKey::Interior(_) => None,
            })
            .collect();
        if let Some(a) = arrival {
            self.arrive(a);
        }
        // A trip given up takes no time, and a load's leaves the next
        // door's arrival to autosave.
        if !self.travel.is_waiting() {
            self.play.journey = None;
            self.saves.flow.load_trip_over();
        }
        // A worldspace behind a nearby door gets its sky read too.
        for ws in staged {
            self.want_sky(ws, None);
        }
        let travel = &mut self.travel;
        // Spaces that failed to assemble and trips given up.
        let count = travel.failure_count();
        if count > self.travel_failures_logged {
            let failures = travel.failures();
            let new = (count - self.travel_failures_logged).min(failures.len());
            for f in &failures[failures.len() - new..] {
                eprintln!("door: {f}");
            }
            self.travel_failures_logged = count;
        }
        let Some(ext) = travel.exterior_mut() else {
            return;
        };
        for (g, e) in ext.failures().iter().skip(self.failures_logged_cells) {
            eprintln!("failed to load cell {g:?}: {e}");
        }
        self.failures_logged_cells = ext.failures().len();
        if let Some(points) = ext.take_lights() {
            self.lighting.points = points;
        }
        let s = scene.load_stats();
        if !self.grid_logged
            && ext.grid_resident(self.camera.position)
            && s.terrain_pending == 0
            && s.drawn_pending == 0
        {
            self.grid_logged = true;
            let k = self.stream_config.radius * 2 + 1;
            eprintln!(
                "time to {k}x{k} grid resident: {:.2?} ({} cells, {} models, {} textures, {} failed)",
                self.started.elapsed(),
                ext.cells_loaded(),
                s.models_resident,
                s.textures_resident,
                s.failed
            );
        }
    }

    /// Streams the distant LOD of the worldspace the camera is in (blocks
    /// load on workers and swap in whole groups, so nothing pops open),
    /// hidden under the cells drawn at full detail.
    pub(super) fn update_lod(&mut self, scene: &mut dyn SceneSink) {
        crate::frame_parts::noted("distant land", 0, || self.stream_lod(scene));
    }

    fn stream_lod(&mut self, scene: &mut dyn SceneSink) {
        let (travel, world, vfs) = (&self.travel, &self.world, &self.vfs);
        let lod = &mut self.lod;
        // The world map takes the stream over: its worldspace's LOD, from
        // the ground it looks at, at one level and nothing hidden. The
        // stream keeps the world's blocks meanwhile.
        let map = self.map.view.as_ref().map(|v| (v.space, v.camera.focus));
        let here = match (map, travel.current()) {
            _ if !lod.on => None,
            (Some((space, _)), _) => Some(space),
            (None, SpaceKey::Exterior(ws)) => Some(ws),
            _ => None,
        };
        let view = self.settings.view;
        let normal = view.lod.covering(self.stream_config.unload_distance);
        if here != lod.space {
            lod.space = here;
            // The same LOD (a child worldspace inheriting its parent's)
            // keeps the streams and their blocks.
            let source = here.and_then(|ws| crate::lod::source(world, vfs, ws));
            let same = matches!((&source, lod.streams.first()), (Some(s), Some(l)) if s.world.eq_ignore_ascii_case(l.world()));
            if !same {
                for mut old in lod.streams.drain(..) {
                    old.clear(&mut LodVia(&mut *scene));
                }
                if let Some(s) = source {
                    let cfg = LodConfig {
                        distances: normal,
                        ..LodConfig::default()
                    };
                    eprintln!("lod: drawing {}'s distant LOD", s.world);
                    let threads = self.threads.clamp(1, 2);
                    let land = LodStream::new(
                        Arc::clone(vfs),
                        &s.world,
                        s.settings,
                        s.water,
                        cfg,
                        threads,
                    );
                    lod.streams.push(land);
                    let trees =
                        LodStream::trees(Arc::clone(vfs), &s.world, s.settings, view.trees, 1);
                    lod.streams.extend(trees);
                    lod.failures_logged = [0; 2];
                }
            }
        }
        if lod.streams.is_empty() {
            return;
        }
        let hidden = travel
            .exterior()
            .filter(|_| map.is_none())
            .map(|e| e.lod_hidden_cells())
            .unwrap_or_default();
        let waiting = self
            .travel
            .exterior_mut()
            .filter(|_| map.is_none())
            .map(|e| e.lod_waiting_cells(scene))
            .unwrap_or_default();
        scene.set_lod_waiting(&waiting);
        let eye = map.map_or(self.camera.position, |(_, focus)| focus.extend(0.0));
        let before = Instant::now();
        for (i, stream) in lod.streams.iter_mut().enumerate() {
            // The map draws no trees: one level, beyond theirs.
            stream.set_distances(match (map.is_some(), i) {
                (true, _) => LodDistances::MAP,
                (false, 0) => normal,
                (false, _) => LodDistances::trees(view.trees),
            });
            stream.update(&mut LodVia(&mut *scene), eye, &hidden);
            let logged = &mut lod.failures_logged[i.min(1)];
            for (b, e) in stream.failures().iter().skip(*logged) {
                eprintln!("lod: block {b:?}: {e}");
            }
            *logged = stream.failures().len();
        }
        if !lod.streams.iter().all(LodStream::settled) {
            lod.since.get_or_insert(before);
        } else if let Some(t) = lod.since {
            lod.since = None;
            eprintln!(
                "lod: {} blocks shown, settled in {:.2?}",
                lod.streams[0].shown().len(),
                t.elapsed()
            );
        }
    }
}
