//! What `play.mjs` calls.

use kepler_script::{Engine, Error, Loading, Script};

use crate::{DAMAGE, Game, Run, fight, loaded, play, shun, systems, warm};

/// Two scripts to play with, then others that are only loaded.
#[derive(Default)]
pub struct Player {
    loading: Vec<Option<Loading>>,
    scripts: Vec<Result<Script, Error>>,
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

/// Starts to load a script.
///
/// # Safety
/// `player` is from [`player`], and `bytes` are `length` bytes from [`alloc`].
#[unsafe(no_mangle)]
unsafe extern "C" fn add(player: &mut Player, bytes: *const u8, length: usize) {
    // SAFETY: the caller's promise.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
    player
        .loading
        .push(Some(Script::load(&Engine::new(), bytes)));
}

/// Returns 1 when all scripts are loaded, or refused.
///
/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn ready(player: &mut Player) -> u32 {
    while let Some(loading) = player.loading.get_mut(player.scripts.len()) {
        let Some(script) = loading.as_mut().and_then(Loading::poll) else {
            return 0;
        };
        player.scripts.push(script);
    }
    1
}

fn first_two(player: &mut Player) -> [&mut Script; 2] {
    let mut scripts = player.scripts.iter_mut();
    [(); 2].map(|()| {
        let script = scripts.next().expect("two scripts");
        script.as_mut().unwrap_or_else(|e| panic!("{e}"))
    })
}

/// Plays, and returns the length of the text. With `ticks`, the first two scripts are systems
/// instead, which run for that many ticks. With `ticks` and one script, that script is the drift
/// block, whose `Warm` runs with real UGAS, then its `Shun` with the runtime's regions too.
///
/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn run(player: &mut Player, ticks: u32) -> usize {
    if ticks > 0 && player.scripts.len() == 1 {
        let drift = player.scripts[0].as_mut().unwrap_or_else(|e| panic!("{e}"));
        player.text = warm(drift, ticks) + &shun(drift, ticks);
        player.scripts.clear();
        return player.text.len();
    }
    if ticks > 0 {
        let [motion, mischief] = first_two(player);
        player.text = systems(motion, mischief, ticks);
        player.scripts.clear();
        return player.text.len();
    }
    let [combat, mischief] = first_two(player);
    let text = play(combat, mischief, Run::Wasm);
    player.text = text;
    for script in &mut player.scripts[2..] {
        player.text += &loaded(script);
    }
    // A run is the last use of the scripts. The browser test checks that dropping them drops their
    // modules and instances.
    player.scripts.clear();
    player.text.len()
}

/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn text(player: &Player) -> *const u8 {
    player.text.as_ptr()
}

/// Runs the damage formula `calls` times if `rounds` is 0, or else that many rounds of `Work`.
///
/// # Safety
/// `player` is from [`player`].
#[unsafe(no_mangle)]
unsafe extern "C" fn work(player: &mut Player, calls: u32, rounds: u32) {
    let [combat, mischief] = first_two(player);
    let (script, name, mut game) = match rounds {
        0 => (combat, DAMAGE, fight(&mut kepler_math::Pcg32::new(7, 1))),
        _ => (mischief, "Work", Game::x(rounds.into())),
    };
    for _ in 0..calls {
        let result = script.calculate(name, &mut game);
        std::hint::black_box(result.expect("it can't fail"));
    }
}
