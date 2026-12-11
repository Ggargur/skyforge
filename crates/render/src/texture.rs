//! DDS surfaces → `wgpu` texture descriptors and upload-ready level data.
//!
//! Block-compressed formats are uploaded as-is; adapters without BC
//! sampling get them decoded to RGBA8 ([`TextureUpload::decompressed`]). Every
//! level's rows are padded to `COPY_BYTES_PER_ROW_ALIGNMENT` (256), so the
//! same bytes work for `Queue::write_texture` and buffer-to-texture copies.
//! Formats `wgpu` lacks (BGRX, BGR, RGB, RGBX, L8, A8) expand to RGBA8.

use sky_dds::{Dds, Format};
use wgpu::TextureFormat as T;

use crate::error::{RenderError, Result};

/// Row pitch alignment required for texture copies.
pub const ROW_ALIGN: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

/// How a DDS format is stored on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuFormat {
    pub format: wgpu::TextureFormat,
    /// CPU conversion applied before upload.
    pub expand: Expand,
}

/// CPU-side conversion to a format `wgpu` supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expand {
    /// Upload bytes unchanged.
    None,
    /// R, G, B, X → R, G, B, 255.
    Rgbx,
    /// B, G, R, X → R, G, B, 255.
    Bgrx,
    /// R, G, B → R, G, B, 255.
    Rgb,
    /// B, G, R → R, G, B, 255.
    Bgr,
    /// L → L, L, L, 255.
    Luminance,
    /// A → 255, 255, 255, A.
    Alpha,
}

/// Maps a DDS format (and its sRGB flag) to the GPU format.
pub fn gpu_format(f: Format, srgb: bool) -> GpuFormat {
    let pick = |lin: T, s: T| if srgb { s } else { lin };
    let rgba8 = pick(T::Rgba8Unorm, T::Rgba8UnormSrgb);
    let (format, expand) = match f {
        Format::Bc1 => (pick(T::Bc1RgbaUnorm, T::Bc1RgbaUnormSrgb), Expand::None),
        Format::Bc2 => (pick(T::Bc2RgbaUnorm, T::Bc2RgbaUnormSrgb), Expand::None),
        Format::Bc3 => (pick(T::Bc3RgbaUnorm, T::Bc3RgbaUnormSrgb), Expand::None),
        Format::Bc4 => (T::Bc4RUnorm, Expand::None),
        Format::Bc5 => (T::Bc5RgUnorm, Expand::None),
        Format::Bc6hUf16 => (T::Bc6hRgbUfloat, Expand::None),
        Format::Bc6hSf16 => (T::Bc6hRgbFloat, Expand::None),
        Format::Bc7 => (pick(T::Bc7RgbaUnorm, T::Bc7RgbaUnormSrgb), Expand::None),
        Format::Rgba8 => (rgba8, Expand::None),
        Format::Bgra8 => (pick(T::Bgra8Unorm, T::Bgra8UnormSrgb), Expand::None),
        Format::Rgbx8 => (rgba8, Expand::Rgbx),
        Format::Bgrx8 => (rgba8, Expand::Bgrx),
        Format::Rgb8 => (rgba8, Expand::Rgb),
        Format::Bgr8 => (rgba8, Expand::Bgr),
        Format::L8 => (rgba8, Expand::Luminance),
        Format::A8 => (rgba8, Expand::Alpha),
        Format::R8 => (T::R8Unorm, Expand::None),
    };
    GpuFormat { format, expand }
}

impl Expand {
    /// Source bytes per pixel consumed by the conversion.
    fn src_bpp(self) -> usize {
        match self {
            Expand::None | Expand::Rgbx | Expand::Bgrx => 4,
            Expand::Rgb | Expand::Bgr => 3,
            Expand::Luminance | Expand::Alpha => 1,
        }
    }

