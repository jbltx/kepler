//! What `cargo xtask hash-compare` calls. Results are leaked: a module runs one scene.

use crate::{NAMES, Scene};

/// Room for a snapshot, for [`run`].
#[unsafe(no_mangle)]
pub extern "C" fn alloc(length: usize) -> *mut u8 {
    vec![0u8; length].leak().as_mut_ptr()
}

/// Runs a scene and returns one hash per tick. With a snapshot, it goes on from there.
///
/// # Safety
/// `snapshot` points at `length` bytes, or `length` is zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn run(
    scene: usize,
    ticks: usize,
    snapshot: *const u8,
    length: usize,
) -> *const u64 {
    let mut scene = if length == 0 {
        Scene::new(NAMES[scene])
    } else {
        let mut scene = Scene::empty(NAMES[scene]);
        // SAFETY: the caller's promise.
        let bytes = unsafe { std::slice::from_raw_parts(snapshot, length) };
        scene.world.load(bytes).expect("a snapshot of this scene");
        scene
    };
    let hashes: Vec<u64> = (0..ticks)
        .map(|_| scene.tick().expect("finite state"))
        .collect();
    hashes.leak().as_ptr()
}

/// The digest of `kepler-math`.
#[unsafe(no_mangle)]
pub extern "C" fn math() -> u64 {
    kepler_math::digest()
}
