//! A face tint map painted from tint masks: what a FaceGen head has baked,
//! made for a head that has none (the player's).
//!
//! It is a texture like any other to the scene, named by what it is painted
//! of ([`path`]): a worker paints it when a material asks, once per choice,
//! and it is evicted as any texture.
//!
//! Each mask's red channel times its value paints its colour over what is
//! there, starting at mid grey (`sky_world::tints` says how that was
//! measured).

use sky_dds::Dds;

use crate::error::{RenderError, Result};
use crate::texture::{ROW_ALIGN, TextureUpload, UploadLevel};

const PREFIX: &str = "textures/facetint:";
/// The map's side, as the exported FaceGen tint textures have it.
pub const SIZE: u32 = 512;
/// A mask side decoded at most (its mip below is taken otherwise).
const MASK_SIDE: u32 = 4096;
const MAX_LAYERS: usize = 128;

/// One mask painted: its path, the colour and how strongly (percent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub mask: String,
    pub rgb: [u8; 3],
    pub value: u8,
}

/// The texture path that stands for `layers` painted in order.
pub fn path(layers: &[Layer]) -> String {
    let mut out = PREFIX.to_owned();
    for l in layers.iter().take(MAX_LAYERS) {
        let [r, g, b] = l.rgb;
        out += &format!("{r:02x}{g:02x}{b:02x}{:02x}{}|", l.value, l.mask);
    }
    out
}

/// The layers a [`path`] names; `None` for any other path.
pub(crate) fn parse(path: &str) -> Option<Vec<Layer>> {
    let layer = |s: &str| {
        let byte = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
        Some(Layer {
            rgb: [byte(0)?, byte(2)?, byte(4)?],
            value: byte(6)?,
            mask: s.get(8..)?.to_owned(),
        })
    };
    let list = path.strip_prefix(PREFIX)?;
    Some(list.split('|').filter_map(layer).take(MAX_LAYERS).collect())
}

/// The mask's side lengths and RGBA8 pixels.
fn decode(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let dds = Dds::parse(bytes).ok()?;
    let side = |m| {
        let (w, h) = dds.mip_dims(m);
        w.max(h)
    };
    let mip = (0..dds.mips().max(1)).find(|&m| side(m) <= MASK_SIDE)?;
    let (w, h) = dds.mip_dims(mip);
    let pixels = dds.decode_rgba8(0, mip).ok()?;
    let (w, h) = (w as usize, h as usize);
    (w > 0 && h > 0 && pixels.len() >= w * h * 4).then_some((w, h, pixels))
}

/// The RGBA8 map of `layers`, [`SIZE`] square. A mask that cannot be read
/// paints nothing.
pub fn compose(layers: &[Layer], read: impl Fn(&str) -> Option<Vec<u8>>) -> Vec<u8> {
    let side = SIZE as usize;
    let mut map = vec![[127.5f32; 3]; side * side];
    for l in layers {
        let Some((w, h, mask)) = read(&l.mask).and_then(|b| decode(&b)) else {
            continue;
        };
        let part = f32::from(l.value.min(100)) / 100.0 / 255.0;
        // Bilinear between the mask's texels around the map's.
        let around = |at: usize, len: usize| {
            let x = ((at as f32 + 0.5) * len as f32 / side as f32 - 0.5).max(0.0);
            let lo = (x as usize).min(len - 1);
            (lo, (lo + 1).min(len - 1), x - lo as f32)
        };
        let red = |x: usize, y: usize| f32::from(mask[(y * w + x) * 4]);
        for y in 0..side {
            let (y0, y1, fy) = around(y, h);
            for x in 0..side {
                let (x0, x1, fx) = around(x, w);
                let top = red(x0, y0) + (red(x1, y0) - red(x0, y0)) * fx;
                let low = red(x0, y1) + (red(x1, y1) - red(x0, y1)) * fx;
                let cover = (top + (low - top) * fy) * part;
                if cover > 0.0 {
                    let p = &mut map[y * side + x];
                    for c in 0..3 {
                        p[c] += (f32::from(l.rgb[c]) - p[c]) * cover;
                    }
                }
            }
        }
    }
    map.iter()
        .flat_map(|p| {
            let [r, g, b] = p.map(|v| v.round().clamp(0.0, 255.0) as u8);
            [r, g, b, 255]
        })
        .collect()
}

