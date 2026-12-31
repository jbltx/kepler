//! A counting allocator for the soak tests: the live heap, the allocations and the allocated
//! bytes, of the thread that asks. The client's soak gate uses it, and arena's soak includes this
//! file by its path. Counting per thread keeps the numbers of a soak apart from the other tests
//! that run beside it.
//!
//! A test that uses it sets it as its program's allocator:
//!
//! ```ignore
//! #[global_allocator]
//! static COUNTING: counting::Counting = counting::Counting;
//! ```

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

/// What the calling thread has allocated so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heap {
    /// The bytes it holds. A thread can free what another allocated, so this may go below 0.
    pub live: i64,
    pub allocations: u64,
    pub allocated: u64,
}

// Constant thread locals without a destructor: reading one never allocates.
thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

/// The counters of the calling thread.
pub fn heap() -> Heap {
    Heap {
        live: LIVE.with(Cell::get),
        allocations: ALLOCATIONS.with(Cell::get),
        allocated: ALLOCATED.with(Cell::get),
    }
}

fn count(size: usize) {
    // `try_with`: a thread that ends still frees after its locals are gone.
    let _ = LIVE.try_with(|c| c.set(c.get().wrapping_add(size as i64)));
    let _ = ALLOCATIONS.try_with(|c| c.set(c.get().wrapping_add(1)));
    let _ = ALLOCATED.try_with(|c| c.set(c.get().wrapping_add(size as u64)));
}

fn free(size: usize) {
    let _ = LIVE.try_with(|c| c.set(c.get().wrapping_sub(size as i64)));
}

pub struct Counting;

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller keeps the rules of `alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        free(layout.size());
        count(size);
        // SAFETY: the caller keeps the rules of `realloc`.
        unsafe { System.realloc(at, layout, size) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        free(layout.size());
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(at, layout) }
    }
}
