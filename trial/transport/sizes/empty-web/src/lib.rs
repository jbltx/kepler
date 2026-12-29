use wasm_bindgen::prelude::*;
#[wasm_bindgen]
pub fn hello(n: u32) -> u32 { n + 1 }
