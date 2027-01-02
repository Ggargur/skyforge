//! Work done off the GUI thread (installs, conflict scans, file dialogs),
//! polled each frame so the window stays responsive.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How far a [`Task`] has got, written by its thread and read by the GUI.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    note: Mutex<String>,
}

impl Progress {
    /// Sets `done` of `total` steps.
    pub fn set(&self, done: usize, total: usize) {
        self.total.store(total, Ordering::Relaxed);
        self.done.store(done, Ordering::Relaxed);
    }

    /// Sets what it is doing now.
    pub fn note(&self, text: impl Into<String>) {
        *self.note.lock().unwrap_or_else(|e| e.into_inner()) = text.into();
    }

    /// The fraction done, when the total is known.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.load(Ordering::Relaxed);
        let done = self.done.load(Ordering::Relaxed).min(total);
        #[allow(clippy::cast_precision_loss)]
        (total > 0).then(|| done as f32 / total as f32)
    }

    /// `done`/`total` as text, when the total is known.
    pub fn counts(&self) -> Option<(usize, usize)> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.done.load(Ordering::Relaxed).min(total), total))
    }

    /// What it is doing now.
    pub fn text(&self) -> String {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What [`Task::poll`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// Still working.
    Pending,
    /// Finished with this result.
    Done(T),
    /// The thread ended without a result (it panicked).
    Lost,
}

/// A piece of work on its own thread.
#[derive(Debug)]
pub struct Task<T> {
    rx: Receiver<T>,
    progress: Arc<Progress>,
    started: Instant,
}

impl<T: Send + 'static> Task<T> {
    /// Runs `work` on a new thread. `wake` is called when it finishes (to
    /// repaint the window).
    pub fn spawn(
        wake: impl Fn() + Send + 'static,
        work: impl FnOnce(&Progress) -> T + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        let p = Arc::clone(&progress);
        std::thread::spawn(move || {
            let out = work(&p);
            let _ = tx.send(out);
            wake();
        });
        Task {
            rx,
            progress,
            started: Instant::now(),
        }
    }

    /// Takes the result if the work is done. After [`Poll::Done`] or
    /// [`Poll::Lost`] the task is spent and keeps returning
    /// [`Poll::Lost`].
    pub fn poll(&self) -> Poll<T> {
        match self.rx.try_recv() {
            Ok(t) => Poll::Done(t),
            Err(TryRecvError::Empty) => Poll::Pending,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }

    /// Its progress.
    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// How long it has been running.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn wait<T: Send + 'static>(t: &Task<T>) -> Poll<T> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match t.poll() {
                Poll::Pending if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                other => return other,
            }
        }
    }

    #[test]
    fn a_task_reports_progress_its_result_and_wakes_the_window() {
        let woke = Arc::new(AtomicBool::new(false));
        let w = Arc::clone(&woke);
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let t = Task::spawn(
            move || w.store(true, Ordering::SeqCst),
            move |p| {
                p.set(1, 4);
                p.note("halfway");
                go_rx.recv().expect("go");
                41 + 1
            },
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while t.progress().counts().is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(t.poll(), Poll::Pending);
        assert_eq!(t.progress().counts(), Some((1, 4)));
        assert_eq!(t.progress().fraction(), Some(0.25));
        assert_eq!(t.progress().text(), "halfway");
        go_tx.send(()).expect("send");
        assert_eq!(wait(&t), Poll::Done(42));
        while !woke.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(t.poll(), Poll::Lost);
    }

    #[test]
    fn a_task_that_panics_is_lost_not_fatal() {
        let t: Task<()> = Task::spawn(|| {}, |_| panic!("boom (expected by the test)"));
        assert_eq!(wait(&t), Poll::Lost);
        assert_eq!(t.progress().fraction(), None);
    }
}
