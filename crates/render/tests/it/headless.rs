//! Headless GPU render of vanilla meshes. Needs a GPU (or a software
//! adapter such as lavapipe) and the game data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-render --test it headless:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_render::{FlyCamera, Gpu, Instance, Lighting, Offscreen, Renderer, Scene, ShadingSpace};
use sky_vfs::Vfs;

const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.1,
    g: 0.2,
    b: 0.3,
    a: 1.0,
};

fn vanilla_vfs() -> Arc<Vfs> {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("Data dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Skyrim - ") && n.ends_with(".bsa"))
        })
        .collect();
    archives.sort();
    Arc::new(Vfs::builder().archives(archives).build().expect("mount"))
}

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn pine_path() -> String {
    // An alpha-tested tree, wherever the archive keeps it.
    vanilla_vfs()
        .list("meshes/")
        .find(|p| p.ends_with("/treepineforest01.nif"))
        .expect("treepineforest01.nif")
        .to_owned()
}

fn barrel_at(x: f32) -> Instance {
    Instance {
        alternate: None,
        water: None,
        actor: None,
        model: "Meshes\\Clutter\\Barrel01.nif".into(),
        transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
        emittance: None,
        still: false,
    }
}

/// Streams everything in, checking nothing failed.
fn stream(scene: &mut Scene, renderer: &mut Renderer, name: &str) {
    assert!(
        scene.wait_idle(renderer, Duration::from_secs(120)),
        "streaming timed out"
    );
    let stats = scene.stats();
    println!("{name}: {stats:?}");
    for (path, err) in scene.failures() {
        println!("  failed {path}: {err}");
    }
    assert!(stats.models_resident > 0 && stats.models_failed == 0);
    assert_eq!(stats.textures_failed, 0);
}

/// Renders `instances` framed by the camera; returns RGBA8 pixels.
fn render(
    gpu: &Gpu,
    instances: Vec<Instance>,
    size: u32,
    name: &str,
    space: ShadingSpace,
) -> (Vec<u8>, f64) {
    let mut renderer = Renderer::new(gpu, Offscreen::FORMAT, space);
    let mut scene = Scene::new(vanilla_vfs(), 4);
    scene.add_instances(instances);
    stream(&mut scene, &mut renderer, name);
    draw(gpu, &mut renderer, &scene, size, name)
}

/// Draws a streamed scene; returns RGBA8 pixels and non-background coverage.
fn draw(
    gpu: &Gpu,
    renderer: &mut Renderer,
    scene: &Scene,
    size: u32,
    name: &str,
) -> (Vec<u8>, f64) {
    let mut camera = FlyCamera::default();
    let bounds = scene.bounds().expect("bounds");
    camera.frame(&bounds);
    if let Ok(z) = std::env::var("SKY_ZOOM") {
        let z: f32 = z.parse().expect("zoom");
        camera.position = bounds.center() + (camera.position - bounds.center()) / z;
    }
    let target = Offscreen::new(&gpu.device, size, size, renderer.color_format());
    let plan = scene.frame_plan(camera.position);
    renderer.render(
        &target.view,
        (size, size),
        &camera,
        &Lighting::default(),
        &plan,
        CLEAR,
    );
    let pixels = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    // The clear colour is linear and stored sRGB-encoded: read it back
    // from a corner the framed scene never reaches.
    let bg = [pixels[0], pixels[1], pixels[2]];
    let covered = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3].iter().zip(&bg).any(|(a, b)| a.abs_diff(*b) > 2))
        .count();
    let coverage = covered as f64 / f64::from(size * size);

    let path = out_dir().join(format!("{name}.png"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(&pixels).expect("png data");
    println!(
        "{name}: {} draws, coverage {:.1}%, saved {}",
        plan.draw_count(),
        coverage * 100.0,
        path.display()
    );
    (pixels, coverage)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_vanilla_barrel() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    println!("adapter: {}", gpu.adapter_name());
    let (_, coverage) = render(
        &gpu,
        vec![Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/clutter/barrel01.nif".into(),
            transform: Mat4::IDENTITY,
            emittance: None,
            still: false,
        }],
        512,
        "barrel01",
        ShadingSpace::default(),
    );
    assert!(coverage > 0.05, "only {:.2}% covered", coverage * 100.0);
}

