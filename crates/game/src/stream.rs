//! Exterior cell streaming around the camera, with no blocking loads.
//!
//! [`plan`] is the pure scheduling rule; [`CellStreamer`] runs it every
//! frame and feeds a worker pool.
//!
//! * The (2k+1)² grid around the camera's cell is kept loaded; k = 2 is the
//!   original's default `uGridsToLoad=5`.
//! * When the camera moves, the ring just outside that grid is loaded ahead
//!   of time in the direction of travel, so cells are resident before the
//!   camera's grid reaches them.
//! * Cells are unloaded only once they are more than k + 1 cells away
//!   (Chebyshev distance), so moving back and forth across a cell border
//!   does not reload anything.
//! * Loads closest to the camera go first; at most a few are in flight, the
//!   rest are re-planned every frame as the camera moves.
//! * Once the cells next to the camera's are in, one finished cell is handed
//!   over a call (ours), so that a row of cells crossed into does not come
//!   in one frame; until then all that have finished are.
//! * [`CellStreamer::update`] only polls a channel and queues jobs: it never
//!   waits on a load.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use glam::Vec2;

/// Units per exterior cell side.
pub const CELL_SIZE: f32 = 4096.0;

/// A cell's grid coordinates.
pub type Grid = (i32, i32);

/// Streaming parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamConfig {
    /// k: cells kept loaded on each side of the camera's cell.
    pub radius: i32,
    /// Load the next ring ahead in the direction of travel.
    pub predictive: bool,
    /// Cells farther than this (Chebyshev) are unloaded; must exceed
    /// `radius` (plus one with `predictive`) for hysteresis.
    pub unload_distance: i32,
    /// Below this speed (units/s) nothing is prefetched.
    pub min_speed: f32,
    /// Loads queued on the workers at once.
    pub max_in_flight: usize,
    /// Place landscape grass in the cells loaded (none by default: headless
    /// runs and tests do not need it).
    pub grass: Option<sky_world::grass::GrassSettings>,
}

impl StreamConfig {
    /// The original's `uGridsToLoad` (an odd number, 5 by default).
    pub fn from_grids_to_load(grids: u32) -> StreamConfig {
        let radius = (grids.max(1) as i32 - 1) / 2;
        StreamConfig {
            radius,
            unload_distance: radius + 2,
            ..StreamConfig::default()
        }
    }
}

impl Default for StreamConfig {
    fn default() -> Self {
        StreamConfig {
            radius: 2,
            predictive: true,
            unload_distance: 4,
            min_speed: 50.0,
            max_in_flight: 8,
            grass: None,
        }
    }
}

/// What to do this frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GridPlan {
    /// Cells to start loading, most urgent first.
    pub load: Vec<Grid>,
    /// Loaded cells to drop.
    pub unload: Vec<Grid>,
}

/// Grid cell containing world position `p`.
pub fn grid_of(p: Vec2) -> Grid {
    (
        (p.x / CELL_SIZE).floor() as i32,
        (p.y / CELL_SIZE).floor() as i32,
    )
}

fn chebyshev(a: Grid, b: Grid) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

fn centre(g: Grid) -> Vec2 {
    Vec2::new(g.0 as f32 + 0.5, g.1 as f32 + 0.5) * CELL_SIZE
}

