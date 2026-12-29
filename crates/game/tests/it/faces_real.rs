//! Heads built from head parts and face morphs against the FaceGen heads
//! the game ships for the same NPCs. Needs the game data (and a GPU for
//! the portraits); never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it faces_real:: -- --ignored --nocapture`
//! PNGs go to `$SKY_RENDER_OUT` (default: `sky-render-out` in the system
//! temp directory).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::adapt;
use sky_loadorder::GlobalFormId;
use sky_nif::Nif;
use sky_nif::blocks::{BSTriShape, NiSkinInstance};
use sky_render::skin::slot_bit;
use sky_render::{FlyCamera, Gpu, Instance, Offscreen, Renderer, Scene, ShadingSpace};
use sky_world::World;
use sky_world::actors::{ActorRecords, Appearance, Form, HEAD_SLOTS, PartKind};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];
const HUMAN: &str = "meshes/actors/character/";

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

fn vanilla_vfs(dir: &Path) -> sky_vfs::Vfs {
    let mut bsas: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read data dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            n.ends_with(".bsa")
                && (n.starts_with("skyrim - ")
                    || ["update", "dawnguard", "hearthfires", "dragonborn"]
                        .iter()
                        .any(|m| n.starts_with(m)))
        })
        .collect();
    bsas.sort();
    sky_vfs::Vfs::builder()
        .archives(&bsas)
        .build()
        .expect("vfs")
}

/// The world twice: as shipped, and with the FaceGen heads hidden so that
/// every head is built from head parts.
fn worlds(dir: &Path, vfs: &Arc<sky_vfs::Vfs>) -> (World<'static>, World<'static>) {
    let open = |hide: bool| {
        let probe = Arc::clone(vfs);
        World::open(dir, &MASTERS)
            .expect("world")
            .with_asset_probe(Arc::new(move |p: &str| {
                probe.exists(p) && !(hide && p.contains("/facegeom/"))
            }))
    };
    (open(false), open(true))
}

/// Human NPCs that provide their own traits, with the FaceGen head they
/// ship with and their appearance built from head parts.
fn sample(shipped: &World, built: &World) -> Vec<(GlobalFormId, String, Appearance)> {
    let mut out = Vec::new();
    for id in shipped.ids_with_signature(*b"NPC_") {
        let (Ok(a), Ok(b)) = (
            shipped.actor_appearance(id, id),
            built.actor_appearance(id, id),
        ) else {
            continue;
        };
        if a.traits != id || !a.skeleton.starts_with(HUMAN) {
            continue;
        }
        let Some(head) = a
            .parts
            .iter()
            .find(|p| p.kind == PartKind::Head && p.model.contains("/facegeom/"))
        else {
            continue;
        };
        out.push((id, head.model.clone(), b));
    }
    out
}