/// The default pipeline renders the original's way (UNORM target, gamma
/// maths); the opt-in linear one differs only in look, not coverage.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn gamma_is_default_and_linear_is_opt_in() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let gamma = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    assert_eq!(gamma.color_format(), wgpu::TextureFormat::Rgba8Unorm);
    assert_eq!(gamma.shading_space(), ShadingSpace::Gamma);
    let barrel = || {
        vec![Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/clutter/barrel01.nif".into(),
            transform: Mat4::IDENTITY,
            emittance: None,
            still: false,
        }]
    };
    let (g, gc) = render(&gpu, barrel(), 256, "barrel01-gamma", ShadingSpace::Gamma);
    let (l, lc) = render(&gpu, barrel(), 256, "barrel01-linear", ShadingSpace::Linear);
    assert!(gc > 0.05 && lc > 0.05);
    assert_ne!(g, l, "linear shading should change the look");
}

/// Issue #105: nirnroot's leaves are `Own_Emit` with a bright pale-blue
/// emissive colour and no glow map. The emission tints the diffuse, so the
/// plant keeps its texture and stays green rather than drawn flat white.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn own_emit_without_a_glow_map_keeps_the_texture() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let (px, coverage) = render(
        &gpu,
        vec![Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/plants/nirnroot01.nif".into(),
            transform: Mat4::IDENTITY,
            emittance: None,
            still: false,
        }],
        256,
        "nirnroot01",
        ShadingSpace::default(),
    );
    // Thin leaves, seen edge-on.
    assert!(coverage > 0.005, "only {:.2}% covered", coverage * 100.0);
    let bg = [px[0], px[1], px[2]];
    let plant: Vec<&[u8; 4]> = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3].iter().zip(&bg).any(|(a, b)| a.abs_diff(*b) > 2))
        .collect();
    let white = plant
        .iter()
        .filter(|p| p[..3].iter().all(|&c| c > 235))
        .count();
    let greenish = plant.iter().filter(|p| p[1] > p[0] && p[1] > p[2]).count();
    println!(
        "{} plant pixels: {white} white, {greenish} greener than red and blue",
        plant.len()
    );
    assert!(white * 10 < plant.len(), "{white} of {} white", plant.len());
    assert!(
        greenish * 2 > plant.len(),
        "{greenish} of {} green",
        plant.len()
    );
}

/// Issue #178: Warmaiden's windows (`wrwindows01`, `wrwoodlattice01`) are
/// `External_Emittance` glow shapes. Their reference names an emittance
/// region whose Effect Lighting is black by day and amber at night: by day
/// they must not glow white, at night they glow amber.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn external_emittance_colours_the_glow_of_whiterun_windows() {
    const SOURCE: u64 = 0x0008_277b;
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let house = |emittance: Option<u64>| Instance {
        alternate: None,
        water: None,
        actor: None,
        model: "meshes/architecture/whiterun/wrbuildings/wrhouseblacksmith01.nif".into(),
        transform: Mat4::IDENTITY,
        emittance,
        still: false,
    };
    let shot = |emittance: Option<u64>, color: Option<[f32; 3]>, name: &str| {
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        let mut scene = Scene::new(vanilla_vfs(), 4);
        scene.add_instances(vec![house(emittance)]);
        scene.set_emittance(SOURCE, color);
        stream(&mut scene, &mut renderer, name);
        draw(&gpu, &mut renderer, &scene, 512, name).0
    };
    let white = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3].iter().all(|&c| c > 235))
            .count()
    };
    let amber = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200 && p[1] > 120 && p[2] < 110)
            .count()
    };
    let own = shot(None, None, "wrhouse-no-emittance");
    let day = shot(Some(SOURCE), Some([0.0; 3]), "wrhouse-day");
    let night = shot(
        Some(SOURCE),
        Some([242.0 / 255.0, 176.0 / 255.0, 55.0 / 255.0]),
        "wrhouse-night",
    );
    println!(
        "white: own {} day {} night {}; amber: night {} day {}",
        white(&own),
        white(&day),
        white(&night),
        amber(&night),
        amber(&day)
    );
    // The windows are small in the framed house: tens of pixels.
    assert!(white(&own) > 20, "the NIF's own colour glows white");
    assert!(white(&day) * 10 < white(&own), "dark by day");
    assert!(amber(&night) > 10, "amber at night");
    assert!(amber(&day) * 10 < amber(&night));
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_instanced_and_alpha_tested_meshes() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut instances: Vec<Instance> = (0..5).map(|i| barrel_at(i as f32 * 60.0)).collect();
    instances.push(Instance {
        alternate: None,
        water: None,
        actor: None,
        model: pine_path(),
        transform: Mat4::from_translation(Vec3::new(0.0, 120.0, 0.0)),
        emittance: None,
        still: false,
    });
    let (_, coverage) = render(
        &gpu,
        instances,
        768,
        "barrels_and_pine",
        ShadingSpace::default(),
    );
    assert!(coverage > 0.03, "only {:.2}% covered", coverage * 100.0);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn unused_assets_are_evicted_over_budget_and_stream_back() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let pine = pine_path();
    scene.add_instances([
        barrel_at(0.0),
        Instance {
            alternate: None,
            water: None,
            actor: None,
            model: pine.clone(),
            transform: Mat4::from_translation(Vec3::new(0.0, 300.0, 0.0)),
            emittance: None,
            still: false,
        },
    ]);
    stream(&mut scene, &mut renderer, "evict-before");
    let full = scene.stats();
    assert_eq!(full.models_resident, 2);

    // The pine leaves; a budget of one byte forces out everything unused.
    scene.set_gpu_budget(1);
    scene.retain_instances(|k, _| k.ends_with("barrel01.nif"));
    scene.update(&mut renderer, usize::MAX);
    let after = scene.stats();
    println!("evict-after: {after:?}");
    assert_eq!(after.models_evicted, 1);
    assert!(after.textures_evicted >= 2, "pine textures stay resident");
    assert_eq!(after.models_resident, 1);
    assert!(after.gpu_bytes < full.gpu_bytes);
    // What the barrel uses was touched this frame and survives.
    let (_, coverage) = draw(&gpu, &mut renderer, &scene, 256, "evict-barrel");
    assert!(coverage > 0.05);

    // Bring the pine back: it streams in again from the VFS.
    scene.set_gpu_budget(sky_render::scene::DEFAULT_GPU_BUDGET);
    scene.add_instances([Instance {
        alternate: None,
        water: None,
        actor: None,
        model: pine,
        transform: Mat4::from_translation(Vec3::new(0.0, 300.0, 0.0)),
        emittance: None,
        still: false,
    }]);
    stream(&mut scene, &mut renderer, "evict-reload");
    let back = scene.stats();
    assert_eq!(back.models_resident, 2);
    assert_eq!(back.gpu_bytes, full.gpu_bytes);
}

