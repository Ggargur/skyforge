//! Sound in the frame: opening the output, and one frame of ambience,
//! music, footsteps and weather heard from the camera.

use std::sync::Arc;

use glam::Vec3;
use sky_audio::Listener;
use sky_loadorder::GlobalFormId;
use sky_runtime::inventory::{HAND_LEFT, HAND_RIGHT};
use sky_ui::ItemMenuKind;

use super::Session;
use super::ai::PLAYER_BASE;
use crate::adapt::EYE_HEIGHT;
use crate::audio::objects::Act;
use crate::audio::{AudioFrame, AudioOut, GameAudio};
use crate::physics::Mode;
use crate::sky::Sky;
use crate::travel::SpaceKey;

/// What is under `feet` for a footstep's sound: the landscape, or a
/// placed object's Havok material.
fn ground_under(
    world: &sky_physics::CollisionWorld,
    feet: Vec3,
    height: f32,
) -> crate::audio::Ground {
    use crate::audio::Ground;
    // Feet in water no deeper than one wades: the splashing step.
    // TODO(unverified): no public source says from which depth on a step
    // sounds wet, nor when the puddle material is used.
    let wade = height * sky_physics::player::SWIM_DEPTH;
    if world
        .water_surface(feet)
        .is_some_and(|s| s > feet.z && s - feet.z <= wade)
    {
        return Ground::Water;
    }
    match world.ground_hit_below(feet + Vec3::Z * 40.0, 120.0) {
        Some(h) => match (h.surface, h.material) {
            (sky_physics::HitSurface::Terrain(_), _) => Ground::Land,
            (_, Some(m)) => Ground::Havok(m),
            _ => Ground::Unknown,
        },
        None => Ground::Unknown,
    }
}

impl<A: AudioOut> Session<A> {
    /// What would be heard under a loading screen is not, nor kept for
    /// after it.
    pub(super) fn drop_world_sounds(&mut self) {
        if let Some(sc) = self.scripts.as_mut() {
            sc.host.take_door_swings();
            sc.host.take_heard_activations();
        }
        if let Some(a) = self.ai.as_mut() {
            a.driver.take_footsteps();
            a.driver.take_sounds();
        }
    }

    /// Opens the sound output once, if the session was given one.
    pub(super) fn start_audio(&mut self) {
        if self.audio.is_some() {
            return;
        }
        let Some(start) = self.audio_start.take() else {
            return;
        };
        let out = start(&self.vfs);
        self.audio = Some(GameAudio::with_files(
            out,
            Arc::clone(&self.world),
            Arc::clone(&self.vfs),
        ));
        self.load_sound_sliders();
        self.apply_volumes();
    }

    /// The reference whose container menu is up, its base and its place.
    fn open_container_place(&self) -> Option<(GlobalFormId, GlobalFormId, Vec3)> {
        let up = self.ui.as_ref()?.open_item_menu()?;
        let id = self.items.container();
        let id = id.filter(|_| up == ItemMenuKind::Container)?;
        let sc = self.scripts.as_ref()?;
        let at = sc.host.runtime()?.position(id)?;
        Some((id, sc.host.base_of(id)?, Vec3::from(at)))
    }

    /// One frame of sound, heard from the camera. `world_dt` is the time
    /// the world moved: none under a menu that pauses, when the music and
    /// the menus' sounds go on but no footstep, random one shot or queued
    /// sound comes of it. What is already playing plays on.
    // TODO(unverified): no public source says which of the original's
    // world sounds are held or muted under a menu.
    pub(super) fn update_audio(&mut self, dt: f32, world_dt: f32) {
        // Taken whether or not there is audio to hear them.
        let swings = self.scripts.as_mut().map(|s| s.host.take_door_swings());
        let swings = swings.unwrap_or_default();
        let heard = self
            .scripts
            .as_mut()
            .map(|s| s.host.take_heard_activations());
        let container = self.open_container_place();
        let cues = self.ai.as_mut().map(|a| a.driver.take_sounds());
        let Some(audio) = self.audio.as_mut() else {
            return;
        };
        let (world, travel) = (&self.world, &self.travel);
        let (cells, here, worldspace) = match (travel.current(), travel.exterior()) {
            (SpaceKey::Interior(c), _) => (vec![c], Some(c), None),
            (SpaceKey::Exterior(ws), ext) => {
                let cells = ext.map_or_else(Vec::new, |e| {
                    e.loaded_grids()
                        .into_iter()
                        .filter_map(|(x, y)| world.exterior_id(ws, x, y))
                        .collect()
                });
                let p = self.camera.position;
                let grid = (
                    (p.x / crate::stream::CELL_SIZE).floor() as i32,
                    (p.y / crate::stream::CELL_SIZE).floor() as i32,
                );
                (cells, world.exterior_id(ws, grid.0, grid.1), Some(ws))
            }
        };
        let mut footsteps = self
            .ai
            .as_mut()
            .map(|a| a.driver.take_footsteps())
            .unwrap_or_default();
        let graph = self
            .ai
            .as_ref()
            .is_some_and(|a| a.driver.player_graph().is_some());
        let rig = &self.rig;
        if rig.mode() == Mode::Walk && !graph {
            let p = rig.player();
            // The player's base: its footstep set comes from its skin and
            // worn feet.
            let me = GlobalFormId::new(0, PLAYER_BASE);
            footsteps.extend(self.strides.update(me, p.feet(), p.grounded(), world_dt));
        }
        // What each foot came down on: a ray into the collision.
        let height = rig.player().config().height;
        for s in &mut footsteps {
            s.ground = ground_under(&rig.world, s.feet, height);
        }
        for (base, at, open) in swings {
            let act = if open { Act::Open } else { Act::Close };
            audio.play_object(base, act, at);
        }
        for (base, at, door) in heard.unwrap_or_default() {
            // A load door the player is taken through has no place.
            if door {
                audio.play_object(base, Act::Open, None);
            } else {
                audio.play_object(base, Act::Activate, at);
            }
        }
        audio.show_container(container);
        // Where each sounds from, at head height: the player's graph's at
        // the player. None for the gone, and a loop of the dead.
        // TODO(unverified): no public source says from which point of an
        // actor its sounds come.
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let player = rig.player().feet() + Vec3::Z * EYE_HEIGHT;
        let driver = self.ai.as_ref().map(|a| &a.driver);
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let place = |who, looping: bool| {
            if who == me {
                return Some(player);
            }
            let feet = driver?.actor_feet(who)?;
            let dead = rt.is_some_and(|rt| rt.is_dead(who));
            (!(looping && dead)).then(|| feet + Vec3::Z * EYE_HEIGHT)
        };
        // What the hand asked about holds.
        let weapon = |who: GlobalFormId, left: bool| {
            let rt = rt?;
            let who = if who == me { rt.player() } else { who };
            let held = rt.hands_of(who)[if left { HAND_LEFT } else { HAND_RIGHT }];
            held.map(|h| rt.base_item(h))
        };
        let cues = cues.unwrap_or_default();
        audio.play_cues(cues, &place, &weapon, self.camera.position, world_dt);
        let runtime = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
        // The weather is heard outdoors only.
        let weather = self
            .sky
            .as_mut()
            .map(Sky::take_sounds)
            .filter(|_| worldspace.is_some());
        audio.update(AudioFrame {
            listener: Listener {
                position: self.camera.position.to_array(),
                forward: self.camera.forward().to_array(),
                up: [0.0, 0.0, 1.0],
            },
            dt,
            world_dt,
            cells: &cells,
            here,
            worldspace,
            footsteps,
            runtime,
            weather,
        });
    }
}
