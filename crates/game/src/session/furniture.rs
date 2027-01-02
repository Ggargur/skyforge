//! The player on furniture ([`crate::player_furniture`]): taking a
//! marker when asked, held there until the player moves, then until the
//! exit clip ends; and the first and third person view's log.

use std::f32::consts::{PI, TAU};

use glam::Vec3;
use sky_ai::furniture::Marker;
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::animation::EXIT_DONE;
use crate::audio::AudioOut;
use crate::physics::Mode;
use crate::player_furniture::{GettingOn, Rise};
use sky_runtime::PackagePhase;

/// Frames an activated furniture's marker is waited for (its cell's
/// furniture is read on the AI's worker).
pub(super) const SIT_WAIT: u32 = 30;

/// The bone of the human skeleton the furniture clips move the view with
/// (no parent: it is in the space of the actor's root).
const CAMERA_BONE: &str = "camera3rd [cam3]";
const HEAD_BONE: &str = "NPC Head [Head]";
/// The camera of the first person skeleton.
const FIRST_CAMERA_BONE: &str = "Camera1st [Cam1]";

/// Frames a scripted run's [`Session::sit`] waits for its marker.
const SIT_WAIT_SCRIPTED: u32 = 3000;

impl<A: AudioOut> Session<A> {
    /// The player takes a marker of this furniture reference (a chair, a
    /// bed, a woodchopping block) once its cell's furniture is known; 0
    /// is the nearest chair. A scripted run's call, for smoke runs and
    /// screenshots of the player's furniture.
    pub fn sit(&mut self, furniture: GlobalFormId) {
        self.furniture.sit_request = Some((furniture, SIT_WAIT_SCRIPTED));
    }

    /// Says which view the player is in.
    pub(super) fn log_view(&self) {
        eprintln!(
            "view: {} person",
            if self.view.third_person {
                "third"
            } else {
                "first"
            }
        );
    }

