//! Worker threads that read models' collision and build shapes, so the
//! frame never waits on a NIF read or a BVH build.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rapier3d::prelude::SharedShape;

use crate::build::{ModelShapes, model_shapes, terrain_shape};
use crate::collision::{ModelCollision, Motion, Part, model_collision};
use crate::layers::{LayerMask, blocks_character};

/// Reads a model file (a `meshes/...` path) into memory.
pub type ModelSource = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;

/// A model at a reference scale. The scale is kept as its bits so equal
/// scales share shapes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelKey {
    pub path: String,
    pub scale_bits: u32,
}

impl ModelKey {
    pub fn new(path: &str, scale: f32) -> ModelKey {
        // Scales within 1/1024 of each other share shapes.
        let q = (scale * 1024.0).round() / 1024.0;
        ModelKey {
            path: path.to_owned(),
            scale_bits: q.to_bits(),
        }
    }

    pub fn scale(&self) -> f32 {
        f32::from_bits(self.scale_bits)
    }
}

pub(crate) enum Job {
    Model(ModelKey),
    Terrain {
        key: u64,
        origin: glam::Vec2,
        heights: Vec<f32>,
    },
}

pub(crate) enum Done {
    Model {
        key: ModelKey,
        shapes: Result<Arc<ModelShapes>, String>,
        took: Duration,
    },
    Terrain {
        key: u64,
        shape: Option<SharedShape>,
        took: Duration,
    },
}

/// Whether a part goes into the fixed world the character walks in:
/// solid for the character, and not simulated (dynamic clutter is not
/// in the world yet, see the crate docs).
pub fn is_static_obstacle(mask: LayerMask, part: &Part) -> bool {
    !part.phantom && part.motion != Motion::Dynamic && blocks_character(mask, part.layer)
}

pub(crate) struct Loader {
    jobs: Option<Sender<Job>>,
    done: Receiver<Done>,
    workers: Vec<JoinHandle<()>>,
}

type Cache = Arc<Mutex<HashMap<String, Arc<ModelCollision>>>>;

/// Parsed models kept for other scales of the same model.
const PARSED_CACHE: usize = 2048;

fn load_model(
    source: &ModelSource,
    cache: &Cache,
    path: &str,
) -> Result<Arc<ModelCollision>, String> {
    if let Some(m) = cache.lock().ok().and_then(|c| c.get(path).cloned()) {
        return Ok(m);
    }
    let bytes = source(path)?;
    let nif = sky_nif::Nif::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let m = Arc::new(model_collision(&nif));
    if let Ok(mut c) = cache.lock() {
        if c.len() >= PARSED_CACHE {
            c.clear();
        }
        c.insert(path.to_owned(), Arc::clone(&m));
    }
    Ok(m)
}

fn run(job: Job, source: &ModelSource, cache: &Cache, mask: LayerMask) -> Done {
    let t = Instant::now();
    match job {
        Job::Model(key) => {
            let shapes = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load_model(source, cache, &key.path).map(|m| {
                    Arc::new(model_shapes(&m, key.scale(), |p| {
                        is_static_obstacle(mask, p)
                    }))
                })
            }))
            .unwrap_or_else(|_| Err(format!("{}: collision builder panicked", key.path)));
            Done::Model {
                key,
                shapes,
                took: t.elapsed(),
            }
        }
        Job::Terrain {
            key,
            origin,
            heights,
        } => {
            let shape = std::panic::catch_unwind(|| terrain_shape(origin, &heights))
                .ok()
                .flatten();
            Done::Terrain {
                key,
                shape,
                took: t.elapsed(),
            }
        }
    }
}

impl Loader {
    pub(crate) fn new(source: ModelSource, threads: usize, mask: LayerMask) -> Loader {
        let (job_tx, job_rx) = channel::<Job>();
        let (done_tx, done_rx) = channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let cache: Cache = Arc::new(Mutex::new(HashMap::new()));
        let workers = (0..threads.max(1))
            .map(|_| {
                let rx = Arc::clone(&job_rx);
                let tx = done_tx.clone();
                let source = Arc::clone(&source);
                let cache = Arc::clone(&cache);
                std::thread::spawn(move || {
                    loop {
                        let job = match rx.lock() {
                            Ok(guard) => guard.recv(),
                            Err(_) => return,
                        };
                        let Ok(job) = job else { return };
                        if tx.send(run(job, &source, &cache, mask)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        Loader {
            jobs: Some(job_tx),
            done: done_rx,
            workers,
        }
    }

    pub(crate) fn send(&self, job: Job) {
        if let Some(tx) = &self.jobs {
            // Workers only stop when the loader drops.
            let _ = tx.send(job);
        }
    }

    /// Finished jobs; never blocks.
    pub(crate) fn poll(&self) -> impl Iterator<Item = Done> + '_ {
        self.done.try_iter()
    }

    /// Waits up to `timeout` for one finished job (tests and headless
    /// runs).
    pub(crate) fn wait(&self, timeout: Duration) -> Option<Done> {
        self.done.recv_timeout(timeout).ok()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.jobs = None;
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