/// A texture the game draws (a book's page) is written in place while
/// its size holds, so materials bound to it see each new page.
#[test]
#[ignore = "needs a GPU"]
fn a_drawn_texture_is_written_in_place() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let page = vec![200u8; 4 * 4 * 4];
    let path = "skyforge/book/page0.dds";
    assert!(!renderer.has_texture(path));
    assert!(!renderer.write_rgba_texture(path, 4, 4, &page).expect("new"));
    assert!(renderer.has_texture(path));
    assert!(
        renderer
            .write_rgba_texture(path, 4, 4, &page)
            .expect("in place")
    );
    // Another size is a new texture; too few bytes is refused.
    assert!(
        !renderer
            .write_rgba_texture(path, 2, 2, &page)
            .expect("resized")
    );
    assert!(renderer.write_rgba_texture(path, 8, 8, &page).is_err());
}

/// Alternate textures (#114): `mountaintrim01.nif` drawn plain, with its
/// trim shape (`MountainTrim01:4`, 3D index 2) swapped to the snow
/// texture set, and with the same set naming a shape the model lacks. The
/// swap whitens the picture; the stray name changes nothing.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn alternate_textures_retexture_the_shape_they_name() {
    use sky_render::{AlternateTextures, ShapeTextureSet};
    // The trim's `MountainTrim01:4` is its snowy top; dirt darkens it.
    const DIRT: &str = "textures/landscape/dirt02.dds";
    assert!(vanilla_vfs().exists(DIRT), "{DIRT} ships with the game");
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let swap = |shape: &str| {
        let mut textures: [Option<String>; 8] = Default::default();
        textures[0] = Some(DIRT.into());
        textures[1] = Some("textures/landscape/dirt02_n.dds".into());
        Arc::new(AlternateTextures {
            sets: vec![ShapeTextureSet {
                shape: shape.into(),
                index: 2,
                textures,
                no_specular: false,
            }],
            ..Default::default()
        })
    };
    let shot = |alternate: Option<Arc<AlternateTextures>>, name: &str| {
        let trim = Instance {
            alternate,
            ..Instance::new(
                "meshes/landscape/mountains/mountaintrim01.nif",
                Mat4::IDENTITY,
            )
        };
        render(&gpu, vec![trim], 256, name, ShadingSpace::default()).0
    };
    let brightness = |px: &[u8]| {
        let bg = [px[0], px[1], px[2]];
        let lit: Vec<u32> = px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3].iter().zip(&bg).any(|(a, b)| a.abs_diff(*b) > 2))
            .map(|p| p[..3].iter().map(|&c| u32::from(c)).sum())
            .collect();
        lit.iter().sum::<u32>() as f64 / lit.len().max(1) as f64
    };
    let plain = shot(None, "trim-plain");
    let dirt = shot(Some(swap("MountainTrim01:4")), "trim-dirt");
    let stray = shot(Some(swap("NoSuchShape")), "trim-stray");
    let (p, d) = (brightness(&plain), brightness(&dirt));
    println!("mean brightness: plain {p:.0}, dirt {d:.0}");
    assert!(
        d * 1.3 < p,
        "the dirt set darkens the trim ({p:.0} -> {d:.0})"
    );
    assert_eq!(plain, stray, "an entry naming no shape changes nothing");
}

