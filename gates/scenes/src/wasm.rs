//! What `cargo xtask hash-compare` calls. Results are leaked: a module runs one scene.

use crate::Scene;

/// Room for a name or a snapshot, for [`run`].
#[unsafe(no_mangle)]
pub extern "C" fn alloc(length: usize) -> *mut u8 {
    vec![0u8; length].leak().as_mut_ptr()
}

/// Runs a scene and returns one hash per tick. With a snapshot, it goes on from there.
///
/// # Safety
/// `name` points at `name_length` bytes, and `snapshot` at `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn run(
    name: *const u8,
    name_length: usize,
    ticks: usize,
    snapshot: *const u8,
    length: usize,
) -> *const u64 {
    // SAFETY: the caller's promise.
    let (name, snapshot) = unsafe {
        (
            std::slice::from_raw_parts(name, name_length),
            std::slice::from_raw_parts(snapshot, length),
        )
    };
    let name = std::str::from_utf8(name).expect("a name");
    let mut scene = if snapshot.is_empty() {
        Scene::new(name)
    } else {
        let mut scene = Scene::empty(name);
        scene
            .world_mut()
            .load(snapshot)
            .expect("a snapshot of this scene");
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
