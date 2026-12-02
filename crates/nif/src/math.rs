//! Minimal math types used by the scene graph.

/// Three floats (x, y, z).
pub type Vec3 = [f32; 3];
/// Row-major 3x3 rotation matrix, as stored on disk.
pub type Matrix33 = [[f32; 3]; 3];

/// Identity rotation.
pub const IDENTITY33: Matrix33 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Translation, rotation and uniform scale of a scene-graph object
/// relative to its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Matrix33,
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    /// The identity transform.
    pub const IDENTITY: Transform = Transform {
        translation: [0.0; 3],
        rotation: IDENTITY33,
        scale: 1.0,
    };

    /// Applies the transform to a point: `R * (s * p) + t`.
    pub fn apply(&self, p: Vec3) -> Vec3 {
        let r = &self.rotation;
        let s = self.scale;
        let mut out = self.translation;
        for (i, o) in out.iter_mut().enumerate() {
            *o += s * (r[i][0] * p[0] + r[i][1] * p[1] + r[i][2] * p[2]);
        }
        out
    }

    /// `self * child`: the child's transform expressed in this space.
    pub fn compose(&self, child: &Transform) -> Transform {
        let a = &self.rotation;
        let b = &child.rotation;
        let mut rotation = [[0.0; 3]; 3];
        for (i, row) in rotation.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        Transform {
            translation: self.apply(child.translation),
            rotation,
            scale: self.scale * child.scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_matches_sequential_apply() {
        let rot_z90 = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let parent = Transform {
            translation: [10.0, 0.0, 0.0],
            rotation: rot_z90,
            scale: 2.0,
        };
        let child = Transform {
            translation: [1.0, 2.0, 3.0],
            rotation: IDENTITY33,
            scale: 0.5,
        };
        let p = [1.0, 0.0, 0.0];
        let seq = parent.apply(child.apply(p));
        let comp = parent.compose(&child).apply(p);
        for i in 0..3 {
            assert!((seq[i] - comp[i]).abs() < 1e-5, "{seq:?} vs {comp:?}");
        }
    }
}