    /// Furniture's part of the frame's movement: onto a marker when
    /// asked, held there until the player moves, then until the exit
    /// clip ends. `input` is cleared while the player is held.
    pub(super) fn furniture_step(
        &mut self,
        feet: Vec3,
        input: &mut sky_physics::MoveInput,
        jump: bool,
    ) {
        let moving = input.wish.length_squared() > 0.0;
        let settled = self.furniture.seated.is_some() && self.furniture.getting_on.is_none();
        // Not while getting up: the graph still plays the exit of the
        // furniture left.
        if self.furniture.getting_up.is_none()
            && let Some((target, wait)) = self.furniture.sit_request.take()
            && self.furniture.seated.is_none()
            && let Some(ai) = self.ai.as_mut()
        {
            let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
            // `sit(0)`: the nearest chair.
            let target = if target.0 == 0 {
                ai.driver.nearest_chair(me, feet).unwrap_or(target)
            } else {
                target
            };
            match ai.driver.player_take_seat(me, target, feet) {
                Some(seat) => {
                    // Someone's bed: refused, with the game's line.
                    let refused = self
                        .scripts
                        .as_mut()
                        .and_then(|s| s.host.runtime_mut())
                        .is_some_and(|rt| crate::player_furniture::bed_refused(rt, target, &seat));
                    if refused {
                        ai.driver.player_leave_seat(me);
                        let text = crate::player_furniture::owned_bed_text(
                            &self.world,
                            self.names.as_ref(),
                        );
                        eprintln!("furniture {:08x}: refused, {text}", target.0);
                        match self.ui.as_mut() {
                            Some(ui) => ui.notify(&text),
                            None => eprintln!("notification: {text}"),
                        }
                    } else if seat.marker.kind == sky_ai::furniture::MarkerUse::Sleep
                        && self.play.bed_activation == Some(target)
                        && self
                            .scripts
                            .as_ref()
                            .and_then(|s| s.host.runtime())
                            .is_some_and(|rt| rt.sentence().is_none())
                    {
                        // A bed or bedroll asks how long to sleep (in
                        // jail it serves the sentence by lying on it).
                        ai.driver.player_leave_seat(me);
                        self.play.bed_activation = None;
                        self.ask_rest(true);
                    } else {
                        eprintln!(
                            "furniture {:08x}: the player takes marker {} ({:?})",
                            target.0, seat.seat.marker, seat.pose
                        );
                        self.furniture.seated = Some(seat);
                        self.furniture.first_person = seat.first_person;
                        // A package's walk turns onto the furniture from
                        // its own heading, the look kept against the body.
                        let walked = (self.furniture.by_package == Some(target))
                            .then(|| ai.driver.player_walk_heading())
                            .flatten();
                        let body = walked.unwrap_or(self.camera.yaw);
                        self.furniture.getting_on = Some(GettingOn::new(feet, body));
                        self.furniture.looked = Some((self.camera.yaw, self.camera.pitch));
                        // TODO(unverified): from the head, the view starts
                        // level along the marker but for what a walk's
                        // player had looked away; looking is as the scripts
                        // left it.
                        if seat.first_person {
                            match walked {
                                Some(walked) => {
                                    let away = (self.camera.yaw - walked + PI).rem_euclid(TAU) - PI;
                                    self.camera.yaw = seat.marker.yaw + away;
                                }
                                None => {
                                    (self.camera.yaw, self.camera.pitch) = (seat.marker.yaw, 0.0);
                                }
                            }
                        }
                        if self.furniture.by_package == Some(target) {
                            // TODO(unverified): the package counts as
                            // ended here, the walk being over (its end
                            // fragment stops the walk's camera and sets
                            // the guard's stage).
                            if let Some(package) = ai.driver.player_package()
                                && let Some(rt) =
                                    self.scripts.as_mut().and_then(|s| s.host.runtime_mut())
                            {
                                rt.package_event(me, PackagePhase::End, package);
                            }
                        }
                        // Sitting down puts the weapons away, and
                        // stands the player up from its crouch.
                        self.turn.sheathe();
                        ai.driver.combat.player.sneaking = false;
                        self.sneaking = false;
                        // A bow drawn or a spell held is let go: the
                        // key released on the seat shoots nothing.
                        for act in ai.driver.combat.release_player() {
                            ai.driver.player_act(act);
                        }
                    }
                }
                None if wait > 0 => self.furniture.sit_request = Some((target, wait - 1)),
                None => eprintln!("furniture {:08x}: no free marker", target.0),
            }
        }
        // Seated: activating gets up (and activates nothing).
        let activate = self.furniture.seated.is_some() && self.play.activate.take().is_some();
        if self.furniture.seated.is_some()
            && crate::player_furniture::wants_up(settled, moving, jump, activate)
        {
            self.stand_up();
        }
        if let Some(seat) = self.furniture.seated {
            *input = sky_physics::MoveInput::default();
            let at = (self.furniture.getting_on).map_or(seat.marker.at, |g| g.at.0);
            if self.rig.player().feet().distance(at) > 1.0 {
                self.rig.hold_at(at);
            }
        }
        // Held until the exit clip ends ([`Session::rise`]).
        if self.furniture.getting_up.is_some() {
            *input = sky_physics::MoveInput::default();
        }
    }

    /// The part of a package's furniture: the player takes what its walk
    /// got it onto, its scripts hear it once it is on, and it gets up when
    /// its own graph ends the pose.
    pub(super) fn package_furniture(&mut self, dt: f32) {
        let Some(ai) = self.ai.as_mut() else {
            return;
        };
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        // Asked once: a marker that could not be taken is not asked again.
        if let Some(target) = ai.driver.player_package_seat()
            && self.furniture.by_package != Some(target)
            && !self.furniture.busy()
            && self.furniture.sit_request.is_none()
        {
            self.furniture.by_package = Some(target);
            self.furniture.sit_request = Some((target, SIT_WAIT));
        }
        // With no walk on it and nothing taken, none is asked for: the same
        // furniture taken later by hand is the player's own.
        if ai.driver.player_package_seat().is_none()
            && !self.furniture.busy()
            && self.furniture.sit_request.is_none()
        {
            self.furniture.by_package = None;
        }
        let on = self.furniture.package_seat();
        ai.driver.watch_player_seat(me, on, dt);
        let over = ai
            .driver
            .player_graph()
            .is_some_and(|g| g.raised_events().any(|e| e == EXIT_DONE));
        if on.is_some() && over {
            self.stand_up();
        }
    }

