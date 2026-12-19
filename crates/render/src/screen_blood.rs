//! Blood on the screen: what the player sees of the blood on its own face
//! when it is hurt. The splats are quads on the screen (not in the
//! world), cut from a 2 by 2 atlas, drawn over the frame, the view model
//! included.

use bytemuck::{Pod, Zeroable};

/// Splats drawn at once, at most.
pub const MAX_SCREEN_SPLATS: usize = 32;

/// One splat of blood on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSplat {
    /// Its centre: from 0 to 1 across the screen and down it.
    pub center: [f32; 2],
    /// Its side, as a share of the screen's height.
    pub size: f32,
    /// How far it is turned, in radians.
    pub turn: f32,
    /// 0 (clear) to 1.
    pub opacity: f32,
    /// Which of the atlas's four pictures (0 to 3, row by row).
    pub cell: u8,
}

/// The splats of the frame and the atlas they are cut from.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenBloodFrame {
    /// Normalised path of the colour atlas (the splats' red) and of the
    /// one whose alpha channel cuts them out; nothing is drawn until both
    /// are uploaded.
    pub color: String,
    pub alpha: String,
    pub splats: Vec<ScreenSplat>,
}

/// The pass's uniform: `head` is the screen's aspect and the count of
/// splats, then two vectors for each splat (centre, size and turn;
/// opacity and cell).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ScreenBloodUniform {
    pub head: [f32; 4],
    pub splats: [[f32; 4]; 2 * MAX_SCREEN_SPLATS],
}

impl ScreenBloodUniform {
    /// The uniform of `frame` on a screen `aspect` (width over height)
    /// wide; the first [`MAX_SCREEN_SPLATS`] splats count.
    pub fn of(frame: &ScreenBloodFrame, aspect: f32) -> ScreenBloodUniform {
        let mut u = ScreenBloodUniform::zeroed();
        let n = frame.splats.len().min(MAX_SCREEN_SPLATS);
        u.head = [aspect.max(0.01), n as f32, 0.0, 0.0];
        for (i, s) in frame.splats.iter().take(n).enumerate() {
            u.splats[2 * i] = [s.center[0], s.center[1], s.size, s.turn];
            u.splats[2 * i + 1] = [
                s.opacity.clamp(0.0, 1.0),
                f32::from(s.cell.min(3)),
                0.0,
                0.0,
            ];
        }
        u
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uniform_holds_the_first_splats_and_clamps_them() {
        let splat = |o: f32, cell: u8| ScreenSplat {
            center: [0.25, 0.75],
            size: 0.1,
            turn: 1.0,
            opacity: o,
            cell,
        };
        let frame = ScreenBloodFrame {
            color: "c".into(),
            alpha: "a".into(),
            splats: (0..40)
                .map(|i| splat(if i == 1 { 2.0 } else { 0.5 }, 9))
                .collect(),
        };
        let u = ScreenBloodUniform::of(&frame, 16.0 / 9.0);
        assert_eq!(u.head[1], MAX_SCREEN_SPLATS as f32);
        assert_eq!(u.splats[0], [0.25, 0.75, 0.1, 1.0]);
        // Opacity at most 1, a cell of the atlas's four.
        assert_eq!(u.splats[3], [1.0, 3.0, 0.0, 0.0]);
        assert_eq!(ScreenBloodUniform::of(&frame, 0.0).head[0], 0.01);
    }
}
