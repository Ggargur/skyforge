//! Pure adapters from the world model ([`sky_world`]) to renderer inputs
//! ([`sky_render`]).
//!
//! # Conventions
//!
//! * Skyrim units are kept as-is (1 unit is about 1.43 cm); the up axis is
//!   +Z and space is right-handed. No axis swap or rescale happens anywhere.
//! * A model matrix is `T * R * S` (uniform scale), `R` from
//!   [`Transform::rotation_matrix`] (clockwise-positive Euler angles).
//! * The camera ([`sky_render::FlyCamera`]) has yaw 0 looking along +X and
//!   increasing counter-clockwise; a compass heading `h` (clockwise from +Y,
//!   as stored in REFR/XCLL) is yaw `pi/2 - h`.
//! * Colours are the authored gamma-space bytes divided by 255.
//!
//! # Visibility
//!
//! References flagged initially disabled are hidden, as in the original with
//! no scripts running. References with an `XESP` enable parent are resolved
//! by the game at runtime from the parent's state (which scripts and quests
//! change), so they need the script/AI phase; until then only the
//! initially-disabled flag is honoured.

use glam::{Mat4, Vec3};
use sky_render::{Fog, Instance, Lighting, PointLight};
use sky_world::{CellLighting, CellScene, LightInstance, RefFlags, Transform};

/// Eye height of the player above a spawn marker, in units.
pub const EYE_HEIGHT: f32 = 120.0;

/// `COCMarkerHeading` and `XMarkerHeading` base objects in `Skyrim.esm`.
const SPAWN_MARKER_BASES: [u32; 2] = [0x0000_0032, 0x0000_0034];

/// Model matrix `T * R * S` for a placed reference.
pub fn model_matrix(t: &Transform) -> Mat4 {
    let r = t.rotation_matrix();
    // `rotation_matrix` is row-major; glam is column-major.
    let cols = |c: usize| Vec3::new(r[0][c], r[1][c], r[2][c]) * t.scale;
    Mat4::from_cols(
        cols(0).extend(0.0),
        cols(1).extend(0.0),
        cols(2).extend(0.0),
        Vec3::from(t.position).extend(1.0),
    )
}

/// Whether a reference is drawn: only the initially-disabled flag is
/// honoured (see the module docs).
pub fn is_visible(flags: &RefFlags) -> bool {
    !flags.initially_disabled
}

/// Draw instances for every visible reference of the cell. Editor markers
/// are dropped the way the game does it: the base record's "Is Marker"
/// flag, for every base type (`markerx.nif`, `counterleanmarker.nif`...).
/// The NIF `BSXFlags` editor bit is not used (it is set on visible traps
/// and effects too).
pub fn instances(scene: &CellScene) -> Vec<Instance> {
    scene
        .instances
        .iter()
        .filter(|i| is_visible(&i.flags) && !i.is_marker())
        .map(|i| Instance {
            model: i.model.to_string(),
            transform: model_matrix(&i.transform),
        })
        .collect()
}

/// Unpacks `0xAABBGGRR` (bytes R, G, B, A as stored) into 0..1 RGB.
pub fn color(raw: u32) -> Vec3 {
    let [r, g, b, _] = raw.to_le_bytes();
    Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0
}

/// Unit direction the directional light travels, from `XCLL` rotation in
/// degrees.
///
/// TODO(unverified): this convention is a guess from the field layout, not
/// checked against the game. `real_data_sun_pitch_is_mostly_downward` in
/// `tests/cells.rs` only sanity-checks the pitch range of vanilla data.
///
/// Convention used: `xy` is a compass heading (clockwise from +Y) the light comes
/// from the opposite side of, `z` the downward pitch.
pub fn sun_direction(rot_xy_deg: i32, rot_z_deg: i32) -> Vec3 {
    let h = (rot_xy_deg as f32).to_radians();
    let p = (rot_z_deg as f32).to_radians();
    Vec3::new(h.sin() * p.cos(), h.cos() * p.cos(), -p.sin()).normalize_or(Vec3::NEG_Z)
}

