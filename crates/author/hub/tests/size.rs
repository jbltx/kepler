//! What the history of a project costs, in the log and in memory.

mod support;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use kepler_protocol::Revision;
use serde_json::json;
use support::{Agent, LOG, Project, edit, set};

/// Counts the bytes that this program has. So this file has only one test.
struct Counting;

static USED: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let used = USED.fetch_add(layout.size(), Relaxed) + layout.size();
        MOST.fetch_max(used, Relaxed);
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

const MIB: usize = 1 << 20;
const CHANGES: u64 = 1000;

fn used() -> usize {
    USED.load(Relaxed)
}

/// As whole versions they would be 4 GB.
///
/// An edit of such a document takes half a second in a debug build, mostly to find its lines in the
/// file. So most of the changes here come by hand. The hub logs both in the same way.
#[test]
fn a_thousand_small_changes_of_a_large_document_stay_small() {
    let text = "It burns, and then it burns more. ".repeat(3700);
    let things: Vec<_> = (0..32).map(|i| json!({ "x": i, "text": text })).collect();
    let document = json!({ "count": 0, "end": "000000", "things": things });
    let mut text = serde_json::to_string_pretty(&document).unwrap();
    assert!((3 * MIB..4 * MIB).contains(&text.len()), "{}", text.len());
    drop((document, things));
    let count = text.find("000000").unwrap();
    let project = Project::new(&[("big.json", &text)]);

    let before = used();
    MOST.store(before, Relaxed);
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    ada.read(&mut hub, "big.json#/end");
    for i in 1..=CHANGES {
        let end = format!("{i:06}");
        if i % 100 == 0 {
            // At two places that are far apart.
            let changes = vec![
                set("big.json#/end", json!(end)),
                set("big.json#/things/31/x", json!(i)),
            ];
            let edit = edit(Revision(i - 1), &[], changes, "a small edit");
            assert_eq!(ada.applied(&mut hub, edit), Revision(i));
            text = project.text("big.json").unwrap();
        } else {
            text.replace_range(count..count + 6, &end);
            project.write("big.json", &text);
            let now = ada.read(&mut hub, "big.json#/end");
            assert_eq!(now, (Revision(i), Some(json!(end))));
        }
    }
    let (memory, most) = (used() - before, MOST.load(Relaxed) - before);
    let log = std::fs::metadata(project.root.join(LOG)).unwrap().len();
    drop(hub);
    assert!(memory < 50 * MIB, "{memory} bytes in memory");
    // One edit needs the document a few times, but only while it runs.
    println!("{memory} bytes in memory, {most} at most, {log} in the log");
    assert!(most < 100 * MIB, "{most} bytes at most");
    assert!(log < 50 * MIB as u64, "{log} bytes in the log");

    // Opening it doesn't take more for a moment either.
    let before = used();
    MOST.store(before, Relaxed);
    let hub = &mut project.open();
    let (memory, most) = (used() - before, MOST.load(Relaxed) - before);
    assert!(memory < 50 * MIB && most < 50 * MIB, "{memory}, {most}");
    // All that happened is still there.
    let mut bob = Agent::join(hub, "bob");
    for revision in [0, 1, 99, 100, 500, 999, CHANGES] {
        let end = bob.at(hub, "big.json#/end", revision).unwrap();
        assert_eq!(end, Some(json!(format!("{revision:06}"))));
    }
}
