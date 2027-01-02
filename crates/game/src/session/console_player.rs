//! The console's commands about where the player looks, what is activated
//! and the game's clock and globals.

use std::time::Instant;

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::field::decode_bounds;
use sky_render::FlyCamera;
use sky_world::{Transform, sky::wrap_hour};

use super::Session;
use crate::adapt::model_matrix;
use crate::audio::AudioOut;
use crate::scripts::{GAME_DAYS_PASSED, GAME_HOUR, TIME_SCALE};
use crate::travel::SpaceKey;
use crate::view::crosshair_origin;

type Reply = Result<String, String>;

/// Highest `timescale` and `gamedayspassed` taken (ours): past these the
/// clock's arithmetic is worth nothing.
const MAX_TIME_SCALE: f32 = 1_000_000.0;
const MAX_DAYS: f32 = 1_000_000.0;

fn number(word: &str) -> Result<f32, String> {
    (word.parse::<f32>().ok().filter(|v| v.is_finite()))
        .ok_or_else(|| format!("{word} is not a number"))
}

impl<A: AudioOut> Session<A> {
    /// `set <global> to <value>`. The hour, the days passed and the time
    /// scale are the host's clock's, which writes their globals every
    /// frame: they are set in the clock.
    pub(super) fn console_set(&mut self, word: &str, value: &str) -> Reply {
        let value = number(value)?;
        let plugin = self.rt()?.player().plugin_index();
        let clock_global = [
            ("gamehour", GAME_HOUR),
            ("gamedayspassed", GAME_DAYS_PASSED),
            ("timescale", TIME_SCALE),
        ]
        .into_iter()
        .find(|(name, _)| word.eq_ignore_ascii_case(name));
        let global = match clock_global {
            Some((_, local)) => GlobalFormId::new(plugin, local),
            None => self.console_form(word, &[b"GLOB"], "global")?,
        };
        let of_clock = |local| global == GlobalFormId::new(plugin, local);
        let value = if of_clock(GAME_HOUR) {
            let hour = wrap_hour(value);
            self.clock.hour = hour;
            if let Some(sky) = self.sky.as_mut() {
                sky.clock.hour = hour;
            }
            if let Some(sc) = self.scripts.as_mut() {
                sc.host.set_clock_hour(hour);
            }
            hour
        } else if of_clock(GAME_DAYS_PASSED) {
            if !(0.0..=MAX_DAYS).contains(&value) {
                return Err(format!("the days are 0 to {MAX_DAYS}"));
            }
            // The day changes and the hour stays.
            let hour = self.sky.as_ref().map_or(self.clock, |s| s.clock).hour;
            // In f64: late days in f32 have no room left for the hour.
            let days = f64::from(value.floor()) + f64::from(hour) / 24.0;
            if let Some(sc) = self.scripts.as_mut() {
                sc.host.set_game_days(days);
            }
            days as f32
        } else if of_clock(TIME_SCALE) {
            if !(0.0..=MAX_TIME_SCALE).contains(&value) {
                return Err(format!("the time scale is 0 to {MAX_TIME_SCALE}"));
            }
            self.clock.time_scale = value;
            if let Some(sky) = self.sky.as_mut() {
                sky.clock.time_scale = value;
            }
            value
        } else {
            value
        };
        let is_global = self.rt()?.set_global(global, value);
        if !is_global && clock_global.is_none() {
            return Err(format!("{word} is not a global"));
        }
        Ok(format!("{word} set to {value}"))
    }

    /// `player.setangle`: `z` is the compass heading and `x` the pitch,
    /// below zero up (CK wiki "GetAngleX - ObjectReference").
    pub(super) fn console_set_angle(&mut self, r: GlobalFormId, axis: &str, word: &str) -> Reply {
        if r != self.rt()?.player() {
            return Err("only player.setangle is done".into());
        }
        let degrees = number(word)?;
        let degrees = match axis.to_ascii_lowercase().as_str() {
            "z" => {
                let heading = degrees.rem_euclid(360.0).to_radians();
                self.camera.yaw = std::f32::consts::FRAC_PI_2 - heading;
                degrees
            }
            "x" => {
                let limit = FlyCamera::PITCH_LIMIT;
                self.camera.pitch = (-degrees.to_radians()).clamp(-limit, limit);
                // What he looks at now, not what was asked.
                (-self.camera.pitch.to_degrees() * 100.0).round() / 100.0
            }
            other => return Err(format!("the axis is x or z, not {other}")),
        };
        Ok(format!("angle {axis} set to {degrees}"))
    }

