//! Runs native code at other addresses, so that a script that reads one gives another result.
//!
//! A shift by a constant would keep the order of two pointers, so a `BTreeMap` keyed by them would
//! not notice. Here the heap grows up in one run and down in the other, which turns that order
//! around. The second run also has its stack lower.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

/// Room for all native runs of all tests. Memory is never given back, so that a result can outlive
/// its run. Only the pages that a run writes take memory. When it's full, `System` takes over.
const ROOM: usize = 1 << 30;

/// Between the two runs, in bytes. Not a multiple of a page.
const STACK_SHIFT: usize = 40_000;

#[derive(Clone, Copy)]
enum Heap {
    System,
    Up,
    Down,
}

thread_local! {
    static HEAP: Cell<Heap> = const { Cell::new(Heap::System) };
}

/// The two free ends of the region, which move toward each other.
static ENDS: Mutex<Option<(usize, usize)>> = Mutex::new(None);
/// Set once the region exists, so that `dealloc` can tell its blocks without a lock.
static LOW: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);

struct Shifting;

#[global_allocator]
static SHIFTING: Shifting = Shifting;

impl Shifting {
    fn take(layout: Layout, up: bool) -> Option<usize> {
        let mut ends = ENDS.lock().ok()?;
        if ends.is_none() {
            let region = Layout::from_size_align(ROOM, 4096).ok()?;
            // SAFETY: the size isn't zero.
            let start = unsafe { System.alloc(region) } as usize;
            if start == 0 {
                return None;
            }
            LOW.store(start, Relaxed);
            HIGH.store(start + ROOM, Relaxed);
            *ends = Some((start, start + ROOM));
        }
        let (bottom, top) = ends.as_mut()?;
        let align = layout.align();
        if up {
            let start = bottom.checked_add(align - 1)? & !(align - 1);
            let end = start.checked_add(layout.size())?;
            (end <= *top).then(|| {
                *bottom = end;
                start
            })
        } else {
            let start = top.checked_sub(layout.size())? & !(align - 1);
            (start >= *bottom).then(|| {
                *top = start;
                start
            })
        }
    }

    fn ours(block: *mut u8) -> bool {
        (LOW.load(Relaxed)..HIGH.load(Relaxed)).contains(&(block as usize))
    }
}

// SAFETY: a block from the region is never handed out twice, and `System` does the rest.
unsafe impl GlobalAlloc for Shifting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let heap = HEAP.try_with(Cell::get).unwrap_or(Heap::System);
        let taken = match heap {
            Heap::System => None,
            Heap::Up => Self::take(layout, true),
            Heap::Down => Self::take(layout, false),
        };
        match taken {
            Some(start) => start as *mut u8,
            // SAFETY: the caller keeps the rules of `alloc`.
            None => unsafe { System.alloc(layout) },
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if !Self::ours(block) {
            // SAFETY: `System` gave this block, and the caller keeps the rules of `dealloc`.
            unsafe { System.dealloc(block, layout) }
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let heap = HEAP.try_with(Cell::get).unwrap_or(Heap::System);
        if matches!(heap, Heap::System) && !Self::ours(block) {
            // SAFETY: `System` gave this block, and the caller keeps the rules of `realloc`.
            return unsafe { System.realloc(block, layout, size) };
        }
        // SAFETY: the caller keeps the rules of `realloc`.
        let new = unsafe { self.alloc(Layout::from_size_align_unchecked(size, layout.align())) };
        if !new.is_null() {
            // SAFETY: both blocks are this long at least, and they are two blocks.
            unsafe { std::ptr::copy_nonoverlapping(block, new, layout.size().min(size)) };
            // SAFETY: the caller keeps the rules of `realloc`.
            unsafe { self.dealloc(block, layout) };
        }
        new
    }
}

/// Puts the heap back when `run` ends, also by a panic.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        HEAP.set(Heap::System);
    }
}

fn on<T>(heap: Heap, run: impl FnOnce() -> T) -> T {
    HEAP.set(heap);
    let _restore = Restore;
    run()
}

/// Runs with a heap that grows up.
pub fn low<T>(run: impl FnOnce() -> T) -> T {
    on(Heap::Up, run)
}

/// Runs with a heap that grows down, and the stack lower.
#[inline(never)]
pub fn high<T>(run: impl FnOnce() -> T) -> T {
    let shift = black_box([0u8; STACK_SHIFT]);
    let result = on(Heap::Down, run);
    black_box(&shift);
    result
}
