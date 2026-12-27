//! The player on a web page. `web/index.html` is that page.

use crate::{player, window};
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::HtmlCanvasElement;

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// What a window has in its title.
    pub fn status(text: &str);
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
}

/// Plays in a canvas until the page goes away.
#[wasm_bindgen]
pub fn play(canvas: HtmlCanvasElement, bodies: u16) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    if let Err(e) = window::play(bodies.min(crate::scene::MOST_BODIES), canvas) {
        failed(&e.to_string());
    }
}

/// As `kepler-player --hashes`. It needs no page.
#[wasm_bindgen]
pub fn hashes(bodies: u16, ticks: u32) -> Vec<u64> {
    player::hashes(bodies, ticks.into()).expect("a scene without NaN")
}
