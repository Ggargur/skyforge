//! The world map's camera: the worldspace seen from above, within the
//! limits of its `MNAM` ([`sky_records::land::WorldMapData`]).
//!
//! The `[MapMenu]` settings are engine defaults that no file of the game
//! holds; their values here are the ones the STEP Mods guide lists
//! (<https://stepmodifications.org/wiki/Guide:Skyrim_INI/MapMenu>).
//!
//! TODO(unverified): that the pitch is measured from straight down (the
//! guide says 0 looks straight down), that `fMapWorldYawRange` is the
//! whole range, that the pan speeds are units a second (the slower one
//! near), that the camera's height is measured from height 0, the zoom a
//! wheel notch and the turn a pixel, the zoom the map opens at, and the
//! whole map for a worldspace without `MNAM`.

use std::collections::HashMap;

use glam::{Vec2, Vec3, Vec4};
use sky_render::FlyCamera;
use sky_render::lod::CELL_SIZE;
use sky_ui::MapInput;
use sky_world::{World, Worldspace, grid_of};

/// `fMapWorldMinPitch` and `fMapWorldMaxPitch`, degrees from straight down.
const PITCH: [f32; 2] = [15.0, 75.0];
/// `fMapWorldYawRange`, degrees.
const YAW_RANGE: f32 = 80.0;
/// `fMapWorldMinPanSpeed` and `fMapWorldMaxPanSpeed`.
const PAN: [f32; 2] = [60_000.0, 75_000.0];
/// `fMapMenuNearClipPlane`.
const NEAR: f32 = 128.0;
const ZOOM_STEP: f32 = 0.1;
const FIRST_ZOOM: f32 = 0.5;
/// Degrees a pixel of the cursor's drag, in the window's pixels.
/// TODO(unverified): the original's speed, and whether it goes with the
/// window's size.
const TURN_PER_PIXEL: f32 = 0.25;
/// Camera heights without `MNAM` (Tamriel's).
const HEIGHTS: [f32; 2] = [50_000.0, 80_000.0];
const FIRST_PITCH: f32 = 50.0;

/// The camera over the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapCamera {
    /// The ground point looked at (height 0).
    pub focus: Vec2,
    /// 0 the nearest, 1 the farthest.
    pub zoom: f32,
    /// Degrees from straight down.
    pitch: f32,
    /// Degrees turned from north.
    yaw: f32,
    min: Vec2,
    max: Vec2,
    heights: [f32; 2],
}

impl MapCamera {
    /// Looking at `at` in the map of `space`.
    pub fn new(space: &Worldspace, at: Vec2) -> MapCamera {
        let data = space.map_data;
        let (min, max) = match (data, space.bounds) {
            // Both corners at cell 0,0 is no limit to keep within.
            (Some(d), _) if d.north_west != [0, 0] || d.south_east != [0, 0] => {
                let cell = |c: i16, past: f32| (f32::from(c) + past) * CELL_SIZE;
                (
                    Vec2::new(cell(d.north_west[0], 0.0), cell(d.south_east[1], 0.0)),
                    Vec2::new(cell(d.south_east[0], 1.0), cell(d.north_west[1], 1.0)),
                )
            }
            (_, Some((lo, hi))) => (lo.into(), hi.into()),
            (_, None) => (Vec2::splat(-1.0e6), Vec2::splat(1.0e6)),
        };
        let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let height = |i: usize| {
            let h = data.map_or(HEIGHTS[i], |d| d.heights[i]);
            finite(h, HEIGHTS[i]).clamp(1_000.0, 1.0e6)
        };
        let pitch = data.map_or(FIRST_PITCH, |d| finite(d.pitch, FIRST_PITCH));
        let mut camera = MapCamera {
            focus: at,
            zoom: FIRST_ZOOM,
            pitch: pitch.clamp(PITCH[0], PITCH[1]),
            yaw: 0.0,
            min: min.min(max),
            max: min.max(max),
            heights: [height(0), height(1)],
        };
        camera.look_at(at);
        camera
    }

    /// Moves to `at`, kept within the map.
    pub fn look_at(&mut self, at: Vec2) {
        if at.is_finite() {
            self.focus = at.clamp(self.min, self.max);
        }
    }

    /// Degrees clockwise from north.
    pub fn heading(&self) -> f32 {
        -self.yaw
    }

    pub fn camera(&self) -> FlyCamera {
        let [low, high] = self.heights;
        let height = low + (high - low) * self.zoom;
        let mut camera = FlyCamera {
            yaw: std::f32::consts::FRAC_PI_2 + self.yaw.to_radians(),
            pitch: (self.pitch - 90.0).to_radians(),
            near: NEAR,
            fov_y: sky_render::COMPOSED_FOV_Y,
            ..FlyCamera::default()
        };
        let forward = camera.forward();
        camera.position = self.focus.extend(0.0) - forward * (height / -forward.z);
        camera
    }

