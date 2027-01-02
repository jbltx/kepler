//! What `runtime.mjs` calls.

use kepler_content::Memory;
use kepler_script::{Engine, Loading, Script};

use crate::{RUNS, play, unpack};

/// The project, and a script of the drift block for each run.
#[derive(Default)]
pub struct Player {
    files: Option<Memory>,
    loading: Vec<Option<Loading>>,
    scripts: Vec<Script>,
    text: String,
}

#[unsafe(no_mangle)]
extern "C" fn player() -> *mut Player {
    Box::leak(Box::default())
}

#[unsafe(no_mangle)]
extern "C" fn alloc(length: usize) -> *mut u8 {
    vec![0u8; length].leak().as_mut_ptr()
}

/// Takes the project, packed, and starts to load the drift block once for each run.
///
/// # Safety
/// `player` is from [`player`], and `project` and `drift` are that many bytes from [`alloc`].
#[unsafe(no_mangle)]
unsafe extern "C" fn add(
    player: &mut Player,
    project: *const u8,
    project_length: usize,
    drift: *const u8,
    drift_length: usize,
) {
    // SAFETY: the caller's promise.
    let (project, drift) = unsafe {
        (
            std::slice::from_raw_parts(project, project_length),
            std::slice::from_raw_parts(drift, drift_length),
        )
    };
    player.files = Some(unpack(project));
    for _ in RUNS {
        player
            .loading
            .push(Some(Script::load(&Engine::new(), drift)));
    }
}

/// Returns 1 when all scripts are loaded.
///
/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn ready(player: &mut Player) -> u32 {
    while let Some(loading) = player.loading.get_mut(player.scripts.len()) {
        let Some(script) = loading.as_mut().and_then(Loading::poll) else {
            return 0;
        };
        player
            .scripts
            .push(script.unwrap_or_else(|e| panic!("{e}")));
    }
    1
}

/// Plays, and returns the length of the text.
///
/// # Safety
/// `player` is from [`player`], after [`ready`] said 1.
#[unsafe(no_mangle)]
unsafe extern "C" fn run(player: &mut Player) -> usize {
    let files = player.files.take().expect("a project");
    let mut scripts = std::mem::take(&mut player.scripts).into_iter();
    player.text = play(&files, || scripts.next().expect("a script for each run"));
    player.text.len()
}

/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn text(player: &Player) -> *const u8 {
    player.text.as_ptr()
}
