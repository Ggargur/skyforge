//! Water glue: `WATR` records to the renderer's [`WaterStyle`] and cell
//! water to planes.
//!
//! The conversion constants (UV scale per noise layer, scroll speed per
//! `WATR` wind speed unit, depth range) are not documented anywhere public;
//! they were tuned by eye against the original's look and are marked as
//! such. The colours, wind directions and speeds, and the `DefaultWater`
//! fallback are data. Everything else (fog far as depth range, opacity 0.9)
//! is not faithful: see the unverified notes in `sky_records::water`.

use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_render::{WaterLayer, WaterPlane, WaterStyle};
use sky_world::{CELL_SIZE, WaterType, World};

/// Opt-in water features that are off by default because their semantics
/// are unverified (see #36).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WaterOptions {
    /// Draw a plane for interiors with the has-water flag (at `XCLW`).
    pub interior_planes: bool,
    /// Draw `BSWaterShaderProperty` meshes with the default water style.
    pub nif_meshes: bool,
}

/// UV units per world unit of the three noise layers (tuned by eye).
pub const LAYER_SCALES: [f32; 3] = [1.0 / 2048.0, 1.0 / 1024.0, 1.0 / 640.0];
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
            scale: LAYER_SCALES[i],
            amplitude: v.amplitude_scale(i) * AMPLITUDE_SCALE,
        }
    });
    WaterStyle {
        name: w.edid.clone(),
        shallow: rgb(v.shallow_color),
        deep: rgb(v.deep_color),
        reflection: rgb(v.reflection_color),
        depth_range: (v.fog_far * 0.25).clamp(96.0, 512.0),
        // Offset 28 reads 0 in every record: unverified, not used.
        fog_near: 0.0,
        fog_far: v.fog_far.max(1.0),
        fog_amount: v.fog_amount.clamp(0.0, 1.0),
        fresnel_amount: v.fresnel_amount.clamp(0.0, 1.0),
        reflectivity: v.reflectivity.clamp(0.0, 1.0),
        specular_power: v.sun_specular_power.max(1.0),
        opacity: 0.9,
        layers,
        noise_texture: w.noise_textures.first().cloned(),
    }
}

/// Resolves and converts water type `id`; `None` when it cannot be read.
pub fn style_of(world: &World<'_>, id: sky_loadorder::GlobalFormId) -> Option<Arc<WaterStyle>> {
    world.water_type(id).ok().map(|w| Arc::new(style(&w)))
}

/// The style of `DefaultWater`, used for NIF water meshes.
pub fn default_style(world: &World<'_>) -> Option<Arc<WaterStyle>> {
    world.default_water().and_then(|id| style_of(world, id))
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

    fn water() -> WaterType {
        WaterType {
            id: GlobalFormId::new(0, 0x18),
            edid: "DefaultWater".into(),
            opacity: 255,
            flags: 0,
            noise_textures: vec!["textures/water/defaultwater.dds".into(); 3],
            visual: WaterVisual {
                shallow_color: [0x26, 0x27, 0x18, 0],
                deep_color: [5, 0x0e, 0x12, 0],
                reflection_color: [0x77, 0x8c, 0x9d, 0],
                fog_far: 1021.0,
                fog_amount: 0.8,
                sun_specular_power: 90.0,
                wind_direction: [90.0, 0.0, 180.0],
                wind_speed: [0.02, 0.01, 0.1],
                tail: vec![0.5; 26],
                ..WaterVisual::default()
            },
        }
    }

    #[test]
    fn unverified_water_features_are_off_by_default() {
        let o = WaterOptions::default();
        assert!(!o.interior_planes && !o.nif_meshes);
    }

    #[test]
    fn style_carries_colours_and_scroll_directions() {
        let s = style(&water());
        assert_eq!(s.name, "DefaultWater");
        assert!((s.shallow.x - 0x26 as f32 / 255.0).abs() < 1e-6);
        assert!((s.deep.z - 0x12 as f32 / 255.0).abs() < 1e-6);
        assert_eq!(
            s.noise_texture.as_deref(),
            Some("textures/water/defaultwater.dds")
        );
        // 90 degrees compass heading scrolls toward +X, 0 toward +Y, 180 to -Y.
        assert!(s.layers[0].velocity.x > 0.0 && s.layers[0].velocity.y.abs() < 1e-6);
        assert!(s.layers[1].velocity.y > 0.0 && s.layers[1].velocity.x.abs() < 1e-6);
        assert!(s.layers[2].velocity.y < 0.0);
        assert!((s.depth_range - 255.25).abs() < 1e-3);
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
}
