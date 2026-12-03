//! Streams placed models and their textures through the VFS onto the GPU.
//!
//! Parsing, packing and texture preparation run on worker threads
//! ([`AssetCache`]); [`Scene::update`] only uploads finished assets, within
//! a per-frame byte budget, and instances whose model is not resident yet
//! are skipped. Textures arrive after their meshes: materials start with
//! neutral fallbacks and are rebound when the real textures land.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use sky_dds::Dds;
use sky_vfs::{Vfs, normalize_path};

use crate::batch::{DrawItem, Instance, MaterialId, MeshId};
use crate::cache::{AssetCache, AssetState};
use crate::gpu::Renderer;
use crate::mesh::Aabb;
use crate::model::Model;
use crate::texture::TextureUpload;

struct ResidentShape {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
    blended: bool,
    center: Vec3,
}

/// Load counters for diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub models_resident: usize,
    pub models_pending: usize,
    pub models_failed: usize,
    pub textures_resident: usize,
    pub textures_pending: usize,
    pub textures_failed: usize,
}

/// Placed instances plus the streaming state of their assets.
pub struct Scene {
    models: AssetCache<Model>,
    textures: AssetCache<TextureUpload>,
    instances: Vec<(String, Mat4)>,
    resident: HashMap<String, Vec<ResidentShape>>,
    model_bounds: HashMap<String, Aabb>,
    /// Materials waiting on each texture path.
    waiting: HashMap<String, Vec<MaterialId>>,
    ready_models: VecDeque<String>,
    ready_textures: VecDeque<String>,
    stats: StreamStats,
    failures: Vec<(String, String)>,
}

/// Textures bound by the current shader.
fn bound_textures(m: &crate::material::Material) -> impl Iterator<Item = &String> {
    let glow = if m.glow_map {
        m.textures.glow.as_ref()
    } else {
        None
    };
    [
        m.textures.diffuse.as_ref(),
        m.textures.normal.as_ref(),
        glow,
    ]
    .into_iter()
    .flatten()
}

impl Scene {
    /// Starts `threads` loader threads per asset kind reading from `vfs`.
    pub fn new(vfs: Arc<Vfs>, threads: usize) -> Scene {
        let v = Arc::clone(&vfs);
        let models = AssetCache::new(threads, move |path: &str| {
            let bytes = v.read(path).map_err(|e| e.to_string())?;
            Model::from_nif_bytes(&bytes).map_err(|e| e.to_string())
        });
        let textures = AssetCache::new(threads, move |path: &str| {
            let bytes = vfs.read(path).map_err(|e| e.to_string())?;
            let dds = Dds::parse(&bytes).map_err(|e| e.to_string())?;
            TextureUpload::from_dds(&dds).map_err(|e| e.to_string())
        });
        Scene {
            models,
            textures,
            instances: Vec::new(),
            resident: HashMap::new(),
            model_bounds: HashMap::new(),
            waiting: HashMap::new(),
            ready_models: VecDeque::new(),
            ready_textures: VecDeque::new(),
            stats: StreamStats::default(),
            failures: Vec::new(),
        }
    }

    /// Places instances and queues their models.
    pub fn add_instances(&mut self, instances: impl IntoIterator<Item = Instance>) {
        for inst in instances {
            let key = normalize_path(&inst.model);
            self.models.request(&key);
            self.instances.push((key, inst.transform));
        }
    }