/// The cells that should be loaded for a camera at `pos` moving with
/// `velocity` (units/s), most urgent first: the (2k+1)² grid by distance
/// from the camera, then the prefetch ring ahead.
pub fn wanted(cfg: &StreamConfig, pos: Vec2, velocity: Vec2) -> Vec<Grid> {
    let c = grid_of(pos);
    let k = cfg.radius;
    let mut grid: Vec<Grid> = (-k..=k)
        .flat_map(|dy| (-k..=k).map(move |dx| (c.0 + dx, c.1 + dy)))
        .collect();
    let dist = |g: &Grid| centre(*g).distance_squared(pos);
    grid.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    if cfg.predictive && velocity.length() >= cfg.min_speed {
        let dir = velocity.normalize();
        let r = k + 1;
        let mut ring: Vec<(f32, Grid)> = (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
            .filter(|&(dx, dy)| dx.abs().max(dy.abs()) == r)
            .filter_map(|(dx, dy)| {
                let off = Vec2::new(dx as f32, dy as f32);
                // Within ~30° of the direction of travel.
                let ahead = off.normalize().dot(dir);
                (ahead > 0.85).then_some((-ahead, (c.0 + dx, c.1 + dy)))
            })
            .collect();
        ring.sort_by(|a, b| a.0.total_cmp(&b.0));
        grid.extend(ring.into_iter().map(|(_, g)| g));
    }
    grid
}

/// Plans loads and unloads given what is `loaded` and `in_flight`.
pub fn plan(
    cfg: &StreamConfig,
    pos: Vec2,
    velocity: Vec2,
    loaded: &HashSet<Grid>,
    in_flight: &HashSet<Grid>,
) -> GridPlan {
    let c = grid_of(pos);
    let load = wanted(cfg, pos, velocity)
        .into_iter()
        .filter(|g| !loaded.contains(g) && !in_flight.contains(g))
        .collect();
    let mut unload: Vec<Grid> = loaded
        .iter()
        .copied()
        .filter(|&g| chebyshev(g, c) > cfg.unload_distance)
        .collect();
    unload.sort_unstable();
    GridPlan { load, unload }
}

/// Finished loads and unloads of one [`CellStreamer::update`].
#[derive(Debug)]
pub struct StreamEvents<T> {
    pub loaded: Vec<(Grid, T)>,
    pub unloaded: Vec<Grid>,
}

/// Keeps the cells around the camera loaded with `T` built by a loader on
/// worker threads.
pub struct CellStreamer<T: Send + 'static> {
    cfg: StreamConfig,
    jobs: Option<Sender<Grid>>,
    done: Receiver<(Grid, T)>,
    workers: Vec<JoinHandle<()>>,
    /// The streamer is going: what is still queued is not loaded.
    stop: Arc<AtomicBool>,
    loaded: HashSet<Grid>,
    in_flight: HashSet<Grid>,
    last_pos: Option<Vec2>,
    velocity: Vec2,
}

impl<T: Send + 'static> CellStreamer<T> {
    /// Starts `threads` workers running `loader(x, y)`.
    pub fn new<F>(cfg: StreamConfig, threads: usize, loader: F) -> Self
    where
        F: Fn(i32, i32) -> T + Send + Sync + 'static,
    {
        let (job_tx, job_rx) = channel::<Grid>();
        let (done_tx, done_rx) = channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let loader = Arc::new(loader);
        let stop = Arc::new(AtomicBool::new(false));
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
                        let Ok(g) = job else { return };
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        if tx.send((g, loader(g.0, g.1))).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        CellStreamer {
            cfg,
            jobs: Some(job_tx),
            done: done_rx,
            workers,
            stop,
            loaded: HashSet::new(),
            in_flight: HashSet::new(),
            last_pos: None,
            velocity: Vec2::ZERO,
        }
    }

    pub fn config(&self) -> &StreamConfig {
        &self.cfg
    }

    /// Collects finished loads, unloads far cells and queues new loads for
    /// a camera at `pos`, `dt` seconds after the previous call. Never
    /// blocks.
    pub fn update(&mut self, pos: Vec2, dt: f32) -> StreamEvents<T> {
        if let Some(last) = self.last_pos
            && dt > 0.0
        {
            // Smoothed so a single jittery frame does not flip the prefetch.
            let v = (pos - last) / dt;
            self.velocity = self.velocity.lerp(v, (dt * 5.0).min(1.0));
        }
        self.last_pos = Some(pos);

        let mut loaded = Vec::new();
        // What the player can soon stand on is never held back.
        let near_in = self.resident_within(pos, 1);
        while let Ok((g, t)) = self.done.try_recv() {
            self.in_flight.remove(&g);
            self.loaded.insert(g);
            loaded.push((g, t));
            if near_in {
                break;
            }
        }
        let p = plan(&self.cfg, pos, self.velocity, &self.loaded, &self.in_flight);
        for g in &p.unload {
            self.loaded.remove(g);
        }
        for g in p.load {
            if self.in_flight.len() >= self.cfg.max_in_flight {
                break;
            }
            if let Some(tx) = &self.jobs
                && tx.send(g).is_ok()
            {
                self.in_flight.insert(g);
            }
        }
        StreamEvents {
            loaded,
            unloaded: p.unload,
        }
    }

    /// Whether every cell of the (2k+1)² grid around `pos` is loaded.
    pub fn grid_resident(&self, pos: Vec2) -> bool {
        self.resident_within(pos, self.cfg.radius)
    }

    /// Whether every cell within `k` of the one holding `pos` is loaded.
    fn resident_within(&self, pos: Vec2, k: i32) -> bool {
        let c = grid_of(pos);
        (-k..=k).all(|dy| (-k..=k).all(|dx| self.loaded.contains(&(c.0 + dx, c.1 + dy))))
    }

    pub fn loaded(&self) -> &HashSet<Grid> {
        &self.loaded
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }
}