    /// Getting onto furniture, after the graphs were advanced (when
    /// `animated`): where the body is this frame, the capsule and the eye
    /// there too. `None` when the player is not getting on.
    pub(super) fn get_on(&mut self, dt: f32, animated: bool) -> Option<(Vec3, f32)> {
        let marker = self.furniture.seated?.marker;
        let mut on = self.furniture.getting_on?;
        if animated {
            let before = on.at.1;
            let graph = self.ai.as_ref().and_then(|a| a.driver.player_graph());
            let target = graph.and_then(|g| g.placement());
            let over = !on.advance(
                target.unwrap_or((marker.at, marker.yaw)),
                graph.is_some_and(|g| g.entering()),
                graph.is_some_and(|g| g.busy()),
                dt,
            );
            self.furniture.getting_on = (!over).then_some(on);
            // Seen from behind, a package's walk has the view turn with
            // the body (from the head, the view follows it by itself).
            if self.furniture.package_seat().is_some() && !self.furniture.first_person {
                self.camera.yaw += (on.at.1 - before + PI).rem_euclid(TAU) - PI;
            }
        }
        self.put_player(on.at.0);
        Some(on.at)
    }

    /// The player gets up from the furniture it is on.
    pub(super) fn stand_up(&mut self) {
        let graph = self.ai.as_ref().and_then(|a| a.driver.player_graph());
        let entering = graph.is_some_and(|g| g.entering());
        let Some(seat) = self.furniture.stand_up(entering) else {
            return;
        };
        // Never on it: the view goes back from the head's.
        if let Some((yaw, pitch)) = self.furniture.looked.take() {
            (self.camera.yaw, self.camera.pitch) = (yaw, pitch);
        }
        eprintln!(
            "furniture {:08x}: the player gets up",
            seat.seat.furniture.0
        );
        if let Some(ai) = self.ai.as_mut() {
            // What an earlier exit left is not this one's.
            if let Some(g) = ai.driver.player_graph_mut() {
                g.take_landing();
            }
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, crate::player_body::PLAYER_REF));
        }
    }

    /// Getting up, after the graphs were advanced: the capsule goes where
    /// the exit clip has the player, and once the clip is over to a free
    /// spot ([`crate::player_exit`]). Where the body is drawn (feet and
    /// yaw) this frame; `None` when the player is not getting up.
    pub(super) fn rise(&mut self) -> Option<(Vec3, f32)> {
        let graph = self.ai.as_mut().and_then(|a| a.driver.player_graph_mut());
        match self.furniture.rise(graph)? {
            Rise::Held(at, yaw) => {
                self.put_player(at);
                Some((at, yaw))
            }
            Rise::Up { clip_end, marker } => {
                // Seen from the pose until now: the view ends the way the
                // body faces, with what the mouse had turned it by.
                if let Some(head) = self.furniture.head_view {
                    let free = (self.camera.yaw - marker.yaw + PI).rem_euclid(TAU) - PI;
                    self.camera.yaw = head.3 + free;
                }
                let at = self.spot_off(&marker, clip_end);
                self.put_player(at);
                eprintln!(
                    "player: up from the furniture at {:.1} {:.1} {:.1} (marker {:.1} {:.1} {:.1})",
                    at.x, at.y, at.z, marker.at.x, marker.at.y, marker.at.z
                );
                Some((at, self.camera.yaw))
            }
        }
    }

    /// The view on furniture whose state moves the camera
    /// ([`PlayerFurniture::hear`]): the camera bone as the graph's clips
    /// pose it, in the space of the body drawn at `feet` and `yaw`. It
    /// looks along the bone's +Y.
    ///
    /// [`PlayerFurniture::hear`]: crate::player_furniture::PlayerFurniture::hear
    pub(super) fn aim_bone_view(&mut self, feet: Vec3, yaw: f32) {
        let ai = self.ai.as_ref();
        let Some((driver, graph)) = ai.and_then(|a| Some((&a.driver, a.driver.player_graph()?)))
        else {
            self.furniture.hear(std::iter::empty());
            return;
        };
        let up = graph.stood_up();
        self.furniture.hear(graph.raised_events());
        // The sawmill's clip leaves the player standing, with no key.
        if up && self.furniture.seated.is_some() && self.furniture.getting_on.is_none() {
            self.stand_up();
            return;
        }
        // Its height, once known.
        let scale = Some(self.player_body.scale).filter(|s| *s > 0.0);
        let body = crate::ai::actor_matrix(feet, yaw, scale.unwrap_or(1.0));
        let on = self
            .furniture
            .marker()
            .filter(|_| self.furniture.first_person);
        if let Some(marker) = on {
            // The first person's camera over the same clips, else the head.
            let first = driver.view_graph().and_then(|view| {
                let (third, first) = (graph.project(), view.project());
                let clips = crate::player_furniture::first_person_clips(
                    graph.clips(),
                    &third.character.animations,
                    &first.character.animations,
                )?;
                Some((
                    driver.camera_bone(first, &clips, FIRST_CAMERA_BONE)?,
                    driver.bone_rest(first, FIRST_CAMERA_BONE)?,
                ))
            });
            let (posed, rest) = match first {
                Some((posed, rest)) => (Some(posed), Some(rest)),
                None => (
                    driver.camera_bone(graph.project(), graph.clips(), HEAD_BONE),
                    driver.bone_rest(graph.project(), HEAD_BONE),
                ),
            };
            // A frame with no clip to pose it keeps the last.
            if let (Some((at, turn)), Some(rest)) = (posed, rest) {
                let (ahead, up) = crate::player_furniture::head_view(turn, rest);
                let (ahead, up) = crate::player_furniture::look_about(
                    body.transform_vector3(ahead).normalize_or_zero(),
                    body.transform_vector3(up).normalize_or_zero(),
                    (self.camera.yaw - marker.yaw + PI).rem_euclid(TAU) - PI,
                    self.camera.pitch,
                );
                let at = body.transform_point3(at);
                if at.is_finite() && ahead.is_finite() && up.is_finite() {
                    self.furniture.head_view = Some((at, ahead, up, yaw));
                }
            }
        }
        if !self.furniture.animated_camera {
            return;
        }
        let view = driver
            .camera_bone(graph.project(), graph.clips(), CAMERA_BONE)
            .and_then(|(at, turn)| {
                let at = body.transform_point3(at);
                let ahead = body.transform_vector3(turn * Vec3::Y).try_normalize()?;
                let view = (at, ahead.y.atan2(ahead.x), ahead.z.clamp(-1.0, 1.0).asin());
                at.is_finite().then_some(view)
            });
        self.furniture.bone_view = view;
    }

    /// Where the player would stand off `marker`
    /// ([`crate::player_exit::exit_spot`]).
    pub(super) fn spot_off(&self, marker: &Marker, clip_end: Option<Vec3>) -> Vec3 {
        crate::player_exit::exit_spot(
            &self.rig.world,
            self.rig.player().config(),
            sky_physics::PLAYER,
            marker,
            clip_end,
        )
    }

    /// The walking player at `feet`, and the eye with it.
    fn put_player(&mut self, feet: Vec3) {
        if self.rig.mode() == Mode::Walk {
            self.rig.hold_at(feet);
            self.camera.position = feet + Vec3::Z * EYE_HEIGHT;
        }
    }

    /// `OnSit` once the player is on its furniture, `OnGetUp` once it is
    /// up: when the exit clip has ended, or when it is moved off.
    pub(super) fn tell_player_seat(&mut self) {
        let f = &self.furniture;
        let settled = f.seated.filter(|_| f.getting_on.is_none());
        let on = settled.map(|s| s.seat.furniture).or_else(|| {
            // Still on it while it gets up.
            f.getting_up.and(self.play.player_seat)
        });
        if on == self.play.player_seat {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        if let Some(off) = std::mem::replace(&mut self.play.player_seat, on) {
            rt.actor_got_up(me, off);
        }
        if let Some(sat) = on {
            rt.actor_sat(me, sat);
        }
    }

    /// A killmove took the player off its furniture
    /// ([`crate::ai::AiDriver::play_player_pair`]): the session holds no
    /// seat either.
    pub(super) fn unseat_for_killmove(&mut self) {
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let paired = self
            .ai
            .as_ref()
            .is_some_and(|a| a.driver.combat.in_killmove(me));
        // Getting up too: the exit clip would go on placing him.
        if paired && (self.furniture.seated.is_some() || self.furniture.getting_up.is_some()) {
            self.forget_furniture();
        }
    }

    /// The player was moved off its furniture (a load, a door, a scripted
    /// move) or died: no seat held, no request pending, nothing held in
    /// place.
    pub(super) fn forget_furniture(&mut self) {
        if let Some(seat) = self.furniture.forget() {
            eprintln!(
                "furniture {:08x}: the player is moved off it",
                seat.furniture.0
            );
        }
        if let Some(ai) = self.ai.as_mut() {
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, crate::player_body::PLAYER_REF));
            ai.driver.player_leave_furniture();
        }
    }
}
