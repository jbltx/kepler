use wasm_bindgen::prelude::*;
use web_sys::{BinaryType, MessageEvent, WebSocket};
#[wasm_bindgen]
pub fn connect(url: &str, on: js_sys::Function) -> Result<WebSocket, JsValue> {
    let ws = WebSocket::new(url)?;
    ws.set_binary_type(BinaryType::Arraybuffer);
    let cb = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let b = js_sys::Uint8Array::new(&e.data()).to_vec();
        let _ = on.call1(&JsValue::NULL, &JsValue::from(b.len() as u32));
    });
    ws.set_onmessage(Some(cb.as_ref().unchecked_ref()));
    cb.forget();
    Ok(ws)
}
#[wasm_bindgen]
pub fn send(ws: &WebSocket, m: &[u8]) -> Result<(), JsValue> { ws.send_with_u8_array(m) }