/// Ambient, directional light and fog of a cell (see [`Fog`]). Without `XCLL` the
/// renderer default stays.
pub fn cell_lighting(l: Option<&CellLighting>) -> Lighting {
    let Some(l) = l else {
        return Lighting::default();
    };
    // 40/64-byte XCLL has one fog colour and no fog max (0 reads as 1).
    let (far_color, max) = match &l.extra {
        Some(e) => (color(e.fog_far_color), e.fog_max),
        None => (color(l.fog_near_color), 0.0),
    };
    let fog = (l.fog_far > l.fog_near).then(|| Fog {
        near: l.fog_near,
        far: l.fog_far,
        near_color: color(l.fog_near_color),
        far_color,
        power: l.fog_power,
        max,
    });
    Lighting {
        sun_direction: sun_direction(l.directional_rot_xy, l.directional_rot_z),
        sun_color: color(l.directional),
        ambient: color(l.ambient),
        ambient_cube: None,
        points: Vec::new(),
        fog,
    }
}

/// LIGH `DATA` flag: the light starts switched off (no scripts: stays off).
pub const LIGHT_OFF_BY_DEFAULT: u32 = 0x0020;
/// LIGH `DATA` flag: a negative light, which removes light.
pub const LIGHT_NEGATIVE: u32 = 0x0004;

/// The `XRDS` override when it is a positive radius, else the `LIGH` record
/// radius.
///
/// TODO(unverified): vanilla stores negative `XRDS` values on many
/// references. They cannot be radii, so they are treated as "no override".
/// What the field really encodes there is unknown.
pub fn light_radius(l: &LightInstance) -> f32 {
    match l.radius_override {
        Some(r) if r > 0.0 => r,
        _ => l.data.radius as f32,
    }
}

/// A point light for one placed `LIGH` reference; `None` when hidden,
/// off by default, or useless (zero radius or intensity).
///
/// * colour = authored RGB * `fade` (LIGH `FNAM`), negated for negative
///   lights (they subtract, the shader clamps the total at zero);
/// * attenuation is `saturate(1 - d / radius) ^ falloff` with the LIGH
///   falloff exponent (1 = linear). This is the best public description
///   (Creation Kit wiki) and is not verified against the game;
/// * spotlights are treated as point lights and flicker/pulse are ignored
///   (they need time-driven state).
pub fn point_light(l: &LightInstance) -> Option<PointLight> {
    let radius = light_radius(l);
    let intensity = l.fade.max(0.0);
    let mut color = color(l.data.color) * intensity;
    if l.data.flags & LIGHT_NEGATIVE != 0 {
        color = -color;
    }
    let off = l.data.flags & LIGHT_OFF_BY_DEFAULT != 0;
    (is_visible(&l.flags) && !off && radius > 0.0 && color != Vec3::ZERO).then(|| PointLight {
        position: Vec3::from(l.transform.position),
        color,
        radius,
        falloff: if l.data.falloff_exponent > 0.0 {
            l.data.falloff_exponent
        } else {
            1.0
        },
    })
}

/// Every visible point light of the cell. The renderer evaluates 16 per
/// frame: the viewer runs them through a [`sky_render::LightSelector`]
/// (nearest to the camera, with hysteresis) each frame.
pub fn point_lights(scene: &CellScene) -> Vec<PointLight> {
    scene.lights.iter().filter_map(point_light).collect()
}

/// Where the camera starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spawn {
    pub position: Vec3,
    /// Camera yaw (see the module docs).
    pub yaw: f32,
    /// True when taken from a `COCMarkerHeading`/`XMarkerHeading`.
    pub from_marker: bool,
}