/// Issue #17: vanilla steel weapons are `EnvironmentMap` shapes
/// (`shinydull_e` masked by `_m`): the reflection shows on the blade, and
/// goes when the cube map is taken away.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn steel_weapons_reflect_their_cube_map() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    scene.add_instances(vec![Instance {
        actor: None,
        alternate: None,
        water: None,
        model: "meshes/weapons/steel/steelgreatsword.nif".into(),
        transform: Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2),
        emittance: None,
        still: false,
    }]);
    stream(&mut scene, &mut renderer, "steelgreatsword");
    let (shiny, _) = draw(&gpu, &mut renderer, &scene, 256, "steelgreatsword_env");
    assert!(renderer.remove_texture("textures/cubemaps/shinydull_e.dds"));
    renderer.invalidate_materials((0..4096).map(sky_render::batch::MaterialId));
    let (dull, _) = draw(&gpu, &mut renderer, &scene, 256, "steelgreatsword_noenv");
    let (mut changed, mut brighter) = (0, 0);
    for (a, b) in shiny.as_chunks::<4>().0.iter().zip(dull.as_chunks::<4>().0) {
        let (sa, sb): (u32, u32) = (
            a[..3].iter().map(|&c| u32::from(c)).sum(),
            b[..3].iter().map(|&c| u32::from(c)).sum(),
        );
        if sa.abs_diff(sb) > 6 {
            changed += 1;
            brighter += usize::from(sa > sb);
        }
    }
    println!("{changed} pixels changed, {brighter} brighter with the reflection");
    assert!(changed > 200, "the cube map barely shows: {changed} pixels");
    assert!(brighter * 10 >= changed * 9, "reflections only add light");
}

/// The stone of Dustman's Cairn: its ring wall and its arches share it.
const STONE: &str = "textures/dungeons/ridgedstone05.dds";

fn mesh_path(vfs: &Vfs, file: &str) -> String {
    let suffix = format!("/{file}");
    let path = vfs.list("meshes/").find(|p| p.ends_with(&suffix));
    path.unwrap_or_else(|| panic!("{file}")).to_owned()
}

/// Alternate textures that put dirt on every shape of `model` wearing
/// [`STONE`], so that the instance keeps the model but not the stone.
fn without_stone(vfs: &Vfs, model: &str) -> Arc<sky_render::AlternateTextures> {
    let loaded = sky_render::model::Model::from_nif_bytes(&vfs.read(model).expect(model));
    let sets: Vec<_> = loaded
        .expect(model)
        .shapes
        .iter()
        .filter(|s| {
            let diffuse = s.material.textures.diffuse.as_deref();
            diffuse.is_some_and(|d| sky_vfs::normalize_path(d) == STONE)
        })
        .map(|s| {
            let mut textures: [Option<String>; 8] = Default::default();
            textures[0] = Some("textures/landscape/dirt02.dds".into());
            sky_render::ShapeTextureSet {
                shape: s.name.clone().unwrap_or_default(),
                index: s.index,
                textures,
                no_specular: false,
            }
        })
        .collect();
    assert!(!sets.is_empty(), "{model} wears {STONE}");
    Arc::new(sky_render::AlternateTextures { sets, attach: None })
}

