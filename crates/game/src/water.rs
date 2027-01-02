//! Water glue: `WATR` records to the renderer's [`WaterStyle`] and cell
//! water to planes.
//!
//! The colours, fog distances and amount, fresnel, reflectivity, the
//! reflection and refraction magnitudes, the depth properties, sun
//! specular, the three noise textures with their UV scales, wind
//! directions and speeds, and the `DefaultWater` fallback are data (field
//! names from xEdit, see `sky_records::water`; meanings from the Creation
//! Kit wiki's `WaterType` page, see `sky_render::water`). Two conversion
//! constants are not documented anywhere public and were tuned by eye: the
//! scroll speed per wind speed unit and the normal strength per amplitude
//! unit.
//!
//! Seen from under the water (#204): the under-water fog (`DNAM` 140,
//! 144, 148), the water's image space (`INAM`, reduced to the colour
//! grade of its `CNAM` and `TNAM`, see [`color_grade`]) and the related waters
//! (`GNAM`: daytime, nighttime, underwater; each one step deep) come with
//! the style ([`style_of`]).

use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_render::{
    ColorGrade, DepthProperties, RelatedWaters, UnderFog, WaterLayer, WaterPlane, WaterStyle,
};
use sky_world::{CELL_SIZE, Grading, Related, WaterType, World};

/// Water features and their defaults: NIF water meshes are drawn, interior
/// planes are opt-in. Every vanilla interior with the has-water flag has
/// `XCLW` exactly 0 (a CK default, not authored water: the real pools are
/// placed water meshes at their own heights), and in 46 of them the
/// player's head starts under a plane at 0 (#36).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaterOptions {
    /// Draw a plane for interiors with the has-water flag (at `XCLW`).
    pub interior_planes: bool,
    /// Draw `BSWaterShaderProperty` meshes (streams, pools) with the
    /// worldspace or default water type.
    pub nif_meshes: bool,
}

impl Default for WaterOptions {
    fn default() -> Self {
        WaterOptions {
            interior_planes: false,
            nif_meshes: true,
        }
    }
}

/// UV units per second per `WATR` wind speed unit (tuned by eye).
pub const SCROLL_PER_WIND_SPEED: f32 = 0.35;
/// Normal strength per layer amplitude (tuned by eye).
pub const AMPLITUDE_SCALE: f32 = 0.55;

fn rgb(c: [u8; 4]) -> Vec3 {
    Vec3::new(f32::from(c[0]), f32::from(c[1]), f32::from(c[2])) / 255.0
}

/// The renderer style of a resolved water type.
pub fn style(w: &WaterType) -> WaterStyle {
    let v = &w.visual;
    let layers = std::array::from_fn(|i| {
        let deg = v.wind_direction[i].to_radians();
        // Compass heading: 0 north (+Y), clockwise.
        let dir = Vec2::new(deg.sin(), deg.cos());
        WaterLayer {
            velocity: dir * v.wind_speed[i] * SCROLL_PER_WIND_SPEED,
            // The noise UV scale is the world size of one texture repeat.
            // 0 (blood water's layer 1, whose amplitude is 0 too) turns the
            // layer off rather than repeating every world unit.
            scale: 1.0 / v.uv_scale(i).max(1.0),
            amplitude: if v.uv_scale(i) > 0.0 {
                v.amplitude_scale(i) * AMPLITUDE_SCALE
            } else {
                0.0
            },
        }
    });
    WaterStyle {
        name: w.edid.clone(),
        shallow: rgb(v.shallow_color),
        deep: rgb(v.deep_color),
        reflection: rgb(v.reflection_color),
        fog_near: v.fog_near,
        fog_far: v.fog_far.max(v.fog_near + 1.0),
        fog_amount: v.fog_amount().clamp(0.0, 1.0),
        fresnel_amount: v.fresnel_amount.clamp(0.0, 1.0),
        reflectivity: v.reflectivity.clamp(0.0, 1.0),
        reflection_magnitude: v.reflection_magnitude().clamp(0.0, 1.0),
        refraction_magnitude: v.refraction_magnitude().max(0.0),
        depth: {
            let [reflections, refraction, normals, specular] =
                v.depth_properties().map(|d| d.clamp(0.0, 1.0));
            DepthProperties {
                reflections,
                refraction,
                normals,
                specular,
            }
        },
        under_fog: {
            // Not a number (a hostile record): the defaults.
            let d = UnderFog::default();
            let fin = |v: f32, default: f32| if v.is_finite() { v } else { default };
            let [amount, near, far] = v.under_fog();
            let (amount, near, far) = (fin(amount, d.amount), fin(near, d.near), fin(far, d.far));
            UnderFog {
                amount: amount.clamp(0.0, 1.0),
                near,
                far: far.max(near + 1.0),
            }
        },
        sun_specular_power: v.sun_specular_power.max(1.0),
        sun_specular_magnitude: v.sun_specular_magnitude().max(0.0),
        layers,
        image_space: None,
        related: RelatedWaters::default(),
        // One texture per layer; a record with fewer repeats its first.
        noise_textures: std::array::from_fn(|i| {
            w.noise_textures
                .get(i)
                .or(w.noise_textures.first())
                .cloned()
        }),
    }
}

