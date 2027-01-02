//! The sun's shadows: cascaded shadow maps. The scene is drawn as the sun
//! sees it into a few depth maps, each covering more ground around the eye
//! than the one before, and a surface is lit where nothing in the map lies
//! nearer the sun (`sun_shadow` in `shader.wgsl`).
//!
//! The technique is the textbook one (Microsoft's "Cascaded Shadow Maps"
//! and "Common Techniques to Improve Shadow Depth Maps"). How far, how many
//! and how fine are the game's own ini settings ([`ShadowSettings`]).
//!
//! Two things keep the edges still. A map covers the ball around what the
//! camera can see up to its distance, so its size does not change as the
//! camera turns, and it moves by whole texels. The sun it is drawn for
//! moves in small steps ([`SteadySun`]), since every new direction lays the
//! texels anew.
//!
//! TODO(unverified) against the original: the fade at the shadow distance,
//! the softness of the edges, the blend between two maps and the step of
//! the sun.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

use crate::batch::{Batch, SkinnedBatch};
use crate::camera::FlyCamera;
use crate::view_cull::Frustum;

/// Most maps the shader looks through (`SunShadow` in `shader.wgsl`).
pub const MAX_CASCADES: usize = 4;

/// How far toward the sun beyond the ground a map covers something may
/// stand and still be told apart in depth, in units. What stands farther
/// is drawn at that depth.
const CASTER_REACH: f32 = 20_000.0;

/// Texels a look-up may reach from its point: the offset off the surface
/// (2.5) and the filter's taps (2). A map answers only for points as far
/// inside its edge (`TAPS` in `shader.wgsl`).
pub const TAPS: f32 = 5.0;

/// Texels left free around the covered ball: the taps' and the step to
/// whole texels.
const BORDER: f32 = TAPS + 1.0;

/// The part of the shadow distance over which the shadows fade out.
const FADE: f32 = 0.1;

/// The part of a map's half width over which it blends into the next one
/// (`CASCADE_BLEND` in `shader.wgsl`).
pub const BLEND: f32 = 0.1;

/// How far from its map's middle the eye may be, in half widths: clear of
/// the blend, with some room for what is held beside the line of sight.
const EYE: f32 = 0.86;

/// Fewest texels along a map's side that show anything. An ini that asks
/// for fewer is taken to ask for the default.
const MIN_TEXELS: u32 = 256;

/// Most bytes the maps take together, of 4 a texel: two of 8192. More maps
/// are made smaller. Ours.
const MAX_BYTES: u64 = 512 << 20;

/// How far the sun moves before the maps follow it, in radians (0.1
/// degrees, about a second at the game's usual pace of time).
const SUN_STEP: f32 = 0.001_745;

/// The game's shadow settings, `[Display]` in `SkyrimPrefs.ini` (the first
/// slice in `Skyrim.ini`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowSettings {
    /// `fShadowDistance`: none are drawn farther from the eye. 0: none.
    pub distance: f32,
    /// `iShadowMapResolution`: texels along a map's side.
    pub resolution: u32,
    /// `iNumSplits`: how many maps share the distance.
    pub splits: u32,
    /// `fFirstSliceDistance`: how far the first of them reaches.
    pub first: f32,
}

impl Default for ShadowSettings {
    /// The High preset's (`High.ini`), with the splits the game writes to
    /// `SkyrimPrefs.ini` and the slice of `Skyrim_Default.ini`.
    fn default() -> Self {
        ShadowSettings {
            distance: 8000.0,
            resolution: 2048,
            splits: 2,
            first: 2000.0,
        }
    }
}

impl ShadowSettings {
    /// Texels along the side of the maps as they are made.
    pub fn texels(&self) -> u32 {
        let mut size = match self.resolution {
            0..MIN_TEXELS => ShadowSettings::default().resolution,
            asked => asked,
        };
        let maps = self.reaches().len().max(1) as u64;
        while size > MIN_TEXELS && u64::from(size).pow(2) * 4 * maps > MAX_BYTES {
            size /= 2;
        }
        size
    }

