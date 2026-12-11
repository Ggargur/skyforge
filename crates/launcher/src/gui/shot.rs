//! `--screenshot`: the window saves itself as a PNG once it has settled,
//! then closes (for tests and bug reports).

use std::path::Path;

use eframe::egui::ColorImage;

/// Writes `image` to `path` as an 8-bit RGBA PNG.
pub fn save_png(path: &Path, image: &ColorImage) -> std::io::Result<()> {
    let [w, h] = image.resolution();
    let to_u32 = |n: usize| u32::try_from(n).map_err(std::io::Error::other);
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, to_u32(w)?, to_u32(h)?);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(std::io::Error::other)?;
    let bytes: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|c| c.to_srgba_unmultiplied())
        .collect();
    writer
        .write_image_data(&bytes)
        .map_err(std::io::Error::other)?;
    writer.finish().map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn a_screenshot_is_written_as_rgba_png() {
        let t = tempfile::tempdir().expect("tmp");
        let p = t.path().join("shot.png");
        let img = ColorImage::new([3, 2], vec![Color32::from_rgb(10, 20, 30); 6]);
        save_png(&p, &img).expect("save");
        let dec = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(&p).expect("open"),
        ));
        let mut r = dec.read_info().expect("info");
        let mut buf = vec![0; r.output_buffer_size().expect("size")];
        let info = r.next_frame(&mut buf).expect("frame");
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(&buf[..4], &[10, 20, 30, 255]);
    }
}
