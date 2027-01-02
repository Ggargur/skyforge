//! Asset cache with background loading on a worker pool.
//!
//! [`AssetCache::request`] never blocks: it returns the current state and,
//! the first time a path is seen, queues it for a worker. The render loop
//! calls [`AssetCache::poll`] once per frame to collect finished loads and
//! simply skips whatever is still pending, so streaming never stalls a
//! frame (no loading screens).
//!
//! A loader that panics marks its asset [`AssetState::Failed`]; the worker
//! keeps running. Once the caller has moved an asset to the GPU it calls
//! [`AssetCache::take`], which drops the cache's CPU copy and leaves an
//! [`AssetState::Consumed`] marker; [`AssetCache::forget`] clears the entry
//! so a later request loads it again (after GPU eviction or device loss,
//! the source is simply re-read from the VFS).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Loaded and handed off with [`AssetCache::take`]; the payload is gone.
    Consumed,
    /// Loading failed (or the loader panicked); not retried.
    Failed(Arc<str>),
}

impl<T> Clone for AssetState<T> {
    fn clone(&self) -> Self {
        match self {
            AssetState::Unknown => AssetState::Unknown,
            AssetState::Pending => AssetState::Pending,
            AssetState::Ready(a) => AssetState::Ready(Arc::clone(a)),
            AssetState::Consumed => AssetState::Consumed,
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
    /// Set on drop, so that quitting waits only for the loads under way.
    stop: Arc<AtomicBool>,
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
        let stop = Arc::new(AtomicBool::new(false));
        let loader = Arc::new(loader);
        let workers = (0..threads.max(1))
            .map(|_| {
                let rx = Arc::clone(&job_rx);
                let tx = done_tx.clone();
                let loader = Arc::clone(&loader);
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    loop {
                        let job = match rx.lock() {
                            Ok(guard) => guard.recv(),
                            Err(_) => return,
                        };
                        let Ok(path) = job else { return };
                        // Dropped: what is still queued is not worth loading.
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = catch_unwind(AssertUnwindSafe(|| loader(&path)))
                            .unwrap_or_else(|p| {
                                Err(format!("loader panicked: {}", panic_message(&*p)))
                            });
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
            stop,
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

    /// Hands a ready asset to the caller and drops the cached copy.
    pub fn take(&mut self, path: &str) -> Option<Arc<T>> {
        let key = normalize_path(path);
        let slot = self.states.get_mut(&key)?;
        if !matches!(slot, AssetState::Ready(_)) {
            return None;
        }
        match std::mem::replace(slot, AssetState::Consumed) {
            AssetState::Ready(a) => Some(a),
            _ => None,
        }
    }

    /// Clears a finished entry (ready, consumed or failed) so the next
    /// request reloads it. Loads in flight are left alone.
    pub fn forget(&mut self, path: &str) {
        let key = normalize_path(path);
        if !matches!(self.states.get(&key), Some(AssetState::Pending)) {
            self.states.remove(&key);
        }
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

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

impl<T: Send + Sync + 'static> Drop for AssetCache<T> {
    fn drop(&mut self) {
        // Each worker ends after its current job, the queue left unread.
        self.stop.store(true, Ordering::Relaxed);
        self.jobs = None;
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::sync_channel;

    const T: Duration = Duration::from_secs(5);

    #[test]
    fn dropping_does_not_load_what_is_still_queued() {
        let ran = Arc::new(AtomicUsize::new(0));
        let (release, held) = sync_channel::<()>(0);
        let held = Mutex::new(held);
        let count = Arc::clone(&ran);
        let mut c = AssetCache::new(1, move |_: &str| {
            count.fetch_add(1, Ordering::SeqCst);
            let _ = held.lock().unwrap().recv_timeout(T);
            Ok(())
        });
        for i in 0..50 {
            c.request(&format!("meshes/{i}.nif"));
        }
        while ran.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        // The first load is let go only once the drop has closed up.
        let stop = Arc::clone(&c.stop);
        let t = std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            drop(release);
        });
        drop(c);
        t.join().unwrap();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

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
        let waited_out = Arc::new(AtomicBool::new(false));
        let gave_up = Arc::clone(&waited_out);
        let mut c = AssetCache::new(1, move |_: &str| {
            let rx = release_rx.lock().map_err(|e| e.to_string())?;
            // A call that waited for this load would end only here.
            if rx.recv_timeout(Duration::from_secs(60)).is_err() {
                gave_up.store(true, Ordering::SeqCst);
            }
            Ok(1u8)
        });
        assert!(c.request("slow").is_pending());
        assert!(c.poll().is_empty());
        assert!(c.request("slow").is_pending());
        assert!(!waited_out.load(Ordering::SeqCst), "a call waited for it");
        assert_eq!(c.pending(), 1);
        release_tx.send(()).unwrap();
        assert!(c.wait_idle(T).1);
        assert!(c.get("slow").ready().is_some());
    }

    #[test]
    fn a_panicking_loader_fails_the_asset_and_the_worker_survives() {
        let mut c = AssetCache::new(1, |p: &str| {
            if p == "bad" {
                panic!("corrupt asset");
            }
            Ok(p.len())
        });
        c.request("bad");
        c.request("good");
        assert!(c.wait_idle(T).1, "a panic must not leave the asset pending");
        match c.get("bad") {
            AssetState::Failed(e) => assert!(e.contains("corrupt asset"), "{e}"),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(**c.get("good").ready().unwrap(), 4);
        c.request("later");
        assert!(c.wait_idle(T).1);
        assert!(c.get("later").ready().is_some(), "worker died");
    }

    #[test]
    fn take_drops_the_cached_payload() {
        let mut c = AssetCache::new(1, |_: &str| Ok(vec![0u8; 1024]));
        c.request("x");
        c.wait_idle(T);
        let payload = c.take("x").unwrap();
        assert!(matches!(c.get("x"), AssetState::Consumed));
        assert_eq!(Arc::strong_count(&payload), 1, "cache still holds a copy");
        assert!(c.take("x").is_none());
        // Consumed assets are not reloaded by a plain request.
        assert!(matches!(c.request("x"), AssetState::Consumed));
        assert_eq!(c.pending(), 0);
    }

    #[test]
    fn forget_allows_a_reload() {
        let count = Arc::new(AtomicUsize::new(0));
        let c2 = Arc::clone(&count);
        let mut c = AssetCache::new(1, move |_: &str| {
            c2.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        c.request("x");
        c.wait_idle(T);
        c.take("x");
        c.forget("x");
        assert!(matches!(c.get("x"), AssetState::Unknown));
        assert!(c.request("x").is_pending());
        c.wait_idle(T);
        assert_eq!(count.load(Ordering::SeqCst), 2);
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