/// The colour grade of a place's or a water's image space: saturation,
/// brightness and contrast of its `CNAM`, the tint of its `TNAM`
/// ([`Grading`] keeps them in range).
pub fn color_grade(g: &Grading) -> ColorGrade {
    ColorGrade {
        saturation: g.saturation,
        brightness: g.brightness,
        contrast: g.contrast,
        tint: Vec3::from_array(g.tint),
        tint_amount: g.tint_amount,
        ..ColorGrade::default()
    }
}

/// [`color_grade`] of a cell's or a weather's image space, its contrast
/// left out: no public source says what the original scales around
/// (TODO(unverified), #421), and around the grade pass's 0.5 the vanilla
/// contrasts turn nights outdoors black.
pub fn place_grade(g: &Grading) -> ColorGrade {
    ColorGrade {
        contrast: 1.0,
        ..color_grade(g)
    }
}

/// The style of water type `id` with its image space but without its
/// related waters; `None` when it cannot be read.
fn plain_style_of(
    world: &World<'_>,
    id: sky_loadorder::GlobalFormId,
) -> Option<(WaterStyle, WaterType)> {
    let w = world.water_type(id).ok()?;
    let mut st = style(&w);
    st.image_space = w
        .image_space
        .and_then(|i| world.image_space(i).ok())
        .map(|i| color_grade(&Grading::from(&i)));
    Some((st, w))
}

/// Names the related waters of `w` (`GNAM`) on `style`, each looked up
/// by `lookup` as a style without related waters of its own.
pub fn with_related(
    mut style: WaterStyle,
    w: &WaterType,
    lookup: impl Fn(sky_loadorder::GlobalFormId) -> Option<WaterStyle>,
) -> WaterStyle {
    let get = |i: usize| w.related[i].and_then(&lookup).map(Arc::new);
    style.related = RelatedWaters {
        daytime: get(Related::DAYTIME),
        nighttime: get(Related::NIGHTTIME),
        underwater: get(Related::UNDERWATER),
    };
    style
}

/// Resolves and converts water type `id`, with its image space and
/// related waters; `None` when it cannot be read.
pub fn style_of(world: &World<'_>, id: sky_loadorder::GlobalFormId) -> Option<Arc<WaterStyle>> {
    let (st, w) = plain_style_of(world, id)?;
    Some(Arc::new(with_related(st, &w, |r| {
        plain_style_of(world, r).map(|p| p.0)
    })))
}

/// The style of `DefaultWater`, used for NIF water meshes whose
/// activator names no water type.
pub fn default_style(world: &World<'_>) -> Option<Arc<WaterStyle>> {
    world.default_water().and_then(|id| style_of(world, id))
}

/// Every water type of the load order that resolves, by raw global form
/// id: the styles water activators (`ACTI` `WNAM`) name, for
/// [`sky_render::Scene::set_water_type`] (#110). A few dozen records.
pub fn water_types(world: &World<'_>) -> Vec<(u64, Arc<WaterStyle>)> {
    world
        .ids_with_signature(*b"WATR")
        .into_iter()
        .filter_map(|id| Some((id.0, style_of(world, id)?)))
        .collect()
}