/// A block of distant land wearing every diffuse and normal map of
/// `model`, so that nothing of it is left to be asked for.
fn lod_wearing(vfs: &Vfs, model: &str) -> sky_render::lod::LodMesh {
    use sky_render::lod::{LodBlock, LodKind, LodMesh, LodShape};
    let loaded = sky_render::model::Model::from_nif_bytes(&vfs.read(model).expect(model));
    let shapes = loaded.expect(model).shapes.into_iter().map(|s| LodShape {
        bounds: s.mesh.bounds.expect("bounds"),
        mesh: s.mesh,
        cells: Vec::new(),
        diffuse: s.material.textures.diffuse,
        normal: s.material.textures.normal,
        model_space_normals: false,
        alpha_test: None,
        two_sided: false,
        clip_loaded: false,
    });
    LodMesh {
        block: LodBlock::new(4, 0, 0),
        kind: LodKind::Objects,
        shapes: shapes.collect(),
        water: Vec::new(),
        trees: None,
    }
}

/// A texture that left the GPU and comes back returns to every material
/// that binds it, whoever asked for it: a model drawn afterwards finds it
/// resident and waits for nothing. Before this the arches of Dustman's
/// Cairn stood white beside its textured ring wall.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_texture_that_comes_back_returns_to_every_material() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let vfs = vanilla_vfs();
    let arches = mesh_path(&vfs, "nordwelling03extpylons01.nif");
    let ring = mesh_path(&vfs, "nordwelling03extbaseb.nif");
    let plain = |m: &str| Instance::new(m, Mat4::IDENTITY);
    let picture = |r: &mut Renderer, s: &Scene| draw(&gpu, r, s, 256, "stone").0;
    let (wanted, _) = render(
        &gpu,
        vec![plain(&arches)],
        256,
        "stone-fresh",
        ShadingSpace::default(),
    );
    // Who brings the stone back: another model, or distant land, which
    // waits with no material.
    for by_lod in [false, true] {
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        let mut scene = Scene::new(Arc::clone(&vfs), 4);
        scene.add_instances([Instance {
            alternate: Some(without_stone(&vfs, &arches)),
            ..plain(&arches)
        }]);
        stream(&mut scene, &mut renderer, "stone-dirt");
        scene.set_gpu_budget(1);
        scene.update(&mut renderer, usize::MAX);
        assert!(!renderer.has_texture(STONE), "the stone left the GPU");
        assert_eq!(scene.stats().models_evicted, 0);
        scene.set_gpu_budget(sky_render::scene::DEFAULT_GPU_BUDGET);
        if by_lod {
            scene.add_lod(1, lod_wearing(&vfs, &arches));
        } else {
            scene.add_instances([plain(&ring)]);
        }
        for _ in 0..3 {
            stream(&mut scene, &mut renderer, "stone-back");
        }
        assert!(renderer.has_texture(STONE), "lod {by_lod}");
        scene.retain_instances(|_, _| false);
        scene.remove_lod(1);
        scene.add_instances([plain(&arches)]);
        stream(&mut scene, &mut renderer, "stone-arches");
        assert!(picture(&mut renderer, &scene) == wanted, "lod {by_lod}");

        // Models that go take their materials off the texture's list.
        scene.retain_instances(|_, _| false);
        scene.set_gpu_budget(1);
        scene.update(&mut renderer, usize::MAX);
        assert_eq!(scene.texture_users(STONE), 0);
    }
}

/// A scene where nothing changes is not walked each frame for what it
/// uses, and what it draws survives the next cut all the same, though it
/// was not looked at for long.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn an_idle_scene_is_looked_over_in_turns_and_keeps_what_it_draws() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    let pine = pine_path();
    scene.add_instances([barrel_at(0.0), Instance::new(&pine, Mat4::IDENTITY)]);
    stream(&mut scene, &mut renderer, "idle");
    let idle = |scene: &mut Scene, renderer: &mut Renderer| {
        let before = scene.stats().residency_passes;
        for _ in 0..100 {
            scene.update(renderer, usize::MAX);
        }
        scene.stats().residency_passes - before
    };
    let passes = idle(&mut scene, &mut renderer);
    assert!((1..=4).contains(&passes), "{passes} passes in 100 frames");

    scene.retain_instances(|k, _| k.ends_with("barrel01.nif"));
    idle(&mut scene, &mut renderer);
    scene.set_gpu_budget(1);
    scene.update(&mut renderer, usize::MAX);
    let after = scene.stats();
    assert_eq!((after.models_evicted, after.models_resident), (1, 1));
    let (_, coverage) = draw(&gpu, &mut renderer, &scene, 256, "idle-barrel");
    assert!(coverage > 0.05, "what is drawn was evicted");
    // Over the budget it is looked over every frame.
    assert_eq!(idle(&mut scene, &mut renderer), 100);
}