    fn pixel(self, s: &[u8], out: &mut Vec<u8>) {
        let px = match self {
            Expand::None => [s[0], s[1], s[2], s[3]],
            Expand::Rgbx | Expand::Rgb => [s[0], s[1], s[2], 255],
            Expand::Bgrx | Expand::Bgr => [s[2], s[1], s[0], 255],
            Expand::Luminance => [s[0], s[0], s[0], 255],
            Expand::Alpha => [255, 255, 255, s[0]],
        };
        out.extend_from_slice(&px);
    }
}

/// One (mip, layer) subresource ready for `write_texture`.
#[derive(Debug, Clone, PartialEq)]
pub struct UploadLevel {
    pub mip: u32,
    /// Array layer (cube face) for 2D/cube textures; 0 for volumes.
    pub layer: u32,
    /// Copy extent in texels, rounded up to whole blocks.
    pub size: wgpu::Extent3d,
    /// Padded to [`ROW_ALIGN`].
    pub bytes_per_row: u32,
    /// Block rows per image (per volume slice).
    pub rows_per_image: u32,
    pub data: Vec<u8>,
}

impl UploadLevel {
    pub fn layout(&self) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(self.bytes_per_row),
            rows_per_image: Some(self.rows_per_image),
        }
    }
}

/// A texture description plus all its level data.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureUpload {
    /// Storage format (sRGB only when the DDS says so).
    pub format: wgpu::TextureFormat,
    /// The sRGB/linear twin of `format`, when it has one: colour slots
    /// sample through the sRGB view, data slots (normals) through the
    /// linear one, whatever the file's own flag says.
    pub view_formats: Vec<wgpu::TextureFormat>,
    /// Base size (rounded up to whole blocks); `depth_or_array_layers` is
    /// the face count (6 for cubemaps) or the volume depth.
    pub size: wgpu::Extent3d,
    pub dimension: wgpu::TextureDimension,
    pub view_dimension: wgpu::TextureViewDimension,
    pub mip_level_count: u32,
    pub levels: Vec<UploadLevel>,
}

impl TextureUpload {
    /// Texture descriptor for `Device::create_texture`.
    pub fn descriptor<'a>(&'a self, label: Option<&'a str>) -> wgpu::TextureDescriptor<'a> {
        wgpu::TextureDescriptor {
            label,
            size: self.size,
            mip_level_count: self.mip_level_count,
            sample_count: 1,
            dimension: self.dimension,
            format: self.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &self.view_formats,
        }
    }

    /// Format to view data (normal maps) with: no sRGB decode.
    pub fn linear_format(&self) -> wgpu::TextureFormat {
        self.format.remove_srgb_suffix()
    }

    /// Format to view colour (diffuse, glow) with: sRGB decode when the
    /// format has an sRGB variant.
    pub fn srgb_format(&self) -> wgpu::TextureFormat {
        self.format.add_srgb_suffix()
    }

    /// View format for colour slots under `space`: raw UNORM for gamma
    /// shading (as the original samples them), sRGB-decoding for linear.
    pub fn color_format(&self, space: crate::lights::ShadingSpace) -> wgpu::TextureFormat {
        match space {
            crate::lights::ShadingSpace::Gamma => self.linear_format(),
            crate::lights::ShadingSpace::Linear => self.srgb_format(),
        }
    }

    /// Total bytes of level data.
    pub fn byte_len(&self) -> usize {
        self.levels.iter().map(|l| l.data.len()).sum()
    }

