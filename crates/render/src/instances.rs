//! Text instance lists: one `model-path m0 m1 ... m15` per line.
//!
//! The 16 floats are the model → world matrix in **column-major** order
//! (`glam::Mat4::from_cols_array`), so the translation is `m12 m13 m14`.
//! A world exporter builds it as `T * R * S`, with `R` the reference's
//! rotation matrix as applied to column vectors (`R * p`). Blank lines and
//! lines starting with `#` are ignored; the path may contain spaces.

use glam::Mat4;

use crate::batch::Instance;
use crate::error::{RenderError, Result};

/// Parses an instance list.
pub fn parse_instances(text: &str) -> Result<Vec<Instance>> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let err = |msg: String| RenderError::InstanceLine { line: i + 1, msg };
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 17 {
            return Err(err(format!(
                "expected a path and 16 floats, got {} fields",
                tokens.len()
            )));
        }
        let (path, nums) = tokens.split_at(tokens.len() - 16);
        let mut m = [0f32; 16];
        for (slot, t) in m.iter_mut().zip(nums) {
            *slot = t.parse().map_err(|_| err(format!("not a number: {t:?}")))?;
        }
        out.push(Instance::new(path.join(" "), Mat4::from_cols_array(&m)));
    }
    Ok(out)
}

/// Formats one instance line (inverse of [`parse_instances`]).
pub fn format_instance(inst: &Instance) -> String {
    let mut s = inst.model.clone();
    for v in inst.transform.to_cols_array() {
        s.push(' ');
        s.push_str(&v.to_string());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn parses_column_major_translation() {
        let text = "meshes\\clutter\\barrel01.nif 1 0 0 0  0 1 0 0  0 0 1 0  10 20 30 1\n";
        let v = parse_instances(text).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].model, "meshes\\clutter\\barrel01.nif");
        assert_eq!(
            v[0].transform.transform_point3(Vec3::ZERO),
            Vec3::new(10.0, 20.0, 30.0)
        );
    }

    #[test]
    fn skips_blank_and_comment_lines_and_keeps_spaces_in_paths() {
        let text = "# header\n\nmeshes/a b.nif 1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1\n";
        let v = parse_instances(text).unwrap();
        assert_eq!(v[0].model, "meshes/a b.nif");
        assert_eq!(v[0].transform, Mat4::IDENTITY);
    }

    #[test]
    fn reports_line_numbers() {
        let e = parse_instances("\nmeshes/a.nif 1 2 3").unwrap_err();
        assert!(matches!(e, RenderError::InstanceLine { line: 2, .. }));
        let e = parse_instances("a.nif 1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 x").unwrap_err();
        assert!(e.to_string().contains("not a number"));
    }

    #[test]
    fn round_trips() {
        let inst = Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/x.nif".into(),
            transform: Mat4::from_scale_rotation_translation(
                Vec3::splat(2.0),
                glam::Quat::from_rotation_z(0.5),
                Vec3::new(1.0, 2.0, 3.0),
            ),
            emittance: None,
            still: false,
        };
        let back = parse_instances(&format_instance(&inst)).unwrap();
        assert_eq!(back, vec![inst]);
    }
}