/// The painted map with its mips, ready to upload.
pub(crate) fn upload(
    layers: &[Layer],
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<TextureUpload> {
    let mut pixels = compose(layers, read);
    let mut levels = Vec::new();
    let mut side = SIZE;
    for mip in 0.. {
        let row = side as usize * 4;
        let pitch = (side * 4).next_multiple_of(ROW_ALIGN);
        let mut data = Vec::with_capacity(pitch as usize * side as usize);
        for r in pixels.chunks_exact(row) {
            data.extend_from_slice(r);
            data.resize(data.len() + pitch as usize - row, 0);
        }
        levels.push(UploadLevel {
            mip,
            layer: 0,
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            bytes_per_row: pitch,
            rows_per_image: side,
            data,
        });
        if side == 1 {
            break;
        }
        // The mean of each two by two.
        let half = side as usize / 2;
        pixels = (0..half * half * 4)
            .map(|i| {
                let (x, y, c) = (i / 4 % half, i / 4 / half, i % 4);
                let at = |dx: usize, dy: usize| {
                    u32::from(pixels[(2 * y + dy) * row + (2 * x + dx) * 4 + c])
                };
                ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8
            })
            .collect();
        side /= 2;
    }
    let count = u32::try_from(levels.len())
        .map_err(|_| RenderError::UnsupportedTexture("face tint mips".into()))?;
    Ok(TextureUpload {
        format: wgpu::TextureFormat::Rgba8Unorm,
        view_formats: vec![wgpu::TextureFormat::Rgba8UnormSrgb],
        size: levels[0].size,
        dimension: wgpu::TextureDimension::D2,
        view_dimension: wgpu::TextureViewDimension::D2,
        mip_level_count: count,
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2x2 uncompressed mask: the left column covers, the right does not.
    fn mask() -> Vec<u8> {
        let mut d = b"DDS ".to_vec();
        let mut header = [0u32; 31];
        header[0] = 124;
        header[1] = 0x1007;
        header[2] = 2;
        header[3] = 2;
        header[18] = 32;
        header[19] = 0x41;
        header[21] = 32;
        header[22..26].copy_from_slice(&[0xFF, 0xFF00, 0x00FF_0000, 0xFF00_0000]);
        header[26] = 0x1000;
        d.extend(header.iter().flat_map(|v| v.to_le_bytes()));
        d.extend([[255u8; 4], [0; 4], [255; 4], [0; 4]].concat());
        d
    }

    #[test]
    fn layers_are_painted_in_order_over_mid_grey() {
        let layer = |mask: &str, rgb, value| Layer {
            mask: mask.into(),
            rgb,
            value,
        };
        let layers = [
            layer("textures/a.dds", [200, 100, 0], 100),
            layer("textures/gone.dds", [1, 1, 1], 100),
            layer("textures/a.dds", [0, 0, 0], 50),
        ];
        assert_eq!(parse(&path(&layers)), Some(layers.to_vec()));
        assert_eq!(parse("textures/a.dds"), None);
        let read = |p: &str| (p == "textures/a.dds").then(mask);
        let map = compose(&layers, read);
        let at = |x: usize| &map[x * 4..x * 4 + 3];
        assert_eq!(at(0), [100, 50, 0]);
        assert_eq!(at(511), [128, 128, 128]);
        let up = upload(&layers, read).expect("upload");
        assert_eq!(up.mip_level_count, 10);
        assert_eq!(up.levels[9].data[..3], [118, 89, 60]);
    }
}