    /// `lookat` (ours): turns the player so that the crosshair is on the
    /// middle of the reference, as far as the pitch allows.
    pub(super) fn console_look_at(&mut self, word: &str) -> Reply {
        let r = self.console_ref(word)?;
        if r == self.rt()?.player() {
            return Err("the player cannot look at himself".into());
        }
        let point = self.console_middle(r)?;
        // Aimed from where the crosshair's ray starts, which in third
        // person moves as he turns: a few rounds bring its line through
        // the point.
        let origin = |s: &Self| {
            let camera = s.view_camera().position;
            crosshair_origin(camera, s.drawn_eye(), s.camera.forward())
        };
        for _ in 0..8 {
            let to = point - origin(self);
            if to.length_squared() < 1.0 {
                break;
            }
            let limit = FlyCamera::PITCH_LIMIT;
            self.camera.yaw = to.y.atan2(to.x);
            self.camera.pitch = to.z.atan2(to.truncate().length()).clamp(-limit, limit);
        }
        let away = point.distance(origin(self));
        Ok(format!("looking at {}, {away:.0} away", self.describe(r)))
    }

    /// The middle of the reference's bounds (`OBND`) where it is now; its
    /// position when its base has none. Refused when it is not here.
    fn console_middle(&mut self, r: GlobalFormId) -> Result<Vec3, String> {
        let rt = self.rt()?;
        if !rt.is_shown(r) {
            return Err("it is disabled, deleted or taken".into());
        }
        let (Some(p), Some(cell)) = (rt.placement(r), rt.parent_cell(r)) else {
            return Err("it is in no cell".into());
        };
        let base = rt.base_of(r);
        let actor = rt.actor_value(r, "health").is_some();
        let here = match self.world.cell_space(cell) {
            Some(sky_world::CellSpace::Interior) => SpaceKey::Interior(cell),
            Some(sky_world::CellSpace::Exterior { world, .. }) => SpaceKey::Exterior(world),
            None => return Err("it is in no cell".into()),
        };
        if here != self.travel.current() {
            return Err("it is not here".into());
        }
        let local = base.and_then(|b| self.bounds_middle(b)).unwrap_or_default();
        // An actor walks on from where it was first drawn.
        let drawn = (self.scripts.as_ref())
            .filter(|_| !actor)
            .and_then(|s| s.host.drawn_transform(r));
        let transform: Mat4 = drawn.unwrap_or_else(|| {
            model_matrix(&Transform {
                position: p.position,
                rotation: p.angle,
                scale: 1.0,
            })
        });
        let point = transform.transform_point3(local);
        match point.is_finite() {
            true => Ok(point),
            false => Err("it is nowhere".into()),
        }
    }

    fn bounds_middle(&self, base: GlobalFormId) -> Option<Vec3> {
        let bounds = (self.world)
            .with_record(base, |_, body| {
                sky_esp::Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| &s.signature.0 == b"OBND")
                    .and_then(|s| decode_bounds(s.data).ok())
            })?
            .ok()??;
        let corner = |c: [i16; 3]| Vec3::from(c.map(f32::from));
        Some((corner(bounds.min) + corner(bounds.max)) * 0.5)
    }

    /// `<ref>.activate [activator]`, the activator the player when none is
    /// given (TODO(unverified): the original's default). The player's goes
    /// on as the activate key's does from the next frame; another actor's
    /// runs the default processing and `OnActivate`, without moving anyone.
    pub(super) fn console_activate(&mut self, r: GlobalFormId, by: Option<&str>) -> Reply {
        let me = self.rt()?.player();
        let by = by.map_or(Ok(me), |word| self.console_ref(word))?;
        if r == me {
            return Err("the player cannot be activated".into());
        }
        if !self.rt()?.is_shown(r) {
            return Err("it is disabled, deleted or taken".into());
        }
        if by == me {
            let menu = self
                .ui
                .as_ref()
                .is_some_and(sky_ui::UiLayer::wants_input_under_console);
            let dead = self.rt()?.is_dead(me);
            let stopped = self.world_paused_under_console();
            if self.may_start().is_err() || menu || stopped || dead {
                return Err("not now: a menu, a trip, a load or a death is under way".into());
            }
        } else if self.rt()?.actor_value(by, "health").is_none() || self.rt()?.is_dead(by) {
            return Err("the activator is no living actor".into());
        }
        let at = self.rt()?.position(r).ok_or("not a placed reference")?;
        let away = self.camera.position.distance(Vec3::from(at));
        let sc = self.scripts.as_mut().ok_or("the scripts are not running")?;
        let a = (sc.host.activate_ref(r, by, away)).ok_or("the scripts are not running")?;
        if a.action == sky_runtime::DefaultAction::Busy {
            return Err("it is busy in a scene".into());
        }
        if by == me {
            self.play.console_activation = Some((a, Instant::now()));
        }
        // Taking, going through and sitting down are the host's, which
        // does them for the player only.
        let still = if by == me {
            ""
        } else {
            "; nobody moves and nothing is taken"
        };
        Ok(format!(
            "activated {}: {}, {} OnActivate handlers{still}",
            self.describe(a.target),
            super::scripting::describe(&a.action),
            a.handlers
        ))
    }
}