    /// How far from the eye each map reaches, near to far. Two maps are the
    /// settings' own; more share what lies between in equal ratios.
    pub fn reaches(&self) -> Vec<f32> {
        if !(self.distance > 0.0 && self.distance.is_finite()) {
            return Vec::new();
        }
        let n = self.splits.clamp(1, MAX_CASCADES as u32);
        if n == 1 || !(self.first > 0.0 && self.first < self.distance) {
            return vec![self.distance];
        }
        let ratio = self.distance / self.first;
        (0..n)
            .map(|i| self.first * ratio.powf(i as f32 / (n - 1) as f32))
            .collect()
    }
}

/// One map's view from the sun.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cascade {
    /// World to the map (orthographic, reverse-Z as the camera's: the
    /// nearest to the sun is 1).
    pub view_proj: Mat4,
    /// World units a texel covers.
    pub texel: f32,
}

/// The ball around all that a camera can see up to some way off.
#[derive(Debug, Clone, Copy)]
struct Ball {
    centre: Vec3,
    radius: f32,
}

impl Ball {
    /// Around the part of a cone up to `reach` from its tip, the cone being
    /// the one around the view's corners. The eye is kept within [`EYE`]:
    /// at the ball's edge, what is close to it would be looked up in this
    /// map or the next one by the way the camera turns.
    fn new(camera: &FlyCamera, aspect: f32, reach: f32) -> Ball {
        let up = (camera.fov_y * 0.5).tan();
        let half = up.hypot(up * aspect.max(1e-3)).atan();
        // The centre lies on the view's axis. Level with the cone's rim the
        // ball is smallest; nearer the eye where that would leave the eye
        // too far out: there `ahead` is EYE times the distance to the rim.
        let (sin, cos) = half.sin_cos();
        let k = EYE.powi(-2) - 1.0;
        let ahead = reach * cos.min(((cos * cos + k).sqrt() - cos) / k);
        let radius = (reach * cos - ahead).hypot(reach * sin);
        Ball {
            centre: camera.position + camera.forward() * ahead,
            radius,
        }
    }
}

impl Cascade {
    /// The map covering `ball`, `resolution` texels wide. `last` is the
    /// ball of the widest map, whose depths every map shares: the ground
    /// far below the eye may lie under a near map too.
    fn new(ball: Ball, last: Ball, to_sun: Vec3, resolution: u32) -> Cascade {
        let size = resolution as f32;
        let centre = ball.centre;
        let radius = ball.radius * size / (size - 2.0 * BORDER);
        let texel = 2.0 * radius / size;

        // The sun crosses from east to west, never due north: north is a
        // steady up for its view.
        let z = to_sun.normalize_or(Vec3::Z);
        let up = if z.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
        let x = up.cross(z).normalize();
        let y = z.cross(x);
        let whole = |v: f32| (v / texel).round() * texel;
        let (cx, cy) = (whole(x.dot(centre)), whole(y.dot(centre)));
        let far = z.dot(last.centre) - last.radius;
        let depth = 2.0 * last.radius + CASTER_REACH;
        let rows = [
            (x / radius).extend(-cx / radius),
            (y / radius).extend(-cy / radius),
            (z / depth).extend(-far / depth),
            Vec4::W,
        ];
        Cascade {
            view_proj: Mat4::from_cols(rows[0], rows[1], rows[2], rows[3]).transpose(),
            texel,
        }
    }

    /// What can throw a shadow into the map: the box it covers, open toward
    /// the sun. This, not the camera's view, culls what is drawn into it:
    /// what stands behind the eye still shades what is before it.
    ///
    /// `nearer` is the next finer map. Light falls straight down onto a
    /// map, so what lies wholly over the ground that one alone is asked
    /// about shades nothing this one is asked about, and is left out.
    pub fn casters(&self, nearer: Option<&Cascade>) -> Frustum {
        let all = Frustum::sides(self.view_proj);
        let Some(near) = nearer else {
            return all;
        };
        // Short of the blend, and of the taps and the offset of a point
        // just past it (`sun_through_map`), in this map's larger texels.
        let half = near.view_proj.row(0).truncate().length_recip();
        let own = 1.0 - BLEND - (TAPS * near.texel + TAPS * self.texel) / half;
        if own <= 0.0 {
            return all;
        }
        let shrunk = Mat4::from_scale(Vec3::new(own.recip(), own.recip(), 1.0)) * near.view_proj;
        all.without(&Frustum::sides(shrunk))
    }
}

