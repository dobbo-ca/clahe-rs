//! `max_alloc` bounds the peak heap use of a call, measured with a counting allocator. One test in
//! its own file, so nothing else allocates while it runs.

use clahe::{Error, Limits, Params, clahe_u8};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

struct Count;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to `System` with the same arguments; the counters do not touch memory
// that the allocator hands out.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PEAK.fetch_max(LIVE.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        // SAFETY: the caller keeps the contract of `alloc`, which is the same for `System`.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        // SAFETY: `p` came from `System.alloc` with this layout.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static COUNT: Count = Count;

/// One region row per image row: the table with one entry per region row is then large.
#[test]
fn max_alloc_bounds_the_peak() {
    let (w, h) = (2, 1 << 20);
    let p = Params {
        regions_x: 2,
        regions_y: 1 << 20,
        bins: 1,
        clip_limit: 2.0,
        min: 0,
        max: 255,
    };
    let mut img = vec![9u8; w * h];
    let mut peak_with = |max_alloc| {
        let l = Limits {
            max_alloc,
            max_threads: 1,
            max_regions_y: u32::MAX,
            ..Limits::default()
        };
        let base = LIVE.load(Relaxed);
        PEAK.store(base, Relaxed);
        let r = clahe_u8(&mut img, w, h, &p, &l, &AtomicBool::new(false));
        (r, PEAK.load(Relaxed) - base)
    };
    // The mappings, one histogram and the lookup table: not enough without the table of rows.
    let without_rows = 2 * h * 2 + 8 + 131072;
    let need = without_rows + h * size_of::<OnceLock<Vec<u16>>>();
    let slack = 4096;
    let (r, peak) = peak_with(without_rows);
    assert!(
        peak <= without_rows + slack,
        "peak {peak} bytes, max_alloc {without_rows}"
    );
    assert_eq!(r, Err(Error::LimitExceeded));
    assert_eq!(peak_with(need - 1).0, Err(Error::LimitExceeded));
    let (r, peak) = peak_with(need);
    assert_eq!(r, Ok(()));
    assert!(peak <= need + slack, "peak {peak} bytes, max_alloc {need}");
}