    /// The same texture with block-compressed levels decoded to RGBA8, for
    /// adapters that cannot sample BC formats (an RGBA8 copy of an
    /// uncompressed texture is just a clone). Each level is cropped from its
    /// whole-block copy extent to the mip's real size (a 2x2 or 1x1 mip of
    /// an RGBA8 texture is not 4x4); BC4 decodes to grey and BC5 to (r, g, 0), so shaders reading the red
    /// and green channels see the same values; BC6H is clamped to `0..=1`.
    pub fn decompressed(&self) -> Result<TextureUpload> {
        let Some(src) = bc_source(self.format) else {
            return Ok(self.clone());
        };
        let bb = src.block_bytes() as usize;
        let mut levels = Vec::with_capacity(self.levels.len());
        for l in &self.levels {
            // Decoded at the block-rounded copy extent, kept at the mip size.
            let (w, h) = (l.size.width, l.size.height);
            let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
            let mip_w = (self.size.width >> l.mip).max(1).min(w);
            let mip_h = (self.size.height >> l.mip).max(1).min(h);
            let row_in = w as usize * 4;
            let row_out = mip_w * 4;
            let pitch = row_out.next_multiple_of(ROW_ALIGN);
            let slice_in = l.bytes_per_row as usize * l.rows_per_image as usize;
            let mut data = Vec::with_capacity(
                pitch as usize * mip_h as usize * l.size.depth_or_array_layers as usize,
            );
            for z in 0..l.size.depth_or_array_layers as usize {
                let mut tight = Vec::with_capacity(bw * bb * bh);
                for row in 0..bh {
                    let at = z * slice_in + row * l.bytes_per_row as usize;
                    let block_row = l.data.get(at..at + bw * bb).ok_or_else(|| {
                        RenderError::UnsupportedTexture(format!(
                            "mip {} layer {}: truncated level",
                            l.mip, l.layer
                        ))
                    })?;
                    tight.extend_from_slice(block_row);
                }
                let rgba = sky_dds::decode_surface(src, w, h, &tight)
                    .map_err(|e| RenderError::UnsupportedTexture(e.to_string()))?;
                for row in rgba.chunks_exact(row_in).take(mip_h as usize) {
                    data.extend_from_slice(&row[..row_out as usize]);
                    data.resize(data.len() + (pitch - row_out) as usize, 0);
                }
            }
            levels.push(UploadLevel {
                mip: l.mip,
                layer: l.layer,
                size: wgpu::Extent3d {
                    width: mip_w,
                    height: mip_h,
                    depth_or_array_layers: l.size.depth_or_array_layers,
                },
                bytes_per_row: pitch,
                rows_per_image: mip_h,
                data,
            });
        }
        let format = if self.format.is_srgb() {
            T::Rgba8UnormSrgb
        } else {
            T::Rgba8Unorm
        };
        let twin = if format.is_srgb() {
            T::Rgba8Unorm
        } else {
            T::Rgba8UnormSrgb
        };
        Ok(TextureUpload {
            format,
            view_formats: vec![twin],
            levels,
            ..self.clone_header()
        })
    }

    /// Everything but the level data.
    fn clone_header(&self) -> TextureUpload {
        TextureUpload {
            format: self.format,
            view_formats: self.view_formats.clone(),
            size: self.size,
            dimension: self.dimension,
            view_dimension: self.view_dimension,
            mip_level_count: self.mip_level_count,
            levels: Vec::new(),
        }
    }