fn percentile(sorted: &[f32], p: f64) -> f32 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// Every vanilla human NPC: the head built from its head parts and face
/// morphs has the FaceGen head's shapes (one per head part, named after
/// it) and, vertex for vertex, its positions.
/// The dismemberment partitions on the game's head parts and FaceGen heads
/// fall in [`HEAD_SLOTS`] or in no slot, but for one: a hairline is marked
/// 132, the body's slot, and must not go when its owner wears a cuirass.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn heads_use_the_slots_of_the_head_but_for_a_hairline() {
    let dir = data_dir();
    let vfs = vanilla_vfs(&dir);
    let world = World::open(&dir, &MASTERS).expect("world");
    let mut models: Vec<String> = world
        .ids_with_signature(*b"HDPT")
        .into_iter()
        .filter_map(|id| match ActorRecords::form(&world, id) {
            Some(Form::HeadPart(h)) => h.model,
            _ => None,
        })
        .collect();
    models.extend(
        vfs.list("meshes/actors/character/facegendata/facegeom/")
            .filter(|p| p.ends_with(".nif"))
            .map(str::to_owned),
    );
    models.sort_unstable();
    models.dedup();
    let mut read = 0;
    let mut parts: BTreeMap<u16, usize> = BTreeMap::new();
    let mut outside: BTreeMap<(u16, String), usize> = BTreeMap::new();
    for path in &models {
        let Some(nif) = vfs.read(path).ok().and_then(|b| Nif::parse(&b).ok()) else {
            continue;
        };
        read += 1;
        for shape in (0..nif.blocks().len() as u32).filter_map(|i| nif.get::<BSTriShape>(i)) {
            let skin = nif.get_ref::<NiSkinInstance>(shape.skin);
            for part in skin
                .and_then(|s| s.dismember_partitions.as_ref())
                .into_iter()
                .flatten()
            {
                *parts.entry(part.body_part).or_default() += 1;
                if slot_bit(part.body_part).is_some_and(|b| b & !HEAD_SLOTS != 0) {
                    let name = shape.av.net.name.clone().unwrap_or_default();
                    *outside.entry((part.body_part, name)).or_default() += 1;
                }
            }
        }
    }
    println!("{read} of {} head models read", models.len());
    println!("body parts of their partitions: {parts:?}");
    println!("outside the head's slots: {outside:?}");
    assert!(read > 2500, "{read}");
    assert!(!outside.is_empty());
    assert!(
        outside
            .keys()
            .all(|(part, name)| *part == 132 && name.to_lowercase().contains("hairline")),
        "{outside:?}"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn morph_built_heads_match_facegen() {
    let dir = data_dir();
    let vfs = Arc::new(vanilla_vfs(&dir));
    let (shipped, built) = worlds(&dir, &vfs);
    let t = Instant::now();
    let npcs = sample(&shipped, &built);
    println!(
        "{} human NPCs with FaceGen heads in {:?}",
        npcs.len(),
        t.elapsed()
    );
    assert!(npcs.len() > 2500, "{}", npcs.len());

    let mut tris: HashMap<String, Option<sky_tri::Tri>> = HashMap::new();
    let mut errors: Vec<f32> = Vec::new();
    let mut head_max: Vec<(f32, String)> = Vec::new();
    let mut unmorphed: Vec<f32> = Vec::new();
    let mut missing: BTreeMap<String, usize> = BTreeMap::new();
    let mut extra: BTreeMap<String, usize> = BTreeMap::new();
    let mut textures_differ: Vec<String> = Vec::new();
    let mut unmatched: Vec<String> = Vec::new();
    // Each NPC of a playable race, with that race and its sex.
    let playable: Vec<(GlobalFormId, (String, bool))> = (npcs.iter())
        .filter_map(|(id, _, _)| {
            let Some(Form::Npc(n)) = ActorRecords::form(&shipped, *id) else {
                return None;
            };
            let race = n.race?;
            let Some(Form::Race(r)) = ActorRecords::form(&shipped, race) else {
                return None;
            };
            let listed = r.data?.flags & 1 != 0;
            listed.then_some((*id, (r.morph_race, n.female)))
        })
        .collect();
    let mut per_race: BTreeMap<(String, bool), (usize, f32)> = BTreeMap::new();
    let t = Instant::now();
    for (id, facegen, a) in &npcs {
        let fg_bytes = vfs.read(facegen).expect("nif");
        let fg_nif = sky_nif::Nif::parse(&fg_bytes).expect("parse");
        let fg: Vec<sky_nif::Mesh> = fg_nif.meshes().filter_map(Result::ok).collect();
        let mut fg_by_name: HashMap<String, &sky_nif::Mesh> = fg
            .iter()
            .filter_map(|m| Some((m.name.as_deref()?.to_ascii_lowercase(), m)))
            .collect();
        let mut worst = 0f32;
        for p in a.parts.iter().filter(|p| p.kind == PartKind::Head) {
            let name = p.name.clone().unwrap_or_default().to_ascii_lowercase();
            let Some(target) = fg_by_name.remove(&name) else {
                *extra.entry(format!("{id:?} {name}")).or_default() += 1;
                continue;
            };
            for m in &p.morphs {
                tris.entry(m.tri.clone())
                    .or_insert_with(|| sky_tri::Tri::parse(&vfs.read(&m.tri).ok()?).ok());
            }
            let files: Vec<(&sky_tri::Tri, &[(String, f32)])> = p
                .morphs
                .iter()
                .filter_map(|m| Some((tris.get(&m.tri)?.as_ref()?, m.weights.as_slice())))
                .collect();
            let part_bytes = vfs.read(&p.model).expect("part nif");
            let part_nif = sky_nif::Nif::parse(&part_bytes).expect("parse");
            let mut part_material = None;
            for mut mesh in part_nif.meshes().filter_map(Result::ok) {
                if mesh.positions.len() != target.positions.len() {
                    continue;
                }
                part_material = Some(sky_render::Material::for_mesh(&part_nif, &mesh));
                let before: Vec<f32> = mesh
                    .positions
                    .iter()
                    .zip(&target.positions)
                    .map(|(a, b)| (Vec3::from(*a) - Vec3::from(*b)).length())
                    .collect();
                sky_render::model::morph_mesh(&mut mesh, &files);
                for (i, (a, b)) in mesh.positions.iter().zip(&target.positions).enumerate() {
                    let e = (Vec3::from(*a) - Vec3::from(*b)).length();
                    errors.push(e);
                    unmorphed.push(before[i]);
                    worst = worst.max(e);
                }
                break;
            }
            if part_material.is_none() {
                // No shape of the part has the FaceGen shape's vertices.
                unmatched.push(format!("{id:?} {name} ({})", p.model));
            }
            // The face (the FaceGen shape with a tint map) draws with the
            // FaceGen face's textures: the replacements, else the part
            // NIF's own.
            let m = sky_render::Material::for_mesh(&fg_nif, target);
            if let (Some(own), Some(_)) = (&part_material, &m.textures.inner) {
                let slots = |t: &sky_render::material::TextureSlots| {
                    [
                        t.diffuse.clone(),
                        t.normal.clone(),
                        t.glow.clone(),
                        t.height.clone(),
                        t.backlight.clone(),
                    ]
                };
                let (want, nif) = (slots(&m.textures), slots(&own.textures));
                for (k, slot) in [0u8, 1, 2, 3, 7].into_iter().enumerate() {
                    let ours = p
                        .textures
                        .iter()
                        .find(|(s, _)| *s == slot)
                        .map(|(_, t)| t.clone())
                        .or_else(|| nif[k].clone());
                    if ours != want[k] {
                        textures_differ
                            .push(format!("{id:?} slot {slot}: {ours:?} vs {:?}", want[k]));
                    }
                }
            }
        }
        for name in fg_by_name.keys() {
            *missing.entry(name.clone()).or_default() += 1;
        }
        head_max.push((worst, format!("{id:?}")));
        if let Some(look) = playable.iter().find(|p| p.0 == *id) {
            let e = per_race.entry(look.1.clone()).or_insert((0, 0.0));
            *e = (e.0 + 1, e.1.max(worst));
        }
    }
    let elapsed = t.elapsed();
    errors.sort_by(f32::total_cmp);
    unmorphed.sort_by(f32::total_cmp);
    head_max.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mean = errors.iter().sum::<f32>() / errors.len() as f32;
    let dist = |v: &[f32]| {
        format!(
            "p50 {:.4} p90 {:.4} p99 {:.4} p99.9 {:.4} max {:.4}",
            percentile(v, 0.5),
            percentile(v, 0.9),
            percentile(v, 0.99),
            percentile(v, 0.999),
            v[v.len() - 1]
        )
    };
    let heads: Vec<f32> = head_max.iter().map(|h| h.0).collect();
    println!(
        "{} heads, {} vertices compared in {elapsed:?} (game units; 1 unit is about 1.4 cm)",
        npcs.len(),
        errors.len()
    );
    println!("per vertex: mean {mean:.4} {}", dist(&errors));
    println!("per head (worst vertex): {}", dist(&heads));
    println!("by playable race and female (NPCs, worst vertex): {per_race:?}");
    println!("without morphs, per vertex: {}", dist(&unmorphed));
    println!(
        "worst heads: {:?}",
        &head_max[head_max.len().saturating_sub(5)..]
    );
    println!("FaceGen shapes not built: {missing:?}");
    println!("built parts not in the FaceGen head: {extra:?}");
    println!(
        "parts without a shape of the FaceGen shape's size: {} {:?}",
        unmatched.len(),
        &unmatched[..unmatched.len().min(10)]
    );
    println!(
        "face texture mismatches: {} {:?}",
        textures_differ.len(),
        &textures_differ[..textures_differ.len().min(10)]
    );
    assert!(percentile(&errors, 0.99) < 0.02, "{}", dist(&errors));
    assert!(errors[errors.len() - 1] < 0.25, "{}", dist(&errors));
    // The ten playable races, both sexes.
    assert_eq!(per_race.len(), 20, "{per_race:?}");
    assert!(missing.is_empty(), "{missing:?}");
    assert!(unmatched.is_empty(), "{unmatched:?}");
    // The one exception: a Khajiit (0x105551) whose FaceGen head has no
    // hair though its record lists two hair parts.
    assert!(extra.keys().all(|k| k.contains("(1070417)")), "{extra:?}");
    // Astrid (0x4D6D0, her own race) is the one face whose FaceGen
    // textures follow none of the rules.
    assert!(
        textures_differ.iter().all(|t| t.contains("(317136)")),
        "{textures_differ:?}"
    );
}

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

const SIZE: (u32, u32) = (1280, 720);

fn save_png(path: &Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

/// Close-ups: each NPC with its head built from head parts and morphs
/// next to the same NPC with its FaceGen head. The built head stands on
/// the left of the front view (and in front in the side view), FaceGen's
/// on the right.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_facegen_and_built_heads_side_by_side() {
    let dir = data_dir();
    let vfs = Arc::new(vanilla_vfs(&dir));
    let (shipped, built) = worlds(&dir, &vfs);
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut lighting = adapt::cell_lighting(None);
    lighting.ambient = Vec3::splat(0.45);
    // Bolgeir Bearclaw (Nord), Endarie (High Elf), Greta (Nord), Nura
    // (Nord), Kharag gro-Shurkul (Orc), and the first Dawnguard vampire
    // whose built head carries the vampire morph.
    let vampire = shipped
        .ids_with_signature(*b"NPC_")
        .into_iter()
        .find(|&id| {
            id.plugin_index() == 2
                && built.actor_appearance(id, id).is_ok_and(|b| {
                    b.traits == id
                        && b.parts.iter().any(|p| {
                            p.morphs
                                .iter()
                                .any(|m| m.weights.iter().any(|(n, _)| n == "VampireMorph"))
                        })
                })
        });
    let npcs = [0x13264u64, 0x1326F, 0x13283, 0x13372, 0x13B7E]
        .map(GlobalFormId)
        .into_iter()
        .chain(vampire);
    let out = out_dir();
    for id in npcs {
        let raw = id.0;
        let (a, b) = match (
            shipped.actor_appearance(id, id),
            built.actor_appearance(id, id),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (a, b) => {
                println!("{raw:08x}: no appearance ({:?} / {:?})", a.err(), b.err());
                continue;
            }
        };
        let place = |ap: &Appearance, x: f32| {
            let mut recipe = adapt::actor_recipe(ap);
            recipe.animation = None;
            Instance {
                model: format!("faces/{raw:08x}/{x}"),
                transform: adapt::model_matrix(&sky_world::Transform {
                    position: [x, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    scale: ap.height,
                }),
                actor: Some(Arc::new(recipe)),
                emittance: None,
                alternate: None,
                water: None,
                still: false,
            }
        };
        let mut scene = Scene::new(Arc::clone(&vfs), 4);
        scene.add_instances([place(&a, -14.0), place(&b, 14.0)]);
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
        for (p, e) in scene.failures().iter().take(5) {
            println!("  failed {p}: {e}");
        }
        let head = 121.0 * a.height;
        for (label, eye, yaw) in [
            (
                "front",
                Vec3::new(0.0, 46.0, head),
                -std::f32::consts::FRAC_PI_2,
            ),
            ("side", Vec3::new(46.0, 30.0, head), -2.3),
        ] {
            let camera = FlyCamera {
                position: eye,
                yaw,
                pitch: -0.05,
                ..FlyCamera::default()
            };
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                SIZE,
                &camera,
                &lighting,
                &plan,
                wgpu::Color {
                    r: 0.2,
                    g: 0.2,
                    b: 0.22,
                    a: 1.0,
                },
            );
            let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
            let path = out.join(format!("face-{raw:08x}-{label}.png"));
            save_png(&path, &px);
            println!("{raw:08x} {label}: {}", path.display());
        }
    }
}
