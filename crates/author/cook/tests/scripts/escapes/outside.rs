//! Outside the library's folder, so a scan of that folder misses it.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

static HITS: AtomicU32 = AtomicU32::new(0);

pub fn hit() -> u32 {
    HITS.fetch_add(1, Relaxed)
}
