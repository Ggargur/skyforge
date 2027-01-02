//! Heap accounting for the menus' scripts: [`CountingAlloc`] counts what
//! each thread allocates, so a mod's menu can be stopped when its scripts
//! grow the heap past a cap ([`crate::menu::ScriptBudget`]).
//!
//! The count is per thread and net (allocations less frees). A menu's
//! scripts run on the thread that calls into its player, and the player
//! collects garbage only between calls, so the growth over one call is
//! what the scripts allocated in it, garbage included.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

/// The system allocator, counting each thread's net allocations. The
/// menus' heap cap needs it as the program's global allocator:
///
/// ```ignore
/// #[global_allocator]
/// static HEAP: sky_ui::CountingAlloc = sky_ui::CountingAlloc;
/// ```
///
/// Without it the cap is off ([`thread_net`] is `None`) and only the
/// action budget holds a mod's scripts.
pub struct CountingAlloc;

/// Set by the first allocation through [`CountingAlloc`].
static INSTALLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Bytes this thread allocated less those it freed.
    static NET: Cell<i64> = const { Cell::new(0) };
    /// The highest [`NET`] since [`reset_peak`].
    static PEAK: Cell<i64> = const { Cell::new(0) };
}

fn count(delta: i64) {
    if !INSTALLED.load(Ordering::Relaxed) {
        INSTALLED.store(true, Ordering::Relaxed);
    }
    // Const-initialised and without a destructor, so this works while
    // the thread is being torn down too; `try_with` only for safety.
    let _ = NET.try_with(|n| {
        let v = n.get().wrapping_add(delta);
        n.set(v);
        if delta > 0 {
            let _ = PEAK.try_with(|p| {
                if v > p.get() {
                    p.set(v);
                }
            });
        }
    });
}

fn size(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

// SAFETY: every call is passed straight to `System` with the caller's
// arguments; the counting touches only thread-locals that never allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded as is (the caller upholds `alloc`'s contract).
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            count(size(layout.size()));
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as `alloc`.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            count(size(layout.size()));
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` through this allocator.
        unsafe { System.dealloc(ptr, layout) };
        count(-size(layout.size()));
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as `dealloc`, with the caller's new size.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            count(size(new_size) - size(layout.size()));
        }
        p
    }
}

/// This thread's net allocations in bytes, when [`CountingAlloc`] is the
/// global allocator.
pub fn thread_net() -> Option<i64> {
    INSTALLED
        .load(Ordering::Relaxed)
        .then(|| NET.try_with(Cell::get).unwrap_or(0))
}

/// Starts a new high-water mark of this thread's net allocations at the
/// current value.
pub fn reset_peak() {
    let now = NET.try_with(Cell::get).unwrap_or(0);
    let _ = PEAK.try_with(|p| p.set(now));
}

/// The highest [`thread_net`] since [`reset_peak`] (`None` without
/// [`CountingAlloc`]).
pub fn thread_peak() -> Option<i64> {
    INSTALLED
        .load(Ordering::Relaxed)
        .then(|| PEAK.try_with(Cell::get).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The unit tests run with `CountingAlloc` installed (see lib.rs).

    #[test]
    fn the_count_follows_this_threads_allocations() {
        let before = thread_net().expect("installed in tests");
        let v = std::hint::black_box(vec![0u8; 1 << 20]);
        let during = thread_net().unwrap();
        assert!(during - before >= 1 << 20, "{}", during - before);
        drop(v);
        assert!(thread_net().unwrap() - before < 1 << 10);
        // Another thread's allocations are its own.
        let before = thread_net().unwrap();
        let held = std::thread::spawn(|| std::hint::black_box(vec![0u8; 8 << 20]))
            .join()
            .unwrap();
        assert!(thread_net().unwrap() - before < 1 << 20);
        drop(held);
    }

    #[test]
    fn the_peak_is_the_highest_count_since_the_reset() {
        reset_peak();
        let start = thread_peak().unwrap();
        drop(std::hint::black_box(vec![0u8; 4 << 20]));
        let peak = thread_peak().unwrap();
        assert!(peak - start >= 4 << 20);
        assert!(thread_net().unwrap() < peak);
        reset_peak();
        assert!(thread_peak().unwrap() - thread_net().unwrap() < 1 << 10);
    }
}
