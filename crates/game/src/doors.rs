//! Load doors: where one leads, where the player arrives, which door's
//! destination to prefetch, and the fade used when a destination is not
//! resident yet. Pure logic; [`crate::travel`] applies it.

use std::time::{Duration, Instant};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_render::Lighting;
use sky_world::{CellSpace, World};

use crate::adapt::{EYE_HEIGHT, Spawn};

/// The player within this many units of a load door has its destination
/// prefetched (about 15 m; a viewer choice, the original has no such
/// rule because it loads behind a loading screen).
pub const PREFETCH_RADIUS: f32 = 1024.0;
/// A load door the camera aims at is prefetched from this far.
pub const PREFETCH_AIM_REACH: f32 = 4096.0;
/// Cosine of the largest angle between the view and the direction to a
/// door that still counts as aiming at it (about 8 degrees).
pub const PREFETCH_AIM_COS: f32 = 0.99;

/// How long the fade to black (and back) takes when a destination is not
/// resident yet.
pub const FADE: Duration = Duration::from_millis(120);

/// Where a load door leads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Destination {
    /// An interior cell.
    Interior { cell: GlobalFormId },
    /// Worldspace `world`, arriving at `at` (the grid cell to stream
    /// around follows from it).
    Exterior { world: GlobalFormId, at: Vec3 },
}

/// The destination of a door linked to `door` (the `XTEL` door), with the
/// player arriving at `position`: the cell the linked door is placed in.
/// `door` may also be the cell itself (a script's `MoveTo` on the player).
/// `None` when the door is not placed in any cell.
pub fn destination(
    world: &World<'_>,
    door: GlobalFormId,
    position: [f32; 3],
) -> Option<Destination> {
    let cell = world.reference_cell(door).unwrap_or(door);
    Some(match world.cell_space(cell)? {
        CellSpace::Interior => Destination::Interior { cell },
        CellSpace::Exterior { world, .. } => Destination::Exterior {
            world,
            at: Vec3::from(position),
        },
    })
}

/// The camera after going through a door whose `XTEL` gives `position`
/// (the feet) and `rotation` (radians, as stored): at eye height, facing
/// the stored heading (see [`crate::adapt`] for the yaw convention).
pub fn arrival(position: [f32; 3], rotation: [f32; 3]) -> Spawn {
    Spawn {
        position: Vec3::from(position) + Vec3::Z * EYE_HEIGHT,
        yaw: std::f32::consts::FRAC_PI_2 - rotation[2],
        from_marker: true,
    }
}

/// The load door whose destination to prefetch for a player at `player`
/// looking along `forward`, among `doors` (id, where the door stands): the
/// nearest door aimed at within [`PREFETCH_AIM_REACH`], else the nearest
/// within [`PREFETCH_RADIUS`].
pub fn prefetch_choice(
    player: Vec3,
    forward: Vec3,
    doors: &[(GlobalFormId, Vec3)],
) -> Option<GlobalFormId> {
    let fwd = forward.try_normalize();
    let nearest = |keep: &dyn Fn(Vec3, f32) -> bool| {
        doors
            .iter()
            .filter_map(|&(id, at)| {
                let to = at - player;
                let d = to.length();
                keep(to, d).then_some((id, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    };
    let aimed = |to: Vec3, d: f32| {
        d <= PREFETCH_AIM_REACH && fwd.is_some_and(|f| d > 0.0 && f.dot(to / d) >= PREFETCH_AIM_COS)
    };
    nearest(&aimed).or_else(|| nearest(&|_, d| d <= PREFETCH_RADIUS))
}

/// The fade to black while a destination loads, and back.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Fade {
    /// Fully visible.
    #[default]
    Clear,
    /// Darkening from level `from` since `since`.
    Out { since: Instant, from: f32 },
    /// Brightening from level `from` since `since`.
    In { since: Instant, from: f32 },
}

impl Fade {
    /// How dark the frame is at `now`: 0 visible, 1 black.
    pub fn level(&self, now: Instant) -> f32 {
        let step = |since: Instant| {
            now.saturating_duration_since(since).as_secs_f32() / FADE.as_secs_f32()
        };
        match *self {
            Fade::Clear => 0.0,
            Fade::Out { since, from } => (from + step(since)).min(1.0),
            Fade::In { since, from } => (from - step(since)).max(0.0),
        }
    }

    /// Starts darkening from wherever the fade is.
    pub fn out(&mut self, now: Instant) {
        *self = Fade::Out {
            since: now,
            from: self.level(now),
        };
    }

    /// Starts brightening from wherever the fade is (nothing to do when
    /// already visible).
    pub fn back_in(&mut self, now: Instant) {
        let from = self.level(now);
        *self = if from > 0.0 {
            Fade::In { since: now, from }
        } else {
            Fade::Clear
        };
    }

    /// Settles a finished fade-in to [`Fade::Clear`].
    pub fn tick(&mut self, now: Instant) {
        if matches!(self, Fade::In { .. }) && self.level(now) <= 0.0 {
            *self = Fade::Clear;
        }
    }
}

/// `l` darkened by fade level `level` (0 unchanged, 1 black): sun,
/// ambient, point lights and fog colours scale toward black.
pub fn faded(l: &Lighting, level: f32) -> Lighting {
    let k = (1.0 - level).clamp(0.0, 1.0);
    let mut out = l.clone();
    out.sun_color *= k;
    out.ambient *= k;
    if let Some(cube) = &mut out.ambient_cube {
        for c in cube.iter_mut() {
            *c *= k;
        }
    }
    for p in &mut out.points {
        p.color *= k;
    }
    if let Some(f) = &mut out.fog {
        f.near_color *= k;
        f.far_color *= k;
    }
    out
}
