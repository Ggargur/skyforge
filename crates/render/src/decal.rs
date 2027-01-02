//! Generated quads: decals (blood on the ground, on walls) and sprites
//! (the particles of a hit's spray), drawn through the scene by a model
//! key instead of a NIF.
//!
//! - A **decal** (`decal|<diffuse>|<normal>`) is a unit square in the XY
//!   plane facing +Z, lit, alpha-blended over the surface it lies on,
//!   with the decal depth bias and no depth writes. Its transform puts it
//!   on the surface and sizes it.
//! - A **sprite** (`sprite|<texture>|<u0>,<v0>,<u1>,<v1>|<r>,<g>,<b>,<a>`)
//!   is the same square, unlit (an effect surface: the texture times the
//!   colour) and showing the given part of its texture (one cell of an
//!   atlas). The caller turns it to the camera.
//!
//! Texture paths are as records store them (relative to `textures\`);
//! the key normalises them.

use sky_nif::Mesh;

use crate::material::{AlphaBlend, AlphaState, BlendFactor, Material, Shading, texture_path};
use crate::model::Model;

/// Key prefix of a decal quad.
pub const DECAL: &str = "decal|";
/// Key prefix of a sprite quad.
pub const SPRITE: &str = "sprite|";

/// The model key of a decal with these textures.
pub fn decal_key(diffuse: &str, normal: Option<&str>) -> String {
    let n = normal.and_then(texture_path).unwrap_or_default();
    format!("{DECAL}{}|{n}", texture_path(diffuse).unwrap_or_default())
}

/// The model key of a sprite showing `uv` (left, top, right, bottom) of
/// `texture` tinted `color` (RGBA, alpha the opacity).
pub fn sprite_key(texture: &str, uv: [f32; 4], color: [f32; 4]) -> String {
    let list = |v: [f32; 4]| format!("{},{},{},{}", v[0], v[1], v[2], v[3]);
    format!(
        "{SPRITE}{}|{}|{}",
        texture_path(texture).unwrap_or_default(),
        list(uv),
        list(color)
    )
}

/// Four finite numbers, comma-separated.
fn four(s: &str) -> Option<[f32; 4]> {
    let v: Vec<f32> = s.split(',').filter_map(|v| v.parse().ok()).collect();
    match v[..] {
        [a, b, c, d] if v.iter().all(|x| x.is_finite()) => Some([a, b, c, d]),
        _ => None,
    }
}

/// A unit square in the XY plane, facing +Z, showing `uv`.
fn quad(uv: [f32; 4]) -> Mesh {
    let [u0, v0, u1, v1] = uv;
    Mesh {
        positions: vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        tangents: vec![[1.0, 0.0, 0.0]; 4],
        bitangents: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[u0, v1], [u1, v1], [u1, v0], [u0, v0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        name: Some("quad".into()),
        ..Mesh::default()
    }
}

fn blended() -> AlphaState {
    AlphaState {
        blend: Some(AlphaBlend {
            src: BlendFactor::SrcAlpha,
            dst: BlendFactor::OneMinusSrcAlpha,
        }),
        test: None,
        no_sort: false,
    }
}

/// The model a decal or sprite key names; `None` for any other key.
pub fn model_for_key(key: &str) -> Option<Result<Model, String>> {
    if let Some(rest) = key.strip_prefix(DECAL) {
        let (diffuse, normal) = rest.split_once('|').unwrap_or((rest, ""));
        let mut m = Material {
            decal: true,
            z_write: false,
            alpha: blended(),
            ..Material::default()
        };
        m.textures.diffuse = (!diffuse.is_empty()).then(|| diffuse.to_owned());
        m.textures.normal = (!normal.is_empty()).then(|| normal.to_owned());
        return Some(
            Model::from_meshes([(quad([0.0, 0.0, 1.0, 1.0]), m)]).map_err(|e| e.to_string()),
        );
    }
    let rest = key.strip_prefix(SPRITE)?;
    let mut fields = rest.split('|');
    let texture = fields.next().unwrap_or_default();
    let uv = fields.next().and_then(four).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let [r, g, b, a] = fields.next().and_then(four).unwrap_or([1.0; 4]);
    let mut m = Material {
        shading: Shading::Effect,
        z_write: false,
        two_sided: true,
        vertex_alpha: false,
        alpha: blended(),
        emissive_color: [r, g, b],
        emissive_multiple: 1.0,
        opacity: a.clamp(0.0, 1.0),
        ..Material::default()
    };
    m.textures.diffuse = (!texture.is_empty()).then(|| texture.to_owned());
    let mut model = match Model::from_meshes([(quad(uv), m)]) {
        Ok(model) => model,
        Err(e) => return Some(Err(e.to_string())),
    };
    // A particle of its own, not a placed model's effect shape, which the
    // scene leaves to its effects and does not draw with the rest.
    for s in &mut model.shapes {
        s.effect = false;
    }
    Some(Ok(model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decal_keys_name_their_textures_and_load_a_blended_quad() {
        let key = decal_key("Blood\\DecalBloodBladeCut01.dds", None);
        assert_eq!(key, "decal|textures/blood/decalbloodbladecut01.dds|");
        let m = model_for_key(&key).expect("a decal key").expect("a model");
        assert_eq!(m.shapes.len(), 1);
        let s = &m.shapes[0];
        assert!(s.material.decal && !s.material.z_write && s.material.alpha.blend.is_some());
        assert_eq!(
            s.material.textures.diffuse.as_deref(),
            Some("textures/blood/decalbloodbladecut01.dds")
        );
        assert_eq!(s.material.textures.normal, None);
        let b = m.bounds.expect("bounds");
        assert!((b.max.x - 0.5).abs() < 1e-6 && b.max.z.abs() < 1e-6);
        let with_normal = decal_key("a.dds", Some("a_n.dds"));
        let m = model_for_key(&with_normal).unwrap().unwrap();
        assert_eq!(
            m.shapes[0].material.textures.normal.as_deref(),
            Some("textures/a_n.dds")
        );
    }

    #[test]
    fn sprite_keys_show_one_cell_unlit() {
        let key = sprite_key(
            "Effects\\Blood01.dds",
            [0.5, 0.0, 1.0, 0.5],
            [0.5, 0.0, 0.0, 0.8],
        );
        let m = model_for_key(&key).expect("a sprite key").expect("a model");
        let s = &m.shapes[0];
        assert_eq!(s.material.shading, Shading::Effect);
        // Drawn with what moves.
        assert!(!s.effect);
        assert_eq!(s.material.emissive_color, [0.5, 0.0, 0.0]);
        assert_eq!(s.material.opacity, 0.8);
        // The cell's corners.
        let uvs: Vec<[f32; 2]> = m.shapes[0].mesh.vertices.iter().map(|v| v.uv).collect();
        assert!(uvs.iter().any(|&[u, v]| u == 0.5 && v == 0.5), "{uvs:?}");
        assert!(uvs.iter().any(|&[u, v]| u == 1.0 && v == 0.0), "{uvs:?}");
        assert_eq!(
            s.material.textures.diffuse.as_deref(),
            Some("textures/effects/blood01.dds")
        );
        // A key without a usable cell shows the whole texture.
        let plain = model_for_key("sprite|textures/a.dds|x").unwrap().unwrap();
        assert_eq!(plain.shapes[0].material.emissive_color, [1.0; 3]);
        assert!(model_for_key("meshes/a.nif").is_none());
    }
}
