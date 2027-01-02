//! The wasm side of [`crate::abi`]. [`crate::script!`] uses it.

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::{
    alloc::{GlobalAlloc, Layout},
    arch::wasm32::{memory_grow, memory_size, unreachable},
    panic::PanicInfo,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

use crate::{
    Script,
    abi::{Action, Ask, Declare, Gameplay, Host, Operation, Reason},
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
        /// Returns a length in bytes, like `text`.
        pub safe fn entities(part: u32) -> usize;
        pub safe fn contains(part: u32, entity: u64) -> u32;
        /// Returns a length in bytes, like `text`.
        pub safe fn get(part: u32, entity: u64) -> usize;
        /// Safe, because the engine checks that the bytes are in the script's memory, as for
        /// every pointer here: a wrong one stops the script and harms nothing.
        pub safe fn put(part: u32, entity: u64, value: *const u8, length: usize);
        pub safe fn remove(part: u32, entity: u64);
        pub safe fn spawn() -> u64;
        pub safe fn despawn(entity: u64) -> u32;
        pub safe fn players() -> u32;
        /// Safe, as `put` is.
        pub safe fn action(player: u32, name: *const u8, length: usize) -> f64;
        /// Returns a length in bytes, like `text`: for each entity, 8 bytes of it and 4 of its
        /// player, by the entity's number, the lowest first, so that a script can search it.
        pub safe fn controlled() -> usize;
        /// Returns a length in bytes, like `text`. Safe, as `put` is.
        pub safe fn ask(
            what: u32,
            entity: u64,
            other: u64,
            numbers: *const u8,
            length: usize,
        ) -> usize;
        /// Returns a length in bytes, like `text`. Safe, as `put` is.
        pub safe fn gameplay(what: u32, entity: u64, name: *const u8, length: usize) -> usize;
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
    fn entities(&self, part: u32) -> Vec<u64> {
        let bytes = take(imports::entities(part));
        let (each, _) = bytes.as_chunks::<8>();
        each.iter().map(|b| u64::from_le_bytes(*b)).collect()
    }
    fn has(&self, part: u32, entity: u64) -> bool {
        imports::contains(part, entity) != 0
    }
    fn get(&self, part: u32, entity: u64) -> Vec<f64> {
        let bytes = take(imports::get(part, entity));
        let (each, _) = bytes.as_chunks::<8>();
        each.iter().map(|b| f64::from_le_bytes(*b)).collect()
    }
    fn put(&self, part: u32, entity: u64, value: &[f64]) {
        let bytes: Vec<u8> = value.iter().flat_map(|v| v.to_le_bytes()).collect();
        imports::put(part, entity, bytes.as_ptr(), bytes.len());
    }
    fn remove(&self, part: u32, entity: u64) {
        imports::remove(part, entity);
    }
    fn spawn(&self) -> u64 {
        imports::spawn()
    }
    fn despawn(&self, entity: u64) -> bool {
        imports::despawn(entity) != 0
    }
    fn players(&self) -> u32 {
        imports::players()
    }
    fn action(&self, player: u32, name: &str) -> f64 {
        imports::action(player, name.as_ptr(), name.len())
    }
    fn controlled(&self) -> Vec<(u64, u32)> {
        let bytes = take(imports::controlled());
        let (each, _) = bytes.as_chunks::<12>();
        let pair = |b: &[u8; 12]| {
            let (entity, player) = b.split_at(8);
            let entity = u64::from_le_bytes(entity.try_into().expect("8 bytes"));
            let player = u32::from_le_bytes(player.try_into().expect("4 bytes"));
            (entity, player)
        };
        each.iter().map(pair).collect()
    }
    fn ask(&self, ask: Ask, entity: u64, other: u64, numbers: &[f64]) -> Vec<u8> {
        let bytes: Vec<u8> = numbers.iter().flat_map(|v| v.to_le_bytes()).collect();
        let length = imports::ask(ask.number(), entity, other, bytes.as_ptr(), bytes.len());
        take(length)
    }
    fn gameplay(&self, what: Gameplay, entity: u64, name: &str) -> Vec<u8> {
        let length = imports::gameplay(what.number(), entity, name.as_ptr(), name.len());
        take(length)
    }
    fn fail(&self, reason: Reason, text: &str) -> ! {
        unsafe { imports::fail(reason.number(), text.as_ptr(), text.len()) };
        unreachable()
    }
}

/// The engine calls this once, and keeps the memory that it leaves as the start of every call.
pub fn describe(script: Script) {
    for entry in script.entries {
        (entry.describe)(entry.name, &Engine);
    }
}

/// Tells the engine why the script stops.
pub fn panic(info: &PanicInfo) -> ! {
    /// The engine resets it with the rest of the memory.
    static PANICKED: AtomicBool = AtomicBool::new(false);
    // Writing the message can panic too.
    if PANICKED.swap(true, Relaxed) {
        unreachable();
    }
    let message = info.message();
    match message.as_str() {
        Some(text) => Engine.fail(Reason::Panic, text),
        None => Engine.fail(Reason::Panic, &message.to_string()),
    }
}

/// Afterwards, `memory` is as it was before. The engine takes any other change of a static for
/// state that the script keeps.
///
/// # Safety
///
/// It frees every block that `memory` gave out during the call, also one that the script still
/// holds, such as in a static. So the engine must reset the whole memory before any more code runs
/// in it. Only the export in [`crate::script!`] can promise that.
pub unsafe fn run(script: Script, memory: &Bump, entry: u32, cause: u32) {
    let before = memory.next.load(Relaxed);
    (script.entries[entry as usize].run)(cause, &Engine);
    memory.next.store(before, Relaxed);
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
    /// The end of the last block. 0 if there was none yet.
    next: AtomicUsize,
}

impl Bump {
    /// # Safety
    ///
    /// It takes all memory after the statics. So a program can have only one, as its global
    /// allocator, and nothing else may use that memory. It also can't have threads.
    #[must_use]
    pub const unsafe fn new() -> Self {
        Self {
            next: AtomicUsize::new(0),
        }
    }

    /// Moves the end, and gets more memory if it needs to. If there is none, the script crashes here.
    /// `alloc` would panic instead, and no message could tell a full machine from a script's bug.
    fn end_at(&self, end: Option<usize>) {
        const PAGE: usize = 1 << 16;
        let have = memory_size(0) * PAGE;
        match end {
            Some(end)
                if end <= have || memory_grow(0, (end - have).div_ceil(PAGE)) != usize::MAX =>
            {
                self.next.store(end, Relaxed);
            }
            _ => unreachable(),
        }
    }
}

// SAFETY: every block is its own part of the memory after the statics, which `new` reserves for it.
unsafe impl GlobalAlloc for Bump {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let next = self.next.load(Relaxed).max(heap() as usize);
        let start = next.next_multiple_of(layout.align());
        self.end_at(start.checked_add(layout.size()));
        start as *mut u8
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
            self.end_at(start.checked_add(size));
            return block;
        }
        if size <= layout.size() {
            return block;
        }
        // SAFETY: the caller gives a valid size, and the new block is larger than the old one.
        unsafe {
            let new = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            block.copy_to_nonoverlapping(new, layout.size());
            new
        }
    }
}