    /// The ray from the camera through `share` of a screen of `aspect`:
    /// its start and direction.
    pub fn ray(&self, share: Vec2, aspect: f32) -> (Vec3, Vec3) {
        let camera = self.camera();
        let inverse = camera.view_projection(aspect).inverse();
        let ndc = Vec2::new(share.x * 2.0 - 1.0, 1.0 - share.y * 2.0);
        let near = inverse * Vec4::new(ndc.x, ndc.y, 1.0, 1.0);
        let way = near.truncate() / near.w - camera.position;
        (camera.position, way.normalize_or_zero())
    }

    /// Where the ground point under `share` of a screen of `aspect` is.
    fn ground(&self, share: Vec2, aspect: f32) -> Option<Vec2> {
        let (from, way) = self.ray(share, aspect);
        (way.z < 0.0).then(|| (from - way * (from.z / way.z)).truncate())
    }

    /// One frame of the player's input over a screen of `aspect`: the drag
    /// pulls the ground along, the keys pan, the wheel zooms.
    pub fn drive(&mut self, input: &MapInput, aspect: f32, dt: f32) {
        self.zoom = (self.zoom - input.wheel * ZOOM_STEP).clamp(0.0, 1.0);
        self.yaw =
            (self.yaw - input.turn[0] * TURN_PER_PIXEL).clamp(-YAW_RANGE / 2.0, YAW_RANGE / 2.0);
        self.pitch = (self.pitch - input.turn[1] * TURN_PER_PIXEL).clamp(PITCH[0], PITCH[1]);
        let drag = Vec2::from(input.drag);
        let middle = Vec2::splat(0.5);
        if drag != Vec2::ZERO
            && let (Some(from), Some(to)) = (
                self.ground(middle, aspect),
                self.ground(middle - drag, aspect),
            )
        {
            self.look_at(self.focus + (to - from));
        }
        let [up, down, left, right] = input.held.map(|h| f32::from(u8::from(h)));
        let camera = self.camera();
        let ahead = camera.forward().truncate().normalize_or_zero();
        let aside = camera.right().truncate().normalize_or_zero();
        let speed = PAN[0] + (PAN[1] - PAN[0]) * self.zoom;
        let way = (ahead * (up - down) + aside * (right - left)).normalize_or_zero();
        self.look_at(self.focus + way * speed * dt);
    }

    /// Where `at` is on a screen of `aspect`, in shares from the top left;
    /// None behind the camera.
    pub fn project(&self, at: Vec3, aspect: f32) -> Option<[f32; 2]> {
        let clip = self.camera().view_projection(aspect) * at.extend(1.0);
        (clip.w > 0.0).then(|| {
            let ndc = clip.truncate() / clip.w;
            [(ndc.x + 1.0) / 2.0, (1.0 - ndc.y) / 2.0]
        })
    }
}

/// The height no land is above, and the one none is below.
const LAND_HEIGHTS: [f32; 2] = [-100_000.0, 100_000.0];
/// How far apart the ray is compared with the land, twice the spacing of
/// its points, and how often at most.
const MARCH: f32 = 256.0;
const MARCH_STEPS: u32 = 8192;

/// Where the ray from `from` along `way` first meets the land of `height`;
/// None for one that does not come down to it.
pub fn ground_hit(from: Vec3, way: Vec3, mut height: impl FnMut(Vec2) -> f32) -> Option<Vec3> {
    if !from.is_finite() || !way.is_finite() || way.z >= 0.0 {
        return None;
    }
    let [low, high] = LAND_HEIGHTS;
    let start = from + way * ((high - from.z) / way.z).max(0.0);
    let mut above: Option<(Vec3, f32)> = None;
    for step in 0..MARCH_STEPS {
        let at = start + way * (MARCH * step as f32);
        let over = at.z - height(at.truncate());
        if over <= 0.0 {
            // Between the last point above and this one below.
            return Some(match above {
                Some((a, was)) => a.lerp(at, was / (was - over)),
                None => at,
            });
        }
        if at.z < low {
            break;
        }
        above = Some((at, over));
    }
    None
}

