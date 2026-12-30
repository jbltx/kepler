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
        atomic::{
            AtomicUsize,
            Ordering::{Acquire, Release},
        },
    },
};

/// Room for all native runs of all tests. Memory is never given back, so that a result can outlive
/// its run. Only the pages that a run writes take memory. When it's full, `System` takes over, and
/// the run fails: at the addresses of `System`, both runs could agree where a script reads one.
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
    /// Set when a run at other addresses got a block from `System` instead.
    static MISSED: Cell<bool> = const { Cell::new(false) };
}

/// The two free ends of the region, which move toward each other.
static ENDS: Mutex<Option<(usize, usize)>> = Mutex::new(None);
/// The start of the region, or 0 before it exists, so that `dealloc` can tell its blocks without a
/// lock. One value: with two, a `dealloc` could see the new end with the old start of 0.
static BASE: AtomicUsize = AtomicUsize::new(0);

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
            BASE.store(start, Release);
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
        let base = BASE.load(Acquire);
        base != 0 && (base..base + ROOM).contains(&(block as usize))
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
        if taken.is_none() && !matches!(heap, Heap::System) {
            _ = MISSED.try_with(|missed| missed.set(true));
        }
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
    MISSED.set(false);
    let result = {
        HEAP.set(heap);
        let _restore = Restore;
        run()
    };
    assert!(
        !MISSED.get(),
        "a run at other addresses took memory from `System`: the region is full or missing"
    );
    result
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

/// Asks for more than the whole region, which `System` may still give.
fn too_much() {
    let mut bytes = Vec::<u8>::new();
    _ = bytes.try_reserve_exact(2 * ROOM);
}

#[test]
#[should_panic(expected = "took memory from `System`")]
fn a_low_run_without_room_fails() {
    low(too_much);
}

#[test]
#[should_panic(expected = "took memory from `System`")]
fn a_high_run_without_room_fails() {
    high(too_much);
}

#[test]
fn a_run_with_room_passes_and_the_next_starts_clean() {
    _ = std::panic::catch_unwind(|| low(too_much));
    let bytes = high(|| vec![1u8; 64]);
    assert!(Shifting::ours(bytes.as_ptr().cast_mut()));
    let elsewhere = Box::new(0u8);
    assert!(!Shifting::ours((&raw const *elsewhere).cast_mut()));
}
