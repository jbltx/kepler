//! Outside the library's folder, and only in a native build, so neither the scan of that folder
//! nor the wasm build sees it.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

static HITS: AtomicU32 = AtomicU32::new(0);

pub fn hit() -> u32 {
    HITS.fetch_add(1, Relaxed)
}
