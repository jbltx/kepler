//! The player on a web page. `web/index.html` is that page.

use crate::{
    bubbles,
    figure::{self, Characters},
    hashes,
    remap::{self, Remaps},
    window,
};
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::HtmlCanvasElement;

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// What a window has in its title.
    pub fn status(text: &str);
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
    /// Gives the person a replay file.
    pub fn save(replay: &[u8]);
}

/// Plays arena in a canvas until the page goes away, or a pile with this many bodies. With
/// `figures`, arena's characters are the test model of `kepler-anim`, see `--model`.
#[wasm_bindgen]
pub fn play(canvas: HtmlCanvasElement, bodies: Option<u16>, figures: bool) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let bodies = bodies.map(|bodies| bodies.min(crate::scene::MOST_BODIES));
    let characters = Some(if figures {
        Characters::test()
    } else {
        Characters::arena()
    });
    if let Err(e) = window::play(bodies, characters, canvas) {
        failed(&e.to_string());
    }
}

/// As `kepler-player --key`, or `--reset-keys` for `reset`. The browser keeps the keys for the next
/// visits. Says what changed, or why nothing did.
#[wasm_bindgen]
pub fn keys(change: &str) -> String {
    let setup =
        kepler_arena::Setup::from_texts(&kepler_arena::DOCUMENTS).expect("arena's documents");
    let mut remaps = Remaps::kept(&setup);
    let said = if change == "reset" {
        remaps
            .reset()
            .map(|()| "arena has the keys of its documents again".into())
    } else {
        remap::change(&mut remaps, change)
    };
    said.unwrap_or_else(|e| e.to_string())
}

/// As `kepler-player --hashes`. It needs no page.
#[wasm_bindgen]
pub fn hashes(bodies: Option<u16>, ticks: u32) -> Vec<u64> {
    hashes::hashes(bodies, ticks.into()).expect("a game without NaN")
}

/// As `kepler-player --figure`. It needs no page.
#[wasm_bindgen]
pub fn figure(ticks: u32) -> Vec<u64> {
    figure::digests(ticks.into())
}

/// As `kepler-player --bubble`, all ticks in one list. It needs no page.
#[wasm_bindgen]
pub fn bubble(ticks: u32) -> Vec<f32> {
    bubbles::track(ticks.into()).expect("arena's documents")
}

/// A replay of the same run of arena. `kepler replay check` plays it natively.
#[wasm_bindgen]
pub fn replay(ticks: u32) -> Vec<u8> {
    hashes::replay(ticks.into()).expect("a game without NaN")
}

/// Plays a replay of arena again, such as one that `kepler-player` wrote, and says whether it is the
/// same run, with its state hash at the end. `kepler replay check` says the same natively.
#[wasm_bindgen]
pub fn check(replay: &[u8]) -> String {
    hashes::check(replay).unwrap_or_else(|e| format!("not the same run: {e}"))
}
