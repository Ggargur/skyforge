//! Headless GPU check of the small copy of a frame a save keeps. Needs a
//! GPU (or a software adapter); no game data:
//! `cargo test -p sky-render --test it frame_copy:: -- --ignored`

use std::sync::mpsc::{Receiver, channel};

use sky_render::{FrameCopier, Gpu};

/// A BGRA sRGB frame, as a window's surface is: red on the left half, a
/// mid blue on the right.
fn frame(gpu: &Gpu, usage: wgpu::TextureUsages) -> wgpu::Texture {
    let (width, height) = (320u32, 180u32);
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8UnormSrgb,
        usage: usage | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|i| {
            if i % width < width / 2 {
                [0, 0, 255, 255]
            } else {
                [128, 0, 0, 255]
            }
        })
        .collect();
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    texture
}

fn copy(gpu: &Gpu, frame: &wgpu::Texture) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    FrameCopier::new(&gpu.device).copy(&gpu.device, &gpu.queue, frame, (32, 19), move |rgb| {
        let _ = tx.send(rgb);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx
}

#[test]
#[ignore]
fn a_frame_is_copied_small_with_its_colours_as_stored() {
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let rgb = copy(&gpu, &frame(&gpu, wgpu::TextureUsages::COPY_SRC))
        .try_recv()
        .expect("copied");
    assert_eq!(rgb.len(), 32 * 19 * 3);
    let at = |x: usize, y: usize| &rgb[(y * 32 + x) * 3..][..3];
    for y in [0, 18] {
        assert_eq!(at(0, y), [255, 0, 0]);
        assert_eq!(at(31, y), [0, 0, 128]);
    }
}

#[test]
#[ignore]
fn a_frame_that_cannot_be_copied_gives_nothing() {
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let rx = copy(&gpu, &frame(&gpu, wgpu::TextureUsages::TEXTURE_BINDING));
    assert!(rx.recv().is_err(), "the taker is dropped uncalled");
}
