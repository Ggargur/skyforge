//! Asset cache with background loading on a worker pool.
//!
//! [`AssetCache::request`] never blocks: it returns the current state and,
//! the first time a path is seen, queues it for a worker. The render loop
//! calls [`AssetCache::poll`] once per frame to collect finished loads and
//! simply skips whatever is still pending, so streaming never stalls a
//! frame (no loading screens).

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sky_vfs::normalize_path;

/// Load state of one asset.
#[derive(Debug)]
pub enum AssetState<T> {
    /// Never requested.
    Unknown,
    /// Queued or loading.
    Pending,
    Ready(Arc<T>),
    /// Loading failed; not retried.
    Failed(Arc<str>),
}

impl<T> Clone for AssetState<T> {
    fn clone(&self) -> Self {
        match self {
            AssetState::Unknown => AssetState::Unknown,
            AssetState::Pending => AssetState::Pending,
            AssetState::Ready(a) => AssetState::Ready(Arc::clone(a)),
            AssetState::Failed(e) => AssetState::Failed(Arc::clone(e)),
        }
    }
}

impl<T> AssetState<T> {
    pub fn ready(&self) -> Option<&Arc<T>> {
        match self {
            AssetState::Ready(a) => Some(a),
            _ => None,
        }
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, AssetState::Pending)
    }
}

type Loaded<T> = (String, Result<T, String>);

/// Path-keyed cache whose loads run on `threads` worker threads.
pub struct AssetCache<T: Send + Sync + 'static> {
    states: HashMap<String, AssetState<T>>,
    jobs: Option<Sender<String>>,
    done: Receiver<Loaded<T>>,
    workers: Vec<JoinHandle<()>>,
    pending: usize,
}

