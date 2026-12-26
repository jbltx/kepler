//! The wasm side of [`crate::abi`]. [`crate::script!`] uses it.

use std::{
    alloc::{GlobalAlloc, Layout},
    arch::wasm32::{memory_grow, memory_size, unreachable},
    panic,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use crate::{
    Script,
    abi::{Action, Declare, Host, Operation, Reason},
};

mod imports {
    #[link(wasm_import_module = "kepler")]
    unsafe extern "C" {
        pub fn declare(what: u32, name: *const u8, length: usize);
        pub safe fn value(index: u32) -> f64;
        pub safe fn has_tag(index: u32) -> u32;
        pub fn number(name: *const u8, length: usize) -> f64;
        /// These two return a length. `take` then copies the bytes.
        pub fn text(name: *const u8, length: usize) -> usize;
        pub safe fn state() -> usize;
        pub fn take(to: *mut u8);
        pub safe fn random() -> f64;
        pub safe fn random_int(min: i64, max: i64) -> i32;
        pub fn change(operation: u32, attribute: *const u8, length: usize, magnitude: f64);
        pub fn mark(tag: *const u8, length: usize);
        pub fn act(action: u32, effect: *const u8, length: usize);
        pub safe fn wake_after(seconds: f64);
        pub fn save(state: *const u8, length: usize);
        pub fn fail(reason: u32, text: *const u8, length: usize);
    }
}

struct Engine;

fn take(length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    // SAFETY: the engine writes as many bytes as it said right before.
    unsafe { imports::take(bytes.as_mut_ptr()) };
    bytes
}

// SAFETY, for all of these: the engine reads only the bytes of the slice, during the call.
impl Host for Engine {
    fn declare(&self, what: Declare, name: &str) {
        unsafe { imports::declare(what.number(), name.as_ptr(), name.len()) }
    }
    fn value(&self, index: u32) -> f64 {
        imports::value(index)
    }
    fn has_tag(&self, index: u32) -> bool {
        imports::has_tag(index) != 0
    }
    fn number(&self, name: &str) -> f64 {
        unsafe { imports::number(name.as_ptr(), name.len()) }
    }
    fn text(&self, name: &str) -> String {
        let length = unsafe { imports::text(name.as_ptr(), name.len()) };
        String::from_utf8(take(length)).expect("the engine gives UTF-8")
    }
    fn state(&self) -> Vec<u8> {
        take(imports::state())
    }
    fn random(&self) -> f64 {
        imports::random()
    }
    fn random_int(&self, min: i64, max: i64) -> i32 {
        imports::random_int(min, max)
    }
    fn change(&self, operation: Operation, attribute: &str, magnitude: f64) {
        let (name, length) = (attribute.as_ptr(), attribute.len());
        unsafe { imports::change(operation.number(), name, length, magnitude) }
    }
    fn mark(&self, tag: &str) {
        unsafe { imports::mark(tag.as_ptr(), tag.len()) }
    }
    fn act(&self, action: Action, effect: &str) {
        unsafe { imports::act(action.number(), effect.as_ptr(), effect.len()) }
    }
    fn wake_after(&self, seconds: f64) {
        imports::wake_after(seconds);
    }
    fn save(&self, state: &[u8]) {
        unsafe { imports::save(state.as_ptr(), state.len()) }
    }
    fn fail(&self, reason: Reason, text: &str) -> ! {
        unsafe { imports::fail(reason.number(), text.as_ptr(), text.len()) };
        unreachable()
    }
}

/// The engine calls this once, and keeps the memory that it leaves as the start of every call.
pub fn describe(script: Script, memory: &Bump) {
    // Without it, the engine only learns that the script stopped, not why.
    panic::set_hook(Box::new(|info| {
        let text = info.payload_as_str().unwrap_or_default();
        Engine.fail(Reason::Panic, text);
    }));
    for entry in script.entries {
        (entry.describe)(entry.name, &Engine);
    }
    memory.next.store(0, Relaxed);
}

pub fn run(script: Script, memory: &Bump, entry: u32, cause: u32) {
    (script.entries[entry as usize].run)(cause, &Engine);
    memory.next.store(0, Relaxed);
}

/// The end of all statics.
pub fn heap() -> u32 {
    unsafe extern "C" {
        safe static __heap_base: u8;
    }
    (&raw const __heap_base) as u32
}

/// Gives out memory from front to back. Calls are short, and the engine clears it all after each.
pub struct Bump {
    /// 0 at the start of a call.
    next: AtomicUsize,
}

impl Bump {
    #[must_use]
    #[allow(clippy::new_without_default)] // It has to be `const`.
    pub const fn new() -> Self {
        Self {
            next: AtomicUsize::new(0),
        }
    }

    /// Moves the end, and gets more memory if it needs to.
    fn end_at(&self, end: usize) -> bool {
        const PAGE: usize = 1 << 16;
        let have = memory_size(0) * PAGE;
        if end > have && memory_grow(0, (end - have).div_ceil(PAGE)) == usize::MAX {
            return false;
        }
        self.next.store(end, Relaxed);
        true
    }
}

// SAFETY: every block is its own part of the memory after the statics.
unsafe impl GlobalAlloc for Bump {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let next = self.next.load(Relaxed).max(heap() as usize);
        let start = next.next_multiple_of(layout.align());
        match start.checked_add(layout.size()) {
            Some(end) if self.end_at(end) => start as *mut u8,
            _ => std::ptr::null_mut(),
        }
    }

    /// Only the last block can go back.
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if block as usize + layout.size() == self.next.load(Relaxed) {
            self.next.store(block as usize, Relaxed);
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let start = block as usize;
        if start + layout.size() == self.next.load(Relaxed) {
            return match start.checked_add(size) {
                Some(end) if self.end_at(end) => block,
                _ => std::ptr::null_mut(),
            };
        }
        if size <= layout.size() {
            return block;
        }
        // SAFETY: the caller gives a valid size, and the new block is larger than the old one.
        unsafe {
            let new = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !new.is_null() {
                block.copy_to_nonoverlapping(new, layout.size());
            }
            new
        }
    }
}
