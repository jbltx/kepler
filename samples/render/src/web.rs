//! What the web page does for the samples. The page calls the functions of `src/page.rs`.

use wasm_bindgen::prelude::wasm_bindgen;

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
}