    /// Prepares every face and mip of `dds`.
    pub fn from_dds(dds: &Dds) -> Result<TextureUpload> {
        let src = dds.format();
        let GpuFormat { format, expand } = gpu_format(src, dds.is_srgb());
        let (bd, bb) = (src.block_dim(), src.block_bytes() as usize);
        let out_bpp: usize = if expand == Expand::None { bb } else { 4 };
        let volume = dds.depth() > 1;
        if volume && dds.faces() > 1 {
            return Err(RenderError::UnsupportedTexture(
                "volume texture arrays".into(),
            ));
        }
        let (w, h) = (dds.width().max(1), dds.height().max(1));
        // wgpu needs block-compressed base sizes in whole blocks.
        let (pw, ph) = (w.next_multiple_of(bd), h.next_multiple_of(bd));
        let blocks = |dim: u32, mip: u32| (dim >> mip).max(1).div_ceil(bd);
        let max_mips = 32 - pw.max(ph).max(dds.depth()).leading_zeros();
        let mut mips = dds.mips().clamp(1, max_mips);
        // Keep only mips whose block grid is the same in the padded chain.
        if let Some(m) =
            (0..mips).find(|&m| blocks(w, m) != blocks(pw, m) || blocks(h, m) != blocks(ph, m))
        {
            mips = m.max(1);
        }
        let (dimension, view_dimension, layers) = if volume {
            (
                wgpu::TextureDimension::D3,
                wgpu::TextureViewDimension::D3,
                dds.depth(),
            )
        } else if dds.is_cubemap() && dds.faces() == 6 {
            (
                wgpu::TextureDimension::D2,
                wgpu::TextureViewDimension::Cube,
                6,
            )
        } else if dds.faces() > 1 {
            (
                wgpu::TextureDimension::D2,
                wgpu::TextureViewDimension::D2Array,
                dds.faces(),
            )
        } else {
            (
                wgpu::TextureDimension::D2,
                wgpu::TextureViewDimension::D2,
                1,
            )
        };

        let mut levels = Vec::new();
        for face in 0..dds.faces() {
            for mip in 0..mips {
                let (bw, bh) = (blocks(w, mip) as usize, blocks(h, mip) as usize);
                let depth = dds.mip_depth(mip) as usize;
                let surface = dds.surface(face, mip)?;
                let row_src = bw * bb;
                let need = row_src * bh * depth;
                if surface.len() < need {
                    return Err(RenderError::UnsupportedTexture(format!(
                        "face {face} mip {mip}: {} bytes, need {need}",
                        surface.len()
                    )));
                }
                let row_out = bw * out_bpp;
                let pitch = (row_out as u32).next_multiple_of(ROW_ALIGN);
                let mut data = Vec::with_capacity(pitch as usize * bh * depth);
                for row in surface[..need].chunks_exact(row_src) {
                    if expand == Expand::None {
                        data.extend_from_slice(row);
                    } else {
                        for px in row.chunks_exact(expand.src_bpp()) {
                            expand.pixel(px, &mut data);
                        }
                    }
                    data.resize(data.len() + pitch as usize - row_out, 0);
                }
                levels.push(UploadLevel {
                    mip,
                    layer: if volume { 0 } else { face },
                    size: wgpu::Extent3d {
                        width: bw as u32 * bd,
                        height: bh as u32 * bd,
                        depth_or_array_layers: depth as u32,
                    },
                    bytes_per_row: pitch,
                    rows_per_image: bh as u32,
                    data,
                });
            }
        }
        let twin = if format.is_srgb() {
            format.remove_srgb_suffix()
        } else {
            format.add_srgb_suffix()
        };
        Ok(TextureUpload {
            format,
            view_formats: if twin == format {
                Vec::new()
            } else {
                vec![twin]
            },
            size: wgpu::Extent3d {
                width: pw,
                height: ph,
                depth_or_array_layers: layers,
            },
            dimension,
            view_dimension,
            mip_level_count: mips,
            levels,
        })
    }
}