/// A model that stayed on the GPU while one of its textures left it asks
/// for the texture at the first frame it is drawn again, however long the
/// scene stood idle.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn an_instance_added_to_an_idle_scene_asks_for_its_textures_at_once() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let vfs = vanilla_vfs();
    let arches = mesh_path(&vfs, "nordwelling03extpylons01.nif");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(Arc::clone(&vfs), 4);
    scene.add_instances([Instance {
        alternate: Some(without_stone(&vfs, &arches)),
        ..Instance::new(&arches, Mat4::IDENTITY)
    }]);
    stream(&mut scene, &mut renderer, "idle-dirt");
    scene.set_gpu_budget(1);
    scene.update(&mut renderer, usize::MAX);
    scene.set_gpu_budget(sky_render::scene::DEFAULT_GPU_BUDGET);
    assert!(!renderer.has_texture(STONE), "the stone left the GPU");
    // One frame short of a turn, so that the next is none.
    for _ in 0..100 {
        scene.update(&mut renderer, usize::MAX);
    }
    let passes = scene.stats().residency_passes;
    for _ in 0..100 {
        scene.update(&mut renderer, usize::MAX);
        if scene.stats().residency_passes != passes {
            break;
        }
    }
    assert_ne!(
        scene.stats().residency_passes,
        passes,
        "no turn in 100 frames"
    );
    scene.add_instances([Instance::new(&arches, Mat4::IDENTITY)]);
    scene.update(&mut renderer, usize::MAX);
    let s = scene.stats();
    assert!(
        s.textures_pending > 0 || renderer.has_texture(STONE),
        "not asked for: {s:?}"
    );
}

/// What is handed to a scene that stood idle streams in as before: a
/// prefetch set and a block of distant land.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_prefetch_and_distant_land_stream_into_an_idle_scene() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let vfs = vanilla_vfs();
    let arches = mesh_path(&vfs, "nordwelling03extpylons01.nif");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(Arc::clone(&vfs), 4);
    scene.add_instances([barrel_at(0.0)]);
    stream(&mut scene, &mut renderer, "handed-before");
    let idle = |scene: &mut Scene, renderer: &mut Renderer| {
        for _ in 0..40 {
            scene.update(renderer, usize::MAX);
        }
    };
    // Frames till `done`, well within one of the game's waits.
    let until = |scene: &mut Scene, r: &mut Renderer, done: &dyn Fn(&Scene, &Renderer) -> bool| {
        for _ in 0..2000 {
            scene.update(r, usize::MAX);
            if done(scene, r) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never came: {:?}", scene.stats());
    };
    idle(&mut scene, &mut renderer);
    scene.set_prefetch([arches.clone()], []);
    until(&mut scene, &mut renderer, &|s, _| {
        s.stats().prefetch_pending == 0
    });
    assert_eq!(scene.stats().models_resident, 2);
    assert!(renderer.has_texture(STONE), "the prefetched textures");

    scene.set_prefetch([], []);
    scene.set_gpu_budget(1);
    scene.update(&mut renderer, usize::MAX);
    scene.set_gpu_budget(sky_render::scene::DEFAULT_GPU_BUDGET);
    idle(&mut scene, &mut renderer);
    assert!(!renderer.has_texture(STONE));
    scene.add_lod(1, lod_wearing(&vfs, &arches));
    until(&mut scene, &mut renderer, &|_, r| r.has_texture(STONE));
}

/// With no time to spend, an update still takes one model and one texture
/// in, so that what waits moves on; the rest waits for the next.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_scene_short_of_time_takes_in_one_model_and_one_texture_an_update() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut scene = Scene::new(vanilla_vfs(), 4);
    scene.set_take_time(Some(Duration::ZERO));
    let pine = pine_path();
    scene.add_instances([barrel_at(0.0), Instance::new(&pine, Mat4::IDENTITY)]);
    for _ in 0..300 {
        let before = scene.stats();
        // Long enough for all that was asked for to be loaded.
        std::thread::sleep(Duration::from_millis(100));
        scene.update(&mut renderer, usize::MAX);
        let after = scene.stats();
        assert!(after.models_resident <= before.models_resident + 1);
        assert!(after.textures_resident <= before.textures_resident + 1);
        if after.models_pending + after.textures_pending == 0 {
            break;
        }
    }
    let s = scene.stats();
    assert_eq!((s.models_resident, s.models_failed), (2, 0), "{s:?}");
    assert!(s.textures_resident > 2 && s.textures_pending == 0, "{s:?}");
}