/// The land's height at `at` of worldspace `space`, between the points of
/// its `LAND`; the cells read are kept in `cells`.
pub fn land_height(
    world: &World<'_>,
    space: &Worldspace,
    cells: &mut HashMap<(i32, i32), Option<Vec<f32>>>,
    at: Vec2,
) -> f32 {
    let (x, y) = grid_of(at.x, at.y);
    let cell = cells.entry((x, y)).or_insert_with(|| {
        let land = world.exterior_land(space.id, x, y).ok().flatten();
        land.and_then(|l| l.heights).filter(|h| h.len() == 33 * 33)
    });
    let water = space.default_water_height;
    let ground = match cell {
        Some(h) => {
            let corner = Vec2::new(x as f32, y as f32) * CELL_SIZE;
            let p = ((at - corner) / CELL_SIZE * 32.0).clamp(Vec2::ZERO, Vec2::splat(31.999));
            let (i, f) = (p.floor(), p.fract());
            let v = |dx: usize, dy: usize| h[(i.y as usize + dy) * 33 + i.x as usize + dx];
            let south = v(0, 0) + (v(1, 0) - v(0, 0)) * f.x;
            let north = v(0, 1) + (v(1, 1) - v(0, 1)) * f.x;
            south + (north - south) * f.y
        }
        None => space.default_land_height.unwrap_or(0.0),
    };
    // What the map shows there is the water over it.
    water.map_or(ground, |w| ground.max(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_loadorder::GlobalFormId;
    use sky_records::land::WorldMapData;

    fn space() -> Worldspace {
        Worldspace {
            id: GlobalFormId(1),
            edid: "Test".into(),
            parent: None,
            parent_flags: 0,
            map_offset: None,
            map_data: Some(WorldMapData {
                north_west: [-30, 15],
                south_east: [40, -40],
                heights: [50_000.0, 80_000.0],
                pitch: 50.0,
            }),
            flags: 0,
            bounds: None,
            default_land_height: None,
            default_water_height: None,
            lod_water: None,
        }
    }

    #[test]
    fn the_camera_keeps_to_the_worldspaces_limits() {
        let mut c = MapCamera::new(&space(), Vec2::new(1.0e9, -1.0e9));
        assert_eq!(c.focus, Vec2::new(41.0, -40.0) * CELL_SIZE);
        let far = MapInput {
            wheel: -100.0,
            turn: [1.0e6, 1.0e6],
            ..MapInput::default()
        };
        c.drive(&far, 1.6, 0.0);
        assert_eq!((c.zoom, c.heading(), c.pitch), (1.0, 40.0, 15.0));
        assert!((c.camera().position.z - 80_000.0).abs() < 1.0);
        c.drive(
            &MapInput {
                wheel: 100.0,
                ..far
            },
            1.6,
            0.0,
        );
        assert!((c.camera().position.z - 50_000.0).abs() < 1.0);
    }

    #[test]
    fn a_click_lands_on_the_land_not_on_height_zero() {
        let c = MapCamera::new(&space(), Vec2::ZERO);
        let (from, way) = c.ray(Vec2::new(0.5, 0.5), 1.6);
        let flat = ground_hit(from, way, |_| 0.0).unwrap();
        assert!(flat.truncate().length() < 10.0, "{flat}");
        // Higher land is met sooner, short of the point looked at.
        let high = ground_hit(from, way, |_| 20_000.0).unwrap();
        assert!(
            (high.z - 20_000.0).abs() < 1.0 && high.y < -5_000.0,
            "{high}"
        );
        assert_eq!(ground_hit(from, Vec3::Z, |_| 0.0), None);
        assert_eq!(ground_hit(from, Vec3::NAN, |_| 0.0), None);
        assert_eq!(ground_hit(from, way, |_| -2.0e6), None);
    }

    #[test]
    fn corners_both_at_cell_zero_leave_the_objects_bounds() {
        let mut s = space();
        if let Some(d) = &mut s.map_data {
            (d.north_west, d.south_east) = ([0, 0], [0, 0]);
        }
        s.bounds = Some(([-9e4, -9e4], [9e4, 9e4]));
        let c = MapCamera::new(&s, Vec2::splat(5e4));
        assert_eq!(c.focus, Vec2::splat(5e4));
    }

    #[test]
    fn what_is_looked_at_is_mid_screen_and_drags_with_the_cursor() {
        let mut c = MapCamera::new(&space(), Vec2::ZERO);
        let mid = c.project(Vec3::ZERO, 1.6).unwrap();
        assert!((mid[0] - 0.5).abs() < 1e-3 && (mid[1] - 0.5).abs() < 1e-3);
        let drag = MapInput {
            drag: [0.2, 0.0],
            ..MapInput::default()
        };
        c.drive(&drag, 1.6, 0.0);
        let moved = c.project(Vec3::ZERO, 1.6).unwrap();
        assert!((moved[0] - 0.7).abs() < 1e-2, "{moved:?}");
        // North is up, and the up key goes north.
        let north = c.project(Vec3::new(c.focus.x, 10_000.0, 0.0), 1.6).unwrap();
        assert!(north[1] < 0.5);
        let up = MapInput {
            held: [true, false, false, false],
            ..MapInput::default()
        };
        c.drive(&up, 1.6, 0.1);
        assert!(c.focus.y > 5_000.0);
    }
}