/// First `COCMarkerHeading`/`XMarkerHeading` reference (any visibility),
/// else the centre of the placed instances, else the origin.
pub fn spawn(scene: &CellScene) -> Spawn {
    let marker = scene
        .instances
        .iter()
        .find(|m| SPAWN_MARKER_BASES.contains(&m.base.local_id()) && m.base.plugin_index() == 0);
    if let Some(m) = marker {
        return Spawn {
            position: Vec3::from(m.transform.position) + Vec3::Z * EYE_HEIGHT,
            yaw: std::f32::consts::FRAC_PI_2 - m.transform.rotation[2],
            from_marker: true,
        };
    }
    let pts = scene
        .instances
        .iter()
        .map(|i| Vec3::from(i.transform.position));
    let (min, max) = pts.fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(a, b), p| (a.min(p), b.max(p)),
    );
    let centre = if min.x <= max.x {
        (min + max) * 0.5
    } else {
        Vec3::ZERO
    };
    Spawn {
        position: centre + Vec3::Z * EYE_HEIGHT,
        yaw: 0.0,
        from_marker: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_loadorder::GlobalFormId;
    use sky_world::RefFlags;

    fn xf(position: [f32; 3], rotation: [f32; 3], scale: f32) -> Transform {
        Transform {
            position,
            rotation,
            scale,
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn model_matrix_is_translation_rotation_scale() {
        let m = model_matrix(&xf([10.0, 20.0, 30.0], [0.0, 0.0, 0.0], 2.0));
        assert!(close(
            m.transform_point3(Vec3::X),
            Vec3::new(12.0, 20.0, 30.0)
        ));
    }

    #[test]
    fn heading_is_clockwise_from_north() {
        // Z = pi/2 turns +Y (north) towards +X (east).
        let m = model_matrix(&xf([0.0; 3], [0.0, 0.0, std::f32::consts::FRAC_PI_2], 1.0));
        assert!(close(m.transform_vector3(Vec3::Y), Vec3::X));
        // Unit scale keeps handedness (no mirroring).
        assert!(m.determinant() > 0.0);
    }

    #[test]
    fn rotation_then_scale_then_translation_order() {
        let m = model_matrix(&xf(
            [5.0, 0.0, 0.0],
            [0.0, 0.0, std::f32::consts::FRAC_PI_2],
            3.0,
        ));
        assert!(close(m.transform_point3(Vec3::Y), Vec3::new(8.0, 0.0, 0.0)));
    }

    #[test]
    fn disabled_refs_are_hidden() {
        let mut f = RefFlags::default();
        assert!(is_visible(&f));
        f.initially_disabled = true;
        assert!(!is_visible(&f));
    }

    #[test]
    fn colour_unpacks_rgb_bytes() {
        assert!(close(
            color(0xFF_00_80_FF),
            Vec3::new(1.0, 128.0 / 255.0, 0.0)
        ));
    }

    #[test]
    fn sun_points_down_and_along_heading() {
        let d = sun_direction(90, 45);
        assert!(d.z < 0.0 && d.x > 0.0 && d.y.abs() < 1e-6);
        assert!((d.length() - 1.0).abs() < 1e-5);
        assert!(close(sun_direction(0, 0), Vec3::Y));
    }

    #[test]
    fn fog_requires_a_range() {
        let l = CellLighting {
            fog_near: 100.0,
            fog_far: 100.0,
            ..CellLighting::default()
        };
        assert!(cell_lighting(Some(&l)).fog.is_none());
        let l = CellLighting {
            fog_far: 500.0,
            ..l
        };
        assert_eq!(cell_lighting(Some(&l)).fog.map(|f| f.far), Some(500.0));
        assert_eq!(cell_lighting(None), Lighting::default());
    }

    #[test]
    fn fog_maps_40_and_92_byte_variants() {
        // 40/64 bytes: one colour, power as stored, max unset.
        let l = CellLighting {
            fog_near_color: 0x0000_00FF,
            fog_near: 10.0,
            fog_far: 500.0,
            fog_power: 1.5,
            ..CellLighting::default()
        };
        let f = cell_lighting(Some(&l)).fog.unwrap();
        assert_eq!((f.near, f.far, f.power, f.max), (10.0, 500.0, 1.5, 0.0));
        assert_eq!(f.near_color, Vec3::X);
        assert_eq!(f.far_color, Vec3::X);
        // 92 bytes: separate far colour and fog max.
        let l = CellLighting {
            extra: Some(sky_records::world::CellLightingExtra {
                fog_far_color: 0x00FF_0000,
                fog_max: 0.6,
                ..Default::default()
            }),
            ..l
        };
        let f = cell_lighting(Some(&l)).fog.unwrap();
        assert_eq!(f.far_color, Vec3::Z);
        assert_eq!(f.max, 0.6);
        assert_eq!(f.clear_color(), Vec3::Z);
    }

    fn light(radius: u32, ovr: Option<f32>, color: u32, disabled: bool) -> LightInstance {
        LightInstance {
            reference: GlobalFormId::new(1, 1),
            base: GlobalFormId::new(1, 2),
            data: sky_records::items::LightData {
                radius,
                color,
                ..Default::default()
            },
            fade: 1.0,
            radius_override: ovr,
            model: None,
            transform: xf([1.0, 2.0, 3.0], [0.0; 3], 1.0),
            flags: RefFlags {
                initially_disabled: disabled,
                ..RefFlags::default()
            },
        }
    }

    #[test]
    fn light_flags_fade_and_falloff() {
        let c = 0x0000_80FF;
        let mut l = light(512, None, c, false);
        l.fade = 0.5;
        l.data.falloff_exponent = 2.0;
        let p = point_light(&l).unwrap();
        assert!(close(p.color, Vec3::new(1.0, 128.0 / 255.0, 0.0) * 0.5));
        assert_eq!(p.falloff, 2.0);
        l.data.falloff_exponent = 0.0;
        assert_eq!(point_light(&l).unwrap().falloff, 1.0);
        l.data.flags = LIGHT_NEGATIVE;
        assert!(point_light(&l).unwrap().color.x < 0.0);
        l.data.flags = LIGHT_OFF_BY_DEFAULT;
        assert!(point_light(&l).is_none());
    }

    #[test]
    fn point_lights_use_positive_override_and_skip_hidden_or_dark() {
        let c = 0x0000_80FF;
        assert_eq!(
            point_light(&light(512, Some(64.0), c, false)).map(|l| l.radius),
            Some(64.0)
        );
        assert_eq!(
            point_light(&light(512, Some(-9.0), c, false)).map(|l| l.radius),
            Some(512.0)
        );
        assert_eq!(
            point_light(&light(512, None, c, false)).map(|l| l.position),
            Some(Vec3::new(1.0, 2.0, 3.0))
        );
        assert!(point_light(&light(512, None, c, true)).is_none());
        assert!(point_light(&light(0, None, c, false)).is_none());
        assert!(point_light(&light(512, None, 0, false)).is_none());
    }

    fn inst(
        base: u32,
        model: &str,
        pos: [f32; 3],
        rot_z: f32,
        disabled: bool,
    ) -> sky_world::Instance {
        sky_world::Instance {
            reference: GlobalFormId::new(0, 1),
            base: GlobalFormId::new(0, base),
            base_type: sky_esp::Signature(*b"STAT"),
            model: model.into(),
            base_flags: 0,
            transform: xf(pos, [0.0, 0.0, rot_z], 1.0),
            flags: RefFlags {
                initially_disabled: disabled,
                ..RefFlags::default()
            },
        }
    }

    fn cell(instances: Vec<sky_world::Instance>) -> CellScene {
        CellScene {
            id: GlobalFormId::new(0, 9),
            edid: "Test".into(),
            lighting: None,
            water: None,
            instances,
            lights: Vec::new(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn instances_drop_flagged_markers() {
        let mut marker = inst(0x3b, "meshes/markerx.nif", [0.0; 3], 0.0, false);
        marker.base_flags = sky_world::RECORD_IS_MARKER;
        let mut furn = inst(
            0x3c,
            "meshes/furniture/counterleanmarker.nif",
            [0.0; 3],
            0.0,
            false,
        );
        furn.base_type = sky_esp::Signature(*b"FURN");
        furn.base_flags = sky_world::RECORD_IS_MARKER;
        let mut trap = inst(0x3d, "meshes/traps/beartrap01.nif", [0.0; 3], 0.0, false);
        trap.base_type = sky_esp::Signature(*b"ACTI");
        let s = cell(vec![marker, furn, trap]);
        let v = instances(&s);
        assert_eq!(v.len(), 1);
        assert!(v[0].model.contains("beartrap"));
    }

    #[test]
    fn instances_drop_disabled() {
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [1.0, 0.0, 0.0], 0.0, false),
            inst(0x101, "meshes/b.nif", [2.0, 0.0, 0.0], 0.0, true),
        ]);
        let v = instances(&s);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].model, "meshes/a.nif");
    }

    #[test]
    fn spawn_prefers_heading_marker_and_faces_its_heading() {
        // Heading pi/2 faces +X, which is camera yaw 0.
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [1000.0, 0.0, 0.0], 0.0, false),
            inst(
                0x34,
                "meshes/markerxheading.nif",
                [10.0, 20.0, 30.0],
                std::f32::consts::FRAC_PI_2,
                false,
            ),
        ]);
        let sp = spawn(&s);
        assert!(sp.from_marker);
        assert!(close(sp.position, Vec3::new(10.0, 20.0, 30.0 + EYE_HEIGHT)));
        assert!(sp.yaw.abs() < 1e-6);
    }

    #[test]
    fn spawn_falls_back_to_the_centre() {
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [0.0, 0.0, 0.0], 0.0, false),
            inst(0x101, "meshes/b.nif", [100.0, 40.0, 10.0], 0.0, false),
        ]);
        let sp = spawn(&s);
        assert!(!sp.from_marker);
        assert!(close(sp.position, Vec3::new(50.0, 20.0, 5.0 + EYE_HEIGHT)));
        assert_eq!(spawn(&cell(Vec::new())).position, Vec3::Z * EYE_HEIGHT);
    }
}
