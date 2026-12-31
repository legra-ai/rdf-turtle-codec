//! The system allocator, counting what a test or benchmark allocates.
//!
//! It is here and not in `benches`, because the package has only the tests.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Tracks live and peak heap bytes, and all allocations with their bytes.
pub struct Counting {
    live: AtomicUsize,
    peak: AtomicUsize,
    count: AtomicUsize,
    total: AtomicUsize,
}

impl Counting {
    pub const fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
        }
    }

    /// Runs `work` and returns the peak heap growth, the allocations, and
    /// the bytes of all of them.
    pub fn observe(&self, work: impl FnOnce()) -> (usize, usize, usize) {
        let live = self.live.load(Ordering::SeqCst);
        self.peak.store(live, Ordering::SeqCst);
        let count = self.count.load(Ordering::SeqCst);
        let total = self.total.load(Ordering::SeqCst);
        work();
        (
            self.peak.load(Ordering::SeqCst).saturating_sub(live),
            self.count.load(Ordering::SeqCst) - count,
            self.total.load(Ordering::SeqCst) - total,
        )
    }

    fn grow(&self, bytes: usize) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.total.fetch_add(bytes, Ordering::Relaxed);
        let live = self.live.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak.fetch_max(live, Ordering::Relaxed);
    }
}

// SAFETY: every call delegates to `System` with the caller's layout.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.grow(layout.size());
        // SAFETY: forwarded unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.live.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) };
    }
}
