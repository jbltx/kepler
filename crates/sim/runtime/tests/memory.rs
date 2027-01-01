//! A process that makes many runtimes of one project keeps nothing of those that dropped, such as
//! the names of the parts that block systems declare.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::Script;

/// Counts the bytes that this program holds. So this file has only one test.
struct Counting;

static USED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        USED.fetch_add(layout.size(), Relaxed);
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Makes a runtime, ticks it and drops it.
fn once(project: &kepler_project::Project) {
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    let mut runtime = Runtime::new(project, scripts, 7).unwrap();
    for _ in 0..3 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.values("drift.offset"), Some(vec![3.0]));
}

#[test]
fn many_runtimes_of_one_project_keep_no_memory() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/project");
    let project = kepler_project::load(&source).unwrap_or_else(|problems| panic!("{problems:#?}"));
    // The first ones may fill what lives as long as the process.
    for _ in 0..8 {
        once(&project);
    }
    let before = USED.load(Relaxed);
    const RUNTIMES: usize = 500;
    for _ in 0..RUNTIMES {
        once(&project);
    }
    let grown = USED.load(Relaxed).saturating_sub(before);
    // A leaked name of a part, `drift.offset`, would be 12 bytes for each runtime.
    assert!(
        grown < RUNTIMES,
        "{grown} bytes more after {RUNTIMES} runtimes"
    );
}