/// Hands the NIF water styles to `scene`: the default for meshes without
/// a water type, and every water type.
pub fn set_mesh_water(
    scene: &mut dyn crate::sink::SceneSink,
    default: Option<Arc<WaterStyle>>,
    types: &[(u64, Arc<WaterStyle>)],
) {
    if let Some(s) = default {
        scene.set_water_mesh_style(s);
    }
    for (id, s) in types {
        scene.set_water_type(*id, Arc::clone(s));
    }
}

/// A cell's water plane for the renderer: the grid cell's rectangle at the
/// cell's water height.
pub fn exterior_plane(
    water: &sky_world::CellWater,
    style: Arc<WaterStyle>,
    grid: (i32, i32),
) -> WaterPlane {
    let min = Vec2::new(grid.0 as f32, grid.1 as f32) * CELL_SIZE;
    WaterPlane {
        min,
        max: min + Vec2::splat(CELL_SIZE),
        height: water.height,
        style,
    }
}

/// Whether a plane at `height` can show: false when every landscape height
/// of the cell is above it (the terrain hides it; this is the case for the
/// worldspace default water, far below the land).
pub fn plane_visible(height: f32, land_min: Option<f32>) -> bool {
    land_min.is_none_or(|m| m < height)
}

/// An interior water plane: the bounds of the placed instances, padded.
pub fn interior_plane(
    height: f32,
    style: Arc<WaterStyle>,
    bounds: Option<(Vec2, Vec2)>,
) -> WaterPlane {
    const PAD: f32 = 1024.0;
    const MIN_HALF: f32 = 2048.0;
    let (lo, hi) = bounds.unwrap_or((Vec2::ZERO, Vec2::ZERO));
    let centre = (lo + hi) * 0.5;
    let half = ((hi - lo) * 0.5 + Vec2::splat(PAD)).max(Vec2::splat(MIN_HALF));
    WaterPlane {
        min: centre - half,
        max: centre + half,
        height,
        style,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_loadorder::GlobalFormId;
    use sky_records::water::WaterVisual;
    use sky_world::ImageSpace;

    /// DNAM offsets 124.. of Update.esm's `DefaultWater`: fog amount 0.7
    /// (132), UV scales 1920, 6703, 488 (172..180), sun specular
    /// magnitude 1 (204).
    fn tail() -> Vec<f32> {
        let mut t = vec![0.5; 26];
        let mut put = |off: usize, v: f32| t[(off - 124) / 4] = v;
        put(132, 0.7);
        // Refraction magnitude 40, reflection magnitude 0.42, depth
        // properties 0.3, 0.95, 0.1, 0.9.
        put(152, 40.0);
        put(196, 0.42);
        put(208, 0.3);
        put(212, 0.95);
        put(216, 0.1);
        put(220, 0.9);
        put(172, 1920.0);
        put(176, 6703.0);
        put(180, 488.0);
        put(204, 1.0);
        t
    }

    fn water() -> WaterType {
        WaterType {
            image_space: None,
            related: [None; 3],
            id: GlobalFormId::new(0, 0x18),
            edid: "DefaultWater".into(),
            opacity: 255,
            flags: 0,
            noise_textures: vec!["textures/water/defaultwater.dds".into(); 3],
            visual: WaterVisual {
                shallow_color: [0x26, 0x27, 0x18, 0],
                deep_color: [5, 0x0e, 0x12, 0],
                reflection_color: [0x77, 0x8c, 0x9d, 0],
                sun_specular_power: 1021.0,
                reflectivity: 0.8,
                fresnel_amount: 0.1,
                fog_near: -10.0,
                fog_far: 150.0,
                wind_direction: [90.0, 0.0, 180.0],
                wind_speed: [0.02, 0.01, 0.1],
                tail: tail(),
                ..WaterVisual::default()
            },
        }
    }

    #[test]
    fn nif_water_is_on_and_interior_planes_are_opt_in() {
        let o = WaterOptions::default();
        assert!(!o.interior_planes && o.nif_meshes);
    }

    #[test]
    fn style_carries_colours_and_scroll_directions() {
        let s = style(&water());
        assert_eq!(s.name, "DefaultWater");
        assert!((s.shallow.x - 0x26 as f32 / 255.0).abs() < 1e-6);
        assert!((s.deep.z - 0x12 as f32 / 255.0).abs() < 1e-6);
        assert_eq!(
            s.noise_textures[2].as_deref(),
            Some("textures/water/defaultwater.dds")
        );
        // 90 degrees compass heading scrolls toward +X, 0 toward +Y, 180 to -Y.
        assert!(s.layers[0].velocity.x > 0.0 && s.layers[0].velocity.y.abs() < 1e-6);
        assert!(s.layers[1].velocity.y > 0.0 && s.layers[1].velocity.x.abs() < 1e-6);
        assert!(s.layers[2].velocity.y < 0.0);
        // Fog and reflection come straight from the record.
        assert_eq!((s.fog_near, s.fog_far, s.fog_amount), (-10.0, 150.0, 0.7));
        assert_eq!((s.fresnel_amount, s.reflectivity), (0.1, 0.8));
        assert_eq!(
            (s.sun_specular_power, s.sun_specular_magnitude),
            (1021.0, 1.0)
        );
        // One noise repeat per UV scale world units.
        assert!((1.0 / s.layers[0].scale - 1920.0).abs() < 1e-2);
        assert!((1.0 / s.layers[1].scale - 6703.0).abs() < 1e-1);
        assert!((1.0 / s.layers[2].scale - 488.0).abs() < 1e-2);
        // A UV scale of 0 turns its layer off.
        let mut w = water();
        w.visual.tail[(176 - 124) / 4] = 0.0;
        assert_eq!(style(&w).layers[1].amplitude, 0.0);
        assert!(style(&w).layers[0].amplitude > 0.0);
    }

    #[test]
    fn style_carries_reflection_refraction_and_depth_properties() {
        let s = style(&water());
        assert_eq!(s.refraction_magnitude, 40.0);
        assert_eq!(s.reflection_magnitude, 0.42);
        assert_eq!(
            (
                s.depth.reflections,
                s.depth.refraction,
                s.depth.normals,
                s.depth.specular
            ),
            (0.3, 0.95, 0.1, 0.9)
        );
        // Out-of-range values are clamped: a magnitude is a share.
        let mut w = water();
        w.visual.tail[(196 - 124) / 4] = 3.0;
        w.visual.tail[(208 - 124) / 4] = -1.0;
        let s = style(&w);
        assert_eq!((s.reflection_magnitude, s.depth.reflections), (1.0, 0.0));
    }

    #[test]
    fn each_noise_layer_has_its_own_texture() {
        let mut w = water();
        w.noise_textures = vec![
            "textures/water/a.dds".into(),
            "textures/water/b.dds".into(),
            "textures/water/c.dds".into(),
        ];
        let s = style(&w);
        assert_eq!(
            s.noise_textures.each_ref().map(|t| t.as_deref()),
            [
                Some("textures/water/a.dds"),
                Some("textures/water/b.dds"),
                Some("textures/water/c.dds")
            ]
        );
        // Skyrim.esm records with a single NNAM repeat it.
        w.noise_textures.truncate(1);
        assert_eq!(
            style(&w).noise_textures[2].as_deref(),
            Some("textures/water/a.dds")
        );
        w.noise_textures.clear();
        assert_eq!(style(&w).noise_textures, [None, None, None]);
    }

    #[test]
    fn planes_cover_their_cell_and_hide_under_land() {
        let cw = sky_world::CellWater {
            height: -300.0,
            water_type: None,
        };
        let p = exterior_plane(&cw, Arc::default(), (2, -1));
        assert_eq!(p.min, Vec2::new(8192.0, -4096.0));
        assert_eq!(p.max, Vec2::new(12288.0, 0.0));
        assert_eq!(p.height, -300.0);
        assert!(plane_visible(10.0, Some(-5.0)));
        assert!(!plane_visible(-14000.0, Some(-5.0)));
        assert!(plane_visible(-14000.0, None));
    }

    #[test]
    fn interior_planes_pad_the_bounds_and_have_a_minimum_size() {
        let p = interior_plane(
            0.0,
            Arc::default(),
            Some((Vec2::new(0.0, 0.0), Vec2::new(10000.0, 2000.0))),
        );
        assert_eq!(p.min.x, -1024.0 - 0.0);
        assert!(p.max.x - p.min.x >= 12048.0);
        let small = interior_plane(0.0, Arc::default(), None);
        assert_eq!(small.max - small.min, Vec2::splat(4096.0));
    }

    #[test]
    fn style_carries_the_under_water_fog() {
        let mut w = water();
        // DNAM 140, 144, 148: amount, near plane, far plane.
        w.visual.tail[(140 - 124) / 4] = 0.9;
        w.visual.tail[(144 - 124) / 4] = -1400.0;
        w.visual.tail[(148 - 124) / 4] = 2000.0;
        let f = style(&w).under_fog;
        assert_eq!((f.amount, f.near, f.far), (0.9, -1400.0, 2000.0));
        // A far plane at or before the near one is widened, an amount
        // past 1 is a share.
        w.visual.tail[(148 - 124) / 4] = -2000.0;
        w.visual.tail[(140 - 124) / 4] = 7.0;
        let f = style(&w).under_fog;
        assert_eq!((f.amount, f.far), (1.0, -1399.0));
    }

    #[test]
    fn hostile_under_water_values_stay_numbers() {
        let mut w = water();
        for off in [140, 144, 148] {
            w.visual.tail[(off - 124) / 4] = f32::NAN;
        }
        let f = style(&w).under_fog;
        assert_eq!((f.amount, f.near, f.far), (1.0, 0.0, 1000.0));
        let mut i = ImageSpace {
            id: GlobalFormId::new(0, 1),
            edid: String::new(),
            cinematic: sky_records::imagespace::Cinematic {
                saturation: f32::NAN,
                brightness: f32::INFINITY,
                contrast: -3.0,
            },
            tint: sky_records::imagespace::Tint {
                amount: f32::NAN,
                color: [f32::NAN, 7.0, -1.0],
            },
        };
        let g = color_grade(&Grading::from(&i));
        assert_eq!(g.saturation, 1.0);
        assert_eq!(g.brightness, 1.0);
        assert_eq!(g.contrast, 0.0);
        assert_eq!((g.tint, g.tint_amount), (Vec3::new(0.0, 1.0, 0.0), 0.0));
        i.cinematic.brightness = 1.0e9;
        assert_eq!(color_grade(&Grading::from(&i)).brightness, 16.0);
    }

    #[test]
    fn an_image_space_is_a_colour_grade() {
        let i = ImageSpace {
            id: GlobalFormId::new(0, 0x946),
            edid: "UnderwaterImageSpace".into(),
            cinematic: sky_records::imagespace::Cinematic {
                saturation: 0.8,
                brightness: 1.0,
                contrast: 1.0,
            },
            tint: sky_records::imagespace::Tint {
                amount: 0.1,
                color: [0.48, 0.53, 0.52],
            },
        };
        let g = color_grade(&Grading::from(&i));
        assert_eq!((g.saturation, g.brightness, g.contrast), (0.8, 1.0, 1.0));
        assert_eq!(g.tint, Vec3::new(0.48, 0.53, 0.52));
        assert_eq!(g.tint_amount, 0.1);
        assert!(!g.is_identity());
    }

    #[test]
    fn the_related_waters_are_looked_up_by_their_slot_in_gnam() {
        let id = |n| GlobalFormId::new(0, n);
        let mut w = water();
        // Daytime unset (null), nighttime 0x20, underwater 0x30 (which
        // cannot be read).
        w.related = [None, Some(id(0x20)), Some(id(0x30))];
        let lookup = |r: GlobalFormId| {
            (r == id(0x20)).then(|| WaterStyle {
                name: "Night".into(),
                ..WaterStyle::default()
            })
        };
        let st = with_related(style(&w), &w, lookup);
        assert!(st.related.daytime.is_none());
        assert_eq!(st.related.nighttime.as_ref().unwrap().name, "Night");
        assert!(st.related.underwater.is_none());
        // Each related water is one step: it names none of its own.
        assert!(st.related.nighttime.unwrap().related == RelatedWaters::default());
    }
}
