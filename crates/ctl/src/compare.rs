//! `compare`: how two pictures differ.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};

/// Pixels of a picture at most: 8192 by 8192.
const MAX_PIXELS: u64 = 1 << 26;

struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn read(path: &Path) -> Result<Picture> {
    let at = path.display();
    let file = File::open(path).with_context(|| format!("opening {at}"))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(
        png::Transformations::EXPAND
            | png::Transformations::STRIP_16
            | png::Transformations::ALPHA,
    );
    let not_one = || format!("{at} is not a whole PNG");
    let mut reader = decoder.read_info().with_context(not_one)?;
    let info = reader.info();
    ensure!(
        u64::from(info.width) * u64::from(info.height) <= MAX_PIXELS,
        "{at} is too large a picture"
    );
    let size = reader.output_buffer_size().with_context(not_one)?;
    let mut buffer = vec![0; size];
    let frame = reader.next_frame(&mut buffer).with_context(not_one)?;
    buffer.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::GrayscaleAlpha => (buffer.as_chunks::<2>().0.iter())
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => buffer,
    };
    Ok(Picture {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}

pub(crate) fn run(a: &Path, b: &Path, picture: Option<&Path>, out: &mut dyn Write) -> Result<()> {
    let (first, second) = (read(a)?, read(b)?);
    let (w, h) = (first.width, first.height);
    ensure!(
        (w, h) == (second.width, second.height),
        "the pictures are {w}x{h} and {}x{}",
        second.width,
        second.height
    );
    let (mut count, mut most, mut sum) = (0u64, 0u8, 0u64);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let mut marked = Vec::with_capacity(first.rgba.len());
    let pixels = (first.rgba.as_chunks::<4>().0.iter()).zip(second.rgba.as_chunks::<4>().0);
    for (i, (p, q)) in pixels.enumerate() {
        let by = p.iter().zip(q).map(|(a, b)| a.abs_diff(*b)).max();
        match by {
            Some(by) if by > 0 => {
                let (x, y) = ((i % w as usize) as u32, (i / w as usize) as u32);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                (count, most, sum) = (count + 1, most.max(by), sum + u64::from(by));
                marked.extend_from_slice(&[255, 0, 0, 255]);
            }
            _ => marked.extend_from_slice(&[p[0] / 4, p[1] / 4, p[2] / 4, 255]),
        }
    }
    let all = u64::from(w) * u64::from(h);
    match count {
        0 => writeln!(out, "the same: 0 of {all} pixels differ ({w}x{h})")?,
        _ => writeln!(
            out,
            "{count} of {all} pixels differ ({:.2}%), by at most {most} and {:.1} on average, \
             within {}x{} at {x0},{y0}",
            count as f64 * 100.0 / all as f64,
            sum as f64 / count as f64,
            x1 - x0 + 1,
            y1 - y0 + 1,
        )?,
    }
    if let Some(path) = picture {
        write(path, w, h, &marked)
            .with_context(|| format!("writing the difference to {}", path.display()))?;
    }
    Ok(())
}

/// A PNG where no file is.
fn write(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut file = BufWriter::new(file);
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    file.flush()?;
    Ok(())
}