/// The sun and the settings a frame's shadows are drawn with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunShadows {
    pub settings: ShadowSettings,
    /// Unit vector toward the sun (by night, the moon).
    pub to_sun: Vec3,
}

impl SunShadows {
    /// The maps for `camera`, the nearest first.
    pub fn cascades(&self, camera: &FlyCamera, aspect: f32) -> Vec<Cascade> {
        let s = &self.settings;
        let balls: Vec<Ball> = (s.reaches().into_iter())
            .map(|reach| Ball::new(camera, aspect, reach))
            .collect();
        let Some(&last) = balls.last() else {
            return Vec::new();
        };
        let texels = s.texels();
        (balls.into_iter())
            .map(|ball| Cascade::new(ball, last, self.to_sun, texels))
            .collect()
    }
}

/// The sun's direction as the shadows follow it: it stays until the sun
/// has moved on by a tenth of a degree (`SUN_STEP`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SteadySun(Option<Vec3>);

impl SteadySun {
    pub fn follow(&mut self, to_sun: Vec3) -> Vec3 {
        match self.0 {
            // The chord: exact enough for a small angle, where the cosine
            // is not.
            Some(held) if held.distance(to_sun) < SUN_STEP => held,
            _ => {
                self.0 = Some(to_sun);
                to_sun
            }
        }
    }
}

/// What is drawn into one map.
#[derive(Debug, Clone, PartialEq)]
pub struct CascadePlan {
    pub cascade: Cascade,
    /// Index [`crate::batch::FramePlan::instances`].
    pub opaque: Vec<Batch>,
    /// Index [`crate::batch::FramePlan::skinned_instances`].
    pub skinned: Vec<SkinnedBatch>,
}

/// The sun's shadows of a frame; without maps it has none.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShadowPlan {
    pub maps: Vec<CascadePlan>,
    pub settings: ShadowSettings,
}

/// What the shaders look the shadows up with, mirrored by `SunShadow` in
/// `shader.wgsl`. All zero: no shadows.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ShadowUniform {
    pub view_proj: [[[f32; 4]; 4]; MAX_CASCADES],
    /// World units a texel covers, by map.
    pub texel: [f32; 4],
    /// x: number of maps; y: the shadow distance; z: over how many units
    /// before it they fade; w: 1 / resolution.
    pub params: [f32; 4],
}