    /// Uploads finished assets, spending at most about `budget_bytes` of
    /// texture data; returns the number of assets made resident.
    pub fn update(&mut self, r: &mut Renderer, budget_bytes: usize) -> usize {
        self.ready_models.extend(self.models.poll());
        self.ready_textures.extend(self.textures.poll());
        let mut uploaded = 0;
        // Meshes are small: upload all that are ready.
        while let Some(key) = self.ready_models.pop_front() {
            match self.models.get(&key) {
                AssetState::Ready(model) => {
                    self.make_resident(r, &key, &model);
                    uploaded += 1;
                }
                AssetState::Failed(e) => {
                    self.stats.models_failed += 1;
                    self.failures.push((key, e.to_string()));
                }
                _ => {}
            }
        }
        let mut spent = 0usize;
        let mut touched = Vec::new();
        while spent < budget_bytes {
            let Some(key) = self.ready_textures.pop_front() else {
                break;
            };
            match self.textures.get(&key) {
                AssetState::Ready(up) => {
                    spent += up.byte_len();
                    match r.upload_texture(&key, &up) {
                        Ok(()) => {
                            self.stats.textures_resident += 1;
                            uploaded += 1;
                        }
                        Err(e) => {
                            self.stats.textures_failed += 1;
                            self.failures.push((key.clone(), e.to_string()));
                        }
                    }
                }
                AssetState::Failed(e) => {
                    self.stats.textures_failed += 1;
                    self.failures.push((key.clone(), e.to_string()));
                }
                _ => {}
            }
            touched.extend(self.waiting.remove(&key).unwrap_or_default());
        }
        r.refresh_materials(touched);
        self.stats.models_pending = self.models.pending() + self.ready_models.len();
        self.stats.textures_pending = self.textures.pending() + self.ready_textures.len();
        uploaded
    }

    fn make_resident(&mut self, r: &mut Renderer, key: &str, model: &Model) {
        let mut shapes = Vec::with_capacity(model.shapes.len());
        for s in &model.shapes {
            let mesh = r.upload_mesh(&s.mesh);
            let material = r.add_material(&s.material);
            for tex in bound_textures(&s.material) {
                if !r.has_texture(tex) && self.textures.request(tex).is_pending() {
                    self.waiting.entry(tex.clone()).or_default().push(material);
                }
            }
            let center = s
                .mesh
                .bounds
                .map_or(Vec3::ZERO, |b| b.transformed(&s.mesh.transform).center());
            shapes.push(ResidentShape {
                mesh,
                material,
                local: s.mesh.transform,
                blended: s.material.is_blended(),
                center,
            });
        }
        if let Some(b) = model.bounds {
            self.model_bounds.insert(key.to_owned(), b);
        }
        self.resident.insert(key.to_owned(), shapes);
        self.stats.models_resident += 1;
    }

    /// One draw per resident shape of every instance; instances whose
    /// model is still loading are skipped.
    pub fn draw_items(&self) -> Vec<DrawItem> {
        let mut out = Vec::new();
        for (key, xf) in &self.instances {
            let Some(shapes) = self.resident.get(key) else {
                continue;
            };
            for s in shapes {
                out.push(DrawItem {
                    mesh: s.mesh,
                    material: s.material,
                    transform: *xf * s.local,
                    blended: s.blended,
                    center: xf.transform_point3(s.center),
                });
            }
        }
        out
    }

    /// World bounds of every resident instance.
    pub fn bounds(&self) -> Option<Aabb> {
        self.instances
            .iter()
            .filter_map(|(k, xf)| Some(self.model_bounds.get(k)?.transformed(xf)))
            .reduce(|a, b| a.union(&b))
    }

    pub fn stats(&self) -> StreamStats {
        self.stats
    }

    /// Assets that failed to load or upload, with the reason.
    pub fn failures(&self) -> &[(String, String)] {
        &self.failures
    }

    /// Blocks until every queued model and texture is resident or failed,
    /// or `timeout` passes (tools and tests; the viewer never calls this).
    pub fn wait_idle(&mut self, r: &mut Renderer, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.update(r, usize::MAX);
            let s = self.stats;
            if s.models_pending == 0 && s.textures_pending == 0 {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let slice = left.min(Duration::from_millis(5));
            let (m, _) = self.models.wait_idle(slice);
            self.ready_models.extend(m);
            let (t, _) = self.textures.wait_idle(slice);
            self.ready_textures.extend(t);
        }
    }
}