impl<T: Send + 'static> Drop for CellStreamer<T> {
    /// Waits for the loads under way only.
    fn drop(&mut self) {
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
    use std::time::{Duration, Instant};

    fn at(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    fn set(v: &[Grid]) -> HashSet<Grid> {
        v.iter().copied().collect()
    }

    #[test]
    fn grids_to_load_five_is_radius_two() {
        let c = StreamConfig::from_grids_to_load(5);
        assert_eq!((c.radius, c.unload_distance), (2, 4));
        assert_eq!(StreamConfig::default(), c);
        assert_eq!(StreamConfig::from_grids_to_load(7).radius, 3);
    }

    #[test]
    fn standing_still_loads_the_5x5_grid_nearest_first() {
        let cfg = StreamConfig::default();
        // Camera in the north-east part of cell (4, -3).
        let pos = at(4.0 * 4096.0 + 3000.0, -3.0 * 4096.0 + 3000.0);
        let p = plan(&cfg, pos, Vec2::ZERO, &set(&[]), &set(&[]));
        assert_eq!(p.load.len(), 25);
        assert_eq!(p.load[0], (4, -3));
        assert!(
            p.load[1..4]
                .iter()
                .all(|g| [(5, -3), (4, -2), (5, -2)].contains(g))
        );
        assert!(p.load.iter().all(|&g| chebyshev(g, (4, -3)) <= 2));
        assert!(p.unload.is_empty());
    }

    #[test]
    fn loaded_and_in_flight_cells_are_not_requested_again() {
        let cfg = StreamConfig::default();
        let p = plan(
            &cfg,
            at(100.0, 100.0),
            Vec2::ZERO,
            &set(&[(0, 0), (1, 1)]),
            &set(&[(-1, 0)]),
        );
        assert_eq!(p.load.len(), 22);
        assert!(!p.load.contains(&(0, 0)) && !p.load.contains(&(-1, 0)));
    }

    #[test]
    fn moving_prefetches_the_ring_ahead_only() {
        let cfg = StreamConfig::default();
        let pos = at(2048.0, 2048.0);
        let east = plan(&cfg, pos, at(800.0, 0.0), &set(&[]), &set(&[]));
        assert_eq!(east.load.len(), 25 + 3);
        let extra = &east.load[25..];
        // Straight ahead first, then the two diagonals-ish neighbours.
        assert_eq!(extra[0], (3, 0));
        assert!(extra.iter().all(|g| g.0 == 3 && g.1.abs() <= 1));
        // Too slow: no prefetch.
        let slow = plan(&cfg, pos, at(10.0, 0.0), &set(&[]), &set(&[]));
        assert_eq!(slow.load.len(), 25);
        // Off when disabled.
        let off = StreamConfig {
            predictive: false,
            ..cfg
        };
        assert_eq!(
            plan(&off, pos, at(800.0, 0.0), &set(&[]), &set(&[]))
                .load
                .len(),
            25
        );
    }

    /// Simulates a camera path, applying each plan as if loads finished at
    /// once; checks residency, prefetch and hysteresis.
    #[test]
    fn camera_path_keeps_the_grid_loaded_and_unloads_with_hysteresis() {
        let cfg = StreamConfig::default();
        let mut loaded = HashSet::new();
        let mut unloads = 0;
        let v = at(1000.0, 0.0);
        // Fly east from cell 0 to cell 10 in 100-unit steps.
        let mut x = 2048.0;
        while x < 10.0 * 4096.0 {
            let pos = at(x, 2048.0);
            let p = plan(&cfg, pos, v, &loaded, &HashSet::new());
            for g in &p.unload {
                assert!(loaded.remove(g));
                assert!(chebyshev(*g, grid_of(pos)) > 2 + 1, "unloaded too early");
                unloads += 1;
            }
            loaded.extend(p.load.iter().copied());
            let c = grid_of(pos);
            // Everything within k, and the next column ahead, is loaded.
            for dy in -2..=2 {
                for dx in -2..=2 {
                    assert!(loaded.contains(&(c.0 + dx, c.1 + dy)));
                }
            }
            assert!(loaded.contains(&(c.0 + 3, c.1)), "no prefetch ahead");
            assert!(loaded.len() <= 7 * 7);
            x += 100.0;
        }
        assert!(unloads > 0);

        // Jitter back and forth across a cell border: nothing reloads.
        let border = 10.0 * 4096.0;
        let p = plan(
            &cfg,
            at(border + 10.0, 2048.0),
            Vec2::ZERO,
            &loaded,
            &HashSet::new(),
        );
        for g in &p.unload {
            loaded.remove(g);
        }
        loaded.extend(p.load);
        let before = loaded.clone();
        for i in 0..50 {
            let dx = if i % 2 == 0 { -10.0 } else { 10.0 };
            let p = plan(
                &cfg,
                at(border + dx, 2048.0),
                Vec2::ZERO,
                &loaded,
                &HashSet::new(),
            );
            assert!(p.unload.is_empty(), "thrashing at a border");
            loaded.extend(p.load);
        }
        assert!(before.is_subset(&loaded));
    }

    #[test]
    fn streamer_never_blocks_and_delivers_every_cell() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let waited_out = Arc::new(AtomicBool::new(false));
        let gave_up = Arc::clone(&waited_out);
        let mut s = CellStreamer::new(StreamConfig::default(), 2, move |x, y| {
            if (x, y) == (0, 0) {
                // The centre cell is slow until the test releases it; an
                // update that waited for it would end only when this gives up.
                let _ = release_rx.lock().map(|r| {
                    if r.recv_timeout(Duration::from_secs(60)).is_err() {
                        gave_up.store(true, Ordering::SeqCst);
                    }
                });
            }
            x * 100 + y
        });
        let pos = at(2048.0, 2048.0);
        let ev = s.update(pos, 0.016);
        assert!(!waited_out.load(Ordering::SeqCst), "update blocked");
        assert!(ev.loaded.is_empty());
        assert_eq!(s.in_flight(), 8);
        let mut got = HashSet::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut released = false;
        // The fastest update, which any load leaves fast and a wait in
        // every update does not.
        let mut fastest = Duration::MAX;
        while !s.grid_resident(pos) && Instant::now() < deadline {
            let t = Instant::now();
            for (g, v) in s.update(pos, 0.016).loaded {
                assert_eq!(v, g.0 * 100 + g.1);
                assert!(got.insert(g), "delivered twice");
            }
            fastest = fastest.min(t.elapsed());
            if !released && got.len() >= 20 {
                let _ = release_tx.send(());
                released = true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(fastest < Duration::from_millis(100), "{fastest:?}");
        assert!(!waited_out.load(Ordering::SeqCst), "update blocked");
        assert!(s.grid_resident(pos));
        assert_eq!(got.len(), 25);
        // Fly far away: everything unloads.
        let far = at(100.0 * 4096.0, 2048.0);
        let ev = s.update(far, 0.016);
        assert_eq!(ev.unloaded.len(), 25);
    }

    /// Finished cells away from the camera come in one a call; those next
    /// to it all at once.
    #[test]
    fn far_cells_are_handed_over_one_a_call() {
        let (done, finished) = channel::<()>();
        let done = Mutex::new(done);
        let cfg = StreamConfig {
            max_in_flight: 64,
            ..StreamConfig::default()
        };
        let mut s = CellStreamer::new(cfg, 1, move |_, _| {
            let _ = done.lock().map(|d| d.send(()));
        });
        let pos = at(2048.0, 2048.0);
        // Waits until `n` loads have finished, a moment more for the last
        // to reach the channel.
        let wait = |n: usize| {
            for _ in 0..n {
                finished.recv().expect("a load");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        s.update(pos, 0.016);
        wait(25);
        assert_eq!(s.update(pos, 0.016).loaded.len(), 25, "nothing near yet");
        // Two cells east: its neighbours are in, the new column is not.
        let east = at(2048.0 + CELL_SIZE, 2048.0);
        s.update(east, 0.0);
        wait(5);
        for left in (0..5).rev() {
            assert_eq!(s.update(east, 0.0).loaded.len(), 1);
            assert_eq!(s.in_flight(), left);
        }
        // Far off: the cells round the camera are not in, so all are.
        let far = at(100.0 * CELL_SIZE, 2048.0);
        s.update(far, 0.0);
        wait(25);
        assert_eq!(s.update(far, 0.0).loaded.len(), 25);
    }

    /// Dropping the streamer does not load the cells still queued.
    #[test]
    fn a_dropped_streamer_leaves_its_queue() {
        use std::sync::atomic::AtomicUsize;
        let loads = Arc::new(AtomicUsize::new(0));
        let (started, gate) = channel::<()>();
        let count = Arc::clone(&loads);
        let mut s = CellStreamer::new(StreamConfig::default(), 1, move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
            let _ = started.send(());
            std::thread::sleep(Duration::from_millis(50));
        });
        s.update(at(0.0, 0.0), 0.1);
        gate.recv().expect("a load under way");
        assert!(s.in_flight() > 2);
        drop(s);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }
}