impl<T: Send + Sync + 'static> AssetCache<T> {
    /// Starts `threads` workers (at least one) running `loader` on the
    /// normalised path.
    pub fn new<F>(threads: usize, loader: F) -> Self
    where
        F: Fn(&str) -> Result<T, String> + Send + Sync + 'static,
    {
        let (job_tx, job_rx) = channel::<String>();
        let (done_tx, done_rx) = channel::<Loaded<T>>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let loader = Arc::new(loader);
        let workers = (0..threads.max(1))
            .map(|_| {
                let rx = Arc::clone(&job_rx);
                let tx = done_tx.clone();
                let loader = Arc::clone(&loader);
                std::thread::spawn(move || {
                    loop {
                        let job = match rx.lock() {
                            Ok(guard) => guard.recv(),
                            Err(_) => return,
                        };
                        let Ok(path) = job else { return };
                        let result = loader(&path);
                        if tx.send((path, result)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        AssetCache {
            states: HashMap::new(),
            jobs: Some(job_tx),
            done: done_rx,
            workers,
            pending: 0,
        }
    }

    /// Current state; queues a load the first time `path` is seen.
    pub fn request(&mut self, path: &str) -> AssetState<T> {
        let key = normalize_path(path);
        if let Some(s) = self.states.get(&key) {
            return s.clone();
        }
        let state = match self.jobs.as_ref().map(|j| j.send(key.clone())) {
            Some(Ok(())) => {
                self.pending += 1;
                AssetState::Pending
            }
            _ => AssetState::Failed(Arc::from("asset workers stopped")),
        };
        self.states.insert(key, state.clone());
        state
    }

    /// Current state without queueing anything.
    pub fn get(&self, path: &str) -> AssetState<T> {
        self.states
            .get(&normalize_path(path))
            .cloned()
            .unwrap_or(AssetState::Unknown)
    }

    /// Collects finished loads without blocking; returns their keys.
    pub fn poll(&mut self) -> Vec<String> {
        let mut keys = Vec::new();
        while let Ok(done) = self.done.try_recv() {
            keys.push(self.finish(done));
        }
        keys
    }

    fn finish(&mut self, (key, result): Loaded<T>) -> String {
        self.pending = self.pending.saturating_sub(1);
        let state = match result {
            Ok(v) => AssetState::Ready(Arc::new(v)),
            Err(e) => AssetState::Failed(Arc::from(e)),
        };
        self.states.insert(key.clone(), state);
        key
    }

    /// Loads still in flight.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Blocks until nothing is pending or `timeout` passes (tools/tests
    /// only; the render loop uses [`poll`](Self::poll)). Returns the keys
    /// that finished and whether the cache became idle.
    pub fn wait_idle(&mut self, timeout: Duration) -> (Vec<String>, bool) {
        let deadline = Instant::now() + timeout;
        let mut keys = self.poll();
        while self.pending > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.done.recv_timeout(left) {
                Ok(done) => keys.push(self.finish(done)),
                Err(_) => break,
            }
        }
        (keys, self.pending == 0)
    }
}

impl<T: Send + Sync + 'static> Drop for AssetCache<T> {
    fn drop(&mut self) {
        // Closing the job channel ends every worker after its current job.
        self.jobs = None;
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::sync_channel;

    const T: Duration = Duration::from_secs(5);

    #[test]
    fn request_is_pending_then_ready() {
        let mut c = AssetCache::new(2, |p: &str| Ok(p.len()));
        assert!(c.request("meshes/a.nif").is_pending());
        let (keys, idle) = c.wait_idle(T);
        assert!(idle);
        assert_eq!(keys, ["meshes/a.nif"]);
        assert_eq!(**c.get("meshes/a.nif").ready().unwrap(), 12);
    }

    #[test]
    fn keys_are_normalised() {
        let mut c = AssetCache::new(1, |p: &str| Ok(p.to_owned()));
        c.request("Data\\Meshes\\Clutter\\Barrel01.NIF");
        c.wait_idle(T);
        let v = c.get("meshes/clutter/barrel01.nif");
        assert_eq!(v.ready().unwrap().as_str(), "meshes/clutter/barrel01.nif");
    }

    #[test]
    fn duplicate_requests_load_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let c2 = Arc::clone(&count);
        let mut c = AssetCache::new(4, move |_: &str| {
            c2.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        for _ in 0..10 {
            c.request("a");
            c.request("A");
        }
        c.wait_idle(T);
        c.request("a");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn failures_are_cached() {
        let mut c: AssetCache<()> = AssetCache::new(1, |_: &str| Err("boom".into()));
        c.request("x");
        c.wait_idle(T);
        assert!(matches!(c.request("x"), AssetState::Failed(e) if &*e == "boom"));
    }

    #[test]
    fn request_and_poll_never_block_on_a_slow_load() {
        // The loader blocks until the test releases it.
        let (release_tx, release_rx) = sync_channel::<()>(0);
        let release_rx = Mutex::new(release_rx);
        let mut c = AssetCache::new(1, move |_: &str| {
            release_rx.lock().map_err(|e| e.to_string())?.recv().ok();
            Ok(1u8)
        });
        let t = Instant::now();
        assert!(c.request("slow").is_pending());
        assert!(c.poll().is_empty());
        assert!(c.request("slow").is_pending());
        assert!(t.elapsed() < Duration::from_secs(1));
        assert_eq!(c.pending(), 1);
        release_tx.send(()).unwrap();
        assert!(c.wait_idle(T).1);
        assert!(c.get("slow").ready().is_some());
    }

    #[test]
    fn unknown_until_requested() {
        let c = AssetCache::new(1, |_: &str| Ok(()));
        assert!(matches!(c.get("nope"), AssetState::Unknown));
    }

    #[test]
    fn many_loads_spread_over_workers() {
        let mut c = AssetCache::new(4, |p: &str| Ok(p.to_owned()));
        for i in 0..100 {
            c.request(&format!("f{i}"));
        }
        let (keys, idle) = c.wait_idle(T);
        assert!(idle);
        assert_eq!(keys.len(), 100);
    }
}
