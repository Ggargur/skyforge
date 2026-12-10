//! Placed references against the landscape (issues #148 and #161): ground
//! pieces (roads, tundra land, rocks) are authored to sit on the land, so
//! the convention that turns a reference's stored Euler angles into a model
//! matrix must bring their vertices close to the landscape heights.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test placement_real -- --ignored --nocapture
//! ```

use std::collections::HashMap;
use std::path::PathBuf;

use glam::{Mat4, Vec3};
use sky_game::adapt::model_matrix;
use sky_game::exterior::open_worldspace;
use sky_loadorder::GlobalFormId;
use sky_nif::Nif;
use sky_world::Transform;

const CELL: f32 = 4096.0;
const SPACING: f32 = 128.0;

/// `rocktundraland01.nif` east of the Whiterun stables (`Skyrim.esm`
/// `00042498`), stored with a turn of 180 degrees and a tilt of about 10
/// degrees about X and Y: the floating sheet of #148.
const STABLES_TUNDRA_LAND: GlobalFormId = GlobalFormId(0x0004_2498);

/// Heights of loaded landscapes by grid cell, sampled bilinearly.
struct Land(HashMap<(i32, i32), Vec<f32>>);

impl Land {
    fn height(&self, x: f32, y: f32) -> Option<f32> {
        let (cx, cy) = ((x / CELL).floor() as i32, (y / CELL).floor() as i32);
        let h = self.0.get(&(cx, cy))?;
        let u = (x - cx as f32 * CELL) / SPACING;
        let v = (y - cy as f32 * CELL) / SPACING;
        let (i, j) = ((u.floor() as usize).min(31), (v.floor() as usize).min(31));
        let (fu, fv) = (u - i as f32, v - j as f32);
        let g = |a: usize, b: usize| h[b * 33 + a];
        Some(
            g(i, j) * (1.0 - fu) * (1.0 - fv)
                + g(i + 1, j) * fu * (1.0 - fv)
                + g(i, j + 1) * (1.0 - fu) * fv
                + g(i + 1, j + 1) * fu * fv,
        )
    }

    /// Median vertical distance from `points` placed by `m` to the land.
    fn median_gap(&self, points: &[Vec3], m: Mat4) -> Option<f32> {
        let mut d: Vec<f32> = points
            .iter()
            .filter_map(|p| {
                let w = m.transform_point3(*p);
                self.height(w.x, w.y).map(|z| (w.z - z).abs())
            })
            .collect();
        if d.is_empty() {
            return None;
        }
        d.sort_by(f32::total_cmp);
        Some(d[d.len() / 2])
    }
}

/// Every shape vertex of `model` in model space.
fn model_points(vfs: &sky_vfs::Vfs, model: &str) -> Vec<Vec3> {
    let Ok(bytes) = vfs.read(model) else {
        return Vec::new();
    };
    let Ok(nif) = Nif::parse(&bytes) else {
        return Vec::new();
    };
    nif.meshes()
        .flatten()
        .flat_map(|m| {
            let t = m.transform;
            m.positions.into_iter().map(move |p| Vec3::from(t.apply(p)))
        })
        .collect()
}

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

/// The tilted ground pieces of the Whiterun plains lie closer to the land
/// with their stored tilt applied than with it dropped, and the tundra
/// land piece by the stables lies on the land instead of floating.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn tilted_ground_pieces_lie_on_the_landscape() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (4, -3)).expect("Tamriel");
    let mut land = Land(HashMap::new());
    let mut tilted = Vec::new();
    for y in -8..=2 {
        for x in -1..=9 {
            let Some(c) = setup.world.exterior(setup.worldspace, x, y).expect("cell") else {
                continue;
            };
            if let Some(h) = c.land.as_ref().and_then(|l| l.heights.clone()) {
                land.0.insert((x, y), h);
            }
            tilted.extend(c.scene.instances.into_iter().filter(|i| {
                let [rx, ry, _] = i.transform.rotation;
                i.model.starts_with("meshes/landscape/")
                    && (rx.sin().abs() > 0.15 || ry.sin().abs() > 0.15)
            }));
        }
    }

    let mut points: HashMap<String, Vec<Vec3>> = HashMap::new();
    let (mut placed, mut flat, mut n) = (0.0, 0.0, 0);
    let mut stables = None;
    for i in &tilted {
        let pts = points
            .entry(i.model.to_string())
            .or_insert_with(|| model_points(&setup.vfs, &i.model));
        if pts.is_empty() {
            continue;
        }
        let heading_only = Transform {
            rotation: [0.0, 0.0, i.transform.rotation[2]],
            ..i.transform
        };
        let (Some(a), Some(b)) = (
            land.median_gap(pts, model_matrix(&i.transform)),
            land.median_gap(pts, model_matrix(&heading_only)),
        ) else {
            continue;
        };
        placed += a;
        flat += b;
        n += 1;
        if i.reference == STABLES_TUNDRA_LAND {
            stables = Some(a);
        }
    }
    let (placed, flat) = (placed / n as f32, flat / n as f32);
    println!(
        "{n} tilted ground pieces: mean median gap {placed:.1} placed, {flat:.1} tilt dropped; \
         stables piece {stables:?}"
    );
    assert!(n > 500, "only {n} tilted ground pieces");
    assert!(
        placed < 0.85 * flat,
        "the stored tilt moves ground pieces away from the land ({placed:.1} against {flat:.1})"
    );
    let stables = stables.expect("the tundra land piece by the stables");
    assert!(
        stables < 150.0,
        "the stables piece floats {stables:.1} units off the land"
    );
}