impl ShadowUniform {
    /// For `plan`, whose maps are `resolution` texels wide.
    pub fn of(plan: &ShadowPlan, resolution: u32) -> ShadowUniform {
        let mut out = ShadowUniform::zeroed();
        let maps = plan.maps.iter().take(MAX_CASCADES);
        for (i, m) in maps.enumerate() {
            out.view_proj[i] = m.cascade.view_proj.to_cols_array_2d();
            out.texel[i] = m.cascade.texel;
            out.params[0] += 1.0;
        }
        let d = plan.settings.distance;
        out.params[1..].copy_from_slice(&[d, (d * FADE).max(1.0), 1.0 / resolution.max(1) as f32]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Aabb;

    fn sun() -> Vec3 {
        Vec3::new(0.5, -0.3, 0.7).normalize()
    }

    fn camera(position: Vec3, yaw: f32) -> FlyCamera {
        FlyCamera {
            position,
            yaw,
            ..FlyCamera::default()
        }
    }

    /// The near and the far map of the default settings.
    fn maps(camera: &FlyCamera, aspect: f32) -> Vec<Cascade> {
        SunShadows {
            settings: ShadowSettings::default(),
            to_sun: sun(),
        }
        .cascades(camera, aspect)
    }

    #[test]
    fn the_settings_share_the_distance() {
        let s = ShadowSettings::default();
        assert_eq!(s.reaches(), [2000.0, 8000.0]);
        let with = |splits, first, distance| {
            ShadowSettings {
                splits,
                first,
                distance,
                ..s
            }
            .reaches()
        };
        assert_eq!(with(1, 2000.0, 8000.0), [8000.0]);
        let three = with(3, 2000.0, 8000.0);
        assert!((three[1] - 4000.0).abs() < 0.1, "{three:?}");
        assert_eq!(with(2, 9000.0, 8000.0), [8000.0], "a slice past the end");
        assert!(with(2, 2000.0, 0.0).is_empty(), "off");
        assert!(with(2, 2000.0, f32::NAN).is_empty());
        assert_eq!(with(99, 2000.0, 8000.0).len(), MAX_CASCADES);
    }

    #[test]
    fn a_size_that_shows_nothing_or_fills_the_memory_is_not_made() {
        let of = |resolution, splits| {
            ShadowSettings {
                resolution,
                splits,
                ..ShadowSettings::default()
            }
            .texels()
        };
        assert_eq!((of(0, 2), of(16, 2)), (2048, 2048));
        assert_eq!((of(256, 2), of(4096, 4)), (256, 4096));
        assert_eq!((of(8192, 2), of(8192, 4)), (8192, 4096));
    }

    /// The far map must be given all it can be asked about: points in view
    /// from cameras of every kind, the map the shader looks them up in, and
    /// a small thing anywhere from there toward the sun.
    #[test]
    fn no_caster_a_map_is_asked_about_is_left_out() {
        let mut seed = 7u32;
        let mut rnd = |a: f32, b: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            a + (b - a) * (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut asked = 0;
        for _ in 0..20_000 {
            let to_sun = Vec3::new(rnd(-1.0, 1.0), rnd(-0.6, 0.6), rnd(0.02, 1.0)).normalize();
            let c = FlyCamera {
                pitch: rnd(-1.5, 1.5),
                fov_y: rnd(20.0, 110.0).to_radians(),
                ..camera(
                    Vec3::new(rnd(-9e4, 9e4), rnd(-9e4, 9e4), rnd(-5e3, 5e3)),
                    rnd(-3.1, 3.1),
                )
            };
            let aspect = rnd(0.6, 3.0);
            let settings = ShadowSettings {
                splits: rnd(2.0, 4.99) as u32,
                ..ShadowSettings::default()
            };
            let maps = SunShadows { settings, to_sun }.cascades(&c, aspect);
            let corner = Vec3::new(rnd(-1.0, 1.0), rnd(-1.0, 1.0), 0.5);
            let back = c.view_projection(aspect).inverse();
            let dir = (back.project_point3(corner) - c.position).normalize();
            let point = c.position + dir * rnd(0.0, 7900.0);
            // As `sun_shadow` chooses.
            let inside = |m: &Cascade| {
                let at = m.view_proj.project_point3(point);
                1.0 - at.x.abs().max(at.y.abs()) - 2.0 * TAPS / settings.texels() as f32
            };
            let Some(first) = maps.iter().position(|m| inside(m) > 0.0) else {
                panic!("a point in view is in no map");
            };
            let blended = inside(&maps[first]) < BLEND && first + 1 < maps.len();
            for i in [first, first + usize::from(blended)] {
                if i == 0 {
                    continue;
                }
                asked += 1;
                let m = &maps[i];
                // The offset off the surface and the taps, then sunward.
                let turn = rnd(-3.1, 3.1);
                let side = to_sun.any_orthonormal_vector();
                let across = side * turn.cos() + to_sun.cross(side) * turn.sin();
                let at = point + across * 4.5 * m.texel + to_sun * rnd(0.0, 9000.0);
                let small = Aabb {
                    min: at - 0.5,
                    max: at + 0.5,
                };
                assert!(
                    m.casters(Some(&maps[i - 1])).sees_box(&small),
                    "map {i}: {at}"
                );
            }
        }
        assert!(asked > 5000, "{asked}");
    }

    /// Everything in view up to the reach falls inside the map, its depth
    /// between the ends, whichever way the camera looks.
    #[test]
    fn a_map_covers_what_the_camera_sees() {
        for (aspect, fov) in [(16.0 / 9.0, 65f32), (1.0, 40.0), (3.5, 90.0)] {
            for (yaw, pitch) in [(0.0, 0.0), (2.0, 1.2), (-2.5, -1.5)] {
                let c = FlyCamera {
                    pitch,
                    fov_y: fov.to_radians(),
                    ..camera(Vec3::new(21900.0, -46400.0, 20.0), yaw)
                };
                let m = maps(&c, aspect)[0];
                let back = c.view_projection(aspect).inverse();
                let ends = [-1.0, 0.0, 1.0];
                for (x, y) in ends.iter().flat_map(|&x| ends.map(|y| (x, y))) {
                    let dir = back.project_point3(Vec3::new(x, y, 0.5)) - c.position;
                    for d in [0.0, 1000.0, 2000.0] {
                        let p = c.position + dir.normalize() * d;
                        let at = m.view_proj.project_point3(p);
                        assert!(at.x.abs() <= 1.0 && at.y.abs() <= 1.0, "{at}");
                        assert!((0.0..=1.0).contains(&at.z), "{at}");
                    }
                }
            }
        }
    }

    /// What is close to the eye (the hands, a held weapon) is the near
    /// map's alone, whichever way the camera looks: were the eye at its
    /// edge, the shadows there would change with the yaw.
    #[test]
    fn the_near_map_answers_alone_near_the_eye() {
        let settings = ShadowSettings::default();
        for (to_sun, fov) in [
            (Vec3::new(0.0, -0.4, 0.9), 51f32),
            (Vec3::new(0.9, -0.2, 0.3), 51.0),
            (sun(), 20.0),
            (sun(), 65.0),
            (sun(), 100.0),
        ] {
            for (deg, pitch) in (0..360).flat_map(|d| [(d, 0.0), (d, 0.9), (d, -1.4)]) {
                let c = FlyCamera {
                    fov_y: fov.to_radians(),
                    pitch,
                    ..camera(Vec3::ZERO, (deg as f32).to_radians())
                };
                let to_sun = to_sun.normalize();
                let near = SunShadows { settings, to_sun }.cascades(&c, 16.0 / 9.0)[0];
                for ahead in [0.0, 30.0, 100.0] {
                    let at = near.view_proj.project_point3(c.forward() * ahead);
                    let inside =
                        1.0 - at.x.abs().max(at.y.abs()) - 2.0 * TAPS / settings.resolution as f32;
                    assert!(
                        inside >= BLEND,
                        "fov {fov}, yaw {deg}, {ahead} ahead: {inside}"
                    );
                }
            }
        }
    }

    #[test]
    fn nearer_the_sun_is_greater_depth() {
        let m = maps(&camera(Vec3::ZERO, 0.0), 1.0)[0];
        let depth = |p: Vec3| m.view_proj.project_point3(p);
        let (low, high) = (
            depth(Vec3::X * 900.0),
            depth(Vec3::X * 900.0 + sun() * 500.0),
        );
        assert!(high.z > low.z);
        assert!((high.x - low.x).abs() < 1e-5 && (high.y - low.y).abs() < 1e-5);
    }

    /// Turning keeps a texel's size, and moving or turning keeps every
    /// point at the same place within its texel: the edges do not swim.
    #[test]
    fn the_texels_stay_where_they_are() {
        let size = 2048.0;
        let at = |c: FlyCamera, p: Vec3| {
            let m = maps(&c, 1.6)[0];
            let q = m.view_proj.project_point3(p) * size * 0.5;
            ([q.x, q.y].map(|v| v - v.floor()), m.texel)
        };
        let p = Vec3::new(700.0, 200.0, 30.0);
        let (first, texel) = at(camera(Vec3::ZERO, 0.0), p);
        for (x, yaw) in [(0.3, 0.0), (17.7, 0.4), (-301.2, 2.2)] {
            let (now, size) = at(camera(Vec3::new(x, -x * 0.7, x * 0.2), yaw), p);
            assert!((size - texel).abs() < 1e-4);
            for (a, b) in first.iter().zip(now) {
                let off = (a - b).abs();
                assert!(off.min(1.0 - off) < 0.02, "{x} {yaw}: {first:?} {now:?}");
            }
        }
    }

    /// What stands behind the eye, or far up toward the sun, is drawn; what
    /// is off to the side of the ground covered is not.
    #[test]
    fn casters_are_culled_by_the_map_and_not_by_the_view() {
        let c = camera(Vec3::ZERO, 0.0);
        let m = maps(&c, 1.0)[0];
        let cube = |p: Vec3| Aabb {
            min: p - 20.0,
            max: p + 20.0,
        };
        let behind = cube(Vec3::X * -300.0);
        assert!(!Frustum::of(c.view_projection(1.0)).sees_box(&behind));
        assert!(m.casters(None).sees_box(&behind));
        let toward = Vec3::X * 1000.0 + sun() * 50_000.0;
        assert!(m.casters(None).sees_box(&cube(toward)));
        assert!(!m.casters(None).sees_box(&cube(Vec3::Y * 9000.0)));
    }

    /// Ground far below the eye that lies under the near map is within its
    /// depths, so it is not taken for shaded.
    #[test]
    fn the_maps_share_their_depths() {
        let mut c = camera(Vec3::ZERO, 0.0);
        c.aim(-sun(), Vec3::Z);
        let maps = maps(&c, 1.0);
        let p = sun() * -5000.0;
        let depth = maps[0].view_proj.project_point3(p);
        assert!(depth.x.abs() < 1.0 && depth.y.abs() < 1.0 && depth.z > 0.0);
        assert!((maps[1].view_proj.project_point3(p).z - depth.z).abs() < 1e-5);
    }

    /// The far map leaves out what shades only ground the near one answers
    /// for, at any height, and keeps what reaches past it.
    #[test]
    fn the_far_map_leaves_the_near_ones_casters_out() {
        let maps = maps(&camera(Vec3::ZERO, 0.0), 1.6);
        let far = maps[1].casters(Some(&maps[0]));
        let cube = |p: Vec3, half: f32| Aabb {
            min: p - half,
            max: p + half,
        };
        for height in [0.0, 3000.0] {
            let p = Vec3::X * 1000.0 + sun() * height;
            assert!(!far.sees_box(&cube(p, 50.0)));
            assert!(far.sees_box(&cube(p, 1500.0)), "a hill over both");
        }
        assert!(far.sees_box(&cube(Vec3::X * 5000.0, 50.0)));
    }

    #[test]
    fn the_sun_moves_in_steps() {
        let mut steady = SteadySun::default();
        let at = |deg: f32| Vec3::new(deg.to_radians().cos(), 0.0, deg.to_radians().sin());
        assert_eq!(steady.follow(at(40.0)), at(40.0));
        assert_eq!(steady.follow(at(40.05)), at(40.0), "held");
        assert_eq!(steady.follow(at(40.15)), at(40.15), "moved on");
        assert_eq!(steady.follow(at(200.0)), at(200.0), "a jump is followed");
    }

    #[test]
    fn a_frame_without_maps_has_no_shadows() {
        let u = ShadowUniform::of(&ShadowPlan::default(), 2048);
        assert_eq!(u.params[0], 0.0);
        let s = SunShadows {
            settings: ShadowSettings::default(),
            to_sun: sun(),
        };
        let maps = s
            .cascades(&camera(Vec3::ZERO, 0.0), 1.0)
            .into_iter()
            .map(|cascade| CascadePlan {
                cascade,
                opaque: Vec::new(),
                skinned: Vec::new(),
            })
            .collect();
        let plan = ShadowPlan {
            maps,
            settings: s.settings,
        };
        let u = ShadowUniform::of(&plan, 1024);
        assert_eq!(u.params, [2.0, 8000.0, 800.0, 1.0 / 1024.0]);
        assert!(u.texel[0] < u.texel[1] && u.texel[2] == 0.0);
    }
}
