//! Frustum culling over the game's data: what `Scene::frame_plan_seen`
//! leaves out changes no pixel. Each view is drawn whole and culled, from
//! the same state of the scene (needs a GPU; the culled pictures go to
//! `SKY_RENDER_OUT` when it is set).

use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};

use crate::live_real::{Town, data_dir};

const SIZE: (u32, u32) = (640, 360);
const BUDGET: Duration = Duration::from_secs(300);

struct Rig {
    gpu: Gpu,
    renderer: Renderer,
    target: Offscreen,
}

impl Rig {
    fn new() -> Rig {
        let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
        let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
        Rig {
            gpu,
            renderer,
            target,
        }
    }

    /// Draws `camera`'s view whole and culled and holds them to be the
    /// same; the draws of each.
    fn compare(
        &mut self,
        scene: &mut Scene,
        camera: &FlyCamera,
        lighting: &Lighting,
        name: &str,
    ) -> (usize, usize) {
        scene.set_animation_view(Some(camera.position));
        assert!(scene.wait_idle(&mut self.renderer, BUDGET), "{name}");
        let whole = scene.frame_plan(camera.position);
        let seen = scene.frame_plan_seen(camera, SIZE.0 as f32 / SIZE.1 as f32);
        let mut draw = |plan| {
            let clear = wgpu::Color::BLACK;
            self.renderer
                .render(&self.target.view, SIZE, camera, lighting, plan, clear);
            self.target
                .read_rgba8(&self.gpu.device, &self.gpu.queue)
                .expect("read")
        };
        let (a, b) = (draw(&whole), draw(&seen));
        let differ = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count();
        if let Some(dir) = std::env::var_os("SKY_RENDER_OUT") {
            let path = std::path::Path::new(&dir).join(format!("cull-{name}.png"));
            let file = std::fs::File::create(path).expect("png");
            let mut png = png::Encoder::new(file, SIZE.0, SIZE.1);
            png.set_color(png::ColorType::Rgba);
            let mut w = png.write_header().expect("header");
            w.write_image_data(&b).expect("pixels");
        }
        let count = |p: &sky_render::batch::FramePlan| (p.instances.len(), p.skinned.len());
        let (all, kept) = (count(&whole), count(&seen));
        eprintln!(
            "{name}: {} -> {} draws, shapes {all:?} -> {kept:?}",
            whole.draw_count(),
            seen.draw_count()
        );
        assert_eq!(differ, 0, "{name}: pixels differ");
        (all.0 + all.1, kept.0 + kept.1)
    }
}

/// Six views of an interior and six of Whiterun with its people: the same
/// picture with far fewer shapes.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn what_the_camera_cannot_see_changes_no_pixel() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut rig = Rig::new();
    let (mut all, mut kept) = (0, 0);
    // (yaw, pitch) in radians.
    let looks = [
        (0.0, 0.0),
        (1.3, -0.4),
        (2.6, 0.5),
        (3.9, -1.2),
        (5.2, 0.1),
        (0.7, 1.4),
    ];
    let mut sum = |(a, k): (usize, usize)| {
        all += a;
        kept += k;
    };

    let cell = "WhiterunBanneredMare";
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("cell");
    let mut scene = Scene::new(Arc::clone(&setup.vfs), 4);
    scene.add_instances(setup.instances.clone());
    for (i, (yaw, pitch)) in looks.into_iter().enumerate() {
        let camera = FlyCamera {
            position: setup.spawn.position + Vec3::Z * (i as f32 * 25.0),
            yaw,
            pitch,
            ..FlyCamera::default()
        };
        sum(rig.compare(&mut scene, &camera, &setup.lighting, &format!("mare-{i}")));
    }

    let Some(mut town) = Town::new(|vfs| Scene::new(Arc::clone(vfs), 4)) else {
        return;
    };
    town.settle();
    town.read_ai();
    let lighting = sky_game::exterior::ExteriorStream::default_lighting();
    let actors = town.ai.driver.ai.actors().len();
    assert!(actors > 0, "nobody about");
    for (i, (yaw, pitch)) in looks.into_iter().enumerate() {
        let step = Vec3::new(yaw.cos(), yaw.sin(), 0.0) * (i as f32 * 150.0);
        let camera = FlyCamera {
            position: town.player + step + Vec3::Z * 130.0,
            yaw: yaw + 1.0,
            pitch: pitch * 0.5,
            ..FlyCamera::default()
        };
        sum(rig.compare(&mut town.scene, &camera, &lighting, &format!("town-{i}")));
    }
    assert!(kept * 3 < all * 2, "{kept} of {all} shapes drawn");
}