/// The DDS block format a compressed GPU format stores; `None` for
/// uncompressed formats.
fn bc_source(f: wgpu::TextureFormat) -> Option<Format> {
    Some(match f {
        T::Bc1RgbaUnorm | T::Bc1RgbaUnormSrgb => Format::Bc1,
        T::Bc2RgbaUnorm | T::Bc2RgbaUnormSrgb => Format::Bc2,
        T::Bc3RgbaUnorm | T::Bc3RgbaUnormSrgb => Format::Bc3,
        T::Bc4RUnorm => Format::Bc4,
        T::Bc5RgUnorm => Format::Bc5,
        T::Bc6hRgbUfloat => Format::Bc6hUf16,
        T::Bc6hRgbFloat => Format::Bc6hSf16,
        T::Bc7RgbaUnorm | T::Bc7RgbaUnormSrgb => Format::Bc7,
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Minimal DDS file with a DX10 header.
    pub(crate) fn dx10(
        dxgi: u32,
        w: u32,
        h: u32,
        mips: u32,
        cube: bool,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut v = Vec::new();
        let mut u = |x: u32| v.extend_from_slice(&x.to_le_bytes());
        u(u32::from_le_bytes(*b"DDS "));
        u(124);
        u(0x1 | 0x2 | 0x4 | 0x1000 | 0x20000); // caps|height|width|pixelformat|mipmapcount
        u(h);
        u(w);
        u(0);
        u(0);
        u(mips);
        for _ in 0..11 {
            u(0);
        }
        u(32);
        u(0x4); // FOURCC
        u(u32::from_le_bytes(*b"DX10"));
        for _ in 0..5 {
            u(0);
        }
        u(0x1000);
        u(if cube { 0x200 | 0xFC00 } else { 0 });
        u(0);
        u(0);
        u(0);
        u(dxgi);
        u(3); // TEXTURE2D
        u(if cube { 4 } else { 0 });
        u(1);
        u(0);
        v.extend_from_slice(payload);
        v
    }

    /// Legacy uncompressed DDS with the given bit count and masks.
    fn legacy_rgb(bpp: u32, masks: [u32; 4], w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        let mut u = |x: u32| v.extend_from_slice(&x.to_le_bytes());
        u(u32::from_le_bytes(*b"DDS "));
        u(124);
        u(0x1 | 0x2 | 0x4 | 0x1000);
        u(h);
        u(w);
        u(0);
        u(0);
        u(1);
        for _ in 0..11 {
            u(0);
        }
        u(32);
        u(0x40 | if masks[3] != 0 { 1 } else { 0 });
        u(0);
        u(bpp);
        for m in masks {
            u(m);
        }
        u(0x1000);
        for _ in 0..4 {
            u(0);
        }
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn bc_formats_map_with_srgb_variants() {
        assert_eq!(gpu_format(Format::Bc1, false).format, T::Bc1RgbaUnorm);
        assert_eq!(gpu_format(Format::Bc1, true).format, T::Bc1RgbaUnormSrgb);
        assert_eq!(gpu_format(Format::Bc2, true).format, T::Bc2RgbaUnormSrgb);
        assert_eq!(gpu_format(Format::Bc3, false).format, T::Bc3RgbaUnorm);
        assert_eq!(gpu_format(Format::Bc4, false).format, T::Bc4RUnorm);
        assert_eq!(gpu_format(Format::Bc5, false).format, T::Bc5RgUnorm);
        assert_eq!(gpu_format(Format::Bc6hUf16, false).format, T::Bc6hRgbUfloat);
        assert_eq!(gpu_format(Format::Bc6hSf16, false).format, T::Bc6hRgbFloat);
        assert_eq!(gpu_format(Format::Bc7, true).format, T::Bc7RgbaUnormSrgb);
        assert_eq!(gpu_format(Format::Bc7, false).expand, Expand::None);
    }

    #[test]
    fn uncompressed_formats_map_or_expand() {
        assert_eq!(gpu_format(Format::Bgra8, false).format, T::Bgra8Unorm);
        assert_eq!(gpu_format(Format::Rgba8, true).format, T::Rgba8UnormSrgb);
        assert_eq!(gpu_format(Format::Bgrx8, false).expand, Expand::Bgrx);
        assert_eq!(gpu_format(Format::Bgr8, false).format, T::Rgba8Unorm);
        assert_eq!(gpu_format(Format::R8, false).format, T::R8Unorm);
        assert_eq!(gpu_format(Format::L8, false).expand, Expand::Luminance);
    }

    #[test]
    fn bc1_rows_are_padded_to_256() {
        // 8x8 BC1 with 2 mips: 2x2 blocks (32 B), then 1x1 block (8 B).
        let payload: Vec<u8> = (0..40).collect();
        let bytes = dx10(71, 8, 8, 2, false, &payload);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.format, T::Bc1RgbaUnorm);
        assert_eq!(up.mip_level_count, 2);
        assert_eq!(up.levels.len(), 2);
        let l0 = &up.levels[0];
        assert_eq!(l0.bytes_per_row, 256);
        assert_eq!(l0.rows_per_image, 2);
        assert_eq!(l0.data.len(), 512);
        assert_eq!(&l0.data[..16], &payload[..16]);
        assert_eq!(&l0.data[256..272], &payload[16..32]);
        assert!(l0.data[16..256].iter().all(|&b| b == 0));
        let l1 = &up.levels[1];
        assert_eq!(l1.size.width, 4); // physical size: one whole block
        assert_eq!(&l1.data[..8], &payload[32..40]);
    }

    #[test]
    fn non_block_aligned_bc_base_is_rounded_up() {
        // 6x6 BC3, 1 mip: 2x2 blocks of 16 bytes.
        let bytes = dx10(77, 6, 6, 1, false, &[7; 64]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!((up.size.width, up.size.height), (8, 8));
        assert_eq!(up.levels[0].size.width, 8);
    }

    #[test]
    fn bgrx_expands_to_rgba_with_opaque_alpha() {
        let bytes = legacy_rgb(32, [0xff0000, 0xff00, 0xff, 0], 1, 1, &[1, 2, 3, 9]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.format, T::Rgba8Unorm);
        assert_eq!(&up.levels[0].data[..4], &[3, 2, 1, 255]);
        assert_eq!(up.levels[0].bytes_per_row, 256);
    }

    #[test]
    fn bgr8_expands_to_rgba() {
        let bytes = legacy_rgb(24, [0xff0000, 0xff00, 0xff, 0], 2, 1, &[1, 2, 3, 4, 5, 6]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(&up.levels[0].data[..8], &[3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn cubemap_has_six_layers() {
        // 4x4 BC1 cube, 1 mip: 8 bytes per face.
        let payload: Vec<u8> = (0..48).collect();
        let bytes = dx10(71, 4, 4, 1, true, &payload);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.view_dimension, wgpu::TextureViewDimension::Cube);
        assert_eq!(up.size.depth_or_array_layers, 6);
        assert_eq!(up.levels.len(), 6);
        assert_eq!(up.levels[5].layer, 5);
        assert_eq!(&up.levels[5].data[..8], &payload[40..48]);
    }

    /// A BC1 block of one colour (RGB565 `c`, all indices 0).
    fn bc1_solid(c: u16) -> [u8; 8] {
        let [lo, hi] = c.to_le_bytes();
        [lo, hi, lo, hi, 0, 0, 0, 0]
    }

    #[test]
    fn bc_levels_decode_to_padded_rgba8_for_adapters_without_bc() {
        // 8x8 BC1, 2 mips: red, green, blue, white blocks, then a black mip.
        let mut payload = Vec::new();
        for c in [0xF800, 0x07E0, 0x001F, 0xFFFF, 0x0000] {
            payload.extend_from_slice(&bc1_solid(c));
        }
        let bytes = dx10(72, 8, 8, 2, false, &payload); // BC1 sRGB
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        let rgba = up.decompressed().unwrap();
        assert_eq!(rgba.format, T::Rgba8UnormSrgb);
        assert_eq!(rgba.view_formats, [T::Rgba8Unorm]);
        assert_eq!(rgba.mip_level_count, 2);
        let l0 = &rgba.levels[0];
        assert_eq!((l0.bytes_per_row, l0.rows_per_image), (256, 8));
        assert_eq!(l0.data.len(), 256 * 8);
        let px = |x: usize, y: usize| &l0.data[y * 256 + x * 4..y * 256 + x * 4 + 4];
        assert_eq!(px(0, 0), [255, 0, 0, 255]);
        assert_eq!(px(7, 0), [0, 255, 0, 255]);
        assert_eq!(px(0, 7), [0, 0, 255, 255]);
        assert_eq!(px(7, 7), [255, 255, 255, 255]);
        assert_eq!(&rgba.levels[1].data[..4], [0, 0, 0, 255]);
        assert_eq!(rgba.levels[1].size.width, 4);
        // Mips below one block shrink to their real size: an RGBA8 texture
        // has no 4x4 storage at 2x2 and 1x1.
        let mut payload = Vec::new();
        for c in [0xF800, 0xF800, 0xF800, 0xF800, 0x07E0, 0x001F, 0xFFFF] {
            payload.extend_from_slice(&bc1_solid(c));
        }
        let bytes = dx10(71, 8, 8, 4, false, &payload);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.mip_level_count, 4);
        let rgba = up.decompressed().unwrap();
        let sizes: Vec<_> = rgba
            .levels
            .iter()
            .map(|l| (l.size.width, l.size.height, l.rows_per_image, l.data.len()))
            .collect();
        assert_eq!(
            sizes,
            [
                (8, 8, 8, 256 * 8),
                (4, 4, 4, 256 * 4),
                (2, 2, 2, 256 * 2),
                (1, 1, 1, 256)
            ]
        );
        assert_eq!(&rgba.levels[2].data[4..8], [0, 0, 255, 255]);
        assert_eq!(&rgba.levels[3].data[..4], [255, 255, 255, 255]);
        // A non-square chain crops each axis on its own.
        let payload: Vec<u8> = (0..3).flat_map(|_| bc1_solid(0)).collect();
        let bytes = dx10(71, 8, 4, 2, false, &payload);
        let rgba = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap())
            .unwrap()
            .decompressed()
            .unwrap();
        assert_eq!(
            (rgba.levels[1].size.width, rgba.levels[1].size.height),
            (4, 2)
        );
        // A cube map keeps its six faces.
        let face: Vec<u8> = (0..6).flat_map(|_| bc1_solid(0xFFFF)).collect();
        let bytes = dx10(71, 4, 4, 1, true, &face);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        let rgba = up.decompressed().unwrap();
        assert_eq!(rgba.view_dimension, wgpu::TextureViewDimension::Cube);
        assert_eq!(rgba.levels.len(), 6);
        assert_eq!(rgba.levels[5].layer, 5);
        assert_eq!(rgba.format, T::Rgba8Unorm);
        // Uncompressed textures pass through.
        let bytes = legacy_rgb(32, [0xff0000, 0xff00, 0xff, 0], 1, 1, &[1, 2, 3, 9]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.decompressed().unwrap(), up);
    }

    #[test]
    fn descriptor_matches_upload() {
        let bytes = dx10(98, 4, 4, 1, false, &[0; 16]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        let d = up.descriptor(None);
        assert_eq!(d.format, T::Bc7RgbaUnorm);
        assert_eq!(d.mip_level_count, 1);
        assert_eq!(up.levels[0].layout().bytes_per_row, Some(256));
    }

    #[test]
    fn gamma_shading_samples_colour_as_unorm() {
        use crate::lights::ShadingSpace;
        // Vanilla-style BC3 diffuse, and a mod texture flagged sRGB.
        for (dxgi, stored) in [(77, T::Bc3RgbaUnorm), (78, T::Bc3RgbaUnormSrgb)] {
            let bytes = dx10(dxgi, 4, 4, 1, false, &[0; 16]);
            let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
            assert_eq!(up.format, stored);
            assert_eq!(up.color_format(ShadingSpace::default()), T::Bc3RgbaUnorm);
            assert_eq!(up.color_format(ShadingSpace::Linear), T::Bc3RgbaUnormSrgb);
        }
    }

    #[test]
    fn colour_formats_get_both_srgb_and_linear_views() {
        // Linear BC7 storage, viewable as sRGB for colour slots.
        let bytes = dx10(98, 4, 4, 1, false, &[0; 16]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.linear_format(), T::Bc7RgbaUnorm);
        assert_eq!(up.srgb_format(), T::Bc7RgbaUnormSrgb);
        assert_eq!(up.descriptor(None).view_formats, [T::Bc7RgbaUnormSrgb]);
        // sRGB-flagged storage keeps a linear view for data slots.
        let bytes = dx10(99, 4, 4, 1, false, &[0; 16]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.format, T::Bc7RgbaUnormSrgb);
        assert_eq!(up.linear_format(), T::Bc7RgbaUnorm);
        assert_eq!(up.descriptor(None).view_formats, [T::Bc7RgbaUnorm]);
        // Formats without an sRGB twin need no extra view.
        let bytes = dx10(83, 4, 4, 1, false, &[0; 16]);
        let up = TextureUpload::from_dds(&Dds::parse(&bytes).unwrap()).unwrap();
        assert_eq!(up.srgb_format(), T::Bc5RgUnorm);
        assert!(up.descriptor(None).view_formats.is_empty());
    }
}
